//! Every test draws its shape from one seed, new each run and printed first; `TFC_SEED=<n>`
//! replays a run. Run with `--test-threads=1`: the prover uses every core by itself.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use ff::Field;
use crosslink_zkp::cert::{
    make_evidence, overlap, seat_message, seat_root, tree_leaf, verify_evidence, Cert, Identity, Reject, Roster, ROSTER,
};
use crosslink_zkp::chain::{Block, ChainState, Item, NewBody, ParentLink, Pointer, TfcBody, Tree, SIGMA};
use crosslink_zkp::circuit::{aggregate, check_step, compress, ivc_new, ivc_step, ivc_verify, verify_compressed, z0, Ivc, StepWitness};
use crosslink_zkp::hash::{fresh_seed, Bytes32, Rng, F};
use crosslink_zkp::lms::{self, SecretKey, SIGNATURE_BYTES};
use crosslink_zkp::node::{tree_code, Mode, Node, ProveStats, SyncStats, TipProof, Track, REQ_IVC, TREES};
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

/// A finished honest history, held by one control node and one recursive node that has proven
/// both trees. The miners repeat one pointer for the blocks in `stall` while TFCs go on.
struct Fixture {
    world: World,
    /// Every arrival, in the order the world made it, with all signatures.
    log: Vec<Item>,
    stall: Range<u64>,
    control: Node,
    recursive: Node,
    proving: [ProveStats; 2],
    aggregate: Vec<u8>,
    aggregate_secs: f64,
    aggregate_witness: StepWitness,
}

/// The TFC tree leaves that arrived while the blocks in `blocks` were being mined.
fn leaves_during(log: &[Item], blocks: &Range<u64>) -> Vec<u64> {
    let mut next_block = 1;
    let mut out = Vec::new();
    for item in log {
        match item {
            Item::Block(_) => next_block += 1,
            Item::Tfc(nb) => {
                if blocks.contains(&next_block) && nb.body.bft_height >= 2 {
                    out.push(nb.body.bft_height - 2);
                }
            }
        }
    }
    out
}

/// The blocks whose new pointer names the newest TFC held when they arrived, before its child.
fn points_at_newest(log: &[Item]) -> usize {
    let (mut newest, mut last, mut count) = (0, 0, 0);
    for item in log {
        match item {
            Item::Tfc(nb) => newest = nb.body.bft_height,
            Item::Block(block) => {
                if let Some(p) = &block.pointer {
                    count += (p.bft_height != last && p.bft_height == newest) as usize;
                    last = p.bft_height;
                }
            }
        }
    }
    count
}

/// A block on `chain`'s tip with `pointer` and no stake change.
fn mined(chain: &ChainState, pointer: Option<Pointer>, rng: &mut Rng) -> Block {
    let prev = chain.hashes[chain.hashes.len() - 1];
    let mut block = Block { height: chain.len(), prev, nonce: rng.next(), ops: Vec::new(), pointer };
    block.mine();
    block
}

/// A branch from height `fork`, one block longer than `chain`, whose blocks all repeat the pointer
/// of block `fork - 1`.
fn repeat_branch(chain: &ChainState, fork: u64, rng: &mut Rng) -> Vec<Block> {
    let pointer = chain.blocks[(fork - 1) as usize].pointer.clone();
    let mut prev = chain.hashes[(fork - 1) as usize];
    let mut branch = Vec::new();
    for height in fork..=chain.len() {
        let mut block = Block { height, prev, nonce: rng.next(), ops: Vec::new(), pointer: pointer.clone() };
        block.mine();
        prev = block.hash();
        branch.push(block);
    }
    branch
}

/// A pointer to TFC `k` of the honest history, `nb`, signed by a random minimal quorum of its
/// precommits.
fn honest_pointer(chain: &ChainState, nb: &NewBody, rng: &mut Rng) -> Pointer {
    let k = nb.body.bft_height;
    let i = (k - 1) as usize;
    let entries = World::choose(rng, &chain.rosters[i], &fixture().world.precommits[i]).unwrap();
    Pointer { bft_height: k, id: nb.body.id(), cert: Cert::Full { round: fixture().world.rounds[i], entries } }
}

/// The first final block that repeats its parent's pointer `p`, where the PoW tree holds the
/// next new pointer's leaf too: the block and `p`'s leaf.
fn repeat_before_new(node: &Node) -> Option<(u64, u64)> {
    let chain = &node.chain;
    let top = node.final_height.min(chain.len() - 1);
    (2..=top).find_map(|h| {
        let j = chain.pointer_leaf(h)?;
        let repeat = chain.pow_ends[h as usize] == chain.pow_ends[h as usize - 1];
        (repeat && j + 2 <= node.provable(Tree::Pow)).then_some((h, j))
    })
}

fn deliver(items: Vec<Item>, nodes: &mut [&mut Node], log: &mut Vec<Item>) {
    for item in items {
        for node in nodes.iter_mut() {
            node.accept_item_live(item.clone()).unwrap();
        }
        log.push(item);
    }
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let mut rng = Rng::from_seed(seed() ^ 0xF1);
        let n_blocks = 14 + rng.below(5);
        let tfc_percent = 40 + rng.below(30);
        let stall_start = SIGMA + 3 + rng.below(4);
        let stall = stall_start..stall_start + 4 + rng.below(4);
        let lag = [rng.below(3), rng.below(2)];
        let mut world = World::new(rng.next(), key_pool().clone(), tfc_percent);
        world.stall = stall.clone();
        let mut control = Node::new(Mode::Control, world.genesis());
        let mut recursive = Node::new(Mode::Recursive, world.genesis());
        let mut log = Vec::new();
        loop {
            let mut items = Vec::new();
            // The finalizers go on deciding while the miners stall.
            if stall.contains(&world.chain.len()) {
                items.extend(world.next_tfc().map(Item::Tfc));
            }
            items.extend(world.step());
            deliver(items, &mut [&mut control, &mut recursive], &mut log);
            let ready = world.chain.len() >= n_blocks.max(stall.end + 2)
                && control.provable(Tree::Tfc) >= lag[0] + 3
                && control.provable(Tree::Pow) >= lag[1] + 2
                && repeat_before_new(&control).is_some()
                && leaves_during(&log, &stall).len() >= 2
                && points_at_newest(&log) >= 1;
            if ready {
                break;
            }
            assert!(world.chain.len() < n_blocks + 40, "seed {}: the history never filled in", seed());
        }
        let during = leaves_during(&log, &stall);
        let tfc_target = (control.provable(Tree::Tfc) - lag[0]).max(during[during.len() - 1] + 1);
        let pow_target = control.provable(Tree::Pow) - lag[1];
        let proving = [recursive.prove_to(Tree::Tfc, tfc_target).unwrap(), recursive.prove_to(Tree::Pow, pow_target).unwrap()];
        let steps = proving[0].steps + proving[1].steps;
        println!(
            "fixture: {} blocks, {} TFCs, {} pointers to the newest TFC, miners stalled for blocks {stall:?}; TFC tree {} leaves, {tfc_target} proven; PoW tree {} leaves, {} final, {pow_target} proven; {:.1} s a step, {:.1} s and {:.1} s to compress",
            world.chain.len() - 1,
            world.chain.tfc_count(),
            points_at_newest(&log),
            control.chain.tfc_leaves.len(),
            control.chain.pow_leaves.len(),
            control.provable(Tree::Pow),
            (proving[0].step_secs + proving[1].step_secs) / steps as f64,
            proving[0].compress_secs,
            proving[1].compress_secs
        );
        let aggregate_witness = control.witness_for(Tree::Tfc, rng.below(control.provable(Tree::Tfc))).unwrap();
        let start = Instant::now();
        let aggregate = aggregate(&aggregate_witness).unwrap();
        let aggregate_secs = start.elapsed().as_secs_f64();
        Fixture { world, log, stall, control, recursive, proving, aggregate, aggregate_secs, aggregate_witness }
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

fn proof_n(node: &Node, tree: Tree) -> u64 {
    node.track(tree).proof.as_ref().map_or(0, |p| p.n)
}

/// What every sync must leave true, whatever the peer sent: no authenticated TFC the honest
/// chain lacks, no finalized block that differs from the honest chain's, and no leaf in either
/// tree that differs from the honest tree's.
fn assert_honest_prefix(node: &Node, honest: &ChainState, context: &str) {
    let certified = node.chain.tfc_count() as usize;
    assert!(certified <= honest.tfc_ids.len() && node.chain.tfc_ids[..certified] == honest.tfc_ids[..certified], "{context}: a foreign TFC");
    let finalized = node.final_height as usize;
    assert!(node.chain.hashes[..=finalized] == honest.hashes[..=finalized], "{context}: a foreign finalized block");
    for tree in TREES {
        let mine = node.track(tree).tree.leaves();
        let theirs = honest.leaves(tree);
        assert!(mine.len() <= theirs.len() && mine == &theirs[..mine.len()], "{context}: a foreign leaf in the {tree:?} tree");
    }
    assert_eq!(node.tfc.tree.leaves(), &node.chain.tfc_leaves[..], "{context}: TFC tree out of step");
    assert_eq!(node.pow.tree.len(), node.chain.pow_leaves_to(node.final_height), "{context}: PoW tree out of step");
}

fn full_certs(chain: &ChainState) -> Vec<Cert> {
    let mut out = Vec::new();
    for tree in TREES {
        for i in 0..chain.leaves(tree).len() as u64 {
            let (_, cert, _) = chain.cert_at(tree, i);
            if cert.is_full() {
                out.push(cert);
            }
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
    let proven = [proof_n(&fx.recursive, Tree::Tfc), proof_n(&fx.recursive, Tree::Pow)];

    let mut ya = fresh(Mode::Control);
    let (result, sa) = sync_from(&mut ya, &fx.control, batch_a);
    result.unwrap();
    assert_eq!(ya.chain.hashes, honest.hashes);
    assert_eq!(ya.chain.tfc_ids, honest.tfc_ids);

    let mut yb = fresh(Mode::Recursive);
    let (result, sb) = sync_from(&mut yb, &fx.recursive, batch_b);
    result.unwrap();
    assert_eq!(yb.chain.hashes, honest.hashes);
    assert_eq!([proof_n(&yb, Tree::Tfc), proof_n(&yb, Tree::Pow)], proven);
    assert!(yb.chain.blocks == fx.recursive.chain.blocks && yb.chain.tfcs == fx.recursive.chain.tfcs, "a synced node keeps what its peer keeps");
    assert!(ya.chain.tentative.is_empty() && yb.chain.tentative.is_empty(), "seed {}: a sync ended on a tentative TFC", seed());
    assert_eq!([ya.final_height, yb.final_height], [fx.control.final_height; 2], "seed {}: a synced node finalized less than its peer", seed());
    for tree in TREES {
        for y in [&ya, &yb] {
            assert_eq!(y.track(tree).tree.leaves(), fx.control.track(tree).tree.leaves(), "seed {}: a synced {:?} node's {tree:?} tree differs", seed(), y.mode);
        }
    }

    let da = ya.flush(&scratch("control")).unwrap();
    let db = yb.flush(&scratch("recursive")).unwrap();
    let dp = fx.recursive.flush(&scratch("prover")).unwrap();
    let blocks = honest.len() - 1;
    let tfcs = honest.tfc_count();
    let certs = full_certs(&fx.control.chain);
    let avg_signers = certs.iter().map(|c| c.bitmap().count_ones() as f64).sum::<f64>() / certs.len() as f64;
    let leaves = [honest.tfc_leaves.len() as u64, honest.pow_leaves.len() as u64];
    let agg = fx.aggregate.len() as u64;
    // A node that keeps one compressed one-step proof per certificate in place of its signatures.
    let dc_chain = db.chain + (leaves[0] + leaves[1]) * agg;
    println!("--- A/B, seed {} ---", seed());
    println!(
        "chain: {blocks} blocks, {tfcs} TFCs; TFC tree {} leaves ({:.2} a TFC), {} proven; PoW tree {} leaves ({:.2} a TFC), {} final, {} proven",
        leaves[0],
        leaves[0] as f64 / tfcs as f64,
        proven[0],
        leaves[1],
        leaves[1] as f64 / tfcs as f64,
        fx.recursive.provable(Tree::Pow),
        proven[1]
    );
    println!("signature: {SIGNATURE_BYTES} B, {avg_signers:.2} signers a certificate on average");
    println!("aggregate: one compressed proof a certificate, {agg} B, {:.1} s to make", fx.aggregate_secs);
    println!("                     control    recursive    aggregate");
    println!("disk, chain       {:>10} {:>12} {:>12}", da.chain, db.chain, dc_chain);
    println!("disk, proofs      {:>10} {:>12} {:>12}", da.proof, db.proof, 0);
    println!("disk, cert trees  {:>10} {:>12} {:>12}", da.tree, db.tree, 0);
    println!(
        "disk, total       {:>10} {:>12} {:>12}",
        da.chain + da.proof + da.tree,
        db.chain + db.proof + db.tree,
        dc_chain
    );
    println!("sync, downloaded  {:>10} {:>12} {:>12}", sa.down, sb.down, sb.down - db.proof + (leaves[0] + leaves[1]) * agg);
    println!("sync, batch size  {:>10} {:>12}", batch_a, batch_b);
    println!("provers' running proofs, kept only by a node that extends them: {} B", dp.prover);
    let steps = fx.proving[0].steps + fx.proving[1].steps;
    println!(
        "proving: {:.2} s a certificate, {:.1} s and {:.1} s to compress",
        (fx.proving[0].step_secs + fx.proving[1].step_secs) / steps as f64,
        fx.proving[0].compress_secs,
        fx.proving[1].compress_secs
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

    // The synced node takes over as prover. Miners now repeat one pointer, TFCs go on, and the TFC
    // tree's proof grows past them; a third node syncs from it.
    let mut world = fx.world.clone();
    for tree in TREES {
        yb.adopt_ivc(tree, &fx.recursive.serve(&[REQ_IVC, tree_code(tree)])).unwrap();
    }
    let start = world.chain.len();
    world.stall = start..u64::MAX;
    let before = yb.provable(Tree::Tfc);
    let more = 4 + rng.below(5);
    while world.chain.len() < start + more || yb.provable(Tree::Tfc) < before + 2 {
        let mut items: Vec<Item> = world.next_tfc().map(Item::Tfc).into_iter().collect();
        items.extend(world.step());
        for item in items {
            yb.accept_item_live(item).unwrap();
        }
        assert!(world.chain.len() < start + 30, "seed {}: no TFC was decided in the stall", seed());
    }
    let mark = yb.chain.pow_ends[start as usize - 1];
    assert!(yb.chain.pow_ends[start as usize..].iter().all(|e| *e == mark), "seed {}: a repeated pointer added a PoW leaf", seed());
    let extended = yb.prove_to(Tree::Tfc, yb.provable(Tree::Tfc)).unwrap();
    assert!(proof_n(&yb, Tree::Tfc) >= before + 2, "seed {}: the TFC proof stopped with the miners", seed());
    assert_eq!(proof_n(&yb, Tree::Pow), proven[1]);
    let mut zb = fresh(Mode::Recursive);
    let (result, sz) = sync_from(&mut zb, &yb, 1 + rng.below(12) as u32);
    result.unwrap();
    assert_eq!(zb.chain.hashes, world.chain.hashes);
    assert!(zb.chain.blocks == yb.chain.blocks && zb.chain.tfcs == yb.chain.tfcs, "seed {}: the third node keeps what its peer keeps", seed());
    let dz = zb.flush(&scratch("third")).unwrap();
    println!(
        "after {} more blocks that all repeat one pointer: {} more TFC tree leaves proven by the node that synced, none in the PoW tree; proofs {} B, were {} B; third node downloaded {} B",
        world.chain.len() - honest.len(),
        extended.steps,
        dz.proof,
        db.proof,
        sz.down
    );
}

fn feed_chain(chain: &mut ChainState, item: &Item) {
    match item {
        Item::Block(block) => chain.apply(block.clone()).map(|_| ()),
        Item::Tfc(nb) => chain.accept_tfc(nb.clone()).map(|_| ()),
    }
    .unwrap();
}

#[test]
fn b_control_cannot_sync_without_every_certificate() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xB1);
    let mut node = fresh(Mode::Control);
    let (result, _) = sync_from(&mut node, &fx.recursive, 1 + rng.below(12) as u32);
    assert_eq!(result, Err(Reject::NoCertificate));
    assert!(node.chain.tfc_leaves.is_empty() && node.chain.pow_leaves.is_empty(), "the control node accepted a certificate it could not check");
    assert_honest_prefix(&node, &fx.world.chain, "control from a stripped peer");

    // The checks the control node does make, on an arrival that is otherwise valid: a pointer's
    // certificate short of a quorum, with a bad signature, or with a signer more than it needs; a
    // parent link whose signatures are not the ones its bitmap and root name; a repeat that
    // differs from its parent's pointer; a TFC that skips a height; a pointer to a TFC never held.
    let mut new_pointers = Vec::new();
    let mut repeats = Vec::new();
    let mut tfcs = Vec::new();
    let mut last = 0;
    for (at, item) in fx.log.iter().enumerate() {
        match item {
            Item::Block(block) => {
                if let Some(p) = &block.pointer {
                    if p.bft_height == last { repeats.push(at) } else { new_pointers.push(at) }
                    last = p.bft_height;
                }
            }
            Item::Tfc(nb) => {
                if nb.body.parent.is_some() {
                    tfcs.push(at);
                }
            }
        }
    }
    let mut picks: Vec<(usize, u64)> = Vec::new();
    for _ in 0..24 {
        let kind = rng.below(7);
        let list = match kind {
            3 | 5 | 6 => &tfcs,
            4 => &repeats,
            _ => &new_pointers,
        };
        if !list.is_empty() {
            picks.push((list[rng.below(list.len() as u64) as usize], kind));
        }
    }
    picks.sort_by_key(|p| p.0);
    picks.dedup_by_key(|p| p.0);
    let mut chain = ChainState::new(fx.world.genesis());
    let mut fed = 0;
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    for (at, kind) in picks {
        while fed < at {
            feed_chain(&mut chain, &fx.log[fed]);
            fed += 1;
        }
        if kind == 6 {
            let Item::Tfc(nb) = &fx.log[at] else { unreachable!() };
            let mut bare = nb.clone();
            bare.own = None;
            chain.accept_tfc(bare).unwrap();
            // A pointer to a TFC no one has decided is refused; one to the tentative body with
            // the decision's certificate vouches for it.
            let mut stranger = nb.clone();
            stranger.body.snapshot = [0xEE; 32];
            let mut unknown = honest_pointer(&chain, nb, &mut rng);
            unknown.id = stranger.body.id();
            assert_eq!(chain.clone().apply(mined(&chain, Some(unknown), &mut rng)).err(), Some(Reject::UnknownTfc), "seed {} item {at}: a pointer to an unknown TFC", seed());
            let block = mined(&chain, Some(honest_pointer(&chain, nb, &mut rng)), &mut rng);
            let mut vouched = chain.clone();
            vouched.apply(block).unwrap_or_else(|r| panic!("seed {} item {at}: a pointer to a tentative TFC: {r:?}", seed()));
            assert_eq!(vouched.tfc_count(), nb.body.bft_height, "seed {} item {at}: the pointer did not vouch for its TFC", seed());
            feed_chain(&mut chain, &fx.log[at]);
            fed = at + 1;
            *seen.entry("UnknownTfc".into()).or_insert(0) += 1;
            continue;
        }
        let mut item = fx.log[at].clone();
        let expected = match (&mut item, kind) {
            (Item::Tfc(nb), 3) => {
                let entries = nb.parent_entries.as_mut().unwrap();
                let i = rng.below(entries.len() as u64) as usize;
                entries[i].1.path[rng.below(lms::KEY_TREE_HEIGHT as u64) as usize] += F::ONE;
                Reject::BadParent
            }
            (Item::Tfc(nb), _) => {
                nb.body.bft_height += 1 + rng.below(2);
                Reject::TfcOutOfOrder
            }
            (Item::Block(block), 4) => {
                let p = block.pointer.as_mut().unwrap();
                let at = (p.bft_height - 1) as usize;
                let precommits = &fx.world.precommits[at];
                let other = (0..4).find_map(|_| World::choose(&mut rng, &chain.rosters[at], precommits).filter(|e| Cert::Full { round: p.cert.round(), entries: e.clone() }.bitmap() != p.cert.bitmap()));
                match other {
                    Some(entries) => p.cert = Cert::Full { round: p.cert.round(), entries },
                    None => {
                        let Cert::Full { round, .. } = &mut p.cert else { panic!("the world signs every pointer") };
                        *round ^= 1;
                    }
                }
                block.mine();
                Reject::RepeatDiffers
            }
            (Item::Block(block), _) => {
                let p = block.pointer.as_mut().unwrap();
                let k = p.bft_height;
                let roster = chain.rosters[(k - 1) as usize].clone();
                let Cert::Full { entries, .. } = &mut p.cert else { panic!("the world signs every pointer") };
                let expected = match kind {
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
                };
                block.mine();
                expected
            }
        };
        let got = match item {
            Item::Block(block) => chain.apply(block).err(),
            Item::Tfc(nb) => chain.accept_tfc(nb).err(),
        };
        assert_eq!(got, Some(expected), "seed {} item {at} kind {kind}", seed());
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

/// What a lying peer does to serve its newest TFC though no certificate vouches for it: it files
/// the tentative body with the authenticated ones.
fn promote_tentative(chain: &mut ChainState) {
    let Some((nb, snap)) = chain.tentative.pop() else { return };
    if let Some(cert) = nb.parent_cert() {
        let roster = &chain.rosters[(nb.body.bft_height - 2) as usize];
        let t = nb.body.parent_identity().unwrap().digest();
        chain.tfc_leaves.push(tree_leaf(cert.commitment(t), roster.commitment()));
    }
    chain.tentative.clear();
    chain.tfc_ids.push(nb.body.id());
    chain.tfcs.push(nb);
    chain.snapshot_heights.push(snap);
    chain.rosters.push(Roster::from_stakes(&chain.stakes[snap as usize]));
}

#[test]
fn d_history_resigned_by_another_roster_is_refused() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0xD1);
    let genesis = fx.world.genesis();
    let roster = fx.world.chain.rosters[0].clone();
    let keys = World::make_keys(seed() ^ 0xBAD, ROSTER);
    let pks: Vec<F> = keys.iter().map(|k| k.public).collect();
    let tfcs = 2 + rng.below(2);

    // Each parent link names seats that are a minimal quorum of the honest roster, so it passes
    // every check that needs no signature; the proof is of the forger's own roster. The blocks
    // carry no pointer, so only the TFC tree has leaves.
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
    let mut items = Vec::new();
    let mut leaves = Vec::new();
    let mut ivc: Option<Ivc> = None;
    let mut last: Option<Identity> = None;
    for _ in 0..SIGMA + 1 + tfcs + rng.below(3) {
        let height = chain.len();
        let held = chain.tfc_count() + chain.tentative.len() as u64;
        if height > SIGMA && held < tfcs {
            let h = held + 1;
            let mut parent = None;
            if let Some(prev) = &last {
                let (w, cert) = forge(&mut rng, prev);
                match ivc.as_mut() {
                    Some(ivc) => ivc_step(ivc, &w).unwrap(),
                    None => ivc = Some(ivc_new(&w).unwrap()),
                }
                leaves.push(w.leaf());
                parent = Some(ParentLink { id: prev.id, round: prev.round, bitmap: cert.bitmap(), r: cert.r() });
            }
            let body = TfcBody { bft_height: h, snapshot: chain.hashes[(height - SIGMA) as usize], parent };
            last = Some(Identity { id: body.id(), bft_height: h, round: 0 });
            let nb = NewBody { body, parent_entries: None, own: None };
            chain.accept_tfc(nb.clone()).unwrap();
            items.push(Item::Tfc(nb));
        }
        let prev = chain.hashes[chain.hashes.len() - 1];
        let mut block = Block { height, prev, nonce: rng.next(), ops: Vec::new(), pointer: None };
        block.mine();
        chain.apply(block.clone()).unwrap();
        items.push(Item::Block(block));
    }
    let n = leaves.len() as u64;
    let bytes = compress(ivc.as_ref().unwrap(), ROSTER).unwrap();
    let tree = CertTree::from_leaves(&leaves);
    let root = verify_compressed(&bytes, ROSTER, n).expect("the forged history has a valid proof of its own roster");
    assert_eq!(root, tree.root_as_of(n));
    let mut forger = Node::load_unchecked(Mode::Recursive, genesis, &items).unwrap();
    promote_tentative(&mut forger.chain);
    assert_eq!(n, forger.chain.tfc_leaves.len() as u64);
    forger.tfc = Track { tree, proof: Some(TipProof { n, root, bytes }), ivc: None, ivc_n: 0 };

    let mut node = fresh(Mode::Recursive);
    let (result, _) = sync_from(&mut node, &forger, 1 + rng.below(12) as u32);
    assert_eq!(result, Err(Reject::BadRange));
    assert!(node.chain.tfc_leaves.is_empty());
    assert_honest_prefix(&node, &fx.world.chain, "forged roster");
}

/// A node's history as items, in the order a syncing node takes them.
fn history(chain: &ChainState) -> Vec<Item> {
    let mut items = Vec::new();
    let mut t = 0;
    for h in 1..chain.len() {
        while t < chain.tfcs.len() && chain.snapshot_heights[t] < h {
            items.push(Item::Tfc(chain.tfcs[t].clone()));
            t += 1;
        }
        items.push(Item::Block(chain.blocks[h as usize].clone()));
    }
    items.extend(chain.tfcs[t..].iter().cloned().map(Item::Tfc));
    items
}

/// Rewrites every item so it links to the rewritten ones before it: new parent hashes, snapshots,
/// TFC ids and pointers, each changed block mined again.
fn relink(items: &mut [Item], pristine: &[Item]) {
    let mut hashes: HashMap<Bytes32, Bytes32> = HashMap::new();
    let mut ids: HashMap<Bytes32, Bytes32> = HashMap::new();
    let mut prev: Option<Bytes32> = None;
    let mut parent: Option<Pointer> = None;
    for (item, old) in items.iter_mut().zip(pristine) {
        match (item, old) {
            (Item::Tfc(nb), Item::Tfc(old)) => {
                if let Some(new) = hashes.get(&nb.body.snapshot) {
                    nb.body.snapshot = *new;
                }
                if let Some(link) = &mut nb.body.parent {
                    if let Some(new) = ids.get(&link.id) {
                        link.id = *new;
                    }
                }
                ids.insert(old.body.id(), nb.body.id());
            }
            (Item::Block(block), Item::Block(old)) => {
                if let Some(p) = prev {
                    block.prev = p;
                }
                let repeats = parent.as_ref().is_some_and(|pp| block.pointer.as_ref().is_some_and(|p| p.bft_height == pp.bft_height));
                if repeats {
                    block.pointer = parent.clone();
                } else if let Some(p) = &mut block.pointer {
                    if let Some(new) = ids.get(&p.id) {
                        p.id = *new;
                    }
                }
                if *block != *old {
                    block.mine();
                }
                let hash = block.hash();
                hashes.insert(old.hash(), hash);
                prev = Some(hash);
                parent = block.pointer.clone();
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn e_history_with_one_certificate_changed_is_refused() {
    let mut rng = Rng::from_seed(seed() ^ 0xE1);
    for i in 0..4 {
        changed_certificate_is_refused(TREES[i % 2], rng.chance(50), &mut rng);
    }
}

fn carries_signatures(item: &Item) -> bool {
    match item {
        Item::Block(block) => block.pointer.as_ref().is_some_and(|p| p.cert.is_full()),
        Item::Tfc(nb) => nb.parent_entries.is_some() || nb.own.is_some(),
    }
}

fn changed_certificate_is_refused(tree: Tree, lie_about_signers: bool, rng: &mut Rng) {
    let fx = fixture();
    let honest = &fx.recursive;
    let i = rng.below(proof_n(honest, tree));
    let pristine = history(&honest.chain);
    let mut items = pristine.clone();
    let at = items
        .iter()
        .position(|item| match (item, tree) {
            (Item::Tfc(nb), Tree::Tfc) => nb.body.bft_height == i + 2,
            (Item::Block(block), Tree::Pow) => block.height == honest.chain.pow_blocks[i as usize],
            _ => false,
        })
        .unwrap();
    let (round, bitmap) = match &mut items[at] {
        Item::Tfc(nb) => {
            let link = nb.body.parent.as_mut().unwrap();
            (&mut link.round, &mut link.bitmap)
        }
        Item::Block(block) => {
            let Cert::Stripped { round, bitmap, .. } = &mut block.pointer.as_mut().unwrap().cert else { panic!("a proven certificate is stripped") };
            (round, bitmap)
        }
    };
    if lie_about_signers {
        *bitmap ^= 1 << rng.below(ROSTER as u64);
    } else {
        *round ^= 1;
    }
    relink(&mut items, &pristine);
    // Past the proofs the certificates still carry signatures, which no longer fit the renamed
    // history.
    let keep = (at + 1..items.len()).find(|j| carries_signatures(&items[*j])).unwrap_or(items.len());
    items.truncate(keep);
    let what = format!("{tree:?} tree leaf {i}, {}", if lie_about_signers { "who signed" } else { "the round" });
    let mut forger = match Node::load_unchecked(Mode::Recursive, fx.world.genesis(), &items) {
        Ok(node) => node,
        Err(reject) => {
            println!("changed {what}: the chain itself refuses it, {reject:?}");
            assert!(matches!(reject, Reject::BadCertificate | Reject::NotMinimal), "seed {} {what}: {reject:?}", seed());
            return;
        }
    };
    // The forger answers with the honest proofs and the honest trees' range proofs, the best it
    // can offer.
    promote_tentative(&mut forger.chain);
    for t in TREES {
        *forger.track_mut(t) = Track { ivc: None, ..honest.track(t).clone() };
    }

    let mut node = fresh(Mode::Recursive);
    let (result, _) = sync_from(&mut node, &forger, 1 + rng.below(12) as u32);
    println!("changed {what}: {result:?}");
    assert!(
        matches!(result, Err(Reject::BadRange | Reject::BadCertificate | Reject::NotMinimal)),
        "seed {} {what}: {result:?}",
        seed()
    );
    match &pristine[at] {
        Item::Tfc(nb) => assert!(node.chain.tfc_count() < nb.body.bft_height, "seed {} {what}: the changed TFC was kept", seed()),
        Item::Block(block) => assert!(node.chain.len() <= block.height, "seed {} {what}: the changed block was kept", seed()),
    }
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

    let tree = TREES[rng.below(2) as usize];
    let i = rng.below(fx.control.chain.leaves(tree).len() as u64);
    let good = fx.control.witness_for(tree, i).unwrap();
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
        assert!(refused, "seed {} {tree:?} tree leaf {i} corruption {kind}", seed());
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
    for round in 0..8 {
        let base = if round % 2 == 0 { &fx.control } else { &fx.recursive };
        let len = base.chain.len();
        let limit = base.final_height;
        let above = limit + 1;
        let fork = if above < len && rng.chance(70) { above + rng.below(len - above) } else { 1 + rng.below(len - 1) };
        let mut world = fx.world.clone();
        world.rng = Rng::from_seed(rng.next());
        world.stall = 0..0;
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
        if fork <= limit {
            assert_eq!(result, Err(Reject::BelowFinality), "{context}");
        } else if !longer {
            assert_eq!(result, Err(Reject::NotLonger), "{context}");
        } else {
            result.unwrap();
            assert_eq!(node.chain.hashes, world.chain.hashes, "{context}");
            assert_eq!(node.chain.pow_leaves, world.chain.pow_leaves, "{context}");
            assert_eq!(node.final_height, base.final_height);
            for tree in TREES {
                let (was, now) = (base.track(tree), node.track(tree));
                assert_eq!(now.tree.leaves(), was.tree.leaves(), "{context}: the {tree:?} tree changed");
                assert_eq!(now.ivc_n, was.ivc_n, "{context}: the {tree:?} prover rewound");
            }
            // The finalizers go on deciding on the new branch; each tree only grows, and each
            // proof stays valid.
            for _ in 0..1 + rng.below(4) {
                for item in world.step() {
                    node.accept_item_live(item).unwrap();
                }
            }
            for tree in TREES {
                let (was, now) = (base.track(tree).tree.leaves(), node.track(tree).tree.leaves());
                assert!(now.len() >= was.len() && now[..was.len()] == *was, "{context}: the {tree:?} tree lost a leaf");
                if let Some(proof) = &node.track(tree).proof {
                    assert_eq!(node.track(tree).tree.root_as_of(proof.n), proof.root, "{context}: the {tree:?} proof outlives the reorganization");
                }
            }
            if node.mode == Mode::Recursive {
                let mut synced = fresh(node.mode);
                let (result, _) = sync_from(&mut synced, &node, 1 + rng.below(12) as u32);
                result.unwrap();
                assert_eq!(synced.chain.hashes, node.chain.hashes, "{context}");
                assert_eq!(synced.chain.tfc_ids, node.chain.tfc_ids, "{context}");
            }
        }
        if result.is_err() {
            assert_eq!(node.chain.hashes, base.chain.hashes, "{context}: a refused fork changed the chain");
        }
        *outcomes.entry(format!("{result:?}")).or_insert(0) += 1;
    }

    // A TFC arrives without its own certificate and a block's pointer vouches for it; then that
    // block is reorganized away. Finality holds, the TFC stays, and no PoW leaf comes from it.
    let tfc_ats: Vec<usize> = (0..fx.log.len()).filter(|at| matches!(&fx.log[*at], Item::Tfc(_))).collect();
    for _ in 0..4 {
        let at = tfc_ats[rng.below(tfc_ats.len() as u64) as usize];
        let Item::Tfc(nb) = &fx.log[at] else { unreachable!() };
        let k = nb.body.bft_height;
        let context = format!("seed {} TFC {k} vouched for by a pointer", seed());
        let mut node = fresh(Mode::Control);
        for item in &fx.log[..at] {
            node.accept_item_live(item.clone()).unwrap();
        }
        let mut bare = nb.clone();
        bare.own = None;
        node.accept_tfc_live(bare).unwrap();
        assert_eq!(node.chain.tfc_count(), k - 1, "{context}");
        let block = mined(&node.chain, Some(honest_pointer(&node.chain, nb, &mut rng)), &mut rng);
        let pointing = block.height;
        node.accept_live(block).unwrap_or_else(|r| panic!("{context}: {r:?}"));
        assert_eq!(node.chain.tfc_count(), k, "{context}: the pointer did not vouch for its TFC");
        let fin = node.final_height;
        assert_eq!(fin, node.chain.snapshot_heights[(k - 1) as usize], "{context}: finality did not move to its snapshot");
        let (pow_tree, tfc_tree) = (node.pow.tree.leaves().to_vec(), node.tfc.tree.leaves().to_vec());
        let fork = fin + 1 + rng.below(pointing - fin);
        node.reorg(fork, &repeat_branch(&node.chain, fork, &mut rng)).unwrap_or_else(|r| panic!("{context}: fork at {fork}: {r:?}"));
        assert_eq!((node.final_height, node.chain.tfc_count(), node.chain.tfc_ids[(k - 1) as usize]), (fin, k, nb.body.id()), "{context}: the TFC went with its block");
        assert_eq!((node.pow.tree.leaves(), node.tfc.tree.leaves()), (&pow_tree[..], &tfc_tree[..]), "{context}: a tree changed");
        assert_eq!(node.chain.pow_leaves.len() as u64, node.chain.pow_ends[(fork - 1) as usize], "{context}: the removed pointer left a PoW leaf");
        *outcomes.entry("pointer-vouched TFC kept through a reorganization".into()).or_insert(0) += 1;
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
        let tree = TREES[rng.below(2) as usize];
        let i = rng.below(chain.leaves(tree).len() as u64);
        let (identity, cert_a, roster) = chain.cert_at(tree, i);
        let roster = roster.clone();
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
        let which = TREES[rng.below(2) as usize];
        let leaves = fx.control.chain.leaves(which);
        let i = rng.below(leaves.len() as u64);
        let mut w = fx.control.witness_for(which, i).unwrap();
        // A seat that holds stake and did not sign still has its signature's constraints checked.
        for j in 0..ROSTER {
            if !w.signed[j] && rng.chance(50) {
                w.sigs[j] = lms::Signature::zero();
            }
        }
        let mut z = z0();
        let tree = CertTree::from_leaves(&leaves[..i as usize]);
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
        assert_eq!(cs.first_unsatisfied(), None, "seed {} {which:?} tree leaf {i}: the honest witness fails", seed());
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
        assert!(unpinned.is_empty(), "seed {} {which:?} tree leaf {i}: {} values change freely, first {:?}", seed(), unpinned.len(), &unpinned[..unpinned.len().min(5)]);
        println!("step: {} constraints, {} private values, all pinned", cs.num_constraints(), cs.aux.len());
    }
    println!("values changed alone, by part: {families:?}");
}

#[test]
fn k_any_arrival_order_gives_the_same_trees() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0x4B);
    let mut blocks = Vec::new();
    let mut tfcs = Vec::new();
    for item in &fx.log {
        match item {
            Item::Block(block) => blocks.push(block.clone()),
            Item::Tfc(nb) => tfcs.push(nb.clone()),
        }
    }
    let honest = &fx.control;
    let mut vouched = [0u32; 2];
    for round in 0..12 {
        // How strongly this order favours TFCs over blocks when both can arrive.
        let bias = rng.below(101);
        let context = format!("seed {} order {round}, bias {bias}", seed());
        let (mut by_child, mut by_pointer) = (0, 0);
        // How often a TFC arrives without its own certificate, so that its child or a block's
        // pointer must vouch for it. The last one always brings it.
        let bare = rng.below(101);
        let mut node = fresh(Mode::Control);
        let (mut b, mut t) = (0, 0);
        while b < blocks.len() || t < tfcs.len() {
            // A TFC can arrive once its snapshot block has, and a block once the TFC its pointer
            // names is held.
            let tfc_ready = t < tfcs.len() && node.chain.hashes.contains(&tfcs[t].body.snapshot);
            let block_ready = b < blocks.len()
                && blocks[b].pointer.as_ref().map_or(true, |p| {
                    p.bft_height <= node.chain.tfc_count() || node.chain.tentative.iter().any(|(c, _)| c.body.id() == p.id)
                });
            assert!(tfc_ready || block_ready, "{context}: nothing can arrive");
            let (held, waiting) = (node.chain.tfc_count(), !node.chain.tentative.is_empty());
            if tfc_ready && (!block_ready || rng.chance(bias)) {
                let mut nb = tfcs[t].clone();
                if t + 1 < tfcs.len() && rng.chance(bare) {
                    nb.own = None;
                }
                node.accept_tfc_live(nb).unwrap();
                t += 1;
                by_child += (waiting && node.chain.tfc_count() > held) as u32;
            } else {
                node.accept_live(blocks[b].clone()).unwrap();
                b += 1;
                by_pointer += (node.chain.tfc_count() > held) as u32;
            }
            assert_honest_prefix(&node, &fx.world.chain, &context);
        }
        vouched[0] += by_child;
        vouched[1] += by_pointer;
        assert_eq!(node.chain.hashes, honest.chain.hashes, "{context}");
        assert_eq!(node.final_height, honest.final_height, "{context}");
        for tree in TREES {
            assert_eq!(node.track(tree).tree.leaves(), honest.track(tree).tree.leaves(), "{context}: the {tree:?} tree differs");
        }
    }
    println!("12 arrival orders gave the same two trees; tentative TFCs vouched for by a child {}, by a block's pointer {}", vouched[0], vouched[1]);
}

#[test]
fn l_miners_who_repeat_a_pointer_hold_no_quorum_out_of_the_tfc_tree() {
    let fx = fixture();
    let chain = &fx.recursive.chain;
    let first = fx.stall.start as usize;
    let last = (fx.stall.end as usize).min(chain.len() as usize) - 1;
    let mark = chain.pow_ends[first - 1];
    assert!(chain.pow_ends[first..=last].iter().all(|e| *e == mark), "seed {}: a stalled block added a PoW leaf", seed());
    let during = leaves_during(&fx.log, &fx.stall);
    let proven = proof_n(&fx.recursive, Tree::Tfc);
    assert!(during.len() >= 2 && during.iter().all(|i| *i < proven), "seed {}: the TFC proof misses the stall's leaves {during:?}", seed());
    // A block that repeats a proven pointer keeps no signatures either.
    let pow_proven = proof_n(&fx.recursive, Tree::Pow);
    for h in first..=last.min(fx.recursive.final_height as usize) {
        let block = &chain.blocks[h];
        if chain.pointer_leaf(h as u64).is_some_and(|j| j < pow_proven) {
            assert!(!block.pointer.as_ref().unwrap().cert.is_full(), "seed {}: block {h} keeps a proven certificate's signatures", seed());
        }
    }
    println!(
        "miners repeated one pointer for blocks {:?}: {} TFC tree leaves arrived meanwhile and are proven; the PoW tree took none",
        fx.stall,
        during.len()
    );
}

/// The first `i + 2` leaf indices with `i` and `i + 1` swapped.
fn swapped(n: u64, rng: &mut Rng) -> Vec<u64> {
    let i = rng.below((n - 1).min(3));
    let mut seq: Vec<u64> = (0..i + 2).collect();
    seq.swap(i as usize, i as usize + 1);
    seq
}

#[test]
fn m_leaves_at_the_wrong_index_are_refused() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0x4D);
    let control = &fx.control;
    let (_, j) = repeat_before_new(control).unwrap();
    let cases = [
        ("a pointer certificate at the wrong PoW tree index", Tree::Pow, swapped(control.provable(Tree::Pow), &mut rng)),
        ("a parent-link certificate at the wrong TFC tree index", Tree::Tfc, swapped(control.provable(Tree::Tfc), &mut rng)),
        ("a repeated pointer counted as a PoW tree leaf", Tree::Pow, (0..=j).chain([j]).collect()),
    ];
    for (what, tree, seq) in cases {
        // A forger with every signature proves its own order of real certificates, then serves the
        // honest history with that proof.
        let witnesses: Vec<StepWitness> = seq.iter().map(|i| control.witness_for(tree, *i).unwrap()).collect();
        let mut ivc = ivc_new(&witnesses[0]).unwrap();
        for w in &witnesses[1..] {
            ivc_step(&mut ivc, w).unwrap();
        }
        let n = seq.len() as u64;
        let bytes = compress(&ivc, ROSTER).unwrap();
        let forged = CertTree::from_leaves(&witnesses.iter().map(|w| w.leaf()).collect::<Vec<F>>());
        let root = verify_compressed(&bytes, ROSTER, n).expect("the forged order has a valid proof");
        assert_eq!(root, forged.root_as_of(n));
        let mut forger = control.clone();
        for t in TREES {
            *forger.track_mut(t) = if t == tree {
                Track { tree: forged.clone(), proof: Some(TipProof { n, root, bytes: bytes.clone() }), ivc: None, ivc_n: 0 }
            } else {
                Track { ivc: None, ..fx.recursive.track(t).clone() }
            };
        }
        forger.strip();
        let mut node = fresh(Mode::Recursive);
        let (result, _) = sync_from(&mut node, &forger, 1 + rng.below(4) as u32);
        println!("{what}, order {seq:?}: {result:?}");
        assert_eq!(result, Err(Reject::BadRange), "seed {}: {what}", seed());
        assert_honest_prefix(&node, &fx.world.chain, what);
    }
}

#[test]
fn n_a_forged_newest_tfc_locks_nothing() {
    let fx = fixture();
    let mut rng = Rng::from_seed(seed() ^ 0x4E);
    let mut ats: Vec<usize> = (0..fx.log.len()).filter(|at| matches!(&fx.log[*at], Item::Tfc(nb) if nb.body.parent.is_some())).collect();
    for i in (1..ats.len()).rev() {
        ats.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let mut outcomes: BTreeMap<String, u32> = BTreeMap::new();
    let outsiders = World::make_keys(seed() ^ 0x0575, ROSTER);
    let mut forged = 0;
    for &at in &ats {
        if forged == 6 {
            break;
        }
        let Item::Tfc(honest_nb) = &fx.log[at] else { unreachable!() };
        let mut node = fresh(Mode::Control);
        for item in &fx.log[..at] {
            node.accept_item_live(item.clone()).unwrap();
        }
        let (len, fin, tfcs) = (node.chain.len(), node.final_height, node.chain.tfc_count());
        let others: Vec<u64> = (fin + 1..len).filter(|h| node.chain.hashes[*h as usize] != honest_nb.body.snapshot).collect();
        if others.is_empty() {
            continue;
        }
        forged += 1;
        let snap = others[rng.below(others.len() as u64) as usize];
        let context = format!("seed {} TFC {} with snapshot {snap}", seed(), honest_nb.body.bft_height);

        // The honest parent link, another snapshot above finality, and no own certificate or one
        // short of a quorum.
        let mut fake = honest_nb.clone();
        fake.body.snapshot = node.chain.hashes[snap as usize];
        if rng.chance(50) {
            let Some(Cert::Full { round, mut entries }) = honest_nb.own.clone() else { panic!("the world signs every TFC") };
            let roster = node.chain.rosters[(fake.body.bft_height - 1) as usize].clone();
            while roster.is_quorum(entries.iter().map(|(j, _)| roster.stakes[*j as usize] as u128).sum()) {
                entries.remove(rng.below(entries.len() as u64) as usize);
            }
            fake.own = Some(Cert::Full { round, entries });
            let result = node.accept_tfc_live(fake);
            assert!(result.is_err(), "{context}: an own certificate short of a quorum was taken");
            *outcomes.entry(format!("short own certificate: {result:?}")).or_insert(0) += 1;
        } else {
            fake.own = None;
            node.accept_tfc_live(fake.clone()).unwrap();
            assert_eq!(node.chain.tentative.len(), 1, "{context}");
            *outcomes.entry("no own certificate: tentative".into()).or_insert(0) += 1;

            // A block whose pointer names the forgery, with a certificate short of a quorum or
            // signed by keys outside the roster, is refused and changes nothing.
            let mut p = honest_pointer(&node.chain, honest_nb, &mut rng);
            p.id = fake.body.id();
            let t = p.identity().digest();
            let roster = node.chain.rosters[(p.bft_height - 1) as usize].clone();
            let Cert::Full { entries, .. } = &mut p.cert else { unreachable!() };
            let how = if rng.chance(50) {
                while roster.is_quorum(entries.iter().map(|(j, _)| roster.stakes[*j as usize] as u128).sum()) {
                    entries.remove(rng.below(entries.len() as u64) as usize);
                }
                "short"
            } else {
                for (j, sig) in entries.iter_mut() {
                    *sig = outsiders[*j as usize].sign(&seat_message(t, roster.pks[*j as usize]));
                }
                "outside the roster"
            };
            let before = (node.chain.len(), node.chain.tfc_count(), node.chain.tentative.len(), node.final_height);
            let result = node.accept_live(mined(&node.chain, Some(p.clone()), &mut rng));
            assert!(result.is_err(), "{context}: a pointer certificate {how} vouched for the forgery");
            assert_eq!((node.chain.len(), node.chain.tfc_count(), node.chain.tentative.len(), node.final_height), before, "{context}: a refused pointer changed the chain");
            *outcomes.entry(format!("pointer certificate {how}: {result:?}")).or_insert(0) += 1;

            // A stripped pointer to the forgery: refused live, and refused in a sync when no
            // pinned PoW proof covers it.
            let mut honest_p = honest_pointer(&node.chain, honest_nb, &mut rng);
            honest_p.id = fake.body.id();
            honest_p.cert = honest_p.cert.stripped();
            let block = mined(&node.chain, Some(honest_p), &mut rng);
            assert_eq!(node.accept_live(block.clone()), Err(Reject::NoCertificate), "{context}");
            let mut forger = node.clone();
            promote_tentative(&mut forger.chain);
            forger.chain.apply(block).unwrap();
            forger.mode = Mode::Recursive;
            for tree in TREES {
                *forger.track_mut(tree) = Track { ivc: None, ..fx.recursive.track(tree).clone() };
            }
            let mut syncing = fresh(Mode::Recursive);
            let (result, _) = sync_from(&mut syncing, &forger, 1 + rng.below(8) as u32);
            assert!(matches!(result, Err(Reject::NoCertificate | Reject::BadRange)), "{context}: a stripped pointer to the forgery: {result:?}");
            assert!(syncing.final_height <= fin, "{context}: the forgery moved a syncing node's finality");
            assert_honest_prefix(&syncing, &fx.world.chain, &context);
            *outcomes.entry(format!("stripped pointer in a sync: {result:?}")).or_insert(0) += 1;
        }
        assert_eq!((node.final_height, node.chain.tfc_count()), (fin, tfcs), "{context}: the forged TFC moved finality");

        // A reorganization down to just above finality still goes through, and drops the forgery.
        let fork = fin + 1;
        let branch = repeat_branch(&node.chain, fork, &mut rng);
        let mut reorged = node.clone();
        reorged.reorg(fork, &branch).unwrap_or_else(|r| panic!("{context}: a reorganization above finality: {r:?}"));
        assert!(reorged.chain.tentative.is_empty(), "{context}: the forgery outlived its snapshot");

        // The honest TFC still comes in, with its own certificate or by its child.
        let mut next = at;
        let child_next = matches!(&fx.log.get(at + 1), Some(Item::Tfc(_)));
        if child_next && rng.chance(50) {
            let mut bare = honest_nb.clone();
            bare.own = None;
            node.accept_tfc_live(bare).unwrap();
            assert_eq!(node.final_height, fin, "{context}: a tentative TFC moved finality");
            node.accept_item_live(fx.log[at + 1].clone()).unwrap_or_else(|r| panic!("{context}: the honest child: {r:?}"));
            assert_eq!(node.chain.tfc_count(), tfcs + 2, "{context}: the child did not vouch for its parent");
            next = at + 2;
            *outcomes.entry("honest TFC taken by its child".into()).or_insert(0) += 1;
        }
        for item in &fx.log[next..] {
            node.accept_item_live(item.clone()).unwrap_or_else(|r| panic!("{context}: the honest history: {r:?}"));
        }
        assert_eq!(node.chain.tfc_ids, fx.control.chain.tfc_ids, "{context}");
        assert_eq!(node.chain.hashes, fx.control.chain.hashes, "{context}");
        assert_eq!(node.final_height, fx.control.final_height, "{context}");
        for tree in TREES {
            assert_eq!(node.track(tree).tree.leaves(), fx.control.track(tree).tree.leaves(), "{context}: the {tree:?} tree differs");
        }
    }
    println!("forged newest TFCs: {outcomes:?}");
    assert!(forged > 0, "seed {}: no TFC had room for another snapshot", seed());
}
