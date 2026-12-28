//! Two real nodes transfer fixed historical targets through ordinary native STP.

use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    process::{Child, Command, ExitStatus, Stdio},
    time::Instant,
};
use zcash_primitives::bft::TFCHash;

const CASE: &str = "crosslink_native_archive_repairs_a_lagging_node";
const HANDOVER_CASE: &str = "crosslink_native_archive_hands_over_to_live_round";
const CONTINUATION_CASE: &str = "crosslink_native_archive_continues_after_receiver_restart";
const SENDER_SEED: &str = "crosslink native repair sender";
const RECEIVER_SEED: &str = "crosslink native repair receiver";
const OBSERVER_SEED: &[u8] = b"native repair non-voting donor";

fn role() -> Option<String> {
    let name = *zebrad::crosslink::TEST_NAME.lock().unwrap();
    if ![CASE, CONTINUATION_CASE, HANDOVER_CASE, NATIVE_LIVE_HANDOVER_CASE].contains(&name) {
        return None;
    }
    std::env::var(NATIVE_REPAIR_ROLE_ENV).ok()
}

pub(super) fn observer_seed() -> Option<&'static [u8]> {
    (role().as_deref() == Some("sender")).then_some(OBSERVER_SEED)
}

pub(super) fn configure(base: &mut ZebradConfig) {
    let Some(role) = role() else { return };
    let root = PathBuf::from(std::env::var_os(NATIVE_REPAIR_DIR_ENV).unwrap());
    let nodes: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("nodes.json")).unwrap()).unwrap();
    base.state.network_local_port =
        u16::try_from(nodes[format!("{role}_port")].as_u64().unwrap()).unwrap();
    base.state.network_bind_ip = Some(std::net::Ipv6Addr::LOCALHOST.into());
    base.state.network_identity_seed_string = Some(
        if role == "sender" {
            SENDER_SEED
        } else {
            RECEIVER_SEED
        }
        .to_owned(),
    );
    base.state.network_connect_only = true;
    let restarts = test_life_dir().map_or(0, |dir| read_life_carry(&dir).restarts);
    if restarts > 0 {
        let peer = if role == "sender" {
            "receiver_address"
        } else {
            "sender_address"
        };
        base.state.network_initial_peers = vec![nodes[peer].as_str().unwrap().to_owned()];
    }
}

fn address(port: u16, seed: &str) -> String {
    let magic = tenderlink::CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b;
    let key = tenderlink::new_keypair_from_connect_magic1_with_seed(
        magic,
        *blake3::hash(seed.as_bytes()).as_bytes(),
    )
    .unwrap();
    format!(
        "{:?}",
        tenderlink::STPAddress::from(std::net::Ipv6Addr::LOCALHOST, port, &key)
    )
}

struct Life(Child);
impl Drop for Life {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Life {
    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "native repair child timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn spawn(root: &std::path::Path, role: &str, life: u32, case: &str) -> Life {
    let output = root.join(format!("{role}{life}"));
    fs::create_dir_all(&output).unwrap();
    let log = fs::File::create(output.join("log.txt")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([case, "--exact", "--nocapture", "--test-threads=1"])
        .env(NATIVE_REPAIR_DIR_ENV, root)
        .env(NATIVE_REPAIR_ROLE_ENV, role)
        .env(TEST_LIFE_DIR_ENV, root.join(format!("{role}-state")))
        .env("CROSSLINK_TEST_TIMINGS", output.join("timing.txt"))
        .env("CROSSLINK_TEST_RUN_ID", format!("native-repair-{role}"))
        .env("RUST_MIN_STACK", "16777216")
        .env("RAYON_NUM_THREADS", "2")
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().ends_with("_TRACE") {
            command.env_remove(key);
        }
    }
    for channel in [
        "BFT_FINALITY_TRACE",
        "BFT_SNAPSHOT_TRACE",
        "BFT_ROSTER_TRACE",
        "BFT_FEEDBACK_TRACE",
    ] {
        command.env(channel, output.join(format!("{channel}.txt")));
    }
    match std::env::var("CROSSLINK_NATIVE_REPAIR_RECORDING")
        .as_deref()
        .unwrap_or("on")
    {
        "on" => {}
        "off" => {
            command.env_remove("BFT_FEEDBACK_TRACE");
        }
        "open-failure" => {
            command.env("BFT_FEEDBACK_TRACE", &output);
        }
        _ => panic!("unknown native repair recording mode"),
    }
    command.env("BFT_FEEDBACK_NODE", format!("{role}{life}"));
    Life(command.spawn().unwrap())
}

fn ready(root: &std::path::Path, file: &str, life: &mut Life) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !root.join(file).exists() {
        assert!(
            life.0.try_wait().unwrap().is_none(),
            "native repair child exited before {file}; evidence {}",
            root.display()
        );
        assert!(
            Instant::now() < deadline,
            "native repair {file} timed out; evidence {}",
            root.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn observe(tf: &mut TF, action: u64, length: u64, tip: TFCHash) {
    tf.push_instr_ex(TFInstr::NATIVE_REPAIR, 0, &tip.0, [action, length]);
}

pub(super) fn run() {
    run_case(CASE);
}

pub(super) fn run_continuation() {
    run_case(CONTINUATION_CASE);
}

pub(super) fn run_handover() {
    run_case(HANDOVER_CASE);
}

pub(super) fn run_wire_handover() {
    run_case(NATIVE_LIVE_HANDOVER_CASE);
}

fn run_case(case: &str) {
    let continuation = case == CONTINUATION_CASE;
    let handover = matches!(case, HANDOVER_CASE | NATIVE_LIVE_HANDOVER_CASE);
    if let Some(role) = role() {
        assert!(matches!(role.as_str(), "sender" | "receiver"));
        let root = PathBuf::from(std::env::var_os(NATIVE_REPAIR_DIR_ENV).unwrap());
        test_path(root.join(format!("{role}.zeccltf")));
        return;
    }
    let root = std::env::var_os(NATIVE_REPAIR_DIR_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            tempfile::Builder::new()
                .prefix("native-repair-")
                .tempdir()
                .unwrap()
                .keep()
        });
    fs::create_dir_all(&root).unwrap();
    assert!(
        !root.join("manifest.json").exists(),
        "native repair requires fresh evidence directory"
    );
    println!("NativeRepair Evidence {}", root.display());
    let ports: Vec<_> = (0..2)
        .map(|_| std::net::UdpSocket::bind("[::1]:0").unwrap())
        .collect();
    let sender_port = ports[0].local_addr().unwrap().port();
    let receiver_port = ports[1].local_addr().unwrap().port();
    let nodes = serde_json::json!({"sender_port":sender_port,"receiver_port":receiver_port,
        "sender_address":address(sender_port,SENDER_SEED),"receiver_address":address(receiver_port,RECEIVER_SEED)});
    fs::write(
        root.join("nodes.json"),
        serde_json::to_vec_pretty(&nodes).unwrap(),
    )
    .unwrap();
    drop(ports);
    let mut receiver = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut receiver, &[false]);
    assert!(
        !scene
            .roster()
            .contains(&fixture_finalizer(OBSERVER_SEED).identity(&test_chain_id())),
        "the serving donor has no authority on the fixture roster"
    );
    let genesis = scene.genesis();
    let decisions = bft_rounds_decisions(&scene, 20, if continuation || handover { 4 } else { 3 });
    let first_tip = decisions[2].1.blake3_hash();
    let tip = decisions.last().unwrap().1.blake3_hash();
    let target_length: usize = decisions.len() + 1;
    let target_length_u64 = u64::try_from(target_length).expect("fixture length fits in u64");
    let mut sender = TF::read_from_bytes(&receiver.write_to_bytes()).unwrap();
    sender.push_instr_expect_pos_chain_tip(1, genesis.blake3_hash(), 0);
    for decision in decisions.iter().take(3) {
        push_scene_decision(&mut sender, decision, 0);
    }
    sender.push_instr_expect_pos_chain_tip(4, first_tip, 0);
    observe(&mut sender, 4, 4, first_tip);
    sender.push_instr_restart(false);
    sender.push_instr_expect_pos_chain_tip(4, first_tip, 0);
    if continuation {
        observe(&mut sender, 5, 4, first_tip);
        push_scene_decision(&mut sender, &decisions[3], 0);
        sender.push_instr_expect_pos_chain_tip(target_length, tip, 0);
    }
    let (donor_length, donor_tip) = if handover { (4, first_tip) } else { (target_length, tip) };
    observe(&mut sender, 2, donor_length as u64, donor_tip);
    sender.push_instr_expect_pos_chain_tip(donor_length, donor_tip, 0);
    sender.push_instr_expect_node_alive(0);
    receiver.push_instr_expect_pos_chain_tip(1, genesis.blake3_hash(), 0);
    observe(&mut receiver, 0, 1, genesis.blake3_hash());
    observe(&mut receiver, 1, 4, first_tip);
    receiver.push_instr_expect_pos_chain_tip(4, first_tip, 0);
    receiver.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    receiver.push_instr_expect_bft_step(4, 0, None, 0);
    if handover {
        // The donor closes at height 3 before the receiver enters the live
        // exchange. Only the three supplied finalizers vote on height 4.
        observe(&mut receiver, 7, 4, first_tip);
        let proposer = u16::try_from(scene.proposer(4, 0)).expect("fixture requires a synthetic proposer");
        let value = bft_proposal_value(&decisions[3].1);
        let id = bft_value_id(&value);
        receiver.push_instr_bft_recv_proposal(proposer, 4, 0, -1, 0, &value, 0);
        receiver.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        for finalizer in scene.finalizers {
            receiver.push_instr_bft_recv_vote(finalizer, TF_BFT_PRECOMMIT, 4, 0, &id, 0);
        }
        receiver.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        receiver.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        receiver.push_instr_expect_pos_chain_tip(5, tip, 0);
    }
    let (pre_restart_length, pre_restart_tip) = if handover { (5, tip) } else { (4, first_tip) };
    observe(&mut receiver, 4, pre_restart_length, pre_restart_tip);
    receiver.push_instr_restart(true);
    receiver.push_instr_expect_pos_chain_tip(pre_restart_length as usize, pre_restart_tip, 0);
    if continuation {
        observe(&mut receiver, 6, 4, first_tip);
        observe(&mut receiver, 1, target_length_u64, tip);
        receiver.push_instr_expect_pos_chain_tip(target_length, tip, 0);
        receiver.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        receiver.push_instr_expect_bft_step(target_length_u64, 0, None, 0);
        observe(&mut receiver, 4, target_length_u64, tip);
        receiver.push_instr_restart(true);
        receiver.push_instr_expect_pos_chain_tip(target_length, tip, 0);
    }
    if !handover {
        observe(&mut receiver, 3, target_length_u64, tip);
    }
    receiver.push_instr_expect_pos_chain_tip(target_length, tip, 0);
    receiver.push_instr_expect_node_alive(0);
    let mut expected = vec![
        serde_json::json!({"height":0,"tfc":genesis.blake3_hash().to_string(),"snapshot":genesis.snapshot_block_hash().to_string()}),
    ];
    expected.extend(decisions.iter().map(|(height,block,_)| serde_json::json!({"height":height,"tfc":block.blake3_hash().to_string(),"snapshot":block.snapshot_block_hash().to_string()})));
    let mut packets = Vec::new();
    let archived = if handover { 3 } else { decisions.len() };
    for start in 0..archived {
        for end in start + 1..=archived {
            let packet = zebra_state::new_network::bft_sync::bft_decisions_packet(
                decisions[start..end]
                    .iter()
                    .map(|(height, block, pointer)| (BftHeight64(*height), block, pointer)),
            );
            packets.push(serde_json::json!({"type":0x42,"bytes":packet.len(),"digest":format!("{:x}", Sha256::digest(&packet)),"hex":hex::encode(packet)}));
        }
    }
    let mut manifest = serde_json::json!({"digest_algorithm":"sha256","decisions":expected,"target":{"length":target_length,"tfc":tip.to_string()},"initial":{"length":1,"tfc":genesis.blake3_hash().to_string()},"packets":packets,"roles":{"sender0":case,"sender1":case,"receiver0":case,"receiver1":case}});
    if continuation {
        manifest["phase_target"] = serde_json::json!({"length":4,"tfc":first_tip.to_string()});
        manifest["roles"]["receiver2"] = serde_json::json!(case);
    }
    fs::write(
        root.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    for (role, tf) in [("sender", sender), ("receiver", receiver)] {
        let bytes = tf.write_to_bytes();
        fs::write(root.join(format!("{role}.zeccltf")), &bytes).unwrap();
        let state = root.join(format!("{role}-state"));
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join(TEST_LIFE_INPUT_FILE), bytes).unwrap();
    }
    let mut prepare = spawn(&root, "sender", 0, case);
    let prepared = prepare.wait();
    assert_eq!(
        read_life_carry(&root.join("sender-state")).restarts,
        1,
        "sender did not prepare the archive: {prepared:?}; evidence {}",
        root.display()
    );
    let mut receiver0 = spawn(&root, "receiver", 0, case);
    ready(&root, "receiver.ready", &mut receiver0);
    let mut sender1 = spawn(&root, "sender", 1, case);
    ready(
        &root,
        if continuation {
            "sender.phase1.ready"
        } else {
            "sender.ready"
        },
        &mut sender1,
    );
    if handover {
        ready(&root, "receiver.archive.ready", &mut receiver0);
        fs::write(root.join("release"), b"close archive donor").unwrap();
        assert!(sender1.wait().success(), "fixed archive donor did not finish");
        fs::write(root.join("live.go"), b"deliver live proposal and votes").unwrap();
    }
    let received = receiver0.wait();
    assert_eq!(
        read_life_carry(&root.join("receiver-state")).restarts,
        1,
        "receiver did not persist target: {received:?}; evidence {}",
        root.display()
    );
    let mut receiver1 = spawn(&root, "receiver", 1, case);
    if continuation {
        ready(&root, "receiver.phase2.ready", &mut receiver1);
        fs::write(root.join("append.go"), b"append decision 4").unwrap();
        ready(&root, "sender.ready", &mut sender1);
        let received = receiver1.wait();
        assert_eq!(
            read_life_carry(&root.join("receiver-state")).restarts,
            2,
            "receiver did not persist continuation: {received:?}; evidence {}",
            root.display()
        );
        let mut receiver2 = spawn(&root, "receiver", 2, case);
        assert!(
            receiver2.wait().success(),
            "receiver continuation reopen failed; evidence {}",
            root.display()
        );
    } else {
        assert!(
            receiver1.wait().success(),
            "receiver reopen failed; evidence {}",
            root.display()
        );
    }
    if !handover {
        fs::write(root.join("release"), b"done").unwrap();
        assert!(
            sender1.wait().success(),
            "sender service failed; evidence {}",
            root.display()
        );
    }
    println!("NativeRepair Completed {}", root.display());
}
