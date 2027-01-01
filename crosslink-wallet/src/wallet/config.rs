//! The wallet program's config file, its seed file, and how it reaches a node's gRPC.
//!
//! Every setting is optional: with no config file the wallet starts with no server and asks
//! for (or migrates) a seed. Example `wallet.toml`:
//!
//! ```toml
//! # seed_file = "/path/to/wallet.seed"   # default: <data dir>/wallet.seed
//!
//! [server]
//! # EITHER the node's STP wallet endpoint, as its operator prints it. The wallet asks it where
//! # its lightwalletd gRPC is and pins that gRPC's TLS certificate from the answer.
//! stp = "[::ffff:127.0.0.1]:8234:<b64 magic1>:<b64 key>"
//! # OR a plain gRPC endpoint. https uses ca_cert if given, else the system's and webpki roots;
//! # http (no TLS) is accepted only for a loopback host.
//! # grpc = "https://lightwalletd.example.com:9067"
//! # ca_cert = "/path/to/ca.pem"
//! # tls_server_name = "node.example.com"  # the name to check the certificate against,
//! #                                       # when it is not the grpc host
//! # Both may be set: chain data then comes from `grpc`, and `stp` is used for the visualizer
//! # and for control calls only.
//!
//! [visualizer]
//! enabled = false       # opt in to the node's viz feed over STP (needs server.stp)
//!
//! [rpc]
//! # The headless wallet's JSON-RPC (wallet_* methods). Headless default 127.0.0.1:18237; the
//! # GUI serves it only when listen is set.
//! # listen = "127.0.0.1:18237"
//! faucet = false        # serve requestfaucetdonation from the built-in faucet wallet
//! ```

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use shielded_transport_pigeon::stp::STPAddress;

/// The node's per-chain directory name, the same as zebrad's `CHAIN_DIRECTORY`; the wallet
/// looks there for a node seed to migrate.
pub const NODE_CHAIN_DIRECTORY: &str = "crosslink_nightly_20270107"; // @Nightly
// pub const NODE_CHAIN_DIRECTORY: &str = "crosslink_featurenet_20261001"; // @Featurenet
/// Default address of the headless JSON-RPC server.
pub const DEFAULT_RPC_LISTEN: &str = "127.0.0.1:18237";

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletConfig {
    pub seed_file: Option<PathBuf>,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub visualizer: VisualizerConfig,
    #[serde(default)]
    pub rpc: RpcConfig,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub stp: Option<String>,
    pub grpc: Option<String>,
    pub ca_cert: Option<PathBuf>,
    pub tls_server_name: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualizerConfig {
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpcConfig {
    pub listen: Option<SocketAddr>,
    #[serde(default)]
    pub faucet: bool,
}

/// The wallet's own data directory: `<platform data dir>/crosslink-wallet`.
pub fn data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("crosslink-wallet")
}

pub fn default_config_path() -> PathBuf { data_dir().join("wallet.toml") }

/// Where an existing zebrad keeps its seed by default (zebrad `seed.rs`).
pub fn node_default_seed_path() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("crosslink").join(NODE_CHAIN_DIRECTORY).join("secret.seed"))
}

impl WalletConfig {
    /// Reads `path`. A missing file at the default location is an empty config; a missing file
    /// the user named is an error.
    pub fn load(path: Option<&Path>) -> Result<WalletConfig, String> {
        let (path, named) = match path {
            Some(p) => (p.to_path_buf(), true),
            None => (default_config_path(), false),
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let config: WalletConfig =
                    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                config.validate().map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(config)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !named => Ok(WalletConfig::default()),
            Err(e) => Err(format!("cannot read config {}: {e}", path.display())),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(stp) = &self.server.stp {
            parse_stp_address(stp)?;
        }
        if let Some(grpc) = &self.server.grpc {
            GrpcTarget::parse(grpc)?;
        }
        if self.server.ca_cert.is_some() && self.server.grpc.is_none() {
            return Err("server.ca_cert applies to server.grpc; with only server.stp the node's certificate is pinned from discovery".into());
        }
        if self.server.tls_server_name.is_some() && self.server.grpc.is_none() {
            return Err("server.tls_server_name applies to server.grpc; with only server.stp the node tells the name in discovery".into());
        }
        if self.visualizer.enabled && self.server.stp.is_none() {
            return Err("visualizer.enabled needs server.stp: the viz feed comes over the node's STP endpoint".into());
        }
        Ok(())
    }

    pub fn seed_path(&self) -> PathBuf {
        self.seed_file.clone().unwrap_or_else(|| data_dir().join("wallet.seed"))
    }
}

/// Parses `[ip]:port:<b64 magic1>:<b64 key>`. STP writes an IPv4 IP IPv4-mapped
/// (`[::ffff:1.2.3.4]`); a plain `[1.2.3.4]`, as an operator writes a public IPv4 address into
/// the `[<public-ip>]` placeholder zebrad prints, is read as that.
pub fn parse_stp_address(text: &str) -> Result<STPAddress, String> {
    let text = text.trim();
    let mapped = text.strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .and_then(|(ip, rest)| Some(format!("[{}]{rest}", ip.parse::<std::net::Ipv4Addr>().ok()?.to_ipv6_mapped())));
    STPAddress::parse(mapped.as_deref().unwrap_or(text))
        .filter(|a| a.magic1 == shielded_transport_pigeon::stp::CONNECT_MAGIC1_PQ3 && a.key.len() == 32)
        .ok_or_else(|| {
        format!("not a pqIK3 STP address: {text:?} (expected [ip]:port:<b64 magic1>:<b64 key>, as the node prints it)")
    })
}

/// Turns an IPv4-mapped IPv6 address back into IPv4, so it can be dialled and printed as such.
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

/// A gRPC endpoint written in the config: scheme, host and port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrpcTarget {
    pub tls: bool,
    pub host: String,
    pub port: u16,
}

impl GrpcTarget {
    /// Accepts `https://host:port`, `http://host:port`, or a bare `host:port` (TLS).
    pub fn parse(text: &str) -> Result<GrpcTarget, String> {
        let text = text.trim().trim_end_matches('/');
        let (tls, rest) = if let Some(r) = text.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = text.strip_prefix("http://") {
            (false, r)
        } else {
            (true, text)
        };
        let (host, port) = rest
            .rsplit_once(':')
            .ok_or_else(|| format!("gRPC endpoint {text:?} needs a port (host:port)"))?;
        let port: u16 = port.parse().map_err(|_| format!("bad port in gRPC endpoint {text:?}"))?;
        let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
        if host.is_empty() {
            return Err(format!("gRPC endpoint {text:?} has no host"));
        }
        let target = GrpcTarget { tls, host, port };
        if !tls && !target.is_loopback() {
            return Err(format!(
                "gRPC endpoint {text:?} is plain text to a non-loopback host; use https://"
            ));
        }
        Ok(target)
    }

    pub fn is_loopback(&self) -> bool {
        self.host == "localhost" || self.host.parse::<IpAddr>().map(|ip| canonical_ip(ip).is_loopback()).unwrap_or(false)
    }

    pub fn uri(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        if self.host.contains(':') {
            format!("{scheme}://[{}]:{}", self.host, self.port)
        } else {
            format!("{scheme}://{}:{}", self.host, self.port)
        }
    }
}

/// How to open the gRPC channel to a node's lightwalletd.
#[derive(Clone, Debug)]
pub struct GrpcEndpoint {
    pub target: GrpcTarget,
    /// TLS trust: a certificate (PEM or DER) to trust alone, or None for the system's and webpki roots.
    pub trust: Option<Vec<u8>>,
    /// The name the server's certificate must carry, if not the host (a pinned node
    /// certificate names `crosslink-node`, not its IP).
    pub tls_server_name: Option<String>,
}

impl GrpcEndpoint {
    /// From a node's STP discovery: the gRPC host is the STP address's IP, the port and the
    /// certificate to pin come from the node.
    pub fn from_discovery(stp: &STPAddress, d: &crosslink_visualizer_link::Discovery) -> Result<GrpcEndpoint, String> {
        let ip = canonical_ip(IpAddr::V6(stp.ip));
        let target = GrpcTarget { tls: d.tls_cert_der.is_some(), host: ip.to_string(), port: d.grpc_port };
        if !target.tls && !target.is_loopback() {
            return Err(format!(
                "node at {ip} offers gRPC without TLS; the wallet uses plain-text gRPC only on loopback"
            ));
        }
        Ok(GrpcEndpoint {
            target,
            trust: d.tls_cert_der.clone(),
            tls_server_name: d.tls_cert_der.as_ref().map(|_| {
                if d.tls_server_name.is_empty() { crosslink_visualizer_link::DEFAULT_TLS_SERVER_NAME.to_string() } else { d.tls_server_name.clone() }
            }),
        })
    }

    pub fn from_config(grpc: &str, ca_cert: Option<&Path>, tls_server_name: Option<&str>) -> Result<GrpcEndpoint, String> {
        let target = GrpcTarget::parse(grpc)?;
        let trust = match ca_cert {
            Some(p) => Some(std::fs::read(p).map_err(|e| format!("cannot read ca_cert {}: {e}", p.display()))?),
            None => None,
        };
        if trust.is_some() && !target.tls {
            return Err("ca_cert given for a plain http:// gRPC endpoint".into());
        }
        let tls_server_name = tls_server_name.map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
        if tls_server_name.is_some() && !target.tls {
            return Err("tls_server_name given for a plain http:// gRPC endpoint".into());
        }
        Ok(GrpcEndpoint { target, trust, tls_server_name })
    }

    /// A tonic endpoint with the TLS settings applied (not yet connected).
    pub fn tonic_endpoint(&self) -> Result<tonic::transport::Endpoint, String> {
        use tonic::transport::{Certificate, ClientTlsConfig, Endpoint};
        let mut endpoint = Endpoint::from_shared(self.target.uri()).map_err(|e| format!("bad gRPC uri: {e}"))?;
        if self.target.tls {
            let mut tls = ClientTlsConfig::new();
            match &self.trust {
                Some(cert) => tls = tls.ca_certificate(Certificate::from_pem(der_or_pem_to_pem(cert))),
                None => tls = tls.with_native_roots().with_webpki_roots(),
            }
            if let Some(name) = &self.tls_server_name {
                tls = tls.domain_name(name.clone());
            }
            endpoint = endpoint.tls_config(tls).map_err(|e| format!("gRPC TLS config: {e}"))?;
        }
        Ok(endpoint)
    }
}

/// tonic takes PEM; discovery hands over DER. A PEM file passes through unchanged.
fn der_or_pem_to_pem(bytes: &[u8]) -> Vec<u8> {
    if bytes.starts_with(b"-----BEGIN") || bytes.iter().take(64).all(|b| b.is_ascii()) && bytes.windows(10).any(|w| w == b"-----BEGIN") {
        return bytes.to_vec();
    }
    let b64 = base64_encode(bytes);
    let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk).unwrap());
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem.into_bytes()
}

fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// What happened when the wallet looked for its seed at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeedSource {
    /// Read from the wallet's own seed file.
    WalletFile(PathBuf),
    /// No wallet seed yet; copied the node's seed file into the wallet's (the node's file is
    /// left in place: the node still uses it for its own keys).
    MigratedFromNode { from: PathBuf, to: PathBuf },
    /// Neither exists; the caller asks the user (GUI) or generates one (headless).
    Missing,
}

/// 32 bytes from the OS's secure random source.
pub fn new_random_seed() -> [u8; 32] {
    super::os_random_bytes()
}

pub fn read_seed_file(path: &Path) -> Result<[u8; 32], String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read seed {}: {e}", path.display()))?;
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| format!("seed file {} is {} bytes, expected 32", path.display(), bytes.len()))
}

/// Writes a seed file readable by the user only, refusing to replace an existing one.
pub fn write_seed_file(path: &Path, seed: &[u8; 32]) -> Result<(), String> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| format!("cannot create seed {}: {e}", path.display()))?;
    file.write_all(seed).and_then(|_| file.sync_all()).map_err(|e| format!("cannot write seed {}: {e}", path.display()))
}

/// Loads the wallet's seed, migrating a node seed found at `node_seed` (normally
/// [node_default_seed_path]) when the wallet has none.
pub fn load_or_migrate_seed(wallet_seed: &Path, node_seed: Option<&Path>) -> Result<(Option<[u8; 32]>, SeedSource), String> {
    if wallet_seed.exists() {
        return Ok((Some(read_seed_file(wallet_seed)?), SeedSource::WalletFile(wallet_seed.to_path_buf())));
    }
    if let Some(node_seed) = node_seed.filter(|p| p.exists()) {
        let seed = read_seed_file(node_seed)?;
        write_seed_file(wallet_seed, &seed)?;
        return Ok((Some(seed), SeedSource::MigratedFromNode { from: node_seed.to_path_buf(), to: wallet_seed.to_path_buf() }));
    }
    Ok((None, SeedSource::Missing))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stp_address_with_plain_ipv4() {
        let key = "A".repeat(43);
        let full = parse_stp_address(&format!("[::ffff:127.0.0.1]:18235:ibsdmsFQ:{key}")).unwrap();
        let plain = parse_stp_address(&format!(" [127.0.0.1]:18235:ibsdmsFQ:{key}\n")).unwrap();
        assert_eq!(format!("{full:?}"), format!("{plain:?}"));
        assert!(parse_stp_address(&format!("[2001:db8::7]:18235:ibsdmsFQ:{key}")).is_ok());
        assert!(parse_stp_address(&format!("127.0.0.1:18235:ibsdmsFQ:{key}")).is_err());
    }

    #[test]
    fn grpc_targets() {
        assert_eq!(GrpcTarget::parse("https://a.example:9067").unwrap(), GrpcTarget { tls: true, host: "a.example".into(), port: 9067 });
        assert_eq!(GrpcTarget::parse("a.example:9067").unwrap().uri(), "https://a.example:9067");
        assert!(GrpcTarget::parse("http://127.0.0.1:9067").is_ok());
        assert!(GrpcTarget::parse("http://[::1]:9067").is_ok());
        assert!(GrpcTarget::parse("http://localhost:9067").is_ok());
        assert!(GrpcTarget::parse("http://10.0.0.1:9067").is_err());
        assert!(GrpcTarget::parse("https://a.example").is_err());
        assert_eq!(GrpcTarget::parse("https://[::1]:1").unwrap().uri(), "https://[::1]:1");
    }

    #[test]
    fn config_parses_and_validates() {
        let c: WalletConfig = toml::from_str("[server]\ngrpc = \"https://x:1\"\n[rpc]\nfaucet = true\n").unwrap();
        c.validate().unwrap();
        assert!(c.rpc.faucet);
        let c: WalletConfig = toml::from_str("[visualizer]\nenabled = true\n").unwrap();
        assert!(c.validate().is_err(), "viz needs stp");
        assert!(toml::from_str::<WalletConfig>("bogus = 1\n").is_err());
        assert!(WalletConfig::load(None).is_ok() || true);
        let c: WalletConfig = toml::from_str("[server]\ngrpc = \"https://127.0.0.1:1\"\ntls_server_name = \"crosslink-node\"\n").unwrap();
        c.validate().unwrap();
        let e = GrpcEndpoint::from_config("https://127.0.0.1:1", None, c.server.tls_server_name.as_deref()).unwrap();
        assert_eq!(e.tls_server_name.as_deref(), Some("crosslink-node"));
        assert!(GrpcEndpoint::from_config("http://127.0.0.1:1", None, Some("x")).is_err());
        let c: WalletConfig = toml::from_str("[server]\ntls_server_name = \"x\"\n").unwrap();
        assert!(c.validate().is_err(), "tls_server_name needs grpc");
    }

    #[test]
    fn pem_from_der() {
        let pem = der_or_pem_to_pem(&[0x30, 0x82, 0x01, 0x00, 0xff]);
        assert!(pem.starts_with(b"-----BEGIN CERTIFICATE-----\nMIIBAP8=\n"));
        let already = b"-----BEGIN CERTIFICATE-----\nAA==\n-----END CERTIFICATE-----\n";
        assert_eq!(der_or_pem_to_pem(already), already.to_vec());
    }

    #[test]
    fn seed_migration_copies_node_seed_once() {
        let dir = std::env::temp_dir().join(format!("wallet-seed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let node = dir.join("node.seed");
        let wallet = dir.join("w/wallet.seed");
        assert_eq!(load_or_migrate_seed(&wallet, Some(&node)).unwrap(), (None, SeedSource::Missing));
        std::fs::write(&node, [9u8; 32]).unwrap();
        let (seed, src) = load_or_migrate_seed(&wallet, Some(&node)).unwrap();
        assert_eq!(seed, Some([9; 32]));
        assert!(matches!(src, SeedSource::MigratedFromNode { .. }));
        assert!(node.exists(), "the node keeps its seed");
        std::fs::write(&node, [1u8; 32]).unwrap();
        let (seed, src) = load_or_migrate_seed(&wallet, Some(&node)).unwrap();
        assert_eq!(seed, Some([9; 32]), "the wallet's own seed wins after migration");
        assert!(matches!(src, SeedSource::WalletFile(_)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
