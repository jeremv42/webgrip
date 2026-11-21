// SSH tunnels against a real SSH server. Skipped unless it is given (the key must be accepted by that server):
//   WEBGRIP_TEST_SSH=host:port:user:key_file
// e.g. an sshd on a high port with that key in its authorized_keys; the test pins the server's key itself.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use webgrip_server::tunnel::{probe, Tunnel};
use webgrip_server::types::{Ssh, SshAuth};

#[tokio::test]
async fn tunnel_forwards_to_the_target_and_pins_the_host_key() {
    let Ok(spec) = std::env::var("WEBGRIP_TEST_SSH") else { return };
    let p: Vec<&str> = spec.splitn(4, ':').collect();
    let mut ssh = Ssh {
        host: p[0].into(),
        port: p[1].parse().ok(),
        user: p[2].into(),
        auth: SshAuth::Key,
        key_file: p[3].into(),
        ..Default::default()
    };

    // a key other than the server's is refused
    ssh.host_key = "SHA256:not-the-server".into();
    let refused = probe(&ssh).await.unwrap_err();
    assert!(refused.message.contains("host key changed"), "{}", refused.message);

    // the first test learns the key; a tunnel refuses to open before a key is saved
    ssh.host_key = String::new();
    let fingerprint = probe(&ssh).await.unwrap();
    assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");
    assert!(Tunnel::open(&ssh, "127.0.0.1", 9).await.is_err());
    ssh.host_key = fingerprint;

    // a local echo server stands for the database
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (socket, _) = echo.accept().await.unwrap();
            tokio::spawn(async move {
                let (mut r, mut w) = tokio::io::split(socket);
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });

    let tunnel = Tunnel::open(&ssh, "127.0.0.1", target).await.unwrap();
    let mut client = TcpStream::connect(("127.0.0.1", tunnel.port)).await.unwrap();
    client.write_all(b"hello").await.unwrap();
    let mut back = [0u8; 5];
    client.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"hello");
}

// Authentication through the SSH agent of this process (SSH_AUTH_SOCK), which must hold a key the server accepts:
//   WEBGRIP_TEST_SSH_AGENT=host:port:user
#[tokio::test]
async fn tunnel_authenticates_with_the_ssh_agent() {
    let Ok(spec) = std::env::var("WEBGRIP_TEST_SSH_AGENT") else { return };
    let p: Vec<&str> = spec.splitn(3, ':').collect();
    let mut ssh = Ssh { host: p[0].into(), port: p[1].parse().ok(), user: p[2].into(), auth: SshAuth::Agent, ..Default::default() };
    ssh.host_key = probe(&ssh).await.unwrap();
    let tunnel = Tunnel::open(&ssh, "127.0.0.1", 9).await;
    assert!(tunnel.is_ok(), "{:?}", tunnel.err().map(|e| e.message));
}
