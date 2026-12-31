//! Equivalent alternate live histories plus a distinct, non-signing observer.
//! The left/right runs deliberately reuse one deterministic sole validator key;
//! they are not simultaneous independent validators or an agreement experiment.
//! No live vote or decision is manufactured by this scene.
use super::*;

struct FeedbackScene {
    tf: TF,
    left: Vec<Arc<Block>>,
    right: Vec<Arc<Block>>,
    common_tip: BlockHash,
}

fn scene() -> FeedbackScene {
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let miner = TestKey::new(b"crosslink test miner").address();
    let network = regtest_network(&BFT_ROUNDS_PARAMETERS);
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let coins = bond_coins(&mut tf, &mut gen, 1);
    let bond = staking_tx_create_bond_funded(
        &gen,
        b"branch-feedback-sole-node",
        node_finalizer(),
        100_000_000,
        &coins[0],
    );
    assert!(
        gen.tip.coinbase_height().unwrap().0 < 10,
        "sole bond must precede roster snapshot"
    );
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[bond]), 0);
    while gen.tip.coinbase_height().unwrap().0 < BFT_ROUNDS_ACTIVATION {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
    let common_tip = gen.tip.hash();
    let mut other = gen.clone();
    let other_miner = diagram_fork_miner();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for _ in 0..4 {
        left.push(gen.next_block(&miner));
        right.push(other.next_block(&other_miner));
    }
    assert_eq!(left[0].header.previous_block_hash, common_tip);
    assert_eq!(right[0].header.previous_block_hash, common_tip);
    assert_ne!(left[0].hash(), right[0].hash());
    assert_eq!(
        left.last().unwrap().coinbase_height().unwrap().0,
        BFT_ROUNDS_ACTIVATION + 4
    );
    FeedbackScene {
        tf,
        left,
        right,
        common_tip,
    }
}

fn manifest(scene: &FeedbackScene) -> String {
    let mut rows = vec![format!("common {}", scene.common_tip)];
    for (name, branch) in [("left", &scene.left), ("right", &scene.right)] {
        for (index, block) in branch.iter().enumerate() {
            rows.push(format!("{name} {index} {}", block.hash()));
        }
    }
    rows.join("\n") + "\n"
}

fn check_inputs(scene: &FeedbackScene) {
    let expected = manifest(scene);
    if let Some(directory) = std::env::var_os("BFT_FEEDBACK_IMPORT") {
        let path = PathBuf::from(directory).join("branches.txt");
        assert_eq!(
            std::fs::read_to_string(&path).expect("exported branch manifest"),
            expected,
            "the observer/alternate run must reconstruct exactly the same PoW inputs"
        );
    }
    if let Some(directory) = std::env::var_os("BFT_FEEDBACK_EXPORT") {
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("branches.txt"), expected).unwrap();
    }
}

fn admit_competitors(tf: &mut TF, left: &[Arc<Block>], right: &[Arc<Block>], left_first: bool) {
    let (first, second) = if left_first {
        (left, right)
    } else {
        (right, left)
    };
    // With sigma=3, these two-block branches do not move a decision snapshot
    // beyond their common fork point. Both genuinely enter state admission.
    assert_eq!(BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma, 3);
    for branch in [first, second] {
        for block in &branch[..2] {
            tf.push_instr_load_pow(block, 0);
        }
    }
    tf.push_instr_expect_pow_tip(&first[1].hash(), 0);
}

fn live(left_first: bool) {
    let mut scene = scene();
    check_inputs(&scene);
    // Drain the activation backlog before admitting the competing branches.
    // Reaching height 25 makes the same PoW history the input to the first
    // 25 signed decisions in each recorder mode.
    for _ in 0..16 {
        scene.tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    scene.tf.push_instr_expect_pos_chain_length(26, 0);
    // The host advances by at most 40 PoW blocks per fresh proposal.
    // Ticks may process several decisions. Replay checks every signed height.
    admit_competitors(&mut scene.tf, &scene.left, &scene.right, left_first);
    let selected = if left_first {
        &scene.left
    } else {
        &scene.right
    };
    for block in &selected[2..] {
        scene.tf.push_instr_load_pow(block, 0);
    }
    scene.tf.push_instr_expect_pow_tip(&selected[3].hash(), 0);
    for _ in 0..8 {
        scene.tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    scene.tf.push_instr_expect_bft_dropped(false, None, 0);
    // This calls the node's real RPC template implementation and submits its
    // mined result. The trace/export joins its pointer and parent to decisions.
    scene.tf.push_instr_mine_from_template_into(1, 0);
    scene.tf.push_instr_expect_pow_tip_slot(1, 0);
    scene
        .tf
        .push_instr_expect_finalized_tip(Some(&selected[0].hash()), 0);
    scene.tf.push_instr_expect_pos_chain_length(27, 0);
    test_bytes(scene.tf.write_to_bytes());
}

#[test]
#[ignore = "run with BFT_FEEDBACK_EXPORT and the isolated feedback trace driver"]
fn crosslink_branch_feedback_left() {
    set_test_name(function_name!());
    live(true);
}

#[test]
#[ignore = "run with an isolated feedback trace and shared branch manifest"]
fn crosslink_branch_feedback_right() {
    set_test_name(function_name!());
    live(false);
}

#[test]
#[ignore = "run with BFT_FEEDBACK_IMPORT from the live left run"]
fn crosslink_branch_feedback_observer() {
    set_test_name(function_name!());
    let directory = PathBuf::from(
        std::env::var_os("BFT_FEEDBACK_IMPORT")
            .expect("observer requires artifacts from the live left run"),
    );
    let mut scene = scene();
    check_inputs(&scene);
    // Startup selects a distinct unbonded key only for this observer process.
    // Reconstructing the shared chain still bonds the original sole signer.
    admit_competitors(&mut scene.tf, &scene.left, &scene.right, false);
    for block in &scene.left[2..] {
        scene.tf.push_instr_load_pow(block, 0);
    }
    scene.tf.push_instr_expect_pow_tip(&scene.left[3].hash(), 0);
    let mut files: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter_map(|path| {
            let height = path
                .file_stem()?
                .to_str()?
                .strip_prefix("decision-")?
                .parse::<u64>()
                .ok()?;
            (path.extension()?.to_str()? == "bin").then_some((height, path))
        })
        .collect();
    files.sort_by_key(|(height, _)| *height);
    assert!(
        !files.is_empty(),
        "observer needs actual post-genesis signed decisions"
    );
    let mut next_height = 1;
    for (height, path) in files {
        assert_eq!(
            height, next_height,
            "actual decision artifacts must be contiguous"
        );
        let bytes = std::fs::read(path).unwrap();
        let rows = zebra_state::new_network::bft_sync::read_bft_decisions(
            bytes.get(1..).expect("nonempty BFT_DECISIONS packet"),
        )
        .expect("actual exported BFT_DECISIONS packet");
        assert_eq!(rows.len(), 1);
        for row in rows {
            assert_eq!(row.height.0, height);
            assert!(
                !row.fat_pointer.certificate.signatures().is_empty(),
                "post-genesis decision needs real signatures"
            );
            scene.tf.push_instr_load_pos(
                &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
                    block: row.block,
                    fat_ptr: row.fat_pointer,
                }),
                0,
            );
        }
        next_height += 1;
    }
    scene
        .tf
        .push_instr_expect_pos_chain_length(next_height as usize, 0);
    let bytes = std::fs::read(directory.join("mined.bin")).expect("actual GBT-mined PoW artifact");
    let mined = Block::zcash_deserialize_with_signatures(bytes.as_slice()).expect("canonical mined PoW block");
    assert_eq!(mined.header.previous_block_hash, scene.left[3].hash());
    scene.tf.push_instr_load_pow(&mined, 0);
    scene.tf.push_instr_expect_pow_tip(&mined.hash(), 0);
    scene
        .tf
        .push_instr_expect_finalized_tip(Some(&scene.left[0].hash()), 0);
    scene.tf.push_instr_expect_bft_dropped(false, None, 0);
    test_bytes(scene.tf.write_to_bytes());
}
