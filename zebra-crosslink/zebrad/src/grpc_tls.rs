//! TLS for lightwallet_server's gRPC.
//!
//! By default the node serves gRPC over TLS with a self-signed certificate for
//! [`DEFAULT_TLS_SERVER_NAME`], generated on first start and kept in the state directory. Wallets
//! get it, and the name to check it against, over STP discovery and pin it. The certificate also
//! names `localhost`, the loopback addresses and every address or name the node is configured
//! with (see [`self_signed_names`]), so a wallet given the certificate file can connect by URL to
//! any of them. The node does not know a public IP it is not configured with.
//!
//! An operator can configure their own certificate chain and key instead (e.g. Let's Encrypt).
//! Standard wallets then connect the usual way, by host name, trusting the system's roots.
//!
//! The server's sockets are nonblocking and driven by hand (see `lightwalletd`), so TLS is
//! driven by hand too: [`ConnSock`] puts a rustls server connection between the TCP socket and
//! nghttp2.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

/// The TLS server name of the node's self-signed certificate.
pub use crosslink_visualizer_link::DEFAULT_TLS_SERVER_NAME;

/// The directory in the state directory holding the self-signed certificate and its key.
pub const SELF_SIGNED_DIR: &str = "lightwallet_server_tls";

/// Plaintext and ciphertext rustls buffers per connection before `write` pushes back.
const TLS_BUFFER_LIMIT: usize = 256 * 1024;

/// The gRPC server's TLS setup, and what discovery tells wallets about it.
pub struct GrpcTls {
    pub server_config: Arc<rustls::ServerConfig>,
    /// The certificate a wallet pins as its trust anchor: the self-signed one, or the last
    /// certificate of the operator's chain (its issuer, when the file holds the chain).
    pub pinned_cert_der: Vec<u8>,
    /// The name to check the server's certificate against.
    pub server_name: String,
}

/// The names the self-signed certificate carries: [`DEFAULT_TLS_SERVER_NAME`], `localhost`, the
/// loopback addresses, then each of `configured` (addresses and host names the node is
/// configured with) once. Unspecified addresses (`0.0.0.0`, `::`) name nothing and are left out;
/// an IPv4-mapped IPv6 address is named as IPv4, which is how wallets dial it.
pub fn self_signed_names(configured: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let defaults = [DEFAULT_TLS_SERVER_NAME, "localhost", "127.0.0.1", "::1"];
    for name in defaults.iter().map(|n| n.to_string()).chain(configured.iter().cloned()) {
        let name = name.trim().trim_start_matches('[').trim_end_matches(']').to_owned();
        let name = match name.parse::<std::net::IpAddr>() {
            Ok(ip) if ip.is_unspecified() => continue,
            Ok(std::net::IpAddr::V6(v6)) => v6.to_ipv4_mapped().map_or(v6.to_string(), |v4| v4.to_string()),
            Ok(ip) => ip.to_string(),
            Err(_) => name.to_ascii_lowercase(),
        };
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The node's self-signed certificate and key in `state_dir/SELF_SIGNED_DIR`, made on first use
/// and made again when [`self_signed_names`] of `configured` changes (`names` there records them).
pub fn self_signed(state_dir: &Path, configured: &[String]) -> Result<GrpcTls, String> {
    let dir = state_dir.join(SELF_SIGNED_DIR);
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    let names_path = dir.join("names");
    let names = self_signed_names(configured);
    let names_text = names.join("\n") + "\n";
    let names_on_disk = std::fs::read_to_string(&names_path).ok();
    if !cert_path.exists() || !key_path.exists() || names_on_disk.as_deref() != Some(names_text.as_str()) {
        let mut params = rcgen::CertificateParams::new(names.clone())
            .map_err(|e| format!("self-signed certificate parameters: {e}"))?;
        params.distinguished_name = rcgen::DistinguishedName::new();
        params.distinguished_name.push(rcgen::DnType::CommonName, DEFAULT_TLS_SERVER_NAME);
        params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let key = rcgen::KeyPair::generate().map_err(|e| format!("self-signed certificate key: {e}"))?;
        let cert = params.self_signed(&key).map_err(|e| format!("self-signed certificate: {e}"))?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        crate::crosslink_special::write_private(&key_path, key.serialize_pem().as_bytes())
            .map_err(|e| format!("{}: {e}", key_path.display()))?;
        std::fs::write(&cert_path, cert.pem()).map_err(|e| format!("{}: {e}", cert_path.display()))?;
        std::fs::write(&names_path, &names_text).map_err(|e| format!("{}: {e}", names_path.display()))?;
        tracing::info!("lightwallet_server: generated a self-signed TLS certificate for {} in {}",
                       names.join(", "), dir.display());
    }
    from_files(&cert_path, &key_path, DEFAULT_TLS_SERVER_NAME)
}

/// The operator's certificate chain (PEM, leaf first) and private key (PEM), for `server_name`.
pub fn from_files(cert_path: &Path, key_path: &Path, server_name: &str) -> Result<GrpcTls, String> {
    let chain = CertificateDer::pem_file_iter(cert_path)
        .and_then(|certs| certs.collect::<Result<Vec<_>, _>>())
        .map_err(|e| format!("TLS certificate {}: {e}", cert_path.display()))?;
    let pinned_cert_der = chain
        .last()
        .ok_or_else(|| format!("TLS certificate {}: no certificate in it", cert_path.display()))?
        .to_vec();
    let key = PrivateKeyDer::from_pem_file(key_path).map_err(|e| format!("TLS key {}: {e}", key_path.display()))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    if let Err(e) = check_as_pinned(&chain, &pinned_cert_der, server_name, provider.clone()) {
        tracing::warn!(
            "lightwallet_server: wallets discovering this node over STP trust the last certificate in {} \
             and check the server's for {server_name:?}, and that fails ({e}); when the file holds only \
             the server's certificate, append its issuer's (a full chain)",
            cert_path.display()
        );
    }
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS: {e}"))?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|e| format!("TLS certificate {} with key {}: {e}", cert_path.display(), key_path.display()))?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(GrpcTls { server_config: Arc::new(config), pinned_cert_der, server_name: server_name.to_owned() })
}

/// Whether `chain` passes the check a wallet that pinned `pinned` from discovery makes.
fn check_as_pinned(
    chain: &[CertificateDer<'static>],
    pinned: &[u8],
    server_name: &str,
    provider: Arc<rustls::crypto::CryptoProvider>,
) -> Result<(), String> {
    use rustls::client::danger::ServerCertVerifier;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(pinned.to_vec())).map_err(|e| e.to_string())?;
    let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .map_err(|e| e.to_string())?;
    let name = rustls::pki_types::ServerName::try_from(server_name.to_owned()).map_err(|e| e.to_string())?;
    let (leaf, intermediates) = chain.split_first().ok_or("no certificate")?;
    verifier
        .verify_server_cert(leaf, intermediates, &name, &[], rustls::pki_types::UnixTime::now())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The operator's files as configured, or the self-signed default for `self_signed_names` (with
/// `server_name`, when set) beside the defaults.
pub fn configured(
    cert: Option<&PathBuf>,
    key: Option<&PathBuf>,
    server_name: Option<&String>,
    state_dir: &Path,
    self_signed_names: &[String],
) -> Result<GrpcTls, String> {
    match (cert, key) {
        (None, None) => {
            let mut names = self_signed_names.to_vec();
            names.extend(server_name.cloned());
            self_signed(state_dir, &names)
        }
        (Some(cert), Some(key)) => {
            let name = server_name.ok_or(
                "lightwalletd.tls_cert_file needs lightwalletd.tls_server_name: \
                 the DNS name the certificate is for, which wallets check it against",
            )?;
            from_files(cert, key, name)
        }
        _ => Err("set both lightwalletd.tls_cert_file and lightwalletd.tls_key_file, or neither"
            .to_owned()),
    }
}

/// A gRPC connection's socket: plain, or TLS over it. Nonblocking either way: `read` and
/// `write` return `WouldBlock` when they cannot go on.
pub enum ConnSock {
    Plain(TcpStream),
    Tls(Box<(rustls::ServerConnection, TcpStream)>),
}

impl ConnSock {
    pub fn new(sock: TcpStream, tls: Option<&Arc<rustls::ServerConfig>>) -> io::Result<ConnSock> {
        Ok(match tls {
            None => ConnSock::Plain(sock),
            Some(config) => {
                let mut tls = rustls::ServerConnection::new(config.clone()).map_err(io::Error::other)?;
                tls.set_buffer_limit(Some(TLS_BUFFER_LIMIT));
                ConnSock::Tls(Box::new((tls, sock)))
            }
        })
    }

    /// Sends what rustls has ready to send, until the socket would block.
    fn flush_tls(tls: &mut rustls::ServerConnection, sock: &mut TcpStream) -> io::Result<()> {
        while tls.wants_write() {
            if tls.write_tls(sock)? == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
        }
        Ok(())
    }

    fn flush_ignoring_block(tls: &mut rustls::ServerConnection, sock: &mut TcpStream) -> io::Result<()> {
        match Self::flush_tls(tls, sock) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(()),
            other => other,
        }
    }
}

impl Read for ConnSock {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let (tls, sock) = match self {
            ConnSock::Plain(sock) => return sock.read(buf),
            ConnSock::Tls(both) => (&mut both.0, &mut both.1),
        };
        loop {
            // Plaintext already decrypted goes first; Ok(0) here is the peer's close_notify.
            match tls.reader().read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
            // Handshake replies and anything still queued, before waiting on the peer.
            Self::flush_ignoring_block(tls, sock)?;
            if tls.read_tls(sock)? == 0 {
                return Ok(0);
            }
            if let Err(e) = tls.process_new_packets() {
                // Tell the peer why (the alert), then give up on the connection.
                let _ = Self::flush_tls(tls, sock);
                return Err(io::Error::new(io::ErrorKind::InvalidData, e));
            }
            Self::flush_ignoring_block(tls, sock)?;
        }
    }
}

impl Write for ConnSock {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let (tls, sock) = match self {
            ConnSock::Plain(sock) => return sock.write(data),
            ConnSock::Tls(both) => (&mut both.0, &mut both.1),
        };
        Self::flush_ignoring_block(tls, sock)?;
        let n = tls.writer().write(data)?;
        Self::flush_ignoring_block(tls, sock)?;
        if n == 0 && !data.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            ConnSock::Plain(sock) => sock.flush(),
            ConnSock::Tls(both) => Self::flush_tls(&mut both.0, &mut both.1),
        }
    }
}
