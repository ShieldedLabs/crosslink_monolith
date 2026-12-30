//! Scenario fuzzing: a generator turns a seed into an ordinary test file, which runs through the
//! same harness as every scenario, one node process per input.
//!
//! A run is a finding when something that must always hold does not: the node panics, stops
//! answering, or contradicts an expectation the generator could derive. Actions whose outcome
//! the generator cannot know carry ANY_OUTCOME, and whatever depends on them is no longer
//! expected of the node (the model marks it unknown) until the generator re-establishes it.
//!
//! Every decision is read from a byte stream (`Choices`), from a seeded generator here and, later,
//! from libFuzzer on a platform that has it. Past the end of the stream every choice is 0, and 0
//! is always the most ordinary option, so any prefix of an input is itself an input.
//!
//! Run a campaign with `crosslink_fuzz` (CROSSLINK_FUZZ_SEEDS=a..b, CROSSLINK_FUZZ_SECS); replay
//! one with `crosslink_fuzz_one` and CROSSLINK_FUZZ_SEED or CROSSLINK_FUZZ_FILE. The directed
//! scenarios draw their choices from CROSSLINK_FUZZ_SEED too, and from a fresh random seed each
//! run when it is unset.

use super::*;
use zcash_primitives::bft::{BondKey, VoteNamespace};
use zcash_primitives::transaction::TxId;

/// The generator's decisions, as bytes.
pub(crate) struct Choices {
    bytes: Vec<u8>,
    o: usize,
}

impl Choices {
    /// `n` bytes from `seed`, by splitmix64: deterministic across platforms and builds.
    pub(crate) fn from_seed(seed: u64, n: usize) -> Choices {
        let mut state = seed;
        let mut bytes = Vec::with_capacity(n + 8);
        while bytes.len() < n {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            bytes.extend_from_slice(&(z ^ (z >> 31)).to_le_bytes());
        }
        bytes.truncate(n);
        Choices { bytes, o: 0 }
    }

    fn byte(&mut self) -> u8 {
        let b = self.bytes.get(self.o).copied().unwrap_or(0);
        self.o += 1;
        b
    }

    /// A number in `0..n`; 0 when the stream has run out.
    pub(crate) fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        let v = u16::from_le_bytes([self.byte(), self.byte()]) as usize;
        v % n
    }

    /// True `per_256` times in 256; false when the stream has run out.
    pub(crate) fn unusual(&mut self, per_256: u8) -> bool {
        let b = self.byte();
        per_256 != 0 && b > 255 - per_256
    }
}

/// A peer index LOAD_POW via STP has not used yet. A peer that served a bad block may have been
/// disconnected, so each such delivery gets its own.
const FRESH_PEERS_FROM: u64 = 100;

/// The deepest a fork reaches below `main`'s tip.
const FORK_DEPTH_MAX: usize = 6;

/// What the generator builds and what it believes the node holds.
pub(crate) struct FuzzGen {
    pub tf: TF,
    pub network: Network,
    pub key: TestKey,
    pub miner: Address,
    /// The best chain the generator built, one generator state per height: `main[i]` has the
    /// block at height `i + 1` as its tip.
    pub main: Vec<BlockGen>,
    /// Whether the node's best tip is known to be `main`'s. False after an action that could
    /// have moved it unpredictably; true again once `main` is strictly longer than anything
    /// else the node could hold.
    pub tip_known: bool,
    /// The longest chain the node might hold that is not `main`, by height, when the tip is not
    /// known.
    pub rival_height: u32,
    /// Next fresh peer index for deliveries that may get the peer disconnected.
    pub next_fresh_peer: u64,
    /// Blocks off `main` the node may hold: a mangled delivery whose bytes may still be a valid
    /// block, which `main` does not take in. The node knows a block by its hash, so another block
    /// with one of these hashes is one it answers Known for, whatever its body.
    pub maybe_held: std::collections::HashSet<BlockHash>,
    /// For distinct forks: each one mines to its own address.
    pub forks_made: u64,

    /// The parameters the node runs, for the staking calendar.
    pub params: zcash_primitives::bft::ZcashCrosslinkParameters,
    /// Spends submitted to the mempool and not yet mined.
    pub pending: Vec<FuzzPending>,
    /// Spends mined on `main`, for double spends of them.
    pub mined_spends: Vec<FuzzMinedSpend>,
    /// Coins whose spend was mined on a block a reorg dropped: the node may have put that spend
    /// back in its mempool, so what it does with another spend of the coin is not known.
    pub unsure_coins: std::collections::HashSet<zebra_chain::transparent::OutPoint>,
    /// Every bond the generator has tried to create, whether or not the node took it.
    pub bonds: Vec<FuzzBond>,
    /// Staking actions mined on `main`, for replays of them.
    pub mined_staking: Vec<FuzzMinedStaking>,
    /// For distinct transactions: conflicting spends and bond seeds are numbered by this.
    pub txs_made: u64,
    /// `rival_height` and `main`'s tip when the transaction model was last brought up to date: a
    /// change in either since means the node may have switched chains, which resets its mempool.
    pub model_rival_height: u32,
    pub model_tip: (u32, BlockHash),
}

/// A spend the node took into its mempool.
#[derive(Clone)]
pub(crate) struct FuzzPending {
    pub tx: Arc<Transaction>,
    pub coin: (zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo),
    /// Whether the node is known to hold it still.
    pub known: bool,
}

/// A spend mined on `main` at `height`, in the block with hash `block`.
#[derive(Clone)]
pub(crate) struct FuzzMinedSpend {
    pub coin: (zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo),
    pub height: u32,
    pub block: BlockHash,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FuzzBondState {
    Absent,
    Active,
    Unbonding,
}

/// A bond and what the generator believes the node holds for it: `state`, entered at `at`
/// (height and block hash on `main`), and the index of the `fuzz_finalizer` it targets, which
/// its last redelegate, if any, set at `target_at`. A redelegate does not move `at`, since the
/// staking action delay counts from the bond's creation and its unbonding only. `bond_txid` is
/// the bond txid its next action spends: the txid of the create or
/// of the last action that spent it, which also moved `at` or `target_at`.
#[derive(Clone)]
pub(crate) struct FuzzBond {
    pub seed: Vec<u8>,
    pub key: BondKey,
    pub state: FuzzBondState,
    pub at: (u32, BlockHash),
    pub known: bool,
    pub target: usize,
    pub target_at: (u32, BlockHash),
    pub bond_txid: TxId,
}

/// A staking action on bond `bond_i`, mined on `main` at `height` in the block with hash
/// `block`. `redelegate` holds the finalizers a redelegate moves the bond from and to.
#[derive(Clone)]
pub(crate) struct FuzzMinedStaking {
    pub tx: Arc<Transaction>,
    pub bond_i: usize,
    pub height: u32,
    pub block: BlockHash,
    pub redelegate: Option<(usize, usize)>,
}

impl FuzzGen {
    pub(crate) fn new(params: &zcash_primitives::bft::ZcashCrosslinkParameters) -> FuzzGen {
        FuzzGen::new_with_node_config(params, "")
    }

    /// A generator for a node that also takes `node_config`, as `TF::new_with_node_config`.
    pub(crate) fn new_with_node_config(params: &zcash_primitives::bft::ZcashCrosslinkParameters, node_config: &str) -> FuzzGen {
        let network = test_network(params, node_config);
        let key = TestKey::new(b"crosslink test miner");
        let miner = key.address();
        let gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
        let mut tf = TF::new_with_node_config(params, node_config);
        tf.push_instr_load_pow(&gen.tip, 0);
        let model_tip = (1, gen.tip.hash());
        FuzzGen {
            tf, network, key, miner, main: vec![gen], tip_known: true, maybe_held: Default::default(), rival_height: 0, next_fresh_peer: FRESH_PEERS_FROM, forks_made: 0,
            params: params.clone(), pending: Vec::new(), mined_spends: Vec::new(), unsure_coins: Default::default(), bonds: Vec::new(),
            mined_staking: Vec::new(), txs_made: 0, model_rival_height: 0, model_tip,
        }
    }

    pub(crate) fn tip(&self) -> &BlockGen {
        self.main.last().expect("main always holds genesis + 1")
    }

    fn height(&self) -> u32 {
        self.main.len() as u32
    }

    /// Delivers a block the node must take, through LOAD_POW or a peer.
    fn deliver(&mut self, c: &mut Choices, block: &Block, flags: u32) {
        if c.unusual(64) {
            let peer = 1 + c.below(3) as u64;
            self.tf.push_instr_recv_pow(block, peer, flags);
        } else {
            self.tf.push_instr_load_pow(block, flags);
        }
    }

    fn expect_tip(&mut self) {
        if self.tip_known {
            let hash = self.tip().tip.hash();
            self.tf.push_instr_expect_pow_tip(&hash, 0);
        }
    }

    /// After `main` grew: the tip is known again once nothing else can match it.
    fn after_main_grew(&mut self) {
        if !self.tip_known && self.height() > self.rival_height {
            self.tip_known = true;
        }
    }
}

/// Extends the best chain by one valid block.
fn move_extend(g: &mut FuzzGen, c: &mut Choices) {
    let mut next = g.tip().clone();
    let block = next.next_block(&g.miner.clone());
    g.main.push(next);
    // A valid extension of the tip the node holds is accepted; when the tip is not known, the
    // node may hold a rival of equal height and treat this block as a side chain, so only the
    // verdict's arrival is checked.
    let flags = if g.tip_known { 0 } else { ANY_OUTCOME };
    g.deliver(c, &block, flags);
    g.after_main_grew();
    g.expect_tip();
}

/// A branch from `depth` blocks below the tip, `len` blocks long, mined to its own address.
fn move_fork(g: &mut FuzzGen, c: &mut Choices) {
    let max_depth = (g.height() as usize - 1).min(FORK_DEPTH_MAX);
    if max_depth == 0 {
        return move_extend(g, c);
    }
    let depth = 1 + c.below(max_depth);
    let len = 1 + c.below(depth + 2);
    fork(g, c, depth, len);
}

/// Delivers a branch from `depth` blocks below the tip, `len` blocks long, mined to its own
/// address, and makes it `main` if it is longer.
fn fork(g: &mut FuzzGen, c: &mut Choices, depth: usize, len: usize) {
    g.forks_made += 1;
    let fork_miner = TestKey::new(format!("crosslink fuzz fork {}", g.forks_made).as_bytes()).address();

    let fork_at = g.main.len() - 1 - depth;
    let mut branch: Vec<BlockGen> = g.main[..=fork_at].to_vec();
    for _ in 0..len {
        let mut next = branch.last().unwrap().clone();
        let block = next.next_block(&fork_miner);
        branch.push(next);
        // A valid block on a known parent is taken, as a side chain or as the new best.
        g.deliver(c, &block, if g.tip_known { 0 } else { ANY_OUTCOME });
    }

    let (main_h, branch_h) = (g.main.len(), branch.len());
    if branch_h > main_h {
        g.main = branch;
        g.after_main_grew();
    } else if branch_h == main_h {
        // Equal work: which tip wins is a tie-break the model does not assume.
        g.tip_known = false;
        g.rival_height = g.rival_height.max(branch_h as u32);
    }
    g.expect_tip();
}

/// The next block, changed so that it must be refused, delivered, then the node checked to be
/// alive with its tip unmoved.
fn move_invalid_block(g: &mut FuzzGen, c: &mut Choices) {
    let mut scratch = g.tip().clone();
    let valid = scratch.next_block(&g.miner.clone());
    let mut block = valid.as_ref().clone();
    let what = c.below(3);
    match what {
        // A merkle root that does not cover the transactions.
        0 => {
            let mut header = block.header.as_ref().clone();
            header.merkle_root.0[0] ^= 1;
            block.header = Arc::new(header);
        }
        // No transactions at all, so no coinbase.
        1 => block.transactions.clear(),
        // The coinbase twice.
        _ => {
            let coinbase = block.transactions[0].clone();
            block.transactions.push(coinbase);
        }
    }
    let peer = g.next_fresh_peer;
    g.next_fresh_peer += 1;
    // An empty body or a doubled coinbase keeps the valid block's header, so its hash: if a
    // mangled delivery may have given the node the valid block, the node knows that hash and
    // answers Known without reading this body.
    let flags = if g.maybe_held.contains(&block.hash()) { ANY_OUTCOME } else { SHOULD_FAIL };
    // A synthetic peer advertises a block by its coinbase height, so one with no coinbase can
    // only be loaded.
    if what != 1 && c.unusual(128) {
        g.tf.push_instr_recv_pow(&block, peer, flags);
    } else {
        g.tf.push_instr_load_pow(&block, flags);
    }
    g.tf.push_instr_expect_node_alive(0);
    g.expect_tip();
}

/// The next block with random bytes flipped: the node may take it or not, but must keep running.
/// Bytes that still parse to a block with a coinbase height are loaded as they are, or sometimes
/// served by a peer that claims they are the valid block; bytes that do not are always served
/// that way, which is the only way they reach a node. Either way the valid block comes later
/// through the ordinary moves, so a lie told about it must not keep it out.
fn move_mangled_block(g: &mut FuzzGen, c: &mut Choices) {
    let mut scratch = g.tip().clone();
    let valid = scratch.next_block(&g.miner.clone());
    let mut bytes = valid.zcash_serialize_with_signatures().expect("a generated block serializes");
    let flips = 1 + c.below(4);
    for _ in 0..flips {
        let i = c.below(bytes.len());
        bytes[i] ^= 1 << c.below(8);
    }
    if c.unusual(64) {
        // At least one byte: a peer claiming a block and holding none of it has nothing to
        // serve, so the node's request would go unanswered whatever the node does.
        let cut = 1 + c.below(bytes.len() - 1);
        bytes.truncate(cut);
    }
    let parses = Block::zcash_deserialize_with_signatures(&bytes[..]).is_ok_and(|b| b.coinbase_height().is_some());
    if parses && !c.unusual(64) {
        // Taken, it is a block the node holds by its hash, whatever later bytes claim that hash.
        if let Ok(block) = Block::zcash_deserialize_with_signatures(&bytes[..]) {
            g.maybe_held.insert(block.hash());
        }
        // Only loaded, not offered as itself by a peer: a node need not fetch an advertised block
        // (one at a height it holds adds no work), and an offer it ignores costs the
        // instruction's whole wait.
        g.tf.push_instr_load_pow_bytes(&bytes, ANY_OUTCOME);
        g.tf.push_instr_expect_node_alive(0);
        // Taken, it is a block at the tip's next height that `main` does not have.
        g.tip_known = false;
        g.rival_height = g.rival_height.max(g.height() + 1);
        return;
    }
    // Claimed as the valid block, which is at the next height, so the node asks for it. Bytes
    // that do not hash to the claim, or do not parse, are not that block.
    let claim = StpClaim::of(&valid).expect("a generated block has a coinbase height");
    let peer = g.next_fresh_peer;
    g.next_fresh_peer += 1;
    let same = bytes == valid.zcash_serialize_with_signatures().expect("a generated block serializes");
    // A claim to a hash the node may already hold is answered Known, without a fetch, whatever
    // the bytes behind it.
    let held = same || g.maybe_held.contains(&valid.hash());
    if same {
        g.maybe_held.insert(valid.hash());
    }
    g.tf.push_instr_recv_pow_claimed(claim, &bytes, peer, if held { ANY_OUTCOME } else { SHOULD_FAIL });
    g.tf.push_instr_expect_node_alive(0);
}

// ---- Transaction and staking moves ----
// Spends use only coinbase outputs deeper than any fork the moves make, so a reorg never removes
// the coin itself, only (perhaps) a spend of it.

/// How deep a coinbase must be before a move spends it: mature, and below any fork.
const SPENDABLE_DEPTH: u32 = {
    let below_forks = FORK_DEPTH_MAX as u32 + 1;
    let maturity = zebra_chain::transparent::MIN_TRANSPARENT_COINBASE_MATURITY;
    if maturity > below_forks { maturity } else { below_forks }
};

/// Whether `main` holds the block `hash` at `height`.
fn on_main(g: &FuzzGen, (height, hash): (u32, BlockHash)) -> bool {
    height >= 1 && g.main.get(height as usize - 1).is_some_and(|gen| gen.tip.hash() == hash)
}

/// Marks unknown whatever a chain switch since the last transaction move may have changed. A
/// switch resets the node's mempool, and a reorg below a mined action undoes it.
fn refresh_model(g: &mut FuzzGen) {
    let switched = !g.tip_known || g.rival_height != g.model_rival_height || !on_main(g, g.model_tip);
    if switched {
        for p in &mut g.pending {
            p.known = false;
        }
    }
    // A spend made under an earlier network upgrade can no longer be mined, and the mempool
    // clears it at the activation (ZIP-200).
    let upgrade = g.tip().next_upgrade();
    let (current, stale): (Vec<FuzzPending>, Vec<FuzzPending>) =
        std::mem::take(&mut g.pending).into_iter().partition(|p| p.tx.network_upgrade() == Some(upgrade));
    g.pending = current;
    g.unsure_coins.extend(stale.into_iter().map(|p| p.coin.0));
    let (kept, dropped): (Vec<FuzzMinedSpend>, Vec<FuzzMinedSpend>) =
        std::mem::take(&mut g.mined_spends).into_iter().partition(|s| on_main(g, (s.height, s.block)));
    g.mined_spends = kept;
    g.unsure_coins.extend(dropped.into_iter().map(|s| s.coin.0));
    let mined_staking: Vec<FuzzMinedStaking> =
        std::mem::take(&mut g.mined_staking).into_iter().filter(|m| on_main(g, (m.height, m.block))).collect();
    g.mined_staking = mined_staking;
    for i in 0..g.bonds.len() {
        let bond = &g.bonds[i];
        if (bond.at.0 != 0 && !on_main(g, bond.at)) || (bond.target_at.0 != 0 && !on_main(g, bond.target_at)) {
            g.bonds[i].known = false;
        }
    }
    g.model_rival_height = g.rival_height;
    g.model_tip = (g.height(), g.tip().tip.hash());
}

/// Coinbase outputs at SPENDABLE_DEPTH paying the generator's key that nothing it made spends, oldest first.
/// For the mempool, also none whose earlier spend a reorg may have put back there.
fn free_coins(g: &FuzzGen, for_mempool: bool) -> Vec<(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo)> {
    let next_height = g.height() + 1;
    let lock_script = g.key.lock_script();
    let mut coins: Vec<_> = g
        .tip()
        .utxos
        .iter()
        .filter(|(outpoint, utxo)| {
            utxo.from_coinbase
                && utxo.output.lock_script == lock_script
                && next_height >= utxo.height.0 + SPENDABLE_DEPTH
                && !g.pending.iter().any(|p| p.coin.0 == **outpoint)
                && !(for_mempool && g.unsure_coins.contains(*outpoint))
        })
        .map(|(outpoint, utxo)| (*outpoint, utxo.clone()))
        .collect();
    coins.sort_by_key(|(outpoint, utxo)| (utxo.height, outpoint.hash.0, outpoint.index));
    coins
}

/// Extends `main` until a coinbase is at SPENDABLE_DEPTH.
fn fund(g: &mut FuzzGen) {
    while free_coins(g, false).is_empty() {
        let mut next = g.tip().clone();
        let block = next.next_block(&g.miner.clone());
        g.main.push(next);
        g.tf.push_instr_load_pow(&block, if g.tip_known { 0 } else { ANY_OUTCOME });
        g.after_main_grew();
    }
    g.expect_tip();
}

/// Extends `main` until it holds an Ironwood note that funds a bond.
fn fund_bond(g: &mut FuzzGen) {
    while g.tip().ironwood.unspent().is_empty() {
        let mut next = g.tip().clone();
        let block = next.next_coin_block(1);
        g.main.push(next);
        g.tf.push_instr_load_pow(&block, if g.tip_known { 0 } else { ANY_OUTCOME });
        g.after_main_grew();
    }
    g.expect_tip();
}

/// Mines `txs` in the next block of `main` and delivers it. Returns whether the node is known
/// to have taken it as its tip.
fn mine(g: &mut FuzzGen, c: &mut Choices, txs: &[Arc<Transaction>]) -> bool {
    let known = g.tip_known;
    let mut next = g.tip().clone();
    let block = next.next_block_with_txs(&g.miner.clone(), txs);
    g.main.push(next);
    g.deliver(c, &block, if known { 0 } else { ANY_OUTCOME });
    g.after_main_grew();
    g.expect_tip();
    known && g.tip_known
}

/// An STP packet a broken or malicious peer might send: mostly one of a real kind (a status with
/// made-up branches, a block chunk, a transaction status, request or body, a mempool request),
/// then sometimes mangled, or bytes at random.
fn garbage_stp_packet(g: &FuzzGen, c: &mut Choices, noise: &mut Choices) -> Vec<u8> {
    use zebra_state::new_network::tx_relay::{mempool_req_packet, tx_packets, tx_req_packet, tx_status_packet};
    use zebra_chain::transaction::UnminedTxId;
    use zebra_state::new_network::{block_chunk_packets, status_packet, NearTipChains, ShadowBlock};
    let hash = |noise: &mut Choices| BlockHash(std::array::from_fn(|_| noise.byte()));
    let tx_id = |noise: &mut Choices| UnminedTxId::Legacy(zebra_chain::transaction::Hash(std::array::from_fn(|_| noise.byte())));
    let near = |c: &mut Choices| g.height().saturating_sub(4) + c.below(12) as u32;
    let mut packet = match c.below(6) {
        0 => {
            let mut chains = NearTipChains::default();
            let mut parent = g.tip().tip.hash();
            let mut height = near(c);
            let mut branch = Vec::new();
            for _ in 0..1 + c.below(4) {
                let this = hash(noise);
                branch.push(ShadowBlock { this_hash: this, parent_hash: parent, this_height: height });
                parent = this;
                height += 1;
            }
            chains.push_chain_unchecked(branch);
            let queued: Vec<BlockHash> = (0..c.below(3)).map(|_| hash(noise)).collect();
            status_packet(&queued, &chains, c.unusual(64).then(|| c.below(1 << 16) as u32))
        }
        1 => {
            let body: Vec<u8> = (0..1 + c.below(2000)).map(|_| noise.byte()).collect();
            let mut chunks = block_chunk_packets(&body, near(c), hash(noise), 0);
            chunks.swap_remove(c.below(chunks.len()))
        }
        2 => {
            let ids: Vec<UnminedTxId> = (0..1 + c.below(4)).map(|_| tx_id(noise)).collect();
            tx_status_packet(ids.len() as u32 + c.below(3) as u32, ids.iter().map(|id| (id, c.below(100_000) as u32)))
        }
        3 => {
            if c.below(2) == 0 {
                let ids: Vec<UnminedTxId> = (0..1 + c.below(4)).map(|_| tx_id(noise)).collect();
                tx_req_packet(ids.iter())
            } else {
                mempool_req_packet()
            }
        }
        4 => match g.pending.first() {
            Some(pending) => tx_packets([&*pending.tx]).swap_remove(0),
            None => (0..c.below(600)).map(|_| noise.byte()).collect(),
        },
        _ => (0..c.below(600)).map(|_| noise.byte()).collect(),
    };
    match c.below(5) {
        0 | 1 => {}
        2 => packet.truncate(c.below(packet.len().max(1))),
        3 => {
            for _ in 0..1 + c.below(4) {
                if !packet.is_empty() {
                    let i = c.below(packet.len());
                    packet[i] ^= 1 << c.below(8);
                }
            }
        }
        _ => packet.extend((0..1 + c.below(64)).map(|_| noise.byte())),
    }
    packet
}

/// A broken or malicious STP peer: one packet from `garbage_stp_packet`, or a flood of them from
/// one peer, which the node may kill it for and must survive; or a peer that announces the next
/// block of `main` and never serves it, while another peer serves it, which must be committed.
fn move_malicious_peer(g: &mut FuzzGen, c: &mut Choices) {
    use zebra_state::new_network::{status_packet, NearTipChains, ShadowBlock};
    let noise_seed = (c.below(1 << 16) as u64) << 16 | c.below(1 << 16) as u64;
    let mut noise = Choices::from_seed(noise_seed, 4096);
    let peer = g.next_fresh_peer;
    g.next_fresh_peer += 1;
    if c.below(3) == 0 {
        let known = g.tip_known;
        let mut next = g.tip().clone();
        let block = next.next_block_with_txs(&g.miner.clone(), &[]);
        let mut chains = NearTipChains::default();
        chains.push_chain_unchecked(vec![ShadowBlock {
            this_hash: block.hash(),
            parent_hash: block.header.previous_block_hash,
            this_height: block.coinbase_height().expect("generated blocks have a height").0,
        }]);
        // Announcing a block is no offence, whether or not the peer then serves it.
        g.tf.push_instr_recv_stp_packet(&status_packet(&[], &chains, None), peer, 0);
        g.main.push(next);
        let honest = g.next_fresh_peer;
        g.next_fresh_peer += 1;
        g.tf.push_instr_recv_pow(&block, honest, if known { 0 } else { ANY_OUTCOME });
        g.after_main_grew();
        g.expect_tip();
        return;
    }
    let n = if c.below(2) == 0 { 1 } else { 10 + c.below(40) };
    for _ in 0..n {
        let packet = garbage_stp_packet(g, c, &mut noise);
        g.tf.push_instr_recv_stp_packet(&packet, peer, ANY_OUTCOME);
    }
    g.tf.push_instr_expect_node_alive(0);
}

/// Delivers a block on `main`'s tip that the node must refuse when the tip is known. When it
/// is not, the node may hold a chain on which the block is valid, and then holds it as a rival.
fn refuse(g: &mut FuzzGen, c: &mut Choices, block: &Block) {
    if g.tip_known {
        if c.unusual(64) {
            let peer = g.next_fresh_peer;
            g.next_fresh_peer += 1;
            g.tf.push_instr_recv_pow(block, peer, SHOULD_FAIL);
        } else {
            g.tf.push_instr_load_pow(block, SHOULD_FAIL);
        }
    } else {
        g.tf.push_instr_load_pow(block, ANY_OUTCOME);
        g.rival_height = g.rival_height.max(g.height() + 1);
    }
    g.tf.push_instr_expect_node_alive(0);
    g.expect_tip();
}

/// Hands the node a transaction, through SUBMIT_TX or a peer's relay, with the outcome `flags`
/// expects.
fn offer_tx(g: &mut FuzzGen, c: &mut Choices, tx: &Arc<Transaction>, flags: u32) {
    if c.unusual(96) {
        g.tf.push_instr_recv_tx_wire(tx, 0, flags);
    } else {
        g.tf.push_instr_submit_tx(tx, flags);
    }
}

/// Whether a transaction built for `main`'s next block is built for the node's next block too. The
/// mempool checks a transaction against the network upgrade of the block after the node's tip, and
/// with an activation that close, the node's tip may be one under another upgrade's: a rival's
/// higher one `main` does not have (the tip unknown), or, in race mode, a lower one, where the
/// blocks delivered since the last other instruction race this one and may not be taken yet.
fn next_upgrade_known(g: &FuzzGen) -> bool {
    let upgrade = g.tip().next_upgrade();
    let racing_blocks = g
        .tf
        .instrs
        .iter()
        .rev()
        .take_while(|instr| matches!(instr.kind, TFInstr::LOAD_POW | TFInstr::SUBMIT_TX))
        .filter(|instr| instr.kind == TFInstr::LOAD_POW)
        .count();
    // usize to u32: an input holds far fewer instructions than u32::MAX.
    let lowest = g.height().saturating_sub(racing_blocks as u32);
    let highest = if g.tip_known { g.height() } else { g.rival_height.max(g.height()) };
    (lowest..=highest).all(|height| NetworkUpgrade::current(&g.network, BlockHeight(height + 1)) == upgrade)
}

/// A spend of `coin` paying another key, so it conflicts with `transparent_spend` of the same
/// coin. `salt` picks the key, so each conflict is a distinct transaction.
fn conflicting_spend(
    upgrade: NetworkUpgrade,
    key: &TestKey,
    coin: &(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo),
    salt: u64,
) -> Arc<Transaction> {
    let other = TestKey::new(format!("crosslink fuzz conflict {salt}").as_bytes());
    let input = (coin.0, coin.1.output.clone());
    let input_value = input.1.value;
    let pay = |fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>| {
        vec![zebra_chain::transparent::Output::new((input_value - fee).expect("the input covers the fee"), other.lock_script())]
    };
    let draft = signed_tx(upgrade, Some(key), &[input.clone()], pay(zebra_chain::amount::Amount::zero()), None, 0);
    let fee = mempool_fee(&draft);
    signed_tx(upgrade, Some(key), &[input], pay(fee), None, 0)
}

/// A spend into the mempool, through SUBMIT_TX or a peer's relay.
fn move_spend(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    let coins = free_coins(g, true);
    if coins.is_empty() {
        return fund(g);
    }
    let coin = coins[c.below(coins.len())].clone();
    let tx = transparent_spend(g.tip().next_upgrade(), &g.key, (coin.0, coin.1.output.clone()));
    if next_upgrade_known(g) {
        offer_tx(g, c, &tx, 0);
        g.tf.push_instr_expect_mempool_contains(&tx, 0);
        g.pending.push(FuzzPending { tx, coin, known: true });
    } else {
        // Built for an upgrade the node's next block may not be under, so the mempool may refuse it.
        offer_tx(g, c, &tx, ANY_OUTCOME);
        g.pending.push(FuzzPending { tx, coin, known: false });
    }
}

/// Mines every pending spend, and sometimes a spend straight into the block too. A mined spend
/// leaves the mempool.
fn move_mine_pending(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    let mut spends: Vec<(Arc<Transaction>, (zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo))> =
        g.pending.iter().map(|p| (p.tx.clone(), p.coin.clone())).collect();
    if spends.is_empty() || c.unusual(64) {
        if let Some(coin) = free_coins(g, false).first().cloned() {
            spends.push((transparent_spend(g.tip().next_upgrade(), &g.key, (coin.0, coin.1.output.clone())), coin));
        }
    }
    if spends.is_empty() {
        return fund(g);
    }
    let txs: Vec<Arc<Transaction>> = spends.iter().map(|(tx, _)| tx.clone()).collect();
    let known = mine(g, c, &txs);
    if known {
        for tx in &txs {
            g.tf.push_instr_expect_mempool_absent(tx, 0);
        }
    }
    let (height, block) = (g.height(), g.tip().tip.hash());
    g.mined_spends.extend(spends.into_iter().map(|(_, coin)| FuzzMinedSpend { coin, height, block }));
    g.pending.clear();
    if c.unusual(64) {
        g.tf.push_instr_expect_staking_replay_matches(0);
    }
}

/// A second spend of a coin already spent, in the mempool or on `main`, offered to the mempool
/// or mined; or two spends of one coin in one block.
fn move_double_spend(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    let (pending_n, mined_n) = (g.pending.len(), g.mined_spends.len());
    if pending_n + mined_n == 0 || c.unusual(32) {
        // Both spends in one block, which must be refused.
        let Some(coin) = free_coins(g, false).first().cloned() else { return fund(g) };
        g.txs_made += 1;
        let upgrade = g.tip().next_upgrade();
        let first = transparent_spend(upgrade, &g.key, (coin.0, coin.1.output.clone()));
        let second = conflicting_spend(upgrade, &g.key, &coin, g.txs_made);
        let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[first, second]);
        return refuse(g, c, &block);
    }
    g.txs_made += 1;
    let upgrade = g.tip().next_upgrade();
    let i = c.below(pending_n + mined_n);
    let into_block = c.unusual(128);
    if i < pending_n {
        let original = g.pending[i].clone();
        let conflict = conflicting_spend(upgrade, &g.key, &original.coin, g.txs_made);
        if into_block {
            // The block takes the conflict, and the mempool drops the spend it held.
            g.pending.remove(i);
            let known = mine(g, c, &[conflict]);
            if known && original.known {
                g.tf.push_instr_expect_mempool_absent(&original.tx, 0);
            }
            let (height, block) = (g.height(), g.tip().tip.hash());
            g.mined_spends.push(FuzzMinedSpend { coin: original.coin, height, block });
        } else if original.known {
            g.tf.push_instr_submit_tx(&conflict, SHOULD_FAIL);
            g.tf.push_instr_expect_mempool_contains(&original.tx, 0);
        } else {
            // Without the original, the node may take the conflict instead; whatever it holds
            // for this coin is then unknown.
            g.tf.push_instr_submit_tx(&conflict, ANY_OUTCOME);
            g.unsure_coins.insert(original.coin.0);
            g.pending.remove(i);
        }
    } else {
        let spent = g.mined_spends[i - pending_n].clone();
        let conflict = conflicting_spend(upgrade, &g.key, &spent.coin, g.txs_made);
        // Offered to the mempool, a new transaction spending an output the chain no longer has is
        // held while the verifier waits for that output to appear, and refused when the wait
        // (17 s) runs out: slow, so rarely chosen. Only a transaction the mempool held when a
        // block spent its inputs is refused at once ("inputs were spent").
        if into_block || !c.unusual(64) {
            // The generator is told the coin is unspent, so the block is well formed (its
            // coinbase claims the fee) and wrong only in spending it twice.
            let mut scratch = g.tip().clone();
            scratch.utxos.insert(spent.coin.0, spent.coin.1.clone());
            let block = scratch.next_block_with_txs(&g.miner.clone(), &[conflict]);
            refuse(g, c, &block);
        } else if g.tip_known {
            g.tf.push_instr_submit_tx(&conflict, SHOULD_FAIL);
            g.tf.push_instr_expect_mempool_absent(&conflict, 0);
        } else {
            g.tf.push_instr_submit_tx(&conflict, ANY_OUTCOME);
            g.unsure_coins.insert(spent.coin.0);
        }
    }
}

/// The node restarts, by exiting or by aborting as a crash does, and comes back on its state with
/// the same chain and an empty mempool. Sometimes it loses its newest blocks first, as a backup that
/// had not caught up would, and is given them again.
fn move_restart(g: &mut FuzzGen, c: &mut Choices) {
    let abort = c.below(2) == 0;
    // No deeper than a fork, so far above every finalized block, which no restart loses.
    let lost = if c.unusual(96) { 1 + c.below((g.height() as usize).min(FORK_DEPTH_MAX)) } else { 0 };
    if lost == 0 {
        g.tf.push_instr_restart(abort);
    } else {
        // usize to u32: lost is at most the height, a u32.
        g.tf.push_instr_restart_losing(abort, g.height() + 1 - lost as u32);
    }
    for p in &mut g.pending {
        p.known = false;
    }
    // Each extends a block the node kept, so it is taken; with all of them back, `main` is as long
    // as before, and the tip as known as before.
    let flags = if g.tip_known { 0 } else { ANY_OUTCOME };
    for i in g.main.len() - lost..g.main.len() {
        let block = g.main[i].tip.clone();
        g.deliver(c, &block, flags);
    }
    g.tf.push_instr_expect_node_alive(0);
    g.expect_tip();
}

/// The finalizers bonds are made to: a few, so redelegates and shared targets happen.
fn fuzz_finalizer(i: usize) -> zcash_primitives::bft::FinalizerAddress {
    fixture_finalizer(format!("crosslink fuzz finalizer {i}").as_bytes())
}

/// Expiry heights of redelegates start here. A redelegate has no spend to make it unique, so two
/// redelegates between the same finalizers would be one transaction, the second a replay; each
/// gets its own expiry height instead, far above any height a run reaches.
const REDELEGATE_EXPIRY_FROM: u32 = 1_000_000;

/// A redelegate of the bond `bond_seed` names, from `fuzz_finalizer(from)` to `fuzz_finalizer(to)`,
/// spending `spends`, for the next block of `main`. Each call makes a distinct transaction.
fn fuzz_redelegate(g: &mut FuzzGen, bond_seed: &[u8], from: usize, to: usize, spends: TxId) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    g.txs_made += 1;
    let expiry_height = REDELEGATE_EXPIRY_FROM + g.txs_made as u32;
    let (from_finalizer, to_finalizer) = (fuzz_finalizer(from), fuzz_finalizer(to));
    signed_staking_tx(g.tip().next_upgrade(), bond_seed, expiry_height, |unique_pubkey, signature| {
        StakingAction::Redelegate { unique_pubkey, signature, from_finalizer, to_finalizer, spends }
    })
}

/// Mines `tx`, a valid staking action on bond `bond_i`, in the next block of `main`, and records
/// what it did: the bond is in `state` and targets `target` after it.
fn mine_staking(
    g: &mut FuzzGen,
    c: &mut Choices,
    bond_i: usize,
    tx: Arc<Transaction>,
    state: FuzzBondState,
    target: usize,
    redelegate: Option<(usize, usize)>,
) {
    let h = g.height() + 1;
    let known = mine(g, c, &[tx.clone()]);
    let at = (h, g.main[h as usize - 1].tip.hash());
    let bond = &mut g.bonds[bond_i];
    bond.state = state;
    bond.target = target;
    if redelegate.is_some() {
        bond.target_at = at;
    } else {
        bond.at = at;
    }
    bond.known = known;
    bond.bond_txid = TxId::from(tx.hash());
    g.mined_staking.push(FuzzMinedStaking { tx, bond_i, height: at.0, block: at.1, redelegate });
}

/// The bond txid an action on `bond` in the next block spends, and whether that is the one the
/// node requires: mostly the bond's txid, and sometimes the wrong one, for the refusal: the bond's
/// key, which is never a bond txid, or a made-up bond txid.
fn fuzz_spends(c: &mut Choices, bond: &FuzzBond) -> (TxId, bool) {
    if !c.unusual(32) {
        return (bond.bond_txid, true);
    }
    let wrong = match c.below(2) {
        0 => TxId::from_bytes(bond.key.0),
        _ => TxId::from_bytes([0xee; 32]),
    };
    (wrong, wrong == bond.bond_txid)
}

/// A create of the bond `bond_seed` names, to `fuzz_finalizer(target)`, for the next block of
/// `main`, paid for by its oldest unspent Ironwood note, which there must be. The amount is a power
/// of 10 the note covers, or with `wrong_amount` one zat more, which no power of 10 is.
fn fuzz_create(g: &FuzzGen, c: &mut Choices, bond_seed: &[u8], target: usize, wrong_amount: bool) -> Arc<Transaction> {
    // Above any fee the create pays.
    const FEE_MAX: u64 = 100_000;
    let coin = &g.tip().ironwood.unspent()[0];
    let value = coin.value();
    let covered = (1..=8).take_while(|&exponent| 10u64.pow(exponent) + FEE_MAX < value).count();
    assert!(covered > 0, "a coinbase note of {value} zats covers no bond");
    // usize to u32: at most 8.
    let amount = 10u64.pow(1 + c.below(covered) as u32) + u64::from(wrong_amount);
    staking_tx_create_bond_funded(g.tip(), bond_seed, fuzz_finalizer(target), amount, coin)
}

/// An unbond of the bond `bond_seed` names, spending `spends`.
fn fuzz_unbond(g: &FuzzGen, bond_seed: &[u8], spends: TxId) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(g.tip().next_upgrade(), bond_seed, 0, |unique_pubkey, signature| {
        StakingAction::Unbond { unique_pubkey, signature, spends }
    })
}

/// A withdrawal of `amount_zats` from the bond `bond_seed` names, spending `spends`.
fn fuzz_withdraw(g: &FuzzGen, bond_seed: &[u8], amount_zats: u64, spends: TxId) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(g.tip().next_upgrade(), bond_seed, 0, |unique_pubkey, signature| {
        StakingAction::Withdraw { amount_zats, unique_pubkey, signature, spends }
    })
}

/// A bond not yet created, added to `g.bonds`. Returns its index.
fn new_fuzz_bond(g: &mut FuzzGen) -> usize {
    g.txs_made += 1;
    let seed = format!("crosslink fuzz bond {}", g.txs_made).into_bytes();
    let key = BondKey(zebrad::crosslink::test_format::test_finalizer_key(&seed).1 .0);
    let none = (0, BlockHash([0; 32]));
    g.bonds.push(FuzzBond { seed, key, state: FuzzBondState::Absent, at: none, known: true, target: 0, target_at: none, bond_txid: TxId::from_bytes([0; 32]) });
    g.bonds.len() - 1
}

/// A bond action in the next block: create, unbond, withdraw or redelegate, on a new bond or one
/// made before, valid or not. Whether it is valid follows from the bond's state and the staking
/// calendar, the rules the node applies: create, unbond and withdraw only on staking days, each at
/// least `action_delay` after the bond's last one, and a redelegate only from the bond's current
/// target. Every withdrawal is refused: the inputs that stake run no BFT, so their chain finalizes
/// nothing, and a withdrawal waits for finality (`crosslink_fuzz_directed_withdrawals_pay_what_the_bond_earned`
/// has the ones that are taken). Mostly first mines up to the next height where the action could be
/// valid, so valid actions are common rather than rare.
fn move_staking(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    let staking = g.params.staking;
    // Mostly an action on a bond in the state it needs, so bonds move through their whole life;
    // sometimes a bond in any state, or one never created, for the refusals.
    let needs = |action: usize| [FuzzBondState::Absent, FuzzBondState::Active, FuzzBondState::Unbonding, FuzzBondState::Active][action];
    let fitting = |g: &FuzzGen, action: usize| -> Vec<usize> {
        (0..g.bonds.len()).filter(|&i| g.bonds[i].known && g.bonds[i].state == needs(action)).collect()
    };
    // Advancing a bond that exists is the ordinary choice: staking is one move in nine. An active
    // bond is redelegated some of the time instead. A withdrawal is always refused here (see below),
    // so it is a rare choice.
    let mut action = if !fitting(g, 2).is_empty() && c.unusual(64) {
        2
    } else if !fitting(g, 1).is_empty() && !c.unusual(128) {
        if c.unusual(96) { 3 } else { 1 }
    } else {
        c.below(4)
    };
    if action != 0 && fitting(g, action).is_empty() && !c.unusual(64) {
        action = 0;
    }
    let fits = fitting(g, action);
    let bond_i = if !fits.is_empty() && (action != 0 || c.unusual(32)) && !c.unusual(48) {
        fits[c.below(fits.len())]
    } else if !g.bonds.is_empty() && action != 0 && !c.unusual(64) {
        c.below(g.bonds.len())
    } else {
        new_fuzz_bond(g)
    };

    let is_staking_day = |h: u32| h % staking.period < staking.day_window;
    let bond = g.bonds[bond_i].clone();
    if action == 0 {
        fund_bond(g);
    }
    // A redelegate is exempt from the calendar, so it has nothing to wait for.
    if action != 3 && !c.unusual(96) {
        let earliest = if bond.at.0 == 0 { 0 } else { bond.at.0 + staking.action_delay };
        while g.height() + 1 < earliest || !is_staking_day(g.height() + 1) {
            mine(g, c, &[]);
        }
    }

    let h = g.height() + 1;
    let (spends, spends_right) = fuzz_spends(c, &bond);
    let mut redelegate = None;
    let (tx, valid, after, target) = match action {
        0 => {
            let target = c.below(3);
            let wrong_amount = c.unusual(32);
            (
                fuzz_create(g, c, &bond.seed, target, wrong_amount),
                bond.state == FuzzBondState::Absent && !wrong_amount,
                FuzzBondState::Active,
                target,
            )
        }
        1 => (fuzz_unbond(g, &bond.seed, spends), bond.state == FuzzBondState::Active && spends_right, FuzzBondState::Unbonding, bond.target),
        2 => (
            fuzz_withdraw(g, &bond.seed, 10u64.pow(1 + c.below(8) as u32), spends),
            false,
            FuzzBondState::Absent,
            bond.target,
        ),
        _ => {
            // To another finalizer; sometimes from one the bond does not target, for the refusal.
            let to = (bond.target + 1 + c.below(2)) % 3;
            let from = if c.unusual(32) { (bond.target + 1 + c.below(2)) % 3 } else { bond.target };
            redelegate = Some((from, to));
            (
                fuzz_redelegate(g, &bond.seed, from, to, spends),
                bond.state == FuzzBondState::Active && from == bond.target && spends_right,
                FuzzBondState::Active,
                to,
            )
        }
    };
    let delay_met = bond.at.0 == 0 || h >= bond.at.0 + staking.action_delay;
    let valid = valid && (action == 3 || (delay_met && is_staking_day(h)));

    if !bond.known {
        // The node may hold this bond in another state: the action may or may not apply. If it
        // does, the node holds a block `main` does not have, a rival at the next height.
        let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[tx]);
        g.tf.push_instr_load_pow(&block, ANY_OUTCOME);
        g.tf.push_instr_expect_node_alive(0);
        g.tip_known = false;
        g.rival_height = g.rival_height.max(h);
        return;
    }
    if valid {
        mine_staking(g, c, bond_i, tx, after, target, redelegate);
    } else {
        let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[tx]);
        refuse(g, c, &block);
        if !g.tip_known {
            g.bonds[bond_i].known = false;
        }
    }

    let bond = &g.bonds[bond_i];
    if bond.known && g.tip_known {
        let status = match bond.state {
            FuzzBondState::Absent => TF_BOND_ABSENT,
            FuzzBondState::Active => TF_BOND_ACTIVE,
            FuzzBondState::Unbonding => TF_BOND_UNBONDING,
        };
        let key = bond.key;
        g.tf.push_instr_expect_bond(key.0, status, TEST_STAKE_IGNORED, 0);
    }
    if c.unusual(64) {
        g.tf.push_instr_expect_staking_replay_matches(0);
    }
    if g.tip_known && c.unusual(48) {
        let blocks: Vec<Arc<Block>> = g.main.iter().map(|gen| gen.tip.clone()).collect();
        push_staking_totals(&mut g.tf, &g.network, g.params.staking.slash_analysis_window(), &blocks);
    }
}

/// Expects every finalizer bank and the staking pool totals at the tip of `blocks`, the best
/// chain from height 1 on, as replaying its staking from genesis gives them: bonded holds every
/// active bond, unbonded every unbonding one, and finalizer rewards every bank. A generated input
/// schedules no slashfork, so nothing is burned.
fn push_staking_totals(tf: &mut TF, network: &Network, slash_analysis_window: u32, blocks: &[Arc<Block>]) {
    let mut replay = zebra_state::StakingReplay::new(network.genesis_hash().0, &Default::default(), slash_analysis_window);
    for (i, block) in blocks.iter().enumerate() {
        let block_at = |at: zebra_chain::block::Height| blocks[at.0 as usize - 1].clone();
        // Every block pays issuance, as on the node (see staking_replay_matches).
        replay
            .apply_block(network, zebra_chain::block::Height(i as u32 + 1), block, true, block_at)
            .expect("the generated chain replays");
    }
    let (mut bonded, mut unbonded) = (0, 0);
    for (bond, status) in replay.bonds.values() {
        match status {
            zebra_state::BondStatusInChain::Active => bonded += u64::from(bond.amount),
            zebra_state::BondStatusInChain::Unbonding { .. } => unbonded += u64::from(bond.amount),
        }
    }
    let banks: std::collections::BTreeMap<[u8; 32], u64> =
        replay.finalizer_rewards.iter().filter(|&(_, &bank)| bank != 0).map(|(&finalizer, &bank)| (finalizer.0, bank)).collect();
    for (&finalizer, &bank) in &banks {
        tf.push_instr_expect_finalizer_bank(finalizer, bank, 0);
    }
    tf.push_instr_expect_pool_totals(bonded, unbonded, banks.values().sum(), 0);
}

/// The deepest a replayed transaction's first copy sits below the tip while it stays in the
/// non-finalized chain.
const REPLAY_DEPTH_MAX: u32 = zebra_state::MAX_BLOCK_REORG_HEIGHT / 2;

/// Blocks enough for what was mined before them to be finalized.
const FINALIZED_BETWEEN: u32 = zebra_state::MAX_BLOCK_REORG_HEIGHT + 10;

/// Extends `main` by `n` empty blocks, loaded without drawing choices, which a long run would
/// use up the input on.
fn load_empty_blocks(g: &mut FuzzGen, n: u32) {
    for _ in 0..n {
        let mut next = g.tip().clone();
        let block = next.next_block(&g.miner.clone());
        g.main.push(next);
        g.tf.push_instr_load_pow(&block, if g.tip_known { 0 } else { ANY_OUTCOME });
        g.after_main_grew();
    }
    // A mempool that misses tips while blocks arrive this fast resets, dropping what it held.
    for p in &mut g.pending {
        p.known = false;
    }
    g.expect_tip();
}

/// A staking action, empty blocks until it is finalized, then a replay. A bond is made first if
/// none is active, and is sometimes finalized first; then any activation the run would cross is passed before the action, since a
/// replay made under another upgrade is refused for that alone. Many actions are refused on
/// purpose, so a few are tried until one is mined.
fn move_finalize(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    if !g.bonds.iter().any(|bond| bond.known && bond.state == FuzzBondState::Active) {
        move_staking(g, c);
    }
    // Half the time the bonds are finalized before the action too, so the node finds a bond's
    // first version in the finalized state.
    if c.unusual(128) {
        load_empty_blocks(g, FINALIZED_BETWEEN + c.below(8) as u32);
    }
    let n = FINALIZED_BETWEEN + c.below(8) as u32;
    let upgrade_after_run = |g: &FuzzGen| NetworkUpgrade::current(&g.network, BlockHeight(g.height() + 2 + n));
    while g.tip().next_upgrade() != upgrade_after_run(g) {
        load_empty_blocks(g, 1);
    }
    let before = g.height();
    for _ in 0..4 {
        move_staking(g, c);
        if g.mined_staking.last().is_some_and(|s| s.height > before) {
            break;
        }
    }
    load_empty_blocks(g, n);
    move_replay(g, c);
}

/// A bond's first action, which spends its create's txid. A bond is made if none is active, then
/// `main` grows, sometimes until the bond is finalized. Sometimes a redelegate naming the bond's key
/// comes first, which must be refused, and sometimes a heavier branch from below the first spend
/// undoes it.
fn move_first_spend(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    let staking = g.params.staking;
    let active_bonds = |g: &FuzzGen| -> Vec<usize> {
        (0..g.bonds.len()).filter(|&i| g.bonds[i].known && g.bonds[i].state == FuzzBondState::Active).collect()
    };
    if active_bonds(g).is_empty() {
        fund_bond(g);
        while (g.height() + 1) % staking.period >= staking.day_window {
            mine(g, c, &[]);
        }
        if g.tip_known {
            let bond_i = new_fuzz_bond(g);
            let target = c.below(3);
            let seed = g.bonds[bond_i].seed.clone();
            let create = fuzz_create(g, c, &seed, target, false);
            mine_staking(g, c, bond_i, create, FuzzBondState::Active, target, None);
        }
    }
    let mut past = c.below(8) as u32;
    if c.unusual(128) {
        past += FINALIZED_BETWEEN;
    }
    load_empty_blocks(g, past);
    refresh_model(g);

    let active = active_bonds(g);
    if g.tip_known && !active.is_empty() && c.unusual(128) {
        let bond = g.bonds[active[c.below(active.len())]].clone();
        let wrong = fuzz_redelegate(g, &bond.seed, bond.target, (bond.target + 1 + c.below(2)) % 3, TxId::from_bytes(bond.key.0));
        let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[wrong]);
        refuse(g, c, &block);
    }
    let before = g.height();
    for _ in 0..4 {
        move_staking(g, c);
        if g.mined_staking.last().is_some_and(|s| s.height > before) {
            break;
        }
    }
    let spent_at_tip = g.mined_staking.last().is_some_and(|s| s.height > before && s.height == g.height());
    if spent_at_tip && c.unusual(128) {
        let depth = 1 + c.below((g.height() as usize - 1).min(FORK_DEPTH_MAX));
        let len = depth + 1 + c.below(2);
        fork(g, c, depth, len);
    }
}

/// A staking action mined on `main`, mined again in the next block. Most often a redelegate whose
/// bond is first moved back to the finalizer the redelegate leaves, so only the replay's hash and
/// the bond txid it spends tell it apart. The node must refuse it, whether or not the first copy is
/// finalized.
fn move_replay(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    // A finalized first copy under another network upgrade would be refused for that alone.
    let next_upgrade = g.tip().next_upgrade();
    let recent: Vec<usize> = (0..g.mined_staking.len())
        .filter(|&i| {
            let depth = g.height() + 1 - g.mined_staking[i].height;
            depth < REPLAY_DEPTH_MAX || (depth > FINALIZED_BETWEEN && g.mined_staking[i].tx.network_upgrade() == Some(next_upgrade))
        })
        .collect();
    if recent.is_empty() {
        return move_staking(g, c);
    }
    let redelegates: Vec<usize> = recent
        .iter()
        .copied()
        .filter(|&i| {
            let bond = &g.bonds[g.mined_staking[i].bond_i];
            g.mined_staking[i].redelegate.is_some() && bond.known && bond.state == FuzzBondState::Active
        })
        .collect();
    let i = if !redelegates.is_empty() && !c.unusual(64) {
        let i = redelegates[c.below(redelegates.len())];
        let (bond_i, (from, _)) = (g.mined_staking[i].bond_i, g.mined_staking[i].redelegate.expect("a redelegate"));
        let bond = g.bonds[bond_i].clone();
        if g.tip_known && bond.target != from && !c.unusual(32) {
            let back = fuzz_redelegate(g, &bond.seed, bond.target, from, bond.bond_txid);
            mine_staking(g, c, bond_i, back, FuzzBondState::Active, from, Some((bond.target, from)));
        }
        i
    } else {
        recent[c.below(recent.len())]
    };

    let replay = g.mined_staking[i].clone();
    let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[replay.tx.clone()]);
    refuse(g, c, &block);
    if !g.tip_known {
        g.bonds[replay.bond_i].known = false;
    }
}

/// Two redelegates of one active bond in one block, which single-action moves never make: mostly the second spends the first's txid, so the block is valid and leaves
/// the bond at the second's version; sometimes it spends the version both started from, so the
/// node must refuse the block.
fn move_redelegate_twice(g: &mut FuzzGen, c: &mut Choices) {
    refresh_model(g);
    let active: Vec<usize> =
        (0..g.bonds.len()).filter(|&i| g.bonds[i].known && g.bonds[i].state == FuzzBondState::Active).collect();
    if active.is_empty() || !g.tip_known {
        return move_staking(g, c);
    }
    let bond_i = active[c.below(active.len())];
    let bond = g.bonds[bond_i].clone();
    let mid = (bond.target + 1 + c.below(2)) % 3;
    let to = (mid + 1 + c.below(2)) % 3;
    let first = fuzz_redelegate(g, &bond.seed, bond.target, mid, bond.bond_txid);
    let chained = !c.unusual(8);
    let second_spends = if chained { TxId::from(first.hash()) } else { bond.bond_txid };
    let second = fuzz_redelegate(g, &bond.seed, mid, to, second_spends);

    if !chained {
        let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[first, second]);
        refuse(g, c, &block);
        return;
    }
    let h = g.height() + 1;
    let known = mine(g, c, &[first.clone(), second.clone()]);
    let at = (h, g.main[h as usize - 1].tip.hash());
    g.bonds[bond_i] = FuzzBond { target: to, target_at: at, known, bond_txid: TxId::from(second.hash()), ..bond.clone() };
    g.mined_staking.push(FuzzMinedStaking { tx: first, bond_i, height: h, block: at.1, redelegate: Some((bond.target, mid)) });
    g.mined_staking.push(FuzzMinedStaking { tx: second, bond_i, height: h, block: at.1, redelegate: Some((mid, to)) });
    if known {
        g.tf.push_instr_expect_bond(bond.key.0, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    }
}
// ---- End of transaction and staking moves ----

// ---- BFT ----
// A generator of its own: a supplied-BFT chain, SUPPLIED_FINALIZER signing everything as
// `bonded_start` arranges, over a PoW chain that only grows. Each step may first offer a block wrong
// in one field `validate` checks against the parent, which must be refused, and then offers a
// valid one, which must be decided: a proposal one finalizer gets refused, or would have got
// decided, must never keep a later honest one out.

struct BftFuzz {
    tf: TF,
    gen: BlockGen,
    miner: Address,
    /// `pow[i]` is the PoW block at height `i + 1 + BONDED_SHIFT`.
    pow: Vec<Arc<Block>>,
    /// The decided chain's length, and its tip's certificate and first header's index.
    decided: u32,
    tip_ptr: FatPointerToTFC,
    tip_from: usize,
}

/// The TFC at `height` on `parent` carrying `headers`, at `version` and `do_not_include`, with
/// SUPPLIED_FINALIZER's certificate; the genesis's is empty.
fn bft_fuzz_block(parent: &FatPointerToTFC, height: u32, headers: &[Arc<Block>], version: u32, do_not_include: u64) -> TFCAndFatPointerToItWrap {
    let mut block = create_pos_and_ptr_to_finalize_pow_at_round(height, parent.clone(), headers, 1).0.block;
    block.version = version;
    block.do_not_include_until_bc_height = BlockHeight64(do_not_include);
    if height == 0 {
        return TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64(0), 0, Certificate::EMPTY));
    }
    let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
    let fat_ptr = signed_fat_pointer(&block, u64::from(height), 1, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], &VoteNamespace::NIL);
    TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
}

fn bft_fuzz_grow_pow(f: &mut BftFuzz, c: &mut Choices) {
    for _ in 0..1 + c.below(3) {
        f.pow.push(f.gen.next_block(&f.miner));
        f.tf.push_instr_load_pow(&f.gen.tip, 0);
    }
}

fn bft_fuzz_step(f: &mut BftFuzz, c: &mut Choices) {
    let sigma = HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize;
    // Strict Linearity puts the snapshot above the parent's, or at it on the genesis TFC.
    let (lo, hi) = (if f.decided <= 1 { f.tip_from } else { f.tip_from + 1 }, f.pow.len() - sigma);
    let from = lo + c.below(hi - lo + 1);
    let headers = f.pow[from..from + sigma].to_vec();

    if c.unusual(128) {
        let wrong_version = |c: &mut Choices| match c.below(3) {
            0 => TFC_VERSION + 1,
            1 => u32::MAX,
            _ => TFC_VERSION + 2 + c.below(1000) as u32,
        };
        let (parent, h) = (&f.tip_ptr, f.decided);
        let bad = match c.below(5) {
            1 if h > 1 => bft_fuzz_block(parent, h, &f.pow[f.tip_from..f.tip_from + sigma], TFC_VERSION, 0),
            2 => {
                let claimed = if h > 0 && c.unusual(128) { h - 1 } else { h + 1 + c.below(3) as u32 };
                bft_fuzz_block(parent, claimed, &headers, TFC_VERSION, 0)
            }
            3 if h > 0 && f.tip_from > 0 => {
                let below = c.below(f.tip_from);
                bft_fuzz_block(parent, h, &f.pow[below..below + sigma], TFC_VERSION, 0)
            }
            // No slashfork is scheduled, so the parent's value, 0, is the only one allowed.
            4 => {
                let raised = match c.below(3) {
                    0 => 1,
                    1 => u64::MAX,
                    _ => 1 + c.below(1 << 20) as u64,
                };
                bft_fuzz_block(parent, h, &headers, TFC_VERSION, raised)
            }
            _ => bft_fuzz_block(parent, h, &headers, wrong_version(c), 0),
        };
        push_decided_pos(&mut f.tf, &bad, SHOULD_FAIL);
        f.tf.push_instr_expect_node_alive(0);
        f.tf.push_instr_expect_pos_chain_length(f.decided as usize, 0);
    }

    let good = bft_fuzz_block(&f.tip_ptr, f.decided, &headers, TFC_VERSION, 0);
    push_decided_pos(&mut f.tf, &good, 0);
    f.decided += 1;
    f.tip_ptr = good.0.fat_ptr.clone();
    f.tip_from = from;
    f.tf.push_instr_expect_pos_chain_length(f.decided as usize, 0);
}

fn generate_bft(c: &mut Choices) -> Vec<u8> {
    let sigma = HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize;
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (gen, miner, pow) = bonded_pow_chain_for(&mut tf, sigma + c.below(4));
    let mut f = BftFuzz { tf, gen, miner, pow, decided: 0, tip_ptr: FatPointerToTFC::null(), tip_from: 0 };
    let steps = 2 + c.below(14);
    // An eighth restart the node once, which restores its decided chain from its state.
    let restart_at = c.unusual(32).then(|| c.below(steps));
    for k in 0..steps {
        if f.tip_from + HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize == f.pow.len() || c.unusual(96) {
            bft_fuzz_grow_pow(&mut f, c);
        }
        if restart_at == Some(k) {
            f.tf.push_instr_restart(c.below(2) == 0);
            f.tf.push_instr_expect_pos_chain_length(f.decided as usize, 0);
        }
        bft_fuzz_step(&mut f, c);
    }
    f.tf.push_instr_expect_node_alive(0);
    f.tf.write_to_bytes()
}
// ---- End of BFT ----

// ---- BFT through the engine ----
// Inputs where the node's own tenderlink engine runs: the bonded four-member roster of the BFT
// rounds scenes, activated, then PoW growth (direct and over STP, with side branches) between
// heights the engine decides from the synthetic finalizers' messages, which arrive in any order,
// with duplicates and wrong-namespace votes among them, and the clock moving between them. Between
// heights, coinbases are spent through every doorway, some twice, and mined, and bonds are made
// to the roster's members, so decisions meet a busy mempool and a roster whose stake moves.
// Finalizers on no roster send mangled tenderlink packets among them.
//
// Each round checks who proposes, and each decision that needed the node's stake checks that the
// node prevoted and precommitted it. PoW blocks cite the decisions, mostly the newest, and each
// citation that moves `fin` checks it and the finality of blocks on both sides of it, side
// branches it excludes among them. The staking pools are checked against a replay of the chain.
//
// The writer must know every decided block, to propose the next height on it, and every
// proposer. The proposer is a pure function of the roster, height and round, and the roster for
// a height is the stake at the snapshot of the block below: active bonds plus reward banks,
// which every PoW block's issuance grows. The writer replays the chain it generated up to each
// snapshot, as the node does, and picks the proposer from that. A round the node would propose
// is failed with nil votes, so the node's own proposals, whose values only it knows, are never
// decided.

struct EngineFuzz {
    tf: TF,
    scene: BftRoundsScene,
    /// `gens[i]` is the generator after the `i`-th block above the scene's, so a side branch can
    /// start below the tip.
    gens: Vec<BlockGen>,
    /// The engine's height and round, as the writer has driven it.
    height: u64,
    round: u32,
    /// The decided block the next proposal builds on, and the PoW height it finalized.
    parent: FatPointerToTFC,
    snapshot: u32,
    next_fresh_peer: u64,
    sides: u8,
    /// Ticks of the clock since the engine's current round began, as the writer has moved it.
    round_ticks: u32,
    /// The best chain's blocks by height (genesis, which carries no staking state, as `None`).
    main: Vec<Option<Arc<Block>>>,
    /// The chain's staking, replayed through `replayed_to`.
    replay: zebra_state::StakingReplay,
    replayed_to: u32,
    /// The key the scene mines to, which owns every coinbase.
    key: TestKey,
    /// Transactions the mempool holds that no block of `main` has mined yet.
    pending: Vec<Arc<Transaction>>,
    /// Coins spent by `pending`, which the generator's own coin tracking does not see until mined.
    held: Vec<zebra_chain::transparent::OutPoint>,
    /// As `held`, the positions of the Ironwood notes that `pending`'s bonds spend.
    held_notes: Vec<usize>,
    bonds_made: u32,
    /// The decision `main`'s tip cites, null until a block cites one, and its snapshot. Once a
    /// block cites a decision, every block above it cites that one or a later one (the
    /// Extension rule). `gen_cites[i]` is what `gens[i]`'s tip cites.
    cite: FatPointerToTFC,
    cite_snapshot: u32,
    gen_cites: Vec<FatPointerToTFC>,
    /// The newest decision the writer can name, which a block may cite, with its snapshot.
    citable: Option<(FatPointerToTFC, u32)>,
    /// Each decision the writer can name, with its height, its round and the roster of its height,
    /// so it can be signed again.
    decisions: Vec<(TFC, u64, u32, Vec<PubKeyID>)>,
    /// Blocks offered that name the decision their parent cites with other bytes.
    recited: u32,
    /// The height of `fin` the node must hold: the snapshot of the newest decision a best tip
    /// has cited.
    fin: Option<u32>,
    /// Side-branch blocks, with the height of the block each branch forks from.
    side_blocks: Vec<(u32, zebra_chain::block::Hash)>,
    /// The next synthetic finalizer index that is on no roster, for packets that may get the
    /// sender disconnected.
    next_stranger: u64,
    /// Whether `parent` is the node's decided tip. Once the node's own proposal is decided it is
    /// not: that block's certificate holds the precommits the node gathered, which only the node
    /// knows, so later proposals ask the harness to build on the node's tip (TF_BFT_ON_NODE_TIP)
    /// and no later decision is cited.
    parent_known: bool,
    /// The PoW tip when the engine entered its current round, which is when the node, if it is the
    /// round's proposer, makes its proposal.
    round_start_tip: u32,
    /// Pending spends whose first output, to `key`, no other pending transaction spends yet: what
    /// a chained spend can spend before it is mined.
    chainable: Vec<Arc<Transaction>>,
    /// Transactions the mempool holds that are never mined, until their expiry height has passed
    /// and they must be gone: each with its expiry height and the coin it holds.
    expiring: Vec<(Arc<Transaction>, u32, zebra_chain::transparent::OutPoint)>,
}

/// Synthetic finalizers from here on hold no stake, so the node may disconnect them without the
/// roster losing a vote.
const STRANGERS_FROM: u64 = 1000;

/// The next block on `gen`, citing `cite` unless it is null.
fn cited_block(gen: &mut BlockGen, miner: &Address, txs: &[Arc<Transaction>], cite: &FatPointerToTFC) -> Arc<Block> {
    cited_block_paying(gen, miner, txs, 0, cite)
}

/// See `BlockGen::create_block` for `coins`.
fn cited_block_paying(gen: &mut BlockGen, miner: &Address, txs: &[Arc<Transaction>], coins: usize, cite: &FatPointerToTFC) -> Arc<Block> {
    let block = gen.next_block_paying(miner, txs, coins);
    if *cite == FatPointerToTFC::null() {
        block
    } else {
        point_tip_at_bft(gen, cite)
    }
}

impl EngineFuzz {
    /// The stake each finalizer votes with at `snapshot`: its active bonds plus its bank, as the
    /// node aggregates them.
    fn stakes_at(&mut self, snapshot: u32) -> Vec<([u8; 32], u64)> {
        assert!(snapshot >= self.replayed_to, "snapshots only move up");
        for height in self.replayed_to + 1..=snapshot {
            let block = self.main[height as usize].clone().expect("only genesis is missing");
            let main = &self.main;
            let block_at = |at: zebra_chain::block::Height| main[at.0 as usize].clone().expect("the slash window does not reach genesis");
            // Every block pays issuance, as on the node (see staking_replay_matches).
            self.replay
                .apply_block(&self.scene.gen.network, zebra_chain::block::Height(height), &block, true, block_at)
                .expect("the generated chain replays");
        }
        self.replayed_to = snapshot;
        let mut stakes: std::collections::HashMap<[u8; 32], u64> = Default::default();
        for (bond, status) in self.replay.bonds.values() {
            if matches!(status, zebra_state::BondStatusInChain::Active) {
                *stakes.entry(bond.target_finalizer.0).or_default() += u64::from(bond.amount);
            }
        }
        for (finalizer, bank) in &self.replay.finalizer_rewards {
            if *bank != 0 {
                *stakes.entry(finalizer.0).or_default() += bank;
            }
        }
        stakes.into_iter().collect()
    }

    /// Who proposes at the engine's height and round: a synthetic finalizer, or TF_BFT_THE_NODE.
    fn proposer(&mut self) -> u64 {
        let members = self.stakes_at(self.snapshot);
        let proposer = bft_proposer(&members, self.scene.active_roster_max_n, self.height, self.round).expect("the roster has stake");
        if proposer == self.scene.member_pub_keys[0].0 {
            return TF_BFT_THE_NODE;
        }
        self.scene
            .finalizers
            .iter()
            .map(|&k| u64::from(k))
            .find(|&k| synthetic_finalizer_identity(k) == proposer)
            .expect("the proposer is on the roster")
    }

    /// Whether the synthetic finalizers' stake on the roster of the engine's height falls short
    /// of a quorum, so the height is decided only with the node's votes. Bonds and rewards can carry them past it.
    fn node_needed_for_quorum(&mut self) -> bool {
        let mut members = self.stakes_at(self.snapshot);
        members.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        members.truncate(self.scene.active_roster_max_n);
        let total: u64 = members.iter().map(|&(_, stake)| stake).sum();
        let node = self.scene.member_pub_keys[0].0;
        let synthetic: u64 = members.iter().filter(|&&(key, _)| key != node).map(|&(_, stake)| stake).sum();
        synthetic < decision_threshold(total)
    }

    /// A synthetic finalizer without which the rest of the roster is still a quorum, so that what it
    /// signs cannot decide the height either way; `None` if none is.
    fn equivocator(&mut self, c: &mut Choices) -> Option<u16> {
        let members = self.stakes_at(self.snapshot);
        let total: u64 = members.iter().map(|&(_, stake)| stake).sum();
        let threshold = decision_threshold(total);
        let k = self.scene.finalizers[c.below(self.scene.finalizers.len())];
        let key = synthetic_finalizer_identity(k.into());
        let stake: u64 = members.iter().filter(|&&(member, _)| member == key).map(|&(_, stake)| stake).sum();
        (total - stake >= threshold).then_some(k)
    }

    /// A tenderlink packet from a synthetic finalizer on no roster, mostly a real kind of packet
    /// mangled: a status, a vote or a proposal signed under another namespace, a second
    /// hello, or bytes at random. Whether the node keeps the sender is its call; it must stay
    /// up and go on deciding, which the next decision checks.
    fn garbage_packet(&mut self, c: &mut Choices) {
        let k = self.next_stranger;
        self.next_stranger += 1;
        let (key, stranger) = zebrad::crosslink::test_format::test_finalizer_key(synthetic_finalizer_seed(k).as_bytes());
        // Payload bytes come from their own stream, so a long packet does not use up `c`.
        let noise_seed = (c.below(1 << 16) as u64) << 16 | c.below(1 << 16) as u64;
        let mut noise = Choices::from_seed(noise_seed, 4096);
        let roster_n = self.scene.member_pub_keys.len();
        // usize to u32: a roster index.
        let signer = c.below(roster_n) as u32;
        // The writer cannot know the namespace the node's roster signs under, so these are real
        // packets of a roster with the same members under another one, the stranger sitting in
        // the seat it claims: tenderlink signs only with the key of the member a vote names.
        let members: Vec<tenderlink::engine::Member> = self.scene.member_pub_keys.iter().enumerate()
            .map(|(i, &(identity, _))| if i == signer as usize {
                tenderlink::engine::Member::single_ed25519(stranger.0, 1)
            } else {
                let hot_key = fixture_hot_key(PubKeyID(identity)).expect("a scene's members are fixtures");
                tenderlink::engine::Member { identity, hot_key, key_version: 0, weight: 1 }
            })
            .collect();
        let timeouts = tenderlink::engine::Timeouts { propose: 3000, prevote: 1000, precommit: 1000, inc_propose: 3, inc_prevote: 1, inc_precommit: 2 };
        let max_body = tenderlink::PROPOSAL_MAX_SIZE;
        let view = tenderlink::engine::runtime::EngineView {
            height: BftHeight64(self.height),
            round: self.round.into(),
            step: tenderlink::engine::Step::Propose,
            config: tenderlink::engine::Config::crosslink(std::array::from_fn(|_| noise.byte()), members, max_body, 1, timeouts).expect("a roster with members is a configuration"),
            roster: Vec::new(),
            active_roster_max_n: self.scene.active_roster_max_n,
            limits: tenderlink::engine::wire::Limits { max_members: roster_n, max_body },
        };
        let mut packet = match c.below(5) {
            0 => tenderlink::engine::runtime::status_packet_wanting_the_proposal(&view, BftHeight64(self.height), self.round.into(), c.below(1 << 16) as u64).expect("a status encodes"),
            1 => {
                let id = (c.below(2) == 0).then(|| std::array::from_fn(|_| noise.byte()));
                let kind = [tenderlink::engine::VoteKind::Enter, tenderlink::engine::VoteKind::Prevote, tenderlink::engine::VoteKind::Precommit][c.below(3)];
                // An Enter vote names no value, so signing refuses one with an id.
                let id = id.filter(|_| kind != tenderlink::engine::VoteKind::Enter);
                tenderlink::engine::runtime::vote_packet(&view, &key, kind, BftHeight64(self.height), self.round.into(), id, signer).expect("a vote encodes")
            }
            2 => {
                let value: Vec<u8> = (0..1 + c.below(3000)).map(|_| noise.byte()).collect();
                tenderlink::engine::runtime::proposal_packet(&view, &key, BftHeight64(self.height), self.round.into(), None, &value, signer).expect("a proposal encodes").0
            }
            3 => tenderlink::engine::runtime::hello_packet(&key, &[0x5f; 64]),
            _ => (0..c.below(1500)).map(|_| noise.byte()).collect(),
        };
        match c.below(5) {
            0 => {}
            1 => packet.truncate(c.below(packet.len().max(1))),
            2 => {
                for _ in 0..1 + c.below(4) {
                    if !packet.is_empty() {
                        let i = c.below(packet.len());
                        packet[i] ^= 1 << c.below(8);
                    }
                }
            }
            3 => {
                if let Some(tag) = packet.first_mut() {
                    *tag = c.below(256) as u8;
                }
            }
            _ => packet.extend((0..1 + c.below(64)).map(|_| noise.byte())),
        }
        self.tf.push_instr_bft_recv_packet(k, &packet, ANY_OUTCOME);
        self.tf.push_instr_expect_node_alive(0);
    }

    /// Every finalizer bank and the staking pool totals at `main`'s tip, as replaying its staking
    /// from genesis gives them. The node keeps the pools apart from the bonds, so this checks
    /// that accounting, which EXPECT_STAKING_REPLAY_MATCHES does not.
    fn expect_staking_totals(&mut self) {
        let blocks: Vec<Arc<Block>> = self.main[1..].iter().map(|block| block.clone().expect("only genesis is missing")).collect();
        push_staking_totals(&mut self.tf, &self.scene.gen.network, BFT_ROUNDS_PARAMETERS.staking.slash_analysis_window(), &blocks);
    }

    fn tip_height(&self) -> u32 {
        self.scene.gen.tip.coinbase_height().expect("generated blocks have a height").0
    }

    fn extend(&mut self, c: &mut Choices) {
        self.extend_with(c, &[]);
    }

    /// The next block of `main`, which mostly cites the newest decision once there is one, and
    /// otherwise repeats its parent's citation, as a miner whose template lags would. A tip citing
    /// a decision moves `fin` to that decision's snapshot, which every decision here buries
    /// `sigma` deep, so the clamp to `prune_sigma` never binds.
    fn extend_with(&mut self, c: &mut Choices, txs: &[Arc<Transaction>]) {
        self.extend_paying(c, txs, 0);
    }

    /// See `BlockGen::create_block` for `coins`.
    fn extend_paying(&mut self, c: &mut Choices, txs: &[Arc<Transaction>], coins: usize) {
        self.gens.push(self.scene.gen.clone());
        self.gen_cites.push(self.cite.clone());
        if let Some((pointer, snapshot)) = self.citable.clone() {
            if self.cite != pointer && c.below(4) != 0 {
                self.cite = pointer;
                self.cite_snapshot = snapshot;
            }
        }
        let block = cited_block_paying(&mut self.scene.gen, &self.scene.miner.clone(), txs, coins, &self.cite);
        self.main.push(Some(block.clone()));
        if c.unusual(64) {
            self.tf.push_instr_recv_pow(&block, self.next_fresh_peer, 0);
            self.next_fresh_peer += 1;
        } else {
            self.tf.push_instr_load_pow(&block, 0);
        }
        self.scene.pow.push(block);
        self.tf.push_instr_expect_pow_tip(&self.scene.gen.tip.hash(), 0);
        self.expire();
        if self.cite != FatPointerToTFC::null() && self.fin.map_or(true, |fin| fin < self.cite_snapshot) {
            self.fin = Some(self.cite_snapshot);
            self.expect_finality(c);
        }
    }

    fn main_hash(&self, height: u32) -> zebra_chain::block::Hash {
        self.main[height as usize].as_ref().expect("only genesis is missing").hash()
    }

    /// `fin` where the writer put it, and the finality the node reports for a few blocks: on
    /// `main` at and above `fin`, and on a side branch that forks below it, which `fin` excludes.
    fn expect_finality(&mut self, c: &mut Choices) {
        let Some(fin) = self.fin else { return };
        let fin_hash = self.main_hash(fin);
        self.tf.push_instr_expect_finalized_tip(Some(&fin_hash), 0);
        self.tf.push_instr_expect_pow_block_finality(&fin_hash, Some(TFLBlockFinality::Finalized), 0);
        let below = 1 + c.below(fin as usize) as u32;
        self.tf.push_instr_expect_pow_block_finality(&self.main_hash(below), Some(TFLBlockFinality::Finalized), 0);
        let above = fin + 1 + c.below((self.tip_height() - fin) as usize) as u32;
        self.tf.push_instr_expect_pow_block_finality(&self.main_hash(above), Some(TFLBlockFinality::NotYetFinalized), 0);
        let excluded: Vec<zebra_chain::block::Hash> =
            self.side_blocks.iter().filter(|&&(fork, _)| fork < fin).map(|&(_, hash)| hash).collect();
        if !excluded.is_empty() {
            let hash = excluded[c.below(excluded.len())];
            self.tf.push_instr_expect_pow_block_finality(&hash, Some(TFLBlockFinality::CantBeFinalized), 0);
        }
    }

    /// A branch from two or more below the tip, shorter than the best chain, so the tip stays.
    /// Its blocks cite what the block they fork from cites. One forking below `fin` conflicts
    /// with it: whether the node takes such a block or refuses it, its tip and `fin` stay.
    fn side_branch(&mut self, c: &mut Choices) {
        let n = self.gens.len();
        if n < 3 {
            return self.extend(c);
        }
        // Mostly close below the tip; sometimes from anywhere, so a branch can fork below `fin`.
        let from = if self.fin.is_some() && c.below(2) == 0 { c.below(n - 2) } else { n - 2 - c.below((n - 2).min(4)) };
        let mut side = self.gens[from].clone();
        let side_cite = self.gen_cites[from].clone();
        let fork = side.tip.coinbase_height().expect("generated blocks have a height").0;
        let flags = if self.fin.is_some_and(|fin| fork < fin) { ANY_OUTCOME } else { 0 };
        self.sides = self.sides.wrapping_add(1);
        let miner = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([self.sides | 0x80; 20]));
        // Shorter than main: `from + 1` holds main's block at the same height as side's first.
        for _ in 0..1 + c.below((n - from - 1).min(6)) {
            let block = cited_block(&mut side, &miner, &[], &side_cite);
            self.tf.push_instr_load_pow(&block, flags);
            self.side_blocks.push((fork, block.hash()));
        }
        if flags != 0 {
            self.tf.push_instr_expect_node_alive(0);
        }
        self.tf.push_instr_expect_pow_tip(&self.scene.gen.tip.hash(), 0);
        if flags != 0 {
            self.expect_finality(c);
        }
    }

    /// A block on the tip naming the decision the tip cites with other bytes: signed again by
    /// another set of the finalizers, or at another round, or with a byte changed past the TFC
    /// hash. It is refused, and the tip stays. Its miner is its own, so no block offered
    /// later has its hash.
    fn recite(&mut self, c: &mut Choices) {
        let cited = self.cite.points_at_block_hash();
        let Some((block, height, round, roster)) = self.decisions.iter().find(|(block, ..)| block.blake3_hash() == cited).cloned() else {
            return self.extend(c);
        };
        let seeds: Vec<String> = self.scene.finalizers.iter().map(|&k| synthetic_finalizer_seed(k.into())).collect();
        let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
        let resigned_at = |round: u32, mask: usize| {
            let signers: Vec<&[u8]> = seeds.iter().enumerate().filter(|&(i, _)| mask & 1 << i != 0).map(|(_, &seed)| seed).collect();
            signed_fat_pointer(&block, height, round, &roster, &signers, &VoteNamespace::NIL)
        };
        let full = (1 << seeds.len()) - 1;
        let other_round = round + 1 + c.below(3) as u32;
        let pointer = match c.below(3) {
            0 => resigned_at(round, 1 + c.below(full - 1)),
            1 => resigned_at(other_round, full),
            _ => {
                let mut bytes = self.cite.to_bytes();
                let at = 32 + c.below(bytes.len() - 32);
                bytes[at] ^= 1 << c.below(8);
                FatPointerToTFC::try_from_bytes(&bytes).unwrap_or_else(|| resigned_at(other_round, full))
            }
        };
        assert_eq!(pointer.points_at_block_hash(), cited);
        assert_ne!(pointer, self.cite);

        self.sides = self.sides.wrapping_add(1);
        let miner = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([self.sides | 0x80; 20]));
        let refused = cited_block(&mut self.scene.gen.clone(), &miner, &[], &pointer);
        self.tf.push_instr_load_pow(&refused, SHOULD_FAIL);
        self.tf.push_instr_expect_rejection_reason(refusal_of_a_recited_pointer(&self.cite, &pointer), 0);
        self.tf.push_instr_expect_pow_tip(&self.scene.gen.tip.hash(), 0);
        self.recited += 1;
    }

    /// The oldest mature coinbase no pending transaction spends.
    fn coin(&self) -> Option<(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output)> {
        let gen = &self.scene.gen;
        let next_height = gen.tip.coinbase_height().expect("generated blocks have a height").0 + 1;
        let lock_script = self.key.lock_script();
        gen.utxos
            .iter()
            .filter(|(outpoint, utxo)| {
                utxo.from_coinbase
                    && utxo.output.lock_script == lock_script
                    && next_height >= utxo.height.0 + zebra_chain::transparent::MIN_TRANSPARENT_COINBASE_MATURITY
                    && !self.held.contains(outpoint)
            })
            .min_by_key(|(outpoint, utxo)| (utxo.height, outpoint.hash.0, outpoint.index))
            .map(|(outpoint, utxo)| (*outpoint, utxo.output.clone()))
    }

    /// `tx` through a doorway chosen by `c`: local, a peer's wire message, or relayed over STP.
    fn submit(&mut self, c: &mut Choices, tx: &Transaction, flags: u32) {
        match c.below(3) {
            0 => self.tf.push_instr_submit_tx(tx, flags),
            doorway => {
                let peer = self.next_fresh_peer;
                self.next_fresh_peer += 1;
                if doorway == 1 {
                    self.tf.push_instr_recv_tx_wire(tx, peer, flags);
                } else {
                    self.tf.push_instr_recv_tx_stp(tx, peer, flags);
                }
            }
        }
    }

    /// A coinbase spent, paying the mempool's fee: taken, and resident until mined.
    fn spend(&mut self, c: &mut Choices) {
        let Some(coin) = self.coin() else { return self.extend(c) };
        let tx = transparent_spend(self.scene.gen.next_upgrade(), &self.key, coin.clone());
        self.submit(c, &tx, 0);
        self.tf.push_instr_expect_mempool_contains(&tx, 0);
        self.held.push(coin.0);
        self.chainable.push(tx.clone());
        self.pending.push(tx);
    }

    /// Another spend of a coin a pending transaction spends, paying more: refused, through
    /// whichever doorway, and the pending one stays.
    fn double_spend(&mut self, c: &mut Choices) {
        let Some(first) = self.pending.get(c.below(self.pending.len().max(1))).cloned() else { return self.spend(c) };
        let Some(input) = first.inputs().first().and_then(|input| input.outpoint()) else { return };
        let Some(utxo) = self.scene.gen.utxos.get(&input).cloned() else { return };
        let value = utxo.output.value;
        let fee = (value - first.outputs()[0].value).expect("the first spend pays a fee");
        let more = (fee + zebra_chain::amount::Amount::try_from(1_000).expect("a small amount")).expect("fees stay small");
        let output = zebra_chain::transparent::Output::new((value - more).expect("the coin covers the fee"), self.key.lock_script());
        let second = signed_tx(self.scene.gen.next_upgrade(), Some(&self.key), &[(input, utxo.output.clone())], vec![output], None, 0);
        self.submit(c, &second, SHOULD_FAIL);
        self.tf.push_instr_expect_mempool_contains(&first, 0);
    }

    /// A block mining every pending transaction: each leaves the mempool.
    fn mine_pending(&mut self, c: &mut Choices) {
        if self.pending.is_empty() {
            return self.extend(c);
        }
        let txs = std::mem::take(&mut self.pending);
        self.held.clear();
        self.held_notes.clear();
        self.chainable.clear();
        // Expiring ones stay in the mempool, and their coins stay held.
        self.held.extend(self.expiring.iter().map(|(_, _, coin)| *coin));
        self.extend_with(c, &txs);
        for tx in &txs {
            self.tf.push_instr_expect_mempool_absent(tx, 0);
        }
        if c.below(2) == 0 {
            self.expect_staking_totals();
        }
    }

    /// A bond of 10^7 zats to a member of the roster, so the roster's stake moves and the
    /// writer's replay of it must follow. Inside the staking window it goes through the mempool
    /// and is mined later; outside it, a block holding it is refused.
    fn bond(&mut self, c: &mut Choices) {
        let free = self.scene.gen.ironwood.unspent().iter().find(|coin| !self.held_notes.contains(&coin.position())).copied();
        let Some(coin) = free else { return self.extend_paying(c, &[], 1) };
        let staking = BFT_ROUNDS_PARAMETERS.staking;
        let target = match c.below(1 + self.scene.finalizers.len()) {
            0 => node_finalizer(),
            k => fixture_finalizer(synthetic_finalizer_seed(self.scene.finalizers[k - 1].into()).as_bytes()),
        };
        self.bonds_made += 1;
        let seed = format!("engine-bond-{}", self.bonds_made);
        let tx = staking_tx_create_bond_funded(&self.scene.gen, seed.as_bytes(), target, 10_000_000, &coin);
        let next_height = self.tip_height() + 1;
        if next_height % staking.period < staking.day_window {
            self.submit(c, &tx, 0);
            self.tf.push_instr_expect_mempool_contains(&tx, 0);
            self.held_notes.push(coin.position());
            self.pending.push(tx);
        } else {
            let refused = cited_block(&mut self.scene.gen.clone(), &self.scene.miner.clone(), &[tx], &self.cite);
            self.tf.push_instr_load_pow(&refused, SHOULD_FAIL);
            self.tf.push_instr_expect_rejection_reason("staking window", 0);
        }
    }

    /// A transaction other than a single coin's spend, through any doorway: a chained spend of a
    /// pending transaction's output, a spend of two coins into three outputs, one expiring a few
    /// blocks on that is never mined, or one the mempool must refuse (expired, spending an
    /// immature coinbase, signed by the wrong key, or paying out more than it spends), whose block
    /// is refused too.
    fn fancy_tx(&mut self, c: &mut Choices) {
        use zebra_chain::amount::{Amount, NonNegative};
        use zebra_chain::transparent::{OutPoint, Output};
        let upgrade = self.scene.gen.next_upgrade();
        let next_height = self.tip_height() + 1;
        let fee_for = |inputs: &[(OutPoint, Output)], outputs: Vec<Output>, key: &TestKey, expiry: u32| {
            mempool_fee(&signed_tx(upgrade, Some(key), inputs, outputs, None, expiry))
        };
        match c.below(4) {
            0 => {
                let Some(parent) = (!self.chainable.is_empty()).then(|| self.chainable.remove(c.below(self.chainable.len()))) else {
                    return self.spend(c);
                };
                let input = (OutPoint { hash: parent.hash(), index: 0 }, parent.outputs()[0].clone());
                let child = transparent_spend(upgrade, &self.key, input);
                self.submit(c, &child, 0);
                self.tf.push_instr_expect_mempool_contains(&child, 0);
                self.chainable.push(child.clone());
                self.pending.push(child);
            }
            1 => {
                let Some(first) = self.coin() else { return self.extend(c) };
                self.held.push(first.0);
                let Some(second) = self.coin() else {
                    self.held.pop();
                    return self.extend(c);
                };
                self.held.push(second.0);
                let inputs = [first.clone(), second.clone()];
                let total = (first.1.value + second.1.value).expect("two coins add up");
                let split = |fee: Amount<NonNegative>| {
                    let rest = (total - fee).expect("the coins cover the fee");
                    let third = Amount::<NonNegative>::try_from(u64::from(rest) / 3).expect("a third is an amount");
                    let last = ((rest - third).expect("less than the whole") - third).expect("less than the whole");
                    vec![Output::new(third, self.key.lock_script()), Output::new(third, self.key.lock_script()), Output::new(last, self.key.lock_script())]
                };
                let fee = fee_for(&inputs, split(Amount::zero()), &self.key, 0);
                let tx = signed_tx(upgrade, Some(&self.key), &inputs, split(fee), None, 0);
                self.submit(c, &tx, 0);
                self.tf.push_instr_expect_mempool_contains(&tx, 0);
                self.chainable.push(tx.clone());
                self.pending.push(tx);
            }
            2 => {
                let Some(coin) = self.coin() else { return self.extend(c) };
                let expiry = next_height + 1 + c.below(3) as u32;
                let pay = |fee: Amount<NonNegative>| vec![Output::new((coin.1.value - fee).expect("the coin covers the fee"), self.key.lock_script())];
                let fee = fee_for(&[coin.clone()], pay(Amount::zero()), &self.key, expiry);
                let tx = signed_tx(upgrade, Some(&self.key), &[coin.clone()], pay(fee), None, expiry);
                self.submit(c, &tx, 0);
                self.tf.push_instr_expect_mempool_contains(&tx, 0);
                self.held.push(coin.0);
                self.expiring.push((tx, expiry, coin.0));
            }
            _ => {
                let mature = self.coin();
                let lock_script = self.key.lock_script();
                let young = self
                    .scene
                    .gen
                    .utxos
                    .iter()
                    .filter(|(_, utxo)| utxo.from_coinbase && utxo.output.lock_script == lock_script)
                    .max_by_key(|(outpoint, utxo)| (utxo.height, outpoint.hash.0, outpoint.index))
                    .map(|(outpoint, utxo)| (*outpoint, utxo.output.clone()));
                let tx = match (c.below(4), mature) {
                    (0, Some(coin)) => {
                        let pay = |fee: Amount<NonNegative>| vec![Output::new((coin.1.value - fee).expect("the coin covers the fee"), self.key.lock_script())];
                        let fee = fee_for(&[coin.clone()], pay(Amount::zero()), &self.key, 0);
                        // Expired: its expiry height is the tip's, below the next block's.
                        signed_tx(upgrade, Some(&self.key), &[coin.clone()], pay(fee), None, next_height - 1)
                    }
                    (1, Some(coin)) => {
                        let thief = TestKey::new(b"crosslink fuzz wrong signer");
                        let pay = |fee: Amount<NonNegative>| vec![Output::new((coin.1.value - fee).expect("the coin covers the fee"), thief.lock_script())];
                        let fee = fee_for(&[coin.clone()], pay(Amount::zero()), &thief, 0);
                        signed_tx(upgrade, Some(&thief), &[coin.clone()], pay(fee), None, 0)
                    }
                    (2, Some(coin)) => {
                        let more = (coin.1.value + Amount::<NonNegative>::try_from(1).expect("one zat")).expect("a coin and a zat");
                        signed_tx(upgrade, Some(&self.key), &[coin], vec![Output::new(more, self.key.lock_script())], None, 0)
                    }
                    _ => {
                        let Some(coin) = young else { return self.extend(c) };
                        let pay = |fee: Amount<NonNegative>| vec![Output::new((coin.1.value - fee).expect("the coin covers the fee"), self.key.lock_script())];
                        let fee = fee_for(&[coin.clone()], pay(Amount::zero()), &self.key, 0);
                        signed_tx(upgrade, Some(&self.key), &[coin.clone()], pay(fee), None, 0)
                    }
                };
                self.submit(c, &tx, SHOULD_FAIL);
                self.tf.push_instr_expect_mempool_absent(&tx, 0);
                if c.below(2) == 0 {
                    let refused = cited_block(&mut self.scene.gen.clone(), &self.scene.miner.clone(), &[tx], &self.cite);
                    self.tf.push_instr_load_pow(&refused, SHOULD_FAIL);
                    self.tf.push_instr_expect_pow_tip(&self.scene.gen.tip.hash(), 0);
                }
            }
        }
    }

    /// Expiring transactions whose expiry height the tip has passed: the mempool must have dropped
    /// them, and their coins are free again.
    fn expire(&mut self) {
        let tip = self.tip_height();
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.expiring).into_iter().partition(|(_, expiry, _)| tip > *expiry);
        self.expiring = kept;
        for (tx, _, coin) in gone {
            self.tf.push_instr_expect_mempool_absent(&tx, 0);
            self.held.retain(|held| *held != coin);
        }
    }

    fn votes(&mut self, bits: u64, id: &[u8; 32]) {
        for k in self.scene.finalizers {
            self.tf.push_instr_bft_recv_vote(k, bits, self.height, self.round, id, 0);
        }
    }

    fn tick(&mut self) {
        self.tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        self.round_ticks += 1;
    }

    /// The most ticks the current round may have seen before its proposal arrives: the propose
    /// timeout less two ticks of margin. A proposal any later finds the node already prevoting
    /// nil, and the synthetic finalizers are not a quorum without it.
    fn proposal_window_ticks(&self) -> u32 {
        (bft_timeout_millis(BFT_PROPOSE_TIMEOUT_MILLIS, self.round) / BFT_TICK_MILLIS) as u32 - 2
    }

    /// Ticks until the engine leaves the current round, every synthetic finalizer having
    /// precommitted in it, and moves the writer to the next round. Tenderlink enters the next round when
    /// its precommit timeout runs out, which starts once it holds a quorum of precommits; the
    /// node's own precommit can be part of that quorum, and comes after its prevote timeout at
    /// worst, which starts once it holds a quorum of prevotes, its own possibly after the timeout
    /// that waits for a proposal once a quorum has prevoted. (Votes of a later round, one to a
    /// packet as the synthetic finalizers send them, never pull tenderlink into that round: it jumps on
    /// a third of the stake within one packet.) The ticks beyond the shortest wait are counted
    /// against the next round, as `round_ticks`.
    fn wait_out_round(&mut self, node_precommitted: bool) {
        let precommit = bft_timeout_millis(BFT_PRECOMMIT_TIMEOUT_MILLIS, self.round).div_ceil(BFT_TICK_MILLIS);
        let node_votes = if node_precommitted { 0 } else { 2 * bft_timeout_millis(BFT_PREVOTE_TIMEOUT_MILLIS, self.round) };
        let longest = (node_votes + bft_timeout_millis(BFT_PRECOMMIT_TIMEOUT_MILLIS, self.round)).div_ceil(BFT_TICK_MILLIS) + 1;
        for _ in 0..longest {
            self.tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        }
        self.round += 1;
        self.round_ticks = (longest - precommit) as u32;
        self.tf.push_instr_expect_bft_step(self.height, self.round, None, 0);
    }

    /// The snapshot of the proposal the node makes at the start of its round, as `propose` makes
    /// it: the tip less sigma, at most 40 above the parent's, and none unless it improves on the
    /// parent's. Only round 0, which the engine enters as the height before is decided: a later
    /// round is entered on its own messages, or on timeouts the writer does not model, and the
    /// node's round has no message before its proposal.
    fn node_proposal_snapshot(&self) -> Option<u32> {
        if self.round != 0 {
            return None;
        }
        let sigma = BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma as u32;
        let candidate = self.round_start_tip.checked_sub(sigma)?;
        (candidate > self.snapshot).then(|| candidate.min(self.snapshot + 40))
    }

    /// Decides the engine's height on the node's own proposal: it made it when the round began,
    /// and the synthetic finalizers prevote and precommit it, in any order, by what the node sent
    /// (TF_BFT_FOR_NODE_PROPOSAL). From then on the writer knows the decided block's snapshot but
    /// not its certificate.
    fn decide_node_proposal(&mut self, c: &mut Choices, snapshot: u32) {
        self.tick();
        self.tf.push_instr_expect_bft_sent(2, self.height, self.round, None, 0);
        let finalizers = self.scene.finalizers;
        let mut cast: Vec<(u16, u64)> = finalizers.iter().flat_map(|&k| [(k, 0), (k, TF_BFT_PRECOMMIT)]).collect();
        let mut ticks = 0;
        let mut precommitted = false;
        while !cast.is_empty() {
            let (k, bits) = cast.remove(c.below(cast.len()));
            self.tf.push_instr_bft_recv_vote(k, bits | TF_BFT_FOR_NODE_PROPOSAL, self.height, self.round, &[0; 32], 0);
            precommitted |= bits & TF_BFT_PRECOMMIT != 0;
            if !precommitted && ticks < 4 && c.unusual(48) {
                ticks += 1;
                self.tick();
            }
        }
        self.decision_ticks(0);
        self.snapshot = snapshot;
        self.parent_known = false;
        self.height += 1;
        self.round = 0;
        self.round_start_tip = self.tip_height();
        self.tf.push_instr_expect_bft_step(self.height, 0, None, 0);
        self.tf.push_instr_expect_pos_chain_length(self.height as usize, 0);
    }

    /// Gives up the current round: every synthetic finalizer prevotes and precommits nil, and the
    /// writer waits out the round's timeouts (`wait_out_round`). How long those take depends on
    /// whether the node had anything to propose, which the writer does not model, so it waits for
    /// the longest.
    fn nil_round(&mut self) {
        self.tick();
        self.votes(TF_BFT_NIL, &[0; 32]);
        self.votes(TF_BFT_PRECOMMIT | TF_BFT_NIL, &[0; 32]);
        self.wait_out_round(false);
        self.round_start_tip = self.tip_height();
    }

    /// Decides the engine's height on a proposal from the round's synthetic proposer. Its
    /// messages (the proposal, three prevotes, three precommits, some sent twice, some
    /// prevotes under the wrong namespace too) arrive in a random order with up to five ticks
    /// between them, none before the proposal once its window is spent: a proposal and a quorum
    /// of precommits decide whatever the order.
    fn decide(&mut self, c: &mut Choices) {
        let sigma = BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma as u32;
        while self.tip_height() < self.snapshot + 1 + sigma {
            self.extend(c);
        }
        while self.proposer() == TF_BFT_THE_NODE {
            self.tf.push_instr_expect_bft_proposer(TF_BFT_THE_NODE, self.height, self.round, 0);
            if let Some(snapshot) = self.node_proposal_snapshot() {
                if c.below(2) == 0 {
                    return self.decide_node_proposal(c, snapshot);
                }
            }
            self.nil_round();
        }
        let proposer = u16::try_from(self.proposer()).expect("a synthetic finalizer proposes");
        self.tf.push_instr_expect_bft_proposer(proposer.into(), self.height, self.round, 0);
        let node_needed = self.node_needed_for_quorum();
        // Half the time as recent as allowed, so the next roster takes in the latest bonds and
        // rewards; a snapshot drawn evenly from the whole range mostly falls before any of them.
        let top = self.tip_height() - sigma;
        let snapshot = if c.below(2) == 0 { top } else { self.snapshot + 1 + c.below((top - self.snapshot) as usize) as u32 };
        let block = bft_proposal(&BFT_ROUNDS_PARAMETERS, self.height as u32, self.parent.clone(), 0, &self.scene.tail_above(snapshot));
        let value = bft_proposal_value(&block);
        let id = bft_value_id(&value);
        if self.parent_known && c.below(4) == 0 {
            return self.lock_then_decide(c, proposer, block, value, id, snapshot, top);
        }

        enum Message {
            Proposal,
            Vote(u16, u64),
            /// A vote for another value: an equivocation.
            Other(u16, u64, [u8; 32]),
        }
        // On the node's tip the value is known only once the harness has sent it, so the votes
        // name it by delivery and come after it.
        let (proposal_flags, vote_bits) = if self.parent_known { (0, 0) } else { (TF_BFT_ON_NODE_TIP, TF_BFT_FOR_DELIVERED_PROPOSAL) };
        if !self.parent_known {
            self.tf.push_instr_bft_recv_proposal(proposer, self.height, self.round, -1, 0, &value, proposal_flags);
        }
        let mut messages = if self.parent_known { vec![Message::Proposal] } else { Vec::new() };
        let mut proposed = !self.parent_known;
        for k in self.scene.finalizers {
            messages.push(Message::Vote(k, 0));
            messages.push(Message::Vote(k, TF_BFT_PRECOMMIT));
            if c.unusual(48) {
                messages.push(Message::Vote(k, if c.below(2) == 0 { TF_BFT_PRECOMMIT } else { 0 }));
            }
            if c.unusual(32) {
                messages.push(Message::Vote(k, TF_BFT_WRONG_NAMESPACE));
            }
        }
        // A finalizer the quorum does not need also signs a value nobody proposed (its prevote, its
        // precommit or both), or votes nil instead, splitting the vote. The height is decided as
        // before, provided the value has its quorum of a step before the dissent of that step
        // arrives: a dissenting vote can bring a step to two thirds of anything first, which
        // starts that step's timeout, and once it runs out the node votes nil, as it must. So each
        // step's dissent joins the messages only after the proposal and every other vote of that
        // step, and a tick later, when the node has acted on them.
        let mut dissent: [Vec<Message>; 2] = [Vec::new(), Vec::new()];
        if c.unusual(48) {
            if let Some(k) = self.equivocator(c) {
                let mut other = id;
                other[0] ^= 0xff;
                match c.below(4) {
                    0 => dissent[0].push(Message::Other(k, 0, other)),
                    1 => dissent[1].push(Message::Other(k, TF_BFT_PRECOMMIT, other)),
                    2 => {
                        dissent[0].push(Message::Other(k, 0, other));
                        dissent[1].push(Message::Other(k, TF_BFT_PRECOMMIT, other));
                    }
                    _ => {
                        messages.retain(|m| !matches!(m, Message::Vote(j, _) if *j == k));
                        dissent[0].push(Message::Vote(k, TF_BFT_NIL));
                        dissent[1].push(Message::Vote(k, TF_BFT_PRECOMMIT | TF_BFT_NIL));
                    }
                }
            }
        }
        let step_delivered = |messages: &[Message], proposed: bool, step: usize| {
            proposed
                && !messages.iter().any(|m| match m {
                    Message::Vote(_, bits) => (bits & TF_BFT_PRECOMMIT != 0) == (step == 1) && bits & TF_BFT_WRONG_NAMESPACE == 0,
                    _ => false,
                })
        };
        let mut ticks = 0;
        let room = |f: &EngineFuzz, proposed: bool| proposed || f.round_ticks + 1 < f.proposal_window_ticks();
        if room(self, proposed) {
            ticks += 1;
            self.tick();
        }
        // Ticks since the first precommit for the value was delivered, which may already decide.
        let mut after_precommit: Option<u32> = None;
        while !messages.is_empty() {
            match messages.remove(c.below(messages.len())) {
                Message::Proposal => {
                    proposed = true;
                    self.tf.push_instr_bft_recv_proposal(proposer, self.height, self.round, -1, 0, &value, 0)
                }
                Message::Vote(k, bits) => {
                    self.tf.push_instr_bft_recv_vote(k, bits | vote_bits, self.height, self.round, &id, 0);
                    if bits & TF_BFT_PRECOMMIT != 0 && bits & TF_BFT_WRONG_NAMESPACE == 0 {
                        after_precommit.get_or_insert(0);
                    }
                }
                Message::Other(k, bits, other) => self.tf.push_instr_bft_recv_vote(k, bits, self.height, self.round, &other, 0),
            }
            if after_precommit.is_none() && ticks < 6 && room(self, proposed) && c.unusual(48) {
                ticks += 1;
                self.tick();
            }
            for step in 0..2 {
                if !dissent[step].is_empty() && step_delivered(&messages, proposed, step) {
                    self.tick();
                    if let Some(after) = after_precommit.as_mut() {
                        *after += 1;
                    }
                    messages.append(&mut dissent[step]);
                }
            }
        }
        self.decision_ticks(after_precommit.unwrap_or(0));
        // Without the node's stake there is no quorum, so the decision shows it prevoted and
        // precommitted the proposal.
        if node_needed && self.parent_known {
            self.tf.push_instr_expect_bft_sent(0, self.height, self.round, Some(&id), 0);
            self.tf.push_instr_expect_bft_sent(1, self.height, self.round, Some(&id), 0);
        }

        self.decided(&block, snapshot);
    }

    /// The engine's height decided `block`, at the current round, finalizing `snapshot`: the
    /// engine moves to the next height, which the writer follows.
    fn decided(&mut self, block: &TFC, snapshot: u32) {
        // The staking actions and rewards of the chain can reorder the scene's roster.
        let members = self.stakes_at(self.snapshot);
        let roster = bft_roster(&members, self.scene.active_roster_max_n);
        let seeds: Vec<String> = self.scene.finalizers.iter().map(|&k| synthetic_finalizer_seed(k.into())).collect();
        let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
        self.parent = signed_fat_pointer(block, self.height, self.round, &roster, &seeds, &VoteNamespace::NIL);
        self.snapshot = snapshot;
        // A decision is cited only while the writer can name it.
        if self.parent_known {
            self.citable = Some((self.parent.clone(), snapshot));
            self.decisions.push((block.clone(), self.height, self.round, roster));
        }
        self.height += 1;
        self.round = 0;
        self.round_start_tip = self.tip_height();
        self.tf.push_instr_expect_bft_step(self.height, 0, None, 0);
        self.tf.push_instr_expect_pos_chain_length(self.height as usize, 0);
    }

    /// The node restarts, by exiting or aborting, just after a decision, with the engine in round
    /// 0 of the next height. It comes back with its decided chain, and with the signing records of
    /// the heights it voted in, so tenderlink is not held back, and enters the height again from
    /// round 0, its timers starting now. Its mempool is empty.
    fn restart(&mut self, c: &mut Choices) {
        self.tf.push_instr_restart(c.below(2) == 0);
        self.pending.clear();
        self.chainable.clear();
        self.expiring.clear();
        self.held.clear();
        self.held_notes.clear();
        self.tf.push_instr_expect_bft_restores(1, Some(false), 0);
        self.tf.push_instr_expect_pos_chain_length(self.height as usize, 0);
        self.round_ticks = 0;
        self.round_start_tip = self.tip_height();
        self.tick();
        self.tf.push_instr_expect_bft_step(self.height, 0, None, 0);
    }

    /// Three ticks: what the node does with messages it was just sent. The engine applies its
    /// rules on a tick, and what one rule does there satisfies another only on the next: entering
    /// a round its messages pulled it into, then prevoting, then precommitting on the prevotes its
    /// own completed. Three ticks (750 ms) stay inside a later round's prevote timeout, and in round
    /// 0, whose timeout is two ticks, the precommit comes a tick after the quorum, before it.
    fn settle_ticks(&mut self) {
        self.tick();
        self.tick();
        self.tick();
    }

    /// The ticks that see a decision out, once the last vote is in, given `after_precommit`: the ticks
    /// already pushed since the first precommit for the value. The engine applies its rules on a
    /// tick, and what one rule does satisfies another only on the next: the node's prevote once its
    /// validation of the proposal is back, its precommit on the prevote quorum, the decision on the
    /// precommit quorum, then taking the decided tip the node published (the harness settles the
    /// node before each tick) and entering the next height. Four ticks after the first precommit see
    /// it out; as few as two can, which leaves the rest counting against the next height's first
    /// round, as `round_ticks`. No random tick falls after the first precommit, so none lands, unseen,
    /// after the decision: under the published-tip model the engine enters the next height as soon
    /// as it has decided, and a tick the writer took for this height's would run out the next one's
    /// proposal timeout instead.
    fn decision_ticks(&mut self, after_precommit: u32) {
        const DECIDED_WITHIN: u32 = 4;
        const DECIDED_AFTER_AT_LEAST: u32 = 2;
        for _ in after_precommit..DECIDED_WITHIN {
            self.tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        }
        self.round_ticks = after_precommit.max(DECIDED_WITHIN) - DECIDED_AFTER_AT_LEAST;
    }

    /// Locks the node on a value and decides it in a later round, through the valid-round rules.
    /// In the current round the synthetic proposer's value gets a quorum of prevotes, so the node
    /// locks it and precommits it, but the synthetic finalizers precommit nil. Each later round is
    /// entered when the one before times out. When the node proposes one, it must re-propose the
    /// locked value. A synthetic proposer sometimes first offers another valid value, which the
    /// locked node must prevote nil, and then re-proposes the locked one with the round it got its
    /// prevotes in as its valid round, which the node must prevote. The locked value is decided.
    fn lock_then_decide(&mut self, c: &mut Choices, proposer: u16, block: TFC, value: Vec<u8>, id: [u8; 32], snapshot: u32, top: u32) {
        let locked_round = self.round;
        if self.round_ticks + 1 < self.proposal_window_ticks() {
            self.tick();
        }
        self.tf.push_instr_bft_recv_proposal(proposer, self.height, self.round, -1, 0, &value, 0);
        self.votes(0, &id);
        self.settle_ticks();
        self.tf.push_instr_expect_bft_sent(1, self.height, self.round, Some(&id), 0);
        self.votes(TF_BFT_PRECOMMIT | TF_BFT_NIL, &[0; 32]);

        let mut offered_other = false;
        loop {
            // The node has precommitted the locked value, or nil, in the round given up.
            self.wait_out_round(true);
            let proposer = self.proposer();
            self.tf.push_instr_expect_bft_proposer(proposer, self.height, self.round, 0);
            if proposer == TF_BFT_THE_NODE {
                // In the round the node proposes its valid value, the locked one.
                self.votes(0, &id);
                self.settle_ticks();
                self.tf.push_instr_expect_bft_sent(2, self.height, self.round, Some(&id), 0);
                self.votes(TF_BFT_PRECOMMIT, &id);
                break;
            }
            let proposer = u16::try_from(proposer).expect("a synthetic finalizer proposes");
            // Another valid value: the same parent, a different snapshot.
            let other_snapshot = if snapshot < top { snapshot + 1 } else { snapshot.saturating_sub(1).max(self.snapshot + 1) };
            if !offered_other && other_snapshot != snapshot && c.below(2) == 0 {
                offered_other = true;
                let other = bft_proposal(&BFT_ROUNDS_PARAMETERS, self.height as u32, self.parent.clone(), 0, &self.scene.tail_above(other_snapshot));
                self.tf.push_instr_bft_recv_proposal(proposer, self.height, self.round, -1, 0, &bft_proposal_value(&other), 0);
                self.votes(TF_BFT_NIL, &[0; 32]);
                self.settle_ticks();
                self.tf.push_instr_expect_bft_sent(0, self.height, self.round, None, 0);
                self.votes(TF_BFT_PRECOMMIT | TF_BFT_NIL, &[0; 32]);
                continue;
            }
            self.tf.push_instr_bft_recv_proposal(proposer, self.height, self.round, i64::from(locked_round), 0, &value, 0);
            self.votes(0, &id);
            self.settle_ticks();
            self.tf.push_instr_expect_bft_sent(0, self.height, self.round, Some(&id), 0);
            self.votes(TF_BFT_PRECOMMIT, &id);
            break;
        }
        self.decision_ticks(0);
        self.decided(&block, snapshot);
    }
}

/// Blocks every engine input generated in this process offered that name their parent's TFC with
/// other bytes.
static ENGINE_RECITED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn generate_engine(c: &mut Choices) -> Vec<u8> {
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let node_proposes_round_0 = c.below(2) == 0;
    let scene = bft_rounds_scene(&mut tf, &[node_proposes_round_0]);
    let roster_height = BFT_ROUNDS_PARAMETERS.bootstrap.roster_height().expect("the BFT rounds scenes bootstrap from the chain");
    let parent = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    // The scene loads only best-chain blocks, so they are the chain from genesis + 1 on.
    let bytes = tf.write_to_bytes();
    let mut main: Vec<Option<Arc<Block>>> = vec![None];
    for instr in &TF::read_from_bytes(&bytes).expect("the scene reads back").instrs {
        if instr.kind == TFInstr::LOAD_POW {
            let block = Block::zcash_deserialize_with_signatures(instr.data_slice(&bytes)).expect("the scene's blocks parse");
            assert_eq!(block.coinbase_height().map(|h| h.0 as usize), Some(main.len()), "the scene loads one chain in order");
            main.push(Some(Arc::new(block)));
        }
    }
    let replay = zebra_state::StakingReplay::new(scene.gen.network.genesis_hash().0, &Default::default(), BFT_ROUNDS_PARAMETERS.staking.slash_analysis_window());
    let mut f = EngineFuzz {
        tf, scene, gens: Vec::new(), height: 1, round: 0, parent, snapshot: roster_height, next_fresh_peer: FRESH_PEERS_FROM, sides: 0,
        main, replay, replayed_to: 0, round_ticks: 0, chainable: Vec::new(), expiring: Vec::new(),
        key: TestKey::new(b"crosslink test miner"), pending: Vec::new(), held: Vec::new(), held_notes: Vec::new(), bonds_made: 0,
        cite: FatPointerToTFC::null(), cite_snapshot: 0, gen_cites: Vec::new(), citable: None, decisions: Vec::new(), recited: 0, fin: None,
        side_blocks: Vec::new(), next_stranger: STRANGERS_FROM, parent_known: true, round_start_tip: 0,
    };
    f.round_start_tip = f.tip_height();
    // BFT starts at the finality height the scene loaded up to.
    f.tick();
    for _ in 0..2 + c.below(10) {
        match c.below(15) {
            0..=2 => {
                for _ in 0..1 + c.below(3) {
                    f.extend(c);
                }
            }
            3 => f.side_branch(c),
            4 => f.spend(c),
            5 => f.double_spend(c),
            6 => f.mine_pending(c),
            7 => f.bond(c),
            8 => f.garbage_packet(c),
            9 => f.fancy_tx(c),
            10 => f.recite(c),
            _ => {
                let height = f.height;
                f.decide(c);
                // Some restart just after a decision, the node having voted in it.
                if f.height > height && c.unusual(16) {
                    f.restart(c);
                }
            }
        }
    }
    // Citations come late in an input, so half the inputs with a decision end on a recital.
    if f.recited == 0 && !f.decisions.is_empty() && c.below(2) == 0 {
        if f.cite == FatPointerToTFC::null() {
            f.extend(c);
        }
        f.recite(c);
    }
    eprintln!("engine input: {} block(s) naming their parent's TFC with other bytes", f.recited);
    ENGINE_RECITED.fetch_add(f.recited, std::sync::atomic::Ordering::Relaxed);
    f.tf.push_instr_expect_node_alive(0);
    f.tf.push_instr_expect_staking_replay_matches(0);
    f.expect_staking_totals();
    f.tf.write_to_bytes()
}

/// Every life of a restarting scene runs the input its driver ran. Here each life builds the
/// scene mined to its own address, so a life that ran the input it built would expect a tip the
/// life before it never made.
#[test]
fn crosslink_fuzz_every_life_runs_the_drivers_input() {
    set_test_name(function_name!());
    let mut c = Choices::from_seed(0, 4096);
    let mut g = FuzzGen::new(&HARNESS_PARAMETERS);
    if let Some(dir) = zebrad::crosslink::test_format::test_life_dir() {
        // u32 to u8: a life counts at most the one restart below.
        let life = zebrad::crosslink::test_format::read_life_carry(&dir).restarts as u8;
        g.miner = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([0x40 | life; 20]));
    }
    for _ in 0..2 {
        move_extend(&mut g, &mut c);
    }
    g.tf.push_instr_restart(false);
    g.expect_tip();
    move_extend(&mut g, &mut c);
    test_bytes(g.tf.write_to_bytes());
}

/// One engine input, drawn from the seed like the directed scenarios: whatever order a round's
/// messages arrive in, a proposal and a quorum of precommits decide the height.
#[test]
fn crosslink_fuzz_directed_the_engine_decides_each_height_whatever_order_its_messages_arrive_in() {
    set_test_name(function_name!());
    test_bytes(generate_engine(&mut directed_choices()));
}

/// Why a block naming its parent's TFC by `pointer` is refused, where its parent has `parents` and
/// the two differ: a signature that differs alone is found bad only when it is checked.
fn refusal_of_a_recited_pointer(parents: &FatPointerToTFC, pointer: &FatPointerToTFC) -> &'static str {
    if pointer.vote_and_signers() == parents.vote_and_signers() { "signatures: " } else { "InvalidPointerHistory" }
}

/// The node took bft1 with SUPPLIED_FINALIZER's certificate at one round, and a PoW block cites
/// bft1 with that finalizer's certificate at a later round, which the node does not hold. A child
/// naming bft1 with any other bytes is refused: the node's own certificate, a later round
/// again, or a signature with a bit flipped. A child with the parent's bytes is taken, and so is
/// the block the node mines from its own template, which must copy them. The draw picks the
/// rounds, the children and their order.
#[test]
fn crosslink_fuzz_directed_a_child_naming_its_parents_tfc_carries_its_parents_pointer_bytes() {
    set_test_name(function_name!());
    let mut c = directed_choices();
    let (mut tf, network) = fat_pointer_binding_node();
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];
    for _ in 1..6 {
        pow.push(gen.next_block(&miner));
        tf.push_instr_load_pow(pow.last().unwrap(), 0);
    }
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    push_decided_pos(&mut tf, &next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0), 0);
    let node_round = c.below(4) as u32;
    let bft1 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], node_round);
    push_decided_pos(&mut tf, &bft1, 0);

    let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
    let at_round = |round: u32| signed_fat_pointer(&bft1.0.block, 1, round, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], &VoteNamespace::NIL);
    let parent_round = node_round + 1 + c.below(3) as u32;
    let parents = at_round(parent_round);
    assert_ne!(parents, bft1.0.fat_ptr);
    gen.next_block(&miner);
    let mut tip = point_tip_at_bft(&mut gen, &parents);
    tf.push_instr_load_pow(&tip, 0);
    tf.push_instr_expect_pow_tip(&tip.hash(), 0);

    let mut sides = 0u8;
    for _ in 0..2 + c.below(4) {
        if c.below(3) == 0 {
            gen.next_block(&miner);
            tip = point_tip_at_bft(&mut gen, &parents);
            tf.push_instr_load_pow(&tip, 0);
            tf.push_instr_expect_pow_tip(&tip.hash(), 0);
            continue;
        }
        let pointer = match c.below(3) {
            0 => bft1.0.fat_ptr.clone(),
            1 => at_round(parent_round + 1 + c.below(3) as u32),
            _ => {
                let mut signatures = parents.certificate.signatures().to_vec();
                let body = signatures[0].body_mut();
                let at = c.below(body.len());
                body[at] ^= 1 << c.below(8);
                let certificate = Certificate::from_parts(*parents.certificate.signer_bitmap(), signatures).expect("the same bitmap and count");
                FatPointerToTFC { certificate, ..parents.clone() }
            }
        };
        assert_eq!(pointer.points_at_block_hash(), parents.points_at_block_hash());
        assert_ne!(pointer, parents);
        sides += 1;
        let side_miner = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([sides | 0x80; 20]));
        let mut side = gen.clone();
        side.next_block(&side_miner);
        let refused = point_tip_at_bft(&mut side, &pointer);
        tf.push_instr_load_pow(&refused, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(refusal_of_a_recited_pointer(&parents, &pointer), 0);
        tf.push_instr_expect_pow_tip(&tip.hash(), 0);
    }

    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_node_alive(0);
    test_bytes(tf.write_to_bytes());
}

/// The engine generator offers blocks that name their parent's TFC with other bytes, which the
/// node must refuse: counted over engine inputs from fresh seeds, written but not run.
#[test]
fn crosslink_fuzz_engine_inputs_offer_children_naming_the_parents_tfc_with_other_bytes() {
    use std::hash::{BuildHasher, Hasher};

    let seed: u64 = match std::env::var("CROSSLINK_FUZZ_SEED") {
        Ok(seed) => seed.parse().expect("CROSSLINK_FUZZ_SEED is a number"),
        Err(_) => std::collections::hash_map::RandomState::new().build_hasher().finish(),
    };
    eprintln!("fuzz seed {seed}");
    let inputs = 48;
    for i in 0..inputs {
        generate_engine(&mut Choices::from_seed(seed.wrapping_add(i), 4096));
    }
    let recited = ENGINE_RECITED.load(std::sync::atomic::Ordering::Relaxed);
    eprintln!("{recited} block(s) naming their parent's TFC with other bytes over {inputs} engine inputs");
    assert!(recited > 0, "seed {seed}: no engine input offered a block naming its parent's TFC with other bytes");
}
// ---- End of BFT through the engine ----

type Move = fn(&mut FuzzGen, &mut Choices);

/// The moves, most ordinary first: choice 0 picks extend.
const MOVES: &[Move] = &[move_extend, move_fork, move_invalid_block, move_mangled_block, move_spend, move_mine_pending, move_double_spend, move_staking, move_replay, move_redelegate_twice, move_malicious_peer];

/// The test file for `c`. Each input enables a subset of the moves, so rare combinations are not
/// drowned out by common ones. Some inputs are BFT chains instead (`generate_bft`), and some run
/// the node's BFT engine (`generate_engine`).
pub(crate) fn generate(c: &mut Choices) -> Vec<u8> {
    if c.unusual(48) {
        return generate_bft(c);
    }
    if c.unusual(64) {
        return generate_engine(c);
    }
    // The short staking calendar, so bonds can unbond and withdraw within one input.
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking: short_staking(&HARNESS_PARAMETERS), ..HARNESS_PARAMETERS };
    let mut g = FuzzGen::new(&params);
    let enabled: Vec<Move> = MOVES.iter().enumerate().filter(|(i, _)| *i == 0 || !c.unusual(64)).map(|(_, m)| *m).collect();
    let moves_n = 4 + c.below(28);
    // A quarter of the inputs replay an action after it is finalized.
    let finalize_at = c.unusual(64).then(|| c.below(moves_n));
    // A quarter make a bond's first spend early, before other moves use the input up.
    let first_spend_at = c.unusual(64).then(|| c.below(moves_n.min(4)));
    // An eighth restart the node once: a restarting input takes about twice as long.
    let restart_at = c.unusual(32).then(|| c.below(moves_n));
    for k in 0..moves_n {
        if first_spend_at == Some(k) {
            move_first_spend(&mut g, c);
        }
        if finalize_at == Some(k) {
            move_finalize(&mut g, c);
        }
        if restart_at == Some(k) {
            move_restart(&mut g, c);
        }
        let m = enabled[c.below(enabled.len())];
        m(&mut g, c);
    }
    g.tf.push_instr_expect_node_alive(0);
    g.tf.push_instr_expect_staking_replay_matches(0);
    add_timing(&mut g.tf, c);
    g.tf.write_to_bytes()
}

/// Timing the input picks, where the harness otherwise holds the node's clock and the mempool's
/// view to the node's progress: before some deliveries a CLOCK_STEP_DURING, so a timer of the
/// node's runs out while the delivery is at work, and before some block loads a MEMPOOL_LAG, so
/// the mempool sees several blocks at once and resets. The steps stay well below the mempool's
/// verification timeout (17 s), so the outcomes the moves expect hold however a step falls.
fn add_timing(tf: &mut TF, c: &mut Choices) {
    for instr in std::mem::take(&mut tf.instrs) {
        if matches!(instr.kind, TFInstr::LOAD_POW | TFInstr::SUBMIT_TX | TFInstr::RECV_STP_PACKET) && c.unusual(16) {
            let millis = [250, 1000, 3000][c.below(3)];
            tf.push_instr_clock_step_during(millis, c.below(4) as u64);
        }
        if instr.kind == TFInstr::LOAD_POW && c.unusual(12) {
            tf.push_instr_mempool_lag(1 + c.below(3) as u64);
        }
        tf.instrs.push(instr);
    }
}

fn fuzz_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("crosslink-fuzz");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

// # Coverage
//
// Built with SanitizerCoverage's inline 8-bit edge counters (the RUSTFLAGS are in
// `crosslink_fuzz`'s doc), every instrumented module registers its counters at startup through
// the hook below, and a child run given CROSSLINK_FUZZ_COVERAGE writes
// the indices of the edges it hit there when it exits. Without the instrumentation nothing calls
// the hook and no edges are written.

/// Each instrumented module's counters, in the order the modules registered them, which is fixed
/// for a binary, so an edge's index means the same in every run of it.
static COVERAGE_COUNTERS: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

/// Called by every SanitizerCoverage-instrumented module before `main`, with its counters. On
/// macOS each module passes the whole image's counter section, so a range is kept once.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn __sanitizer_cov_8bit_counters_init(start: *mut u8, stop: *mut u8) {
    if let Ok(mut counters) = COVERAGE_COUNTERS.lock() {
        let range = (start as usize, stop as usize);
        if !counters.contains(&range) {
            counters.push(range);
        }
    }
}

/// The indices of every edge hit so far, ascending.
#[allow(unsafe_code)]
fn coverage_edges() -> Vec<u32> {
    let counters = COVERAGE_COUNTERS.lock().unwrap();
    let mut edges = Vec::new();
    let mut base = 0u32;
    for &(start, stop) in counters.iter() {
        // SAFETY: each range is a module's counter array, live for the whole process, which
        // other threads only ever increment.
        let module = unsafe { std::slice::from_raw_parts(start as *const u8, stop - start) };
        edges.extend(module.iter().enumerate().filter(|(_, &hits)| hits != 0).map(|(i, _)| base + i as u32));
        base += module.len() as u32;
    }
    edges
}

extern "C" fn write_coverage_at_exit() {
    write_coverage();
}

/// Writes the edges this process hit to CROSSLINK_FUZZ_COVERAGE: at exit, or just before a life
/// ends at a RESTART by aborting, which runs no exit handler.
fn write_coverage() {
    if let Ok(path) = std::env::var("CROSSLINK_FUZZ_COVERAGE") {
        let mut edges = coverage_edges();
        edges.extend(zebrad::crosslink::test_format::fuzz_state_features());
        // A restarting input's driver wrote its lives' edges there before it exits.
        edges.extend(read_coverage(std::path::Path::new(&path)));
        edges.sort_unstable();
        edges.dedup();
        let bytes: Vec<u8> = edges.iter().flat_map(|edge| edge.to_le_bytes()).collect();
        let _ = std::fs::write(path, bytes);
    }
}

/// The edges a child run wrote to `path`, empty when it wrote none.
fn read_coverage(path: &std::path::Path) -> Vec<u32> {
    std::fs::read(path)
        .map(|bytes| bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
        .unwrap_or_default()
}

/// One input: CROSSLINK_FUZZ_FILE, the input generated from the choice bytes in
/// CROSSLINK_FUZZ_CHOICES, or the input for CROSSLINK_FUZZ_SEED. Writes the file it ran to the
/// fuzz directory first, so a crash still leaves it behind. With CROSSLINK_FUZZ_COVERAGE, writes
/// the edges it hit there at exit (see # Coverage).
#[test]
#[ignore]
#[allow(unsafe_code)]
fn crosslink_fuzz_one() {
    set_test_name(function_name!());
    if std::env::var("CROSSLINK_FUZZ_RACE").is_ok_and(|v| v == "1") {
        zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap().race = true;
    }
    if std::env::var("CROSSLINK_FUZZ_COVERAGE").is_ok() {
        extern "C" {
            fn atexit(callback: extern "C" fn()) -> i32;
        }
        // SAFETY: registers a plain function with no captured state.
        unsafe { atexit(write_coverage_at_exit) };
        *zebrad::crosslink::test_format::TEST_BEFORE_ABORT.lock().unwrap() = Some(write_coverage);
    }
    let bytes = match (std::env::var("CROSSLINK_FUZZ_FILE"), std::env::var("CROSSLINK_FUZZ_SEED")) {
        (Ok(path), _) => std::fs::read(&path).expect("CROSSLINK_FUZZ_FILE reads"),
        _ if std::env::var("CROSSLINK_FUZZ_CHOICES").is_ok() => {
            let path = std::env::var("CROSSLINK_FUZZ_CHOICES").expect("checked just above");
            let choices = std::fs::read(&path).expect("CROSSLINK_FUZZ_CHOICES reads");
            let bytes = generate(&mut Choices { bytes: choices, o: 0 });
            std::fs::write(PathBuf::from(&path).with_extension("zeccltf"), &bytes).expect("fuzz input writes");
            bytes
        }
        (_, Ok(seed)) => {
            let seed: u64 = seed.parse().expect("CROSSLINK_FUZZ_SEED is a number");
            eprintln!("fuzz seed {seed}");
            let bytes = generate(&mut Choices::from_seed(seed, 4096));
            std::fs::write(fuzz_dir().join(format!("seed-{seed}.zeccltf")), &bytes).expect("fuzz input writes");
            bytes
        }
        _ => panic!("set CROSSLINK_FUZZ_SEED or CROSSLINK_FUZZ_FILE"),
    };
    test_bytes(bytes);
}

/// How one child run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    Pass,
    /// What failed, with numbers and hashes removed, so the same failure after minimizing (which
    /// renumbers instructions) still compares equal.
    Fail(String),
    Hang,
}

/// Seconds a child may run before it is a hang. Every harness wait is bounded at 30 s, so a run
/// far past its longest normal time is not still working.
const CHILD_LIMIT_SECS: u64 = 600;

/// The longest a new guided input's passes may take, together, for it to join the corpus.
const GUIDED_KEEP_SECS: f64 = 10.0;

fn run_child(envs: &[(&str, String)], log: &std::path::Path) -> Verdict {
    let exe = std::env::current_exe().expect("the test binary path");
    let log_file = std::fs::File::create(log).expect("child log creates");
    // A restarting input's lives run here; its driver deletes it, but not if it is killed.
    let lives = log.with_extension("lives");
    let mut child = std::process::Command::new(exe)
        .args(["fuzz::crosslink_fuzz_one", "--exact", "--ignored", "--nocapture"])
        .envs(envs.iter().map(|(name, value)| (*name, value.as_str())))
        .env(super::TEST_LIVES_DIR_ENV, &lives)
        .stdout(log_file.try_clone().expect("log handle clones"))
        .stderr(log_file)
        .spawn()
        .expect("child starts");
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("child status") {
            let _ = std::fs::remove_dir_all(&lives);
            let text = std::fs::read_to_string(log).unwrap_or_default();
            return if status.success() && text.contains("Test done, shutting down") { Verdict::Pass } else { Verdict::Fail(signature(&text)) };
        }
        if start.elapsed().as_secs() >= CHILD_LIMIT_SECS {
            let _ = child.kill();
            let _ = child.wait();
            // A life ends within half a second of its driver (`watch_the_driver`).
            std::thread::sleep(std::time::Duration::from_secs(1));
            let _ = std::fs::remove_dir_all(&lives);
            return Verdict::Hang;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// The first failure in a child's output, without the numbers that change from run to run.
fn signature(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| l.contains("failed test "))
        .map(|l| match l.find(": [(") {
            // The first (index, "message") pair's message.
            Some(i) => l[i..].splitn(2, ", \"").nth(1).unwrap_or(l).to_string(),
            None => l.to_string(),
        })
        .or_else(|| text.lines().skip_while(|l| !l.contains("panicked at")).nth(1).map(str::to_string))
        .unwrap_or_else(|| "exited without a failure message".to_string());
    // Each run of hex characters holding a digit (a number, a hash) becomes '#'.
    let line: Vec<char> = line.chars().take(200).collect();
    let mut out = String::new();
    let mut i = 0;
    while i < line.len() {
        let mut j = i;
        while j < line.len() && line[j].is_ascii_hexdigit() {
            j += 1;
        }
        if j > i && line[i..j].iter().any(char::is_ascii_digit) {
            out.push('#');
            i = j;
        } else {
            out.push(line[i]);
            i += 1;
        }
    }
    out
}

/// The file with instructions `drop` removed, its data compacted.
fn without(bytes: &[u8], drop: std::ops::Range<usize>) -> Vec<u8> {
    let tf = TF::read_from_bytes(bytes).expect("a fuzz input reads back");
    let mut out = TF { instrs: Vec::new(), data: Vec::new() };
    for (i, instr) in tf.instrs.iter().enumerate() {
        if !drop.contains(&i) {
            out.push_instr_ex(instr.kind, instr.flags, instr.data_slice(bytes), instr.val);
        }
    }
    out.write_to_bytes()
}

/// Deletes instructions while `keep` still holds of the run: halves, then smaller pieces, never
/// the SET_PARAMS that opens the file. Stops after `attempts` runs.
fn minimize(bytes: Vec<u8>, keep: &dyn Fn(&Verdict, &std::path::Path) -> bool, name: &str, attempts: usize) -> Vec<u8> {
    let mut best = bytes;
    let mut tried = 0;
    let instrs_n = |b: &[u8]| TF::read_from_bytes(b).map(|tf| tf.instrs.len()).unwrap_or(0);
    let mut chunk = (instrs_n(&best) / 2).max(1);
    let dir = fuzz_dir();
    while chunk >= 1 && tried < attempts {
        let mut i = 1;
        let mut progressed = false;
        while i < instrs_n(&best) && tried < attempts {
            let candidate = without(&best, i..(i + chunk).min(instrs_n(&best)));
            let path = dir.join(format!("{name}.try.zeccltf"));
            std::fs::write(&path, &candidate).expect("candidate writes");
            tried += 1;
            let log = dir.join(format!("{name}.try.log"));
            let got = run_child(&[("CROSSLINK_FUZZ_FILE", path.display().to_string()), ("CROSSLINK_TEST_TIMINGS", "off".to_string())], &log);
            if keep(&got, &log) {
                best = candidate;
                progressed = true;
            } else {
                i += chunk;
            }
        }
        if !progressed {
            if chunk == 1 {
                break;
            }
            chunk /= 2;
        }
    }
    best
}

// # Doorways
//
// A block or transaction must get the same verdict whichever way it reaches the node. After an
// input passes, a second run sends some of its direct block loads over STP and some of its local
// transaction submissions over the wire or STP, each made to expect the verdict the first run
// saw, so a doorway that disagrees fails the second run like any other expectation, and is
// minimized like one.

/// The most instructions one doorway pass sends another way.
const DOORWAY_SWAPS_MAX: usize = 8;

/// Peer indices for the doorway pass, above any the generator uses (`FRESH_PEERS_FROM` up).
const DOORWAY_PEERS_FROM: u64 = 10_000;

/// Mixed into an input's seed for the doorway pass's choices, so the input itself is unchanged.
const DOORWAY_SEED_SALT: u64 = 0xd008_3a75;

/// What an instruction's check said in a run, by its timing row; `None` for one with no verdict
/// that the doorways could share (pending, no answer, or no check).
fn seen_verdicts(timings: &std::path::Path) -> std::collections::HashMap<usize, bool> {
    let text = std::fs::read_to_string(timings).unwrap_or_default();
    let mut seen = std::collections::HashMap::new();
    for row in text.lines().filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok()) {
        if row["type"] != "instr" {
            continue;
        }
        let (Some(index), Some(accepted), Some(message)) = (row["index"].as_u64(), row["accepted"].as_bool(), row["message"].as_str()) else {
            continue;
        };
        if accepted {
            seen.insert(index as usize, true);
        } else if message.contains("rejected") && !message.contains("pending:") && !message.contains("no verdict") {
            seen.insert(index as usize, false);
        }
    }
    seen
}

/// `bytes` with up to `DOORWAY_SWAPS_MAX` of its direct block loads and local transaction
/// submissions sent another way, each expecting the verdict `seen` gives it, or `None` when none
/// can be. A held block is left alone (a peer is not asked for a block whose parent is missing),
/// as is one that does not parse, has no coinbase height, or claims a height that does not follow
/// its parent's: a peer's STATUS cannot advertise it so that a node would ask for it. A reason
/// check after a swapped
/// instruction is dropped: the doorways word their reasons differently, and only the verdict
/// has to agree.
fn swap_doorways(bytes: &[u8], seen: &std::collections::HashMap<usize, bool>, c: &mut Choices) -> Option<(Vec<u8>, usize)> {
    let tf = TF::read_from_bytes(bytes).ok()?;
    // The heights of the blocks the file holds before each instruction, by hash. A peer's STATUS
    // places a block by its parent and height, and a node rightly ignores one whose height does
    // not follow its parent's: a mangled coinbase can claim any height under an unchanged header.
    let mut heights: std::collections::HashMap<zebra_chain::block::Hash, u32> = Default::default();
    let mut eligible: Vec<usize> = Vec::new();
    for (i, instr) in tf.instrs.iter().enumerate() {
        let block = (instr.kind == TFInstr::LOAD_POW).then(|| Block::zcash_deserialize_with_signatures(instr.data_slice(bytes)).ok()).flatten();
        let ok = seen.contains_key(&i)
            && match instr.kind {
                TFInstr::LOAD_POW => {
                    instr.val[1] == TF_POW_DIRECT
                        && instr.flags & SHOULD_DEFER == 0
                        && block.as_ref().and_then(|block| block.coinbase_height()).is_some_and(|height| {
                            let parent = block.as_ref().expect("a height comes from a block").header.previous_block_hash;
                            match heights.get(&parent) {
                                Some(parent_height) => height.0 == parent_height + 1,
                                // Only genesis, which no file loads, has no earlier block.
                                None => height.0 == 1,
                            }
                        })
                }
                TFInstr::SUBMIT_TX => instr.val[1] == TF_TX_LOCAL,
                _ => false,
            };
        if ok {
            eligible.push(i);
        }
        if let Some(height) = block.as_ref().and_then(|block| block.coinbase_height()) {
            heights.insert(block.expect("a height comes from a block").hash(), height.0);
        }
    }
    if eligible.is_empty() {
        return None;
    }
    let mut eligible = eligible;
    let mut picked = Vec::new();
    for _ in 0..1 + c.below(DOORWAY_SWAPS_MAX.min(eligible.len())) {
        picked.push(eligible.remove(c.below(eligible.len())));
    }
    let mut out = TF { instrs: Vec::new(), data: Vec::new() };
    let mut peer = DOORWAY_PEERS_FROM;
    let mut drop_reason_check = false;
    for (i, instr) in tf.instrs.iter().enumerate() {
        let data = instr.data_slice(bytes);
        if std::mem::take(&mut drop_reason_check) && instr.kind == TFInstr::EXPECT_REJECTION_REASON {
            continue;
        }
        if !picked.contains(&i) {
            out.push_instr_ex(instr.kind, instr.flags, data, instr.val);
            continue;
        }
        let doorway = match instr.kind {
            TFInstr::LOAD_POW => TF_POW_STP_PEER,
            _ if c.below(2) == 0 => TF_TX_WIRE,
            _ => TF_TX_STP_PEER,
        };
        let expect = if seen[&i] { 0 } else { SHOULD_FAIL };
        out.push_instr_ex(instr.kind, (instr.flags & !(SHOULD_FAIL | SHOULD_DEFER | ANY_OUTCOME)) | expect, data, [peer, doorway]);
        peer += 1;
        drop_reason_check = true;
    }
    Some((out.write_to_bytes(), picked.len()))
}

/// The choice bytes a guided campaign derives from `parent`: a few stacked mutations (bit flips,
/// random bytes, an overwritten range, a range spliced from `other`, inserted or deleted bytes),
/// placed within the first `used` bytes, the ones the generator read, so that each changes a
/// decision. `c` makes the mutation's own decisions and `noise` supplies the bytes it writes.
fn mutate_choices(parent: &[u8], used: usize, other: &[u8], c: &mut Choices, noise: &mut Choices) -> Vec<u8> {
    let len = parent.len();
    let mut out = parent.to_vec();
    let used = used.clamp(1, len);
    for _ in 0..1 + c.below(4) {
        let i = c.below(used);
        let k = 1 + c.below(32);
        match c.below(6) {
            0 => out[i] ^= 1 << c.below(8),
            1 => out[i] = noise.byte(),
            2 => (i..(i + k).min(len)).for_each(|j| out[j] = noise.byte()),
            3 => {
                let from = c.below(other.len().max(1));
                for j in 0..k {
                    if let (Some(&byte), true) = (other.get(from + j), i + j < len) {
                        out[i + j] = byte;
                    }
                }
            }
            4 => {
                let inserted: Vec<u8> = (0..k).map(|_| noise.byte()).collect();
                out.splice(i..i, inserted);
                out.truncate(len);
            }
            _ => {
                out.drain(i..(i + k).min(len));
                while out.len() < len {
                    out.push(noise.byte());
                }
            }
        }
    }
    out
}

/// Guided campaigns salt the iteration number with this for their own decisions, so they are not
/// those of the input the same number generates.
const GUIDED_SEED_SALT: u64 = 0x6775_6964_6564_0000;

/// A campaign: CROSSLINK_FUZZ_SEEDS (`a..b`, default 0..20) within CROSSLINK_FUZZ_SECS (default
/// 300, inside nextest's per-test bound; run the test binary directly to go longer), on
/// CROSSLINK_FUZZ_JOBS workers (default 1), each running one input's child processes at a time.
/// Passing inputs are deleted; a failing one is kept with its log, minimized (CROSSLINK_FUZZ_MINIMIZE
/// attempts, default 40, 0 for none), and the campaign fails listing what it found. Each passing
/// input also gets a doorway pass (see # Doorways); CROSSLINK_FUZZ_DOORWAYS=0 turns it off. And a race
/// pass: the input again in race mode (`ReadOptions::race`), whose expectations must hold however
/// its runs of deliveries interleave; CROSSLINK_FUZZ_RACES=0 turns it off.
///
/// With CROSSLINK_FUZZ_GUIDED=1 the campaign is coverage-guided: each number in the range is an
/// iteration that runs either a fresh input or a mutation (`mutate_choices`) of the choice bytes
/// of one in the corpus, and an input that hits an edge no run before it hit joins the corpus, kept
/// in CROSSLINK_FUZZ_CORPUS (default `corpus` in the fuzz directory). A corpus left by an earlier
/// campaign is run again first. It needs a binary built with SanitizerCoverage's 8-bit counters
/// (see # Coverage), in its own target directory and for an explicit target, so build scripts
/// and proc macros stay uninstrumented. The `zebrad` binary the tests depend on has no counter
/// hook, so the link argument (macOS's) leaves the hook to be found at run time, which only the
/// test binary does:
///
/// ```text
/// CARGO_TARGET_DIR=target/cov RUSTFLAGS="-Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=3 \
///   -Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Clink-arg=-Wl,-U,___sanitizer_cov_8bit_counters_init" \
///   cargo test --release --target aarch64-apple-darwin -p zebrad --test crosslink --no-run
/// ```
///
/// Without the counters every run hits no edges and the corpus never grows.
#[test]
#[ignore]
fn crosslink_fuzz() {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    let seeds = std::env::var("CROSSLINK_FUZZ_SEEDS").unwrap_or_else(|_| "0..20".to_string());
    let (a, b) = seeds.split_once("..").expect("CROSSLINK_FUZZ_SEEDS is a..b");
    let (a, b): (u64, u64) = (a.parse().expect("seed range start"), b.parse().expect("seed range end"));
    let secs: u64 = std::env::var("CROSSLINK_FUZZ_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    let attempts: usize = std::env::var("CROSSLINK_FUZZ_MINIMIZE").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
    let doorways = std::env::var("CROSSLINK_FUZZ_DOORWAYS").map_or(true, |v| v != "0");
    let races = std::env::var("CROSSLINK_FUZZ_RACES").map_or(true, |v| v != "0");
    let jobs: usize = std::env::var("CROSSLINK_FUZZ_JOBS").ok().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
    let guided = std::env::var("CROSSLINK_FUZZ_GUIDED").is_ok_and(|v| v == "1");
    let dir = fuzz_dir();
    let start = std::time::Instant::now();
    let findings = std::sync::Mutex::new(Vec::new());
    let next_seed = AtomicU64::new(a);
    let ran = AtomicUsize::new(0);
    let swapped_total = AtomicUsize::new(0);

    // One input, `name`, which the child reads from `input_env` and writes to `input`: its run,
    // then its doorway pass if it passed; a finding is minimized here, on this worker, while the
    // others go on. Answers whether the first run passed.
    // Whether the input passed every pass: as written, race and doorways.
    let run_input = |name: &str, input_env: (&'static str, String), input: PathBuf, salt: u64, extra_env: &[(&'static str, String)]| -> bool {
        let log = dir.join(format!("{name}.log"));
        let timings = dir.join(format!("{name}.timings.jsonl"));
        let _ = std::fs::remove_file(&timings);
        let mut envs = vec![input_env, ("CROSSLINK_TEST_TIMINGS", timings.display().to_string())];
        envs.extend(extra_env.iter().cloned());
        let child_start = std::time::Instant::now();
        let verdict = run_child(&envs, &log);
        ran.fetch_add(1, Ordering::Relaxed);
        eprintln!("fuzz {name}: {verdict:?} in {:.1?}", child_start.elapsed());
        let mut passed = verdict == Verdict::Pass;
        let mut raced = None;
        if passed && races {
            let race_input = dir.join(format!("{name}.race.zeccltf"));
            let _ = std::fs::copy(&input, &race_input);
            let log = dir.join(format!("{name}.race.log"));
            let child_start = std::time::Instant::now();
            let verdict = run_child(
                &[
                    ("CROSSLINK_FUZZ_FILE", race_input.display().to_string()),
                    ("CROSSLINK_FUZZ_RACE", "1".to_string()),
                    ("CROSSLINK_TEST_TIMINGS", "off".to_string()),
                ],
                &log,
            );
            eprintln!("fuzz {name}: raced: {verdict:?} in {:.1?}", child_start.elapsed());
            if verdict == Verdict::Pass {
                let _ = std::fs::remove_file(&race_input);
                let _ = std::fs::remove_file(&log);
            } else {
                raced = Some((format!("{name}.race"), race_input, verdict));
            }
        }
        let (finding, input, verdict) = if let Some(raced) = raced {
            passed = false;
            raced
        } else if !passed {
            (name.to_string(), input, verdict)
        } else {
            let swapped = if doorways {
                let bytes = std::fs::read(&input).expect("the passing input was written");
                swap_doorways(&bytes, &seen_verdicts(&timings), &mut Choices::from_seed(salt ^ DOORWAY_SEED_SALT, 256))
            } else {
                None
            };
            let _ = std::fs::remove_file(&input);
            let _ = std::fs::remove_file(&log);
            let _ = std::fs::remove_file(&timings);
            let Some((swapped, n)) = swapped else {
                return true;
            };
            swapped_total.fetch_add(n, Ordering::Relaxed);
            let finding = format!("{name}.doorways");
            let swapped_input = dir.join(format!("{finding}.zeccltf"));
            std::fs::write(&swapped_input, &swapped).expect("the doorway input writes");
            let log = dir.join(format!("{finding}.log"));
            let child_start = std::time::Instant::now();
            let verdict = run_child(
                &[("CROSSLINK_FUZZ_FILE", swapped_input.display().to_string()), ("CROSSLINK_TEST_TIMINGS", "off".to_string())],
                &log,
            );
            eprintln!("fuzz {name}: {n} instruction(s) through other doorways: {verdict:?} in {:.1?}", child_start.elapsed());
            if verdict == Verdict::Pass {
                let _ = std::fs::remove_file(&swapped_input);
                let _ = std::fs::remove_file(&log);
                return true;
            }
            (finding, swapped_input, verdict)
        };
        let _ = std::fs::remove_file(&timings);
        let bytes = std::fs::read(&input).expect("the failing input was written");
        // Minimizing runs settle, which a race finding needs not to.
        if attempts > 0 && !finding.ends_with(".race") {
            let same = |got: &Verdict, _: &std::path::Path| *got == verdict;
            let min = minimize(bytes.clone(), &same, &finding, attempts);
            std::fs::write(dir.join(format!("{finding}.min.zeccltf")), &min).expect("minimized input writes");
            eprintln!("fuzz {finding}: minimized {} -> {} bytes", bytes.len(), min.len());
        }
        findings.lock().unwrap().push((finding, verdict));
        false
    };

    let run_seed = |seed: u64| {
        let name = format!("seed-{seed}");
        run_input(&name, ("CROSSLINK_FUZZ_SEED", seed.to_string()), dir.join(format!("{name}.zeccltf")), seed, &[]);
    };

    // The guided campaign's corpus: choice bytes, with how many of them the generator read, and
    // every edge any run has hit. `pending` is an earlier campaign's corpus, run again first to
    // learn its edges on this binary.
    struct Corpus {
        entries: Vec<(Vec<u8>, usize)>,
        // The edges each entry hit in this campaign, and the seconds its passes took, by the
        // entries' order.
        entry_edges: Vec<Vec<u32>>,
        entry_secs: Vec<f64>,
        edges: std::collections::HashSet<u32>,
        // Edges two runs of one input disagreed on, which thread timing sets: they never make an
        // input new.
        variable: std::collections::HashSet<u32>,
        pending: Vec<Vec<u8>>,
        // Inputs with a finding, kept until they pass: a failing run aborts before it writes its
        // edges, so its coverage cannot keep it.
        failing: Vec<Vec<u8>>,
    }
    // A corpus file is named for its contents, so the same choices are kept once.
    let corpus_file = |choices: &[u8]| {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        choices.hash(&mut hasher);
        format!("{:016x}.choices", hasher.finish())
    };
    let corpus_dir = std::env::var("CROSSLINK_FUZZ_CORPUS").map(PathBuf::from).unwrap_or_else(|_| dir.join("corpus"));
    let used_of = |choices: &[u8]| {
        let mut c = Choices { bytes: choices.to_vec(), o: 0 };
        let _ = generate(&mut c);
        c.o.min(choices.len())
    };
    let corpus = std::sync::Mutex::new(Corpus {
        entries: Vec::new(),
        entry_edges: Vec::new(),
        entry_secs: Vec::new(),
        edges: Default::default(),
        variable: Default::default(),
        pending: Vec::new(),
        failing: Vec::new(),
    });
    if guided {
        let _ = std::fs::create_dir_all(&corpus_dir);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&corpus_dir)
            .map(|dir| dir.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "choices")).collect())
            .unwrap_or_default();
        files.sort();
        corpus.lock().unwrap().pending = files.iter().filter_map(|p| std::fs::read(p).ok()).collect();
        eprintln!("fuzz: guided, {} corpus entries from {} to run first", files.len(), corpus_dir.display());
    }

    let run_guided = |n: u64| {
        let mut c = Choices::from_seed(n ^ GUIDED_SEED_SALT, 256);
        let (choices, known) = {
            let mut corpus = corpus.lock().unwrap();
            if let Some(choices) = corpus.pending.pop() {
                (choices, true)
            } else if corpus.entries.is_empty() || c.unusual(48) {
                (Choices::from_seed(n, 4096).bytes, false)
            } else {
                let (parent, used) = &corpus.entries[c.below(corpus.entries.len())];
                let (other, _) = &corpus.entries[c.below(corpus.entries.len())];
                let mut noise = Choices::from_seed(n ^ GUIDED_SEED_SALT ^ 1, 4096);
                (mutate_choices(parent, *used, other, &mut c, &mut noise), false)
            }
        };
        let name = format!("guided-{n}");
        let choices_path = dir.join(format!("{name}.choices"));
        let coverage_path = dir.join(format!("{name}.cov"));
        std::fs::write(&choices_path, &choices).expect("the choices write");
        let _ = std::fs::remove_file(&coverage_path);
        let input_start = std::time::Instant::now();
        let clean = run_input(
            &name,
            ("CROSSLINK_FUZZ_CHOICES", choices_path.display().to_string()),
            dir.join(format!("{name}.zeccltf")),
            n,
            &[("CROSSLINK_FUZZ_COVERAGE", coverage_path.display().to_string())],
        );
        let secs = input_start.elapsed().as_secs_f64();
        let mut edges = read_coverage(&coverage_path);
        let _ = std::fs::remove_file(&coverage_path);
        let used = used_of(&choices);
        if !clean {
            let _ = std::fs::remove_file(&choices_path);
            let mut corpus = corpus.lock().unwrap();
            let _ = std::fs::write(corpus_dir.join(corpus_file(&choices)), &choices);
            corpus.failing.push(choices);
            return;
        }
        // An input that seems to reach new edges runs once more, for its coverage alone, and
        // only the edges both runs hit count: the rest vary with thread timing.
        let seems_new = {
            let corpus = corpus.lock().unwrap();
            edges.iter().any(|edge| !corpus.edges.contains(edge) && !corpus.variable.contains(edge))
        };
        if seems_new && !known {
            let log = dir.join(format!("{name}.calibrate.log"));
            let _ = run_child(
                &[
                    ("CROSSLINK_FUZZ_CHOICES", choices_path.display().to_string()),
                    ("CROSSLINK_FUZZ_COVERAGE", coverage_path.display().to_string()),
                    ("CROSSLINK_TEST_TIMINGS", "off".to_string()),
                ],
                &log,
            );
            let _ = std::fs::remove_file(&log);
            let again: std::collections::HashSet<u32> = read_coverage(&coverage_path).into_iter().collect();
            let _ = std::fs::remove_file(&coverage_path);
            let first: std::collections::HashSet<u32> = edges.iter().copied().collect();
            let mut corpus = corpus.lock().unwrap();
            corpus.variable.extend(first.symmetric_difference(&again).copied());
            edges.retain(|edge| again.contains(edge));
        }
        let _ = std::fs::remove_file(&choices_path);
        let mut corpus = corpus.lock().unwrap();
        let new = edges.iter().filter(|edge| !corpus.edges.contains(edge) && !corpus.variable.contains(edge)).count();
        // A slow input is not kept for new edges: what makes one slow is mostly waiting out a bound,
        // whose code is new to the corpus, and its mutations would be as slow (a corpus of them
        // once took most of a CI campaign).
        if !known && secs > GUIDED_KEEP_SECS {
            if new > 0 {
                eprintln!("fuzz {name}: {new} new edge(s), but not kept: {secs:.1} s");
            }
            return;
        }
        // Only a kept input's edges count, so the corpus's edges are its entries' edges: an input
        // with no new edges hit only counted or variable ones.
        if new > 0 || known {
            corpus.edges.extend(edges.iter().copied());
            if !known {
                let _ = std::fs::write(corpus_dir.join(corpus_file(&choices)), &choices);
            }
            corpus.entries.push((choices, used));
            let hit = edges.len();
            corpus.entry_edges.push(edges);
            corpus.entry_secs.push(secs);
            eprintln!(
                "fuzz {name}: {} edges, {new} new; corpus {} entries, {} edges",
                hit,
                corpus.entries.len(),
                corpus.edges.len()
            );
        }
    };

    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| loop {
                if start.elapsed().as_secs() >= secs {
                    break;
                }
                let seed = next_seed.fetch_add(1, Ordering::Relaxed);
                if seed >= b {
                    break;
                }
                if guided {
                    run_guided(seed);
                } else {
                    run_seed(seed);
                }
            });
        }
    });

    let findings = findings.into_inner().unwrap();
    let corpus = corpus.into_inner().unwrap();
    eprintln!("fuzz: {} instruction(s) sent through other doorways", swapped_total.into_inner());
    if guided {
        eprintln!("fuzz: corpus {} entries, {} edges, in {}", corpus.entries.len(), corpus.edges.len(), corpus_dir.display());
        if std::env::var("CROSSLINK_FUZZ_DISTILL").map_or(true, |v| v != "0") {
            distill_corpus(&corpus_dir, &corpus.entries, &corpus.entry_edges, &corpus.entry_secs, &corpus.pending, &corpus.failing, corpus_file);
        }
    }
    eprintln!(
        "fuzz: {} inputs on {jobs} worker(s), {} findings, in {:?}; files in {}",
        ran.into_inner(),
        findings.len(),
        start.elapsed(),
        dir.display()
    );
    assert!(findings.is_empty(), "fuzz findings: {findings:?}");
}

/// Rewrites the corpus directory to the entries a guided campaign needs: of this campaign's
/// entries, taken fastest first, each that hits an edge none taken before it hit, plus every input
/// with a finding and every entry the campaign ran out of time before reaching. The rest are
/// deleted. Fastest first, so a slow entry stays only for edges no faster one reaches (as LibAFL's
/// minimizer favours fast entries); without it a campaign that runs its corpus first would spend
/// more of its time on that each run, and edges that vary between runs of one input would keep
/// adding entries.
fn distill_corpus(
    corpus_dir: &std::path::Path,
    entries: &[(Vec<u8>, usize)],
    entry_edges: &[Vec<u32>],
    entry_secs: &[f64],
    pending: &[Vec<u8>],
    failing: &[Vec<u8>],
    corpus_file: impl Fn(&[u8]) -> String,
) {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by(|&a, &b| entry_secs[a].total_cmp(&entry_secs[b]).then(entry_edges[b].len().cmp(&entry_edges[a].len())));
    let mut covered = std::collections::HashSet::new();
    let mut keep: Vec<&[u8]> = Vec::new();
    for i in order {
        if entry_edges[i].iter().any(|edge| !covered.contains(edge)) {
            covered.extend(entry_edges[i].iter().copied());
            keep.push(&entries[i].0);
        }
    }
    let covering = keep.len();
    keep.extend(pending.iter().map(Vec::as_slice));
    keep.extend(failing.iter().map(Vec::as_slice));
    // Written again under the current name, so a renaming (a different hasher) loses nothing.
    let names: std::collections::HashSet<String> = keep.iter().map(|choices| corpus_file(choices)).collect();
    for choices in &keep {
        let _ = std::fs::write(corpus_dir.join(corpus_file(choices)), choices);
    }
    let mut removed = 0;
    for path in std::fs::read_dir(corpus_dir).into_iter().flatten().filter_map(|e| e.ok()).map(|e| e.path()) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        if name.ends_with(".choices") && !names.contains(&name) && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    eprintln!(
        "fuzz: corpus distilled to {} entries ({covering} covering {} edges, {} not reached, {} with findings); {removed} removed",
        names.len(),
        covered.len(),
        pending.len(),
        failing.len()
    );
}

/// Minimizes the file CROSSLINK_FUZZ_FILE, keeping every deletion after which the run still fails
/// and its output still contains CROSSLINK_FUZZ_KEEP: for a finding whose first failure is not the
/// one of interest. Writes `<file>.min.zeccltf`. CROSSLINK_FUZZ_MINIMIZE caps the runs (default 60).
#[test]
#[ignore]
fn crosslink_fuzz_minimize() {
    let path = PathBuf::from(std::env::var("CROSSLINK_FUZZ_FILE").expect("set CROSSLINK_FUZZ_FILE"));
    let keep_text = std::env::var("CROSSLINK_FUZZ_KEEP").expect("set CROSSLINK_FUZZ_KEEP");
    // How many times it must appear, for a failure told apart by repeating (default 1).
    let keep_n: usize = std::env::var("CROSSLINK_FUZZ_KEEP_N").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let attempts: usize = std::env::var("CROSSLINK_FUZZ_MINIMIZE").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let bytes = std::fs::read(&path).expect("CROSSLINK_FUZZ_FILE reads");
    let keep = |got: &Verdict, log: &std::path::Path| {
        *got != Verdict::Pass && std::fs::read_to_string(log).is_ok_and(|text| text.matches(keep_text.as_str()).count() >= keep_n)
    };
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let min = minimize(bytes.clone(), &keep, &name, attempts);
    let out = path.with_extension("min.zeccltf");
    std::fs::write(&out, &min).expect("minimized input writes");
    let instrs_n = TF::read_from_bytes(&min).map(|tf| tf.instrs.len()).unwrap_or(0);
    eprintln!("minimized {} -> {} bytes, {instrs_n} instructions: {}", bytes.len(), min.len(), out.display());
}

// # Findings
//
// Each is a minimized fuzz input, written out as the scene it is. Its control shows the scene means
// what the finding says. A fixed one stays as a regression test.

/// Found by the fuzzer, 2026-10-16 (seed 3). Blocks 1 to 3, then (with `copy`) a copy of block 4 with
/// its header, and so its hash, that the node refuses; then the real block 4, which it commits, and
/// the real block 5, which it refused with the copy's error, word for word, though block 5 is valid
/// (see the control). Everything built on block 5 then waited for a parent that never commits: a
/// refused copy left something behind, keyed by the hash it shares with the real block, that decided
/// the next block's verdict.
///
/// Cause (confirmed 2026-10-16): `WriteBlockWorkerTask::handle_commit` (zebra-state
/// service/write.rs, from upstream Zebra) stores a failed block's error in `parent_error_map`
/// under its hash, so that its children are refused without being validated. The copy's error is
/// stored under block 4's hash. The real block 4 still commits, since only its parent's hash is
/// looked up, but block 5's parent is block 4's hash, so block 5 gets the copy's error. A hash
/// commits only to the header, and the copy failed for what follows it, so the error says nothing
/// about block 4's children. Fixed by removing the hash from the map when a block with it commits. A
/// copy that arrives after the real block never reaches the map: ingest answers it as known.
///
/// The copy cites another TFC, which only the header's commitment catches, so it is refused by the
/// contextual checks that write to the map.
fn refused_copy_then_the_next_block(copy: bool) -> Vec<u8> {
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    let mut pow = vec![gen.tip.clone()];
    for _ in 1..5 {
        pow.push(gen.next_block(&miner));
    }

    let mut tf = TF::new(&HARNESS_PARAMETERS);
    for block in &pow[..3] {
        tf.push_instr_load_pow(block, 0);
    }
    if copy {
        let cited = next_signed_pos_at_round(&mut 0, &mut FatPointerToTFC::null(), &pow[..3], 0);
        let refused = copy_citing(&pow[3], &cited.0.fat_ptr);
        assert_eq!(refused.hash(), pow[3].hash(), "the copy shares the real block 4's hash");
        tf.push_instr_load_pow(&refused, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("commitment: InvalidBlockCommitment(InvalidChainHistoryBlockTxAuthCommitment", 0);
    }
    tf.push_instr_load_pow(&pow[3], 0);
    tf.push_instr_load_pow(&pow[4], 0);
    tf.push_instr_expect_pow_tip(&pow[4].hash(), 0);
    tf.write_to_bytes()
}

#[test]
fn crosslink_fuzz_finding_refused_copy_poisons_the_next_block() {
    set_test_name(function_name!());
    test_bytes(refused_copy_then_the_next_block(true));
}

/// The same scene without the refused copy: blocks 1 to 5 commit and 5 is the tip, so block 5 is
/// valid, and in the finding it was the copy that made the node refuse it.
#[test]
fn crosslink_fuzz_finding_refused_copy_poisons_the_next_block_control() {
    set_test_name(function_name!());
    test_bytes(refused_copy_then_the_next_block(false));
}

// # Directed: a refused body must not condemn its header
//
// A block is named by its header's hash, which commits to the transactions only through the
// merkle root and the auth commitment. A copy of a real block with a different body under the
// same header has the real block's hash, and is refused for its body. If the node then condemns
// the hash, anyone who relays such a copy first keeps the real block out (the mutated-block
// class, CVE-2012-2459 in Bitcoin). Each scenario: a few blocks, the copy (refused), the real
// block (must be taken), and a few more on top.

/// The choices for a directed scenario, from CROSSLINK_FUZZ_SEED or else a fresh random seed, so
/// each run tries the scenario another way. The seed goes straight to stderr, which the test
/// harness's capture does not hold back, since a failing scenario ends the process.
fn directed_choices() -> Choices {
    use std::hash::{BuildHasher, Hasher};
    use std::io::Write;

    let seed: u64 = match std::env::var("CROSSLINK_FUZZ_SEED") {
        Ok(seed) => seed.parse().expect("CROSSLINK_FUZZ_SEED is a number"),
        Err(_) => std::collections::hash_map::RandomState::new().build_hasher().finish(),
    };
    // A life after a RESTART runs its driver's input and discards this one, so only the driver's
    // seed replays the test.
    if zebrad::crosslink::test_format::test_life_dir().is_none() {
        let _ = writeln!(std::io::stderr(), "fuzz seed {seed}: set CROSSLINK_FUZZ_SEED={seed} to run this again");
    }
    Choices::from_seed(seed, 4096)
}

/// Three blocks, a peer serving `serve(real block's bytes)` under the real block's claim (refused
/// for `reason`, since what it serves is not that block), the real block (must be taken), and one
/// more on top.
fn claimed_garbage_then_real(serve: fn(Vec<u8>) -> Vec<u8>, reason: &str) -> Vec<u8> {
    let mut c = directed_choices();
    let mut g = FuzzGen::new(&HARNESS_PARAMETERS);
    for _ in 0..1 + c.below(6) {
        move_extend(&mut g, &mut c);
    }
    let mut next = g.tip().clone();
    let real = next.next_block(&g.miner.clone());
    let served = serve(real.zcash_serialize_with_signatures().expect("a generated block serializes"));
    g.tf.push_instr_recv_pow_claimed(StpClaim::of(&real).expect("a generated block has a height"), &served, FRESH_PEERS_FROM, SHOULD_FAIL);
    g.tf.push_instr_expect_rejection_reason(reason, 0);
    g.tf.push_instr_expect_node_alive(0);
    g.tf.push_instr_load_pow(&real, 0);
    g.main.push(next);
    g.expect_tip();
    for _ in 0..1 + c.below(3) {
        move_extend(&mut g, &mut c);
    }
    g.tf.write_to_bytes()
}

#[test]
fn crosslink_fuzz_directed_truncated_bytes_under_a_claim_do_not_condemn_the_real_block() {
    set_test_name(function_name!());
    test_bytes(claimed_garbage_then_real(
        |mut bytes| {
            bytes.truncate(bytes.len() / 2);
            bytes
        },
        "Failed to deserialize block",
    ));
}

#[test]
fn crosslink_fuzz_directed_unparseable_bytes_under_a_claim_do_not_condemn_the_real_block() {
    set_test_name(function_name!());
    test_bytes(claimed_garbage_then_real(|bytes| vec![0xff; bytes.len()], "Failed to deserialize block"));
}

#[test]
fn crosslink_fuzz_directed_another_block_under_a_claim_does_not_condemn_the_real_block() {
    set_test_name(function_name!());
    // A valid block's bytes, but not the claimed one's: its header has one bit of its nonce flipped.
    test_bytes(claimed_garbage_then_real(
        |mut bytes| {
            bytes[4 + 32 + 32 + 32 + 4 + 4] ^= 1;
            bytes
        },
        "did not match advertised hash",
    ));
}

fn refused_body_then_real(mutate: fn(&mut Block)) -> Vec<u8> {
    let mut c = directed_choices();
    let mut g = FuzzGen::new(&HARNESS_PARAMETERS);
    for _ in 0..1 + c.below(6) {
        move_extend(&mut g, &mut c);
    }
    let mut next = g.tip().clone();
    let real = next.next_block(&g.miner.clone());
    let mut copy = real.as_ref().clone();
    mutate(&mut copy);
    assert_eq!(copy.hash(), real.hash(), "the copy keeps the real block's header");
    g.tf.push_instr_load_pow(&copy, SHOULD_FAIL);
    g.tf.push_instr_expect_node_alive(0);
    g.tf.push_instr_load_pow(&real, 0);
    g.main.push(next);
    g.expect_tip();
    for _ in 0..1 + c.below(3) {
        move_extend(&mut g, &mut c);
    }
    g.tf.write_to_bytes()
}

#[test]
fn crosslink_fuzz_directed_empty_body_does_not_condemn_the_real_block() {
    set_test_name(function_name!());
    test_bytes(refused_body_then_real(|b| b.transactions.clear()));
}

#[test]
fn crosslink_fuzz_directed_repeated_coinbase_does_not_condemn_the_real_block() {
    set_test_name(function_name!());
    test_bytes(refused_body_then_real(|b| {
        let coinbase = b.transactions[0].clone();
        b.transactions.push(coinbase);
    }));
}

// # Directed: a mined transaction mined again
//
// A redelegate has no nullifier or outpoint to stop it being mined twice. Once its bond is moved back
// to the finalizer it left, only its hash and the bond txid it spends, which the redelegate back
// spent in turn, show it is a replay. Each scenario: a bond to finalizer 0, redelegated to another,
// `blocks_between` empty blocks and a few more, redelegated back to 0, a few more blocks, and the
// first redelegate mined again.

fn replayed_redelegate(blocks_between: u32) -> Vec<u8> {
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking: short_staking(&HARNESS_PARAMETERS), ..HARNESS_PARAMETERS };
    let mut c = directed_choices();
    let mut g = FuzzGen::new(&params);
    let staking = params.staking;
    fund_bond(&mut g);
    while (g.height() + 1) % staking.period >= staking.day_window {
        mine(&mut g, &mut c, &[]);
    }
    let seed = b"crosslink fuzz replayed redelegate".to_vec();
    let create = fuzz_create(&g, &mut c, &seed, 0, false);
    let created = TxId::from(create.hash());
    assert!(mine(&mut g, &mut c, &[create]));

    let to = 1 + c.below(2);
    let away = fuzz_redelegate(&mut g, &seed, 0, to, created);
    assert!(mine(&mut g, &mut c, &[away.clone()]));
    load_empty_blocks(&mut g, blocks_between + c.below(16) as u32);
    for _ in 0..c.below(8) {
        mine(&mut g, &mut c, &[]);
    }
    let back = fuzz_redelegate(&mut g, &seed, to, 0, TxId::from(away.hash()));
    assert!(mine(&mut g, &mut c, &[back]));
    for _ in 0..c.below(4) {
        mine(&mut g, &mut c, &[]);
    }

    let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[away]);
    refuse(&mut g, &mut c, &block);
    move_extend(&mut g, &mut c);
    g.tf.push_instr_expect_node_alive(0);
    g.tf.write_to_bytes()
}

/// Issue #260: the first copy is in the non-finalized chain. The replay is refused, and the node
/// keeps running.
#[test]
fn crosslink_fuzz_directed_replayed_redelegate_is_refused() {
    set_test_name(function_name!());
    test_bytes(replayed_redelegate(0));
}

#[test]
fn crosslink_fuzz_directed_replayed_finalized_redelegate_is_refused() {
    set_test_name(function_name!());
    test_bytes(replayed_redelegate(FINALIZED_BETWEEN));
}

// # Directed: a bond's first spend
//
// A bond's first version is the txid of the transaction that created it, never its key. The node
// finds that txid in the non-finalized chain or, once the create is finalized, in the finalized
// state. Each scenario: a bond made to a random finalizer, a random run of empty blocks that leaves the create in the non-finalized chain or
// finalizes it, redelegates spending the bond's key and sometimes other wrong versions, in random
// order, each of which must be refused, then one spending the create's txid, which must be taken.
// A heavier branch from a random height at or below that block then undoes it, so the bond is
// back at its first version, and the same redelegate or another one spending it is taken again.

fn first_bond_spend(finalized: bool) -> Vec<u8> {
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking: short_staking(&HARNESS_PARAMETERS), ..HARNESS_PARAMETERS };
    let mut c = directed_choices();
    let mut g = FuzzGen::new(&params);
    let staking = params.staking;
    fund_bond(&mut g);
    while (g.height() + 1) % staking.period >= staking.day_window {
        mine(&mut g, &mut c, &[]);
    }
    let seed = b"crosslink fuzz first bond spend".to_vec();
    let from = c.below(3);
    let create = fuzz_create(&g, &mut c, &seed, from, false);
    let created = TxId::from(create.hash());
    let key = create.staking_action().expect("a staking transaction").bond_key();
    assert!(mine(&mut g, &mut c, &[create]));
    let created_at = g.height();
    let blocks_between = if finalized { FINALIZED_BETWEEN + c.below(16) as u32 } else { c.below(REPLAY_DEPTH_MAX as usize) as u32 };
    load_empty_blocks(&mut g, blocks_between);
    g.tf.push_instr_expect_bond(key.0, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    g.tf.push_instr_expect_staking_replay_matches(0);

    let mut wrongs = vec![TxId::from_bytes(key.0)];
    if c.unusual(128) {
        wrongs.push(TxId::from_bytes([0; 32]));
    }
    if c.unusual(128) {
        wrongs.push(TxId::from_bytes([0xee; 32]));
    }
    for i in (1..wrongs.len()).rev() {
        wrongs.swap(i, c.below(i + 1));
    }
    let other = |c: &mut Choices| (from + 1 + c.below(2)) % 3;
    for spends in wrongs {
        let to = other(&mut c);
        let wrong = fuzz_redelegate(&mut g, &seed, from, to, spends);
        let block = g.tip().clone().next_block_with_txs(&g.miner.clone(), &[wrong]);
        refuse(&mut g, &mut c, &block);
    }
    let to = other(&mut c);
    let right = fuzz_redelegate(&mut g, &seed, from, to, created);
    assert!(mine(&mut g, &mut c, &[right.clone()]));
    let spent_at = g.height();
    g.tf.push_instr_expect_bond(key.0, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    g.tf.push_instr_expect_staking_replay_matches(0);
    for _ in 0..c.below(4) {
        mine(&mut g, &mut c, &[]);
    }

    // The branch leaves the create in place: it grows from the spend's parent or a little below.
    let fork_from = spent_at - 1 - c.below((spent_at - created_at).min(FORK_DEPTH_MAX as u32) as usize) as u32;
    g.forks_made += 1;
    let fork_miner = TestKey::new(format!("crosslink fuzz fork {}", g.forks_made).as_bytes()).address();
    let mut branch: Vec<BlockGen> = g.main[..fork_from as usize].to_vec();
    let branch_len = g.main.len() + 1 + c.below(2);
    while branch.len() < branch_len {
        let mut next = branch.last().expect("the branch starts above genesis").clone();
        let block = next.next_block(&fork_miner);
        branch.push(next);
        g.deliver(&mut c, &block, 0);
    }
    g.main = branch;
    g.expect_tip();
    g.tf.push_instr_expect_staking_replay_matches(0);
    let again = if c.below(2) == 0 { right } else { fuzz_redelegate(&mut g, &seed, from, other(&mut c), created) };
    assert!(mine(&mut g, &mut c, &[again]));
    g.tf.push_instr_expect_staking_replay_matches(0);
    for _ in 0..1 + c.below(3) {
        move_extend(&mut g, &mut c);
    }
    g.tf.push_instr_expect_node_alive(0);
    g.tf.write_to_bytes()
}

#[test]
fn crosslink_fuzz_directed_first_bond_spend_names_its_create() {
    set_test_name(function_name!());
    test_bytes(first_bond_spend(false));
}

#[test]
fn crosslink_fuzz_directed_first_bond_spend_names_its_finalized_create() {
    set_test_name(function_name!());
    test_bytes(first_bond_spend(true));
}

// # Directed: withdrawals
//
// The staking moves above run no BFT, so none of their withdrawals can be taken. Here a chain
// finalizes past its unbondings: up to six bonds of random amounts, to random finalizers, are made at
// random heights of one staking day, unbond at random heights of the next, and once a block has
// cited a TFC finalizing the last unbonding, withdraw in random order. Each withdraws exactly what a
// replay of the chain says it holds, and mostly tries a random other amount first, which must be
// refused.

/// A bond that is made and unbonded before a test withdraws it.
struct WithdrawnBond {
    seed: Vec<u8>,
    made_at: u32,
    unbonded_at: u32,
    amount: u64,
    target: zcash_primitives::bft::FinalizerAddress,
    /// Its latest action: the create, then the unbonding.
    prior: Option<Arc<Transaction>>,
}

/// Extends `chain`, the blocks from height 1 on, to just below `end`, making and unbonding `bonds`
/// at their heights.
fn mine_bonds(gen: &mut BlockGen, chain: &mut Vec<Arc<Block>>, bonds: &mut [WithdrawnBond], end: u32) {
    let key = TestKey::new(b"crosslink test miner");
    while chain.len() as u32 + 1 < end {
        let next_height = chain.len() as u32 + 1;
        let upgrade = gen.next_upgrade();
        let mut txs = Vec::new();
        let coins = gen.ironwood.unspent();
        // The first blocks' rewards fund the bonds.
        let short = coins.len() < bonds.iter().filter(|bond| bond.prior.is_none()).count();
        let making = bonds.iter().filter(|bond| bond.made_at == next_height).count();
        assert!(coins.len() >= making, "the blocks before the staking day fund each bond");
        for (bond, coin) in bonds.iter_mut().filter(|bond| bond.made_at == next_height).zip(coins) {
            let create = staking_tx_create_bond_funded(gen, &bond.seed, bond.target, bond.amount, coin);
            bond.prior = Some(create.clone());
            txs.push(create);
        }
        for bond in bonds.iter_mut().filter(|bond| bond.unbonded_at == next_height) {
            let unbond = staking_tx_unbond(upgrade, &bond.seed, bond.prior.as_ref().expect("made a day earlier"));
            bond.prior = Some(unbond.clone());
            txs.push(unbond);
        }
        chain.push(gen.next_block_paying(&key.address(), &txs, usize::from(short)));
    }
}

/// The staking state at the tip of `chain`, the blocks from height 1 on.
fn replay_staking(network: &Network, slash_analysis_window: u32, chain: &[Arc<Block>]) -> zebra_state::StakingReplay {
    let mut replay = zebra_state::StakingReplay::new(network.genesis_hash().0, &Default::default(), slash_analysis_window);
    for (i, block) in chain.iter().enumerate() {
        let block_at = |at: zebra_chain::block::Height| chain[at.0 as usize - 1].clone();
        replay
            .apply_block(network, zebra_chain::block::Height(i as u32 + 1), block, true, block_at)
            .expect("the generated chain replays");
    }
    replay
}

/// What `replay` says the bond `seed` names holds.
fn bond_holds(replay: &zebra_state::StakingReplay, seed: &[u8]) -> u64 {
    let key = BondKey(zebrad::crosslink::test_format::test_finalizer_key(seed).1 .0);
    u64::from(replay.bonds[&key].0.amount)
}

#[test]
fn crosslink_fuzz_directed_withdrawals_pay_what_the_bond_earned() {
    set_test_name(function_name!());
    let params = withdrawal_parameters();
    let (staking, sigma) = (params.staking, params.bc_confirmation_depth_sigma as u32);
    let network = regtest_network(&params);
    let mut c = directed_choices();
    let mut tf = TF::new(&params);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = bonded_start(&mut tf, network.clone());
    // The chain from height 1: the blocks `bonded_start` loaded, then every one loaded here.
    let mut chain: Vec<Arc<Block>> =
        generated_blocks(&tf.write_to_bytes()).into_iter().map(|(_, _, block)| Arc::new(block)).collect();

    // Every bond's heights are in a staking day: made in the first after the start, unbonded in the
    // next, at which every bond is older than the action delay.
    let n = 1 + c.below(6);
    let days = |c: &mut Choices, day: u32| day * staking.period + c.below(staking.day_window as usize) as u32;
    let mut bonds: Vec<WithdrawnBond> = (0..n)
        .map(|i| WithdrawnBond {
            seed: format!("crosslink fuzz withdrawn bond {i}").into_bytes(),
            made_at: days(&mut c, 1),
            unbonded_at: days(&mut c, 2),
            amount: 10u64.pow(2 + c.below(7) as u32),
            target: fuzz_finalizer(c.below(3)),
            prior: None,
        })
        .collect();
    let last_unbond = bonds.iter().map(|bond| bond.unbonded_at).max().expect("there is a bond");
    let rule = zcash_primitives::bft::WITHDRAWAL_FINALITY.expect("a withdrawal finality rule is selected");
    let required = bonds.iter().map(|bond| staking.withdrawal_required_finalized(rule, bond.unbonded_at)).max().expect("there is a bond");
    // An unbonding late in its day matures late in the next one, but still in it.
    let withdraw_from = (3 * staking.period).max(required + sigma + 2).max(last_unbond + staking.action_delay);
    let loaded = chain.len();
    mine_bonds(&mut gen, &mut chain, &mut bonds, withdraw_from - 1);
    for block in &chain[loaded..] {
        tf.push_instr_load_pow(block, 0);
    }

    let tail = &chain[required as usize..(required + sigma) as usize];
    let decision = next_signed_pos_at_round(&mut 0, &mut FatPointerToTFC::null(), tail, 0);
    push_decided_pos(&mut tf, &decision, 0);
    gen.next_block(&miner);
    chain.push(point_tip_at_bft(&mut gen, &decision.0.fat_ptr));
    tf.push_instr_load_pow(&gen.tip, 0);

    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        order.swap(i, c.below(i + 1));
    }
    while !order.is_empty() {
        // An unbonding bond earns nothing, so what it holds does not depend on when it withdraws.
        let replay = replay_staking(&network, staking.slash_analysis_window(), &chain);
        let holds = |i: usize| bond_holds(&replay, &bonds[i].seed);
        // At least enough at once that they all fit in the day.
        let at_once = (n.div_ceil(2) + c.below(n)).min(order.len());
        let now: Vec<usize> = order.drain(..at_once).collect();
        let upgrade = gen.next_upgrade();
        let withdraw = |i: usize, amount: u64| staking_tx_withdraw(upgrade, &bonds[i].seed, amount, 0, bonds[i].prior.as_ref().expect("unbonded"));
        if !c.unusual(64) {
            let i = now[c.below(now.len())];
            let right = holds(i);
            let wrong = match c.below(5) {
                0 => right + 1,
                1 => right - 1,
                2 => 0,
                3 => u64::MAX,
                _ => right + 1 + c.below(1 << 16) as u64,
            };
            let mut bad = gen.clone();
            bad.next_block_with_txs(&miner, &[withdraw(i, wrong)]);
            tf.push_instr_load_pow(&point_tip_at_bft(&mut bad, &decision.0.fat_ptr), SHOULD_FAIL);
        }
        let txs: Vec<_> = now.iter().map(|&i| withdraw(i, holds(i))).collect();
        gen.next_block_with_txs(&miner, &txs);
        chain.push(point_tip_at_bft(&mut gen, &decision.0.fat_ptr));
        tf.push_instr_load_pow(&gen.tip, 0);
        for i in now {
            let key = zebrad::crosslink::test_format::test_finalizer_key(&bonds[i].seed).1 .0;
            tf.push_instr_expect_bond(key, TF_BOND_ABSENT, TEST_STAKE_IGNORED, 0);
        }
    }
    push_staking_totals(&mut tf, &network, staking.slash_analysis_window(), &chain);
    tf.push_instr_expect_staking_replay_matches(0);
    test_bytes(tf.write_to_bytes());
}

// # Directed: withdrawals on two nodes that hold different TFCs (#513)
//
// Whether a block may withdraw a bond follows from the TFC its parent cites. One random chain, with
// random TFCs finalizing blocks around the unbondings, runs on two nodes. Each node gets each TFC at
// its own random time, always before the first block that cites it, so one often holds TFCs the
// other lacks. Both must take and refuse the same withdrawals.

/// The TFCs, citations and withdrawals of a two-node run, drawn before any block is built.
struct WithdrawalPlan {
    /// The height each TFC finalizes, increasing.
    snapshots: Vec<u32>,
    /// By step, the TFC its block cites.
    cites: Vec<Option<usize>>,
    /// By step, a bond to withdraw, and whether the block that does it is valid.
    offers: Vec<Option<(usize, bool)>>,
    /// By node and TFC, the step before whose block it arrives; the number of steps for never.
    arrivals: [Vec<usize>; 2],
}

impl WithdrawalPlan {
    fn draw(c: &mut Choices, required: &[u32], steps: usize) -> WithdrawalPlan {
        let lo = required.iter().min().expect("there is a bond") - 3;
        let hi = required.iter().max().expect("there is a bond") + 3;
        let mut snapshots: Vec<u32> = (0..2 + c.below(7)).map(|_| lo + c.below((hi - lo + 1) as usize) as u32).collect();
        snapshots.sort();
        snapshots.dedup();

        let (mut cites, mut offers) = (Vec::new(), Vec::new());
        let mut cited = None;
        let mut left: Vec<usize> = (0..required.len()).collect();
        for step in 0..steps {
            // The first block is a height too early to withdraw in.
            offers.push((step > 0 && !left.is_empty() && c.below(4) != 0).then(|| {
                let at = c.below(left.len());
                let valid = cited.is_some_and(|tfc: usize| snapshots[tfc] >= required[left[at]]);
                (if valid { left.swap_remove(at) } else { left[at] }, valid)
            }));
            if c.below(3) == 0 {
                let next = cited.map_or(0, |tfc| tfc + 1) + c.below(2);
                cited = Some(next.min(snapshots.len() - 1));
            }
            cites.push(cited);
        }

        let arrivals = [(); 2].map(|()| {
            let mut earliest = 0;
            (0..snapshots.len())
                .map(|tfc| {
                    let latest = cites.iter().position(|cite| *cite >= Some(tfc)).unwrap_or(steps);
                    earliest += c.below(latest - earliest + 1);
                    earliest
                })
                .collect()
        });
        WithdrawalPlan { snapshots, cites, offers, arrivals }
    }

    /// The withdrawals both nodes take while they hold different TFCs, and the ones both refuse
    /// while just one of them holds a TFC that finalizes far enough.
    fn told_apart(&self, required: &[u32]) -> (usize, usize) {
        let held = |node: usize, step: usize| self.arrivals[node].iter().filter(|&&arrival| arrival <= step).count();
        let (mut taken, mut refused) = (0, 0);
        for (step, offer) in self.offers.iter().enumerate() {
            let Some((bond, valid)) = *offer else { continue };
            let [a, b] = [0, 1].map(|node| held(node, step));
            let enough = |held: usize| self.snapshots[..held].iter().any(|&snapshot| snapshot >= required[bond]);
            taken += usize::from(valid && a != b);
            refused += usize::from(!valid && enough(a) != enough(b));
        }
        (taken, refused)
    }
}

#[test]
fn crosslink_fuzz_directed_nodes_holding_different_tfcs_judge_withdrawals_alike() {
    let params = withdrawal_parameters();
    let (staking, sigma) = (params.staking, params.bc_confirmation_depth_sigma as u32);
    let network = regtest_network(&params);
    let rule = zcash_primitives::bft::WITHDRAWAL_FINALITY.expect("a withdrawal finality rule is selected");
    let mut c = directed_choices();
    // Plans are redrawn until one is worth running, which can take more than 4096 bytes.
    let id = (0..4).fold(0, |id, _| id << 16 | c.below(1 << 16) as u64);
    let mut c = Choices::from_seed(id, 1 << 20);

    // Every bond is the supplied finalizer's, so its signature alone certifies every TFC.
    let target = fixture_finalizer(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes());
    let day =|c: &mut Choices, day: u32| day * staking.period + c.below(staking.day_window as usize) as u32;
    let mut bonds: Vec<WithdrawnBond> = (0..2 + c.below(5))
        .map(|i| WithdrawnBond {
            seed: format!("crosslink fuzz two-node bond {i}").into_bytes(),
            made_at: day(&mut c, 1),
            unbonded_at: day(&mut c, 2),
            amount: 10u64.pow(2 + c.below(7) as u32),
            target,
            prior: None,
        })
        .collect();
    let required: Vec<u32> = bonds.iter().map(|bond| staking.withdrawal_required_finalized(rule, bond.unbonded_at)).collect();
    // The first step's block is the last below the third staking day, by when every bond's action
    // delay has passed.
    let first = (3 * staking.period - 1).max(required.iter().max().expect("there is a bond") + 3 + sigma + 1);
    let steps = 6 + c.below((3 * staking.period + staking.day_window - first).min(30) as usize - 5);
    let plan = (0..2_000)
        .map(|_| WithdrawalPlan::draw(&mut c, &required, steps))
        .find(|plan| {
            let (taken, refused) = plan.told_apart(&required);
            taken >= 1 && refused >= 1
        })
        .expect("some plan has a withdrawal of each kind");

    let mut start = TF::new(&params);
    let mut gen = bonded_start(&mut start, network.clone());
    let mut chain: Vec<Arc<Block>> =
        generated_blocks(&start.write_to_bytes()).into_iter().map(|(_, _, block)| Arc::new(block)).collect();
    mine_bonds(&mut gen, &mut chain, &mut bonds, first);
    // An unbonding bond earns nothing, so what each holds stays the same until it is withdrawn.
    let replay = replay_staking(&network, staking.slash_analysis_window(), &chain);

    let (mut bft_height, mut parent) = (0, FatPointerToTFC::null());
    let tfcs: Vec<TFCAndFatPointerToItWrap> = plan
        .snapshots
        .iter()
        .map(|&snapshot| next_signed_pos_at_round(&mut bft_height, &mut parent, &chain[snapshot as usize..(snapshot + sigma) as usize], 0))
        .collect();

    // By step, the block that extends the chain, and a refused one offered before it.
    let miner = TestKey::new(b"crosslink test miner").address();
    let mut blocks: Vec<(Option<Arc<Block>>, Arc<Block>)> = Vec::new();
    for (cite, offer) in plan.cites.iter().zip(&plan.offers) {
        let cite = cite.map_or_else(FatPointerToTFC::null, |tfc| tfcs[tfc].0.fat_ptr.clone());
        let withdraw = offer.map(|(i, valid)| {
            let bond = &bonds[i];
            let prior = bond.prior.as_ref().expect("unbonded");
            (staking_tx_withdraw(gen.next_upgrade(), &bond.seed, bond_holds(&replay, &bond.seed), 0, prior), valid)
        });
        blocks.push(match withdraw {
            Some((tx, true)) => (None, cited_block(&mut gen, &miner, &[tx], &cite)),
            Some((tx, false)) => {
                let refused = cited_block(&mut gen.clone(), &miner, &[tx], &cite);
                (Some(refused), cited_block(&mut gen, &miner, &[], &cite))
            }
            None => (None, cited_block(&mut gen, &miner, &[], &cite)),
        });
    }

    let mut verdicts = Vec::new();
    for (node, arrivals) in plan.arrivals.iter().enumerate() {
        let mut tf = TF::new(&params);
        for block in &chain {
            tf.push_instr_load_pow(block, 0);
        }
        for (step, (refused, block)) in blocks.iter().enumerate() {
            for (tfc, _) in tfcs.iter().zip(arrivals).filter(|(_, &arrival)| arrival == step) {
                push_decided_pos(&mut tf, tfc, 0);
            }
            if let Some(refused) = refused {
                tf.push_instr_load_pow(refused, SHOULD_FAIL);
                tf.push_instr_expect_rejection_reason("withdrawal waits for finality", 0);
            }
            tf.push_instr_load_pow(block, 0);
            if let Some((bond, true)) = plan.offers[step] {
                let key = zebrad::crosslink::test_format::test_finalizer_key(&bonds[bond].seed).1 .0;
                tf.push_instr_expect_bond(key, TF_BOND_ABSENT, TEST_STAKE_IGNORED, 0);
            }
        }
        tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
        tf.push_instr_expect_staking_replay_matches(0);

        let file = fuzz_dir().join(format!("two-nodes-{id}-{node}.zeccltf"));
        std::fs::write(&file, tf.write_to_bytes()).expect("the node's file writes");
        let log = file.with_extension("log");
        let verdict = run_child(&[("CROSSLINK_FUZZ_FILE", file.display().to_string())], &log);
        eprintln!("node {node}, holding TFCs from steps {arrivals:?}: {verdict:?}, log {}", log.display());
        verdicts.push(verdict);
    }
    assert_eq!(verdicts, [Verdict::Pass, Verdict::Pass], "both nodes judge every withdrawal by the chain it extends");
}

/// How often the generator emits each kind of instruction (LOAD_POW and SUBMIT_TX by doorway), with
/// which outcome flag, over CROSSLINK_FUZZ_SEEDS (default 0..200), and how often a bond is
/// expected in each status. Runs no node: it shows whether a move's paths come up at all, and
/// whether its hard expectations are drowned out by ANY_OUTCOME.
#[test]
#[ignore]
fn crosslink_fuzz_census() {
    let seeds = std::env::var("CROSSLINK_FUZZ_SEEDS").unwrap_or_else(|_| "0..200".to_string());
    let (a, b) = seeds.split_once("..").expect("CROSSLINK_FUZZ_SEEDS is a..b");
    let (a, b): (u64, u64) = (a.parse().expect("seed range start"), b.parse().expect("seed range end"));
    let mut counts: std::collections::BTreeMap<(u8, u64, &str), usize> = Default::default();
    let mut bonds: std::collections::BTreeMap<u64, usize> = Default::default();
    let mut instrs_n = 0;
    for seed in a..b {
        let tf = TF::read_from_bytes(&generate(&mut Choices::from_seed(seed, 4096))).expect("a generated file reads");
        instrs_n += tf.instrs.len();
        for instr in &tf.instrs {
            let outcome = if instr.flags & ANY_OUTCOME != 0 {
                "any"
            } else if instr.flags & SHOULD_FAIL != 0 {
                "fail"
            } else {
                "pass"
            };
            let doorway = match instr.kind {
                TFInstr::LOAD_POW | TFInstr::SUBMIT_TX => instr.val[1],
                // 1: blocks lost, 2: a new node config, 3: both (which the generator never writes).
                TFInstr::RESTART => u64::from(instr.val[1] != 0) + 2 * u64::from(instr.data.size != 0),
                _ => 0,
            };
            *counts.entry((instr.kind as u8, doorway, outcome)).or_default() += 1;
            if instr.kind == TFInstr::EXPECT_BOND {
                *bonds.entry(instr.val[1]).or_default() += 1;
            }
        }
    }
    eprintln!("census over seeds {a}..{b}: {instrs_n} instructions");
    for ((kind, doorway, outcome), n) in &counts {
        eprintln!("  {:<32} {outcome:<4} {n}", format!("{} ({kind}.{doorway})", TFInstr::str_from_kind(u32::from(*kind))));
    }
    eprintln!("  EXPECT_BOND by status (0 active, 1 unbonding, 2 withdrawn, 255 absent): {bonds:?}");
}

// # The generator's own invariants
//
// These run no node. They read what `generate` writes over many seeds, so a mistake in the model
// fails here instead of turning up as a false finding in a campaign.

/// The seeds the generator checks read: CROSSLINK_FUZZ_SEEDS, or 0..200.
fn generator_seeds() -> std::ops::Range<u64> {
    let seeds = std::env::var("CROSSLINK_FUZZ_SEEDS").unwrap_or_else(|_| "0..200".to_string());
    let (a, b) = seeds.split_once("..").expect("CROSSLINK_FUZZ_SEEDS is a..b");
    a.parse().expect("seed range start")..b.parse().expect("seed range end")
}

/// The blocks of an input's LOAD_POWs that parse and have a height, with their flags.
fn generated_blocks(bytes: &[u8]) -> Vec<(u32, u32, Block)> {
    let tf = TF::read_from_bytes(bytes).expect("a generated file reads");
    tf.instrs
        .iter()
        .filter(|instr| instr.kind == TFInstr::LOAD_POW)
        .filter_map(|instr| {
            let block = Block::zcash_deserialize_with_signatures(instr.data_slice(bytes)).ok()?;
            Some((instr.flags, block.coinbase_height()?.0, block))
        })
        .collect()
}

/// The heights of the blocks in `bytes` that the input expects the node to take and that hold a
/// transaction made for another network upgrade than its coinbase carries.
fn blocks_under_another_upgrade(bytes: &[u8]) -> Vec<u32> {
    generated_blocks(bytes)
        .into_iter()
        .filter(|(flags, _, block)| {
            let upgrade = block.transactions[0].network_upgrade();
            *flags == 0 && block.transactions.iter().any(|tx| tx.network_upgrade() != upgrade)
        })
        .map(|(_, height, _)| height)
        .collect()
}

/// Whether the input mines a transaction again more than FINALIZED_BETWEEN blocks after it was
/// first mined, in a block the node must refuse.
fn replays_a_finalized_transaction(bytes: &[u8]) -> bool {
    let mut mined: std::collections::HashMap<zebra_chain::transaction::Hash, u32> = Default::default();
    let mut found = false;
    for (flags, height, block) in generated_blocks(bytes) {
        let txs = &block.transactions[1..];
        if flags == 0 {
            for tx in txs {
                mined.entry(tx.hash()).or_insert(height);
            }
        } else if flags == SHOULD_FAIL {
            found |= txs.iter().any(|tx| mined.get(&tx.hash()).is_some_and(|&first| height > first + FINALIZED_BETWEEN));
        }
    }
    found
}

/// The kinds of a bond's first spend, in the order of BOND_SPEND_KINDS.
const BOND_SPEND_KINDS: [&str; 4] = ["create in the chain", "create finalized", "spend undone by a reorg", "bond key refused"];

/// Which of BOND_SPEND_KINDS the input holds. A bond's first spend names the txid of its create:
/// in a block the node must take with the create still in the non-finalized chain, or with it
/// finalized, or one the tip then moves off, so the node undoes it; or a refused block whose
/// action spends the bond's key instead.
fn bond_spend_kinds(bytes: &[u8]) -> [bool; 4] {
    use std::collections::HashMap;

    let tf = TF::read_from_bytes(bytes).expect("a generated file reads");
    let mut parents: HashMap<BlockHash, (u32, BlockHash)> = HashMap::new();
    let mut creates: HashMap<BondKey, (TxId, u32)> = HashMap::new();
    let mut first_spends: Vec<(BlockHash, u32)> = Vec::new();
    let mut found = [false; 4];
    for instr in &tf.instrs {
        if instr.kind == TFInstr::EXPECT_POW_TIP {
            let Ok(tip) = <[u8; 32]>::try_from(instr.data_slice(bytes)) else { continue };
            let holds = |block: BlockHash, height: u32| {
                let mut at = BlockHash(tip);
                while let Some(&(h, parent)) = parents.get(&at) {
                    if h <= height {
                        break;
                    }
                    at = parent;
                }
                at == block
            };
            found[2] |= first_spends.iter().any(|&(block, height)| !holds(block, height));
            continue;
        }
        if instr.kind != TFInstr::LOAD_POW {
            continue;
        }
        let Ok(block) = Block::zcash_deserialize_with_signatures(instr.data_slice(bytes)) else { continue };
        let Some(height) = block.coinbase_height() else { continue };
        parents.insert(block.hash(), (height.0, block.header.previous_block_hash));
        for tx in &block.transactions[1..] {
            let Some(action) = tx.staking_action() else { continue };
            let key = action.bond_key();
            if !action.acts_on_existing_bond() {
                if instr.flags == 0 {
                    creates.entry(key).or_insert((TxId::from(tx.hash()), height.0));
                }
                continue;
            }
            match (instr.flags, action.spends(), creates.get(&key)) {
                (0, Some(spends), Some(&(created, at))) if spends == created => {
                    found[usize::from(height.0 > at + FINALIZED_BETWEEN)] = true;
                    first_spends.push((block.hash(), height.0));
                }
                (SHOULD_FAIL, Some(spends), Some(_)) if spends == TxId::from_bytes(key.0) => found[3] = true,
                _ => {}
            }
        }
    }
    found
}

/// Three checks of what `generate` writes, over the same seeds, each generated once, as
/// generating is nearly all of the cost (Orchard proofs). It replaces three tests, one per check:
/// - crosslink_fuzz_generator_expects_blocks_under_one_network_upgrade: every block an input
///   expects the node to take holds only transactions made for its height's network upgrade,
///   which its coinbase carries;
/// - crosslink_fuzz_generator_replays_finalized_transactions: at least 5 inputs mine a
///   transaction again more than FINALIZED_BETWEEN blocks after it was first mined, in a block
///   the node must refuse;
/// - crosslink_fuzz_generator_spends_bonds_from_their_create: at least 10 inputs hold each kind of
///   a bond's first spend (BOND_SPEND_KINDS).
/// Every check runs to the end, and a failure names each check that failed, with the seeds that
/// fail it or the seeds it counted.
#[test]
fn crosslink_fuzz_generator_checks() {
    let mut other_upgrade: Vec<(u64, u32)> = Vec::new();
    let mut replaying: Vec<u64> = Vec::new();
    let mut spending: [Vec<u64>; 4] = Default::default();
    for seed in generator_seeds() {
        let bytes = generate(&mut Choices::from_seed(seed, 4096));
        other_upgrade.extend(blocks_under_another_upgrade(&bytes).into_iter().map(|height| (seed, height)));
        if replays_a_finalized_transaction(&bytes) {
            replaying.push(seed);
        }
        for (seeds, found) in spending.iter_mut().zip(bond_spend_kinds(&bytes)) {
            if found {
                seeds.push(seed);
            }
        }
    }

    let counts: Vec<String> = BOND_SPEND_KINDS.iter().zip(&spending).map(|(kind, seeds)| format!("{kind}: {}", seeds.len())).collect();
    eprintln!("{} inputs replay a finalized transaction in a block the node must refuse", replaying.len());
    eprintln!("inputs with a bond's first spend: {}", counts.join(", "));
    let mut failed = Vec::new();
    if !other_upgrade.is_empty() {
        failed.push(format!(
            "expects_blocks_under_one_network_upgrade: blocks expected valid with a transaction from another \
             network upgrade, as (seed, height): {other_upgrade:?}"
        ));
    }
    if replaying.len() < 5 {
        failed.push(format!(
            "replays_finalized_transactions: only {} inputs replay a finalized transaction in a block the node \
             must refuse, seeds {replaying:?}",
            replaying.len()
        ));
    }
    if spending.iter().any(|seeds| seeds.len() < 10) {
        let seeds: Vec<String> = BOND_SPEND_KINDS.iter().zip(&spending).map(|(kind, seeds)| format!("{kind}: {seeds:?}")).collect();
        failed.push(format!(
            "spends_bonds_from_their_create: too few inputs with a bond's first spend: {}; by seed: {}",
            counts.join(", "),
            seeds.join("; ")
        ));
    }
    assert!(failed.is_empty(), "generator checks failed:\n{}", failed.join("\n"));
}

/// The generator builds its coinbases directly (`BlockGen::fast_coinbase`) rather than through
/// the production builder, which is far slower: the two must be the same bytes, on the networks
/// the fuzzer and the scenes run, across their upgrades, for the miners they use.
#[test]
fn fast_coinbase_is_the_builders() {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;
    let networks = [
        test_network(&BFT_ROUNDS_PARAMETERS, ""),
        regtest_network(&HARNESS_PARAMETERS),
        test_network(&HARNESS_PARAMETERS, &node_config_with_activation_heights(ConfiguredActivationHeights {
            nu6_2: Some(1),
            nu6_3: Some(5),
            ..Default::default()
        })),
    ];
    let miners = [
        TestKey::new(b"crosslink test miner").address(),
        Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([0x81; 20])),
    ];
    for network in &networks {
        for height in [1u32, 2, 3, 4, 5, 6, 7, 8, 16, 111, 112, 256, 10_000, 55_295, 55_296, 165_000, 189_000] {
            for miner in &miners {
                for fee in [0i64, 12_345] {
                    let height = BlockHeight(height);
                    let fee = zebra_chain::amount::Amount::try_from(fee).expect("a small fee");
                    let Some(fast) = BlockGen::fast_coinbase(network, miner, height, fee) else {
                        // Every miner here is transparent and no coinbase pays anyone else.
                        assert!(NetworkUpgrade::current(network, height) < NetworkUpgrade::Nu6_3, "height {} was not built directly on {network:?}", height.0);
                        continue;
                    };
                    let builder = BlockGen::builder_coinbase(network, miner, height, fee);
                    assert_eq!(
                        hex::encode(fast.zcash_serialize_to_vec().expect("serializes")),
                        hex::encode(builder.zcash_serialize_to_vec().expect("serializes")),
                        "the coinbase at height {} differs from the builder's on {network:?}",
                        height.0,
                    );
                }
            }
        }
    }
}

/// A fork's block whose parent has not arrived is held, and committed once the parent comes over
/// STP: the fork, now longer, becomes the best chain. The parent's verdict comes as it commits,
/// before the child does in the same pass, so the tip is checked only once the sync loop has
/// finished that pass (`sync_settle`); fuzz seed 37 in race mode read it in between.
#[test]
fn crosslink_fuzz_directed_a_forks_block_waits_for_its_parent_over_stp() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let mut fork = gen.clone();
    let main_2 = gen.next_block(&miner);
    tf.push_instr_load_pow(&main_2, 0);
    let other = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([0x81; 20]));
    let fork_2 = fork.next_block(&other);
    let fork_3 = fork.next_block(&other);
    tf.push_instr_load_pow(&fork_3, SHOULD_DEFER);
    tf.push_instr_recv_pow(&fork_2, 2, 0);
    tf.push_instr_expect_pow_tip(&fork_3.hash(), 0);
    test_bytes(tf.write_to_bytes());
}
