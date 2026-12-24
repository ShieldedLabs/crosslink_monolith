//! A finalizer's cold key, signing offline (post-quantum plan, "Cold-key custody API"). It reads a
//! cold sign request a node prepared, shows a person what it asks, and writes the response for
//! the node to complete. It holds no node or network code: requests and responses travel as
//! files, on whatever carries them.
//!
//! ```text
//! crosslink-cold-signer show    REQUEST
//! crosslink-cold-signer sign    (--cold-seed FILE | --node-secret FILE) --salt FILE
//!                               --request FILE --response FILE [--yes]
//! crosslink-cold-signer convert --node-secret FILE --key-version N --chain HEX --bond-key HEX
//!                               --amount-zats N --last-conversion HEX --signature FILE [--yes]
//! crosslink-cold-signer address (--cold-seed FILE | --node-secret FILE) --chain HEX
//!                               --network mainnet|testnet|regtest
//! ```
//!
//! A seed or secret file holds 32 bytes, raw or as 64 hex characters. `--node-secret` is a node's
//! finalizer secret, from which its cold seed derives (`zcash_primitives::bft::hot_key::
//! node_cold_seed`), for a node whose cold key is derived that way. The salt file is BLINCS's
//! salt state, re-initialised before the signature (made if missing; private to the user).
//! `sign` shows the request's summary and signs only once the person types `yes`, or with `--yes`.
//!
//! `convert` authorizes one conversion of the finalizer's rewards into a bond, with the node's hot
//! key: `--key-version` is the version that the finalizer last published.
//! `--bond-key` comes from the wallet's `wallet_prepare_conversion`, and `--last-conversion` from
//! the node's `getfinalizerrewardbalance`, each as printed there. The file it writes holds the
//! `finalizer_signature` of the wallet's `ConvertFinalizerRewardSigned`, as hex.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use zcash_primitives::bft::cold_sign::{ColdSignRequest, ColdSigner, SeedColdSigner};
use zcash_primitives::bft::hot_key::{node_cold_seed, node_hot_key_seed, NODE_HOT_KEY_SCHEME};
use zcash_primitives::bft::{scheme::SecretKey, sign_finalizer_reward_conversion, BondKey, FinalizerAddress};
use zcash_primitives::transaction::TxId;
use zcash_protocol::consensus::NetworkType;

const USAGE: &str = "usage:
  crosslink-cold-signer show    REQUEST
  crosslink-cold-signer sign    (--cold-seed FILE | --node-secret FILE) --salt FILE --request FILE --response FILE [--yes]
  crosslink-cold-signer convert --node-secret FILE --key-version N --chain HEX --bond-key HEX --amount-zats N --last-conversion HEX --signature FILE [--yes]
  crosslink-cold-signer address (--cold-seed FILE | --node-secret FILE) --chain HEX --network mainnet|testnet|regtest";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("crosslink-cold-signer: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some((command, rest)) = args.split_first() else {
        return Err(USAGE.to_owned());
    };
    match command.as_str() {
        "show" => {
            let [request] = rest else { return Err(USAGE.to_owned()) };
            let request = read_request(Path::new(request))?;
            println!("{}", request.summary());
            Ok(())
        }
        "sign" => sign(&Options::parse(rest, &["--yes"])?),
        "convert" => convert(&Options::parse(rest, &["--yes"])?),
        "address" => address(&Options::parse(rest, &[])?),
        _ => Err(USAGE.to_owned()),
    }
}

/// `--name value` pairs, and the flags among `flags` that stand alone.
struct Options {
    values: Vec<(String, String)>,
    flags: Vec<String>,
}

impl Options {
    fn parse(args: &[String], flags: &[&str]) -> Result<Options, String> {
        let mut options = Options { values: Vec::new(), flags: Vec::new() };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if flags.contains(&arg.as_str()) {
                options.flags.push(arg.clone());
            } else if arg.starts_with("--") {
                let value = args.next().ok_or_else(|| format!("{arg} needs a value\n{USAGE}"))?;
                options.values.push((arg.clone(), value.clone()));
            } else {
                return Err(format!("unexpected argument {arg}\n{USAGE}"));
            }
        }
        Ok(options)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.values.iter().find(|(held, _)| held == name).map(|(_, value)| value.as_str())
    }

    fn required(&self, name: &str) -> Result<&str, String> {
        self.get(name).ok_or_else(|| format!("{name} is required\n{USAGE}"))
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|held| held == name)
    }

    fn chain_id(&self) -> Result<[u8; 32], String> {
        let mut chain_id = [0u8; 32];
        hex::decode_to_slice(self.required("--chain")?, &mut chain_id).map_err(|_| "--chain is the chain's genesis block hash, as 64 hex characters".to_owned())?;
        Ok(chain_id)
    }

    /// The cold seed: given, or derived from a node's finalizer secret.
    fn cold_seed(&self) -> Result<[u8; 32], String> {
        match (self.get("--cold-seed"), self.get("--node-secret")) {
            (Some(path), None) => read_32(Path::new(path)),
            (None, Some(path)) => Ok(node_cold_seed(&read_32(Path::new(path))?)),
            _ => Err(format!("give one of --cold-seed and --node-secret\n{USAGE}")),
        }
    }
}

/// 32 bytes from a file, raw or as 64 hex characters (surrounding whitespace ignored).
fn read_32(path: &Path) -> Result<[u8; 32], String> {
    let bytes = std::fs::read(path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    if let Ok(raw) = <[u8; 32]>::try_from(bytes.as_slice()) {
        return Ok(raw);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| format!("{} is neither 32 bytes nor 64 hex characters", path.display()))?;
    let mut out = [0u8; 32];
    hex::decode_to_slice(text.trim(), &mut out).map_err(|_| format!("{} is neither 32 bytes nor 64 hex characters", path.display()))?;
    Ok(out)
}

fn read_request(path: &Path) -> Result<ColdSignRequest, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    ColdSignRequest::from_bytes(&bytes).ok_or_else(|| format!("{} is not a cold sign request", path.display()))
}

fn sign(options: &Options) -> Result<(), String> {
    let cold_seed = options.cold_seed()?;
    let salt = PathBuf::from(options.required("--salt")?);
    let request = read_request(Path::new(options.required("--request")?))?;
    let response_path = Path::new(options.required("--response")?);
    // Refused before the person is asked: they are shown only requests this key would sign.
    request.check().map_err(|error| format!("the request is refused: {error}"))?;

    println!("{}", request.summary());
    ask(options, "Sign this with the cold key? Type yes to sign: ")?;

    let signer = SeedColdSigner::new(cold_seed, salt);
    let response = signer.sign_request(&request).map_err(|error| format!("not signed: {error}"))?;
    write_whole(response_path, &response.to_bytes())?;
    println!("signed; the response is in {}", response_path.display());
    Ok(())
}

/// Goes on once the person types `yes`, or at once with `--yes`.
fn ask(options: &Options, question: &str) -> Result<(), String> {
    if options.flag("--yes") {
        return Ok(());
    }
    print!("{question}");
    std::io::stdout().flush().map_err(|error| error.to_string())?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).map_err(|error| error.to_string())?;
    if answer.trim() != "yes" {
        return Err("not signed".to_owned());
    }
    Ok(())
}

fn convert(options: &Options) -> Result<(), String> {
    let node_secret = read_32(Path::new(options.required("--node-secret")?))?;
    let key_version: u32 = options.required("--key-version")?.parse().map_err(|_| "--key-version is a hot key's version, a whole number".to_owned())?;
    let chain_id = options.chain_id()?;
    let bond_key: BondKey = options.required("--bond-key")?.parse().map_err(|_| "--bond-key is 64 hex characters, as wallet_prepare_conversion prints it".to_owned())?;
    let amount_zats: u64 = options.required("--amount-zats")?.parse().map_err(|_| "--amount-zats is a whole number of zatoshis".to_owned())?;
    let mut last_conversion = [0u8; 32];
    hex::decode_to_slice(options.required("--last-conversion")?, &mut last_conversion)
        .map_err(|_| "--last-conversion is 64 hex characters, as getfinalizerrewardbalance prints it".to_owned())?;
    // A txid is printed with its bytes reversed.
    last_conversion.reverse();
    let last_conversion = TxId::from_bytes(last_conversion);
    let signature_path = Path::new(options.required("--signature")?);

    let cold = SeedColdSigner::new(node_cold_seed(&node_secret), PathBuf::new());
    let finalizer = FinalizerAddress::of(&cold.identity_on(&chain_id)).identity(&chain_id);
    println!(
        "Convert finalizer rewards into a bond\n  chain            {}\n  finalizer        {finalizer}\n  hot key version  {key_version}\n  bond key         {bond_key}\n  amount           {amount_zats} zats\n  last conversion  {last_conversion}",
        hex::encode(chain_id),
    );
    ask(options, "Sign this with the hot key? Type yes to sign: ")?;

    let hot_key = SecretKey::derive(NODE_HOT_KEY_SCHEME, &node_hot_key_seed(&node_secret), key_version).map_err(|error| format!("the hot key does not derive: {error:?}"))?;
    let signature = sign_finalizer_reward_conversion(&hot_key, &chain_id, finalizer, &bond_key, amount_zats, last_conversion)
        .map_err(|error| format!("not signed: {error:?}"))?;
    write_whole(signature_path, hex::encode(signature.as_bytes()).as_bytes())?;
    println!("signed; the signature is in {}", signature_path.display());
    Ok(())
}

fn address(options: &Options) -> Result<(), String> {
    let cold_seed = options.cold_seed()?;
    let chain_id = options.chain_id()?;
    let network = match options.required("--network")? {
        "mainnet" => NetworkType::Main,
        "testnet" => NetworkType::Test,
        "regtest" => NetworkType::Regtest,
        other => return Err(format!("unknown network {other}\n{USAGE}")),
    };
    let signer = SeedColdSigner::new(cold_seed, PathBuf::new());
    println!("{}", FinalizerAddress::of(&signer.identity_on(&chain_id)).encode(network));
    Ok(())
}

/// Writes `bytes` to `path` under another name first, then renames it, so a reader never sees
/// part of it.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".partial");
    std::fs::write(&temporary, bytes).map_err(|error| format!("writing {}: {error}", path.display()))?;
    std::fs::rename(&temporary, path).map_err(|error| format!("writing {}: {error}", path.display()))
}
