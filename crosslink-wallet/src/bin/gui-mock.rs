use std::sync::{Arc, Mutex};

// Nothing calls into it: linking it is the point. cosmo-build's linker shim
// passes `--wrap` for the 123 libc entry points std uses, and cosmo-compat is
// what defines the matching `__wrap_*`. Without this the rlib is never
// referenced and the link fails on undefined `__wrap_mmap` and friends.
#[cfg(cosmo)]
extern crate cosmo_compat as _;

use crosslink_wallet::{gui, wallet};
use wallet::{WalletRosterMember, WalletTx, WalletTxKind};

/// The chain the mock node names, which finalizer addresses are checked against.
const MOCK_CHAIN_ID: [u8; 32] = [0x4d; 32];
/// Three finalizer addresses on [MOCK_CHAIN_ID]: each cold key hash, and the intent secret
/// `bft::identity::grind_intent_secret` finds for it with the hash as the cold seed. Ground once
/// here, not at start-up, where it would take a second.
const MOCK_ADDRESSES: [([u8; 32], [u8; 16]); 3] = [
    ([0xBB; 32], [75, 0, 14, 237, 239, 106, 139, 86, 106, 232, 204, 61, 211, 234, 149, 14]),
    ([0xAA; 32], [48, 91, 56, 242, 0, 38, 67, 6, 53, 254, 53, 64, 192, 87, 152, 237]),
    ([0x01; 32], [32, 216, 53, 180, 172, 211, 25, 49, 85, 153, 169, 98, 217, 12, 120, 8]),
];

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    zebra_logging::init(std::io::stderr)?;
    // gui-mock diff <dir> <dir> compares two scripted runs' screenshots; gui-mock --scene empty
    // starts with no mock data. GUI_DEV.md covers both.
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "diff" {
        let differ = gui::script::diff_dirs(std::path::Path::new(&args[2]), std::path::Path::new(&args[3]));
        std::process::exit((differ != 0) as i32);
    }
    if args.len() >= 3 && args[1] == "dup" {
        let min = args[2].parse::<usize>().ok();
        gui::script::duplicates(&args[if min.is_some() { 3 } else { 2 }..], min.unwrap_or(8));
        return Ok(());
    }
    let pace = args.iter().position(|a| a == "--pace").and_then(|i| args.get(i + 1)).and_then(|s| s.parse::<f64>().ok());
    let scene = args.iter().position(|a| a == "--scene").and_then(|i| args.get(i + 1)).map(|s| s.as_str()).unwrap_or("default");
    // "stalled" is the default wallet on a chain whose finality has stopped a day and more ago.
    // "syncing" and "syncing_claimed" are a node far behind its peers, with the target proven or
    // only claimed; "forked" is a node at its tip that has seen a heavier fork below finality, and
    // "stalled_forked" one whose finality has stopped, with a heavier fork past the reorg limit.
    let fake_chain = match scene {
        // "noviz" is the default wallet as the standalone crosslink-wallet shows it with its
        // visualizer off: linked to a node, node-only figures N/A.
        "default" | "noviz" => gui::FakeChain::Short,
        "stalled" => gui::FakeChain::Stalled,
        "stalled_forked" => gui::FakeChain::StalledForked,
        "syncing" => gui::FakeChain::SyncingProven,
        "syncing_claimed" => gui::FakeChain::SyncingClaimed,
        "forked" => gui::FakeChain::Forked,
        "empty" | "setup" => gui::FakeChain::None,
        _ => {
            eprintln!("unknown scene {:?}: expected default, stalled, stalled_forked, syncing, syncing_claimed, forked, empty, setup or noviz", scene);
            std::process::exit(2);
        }
    };

    let wallet_state: Arc<Mutex<wallet::WalletState>> = Arc::<Mutex::<wallet::WalletState>>::new(Mutex::<wallet::WalletState>::new(wallet::WalletState::new()));
    // The preview consumes no disk state, including after either setup action.
    // The harness's MINING toggle starts on, as zebrad's in-process one did.
    wallet_state.lock().unwrap().node.mining = scene != "noviz";
    if scene == "noviz" {
        let mut lock = wallet_state.lock().unwrap();
        lock.node.managed = true;
        lock.node.link_configured = true;
        lock.node.link_connected = true;
        lock.node.status = "Connected; syncing from http://127.0.0.1:18233".to_string();
    }
    let preview_request = (scene == "setup").then(|| std::cell::RefCell::new(wallet_state.lock().unwrap().request_seed(String::new())));
    if fake_chain != gui::FakeChain::None {
        let mut txs = vec![
            WalletTx::with_fake_data(WalletTxKind::Send, 100_000_000, 0, false, false, "Hello, world!", 0),
            WalletTx::with_fake_data(WalletTxKind::Receive, 0, 100_000_000, false, false, "Other things", 10),
            WalletTx::with_fake_data(WalletTxKind::Send, 250_000_000, 0, true, false, "More things", 11),
            WalletTx::with_fake_data(WalletTxKind::Shield, 10_000_000_000, 0, true, false, "", 12),
            WalletTx::with_fake_data(WalletTxKind::Stake, 10_000_000_000, 0, false, false, "", 0),
            WalletTx::with_fake_data(WalletTxKind::BeginUnstake, 10_000_000_000, 0, false, false, "", 13),
            WalletTx::with_fake_data(WalletTxKind::BeginUnstake, 10_000_000_000, 0, false, true, "Fork", 13),
            WalletTx::with_fake_data(WalletTxKind::Send, 100_000_000, 0, false, false, "Hello, world!", 15),
            WalletTx::with_fake_data(WalletTxKind::Receive, 0, 100_000_000, false, false, "Other things", 25),
            WalletTx::with_fake_data(WalletTxKind::Send, 250_000_000, 0, true, false, "More things", 32),
            WalletTx::with_fake_data(WalletTxKind::Shield, 10_000_000_000, 0, true, false, "", 64),
            WalletTx::with_fake_data(WalletTxKind::Stake, 10_000_000_000, 0, false, false, "", 0),
            WalletTx::with_fake_data(WalletTxKind::BeginUnstake, 10_000_000_000, 0, false, false, "", 0),
            WalletTx::with_fake_data(WalletTxKind::Send, 100_000_000, 0, false, false, "Hello this is a test to see if the word wrapping works properly........", 0),
            WalletTx::with_fake_data(WalletTxKind::Receive, 0, 100_000_000, false, false, "Other things", 0),
            WalletTx::with_fake_data(WalletTxKind::Send, 250_000_000, 0, true, false, "More things", 0),
            WalletTx::with_fake_data(WalletTxKind::Shield, 10_000_000_000, 0, true, false, "", 73),
            WalletTx::with_fake_data(WalletTxKind::Stake, 10_000_000_000, 0, false, false, "", 0),
            WalletTx::with_fake_data(WalletTxKind::BeginUnstake, 10_000_000_000, 0, false, false, "", 74),
            WalletTx::with_fake_data(WalletTxKind::Send, 100_000_000, 0, false, false, "Hello, world!", 0),
            WalletTx::with_fake_data(WalletTxKind::Receive, 0, 100_000_000, false, false, "Other things", 0),
            WalletTx::with_fake_data(WalletTxKind::Send, 250_000_000, 0, true, false, "More things", 0),
            WalletTx::with_fake_data(WalletTxKind::Shield, 10_000_000_000, 0, true, false, "", 100),
            WalletTx::with_fake_data(WalletTxKind::Stake, 10_000_000_000, 0, false, false, "", 750),
            WalletTx::with_fake_data(WalletTxKind::BeginUnstake, 10_000_000_000, 0, false, false, "", 800),
            WalletTx::with_fake_data(WalletTxKind::Send, 100_000_000, 0, false, false, "Hello, world!", 0),
            WalletTx::with_fake_data(WalletTxKind::Receive, 0, 100_000_000, false, false, "Other things", 0),
            WalletTx::with_fake_data(WalletTxKind::Send, 250_000_000, 0, true, false, "More things", 0),
            WalletTx::with_fake_data(WalletTxKind::Shield, 10_000_000_000, 0, true, false, "", 801),
            WalletTx::with_fake_data(WalletTxKind::Stake, 10_000_000_000, 0, false, false, "", 805),
            WalletTx::with_fake_data(WalletTxKind::BeginUnstake, 10_000_000_000, 0, false, false, "", 9000),
            WalletTx::with_fake_data(WalletTxKind::Send, 100_000_000, 0, false, false, "Hello, world!", 1024),
            WalletTx::with_fake_data(WalletTxKind::Receive, 0, 100_000_000, false, false, "Other things", 9001),
            WalletTx::with_fake_data(WalletTxKind::Send, 250_000_000, 0, true, false, "More things", 0),
            WalletTx::with_fake_data(WalletTxKind::Shield, 10_000_000_000, 0, true, false, "", 0),
            WalletTx::with_fake_data(WalletTxKind::Stake, 10_000_000_000, 0, false, false, "", 0),
            WalletTx::with_fake_data(WalletTxKind::BeginUnstake, 10_000_000_000, 0, false, false, "", 0),
        ];

        let mut pending: Vec<_> = txs.iter().filter(|tx| !tx.h.is_in_block()).map(|tx| tx.clone()).collect();
        let mut mined:   Vec<_> = txs.iter().filter(|tx|  tx.h.is_in_block()).map(|tx| tx.clone()).collect();
        pending.sort_by(| a, b | a.txid.cmp(&b.txid));
        mined.sort_by(|a, b| b.h.cmp(&a.h));
        pending.extend_from_slice(&mined);

        {
            let mut ws = wallet_state.lock().unwrap();
            ws.wallet_is_init = true;
            ws.user_txs = pending.iter().take(40).cloned().collect();
            ws.user_unshielded_funds = 250_000_000;
            ws.user_maturing = vec![(37, 250_000_000), (62, 250_000_000), (90, 250_000_000)];
            ws.user_shielded_spendable_funds = 12_345_600_000;
            ws.user_shielded_pending_funds = 100_000_000;
            ws.staked_balance = 400_000_000;
            ws.withdrawable_balance = 50_000_000;
            ws.miner_unshielded_funds = 625_000_000;
            ws.miner_shielded_spendable_funds = 98_700_000_000;
            ws.wallets_sync_h = 9001;
            ws.wallets_tip_h = 9001;
        }
        wallet_state.lock().unwrap().miner_txs = pending;
        // Three of the finalizers have addresses, the node's own among them; the rest are known
        // only by their identities.
        let named: Vec<(wallet::PubKeyID, wallet::bft::FinalizerAddress)> = MOCK_ADDRESSES.iter().map(|&(cold_key_hash, intent_secret)| {
            let address = wallet::bft::FinalizerAddress { cold_key_hash, intent_secret };
            (address.checked_identity(&MOCK_CHAIN_ID).expect("a mock address whose stamp passes"), address)
        }).collect();
        {
            let mut ws = wallet_state.lock().unwrap();
            ws.chain = Some(wallet::NodeChain { network: zcash_protocol::consensus::NetworkType::Test, id: MOCK_CHAIN_ID });
            ws.node.finalizer = Some(named[2].0);
        }
        wallet_state.lock().unwrap().roster = vec![
            WalletRosterMember{ pub_key: named[1].0, voting_power: 25540_000_000, txids: vec![], finalizer_address: Some(named[1].1) },
            WalletRosterMember{ pub_key: named[0].0, voting_power: 111000_000_000, txids: vec![], finalizer_address: Some(named[0].1) },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0xCCu8; 32]), voting_power: 250_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0xDDu8; 32]), voting_power: 100_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0xEEu8; 32]), voting_power: 250_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0xFFu8; 32]), voting_power: 100_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: named[2].0, voting_power: 250_000_000, txids: vec![], finalizer_address: Some(named[2].1) },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x11u8; 32]), voting_power: 100_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x22u8; 32]), voting_power: 250_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x33u8; 32]), voting_power: 100_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x44u8; 32]), voting_power: 250_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x55u8; 32]), voting_power: 100_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x66u8; 32]), voting_power: 250_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x77u8; 32]), voting_power: 100_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x88u8; 32]), voting_power: 250_000_000, txids: vec![], finalizer_address: None },
            WalletRosterMember{ pub_key: wallet::PubKeyID([0x99u8; 32]), voting_power: 100_000_000, txids: vec![], finalizer_address: None },
        ];
        let dummy_bond = |pk_byte: u8, finalizer: wallet::PubKeyID| (wallet::ScanBond {
            pk: wallet::bft::BondKey::from_blincs([pk_byte; wallet::bft::BondKey::BLINCS_KEY_BYTES]),
            initial_val: 100_000_000,
            create_height: 0,
            create_txid: wallet::TxId::from_bytes([0; 32]),
        }, finalizer, 100_000_000u64);
        wallet_state.lock().unwrap().stake_positions_bonded = vec![
            dummy_bond(0x1, named[1].0),
            dummy_bond(0x2, named[0].0),
            dummy_bond(0x3, wallet::PubKeyID([0xCC; 32])),
            dummy_bond(0x4, wallet::PubKeyID([0xDD; 32])),
        ];
        if fake_chain == gui::FakeChain::Stalled {
            let (burned, _, latest_zats) = dummy_bond(0x8, named[0].0);
            let mut create = WalletTx::with_fake_data(WalletTxKind::Stake, burned.initial_val, 0, false, false, "", (gui::FAKE_STALL_BASE - 5_000) as u32);
            create.staking_action = Some(wallet::StakingAction::Create {
                amount_zats: burned.initial_val,
                unique_pubkey: burned.pk,
                bond_salt: wallet::bft::BondSalt([0; 32]),
                tag: wallet::bft::BondTag([0; 32]),
                target_finalizer: named[0].1,
                signature: None,
            });
            let mut ws = wallet_state.lock().unwrap();
            // The list shows the last one first.
            ws.user_txs.push(create);
            ws.stake_positions_burned = vec![(burned, latest_zats + 2_500_000)];
        }
        // On the stalled chain the three show each wait: one ready to withdraw, one unstaked
        // after the last final block, and one unstaked too recently for the calendar.
        wallet_state.lock().unwrap().stake_positions_unbonded = if fake_chain == gui::FakeChain::Stalled {
            let tip = gui::FAKE_STALL_BASE + 8;
            vec![
                (dummy_bond(0x5, wallet::PubKeyID([0; 32])).0, 30_000_000, (tip - 11_000) as u32),
                (dummy_bond(0x6, wallet::PubKeyID([0; 32])).0, 20_000_000, (gui::FAKE_STALL_BASE - 3_600) as u32),
                (dummy_bond(0x7, wallet::PubKeyID([0; 32])).0, 45_000_000, (tip - 9) as u32),
            ]
        } else {
            vec![
                (dummy_bond(0x5, wallet::PubKeyID([0; 32])).0, 30_000_000, 3),
                (dummy_bond(0x6, wallet::PubKeyID([0; 32])).0, 20_000_000, 5),
            ]
        };
    }

    let Some(window) = gui::open_window() else {
        tracing::error!(name: "gui.window_open_failed", "Could not open a window");
        std::process::exit(1);
    };
    let started = std::time::Instant::now();
    if pace.is_some() { gui::script::pace_start(); }
    gui::main_thread_run_program_ex(window, wallet_state.clone(), fake_chain, None, move || {
        if let Some(rx) = &preview_request && let Ok(bytes) = rx.borrow_mut().try_recv() {
            let mut state = wallet_state.lock().unwrap();
            state.user_seed_mnemonic = wallet::phrase_from_entropy(&bytes).to_string();
            state.seed_setup = wallet::SeedSetup::Inactive;
        }
        pace.is_some_and(|s| started.elapsed().as_secs_f64() >= s)
    });
    if pace.is_some() { gui::script::pace_report(); }
    std::process::exit((gui::script::FAILURES.load(std::sync::atomic::Ordering::Relaxed) != 0) as i32);
}
