// SSH tunnels: the database is reached through an SSH server. A local port (on the API's machine) forwards each
// connection to the database host, over one SSH session that is opened again when it drops. The server's host key is
// pinned: a connection refuses a key other than the one saved (SHA-256 fingerprint, "SHA256:…").

use crate::error::{Error, Result};
use crate::types::{Ssh, SshAuth};
use russh::client::{self, Handle, Handler};
use russh::keys::agent::client::AgentClient;
use russh::keys::{load_secret_key, HashAlg, PrivateKeyWithHashAlg, PublicKey};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, OnceCell};
use tokio::task::JoinHandle;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

struct Client {
    pinned: String,
    // the fingerprint the server presented, kept for the error message when it is refused
    seen: Arc<StdMutex<Option<String>>>,
}

impl Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &russh::keys::PublicKeyOrCertificate) -> std::result::Result<bool, Self::Error> {
        let fingerprint = fingerprint(&key.public_key());
        *self.seen.lock().unwrap() = Some(fingerprint.clone());
        Ok(self.pinned.is_empty() || self.pinned == fingerprint)
    }
}

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

// An authenticated SSH session to the configured server; `pinned` empty accepts any key (the test of a new connection)
async fn session(cfg: &Ssh, pinned: &str) -> Result<(Handle<Client>, String)> {
    if cfg.host.is_empty() || cfg.user.is_empty() {
        return Err(Error::new("The SSH tunnel needs a server and a user"));
    }
    let seen = Arc::new(StdMutex::new(None));
    let handler = Client { pinned: pinned.to_string(), seen: seen.clone() };
    let port = cfg.port.filter(|p| *p > 0 && *p < 65536).map_or(22, |p| p as u16);
    let config = Arc::new(client::Config { inactivity_timeout: Some(Duration::from_secs(60)), ..Default::default() });
    let connecting = client::connect(config, (cfg.host.as_str(), port), handler);
    let mut handle = match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
        Err(_) => return Err(Error::fatal("The SSH server does not answer (timeout)")),
        Ok(Ok(h)) => h,
        Ok(Err(e)) => {
            let presented = seen.lock().unwrap().clone();
            return Err(match presented {
                Some(got) if got != pinned => Error::fatal(format!(
                    "The SSH server's host key changed: saved {pinned}, presented {got}. If the server was reinstalled, \
                     clear the saved host key and test the connection again."
                )),
                _ => Error::fatal(format!("SSH connection failed: {e}")),
            });
        }
    };
    let fingerprint = seen.lock().unwrap().clone().unwrap_or_default();
    let accepted = match cfg.auth {
        SshAuth::Password => handle.authenticate_password(cfg.user.as_str(), cfg.password.as_str()).await.map_err(ssh_err)?.success(),
        SshAuth::Key => {
            if cfg.key_file.is_empty() {
                return Err(Error::new("Choose the private key file of the SSH tunnel"));
            }
            let passphrase = (!cfg.password.is_empty()).then_some(cfg.password.as_str());
            let key = load_secret_key(&cfg.key_file, passphrase)
                .map_err(|e| Error::new(format!("Cannot read the SSH key {}: {e}", cfg.key_file)))?;
            let hash = handle.best_supported_rsa_hash().await.map_err(ssh_err)?.flatten();
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            handle.authenticate_publickey(cfg.user.as_str(), key).await.map_err(ssh_err)?.success()
        }
        SshAuth::Agent => agent_auth(&mut handle, &cfg.user).await?,
    };
    if !accepted {
        return Err(Error::fatal("The SSH server refused the credentials of the tunnel"));
    }
    Ok((handle, fingerprint))
}

// Offers each key of the SSH agent that runs on the server (SSH_AUTH_SOCK) until the server accepts one. A key the
// server refuses, or that the agent cannot sign with, is skipped.
async fn agent_auth(handle: &mut Handle<Client>, user: &str) -> Result<bool> {
    let agent_err = |e: russh::keys::Error| Error::fatal(format!("SSH agent: {e}"));
    let mut agent = AgentClient::connect_env().await.map_err(agent_err)?;
    let identities = agent.request_identities().await.map_err(agent_err)?;
    if identities.is_empty() {
        return Err(Error::fatal("The SSH agent holds no key"));
    }
    let hash = handle.best_supported_rsa_hash().await.map_err(ssh_err)?.flatten();
    for identity in identities {
        let key = identity.public_key().into_owned();
        if let Ok(r) = handle.authenticate_publickey_with(user, key, hash, &mut agent).await {
            if r.success() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn ssh_err(e: russh::Error) -> Error {
    Error::fatal(format!("SSH: {e}"))
}

// The test of a connection: checks the SSH server (its key against the saved one, if any, and the credentials) and
// returns the fingerprint of its key.
pub async fn probe(cfg: &Ssh) -> Result<String> {
    let (handle, fingerprint) = session(cfg, &cfg.host_key).await?;
    let _ = handle.disconnect(russh::Disconnect::ByApplication, "", "en").await;
    Ok(fingerprint)
}

// The live session of a tunnel, opened again when it has dropped
struct Link {
    cfg: Ssh,
    handle: Mutex<Option<Handle<Client>>>,
}

impl Link {
    async fn open(&self, host: &str, port: u16, origin: u16) -> Result<russh::Channel<client::Msg>> {
        let mut guard = self.handle.lock().await;
        if guard.as_ref().is_none_or(|h| h.is_closed()) {
            *guard = None;
            let (handle, _) = session(&self.cfg, &self.cfg.host_key).await?;
            *guard = Some(handle);
        }
        let handle = guard.as_ref().expect("session opened above");
        handle
            .channel_open_direct_tcpip(host, port as u32, "127.0.0.1", origin as u32)
            .await
            .map_err(|e| Error::fatal(format!("The SSH tunnel cannot reach {host}:{port}: {e}")))
    }
}

// A local port forwarded to host:port through SSH; the forwarding stops when the tunnel is dropped
pub struct Tunnel {
    pub port: u16,
    task: JoinHandle<()>,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Tunnel {
    pub async fn open(cfg: &Ssh, host: &str, port: u16) -> Result<Tunnel> {
        if cfg.host_key.is_empty() {
            return Err(Error::new("The SSH server's key is not saved yet: test the connection, then save it"));
        }
        // a session first, so that a wrong password or key shows at once
        let link = Arc::new(Link { cfg: cfg.clone(), handle: Mutex::new(None) });
        {
            let (handle, _) = session(cfg, &cfg.host_key).await?;
            *link.handle.lock().await = Some(handle);
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let local = listener.local_addr()?.port();
        let host = host.to_string();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, peer)) = listener.accept().await else { break };
                let (link, host) = (link.clone(), host.clone());
                tokio::spawn(async move {
                    if let Ok(channel) = link.open(&host, port, peer.port()).await {
                        let mut stream = channel.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
                    }
                });
            }
        });
        Ok(Tunnel { port: local, task })
    }
}

// Where a driver connects: the database itself, or the local end of its tunnel (opened on the first connection)
#[derive(Default)]
pub struct Route {
    ssh: Option<Ssh>,
    tunnel: OnceCell<Tunnel>,
}

impl Route {
    pub fn new(ssh: Option<Ssh>) -> Self {
        Route { ssh, tunnel: OnceCell::new() }
    }

    pub async fn endpoint(&self, host: &str, port: u16) -> Result<(String, u16)> {
        let Some(ssh) = &self.ssh else { return Ok((host.to_string(), port)) };
        let tunnel = self.tunnel.get_or_try_init(|| Tunnel::open(ssh, host, port)).await?;
        Ok(("127.0.0.1".to_string(), tunnel.port))
    }
}
