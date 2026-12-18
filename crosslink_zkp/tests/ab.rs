//! Every test draws its shape from one seed, new each run and printed first; `TFC_SEED=<n>`
//! replays a run. Run with `--test-threads=1`: the prover uses every core by itself.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::OnceLock;

use ff::Field;
use crosslink_zkp::chain::{Block, ChainState, Pointer, Reject, Sigs, Template, SIGMA};
use crosslink_zkp::circuit::{
    compress, ivc_new, ivc_step, ivc_verify, leaf_of, roster_commitment, verify_compressed, Ivc, StepWitness, ROSTER,
};
use crosslink_zkp::hash::{fresh_seed, Bytes32, Rng, F};
use crosslink_zkp::lms::{self, SecretKey, SIGNATURE_BYTES};
use crosslink_zkp::node::{Mode, Node, ProveStats, SyncStats, TipProof, REQ_IVC};
use crosslink_zkp::tree::{range_root, CertTree};
use crosslink_zkp::world::World;

fn seed() -> u64 {
    static SEED: OnceLock<u64> = OnceLock::new();
    *SEED.get_or_init(|| {
        let seed = fresh_seed();
        println!("TFC_SEED={seed}");
        seed
    })
}

fn key_pool() -> &'static Vec<SecretKey> {
    static KEYS: OnceLock<Vec<SecretKey>> = OnceLock::new();
    KEYS.get_or_init(|| World::make_keys(seed(), 6))
}

/// A finished honest chain, held by one control node and one recursive node that has proven it.
struct Fixture {
    world: World,
    control: Node,
    recursive: Node,
    proving: ProveStats,
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let mut rng = Rng::from_seed(seed() ^ 0xF1);
        let n_blocks = 28 + rng.below(13);
        let tfc_percent = 60 + rng.below(35);
        let lag = rng.below(4);
        let mut world = World::new(rng.next(), key_pool().clone(), tfc_percent);
        let mut control = Node::new(Mode::Control, world.genesis());
        let mut recursive = Node::new(Mode::Recursive, world.genesis());
        for _ in 0..n_blocks {
            let block = world.next_block();
            control.accept_live(block.clone()).unwrap();
            recursive.accept_live(block).unwrap();
        }
        let tfcs = recursive.chain.tfc_count();
        assert!(tfcs > lag + 3, "seed {}: only {tfcs} certificates", seed());
        let proving = recursive.prove_to(tfcs - lag).unwrap();
        println!(
            "fixture: {n_blocks} blocks, {tfcs} certificates, {} proven, {:.1} s a step, {:.1} s to compress",
            tfcs - lag,
            proving.step_secs / proving.steps as f64,
            proving.compress_secs
        );
        Fixture { world, control, recursive, proving }
    })
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("tfc_{}", seed())).join(name)
}

fn fresh(mode: Mode) -> Node {
    Node::new(mode, fixture().world.genesis())
}

fn sync_from(node: &mut Node, server: &Node, batch: u32) -> (Result<(), Reject>, SyncStats) {
    let mut stats = SyncStats::default();
    let result = node.sync(&mut |req: &[u8]| server.serve(req), batch, &mut stats);
    (result, stats)
}

/// What every sync must leave true, whatever the peer sent: no certificate the honest chain lacks,
/// and no finalized block that differs from the honest chain's.
fn assert_honest_prefix(node: &Node, honest: &ChainState, context: &str) {
    let tfcs = node.chain.tfcs.len();
    assert!(tfcs <= honest.tfcs.len() && node.chain.tfcs[..] == honest.tfcs[..tfcs], "{context}: a foreign certificate");
    let finalized = node.chain.finalized_height() as usize;
    assert!(node.chain.hashes[..=finalized] == honest.hashes[..=finalized], "{context}: a foreign finalized block");
    assert_eq!(node.tree.len(), node.chain.tfc_count(), "{context}: tree out of step");
}

#[test]
fn a_sync_from_genesis_control_against_recursive() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xA1);
    let batch_a = 1 + rng.below(12) as u32;
    let batch_b = 1 + rng.below(12) as u32;
    let honest = &fx.world.chain;
    let proven = fx.recursive.proof.as_ref().unwrap().n;

    let mut ya = fresh(Mode::Control);
    let (result, sa) = sync_from(&mut ya, &fx.control, batch_a);
    result.unwrap();
    assert_eq!(ya.chain.hashes, honest.hashes);

    let mut yb = fresh(Mode::Recursive);
    let (result, sb) = sync_from(&mut yb, &fx.recursive, batch_b);
    result.unwrap();
    assert_eq!(yb.chain.hashes, honest.hashes);
    assert_eq!(yb.proof.as_ref().unwrap().n, proven);
    assert!(yb.chain.blocks == fx.recursive.chain.blocks, "a synced node keeps what its peer keeps");

    let da = ya.flush(&scratch("control")).unwrap();
    let db = yb.flush(&scratch("recursive")).unwrap();
    let dp = fx.recursive.flush(&scratch("prover")).unwrap();
    let blocks = honest.len() - 1;
    let certified_blocks = honest.blocks.iter().filter(|b| b.pointer.is_some()).count() as u64;
    let avg_signers = fx
        .control
        .chain
        .blocks
        .iter()
        .filter_map(|b| match b.pointer.as_ref().map(|p| &p.sigs) {
            Some(Sigs::Full(list)) => Some(list.len() as f64),
            _ => None,
        })
        .sum::<f64>()
        / certified_blocks as f64;
    println!("--- A/B, seed {} ---", seed());
    println!("chain: {blocks} blocks, {} certificates, {proven} proven, {certified_blocks} blocks carry one", honest.tfc_count());
    println!("signature: {SIGNATURE_BYTES} B, {avg_signers:.2} signers a certificate on average");
    println!("                     control    recursive");
    println!("disk, blocks      {:>10} {:>12}", da.chain, db.chain);
    println!("disk, proof       {:>10} {:>12}", da.proof, db.proof);
    println!("disk, cert tree   {:>10} {:>12}", da.tree, db.tree);
    println!("disk, total       {:>10} {:>12}", da.chain + da.proof + da.tree, db.chain + db.proof + db.tree);
    println!("sync, downloaded  {:>10} {:>12}", sa.down, sb.down);
    println!("sync, batch size  {:>10} {:>12}", batch_a, batch_b);
    println!("prover's running proof, kept only by a node that extends it: {} B", dp.prover);
    println!(
        "proving: {:.2} s a certificate, {:.1} s to compress",
        fx.proving.step_secs / fx.proving.steps as f64,
        fx.proving.compress_secs
    );
    println!("sync download by batch size (blocks of lookahead):");
    for batch in [1u32, 4, 16, 64] {
        let mut control = fresh(Mode::Control);
        let (result, down_a) = sync_from(&mut control, &fx.control, batch);
        result.unwrap();
        let mut recursive = fresh(Mode::Recursive);
        let (result, down_b) = sync_from(&mut recursive, &fx.recursive, batch);
        result.unwrap();
        assert_eq!(recursive.chain.hashes, honest.hashes);
        println!("  batch {batch:>3}      {:>10} {:>12}", down_a.down, down_b.down);
    }
    assert!(db.chain < da.chain);
    let saved = da.chain - db.chain;
    if saved > 2 * (db.proof + db.tree) {
        assert!(db.chain + db.proof + db.tree < da.chain);
        assert!(sb.down < sa.down);
    }

    // The synced node takes over as prover, the chain grows, and a third node syncs from it.
    let mut world = fx.world.clone();
    yb.adopt_ivc(&fx.recursive.serve(&[REQ_IVC])).unwrap();
    for _ in 0..4 + rng.below(5) {
        yb.accept_live(world.next_block()).unwrap();
    }
    let target = yb.chain.tfc_count() - rng.below(3).min(yb.chain.tfc_count());
    let extended = yb.prove_to(target).unwrap();
    let mut zb = fresh(Mode::Recursive);
    let (result, sz) = sync_from(&mut zb, &yb, 1 + rng.below(12) as u32);
    result.unwrap();
    assert_eq!(zb.chain.hashes, world.chain.hashes);
    assert!(zb.chain.blocks == yb.chain.blocks, "seed {}: the third node keeps what its peer keeps", seed());
    let dz = zb.flush(&scratch("third")).unwrap();
    println!(
        "after {} more blocks ({} more certificates proven by the node that synced): proof {} B, was {} B; third node downloaded {} B",
        world.chain.len() - honest.len(),
        extended.steps,
        dz.proof,
        db.proof,
        sz.down
    );
}

#[test]
fn b_control_cannot_sync_without_every_certificate() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xB1);
    let mut node = fresh(Mode::Control);
    let (result, _) = sync_from(&mut node, &fx.recursive, 1 + rng.below(12) as u32);
    assert_eq!(result, Err(Reject::NoCertificate));
    assert_eq!(node.chain.tfc_count(), 0, "the control node accepted a certificate it could not check");
    assert_honest_prefix(&node, &fx.world.chain, "control from a stripped peer");

    // The check the control node does make: a certificate short of a quorum, or with one bad
    // signature, in a block that is otherwise valid.
    for _ in 0..8 {
        let k = 1 + rng.below(fx.control.chain.tfc_count());
        let at = fx.control.chain.first_block[(k - 1) as usize];
        let mut chain = fx.control.chain.clone();
        chain.truncate(at);
        let mut block = fx.control.chain.blocks[at as usize].clone();
        let roster = chain.rosters[(k - 1) as usize].clone();
        let Some(Pointer { sigs: Sigs::Full(list), .. }) = &mut block.pointer else { panic!("the control node keeps signatures") };
        if rng.chance(50) {
            while roster.is_quorum(list.iter().map(|(pos, _)| roster.stakes[*pos as usize] as u128).sum()) {
                list.remove(rng.below(list.len() as u64) as usize);
            }
        } else {
            let i = rng.below(list.len() as u64) as usize;
            list[i].1.chain[rng.below(lms::CHAINS as u64) as usize] += F::ONE;
        }
        block.mine();
        assert_eq!(chain.apply(block).err(), Some(Reject::BadCertificate), "seed {} certificate {k}", seed());
    }
}

fn mutate(bytes: &mut Vec<u8>, rng: &mut Rng) {
    if bytes.is_empty() {
        bytes.push(rng.next() as u8);
        return;
    }
    let len = bytes.len() as u64;
    let at = rng.below(len) as usize;
    match rng.below(6) {
        0 => bytes[at] ^= 1 << rng.below(8),
        1 => bytes[at] = rng.next() as u8,
        2 => bytes.truncate(at),
        3 => {
            for _ in 0..1 + rng.below(40) {
                bytes.push(rng.next() as u8);
            }
        }
        4 => {
            let n = (1 + rng.below(64) as usize).min(bytes.len() - at);
            let chunk = bytes[at..at + n].to_vec();
            let to = rng.below(len - n as u64 + 1) as usize;
            bytes[to..to + n].copy_from_slice(&chunk);
        }
        _ => {
            let n = (1 + rng.below(32) as usize).min(bytes.len() - at);
            bytes[at..at + n].fill(0);
        }
    }
}

#[test]
fn c_tampered_sync_never_takes_a_foreign_block() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xC1);
    let honest = &fx.world.chain;
    let mut clean_responses: BTreeMap<(bool, u32), u64> = BTreeMap::new();
    let mut outcomes: BTreeMap<String, u32> = BTreeMap::new();
    for iteration in 0..200 {
        let recursive = rng.chance(85);
        let (mode, server) = if recursive { (Mode::Recursive, &fx.recursive) } else { (Mode::Control, &fx.control) };
        let batch = 1 + rng.below(12) as u32;
        let total = *clean_responses.entry((recursive, batch)).or_insert_with(|| {
            let mut node = fresh(mode);
            let (result, stats) = sync_from(&mut node, server, batch);
            result.unwrap();
            assert_eq!(node.chain.hashes, honest.hashes);
            stats.requests
        });
        let target = rng.below(total);
        let mut mutation = Rng::from_seed(rng.next());
        let mut served = 0u64;
        let mut node = fresh(mode);
        let mut stats = SyncStats::default();
        let result = node.sync(
            &mut |req: &[u8]| {
                let mut resp = server.serve(req);
                if served == target {
                    mutate(&mut resp, &mut mutation);
                }
                served += 1;
                resp
            },
            batch,
            &mut stats,
        );
        let context = format!("seed {} iteration {iteration} ({mode:?}, batch {batch}, response {target})", seed());
        assert_honest_prefix(&node, honest, &context);
        *outcomes.entry(format!("{result:?}")).or_insert(0) += 1;
    }
    println!("tamper outcomes: {outcomes:?}");
    for needed in ["Err(BadRange)", "Err(BadProof)", "Err(Decode)", "Err(BadPow)"] {
        assert!(outcomes.contains_key(needed), "seed {}: the campaign never reached {needed}", seed());
    }
}

#[test]
fn d_history_resigned_by_another_roster_is_refused() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xD1);
    let genesis = fx.world.genesis();
    let mut keys = World::make_keys(seed() ^ 0xBAD, ROSTER);
    let pks: [F; ROSTER] = std::array::from_fn(|j| keys[j].public);
    let stakes: [u64; ROSTER] = std::array::from_fn(|_| 1 + rng.below(1000));
    let certificates = 1 + rng.below(2);

    let mut chain = ChainState::new(genesis.clone());
    let mut leaves = Vec::new();
    let mut ivc: Option<Ivc> = None;
    for _ in 0..SIGMA + certificates + rng.below(3) {
        let height = chain.len();
        let mut pointer = chain.blocks[chain.blocks.len() - 1].pointer.clone();
        if height > SIGMA && chain.tfc_count() < certificates {
            let template = Template {
                snapshot: chain.hashes[(height - SIGMA) as usize],
                bft_height: chain.tfc_count() + 1,
                round: 0,
            };
            let t = template.digest();
            let mut w = StepWitness::dummy();
            w.t = t;
            w.pks = pks;
            w.stakes = stakes;
            w.signed = [true; ROSTER];
            w.sigs = std::array::from_fn(|j| keys[j].sign(&t));
            let list: Vec<(u8, lms::Signature)> = w.sigs.iter().cloned().enumerate().map(|(j, s)| (j as u8, s)).collect();
            if let Some(ivc) = ivc.as_mut() {
                ivc_step(ivc, &w).unwrap();
            } else {
                ivc = Some(ivc_new(&w).unwrap());
            }
            leaves.push(leaf_of(t, roster_commitment(&pks, &stakes), w.signers()));
            pointer = Some(Pointer { template, sigs: Sigs::Hash(Sigs::Full(list).hash(), w.signers()) });
        }
        let mut block = Block { height, prev: chain.hashes[chain.hashes.len() - 1], nonce: rng.next(), ops: Vec::new(), pointer };
        block.mine();
        chain.apply(block).unwrap();
    }
    let bytes = compress(ivc.as_ref().unwrap()).unwrap();
    let tree = CertTree::from_leaves(&leaves);
    let root = verify_compressed(&bytes, certificates).expect("the forged history has a valid proof of its own roster");
    assert_eq!(root, tree.root_as_of(certificates));
    let forger = Node {
        mode: Mode::Recursive,
        chain,
        tree,
        proof: Some(TipProof { n: certificates, root, bytes }),
        ivc: None,
        ivc_n: 0,
    };

    let mut node = fresh(Mode::Recursive);
    let (result, _) = sync_from(&mut node, &forger, 1 + rng.below(12) as u32);
    assert_eq!(result, Err(Reject::BadRange));
    assert_eq!(node.chain.tfc_count(), 0);
    assert_honest_prefix(&node, &fx.world.chain, "forged roster");
}

#[test]
fn e_history_with_one_certificate_changed_is_refused() {
    let mut rng = Rng::from_seed(seed() ^ 0xE1);
    changed_certificate_is_refused(false, &mut rng);
    changed_certificate_is_refused(true, &mut rng);
}

fn changed_certificate_is_refused(lie_about_signers: bool, rng: &mut Rng) {
    let fx = fixture();
    let honest = &fx.recursive;
    let proven = honest.proof.as_ref().unwrap().n;
    let k = 1 + rng.below(proven);
    let lie_bit = 1u8 << rng.below(ROSTER as u64);
    let start = honest.chain.first_block[(k - 1) as usize] as usize;
    let mut blocks = honest.chain.blocks.clone();
    let mut renamed: HashMap<Bytes32, Bytes32> = HashMap::new();
    for height in start..blocks.len() {
        if height > start {
            blocks[height].prev = blocks[height - 1].hash();
        }
        if let Some(pointer) = &mut blocks[height].pointer {
            if pointer.template.bft_height == k {
                // A lie about who signed changes no block hash; only the range proof catches it.
                match &mut pointer.sigs {
                    Sigs::Hash(_, signers) if lie_about_signers => *signers ^= lie_bit,
                    _ => pointer.template.round ^= 1,
                }
            }
            if let Some(new) = renamed.get(&pointer.template.snapshot) {
                pointer.template.snapshot = *new;
            }
        }
        blocks[height].mine();
        renamed.insert(honest.chain.hashes[height], blocks[height].hash());
    }
    // Past the proof the certificates still carry signatures, which no longer fit the renamed blocks.
    if honest.chain.tfc_count() > proven {
        blocks.truncate(honest.chain.first_block[proven as usize] as usize);
    }
    let mut forger = Node::load_unchecked(Mode::Recursive, &blocks).unwrap();
    forger.proof = honest.proof.clone();
    // The forger answers with the honest tree's range proofs, the best it can offer.
    forger.tree = honest.tree.clone();

    let mut node = fresh(Mode::Recursive);
    let (result, _) = sync_from(&mut node, &forger, 1 + rng.below(12) as u32);
    println!("changed certificate {k}: {}", if lie_about_signers { "who signed" } else { "the round" });
    assert_eq!(result, Err(Reject::BadRange), "seed {} certificate {k}", seed());
    assert!(node.chain.tfc_count() < k);
    assert_honest_prefix(&node, &fx.world.chain, "one certificate changed");
}

#[test]
fn f_proof_refuses_a_step_without_a_quorum() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0x71);
    let k = 1 + rng.below(fx.control.chain.tfc_count());
    let good = fx.control.witness_for(k).unwrap();
    // The first step of a proof can be any certificate: the tree it builds just starts there.
    let ivc = ivc_new(&good).unwrap();
    let leaf = leaf_of(good.t, roster_commitment(&good.pks, &good.stakes), good.signers());
    assert_eq!(ivc_verify(&ivc, 1), Some(CertTree::from_leaves(&[leaf]).root_as_of(1)));

    let signers: Vec<usize> = (0..ROSTER).filter(|j| good.signed[*j]).collect();
    for _ in 0..3 {
        let mut bad = good.clone();
        let signer = signers[rng.below(signers.len() as u64) as usize];
        let kind = rng.below(5);
        match kind {
            0 => {
                // Unsign seats until what is left is no quorum.
                let total: u128 = bad.stakes.iter().map(|s| *s as u128).sum();
                for j in &signers {
                    let signed: u128 = (0..ROSTER).filter(|i| bad.signed[*i]).map(|i| bad.stakes[i] as u128).sum();
                    if 3 * signed <= 2 * total {
                        break;
                    }
                    bad.signed[*j] = false;
                }
            }
            1 => bad.sigs[signer].chain[rng.below(lms::CHAINS as u64) as usize] += F::ONE,
            2 => bad.sigs[signer].path[rng.below(lms::KEY_TREE_HEIGHT as u64) as usize] += F::ONE,
            3 => bad.t += F::ONE,
            _ => bad.pks[signer] += F::ONE,
        }
        let refused = match ivc_new(&bad) {
            Err(_) => true,
            Ok(ivc) => ivc_verify(&ivc, 1).is_none(),
        };
        assert!(refused, "seed {} certificate {k} corruption {kind}", seed());
    }
}

#[test]
fn g_tree_and_signatures_agree_with_themselves() {
    let mut rng = Rng::from_seed(seed() ^ 0x61);
    for _ in 0..20 {
        let len = 1 + rng.below(200);
        let leaves: Vec<F> = (0..len).map(|_| F::from(rng.next())).collect();
        let tree = CertTree::from_leaves(&leaves);
        let n = 1 + rng.below(len);
        let a = rng.below(n);
        let b = a + 1 + rng.below(n - a);
        let root = tree.root_as_of(n);
        assert_eq!(root, CertTree::from_leaves(&leaves[..n as usize]).root_as_of(n));
        let proof = tree.range_proof(a, b, n);
        let mut range = leaves[a as usize..b as usize].to_vec();
        assert_eq!(range_root(&range, a, &proof), Some(root));
        let at = rng.below(b - a) as usize;
        range[at] += F::ONE;
        assert_ne!(range_root(&range, a, &proof), Some(root));
        range[at] -= F::ONE;
        if a > 0 {
            assert_ne!(range_root(&range, a - 1, &proof), Some(root));
        }
    }
    let mut key = key_pool()[rng.below(6) as usize].clone();
    for _ in 0..5 {
        let t = F::from(rng.next()) * F::from(rng.next());
        let sig = key.sign(&t);
        assert!(lms::verify(&key.public, &t, &sig));
        assert!(!lms::verify(&key.public, &(t + F::ONE), &sig));
        let mut bad = sig.clone();
        bad.chain[rng.below(lms::CHAINS as u64) as usize] += F::ONE;
        assert!(!lms::verify(&key.public, &t, &bad));
    }
}
