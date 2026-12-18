//! Every test draws its shape from one seed, new each run and printed first; `TFC_SEED=<n>`
//! replays a run. Run with `--test-threads=1`: the prover uses every core by itself.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use ff::Field;
use crosslink_zkp::cert::{
    make_evidence, overlap, seat_message, seat_root, verify_evidence, Cert, Identity, Reject, Roster, ROSTER,
};
use crosslink_zkp::chain::{Block, ChainState, NewBody, ParentLink, Pointer, Slot, TfcBody, SIGMA};
use crosslink_zkp::circuit::{aggregate, check_step, compress, ivc_new, ivc_step, ivc_verify, verify_compressed, z0, Ivc, StepWitness};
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
    aggregate: Vec<u8>,
    aggregate_secs: f64,
    aggregate_witness: StepWitness,
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let mut rng = Rng::from_seed(seed() ^ 0xF1);
        let n_blocks = 24 + rng.below(11);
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
        let provable = recursive.provable();
        assert!(provable > lag + 3, "seed {}: only {provable} final certificates", seed());
        let proving = recursive.prove_to(provable - lag).unwrap();
        println!(
            "fixture: {n_blocks} blocks, {} TFCs, {} certificates, {} proven, {:.1} s a step, {:.1} s to compress",
            recursive.chain.tfc_count(),
            recursive.chain.leaf_count(),
            provable - lag,
            proving.step_secs / proving.steps as f64,
            proving.compress_secs
        );
        let aggregate_witness = control.witness_for(rng.below(provable)).unwrap();
        let start = Instant::now();
        let aggregate = aggregate(&aggregate_witness).unwrap();
        let aggregate_secs = start.elapsed().as_secs_f64();
        Fixture { world, control, recursive, proving, aggregate, aggregate_secs, aggregate_witness }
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

/// What every sync must leave true, whatever the peer sent: no TFC the honest chain lacks, and no
/// finalized block that differs from the honest chain's.
fn assert_honest_prefix(node: &Node, honest: &ChainState, context: &str) {
    let tfcs = node.chain.tfcs.len();
    assert!(tfcs <= honest.tfcs.len() && node.chain.tfcs[..] == honest.tfcs[..tfcs], "{context}: a foreign TFC");
    let finalized = node.final_height as usize;
    assert!(node.chain.hashes[..=finalized] == honest.hashes[..=finalized], "{context}: a foreign finalized block");
    assert_eq!(node.tree.len(), node.chain.leaf_count(), "{context}: tree out of step");
}

fn full_certs(chain: &ChainState) -> Vec<Cert> {
    let mut out = Vec::new();
    for src in &chain.sources {
        let (_, cert) = chain.cert_at(src);
        if cert.is_full() {
            out.push(cert);
        }
    }
    out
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
    let certs = full_certs(&fx.control.chain);
    let avg_signers = certs.iter().map(|c| c.bitmap().count_ones() as f64).sum::<f64>() / certs.len() as f64;
    let leaves = honest.leaf_count();
    let agg = fx.aggregate.len() as u64;
    // A node that keeps one compressed one-step proof per certificate in place of its signatures.
    let dc_chain = db.chain + leaves * agg;
    println!("--- A/B, seed {} ---", seed());
    println!(
        "chain: {blocks} blocks, {} TFCs, {leaves} certificates ({:.2} a TFC), {proven} proven",
        honest.tfc_count(),
        leaves as f64 / honest.tfc_count() as f64
    );
    println!("signature: {SIGNATURE_BYTES} B, {avg_signers:.2} signers a certificate on average");
    println!(
        "aggregate: one compressed proof a certificate, {agg} B, {:.1} s to make",
        fx.aggregate_secs
    );
    println!("                     control    recursive    aggregate");
    println!("disk, blocks      {:>10} {:>12} {:>12}", da.chain, db.chain, dc_chain);
    println!("disk, proof       {:>10} {:>12} {:>12}", da.proof, db.proof, 0);
    println!("disk, cert tree   {:>10} {:>12} {:>12}", da.tree, db.tree, 0);
    println!(
        "disk, total       {:>10} {:>12} {:>12}",
        da.chain + da.proof + da.tree,
        db.chain + db.proof + db.tree,
        dc_chain
    );
    println!("sync, downloaded  {:>10} {:>12} {:>12}", sa.down, sb.down, sb.down - db.proof + leaves * agg);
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
    let target = yb.provable() - rng.below(3).min(yb.provable() - yb.ivc_n);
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
    assert_eq!(node.chain.leaf_count(), 0, "the control node accepted a certificate it could not check");
    assert_honest_prefix(&node, &fx.world.chain, "control from a stripped peer");

    // The checks the control node does make, on a block that is otherwise valid: a certificate
    // short of a quorum, one with a bad signature, one with a signer more than it needs, and a
    // parent link whose signatures are not the ones its bitmap and root name.
    let jumps: Vec<u64> = (1..fx.control.chain.len()).filter(|h| !fx.control.chain.blocks[*h as usize].bodies.is_empty()).collect();
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    for _ in 0..16 {
        let at = jumps[rng.below(jumps.len() as u64) as usize];
        let mut chain = fx.control.chain.clone();
        chain.truncate(at);
        let mut block = fx.control.chain.blocks[at as usize].clone();
        let k = block.pointer.as_ref().unwrap().bft_height;
        let roster = fx.control.chain.rosters[(k - 1) as usize].clone();
        let kind = rng.below(4);
        let expected = match kind {
            3 => {
                let Some(nb) = block.bodies.iter_mut().find(|nb| nb.parent_entries.is_some()) else { continue };
                let entries = nb.parent_entries.as_mut().unwrap();
                let i = rng.below(entries.len() as u64) as usize;
                entries[i].1.path[rng.below(lms::KEY_TREE_HEIGHT as u64) as usize] += F::ONE;
                Reject::BadParent
            }
            _ => {
                let Some(Pointer { cert: Cert::Full { entries, .. }, .. }) = &mut block.pointer else { panic!("the control node keeps signatures") };
                match kind {
                    0 => {
                        while roster.is_quorum(entries.iter().map(|(j, _)| roster.stakes[*j as usize] as u128).sum()) {
                            entries.remove(rng.below(entries.len() as u64) as usize);
                        }
                        Reject::BadCertificate
                    }
                    1 => {
                        let i = rng.below(entries.len() as u64) as usize;
                        entries[i].1.chain[rng.below(lms::CHAINS as u64) as usize] += F::ONE;
                        Reject::BadCertificate
                    }
                    _ => {
                        let precommits = &fx.world.precommits[(k - 1) as usize];
                        let extra = (0..ROSTER).find(|j| precommits[*j].is_some() && !entries.iter().any(|(e, _)| *e as usize == *j));
                        let Some(j) = extra else { continue };
                        entries.push((j as u16, precommits[j].clone().unwrap()));
                        entries.sort_by_key(|(e, _)| *e);
                        Reject::NotMinimal
                    }
                }
            }
        };
        block.mine();
        assert_eq!(chain.apply(block).err(), Some(expected), "seed {} block {at} kind {kind}", seed());
        *seen.entry(format!("{expected:?}")).or_insert(0) += 1;
    }
    println!("control refusals: {seen:?}");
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

/// A set of staked seats that is a quorum of `roster` and needs every member.
fn minimal_bitmap(roster: &Roster, rng: &mut Rng) -> u16 {
    let mut seats: Vec<usize> = (0..ROSTER).filter(|j| roster.stakes[*j] > 0).collect();
    for i in (1..seats.len()).rev() {
        seats.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let mut bitmap = 0u16;
    for j in seats {
        if roster.is_quorum(roster.stake_of(bitmap)) {
            break;
        }
        bitmap |= 1 << j;
    }
    for j in 0..ROSTER {
        if bitmap >> j & 1 == 1 && roster.is_quorum(roster.stake_of(bitmap & !(1 << j))) {
            bitmap &= !(1 << j);
        }
    }
    bitmap
}

#[test]
fn d_history_resigned_by_another_roster_is_refused() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xD1);
    let genesis = fx.world.genesis();
    let roster = fx.world.chain.rosters[0].clone();
    let keys = World::make_keys(seed() ^ 0xBAD, ROSTER);
    let pks: Vec<F> = keys.iter().map(|k| k.public).collect();
    let tfcs = 1 + rng.below(2);

    // Each certificate names seats that are a minimal quorum of the honest roster, so it passes
    // every check that needs no signature; the proof is of the forger's own roster.
    let forge = |rng: &mut Rng, identity: &Identity| -> (StepWitness, Cert) {
        let bitmap = minimal_bitmap(&roster, rng);
        let t = identity.digest();
        let mut w = StepWitness::dummy(ROSTER);
        w.t = t;
        w.pks = pks.clone();
        for j in 0..ROSTER {
            w.signed[j] = bitmap >> j & 1 == 1;
            w.stakes[j] = if w.signed[j] { 1000 } else { 1 };
            if w.signed[j] {
                w.sigs[j] = keys[j].sign(&seat_message(t, pks[j]));
            }
        }
        let cert = Cert::Stripped { round: identity.round, bitmap: w.bitmap() as u16, r: seat_root(&w.seat_leaves()) };
        (w, cert)
    };

    let mut chain = ChainState::new(genesis.clone());
    let mut leaves = Vec::new();
    let mut ivc: Option<Ivc> = None;
    let push = |w: &StepWitness, leaves: &mut Vec<F>, ivc: &mut Option<Ivc>| {
        match ivc.as_mut() {
            Some(ivc) => ivc_step(ivc, w).unwrap(),
            None => *ivc = Some(ivc_new(w).unwrap()),
        }
        leaves.push(w.leaf());
    };
    let mut last: Option<Identity> = None;
    for _ in 0..SIGMA + 1 + tfcs + rng.below(3) {
        let height = chain.len();
        let mut pointer = chain.blocks[chain.blocks.len() - 1].pointer.clone();
        let mut bodies = Vec::new();
        if height > SIGMA && chain.tfc_count() < tfcs {
            let h = chain.tfc_count() + 1;
            let mut parent = None;
            if let Some(prev) = &last {
                let (w, cert) = forge(&mut rng, prev);
                push(&w, &mut leaves, &mut ivc);
                parent = Some(ParentLink { id: prev.id, round: prev.round, bitmap: cert.bitmap(), r: cert.r() });
            }
            let body = TfcBody { bft_height: h, snapshot: chain.hashes[(height - SIGMA) as usize], parent };
            let identity = Identity { id: body.id(), bft_height: h, round: 0 };
            let (w, cert) = forge(&mut rng, &identity);
            push(&w, &mut leaves, &mut ivc);
            pointer = Some(Pointer { bft_height: h, id: identity.id, cert });
            bodies.push(NewBody { body, parent_entries: None });
            last = Some(identity);
        }
        let prev = chain.hashes[chain.hashes.len() - 1];
        let mut block = Block { height, prev, nonce: rng.next(), ops: Vec::new(), pointer, bodies };
        block.mine();
        chain.apply(block).unwrap();
    }
    let n = leaves.len() as u64;
    assert_eq!(n, chain.leaf_count());
    let bytes = compress(ivc.as_ref().unwrap(), ROSTER).unwrap();
    let tree = CertTree::from_leaves(&leaves);
    let root = verify_compressed(&bytes, ROSTER, n).expect("the forged history has a valid proof of its own roster");
    assert_eq!(root, tree.root_as_of(n));
    let final_height = chain.finalized_height();
    let forger = Node {
        mode: Mode::Recursive,
        chain,
        tree,
        final_height,
        proof: Some(TipProof { n, root, bytes }),
        ivc: None,
        ivc_n: 0,
    };

    let mut node = fresh(Mode::Recursive);
    let (result, _) = sync_from(&mut node, &forger, 1 + rng.below(12) as u32);
    assert_eq!(result, Err(Reject::BadRange));
    assert_eq!(node.chain.leaf_count(), 0);
    assert_honest_prefix(&node, &fx.world.chain, "forged roster");
}

#[test]
fn e_history_with_one_certificate_changed_is_refused() {
    let mut rng = Rng::from_seed(seed() ^ 0xE1);
    for i in 0..4 {
        changed_certificate_is_refused(i % 2 == 1, &mut rng);
    }
}

/// Rewrites every block from `start` on so it links to the rewritten ones before it: new parent
/// hashes, snapshots and TFC ids, each block mined again.
fn relink(blocks: &mut [Block], start: usize, old_hashes: &[Bytes32]) {
    let mut hashes: HashMap<Bytes32, Bytes32> = HashMap::new();
    let mut ids: HashMap<Bytes32, Bytes32> = HashMap::new();
    for height in start..blocks.len() {
        if height > start {
            blocks[height].prev = blocks[height - 1].hash();
        }
        for nb in &mut blocks[height].bodies {
            let old = nb.body.id();
            if let Some(new) = hashes.get(&nb.body.snapshot) {
                nb.body.snapshot = *new;
            }
            if let Some(link) = &mut nb.body.parent {
                if let Some(new) = ids.get(&link.id) {
                    link.id = *new;
                }
            }
            ids.insert(old, nb.body.id());
        }
        let parent = if height > start { blocks[height - 1].pointer.clone() } else { None };
        let repeats = parent.as_ref().is_some_and(|pp| blocks[height].pointer.as_ref().is_some_and(|p| p.bft_height == pp.bft_height));
        if repeats {
            blocks[height].pointer = parent;
        } else if let Some(p) = &mut blocks[height].pointer {
            if let Some(new) = ids.get(&p.id) {
                p.id = *new;
            }
        }
        blocks[height].mine();
        hashes.insert(old_hashes[height], blocks[height].hash());
    }
}

fn changed_certificate_is_refused(lie_about_signers: bool, rng: &mut Rng) {
    let fx = fixture();
    let honest = &fx.recursive;
    let proven = honest.proof.as_ref().unwrap().n;
    let pointers: Vec<u64> = (0..proven).filter(|i| honest.chain.sources[*i as usize].slot == Slot::Pointer).collect();
    assert!(!pointers.is_empty(), "seed {}: no proven pointer certificate", seed());
    let i = pointers[rng.below(pointers.len() as u64) as usize];
    let start = honest.chain.sources[i as usize].block as usize;
    let mut blocks = honest.chain.blocks.clone();
    let pointer = blocks[start].pointer.as_mut().unwrap();
    let Cert::Stripped { round, bitmap, .. } = &mut pointer.cert else { panic!("a proven certificate is stripped") };
    if lie_about_signers {
        *bitmap ^= 1 << rng.below(ROSTER as u64);
    } else {
        *round ^= 1;
    }
    relink(&mut blocks, start, &honest.chain.hashes);
    // Past the proof the certificates still carry signatures, which no longer fit the renamed blocks.
    let keep = (start + 1..blocks.len())
        .find(|h| {
            let b = &blocks[*h];
            b.pointer.as_ref().is_some_and(|p| p.cert.is_full()) || b.bodies.iter().any(|nb| nb.parent_entries.is_some())
        })
        .unwrap_or(blocks.len());
    blocks.truncate(keep);
    let what = if lie_about_signers { "who signed" } else { "the round" };
    let mut forger = match Node::load_unchecked(Mode::Recursive, &blocks) {
        Ok(node) => node,
        Err(reject) => {
            println!("changed certificate {i}, {what}: the chain itself refuses it, {reject:?}");
            assert!(matches!(reject, Reject::BadCertificate | Reject::NotMinimal), "seed {} certificate {i}: {reject:?}", seed());
            return;
        }
    };
    forger.proof = honest.proof.clone();
    // The forger answers with the honest tree's range proofs, the best it can offer.
    forger.tree = honest.tree.clone();

    let mut node = fresh(Mode::Recursive);
    let (result, _) = sync_from(&mut node, &forger, 1 + rng.below(12) as u32);
    println!("changed certificate {i}, {what}: {result:?}");
    assert!(
        // NoCertificate: the change can stop a certificate's leaf from merging with the one before
        // it, which moves every later leaf, so a stripped certificate falls outside the proof.
        matches!(result, Err(Reject::BadRange | Reject::BadCertificate | Reject::NotMinimal | Reject::NoCertificate)),
        "seed {} certificate {i}: {result:?}",
        seed()
    );
    assert!(node.chain.len() <= start as u64);
    assert_honest_prefix(&node, &fx.world.chain, "one certificate changed");
}

#[test]
fn f_proof_refuses_a_step_without_a_quorum() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0x71);

    // The aggregate is the one-step proof: it verifies to the tree of its one leaf.
    let w = &fx.aggregate_witness;
    let root = CertTree::from_leaves(&[w.leaf()]).root_as_of(1);
    assert_eq!(verify_compressed(&fx.aggregate, ROSTER, 1), Some(root));
    let mut bad = fx.aggregate.clone();
    mutate(&mut bad, &mut rng);
    if bad != fx.aggregate {
        assert_ne!(verify_compressed(&bad, ROSTER, 1), Some(root));
    }

    let i = rng.below(fx.control.chain.leaf_count());
    let good = fx.control.witness_for(i).unwrap();
    // The first step of a proof can be any certificate: the tree it builds just starts there.
    let ivc = ivc_new(&good).unwrap();
    assert_eq!(ivc_verify(&ivc, ROSTER, 1), Some(CertTree::from_leaves(&[good.leaf()]).root_as_of(1)));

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
            Ok(ivc) => ivc_verify(&ivc, ROSTER, 1).is_none(),
        };
        assert!(refused, "seed {} certificate {i} corruption {kind}", seed());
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
    let key = key_pool()[rng.below(6) as usize].clone();
    for _ in 0..5 {
        let t = F::from(rng.next()) * F::from(rng.next());
        let sig = key.sign(&t);
        assert!(lms::verify(&key.public, &t, &sig));
        assert!(!lms::verify(&key.public, &(t + F::ONE), &sig));
        let bytes = sig.to_bytes();
        assert_eq!(bytes.len(), SIGNATURE_BYTES);
        assert!(lms::verify_bytes(&key.public, &t, &bytes));
        let mut bad = sig.clone();
        bad.chain[rng.below(lms::CHAINS as u64) as usize] += F::ONE;
        assert!(!lms::verify(&key.public, &t, &bad));
    }
    let before = key.used();
    let all = key.capacity();
    key.skip_to(all);
    assert!(key.try_sign(&F::ONE).is_none(), "a key signs past its last one-time key");
    assert!(before < all);
}

#[test]
fn h_forks_reorganize_only_above_finality() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0x81);
    let mut outcomes: BTreeMap<String, u32> = BTreeMap::new();
    for round in 0..6 {
        let base = if round % 2 == 0 { &fx.control } else { &fx.recursive };
        let len = base.chain.len();
        let above = base.final_height + 1;
        let fork = if above < len && rng.chance(70) { above + rng.below(len - above) } else { 1 + rng.below(len - 1) };
        let mut world = fx.world.clone();
        world.rng = Rng::from_seed(rng.next());
        world.chain.truncate(fork);
        let tfcs = world.chain.tfc_count() as usize;
        world.rounds.truncate(tfcs);
        world.precommits.truncate(tfcs);
        let longer = rng.chance(80);
        let count = if longer { len - fork + 1 + rng.below(3) } else { (len - fork).max(1) - rng.below(2).min(len - fork - 1) };
        let branch: Vec<Block> = (0..count).map(|_| world.next_block()).collect();
        let mut node = base.clone();
        let result = node.reorg(fork, &branch);
        let context = format!("seed {} fork at {fork} of {len}, {count} blocks", seed());
        if fork <= base.final_height {
            assert_eq!(result, Err(Reject::BelowFinality), "{context}");
        } else if !longer {
            assert_eq!(result, Err(Reject::NotLonger), "{context}");
        } else {
            result.unwrap();
            assert_eq!(node.chain.hashes, world.chain.hashes, "{context}");
            assert_eq!(node.tree.leaves(), &world.chain.leaves[..], "{context}");
            assert!(node.final_height >= base.final_height);
            if let Some(proof) = &node.proof {
                assert_eq!(node.tree.root_as_of(proof.n), proof.root, "{context}: the proof outlives the reorganization");
                let mut synced = fresh(node.mode);
                let (result, _) = sync_from(&mut synced, &node, 1 + rng.below(12) as u32);
                result.unwrap();
                assert_eq!(synced.chain.hashes, node.chain.hashes, "{context}");
            }
        }
        if result.is_err() {
            assert_eq!(node.chain.hashes, base.chain.hashes, "{context}: a refused fork changed the chain");
        }
        *outcomes.entry(format!("{result:?}")).or_insert(0) += 1;
    }
    println!("fork outcomes: {outcomes:?}");
}

#[test]
fn i_equivocation_is_named_and_proven() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0x91);
    let chain = &fx.control.chain;
    let mut world = fx.world.clone();
    let mut checked = 0;
    for _ in 0..8 {
        let i = rng.below(chain.leaf_count());
        let src = chain.sources[i as usize];
        let (identity, cert_a) = chain.cert_at(&src);
        let roster = chain.rosters[(src.bft_height - 1) as usize].clone();
        // The same seats sign another value at the same height and round.
        let other = Identity { id: [rng.next() as u8; 32], ..identity };
        if other.id == identity.id {
            continue;
        }
        let t = other.digest();
        let mut precommits = vec![None; ROSTER];
        for j in 0..ROSTER {
            if roster.stakes[j] > 0 {
                let key = world.keys.iter_mut().find(|k| k.public == roster.pks[j]).unwrap();
                precommits[j] = key.try_sign(&seat_message(t, roster.pks[j]));
            }
        }
        let Some(entries) = World::choose(&mut rng, &roster, &precommits) else { continue };
        let cert_b = Cert::Full { round: other.round, entries };
        let both = overlap(cert_a.bitmap(), cert_b.bitmap());
        let stake: u128 = both.iter().map(|j| roster.stakes[*j] as u128).sum();
        assert!(3 * stake > roster.total(), "seed {}: two quorums overlap in more than a third of the stake", seed());
        // A node that kept only the bitmaps names the same seats.
        assert_eq!(overlap(cert_a.stripped().bitmap(), cert_b.stripped().bitmap()), both);
        let commitments = [cert_a.commitment(identity.digest()), cert_b.commitment(t)];
        for &j in &both {
            let ev = make_evidence(j, (&identity, &cert_a), (&other, &cert_b)).unwrap();
            assert!(verify_evidence(&ev, &roster.pks[j], commitments), "seed {} seat {j}", seed());
            let mut bad = ev.clone();
            let side = rng.below(2) as usize;
            match rng.below(5) {
                0 => bad.sides[side].sig.chain[rng.below(lms::CHAINS as u64) as usize] += F::ONE,
                1 => bad.sides[side].path[0] += F::ONE,
                2 => bad.sides[side].bitmap ^= 1 << rng.below(ROSTER as u64),
                3 => bad.sides[side].identity.round += 1,
                _ => bad.seat = ((j + 1 + rng.below(ROSTER as u64 - 1) as usize) % ROSTER) as u16,
            }
            assert!(!verify_evidence(&bad, &roster.pks[j], commitments), "seed {} seat {j}: altered evidence", seed());
            let same = make_evidence(j, (&identity, &cert_a), (&identity, &cert_a));
            assert!(same.is_none(), "one certificate is no equivocation");
            checked += 1;
        }
    }
    println!("equivocation: {checked} pieces of evidence checked");
    assert!(checked > 0, "seed {}: no equivocation was built", seed());
}

#[test]
fn j_every_witness_value_is_pinned_by_a_constraint() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xA7);
    let mut families: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for _ in 0..2 {
        let i = rng.below(fx.control.chain.leaf_count());
        let mut w = fx.control.witness_for(i).unwrap();
        // A seat that holds stake and did not sign still has its signature's constraints checked.
        for j in 0..ROSTER {
            if !w.signed[j] && rng.chance(50) {
                w.sigs[j] = lms::Signature::zero();
            }
        }
        let mut z = z0();
        let tree = CertTree::from_leaves(&fx.control.chain.leaves[..i as usize]);
        if rng.chance(50) && i > 0 {
            let mut st = z0();
            st[0] = F::from(i);
            st[1] = tree.root_as_of(i);
            for l in 0..crosslink_zkp::tree::TREE_DEPTH {
                if (i >> l) & 1 == 1 {
                    st[2 + l] = tree.node_as_of(l, (i >> l) - 1, i);
                }
            }
            z = st;
        }
        let mut cs = check_step(&w, &z).unwrap();
        assert_eq!(cs.first_unsatisfied(), None, "seed {} certificate {i}: the honest witness fails", seed());
        let mut unpinned = Vec::new();
        for v in 0..cs.aux.len() {
            let name = cs.aux_names[v].clone();
            if name.starts_with('z') {
                continue;
            }
            let delta = F::from(rng.next()) + F::ONE;
            let refused = cs.refuses_change(v, delta);
            let mut parts: Vec<String> = name.split('/').filter(|p| !p.is_empty()).take(2).map(|p| {
                if p.starts_with("seat") { "seat*".to_string() } else { p.to_string() }
            }).collect();
            if parts.len() > 1 && parts[0] != "seat*" {
                parts.truncate(1);
            }
            let entry = families.entry(parts.join("/")).or_insert((0, 0));
            entry.0 += 1;
            if refused {
                entry.1 += 1;
            } else {
                unpinned.push(name);
            }
        }
        assert!(unpinned.is_empty(), "seed {} certificate {i}: {} values change freely, first {:?}", seed(), unpinned.len(), &unpinned[..unpinned.len().min(5)]);
        println!("step: {} constraints, {} private values, all pinned", cs.num_constraints(), cs.aux.len());
    }
    println!("values changed alone, by part: {families:?}");
}
