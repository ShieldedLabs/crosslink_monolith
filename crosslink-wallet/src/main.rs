//! crosslink-wallet: the Crosslink wallet program. Opens the wallet GUI, or with --headless runs
//! the same wallet engine without a window and serves its JSON-RPC. It reaches a Crosslink node
//! (zebrad) over lightwalletd gRPC, and optionally over the node's STP wallet endpoint for
//! discovery, the visualizer and node control. See src/wallet/config.rs for the config file.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crosslink_wallet::{gui, wallet};
use wallet::config::WalletConfig;

const USAGE: &str = "\
usage: crosslink-wallet [--headless] [--config FILE] [options]
       crosslink-wallet [--config FILE] [--stp ADDRESS] control COMMAND

control commands, each one call to the node over STP with this wallet's identity:
  set-mining on|off
  finalizer-pubkey
  prepare-hot-key VERSION REQUEST
                      write the node's cold sign request for its hot key VERSION's certificate
                      to the file REQUEST, for crosslink-cold-signer
  submit-cold-signed RESPONSE CERTIFICATE
                      give the node crosslink-cold-signer's response from the file RESPONSE and
                      write the certificate it completes to the file CERTIFICATE, as hex, for
                      wallet_staking_action's PublishHotKeyCertificate

  --headless          no window: run the wallet and its JSON-RPC server only
  --config FILE       config file (default: <data dir>/crosslink-wallet/wallet.toml, optional)
  --stp ADDRESS       node's STP wallet endpoint, [ip]:port:<b64 magic1>:<b64 key>  (server.stp)
  --grpc URL          node's lightwalletd gRPC, https://host:port or http://127.0.0.1:port (server.grpc)
  --ca-cert FILE      certificate (PEM or DER) to trust for --grpc instead of system roots (server.ca_cert)
  --tls-server-name NAME
                      name to check --grpc's certificate against, if not the URL's host (server.tls_server_name)
  --viz / --no-viz    visualizer feed from the node over STP on/off (visualizer.enabled)
  --rpc-listen ADDR   JSON-RPC listen address (rpc.listen; headless default 127.0.0.1:18237)
  --faucet            serve requestfaucetdonation from the built-in faucet wallet (rpc.faucet)
  --seed-file FILE    wallet seed file (seed_file)
";

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("crosslink-wallet: {message}");
    std::process::exit(2);
}

fn main() {
    if let Err(e) = zebra_logging::init(std::io::stderr) {
        fail(format!("cannot start logging: {e}"));
    }
    let mut args = std::env::args().skip(1);
    let mut headless = false;
    let mut config_path: Option<PathBuf> = None;
    let mut overrides: Vec<Box<dyn FnOnce(&mut WalletConfig)>> = Vec::new();
    let mut control: Option<Vec<String>> = None;
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().unwrap_or_else(|| fail(format!("{name} needs a value\n{USAGE}")));
        match arg.as_str() {
            "--headless" => headless = true,
            "--config" => config_path = Some(PathBuf::from(value("--config"))),
            "--stp" => { let v = value("--stp"); overrides.push(Box::new(move |c| c.server.stp = Some(v))) }
            "--grpc" => { let v = value("--grpc"); overrides.push(Box::new(move |c| c.server.grpc = Some(v))) }
            "--ca-cert" => { let v = value("--ca-cert"); overrides.push(Box::new(move |c| c.server.ca_cert = Some(v.into()))) }
            "--tls-server-name" => { let v = value("--tls-server-name"); overrides.push(Box::new(move |c| c.server.tls_server_name = Some(v))) }
            "--viz" => overrides.push(Box::new(|c| c.visualizer.enabled = true)),
            "--no-viz" => overrides.push(Box::new(|c| c.visualizer.enabled = false)),
            "--rpc-listen" => {
                let v = value("--rpc-listen");
                let addr = v.parse().unwrap_or_else(|_| fail(format!("--rpc-listen {v:?} is not ip:port")));
                overrides.push(Box::new(move |c| c.rpc.listen = Some(addr)))
            }
            "--faucet" => overrides.push(Box::new(|c| c.rpc.faucet = true)),
            "--seed-file" => { let v = value("--seed-file"); overrides.push(Box::new(move |c| c.seed_file = Some(v.into()))) }
            "control" => {
                control = Some(args.by_ref().collect());
                break;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return;
            }
            other => fail(format!("unknown argument {other:?}\n{USAGE}")),
        }
    }

    let mut config = WalletConfig::load(config_path.as_deref()).unwrap_or_else(|e| fail(e));
    for apply in overrides {
        apply(&mut config);
    }

    if let Some(words) = control {
        run_control(&config, &words);
        return;
    }

    let wallet_state = Arc::new(Mutex::new(wallet::WalletState::new()));
    let handle = wallet::app::start(config, wallet_state.clone(), !headless).unwrap_or_else(|e| fail(e));

    if headless {
        loop {
            std::thread::park();
        }
    }

    let link = handle.link.clone();
    let viz_feed = handle.link.map(|link| {
        let (gui_ends, feed) = gui::viz_channels();
        bridge_viz(link, feed);
        gui_ends
    });
    *gui::WINDOW_TITLE.lock().unwrap() = "Crosslink Wallet".to_string();
    let Some(window) = gui::open_window() else {
        fail("could not open a window (use --headless to run without one)");
    };
    gui::main_thread_run_program_ex(window, wallet_state, gui::FakeChain::None, viz_feed, || false);
    // The window closed: let the node free this connection now.
    if let Some(link) = link {
        link.disconnect();
    }
}

/// Serves the GUI's visualizer channels from the node link. Test
/// format files are handled here, on this machine: a file to load is read and sent to the node
/// (ControlCmd::LoadTestFormat), and serializing asks the node for its chain prefix
/// (ControlCmd::ExportChainPrefix) and writes it locally. Viewing a file still goes by path, so
/// it works only with a node on this machine.
fn bridge_viz(link: wallet::link::NodeLink, feed: gui::VizFeed) {
    use crosslink_visualizer_link::{ControlCmd, ControlResult};
    std::thread::Builder::new()
        .name("wallet-viz-bridge".into())
        .spawn(move || {
            let gui::VizFeed { requests, responses } = feed;
            link.set_viz_sink(responses);
            let timeout = std::time::Duration::from_secs(60);
            while let Ok(mut request) = requests.recv() {
                let load = std::mem::take(&mut request.load_instrs_path);
                if !load.is_empty() {
                    let link = link.clone();
                    std::thread::spawn(move || {
                        let result = std::fs::read(&load)
                            .map_err(|e| format!("cannot read {load}: {e}"))
                            .and_then(|bytes| link.control(ControlCmd::LoadTestFormat(bytes), timeout));
                        match result {
                            Ok(_) => println!("wallet: node loaded test format {load}"),
                            Err(e) => eprintln!("wallet: load test format {load}: {e}"),
                        }
                    });
                }
                let save = std::mem::take(&mut request.serialize_instrs_path);
                if !save.is_empty() {
                    let link = link.clone();
                    std::thread::spawn(move || match link.control(ControlCmd::ExportChainPrefix, timeout) {
                        Ok(ControlResult::ChainPrefix(bytes)) => match std::fs::write(&save, &bytes) {
                            Ok(()) => println!("wallet: wrote the node's chain prefix to {save}"),
                            Err(e) => eprintln!("wallet: cannot write {save}: {e}"),
                        },
                        Ok(_) => eprintln!("wallet: the node answered ExportChainPrefix with something else"),
                        Err(e) => eprintln!("wallet: export chain prefix: {e}"),
                    });
                }
                link.send_viz(request);
            }
        })
        .expect("viz bridge thread");
}

/// One node control call from the command line, with this wallet's STP identity: for
/// checking the node's allowlist, and for scripts.
fn run_control(config: &WalletConfig, words: &[String]) {
    use crosslink_visualizer_link::{ControlCmd, ControlResult};
    // Where the call's answer goes, for the calls whose answer is a file's content.
    let mut answer_file: Option<&str> = None;
    let cmd = match words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["set-mining", "on"] => ControlCmd::SetMining(true),
        ["set-mining", "off"] => ControlCmd::SetMining(false),
        ["finalizer-pubkey"] => ControlCmd::FinalizerPubKey,
        ["prepare-hot-key", version, request] => {
            let key_version = version.parse().unwrap_or_else(|_| fail(format!("{version:?} is not a hot key version")));
            answer_file = Some(request);
            ControlCmd::PrepareHotKeyCertificate { key_version }
        }
        ["submit-cold-signed", response, certificate] => {
            let bytes = std::fs::read(response).unwrap_or_else(|e| fail(format!("cannot read {response}: {e}")));
            answer_file = Some(certificate);
            ControlCmd::SubmitColdSigned(bytes)
        }
        _ => fail(format!("unknown control command {words:?}\n{USAGE}")),
    };
    let stp = config.server.stp.as_deref().unwrap_or_else(|| fail("control needs server.stp (or --stp)"));
    let address = wallet::config::parse_stp_address(stp).unwrap_or_else(|e| fail(e));
    let identity_seed = wallet::app::load_or_create_stp_identity(&wallet::app::stp_identity_path(config)).unwrap_or_else(|e| fail(e));
    let link = wallet::link::NodeLink::start(address, wallet::link::client_identity(&identity_seed));
    println!("wallet STP client key: {}", link.client_key());
    let result = link.control(cmd, std::time::Duration::from_secs(20));
    link.disconnect();
    let write = |path: &str, bytes: &[u8]| std::fs::write(path, bytes).unwrap_or_else(|e| fail(format!("cannot write {path}: {e}")));
    match (result, answer_file) {
        (Ok(ControlResult::FinalizerPubKey(key)), None) => println!("finalizer: {key}"),
        (Ok(ControlResult::ColdSignRequest(bytes)), Some(path)) => {
            write(path, &bytes);
            println!("cold sign request: {path}");
        }
        (Ok(ControlResult::HotKeyCertificate(bytes)), Some(path)) => {
            write(path, hex::encode(bytes).as_bytes());
            println!("hot-key certificate: {path}");
        }
        (Ok(ControlResult::Failed(reason)), _) => fail(reason),
        (Ok(result), _) => println!("{result:?}"),
        (Err(e), _) => fail(e),
    }
}
