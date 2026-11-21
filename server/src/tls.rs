// TLS of the database connections, for both engines: the modes of the connection dialog, and the CA and client
// certificate files (read on the server, PEM).

use crate::error::{Error, Result};
use crate::types::{Tls, TlsMode};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use std::sync::Arc;

// Encryption without any check of the server's certificate
#[derive(Debug)]
struct AcceptAll(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for AcceptAll {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn pem_error(path: &str, e: impl std::fmt::Display) -> Error {
    Error::new(format!("Cannot read the PEM file {path}: {e}"))
}

fn certificates(path: &str) -> Result<Vec<CertificateDer<'static>>> {
    let certs = CertificateDer::pem_file_iter(path).map_err(|e| pem_error(path, e))?;
    let certs = certs.collect::<std::result::Result<Vec<_>, _>>().map_err(|e| pem_error(path, e))?;
    if certs.is_empty() {
        return Err(Error::new(format!("No certificate in {path}")));
    }
    Ok(certs)
}

// The client identity (mutual TLS), when a certificate file is set. Both files, or none.
fn identity(tls: &Tls) -> Result<Option<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)>> {
    match (tls.cert_file.is_empty(), tls.key_file.is_empty()) {
        (true, true) => Ok(None),
        (false, false) => {
            let key = PrivateKeyDer::from_pem_file(&tls.key_file).map_err(|e| pem_error(&tls.key_file, e))?;
            Ok(Some((certificates(&tls.cert_file)?, key)))
        }
        _ => Err(Error::new("Set both the client certificate and its key file, or neither")),
    }
}

// The CAs that server certificates are checked against: the CA file, else the public roots (Mozilla's)
fn roots(tls: &Tls) -> Result<RootCertStore> {
    let mut store = RootCertStore::empty();
    if tls.ca_file.is_empty() {
        store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    } else {
        for cert in certificates(&tls.ca_file)? {
            store.add(cert).map_err(|e| Error::new(format!("Invalid CA certificate in {}: {e}", tls.ca_file)))?;
        }
    }
    Ok(store)
}

// The rustls configuration of a PostgreSQL connection, None when the connection is not encrypted
pub fn postgres(tls: &Tls) -> Result<Option<Arc<ClientConfig>>> {
    if tls.mode == TlsMode::Off {
        return Ok(None);
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::new(e.to_string()))?;
    let builder = match tls.mode {
        TlsMode::VerifyFull => builder.with_root_certificates(roots(tls)?),
        _ => builder.dangerous().with_custom_certificate_verifier(Arc::new(AcceptAll(provider))),
    };
    let config = match identity(tls)? {
        Some((certs, key)) => builder.with_client_auth_cert(certs, key).map_err(|e| Error::new(e.to_string()))?,
        None => builder.with_no_client_auth(),
    };
    Ok(Some(Arc::new(config)))
}

// The SSL options of a MariaDB / MySQL connection to `host` (the name its certificate is checked against), None when
// the connection is not encrypted
pub fn mysql(tls: &Tls, host: &str) -> Result<Option<mysql_async::SslOpts>> {
    use mysql_async::{ClientIdentity, SslOpts};
    let path = |p: &str| std::path::PathBuf::from(p).into();
    let mut opts = match tls.mode {
        TlsMode::Off => return Ok(None),
        TlsMode::Require => SslOpts::default().with_danger_accept_invalid_certs(true).with_danger_skip_domain_validation(true),
        TlsMode::VerifyFull => {
            let mut o = SslOpts::default();
            if !tls.ca_file.is_empty() {
                o = o.with_root_certs(vec![path(&tls.ca_file)]);
            }
            o
        }
    };
    // over an SSH tunnel the connection goes to 127.0.0.1: the certificate is still that of the real host
    opts = opts.with_danger_tls_hostname_override(Some(host.to_string()));
    if identity(tls)?.is_some() {
        let identity = ClientIdentity::new(path(&tls.cert_file), path(&tls.key_file));
        opts = opts.with_client_identity(Some(identity));
    }
    Ok(Some(opts))
}
