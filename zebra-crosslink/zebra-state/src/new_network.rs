//! Crosslink peer sync.
//!
//! The types and the tick loop here are documented by the comments next to them. The
//! crate-level `missing_docs` lint is silenced for this module rather than repeated on
//! every field of the packet and peer structs.
//!
//! `dbg_panic!` and `kill!` abort only in debug builds. The statement after them is the
//! release path, so it is not dead code.
#![allow(missing_docs, unreachable_code)]

const DUMP_NEAR_TIP_CHAINS: bool = 1 == 0;

use std::collections::{HashMap, HashSet};

use peer_networking::{
    initial_peer, InitialPeer, PeerAction, PeerManager, PeerProtocol, CRYPTO_MAGIC,
    CAPABILITY_CERTIFICATE_PROOFS, CAPABILITY_FLYCLIENT, PACKET_TYPE_HELLO,
    PACKET_TYPE_PEER_ADDRESS_LIST, PACKET_TYPE_TRY_HOLE_PUNCH,
    PACKET_TYPE_WANT_HOLE_PUNCH, PROTOCOL_VERSION,
};
pub use peer_networking::{
    address_bucket, PeerOrigin, RecentPeerAddress, MAX_ADDRESSES_PER_SENDER,
    MAX_ALLEGED_ADDRESS_MAP_STORAGE_SIZE, MAX_PEERS_PER_BUCKET, MAX_RECENT_ADDRESS_MAP_STORAGE_SIZE,
    MAX_RECENT_BUCKETS, MAX_SENDER_BUCKETS,
};
use rand::{seq::SliceRandom, RngExt};
use static_assertions::const_assert;

use zebra_chain::block::{self, Block, Hash, Height};
use zebra_chain::serialization::ZcashSerialize;

use tenderlink::stp::*;
use tenderlink::native_sockets::*;
use tenderlink::transport::{
    application_id, service_connections, Channel, Consumer, NetworkThreadPush, SharedTransport,
    TransportLimits,
};
use tenderlink::{SliceWrite, SliceRead};
use tenderlink::{dbg_panic, dbg_verify};

mod checkpoint;
pub mod bft;
pub mod bft_sync;
#[cfg(test)]
mod kat_tests;
pub mod tx_relay;
mod relay_tip;
mod block_observation;
mod public_peers;
mod recovery;
mod tx_relay_bridge;
mod tx_relay_state;
pub use tx_relay_state::STRIKE_BACKOFF_MIN as TX_RELAY_STRIKE_BACKOFF_MIN;
pub mod fin;
pub mod flyclient;
pub mod proof_program;
pub mod proof_sync;
mod proof_threads;
pub mod certificate_sync;
pub mod signing_image;
mod serialized_blocks;
use checkpoint::Checkpoint;
use serialized_blocks::SerializedBlocks;

// ---------------------------------------------------------------------------
// NewNet packet types // @Todo: share common messages/code with Tenderlink
// ---------------------------------------------------------------------------

const JUMBO_FRAG_SIZE: usize = max_single_datagram_message_size(CRYPTO_MAGIC).unwrap();

// Base-family message types (see `tenderlink::transport::MESSAGE_FAMILY_BASE`). 0x00..=0x3F
// is the base protocol, which does not depend on BFT; 0x40..=0x7F holds Crosslink's extensions
// to it, which a node without BFT ignores. Both are handled by this sync loop.
const PACKET_TYPE_STATUS:            u8 = 0x01;
const PACKET_TYPE_BLOCK_CHUNK:       u8 = 0x02;
const PACKET_TYPE_BLOCK_REQ:         u8 = 0x03;
// Transaction relay (`tx_relay`); 0x0C..=0x0F reserved for it too.
const PACKET_TYPE_TX_STATUS:         u8 = 0x08;
const PACKET_TYPE_TX_REQ:            u8 = 0x09;
const PACKET_TYPE_TX:                u8 = 0x0A;
const PACKET_TYPE_MEMPOOL_REQ:       u8 = 0x0B;

/// Control-channel bytes a transaction status leaves free for PoW's status and requests.
const TX_STATUS_CONTROL_HEADROOM: u64 = 32 << 10;

const PACKET_TYPE_CROSSLINK_FIRST:   u8 = 0x40;
const PACKET_TYPE_BFT_STATUS:        u8 = 0x40;
const PACKET_TYPE_BFT_REQ:           u8 = 0x41;
const PACKET_TYPE_BFT_DECISIONS:     u8 = 0x42;
const PACKET_TYPE_FLY_PROOF_REQ:     u8 = 0x45;
const PACKET_TYPE_FLY_PROOF:         u8 = 0x46;
const PACKET_TYPE_CERT_PROOF_REQ:    u8 = 0x47;
const PACKET_TYPE_CERT_PROOF:        u8 = 0x48;
const PACKET_TYPE_BFT_REQ_WITHOUT_SIGNATURES:       u8 = 0x49;
const PACKET_TYPE_BFT_DECISIONS_WITHOUT_SIGNATURES: u8 = 0x4A;
const PACKET_TYPE_CERT_SIGNATURES_REQ:              u8 = 0x4B;
const PACKET_TYPE_CERT_SIGNATURES:                  u8 = 0x4C;
const PACKET_TYPE_CERT_LINES_REQ:    u8 = 0x4D;
const PACKET_TYPE_CERT_LINES:        u8 = 0x4E;
const_assert!(PACKET_TYPE_BFT_DECISIONS >= PACKET_TYPE_CROSSLINK_FIRST);
const_assert!(PACKET_TYPE_CERT_LINES & tenderlink::transport::MESSAGE_FAMILY_MASK == tenderlink::transport::MESSAGE_FAMILY_BASE);

/// Process-local identities for observed native history sessions. Raw transport
/// identities and packet bodies remain private, and disconnected entries are dropped.
#[derive(Default)]
struct NativeHistoryObservations {
    sessions: HashMap<ConnectionKey, ([u8; 64], u64)>,
    next: u64,
}

impl NativeHistoryObservations {
    fn record<'a>(
        &mut self,
        event: &'static str,
        connections: &[(STPAddress, [u8; 64])],
        packets: impl IntoIterator<Item = &'a (ConnectionKey, Vec<u8>)>,
    ) {
        use sha2::{Digest, Sha256};

        if !network_trace::finality::feedback_enabled() {
            return;
        }
        self.sessions.retain(|key, (epoch, _)| connections.iter().any(|(address, current)| {
            address.connection_key() == *key && *current == *epoch
        }));
        for (key, packet) in packets {
            let Some(&kind) = packet.first() else { continue };
            if !matches!(kind, PACKET_TYPE_BFT_STATUS | PACKET_TYPE_BFT_REQ | PACKET_TYPE_BFT_DECISIONS) {
                continue;
            }
            let Some((_, epoch)) = connections.iter().find(|(address, _)| address.connection_key() == *key) else {
                continue;
            };
            let session = match self.sessions.get(key) {
                Some((_, ordinal)) => *ordinal,
                None => {
                    let Some(next) = self.next.checked_add(1) else { return };
                    self.next = next;
                    self.sessions.insert(*key, (*epoch, next));
                    next
                }
            };
            // All JSON fields are numbers or a fixed-size hexadecimal digest.
            network_trace::finality::feedback(|| format!(
                "{event} {{\"session\":{session},\"type\":{kind},\"bytes\":{},\"digest\":\"{}\"}}",
                packet.len(), hex::encode(Sha256::digest(packet)),
            ));
        }
    }
}

// Indexed by the whole type byte, so every byte has an entry.
#[allow(dead_code)] // looked up by the commented packet-type log in the recv loop
const PACKET_TYPE_NAMES: [&str; 256] = {
    let mut names = ["<UNKNOWN>"; 256];
    names[PACKET_TYPE_STATUS            as usize] = "STATUS";
    names[PACKET_TYPE_BLOCK_CHUNK       as usize] = "BLOCK_CHUNK";
    names[PACKET_TYPE_BLOCK_REQ         as usize] = "BLOCK_REQ";
    names[PACKET_TYPE_PEER_ADDRESS_LIST as usize] = "PEER_ADDRESS_LIST";
    names[PACKET_TYPE_WANT_HOLE_PUNCH   as usize] = "WANT_HOLE_PUNCH";
    names[PACKET_TYPE_TRY_HOLE_PUNCH    as usize] = "TRY_HOLE_PUNCH";
    names[PACKET_TYPE_HELLO             as usize] = "HELLO";
    names[PACKET_TYPE_TX_STATUS         as usize] = "TX_STATUS";
    names[PACKET_TYPE_TX_REQ            as usize] = "TX_REQ";
    names[PACKET_TYPE_TX                as usize] = "TX";
    names[PACKET_TYPE_MEMPOOL_REQ       as usize] = "MEMPOOL_REQ";
    names[PACKET_TYPE_BFT_STATUS        as usize] = "BFT_STATUS";
    names[PACKET_TYPE_BFT_REQ           as usize] = "BFT_REQ";
    names[PACKET_TYPE_BFT_DECISIONS     as usize] = "BFT_DECISIONS";
    names[PACKET_TYPE_FLY_PROOF_REQ     as usize] = "FLY_PROOF_REQ";
    names[PACKET_TYPE_FLY_PROOF         as usize] = "FLY_PROOF";
    names[PACKET_TYPE_CERT_PROOF_REQ    as usize] = "CERT_PROOF_REQ";
    names[PACKET_TYPE_CERT_PROOF        as usize] = "CERT_PROOF";
    names[PACKET_TYPE_BFT_REQ_WITHOUT_SIGNATURES       as usize] = "BFT_REQ_WITHOUT_SIGNATURES";
    names[PACKET_TYPE_BFT_DECISIONS_WITHOUT_SIGNATURES as usize] = "BFT_DECISIONS_WITHOUT_SIGNATURES";
    names[PACKET_TYPE_CERT_SIGNATURES_REQ              as usize] = "CERT_SIGNATURES_REQ";
    names[PACKET_TYPE_CERT_SIGNATURES                  as usize] = "CERT_SIGNATURES";
    names[PACKET_TYPE_CERT_LINES_REQ    as usize] = "CERT_LINES_REQ";
    names[PACKET_TYPE_CERT_LINES        as usize] = "CERT_LINES";
    names
};
#[allow(dead_code)] // looked up by the commented packet-type log in the recv loop
fn packet_name_from_type(packet_type: u8) -> &'static str {
    PACKET_TYPE_NAMES[packet_type as usize]
}


const PACKET_STATUS_MAX_HASHES: usize = 400; // @Lazy: gives room for 300 hashes plus room for 200 run metadatas
const PACKET_STATUS_MAX_SIZE:   usize = ((PACKET_STATUS_MAX_HASHES * 32 + JUMBO_FRAG_SIZE - 1) / JUMBO_FRAG_SIZE) * JUMBO_FRAG_SIZE; // @Cleanup @Lazy.

const DOWNLOAD_UNMODIFIED_TIMEOUT_DUR: std::time::Duration = std::time::Duration::from_secs(8);

// How long a block a peer served us that failed verification goes unrequested. The wait doubles
// with each repeat failure of the same hash, up to the max.
const REJECTED_BLOCK_BACKOFF_MIN: std::time::Duration = std::time::Duration::from_secs(1);
const REJECTED_BLOCK_BACKOFF_MAX: std::time::Duration = std::time::Duration::from_secs(64);

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PacketHashTreeHdr {
    pub tip_height: u32,
    pub finalized_height: u32,
    pub hashes_start_offset: u16, // we will never want >16384 branches in one status... that's a bushy tip
    // [PacketHashBranch]
    // [Hash] @ hashes_start_offset
}
impl SliceWrite for PacketHashTreeHdr {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.tip_height.write_to(&mut buf[o..]);
        o += self.finalized_height.write_to(&mut buf[o..]);
        o += self.hashes_start_offset.write_to(&mut buf[o..]);
        o
    }
}
impl SliceRead for PacketHashTreeHdr {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(Self {
            tip_height:          dbg_verify(u32::read_from(buf))?,
            finalized_height:    dbg_verify(u32::read_from(buf))?,
            hashes_start_offset: dbg_verify(u16::read_from(buf))?,
        })
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PacketHashBranch {
    pub parent_hash_idx: u16,
    // start index is implicit from sequential cursor (the end index of the previous branch)
    pub branch_end_idx: u16,
    // if parent_hash_idx == cursor, there's a parent_height: u32
}
impl SliceWrite for PacketHashBranch {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.parent_hash_idx.write_to(&mut buf[o..]);
        o += self.branch_end_idx.write_to(&mut buf[o..]);
        o
    }
}
impl SliceRead for PacketHashBranch {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(PacketHashBranch {
            parent_hash_idx: dbg_verify(u16::read_from(buf))?,
            branch_end_idx:  dbg_verify(u16::read_from(buf))?,
        })
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShadowBlock {
    pub this_hash:   Hash,
    pub parent_hash: Hash,
    pub this_height: u32,
    // TODO: work
}
impl ShadowBlock {
    fn work(&self) -> u128 {
        1 // @Hack, not @Prod
    }
}

impl Default for ShadowBlock {
    fn default() -> Self { Self { this_hash: Hash([0u8; 32]), parent_hash: Hash([0u8; 32]), this_height: 0 } }
}

pub fn print_shadow_block_slice(indent_start_h: u32, blocks: &[ShadowBlock], bytes_n: usize) {
    if let Some(first) = blocks.first() {
        let hashes = blocks.iter().map(|block| block.this_hash);
        tracing::debug!(name: "sync.shadow_chain", base_height = indent_start_h, height = first.this_height,
            parent = %first.parent_hash, hashes = %short_hashes(hashes, bytes_n));
    }
}

fn short_hashes(hashes: impl Iterator<Item = Hash>, bytes_n: usize) -> String {
    hashes.map(|hash| hex::encode(&hash.0[..bytes_n.min(hash.0.len())])).collect::<Vec<_>>().join(",")
}

pub fn print_hash_slice(indent_start_h: u32, h: u32, parent: Option<Hash>, hashes: &[Hash], bytes_n: usize) {
    tracing::debug!(name: "sync.hash_slice", base_height = indent_start_h, height = h,
        ?parent, hashes = %short_hashes(hashes.iter().copied(), bytes_n));
}

pub fn print_shadow_block_intersection(a: &[ShadowBlock], b: &[ShadowBlock], bytes_n: usize) {
    if let (Some(first_a), Some(first_b)) = (a.first(), b.first()) {
        let min = first_a.this_height.min(first_b.this_height);
        print_shadow_block_slice(min, a, bytes_n);
        print_shadow_block_slice(min, chain_intersect_prefix(a, b), bytes_n);
        print_shadow_block_slice(min, b, bytes_n);
    }
}

/// How many heights below its tip the node's near-tip chains reach. A peer's branch is downloaded
/// only where it links into them, so a block whose parent is below them is never requested.
pub const NEAR_TIP_CHAIN_LEN: u32 = 100;

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NearTipChain {
    pub work: u128,
    pub blocks: Vec<ShadowBlock>, // TODO: circular buffer tracking behind tip (N.B. tip not necessarily being longest means that buffers must have independent start points)
}
impl NearTipChain {
    pub fn push_block(&mut self, block: ShadowBlock) -> usize {
        while self.blocks.len() >= NEAR_TIP_CHAIN_LEN as usize {
            self.blocks.remove(0);
        }
        self.work += block.work();
        self.blocks.push(block);
        self.blocks.len()-1
    }
}

/// Parallel chain branches, as they go on the wire in a STATUS packet.
///
/// Transient: built on demand by `near_tip_chains_from_state()` out of the NonFinalizedState
/// plus a tail of the finalized best chain, and dropped again the same tick. Nothing maintains
/// it incrementally, so it cannot drift from what the node actually has.
///
/// Not the same shape as NonFinalizedState: that one is rooted at the finalized tip, and this
/// deliberately reaches past it so peers that are behind us have something to attach to.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NearTipChains {
    pub finalized_height: u32,
    pub chains: Vec<NearTipChain>, // @Todo: should we cap max chains tracked? (we could make everything fixed size!!)
}
impl NearTipChains {
    /// Height of *best* chain, which is probably, but not necessarily, the longest chain
    pub fn tip_height(&self) -> Option<u32> {
        let chain = self.chains.get(0)?;
        let block = chain.blocks.get(chain.blocks.len() - 1)?;
        Some(block.this_height)
    }

    pub fn min_packet_size() -> usize {
        let mut buf     = [0u8; 128];
        let hdr_len = PacketHashTreeHdr::default()            .write_to(&mut buf[..]);
        let run_len = PacketHashBranch ::default()            .write_to(&mut buf[..]);
        let hgt_len = ShadowBlock      ::default().this_height.write_to(&mut buf[..]);
        let     hsh_len = 32;
        let     min_len = hdr_len
                        + (run_len + hgt_len)
                        + (NEAR_TIP_CHAIN_LEN as usize + 1) * hsh_len;
        min_len
    }

    pub fn push_chain_unchecked(&mut self, blocks: Vec<ShadowBlock>) -> usize {
        let mut work = 0;
        for block in &blocks {
            work += block.work();
        }
        self.chains.push(NearTipChain { work, blocks });
        self.chains.len()-1
    }


    pub fn push_blocks(&mut self, blocks: &[ShadowBlock]) {
        if blocks.len() == 0 {
            return;
        }

        for block in blocks {
            let mut found = None;
            // find chain on which the parent lives (ideally as the last item)
            for (chain_idx, chain) in self.chains.iter().enumerate() {
                if let Some(parent_idx) = chain.blocks.iter().position(|b| b.this_hash == block.parent_hash) {
                    found = Some((chain_idx, parent_idx));
                    if parent_idx == chain.blocks.len()-1 {
                        break; // TODO (perf): I think we can unconditionally break on found, but I'd need to double-check invariants
                    }
                }
            }

            let chain_idx = if let Some((chain_idx, parent_idx)) = found {
                let blocks = &self.chains[chain_idx].blocks;
                if parent_idx != blocks.len()-1 {
                    self.push_chain_unchecked(blocks[..parent_idx+1].to_vec())
                } else {
                    chain_idx
                }
            } else {
                self.push_chain_unchecked(Vec::new())
            };

            self.chains[chain_idx].push_block(*block);
        }

        self.chains.sort_by_key(|ch| std::cmp::Reverse(ch.work)); // ensure the new chain is BC if it should be

        let bc_tip_height = self.tip_height().expect("early-outed if there were no blocks");
        self.chains.retain_mut(|chain| {
            debug_assert!(chain.blocks.len() > 0, "should have been removed if empty");
            while chain.blocks[0].this_height < bc_tip_height.saturating_sub(NEAR_TIP_CHAIN_LEN) {
                chain.blocks.remove(0);
                if chain.blocks.len() == 0 {
                    return false;
                }
            }
            true
        });

        self.chains.sort_by_key(|ch| std::cmp::Reverse(ch.work));
    }

    /// 0 print_bytes => no print, otherwise it's the number of bytes to print from the hashes
    fn roundtrip_to_branches(&self, max_size: usize, hash_bytes_n: usize) {
        if hash_bytes_n > 0 {
            let mut min_h = u32::MAX;
            for chain in &self.chains {
                min_h = min_h.min(chain.blocks[0].this_height);
            }
            if DUMP_NEAR_TIP_CHAINS { tracing::debug!(name: "sync.chain_count", count = self.chains.len()); }
            for chain in &self.chains {
                print_shadow_block_slice(min_h, &chain.blocks, hash_bytes_n);
            }
        }

        let buf = &mut [0u8; PACKET_STATUS_MAX_SIZE][..max_size];
        let res = self.write_to(buf, None);
        debug_assert!(res > 0, "failed to write packet");

        let branches = NearTipBranches::read_from(&mut &buf[..res]).unwrap();
        if hash_bytes_n > 0 {
            if DUMP_NEAR_TIP_CHAINS { tracing::debug!(name: "sync.branch_count", count = branches.branches.len()); }
            branches.dump(hash_bytes_n);
        }
    }
}

impl NearTipChains {
    // currently assumes each block arrives after its parent
    fn write_to(&self, buf: &mut [u8], tip_height_override: Option<u32>) -> usize {
        { // Manually, at runtime, compute the min len for this function. Awful! Also, @Volatile. Fun.
            let min_len = NearTipChains::min_packet_size();
            assert!(buf.len() >= min_len, "NearTipChains::write_to() needs at least enough room for one best-chain run of {} hashes (i.e., >= {min_len} bytes).", NEAR_TIP_CHAIN_LEN + 1);
        }

        // doing parallel chains (redundantly keeping shared prefixes)
        // ALT: index tree in single buffer

        let tip_height = tip_height_override.unwrap_or(self.tip_height().expect("programmer error: should be non-empty"));
        let finalized_height = self.finalized_height;
        assert!(finalized_height <= tip_height);

        let mut runs = Vec::<(PacketHashBranch, u32, usize)>::new();
        let mut hashes = Vec::<Hash>::new();

        //         0 1 2 3 4 5 6 7 8 9 a b c d
        // hashes: a b c i j k l m n d e f g h
        // runs:   (0,9), (2, e)

        for chain in &self.chains {
            assert!(chain.blocks.len() > 0);

            let (parent_idx_into_hashes, base_idx_into_chain) = 'found: {
                // find the newest block with a parent that was already serialized
                for (chain_idx, block) in chain.blocks.iter().enumerate().rev() {
                    if let Some(i) = hashes.iter().rposition(|hash| *hash == block.parent_hash) {
                        break 'found (i, chain_idx);
                    }
                }

                // no blocks found with a parent contained in the serialized hashes; start a new tree
                hashes.push(chain.blocks[0].parent_hash);
                (hashes.len()-1, 0)
            };
            let start_idx = hashes.len();
            let base_height = chain.blocks[base_idx_into_chain].this_height;

            for chain_idx in base_idx_into_chain..chain.blocks.len() {
                hashes.push(chain.blocks[chain_idx].this_hash);
            }

            let branch = PacketHashBranch {
                parent_hash_idx: parent_idx_into_hashes.try_into().unwrap(),
                branch_end_idx: hashes.len().try_into().unwrap(),
            };
            runs.push((branch, base_height, start_idx));
        }

        if false { // @Dev @Debug
            let mut min_h = u32::MAX;
            for run in &runs {
                min_h = min_h.min(run.1);
            }
            for (i, run) in runs.iter().enumerate() {
                tracing::debug!(name: "sync.branch_run", index = i);
                print_hash_slice(min_h, run.1, Some(hashes[run.0.parent_hash_idx as usize]), &hashes[run.2..run.0.branch_end_idx as usize], 1);
            }
        }


        // packet size = sizeof(hdr + 2 runs) + 0xa hashes [0, 1]
        //                                     0 1 2 3 4 5 6 7 8 9 a b c d
        // tip, offset_of(a), (0,9), (2, 0xa), a b c i j k l m n d - - - -
        let mut hdr = PacketHashTreeHdr {
            tip_height,
            finalized_height,
            hashes_start_offset: 0, // fixed up
        };

        // TODO (perf): merge into loop above
        let mut o      = hdr.write_to(&mut buf[..]);
        let mut hash_c = 0usize;
        for (mut branch, height, _fork_idx) in &runs {
            let disconnected = usize::from(branch.parent_hash_idx) == hash_c;

            let hashes_start_if_last = o + std::mem::size_of_val(&branch) + disconnected as usize * std::mem::size_of_val(&height);

            let run_bgn_if_last = hashes_start_if_last + (hash_c                         * 32);
            let run_end_if_last = hashes_start_if_last + (branch.branch_end_idx as usize * 32);

            if run_bgn_if_last + ((disconnected as usize + 1) * 32) > buf.len() {
                // wouldn't be able to fit even one more this_hash in, no point in starting another run
                break;
            }

            if run_end_if_last > buf.len() {
                let rem_size = buf.len() - run_bgn_if_last;
                let rem_hashes = rem_size / 32;
                branch.branch_end_idx = (hash_c + rem_hashes).try_into().unwrap();
                assert!(branch.branch_end_idx as usize <= hashes.len());
            }

            // write (parent, end)
            o += branch.write_to(&mut buf[o..]);
            if disconnected {
                // write height, so we will have written (parent, end, height)
                o += height.write_to(&mut buf[o..]);
            }
            hash_c = branch.branch_end_idx.into();
        }

        hdr.hashes_start_offset = o.try_into().unwrap();
        _ = hdr.write_to(&mut buf[..]); // fixup initial header

        for hash in &hashes[..hash_c] {
            o += hash.0.write_to(&mut buf[o..])
        }

        o
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct NearTipBranches {
    tip_height: u32,
    finalized_height: u32,
    branches: Vec<Vec<ShadowBlock>>,
}
impl NearTipBranches {
    pub fn dump(&self, hash_bytes_n: usize) {
        if hash_bytes_n > 0 {
            let mut min_h = u32::MAX;
            for blocks in &self.branches {
                min_h = min_h.min(blocks[0].this_height);
            }
            for blocks in &self.branches {
                print_shadow_block_slice(min_h, blocks, hash_bytes_n);
            }
        }
    }
}
impl SliceRead for NearTipBranches {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        let full_buf = *buf;
        let hdr = dbg_verify(PacketHashTreeHdr::read_from(buf))?;
        let hdr_len = full_buf.len() - buf.len(); // @Todo: better way to do this.
        let hashes_start = hdr.hashes_start_offset as usize;
        if hashes_start < hdr_len || hashes_start > full_buf.len() {
            tracing::debug!(name: "network.invalid_hash_tree", reason = "hashes start offset");
            dbg_panic!("received invalid Hash Tree packet (hashes start offset)");
            return None;
        }
        *buf = &buf[..hashes_start - hdr_len];
        let buf_hashes: &mut &[u8] = &mut &full_buf[hashes_start..];
        let mut branches: Vec<Vec<ShadowBlock>> = Vec::new();

        let mut hash_c = 0usize;
        // The height of a block on each of the `hash_c` hashes read so far.
        let mut child_heights: Vec<u32> = Vec::new();
        while buf.len() > 0 {
            let (parent_i, end_i) = {
                let branch = dbg_verify(PacketHashBranch::read_from(buf))?;
                (branch.parent_hash_idx as usize, branch.branch_end_idx as usize)
            };
            if end_i.saturating_mul(32) > buf_hashes.len() {
                tracing::debug!(name: "network.invalid_hash_tree", reason = "branch end");
                dbg_panic!("received invalid Hash Tree packet (branch end)");
                return None;
            }
            if parent_i.saturating_add(1).saturating_mul(32) > buf_hashes.len() {
                tracing::debug!(name: "network.invalid_hash_tree", reason = "parent hash");
                dbg_panic!("received invalid Hash Tree packet (parent hash)");
                return None;
            }

            let mut parent_hash = Hash([0u8; 32]);
            parent_hash.0.copy_from_slice(&buf_hashes[parent_i * 32..(parent_i+1) * 32]);

            let bgn_height = if parent_i > hash_c {
                dbg_panic!("parent_i > hash_c, this is malformed! Parent_i: {parent_i}, hash_c: {hash_c}");
                return None; // deciding this is malformed for now...
            } else if parent_i == hash_c {
                hash_c += 1;
                let height = dbg_verify(u32::read_from(buf))?;
                child_heights.push(height);
                height
            } else {
                child_heights[parent_i]
            };

            if end_i <= hash_c { // zero-length branch or otherwise somehow precedes the current cursor
                dbg_panic!("Zero-length branch/somehow precedes current cursor! Hash_c: {hash_c}, end: {end_i}");
                return None;
            }

            let branch_hashes_n = end_i - hash_c;
            debug_assert!(branch_hashes_n < u32::MAX as usize, "more blocks in a branch than could be in a blockchain with 32-bit height values");

            let _end_height = dbg_verify(bgn_height.checked_add((end_i - hash_c) as u32))?;

            let mut branch_blocks = Vec::with_capacity(branch_hashes_n);

            // We NEED to bounds check all the heights in this chain branch.
            // This means we can later increment heights by 1 without checking.
            let _ = dbg_verify(bgn_height.checked_add(dbg_verify(branch_hashes_n.try_into().ok())?))?;

            for i in hash_c..end_i {
                let mut this_hash = Hash([0u8; 32]);
                this_hash.0.copy_from_slice(&buf_hashes[i*32 .. (i+1)*32]);

                let this_height = bgn_height + (i - hash_c) as u32;
                branch_blocks.push(ShadowBlock { parent_hash, this_hash, this_height });
                child_heights.push(this_height + 1);
                parent_hash = this_hash;
            }

            hash_c = end_i;

            debug_assert!(branch_blocks.len() > 0, "should not have been able to be empty");
            branches.push(branch_blocks);
        }

        Some(Self { tip_height: hdr.tip_height, finalized_height: hdr.finalized_height, branches })
    }
}


fn max_shared_height_with_tree(their_tree: &NearTipBranches, blocks: &[ShadowBlock]) -> Option<u32> {
    if blocks.len() == 0 {
        dbg_panic!("0-length chain where there shouldn't be");
        return None;
    }

    let our_chain_height_end = blocks.last().unwrap().this_height + 1;

    let mut max_height_we_both_share = None;

    for their_branch in &their_tree.branches {
        let _their_branch_height_bgn = their_branch[0].this_height;
        let their_branch_height_end = their_branch.last().unwrap().this_height + 1;

        let prefix = chain_intersect_prefix(&their_branch, blocks);
        // print_shadow_block_intersection(&their_branch, &our_chain.blocks, 1);


        // If the prefix was empty, there was no overlap.
        if prefix.is_empty() {
            continue;
        }

        let height_of_match = prefix.last().unwrap().this_height;

        assert!(height_of_match < our_chain_height_end);
        assert!(height_of_match < their_branch_height_end);

        max_height_we_both_share = max_height_we_both_share.max(Some(height_of_match));
    }

    max_height_we_both_share
}


// @Todo: @Test.
pub fn height_intersect(haystack: &[ShadowBlock], height_bgn: u32, height_end: u32) -> &[ShadowBlock] {
    if haystack.is_empty() {
        return &haystack[0..0];
    }

    let haystack_height_bgn = haystack[             0].this_height;
    let haystack_height_end = haystack.last().unwrap().this_height + 1;

    if (haystack_height_end - haystack_height_bgn) as usize != haystack.len() {
        #[cfg(debug_assertions)] panic!("Invariant violated: ShadowBlock chains are supposed to have one block per height");
        return &haystack[0..0];
    }

    let ol_bgn = haystack_height_bgn.max(height_bgn);
    let ol_end = haystack_height_end.min(height_end);
    if ol_bgn < ol_end {
        let i_bgn = (ol_bgn - haystack_height_bgn) as usize;
        let i_end = (ol_end - haystack_height_bgn) as usize;
        &haystack[i_bgn..i_end]
    } else {
        &haystack[0..0]
    }
}

// @Todo: we can extract a shared parent without having any intersection prefix!
pub fn chain_intersect_prefix<'l>(a: &'l [ShadowBlock], b: &'l [ShadowBlock]) -> &'l [ShadowBlock] {
    if a.is_empty() {
        return &a[0..0];
    }
    if b.is_empty() {
        return &a[0..0];
    }

    let a_height_bgn = a[             0].this_height;
    let a_height_end = a.last().unwrap().this_height + 1;
    let b_height_bgn = b[             0].this_height;
    let b_height_end = b.last().unwrap().this_height + 1;
    let a_ol = height_intersect(a, b_height_bgn, b_height_end);
    let b_ol = height_intersect(b, a_height_bgn, a_height_end);

    if a_ol.is_empty() {
        return &a[0..0];
    }
    if b_ol.is_empty() {
        return &a[0..0];
    }

    debug_assert!(a_ol.len() == b_ol.len(), "height_intersect on two chains should have the same length");

    let mut n = a_ol.len();
    for i in 0..n {
        if a_ol[i] != b_ol[i] { // NOTE: equality check includes parent hash
            n = i;
            break;
        }
    }

    &a_ol[..n]
}


const TRACE     :bool=0!=       0;


// @Todo: always only wait on real stuff, never sleeping for fixed amounts like this

// @Note: Status/block packet deliveries should NOT happen once per tick, because we don't sleep
//        when there are more packets to process in the current tick.
//        Let's disaggregate send from receive. And in fact, let's make them all happen at
//        coprime millisecond intervals, so we can make sure our code is not relying on
//        any kind of consistent or clean timing in order to function properly.

const STATUS_MS: u64 = 4000;  // fastest interval at which to send status messages
const BLOCK_SEND_MS: u64 = 500; // fastest interval at which to send blocks to peers
const ATTESTED_PUBLISH_MS: u64 = 2000; // interval at which to publish PEER_ATTESTED_BLOCKS (display-facing; prime so it stays off the other timers)


const PEER_CONNECT_MS: u64 = 6000;
const PEER_GOSSIP_MS:  u64 = 2500;
const PEER_REQUEST_MS: u64 = 300;
const PEER_RESPOND_MS: u64 = 300;


const IDLE_MS: u64 = 100;
// The least real time between download passes that a peer's STATUS brings forward: a STATUS
// naming a new tip is acted on at once rather than at the next BLOCK_SEND_MS pass, but a peer
// sending STATUS after STATUS cannot run the pass every tick. Real time, not `clock()`: it paces
// the CPU, and a test's supplied clock may stand still.
const DL_INIT_WOKEN_MIN_MS: u64 = 5;
// The least time from one tick's start to the next when wakes (wake_sync_thread) end the idle
// wait early, so a stream of them shares ticks instead of spinning the loop.
const WOKEN_TICK_MIN_MS: u64 = 2;

const SYNC_PROFILE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);

/// How many decided BFT heights past our own the sync loop keeps fetched and waiting: two
/// requests' worth. A decision is stored only once its snapshot is committed, and PoW holds at
/// most `MAX_DEFERRED_BLOCKS` queued blocks at about one BFT height each, so a larger window only
/// holds what cannot be used yet.
const BFT_FETCH_AHEAD: u64 = 2 * bft_sync::MAX_DECISIONS_PER_MESSAGE as u64;
/// A peer this many decided heights ahead of us means we are catching up: decisions are fetched
/// as data, and tenderlink is held back until we are within it.
const BFT_CATCH_UP_SLACK: u64 = 3;
/// A BFT_REQ unanswered for this long is sent again, to another peer if one has the heights. The
/// first stays open for its answer until the block-response deadline: a slow answer is no fault.
const BFT_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// Until a peer's proof says how far proofs reach, this many of the newest TFCs of a peer's decided
/// chain, and of its final PoW blocks, are asked for with their signatures. A prover is some way
/// behind the tip.
const ASKED_IN_FULL_BEFORE_A_PROOF: u32 = 16;
/// A peer's advertised BFT length counts towards holding tenderlink back only if it answered a
/// BFT_REQ of ours this recently: a length nobody serves holds nothing.
const BFT_EVIDENCE_WINDOW: std::time::Duration = std::time::Duration::from_secs(20);
/// A node restarting with a stored BFT chain holds tenderlink back at most this long, waiting to
/// hear from peers whether it is behind.
const BFT_STARTUP_HOLD: std::time::Duration = std::time::Duration::from_secs(10);

fn heights_from(from: u64) -> impl Iterator<Item = zcash_primitives::bft::BftHeight64> {
    (from..).map(zcash_primitives::bft::BftHeight64)
}

/// The answer to a request for `count` decisions from `from` on without their signatures. Each goes
/// with the certificate stored for it, which below the tip is the one the next TFC commits to and
/// proofs cover.
fn decisions_without_signatures(db: &crate::service::finalized_state::ZebraDb, from: zcash_primitives::bft::BftHeight, count: u32) -> Option<Vec<u8>> {
    let decisions = db.bft_decisions(from, count, bft_sync::DECISIONS_MESSAGE_BUDGET, false);
    (!decisions.is_empty()).then(|| {
        bft_sync::bft_decisions_without_signatures_packet(
            heights_from(u64::from(from.0)).zip(&decisions).map(|(height, d)| (height, &d.block, &d.fat_pointer)),
        )
    })
}

/// The peers that hold decided height `want` and are not backing off, in a stable order for the
/// round-robin that picks which one to ask.
fn bft_holders(peers: &HashMap<ConnectionKey, Peer>, rejections: &HashMap<ConnectionKey, Rejection>, want: u64) -> Vec<ConnectionKey> {
    let mut holders: Vec<ConnectionKey> = peers
        .iter()
        .filter(|(key, peer)| peer.their_bft_len > want && !is_backing_off(rejections, **key))
        .map(|(key, _)| *key)
        .collect();
    holders.sort();
    holders
}

/// Whether we are catching up on decided BFT heights: a peer that has recently served us and is
/// not backing off holds more than `BFT_CATCH_UP_SLACK` heights beyond ours.
fn bft_catching_up(peers: &HashMap<ConnectionKey, Peer>, rejections: &HashMap<ConnectionKey, Rejection>, our_len: u64, now: std::time::Instant) -> bool {
    peers
        .iter()
        .filter(|(key, peer)| {
            peer.bft_answered_at.is_some_and(|at| now.saturating_duration_since(at) < BFT_EVIDENCE_WINDOW)
                && !is_backing_off(rejections, **key)
        })
        .any(|(_, peer)| peer.their_bft_len > our_len + BFT_CATCH_UP_SLACK)
}

/// Whether a restarted node's startup hold on tenderlink still applies: until `until`, and only
/// while no peer has answered a BFT_REQ of ours (then `bft_catching_up` decides) and no peer has
/// reported a BFT length without being more than `BFT_CATCH_UP_SLACK` ahead of us.
fn bft_startup_holding(peers: &HashMap<ConnectionKey, Peer>, our_len: u64, until: std::time::Instant, now: std::time::Instant) -> bool {
    let reported: Vec<&Peer> = peers.values().filter(|peer| peer.their_bft_len > 0).collect();
    now < until
        && !peers.values().any(|peer| peer.bft_answered_at.is_some())
        && !(!reported.is_empty() && reported.iter().all(|peer| peer.their_bft_len <= our_len + BFT_CATCH_UP_SLACK))
}

type SealedTraces = [Option<network_trace::fork::Finish>; 3];

/// What reaches the sync thread while it waits out the idle part of its tick.
pub(crate) enum SyncWake {
    /// Served where it arrives, without ending the wait.
    Bft(bft::BftRequest),
    /// Work the next tick takes up, such as a packet: the wait ends early for it, though no
    /// sooner than WOKEN_TICK_MIN_MS after the tick began, so a stream of them shares ticks.
    Work,
    /// Work a local caller is waiting on, such as a submitted block: the wait ends at once. Local
    /// callers are this node's own (RPC, miner), not peers, so they cannot spin the loop.
    Now,
    /// Seal a test capture on its owning writer before a scripted process exit.
    SealTestTrace {
        feedback: bool,
        answer: tokio::sync::oneshot::Sender<SealedTraces>,
    },
}

// A std channel rather than a tokio one: the receiver blocks the sync thread in the idle part of
// its tick (`SyncWakes::wait`), which a tokio receiver cannot do.
pub(crate) static SYNC_WAKE_SENDER: std::sync::OnceLock<std::sync::mpsc::Sender<SyncWake>> = std::sync::OnceLock::new();

/// Start the sync thread's next tick now rather than at the end of its idle wait, for work it
/// takes up only at the top of a tick. Wakes that arrive together share one tick.
pub(crate) fn wake_sync_thread() {
    if let Some(tx) = SYNC_WAKE_SENDER.get() {
        let _ = tx.send(SyncWake::Work);
    }
}

/// As [`wake_sync_thread`], for work a local caller waits on: the next tick starts at once.
pub(crate) fn wake_sync_thread_now() {
    if let Some(tx) = SYNC_WAKE_SENDER.get() {
        let _ = tx.send(SyncWake::Now);
    }
}

/// Seal the writer's trace samples at the regtest cutoff and wait for queued rows.
pub async fn finish_test_trace(feedback: bool) {
    let fork_active = std::env::var_os("FORK_TRACE").is_some();
    let feedback_active = feedback && std::env::var_os("BFT_FEEDBACK_TRACE").is_some();
    let status_active = std::env::var_os("BLOCK_STATUS_TRACE").is_some();
    if !fork_active && !feedback_active && !status_active {
        return;
    }
    let Some(sync) = SYNC_WAKE_SENDER.get() else { return };
    let (reply, completed) = tokio::sync::oneshot::channel();
    if sync.send(SyncWake::SealTestTrace { feedback, answer: reply }).is_err() {
        return;
    }
    match tokio::time::timeout(std::time::Duration::from_secs(2), completed).await {
        Ok(Ok(sealed)) => {
            let _ = tokio::task::spawn_blocking(move || wait_for_trace_writers(sealed)).await;
        }
        _ => tracing::warn!("could not seal writer traces before test exit"),
    }
}

fn seal_traces(
    block_writer: &mut crate::service::write::WriteBlockWorkerTask,
    feedback: bool,
) -> SealedTraces {
    [
        block_writer.seal_fork_trace(),
        if feedback { network_trace::finality::seal_feedback() } else { None },
        network_trace::status::seal(),
    ]
}

fn wait_for_trace_writers([fork, feedback, status]: SealedTraces) {
    for (trace, writer) in [("fork", fork), ("branch feedback", feedback), ("block status", status)] {
        if let Some(writer) = writer {
            if let Err(error) = writer.wait() {
                tracing::warn!(trace, %error, "cannot finish trace");
            }
        }
    }
}

/// The receiving end of the sync thread's wakes, and the wakes it has met but not acted on.
struct SyncWakes {
    rx: std::sync::mpsc::Receiver<SyncWake>,
    /// A `SyncWake::Work` arrived and the tick it asks for has not started yet.
    woken: bool,
    /// The same for a `SyncWake::Now`.
    woken_now: bool,
}

impl SyncWakes {
    /// Serve tenderlink's requests until `deadline`: the idle part of the tick, so a BFT round
    /// does not wait out the whole tick for its answer. A wake for other work ends it sooner, at
    /// `earliest` or once it arrives, whichever is later, so a stream of wakes cannot spin the tick.
    fn wait(
        &mut self,
        earliest: std::time::Instant,
        deadline: std::time::Instant,
        bft_runner: &mut bft::BftRunner,
        read_state: &ReadState,
        block_writer: &mut crate::service::write::WriteBlockWorkerTask,
    ) {
        loop {
            let now = std::time::Instant::now();
            let until = if self.woken_now { now } else if self.woken { earliest.min(deadline) } else { deadline };
            if now >= until {
                self.woken = false;
                self.woken_now = false;
                return;
            }
            match self.rx.recv_timeout(until - now) {
                Ok(SyncWake::Bft(request)) => bft_runner.handle(request, read_state, block_writer),
                Ok(SyncWake::Work) => self.woken = true,
                Ok(SyncWake::Now) => self.woken_now = true,
                Ok(SyncWake::SealTestTrace { feedback, answer }) => {
                    let _ = answer.send(seal_traces(block_writer, feedback));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(until - now);
                    self.woken = false;
                    self.woken_now = false;
                    return;
                }
            }
        }
    }

    /// Serve every request of tenderlink's already waiting, without blocking. A wake met here is
    /// kept for the next `wait`, since the work it announces may have arrived after the tick
    /// looked for it.
    fn drain(&mut self, bft_runner: &mut bft::BftRunner, read_state: &ReadState, block_writer: &mut crate::service::write::WriteBlockWorkerTask) {
        loop {
            match self.rx.try_recv() {
                Ok(SyncWake::Bft(request)) => bft_runner.handle(request, read_state, block_writer),
                Ok(SyncWake::Work) => self.woken = true,
                Ok(SyncWake::Now) => self.woken_now = true,
                Ok(SyncWake::SealTestTrace { feedback, answer }) => {
                    let _ = answer.send(seal_traces(block_writer, feedback));
                }
                Err(_) => break,
            }
        }
    }
}

/// Store every fetched decision that is ready: the next height, its snapshot committed. Called
/// between PoW commits, so a decision lands as soon as its snapshot does and the PoW blocks
/// citing it find it decided.
fn feed_ready_decisions(
    fetched: &mut std::collections::BTreeMap<zcash_primitives::bft::BftHeight64, (ConnectionKey, bft_sync::WireDecision)>,
    bft_runner: &mut bft::BftRunner,
    read_state: &ReadState,
    block_writer: &mut crate::service::write::WriteBlockWorkerTask,
    peers_to_kill: &mut Vec<(ConnectionKey, String)>,
    bft_peer_rejections: &mut HashMap<ConnectionKey, Rejection>,
    signatures_from: &mut std::collections::BTreeMap<zcash_primitives::bft::BftHeight64, ConnectionKey>,
) -> u64 {
    if bft::bft_is_dropped() {
        fetched.clear();
        return 0;
    }
    let mut fed = 0;
    loop {
        // Rows this node stored before it stopped come first: they need nothing from a peer.
        let taken = bft_runner.feed_stored(read_state, block_writer);
        if taken > 0 {
            tracing::info!("took in {taken} stored BFT decision(s) that restore had stopped below");
        }
        let next = bft::next_height();
        // Heights decided meanwhile, by tenderlink or an earlier feed, are not stored again: each
        // is the decided block or a conflicting quorum.
        while fetched.first_key_value().is_some_and(|(&height, _)| height < next) {
            let Some((height, (from, decision))) = fetched.pop_first() else { break };
            if let bft::DecidedCheck::Invalid { .. } = bft_runner.check_decided_height(&decision.block, &decision.fat_pointer, "a peer served") {
                note_rejection(bft_peer_rejections, signatures_from.remove(&height).unwrap_or(from));
            }
        }
        signatures_from.retain(|&height, _| height >= next);
        let Some((from, decision)) = fetched.remove(&next) else { return fed; };
        match bft_runner.feed_fetched(decision, read_state, block_writer) {
            bft::FeedOutcome::Fed => fed += 1,
            bft::FeedOutcome::NotReady(decision) => {
                fetched.insert(decision.height, (from, decision));
                return fed;
            }
            bft::FeedOutcome::Refused { why, peer_fault } => {
                tracing::warn!("NewNet: refused a fetched BFT decision at height {next}: {why}");
                if peer_fault {
                    // Wrong whatever our state: not something an honest peer serves. Drop the peer
                    // and everything else it sent.
                    fetched.retain(|_, (sender, _)| *sender != from);
                    peers_to_kill.push((from, format!("served a malformed BFT decision for height {next}: {why}")));
                } else {
                    // Possibly our own state disagreeing (decided chain, roster, slashforks): ask
                    // others for a while rather than drop a peer that may be honest. Where its
                    // signatures came from another peer, they are what the sender did not vouch for.
                    note_rejection(bft_peer_rejections, signatures_from.remove(&next).unwrap_or(from));
                }
                return fed;
            }
        }
    }
}

/// What the lowest queued block did in one pass of the commit loop: the block every later one
/// waits behind, so the reason it did not commit is the reason the sync did not advance.
#[derive(Clone, Copy)]
enum CommitHead {
    Committed,
    ParentMissing,
    /// `admit_fat_pointer` could not resolve the TFC the PoW block cites.
    BftGate,
    DeferredOther,
    Failed,
}

/// Where the sync's time goes, counted per tick and logged every `SYNC_PROFILE_INTERVAL` as one
/// `key=value` line, so a run's log can be read back into a table.
struct SyncProfile {
    since: std::time::Instant,
    ticks: u64,
    committed: u64,
    ticks_committing: u64,
    ticks_queue_empty: u64,
    ticks_parent_missing: u64,
    ticks_bft_gate: u64,
    ticks_deferred_other: u64,
    ticks_failed: u64,
    ticks_bft_parked: u64,
    commit_time: std::time::Duration,
}

impl SyncProfile {
    fn new() -> Self {
        Self {
            since: std::time::Instant::now(),
            ticks: 0,
            committed: 0,
            ticks_committing: 0,
            ticks_queue_empty: 0,
            ticks_parent_missing: 0,
            ticks_bft_gate: 0,
            ticks_deferred_other: 0,
            ticks_failed: 0,
            ticks_bft_parked: 0,
            commit_time: std::time::Duration::ZERO,
        }
    }

    fn record_tick(&mut self, head: Option<CommitHead>, committed: u64, commit_time: std::time::Duration, bft_parked: bool) {
        self.ticks += 1;
        self.committed += committed;
        self.commit_time += commit_time;
        self.ticks_bft_parked += u64::from(bft_parked);
        if committed > 0 {
            self.ticks_committing += 1;
            return;
        }
        match head {
            None => self.ticks_queue_empty += 1,
            Some(CommitHead::Committed) => self.ticks_committing += 1,
            Some(CommitHead::ParentMissing) => self.ticks_parent_missing += 1,
            Some(CommitHead::BftGate) => self.ticks_bft_gate += 1,
            Some(CommitHead::DeferredOther) => self.ticks_deferred_other += 1,
            Some(CommitHead::Failed) => self.ticks_failed += 1,
        }
    }

    /// Close a sample window, resetting both the sync counters and the transport's maxima.
    fn report(
        &mut self,
        catching_up: bool,
        tip_height: u32,
        bft_height: Option<u64>,
        bft_waiting: usize,
        queued: usize,
        downloads: u32,
        peers: usize,
        peer_records: usize,
        address_counts: (usize, usize),
        lock_times: impl FnOnce() -> [tenderlink::transport::LockTimes; 2],
    ) {
        let elapsed = self.since.elapsed();
        let [base, bft] = lock_times();
        if self.committed > 0 || catching_up || queued > 0 || downloads > 0 {
            tracing::info!(
                name: "sync.progress",
                height = tip_height, bft_height, peers,
                blocks_per_min = %format_args!("{:.0}", self.committed as f64 * 60.0 / elapsed.as_secs_f64()),
            );
        }
        tracing::debug!(
            name: "sync.profile",
            peer_records, recent_addresses = address_counts.0, alleged_addresses = address_counts.1,
            height = tip_height, bft_height, peers, interval_ms = elapsed.as_millis(),
            committed = self.committed, ticks = self.ticks, committing = self.ticks_committing,
            queue_empty = self.ticks_queue_empty, parent_missing = self.ticks_parent_missing,
            bft_gate = self.ticks_bft_gate, deferred_other = self.ticks_deferred_other,
            failed = self.ticks_failed, bft_parked = self.ticks_bft_parked,
            commit_ms = self.commit_time.as_millis(), queued, downloads, bft_waiting,
            lock_wait_base_us = base.wait_max.as_micros(), lock_hold_base_us = base.hold_max.as_micros(),
            lock_wait_bft_us = bft.wait_max.as_micros(), lock_hold_bft_us = bft.hold_max.as_micros(),
        );
        *self = Self::new();
    }
}

const DEFERRED_BLOCK_WARN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(300);

const MAX_BANDWIDTH_BYTES_PER_MS: usize = 7_000; // 7 MB/s
const MAX_BANDWIDTH_BYTES_PER_RES: usize = MAX_BANDWIDTH_BYTES_PER_MS * PEER_RESPOND_MS as usize;
/// The size the budget gives every in-flight block. Real blocks are smaller still, hence the x2
/// below. At MAX_BLOCK_BYTES it would allow two blocks in flight and none by hash for BFT.
const BUDGETED_BLOCK_BYTES: usize = 100_000;
const MAX_BANDWIDTH_BLOCKS_PER_RES: usize = 2 * (MAX_BANDWIDTH_BYTES_PER_RES / BUDGETED_BLOCK_BYTES);
/// The share of that budget by-hash requests for BFT may hold. Honest validation needs a handful
/// of hashes, so this binds only when proposals name blocks that do not exist.
const MAX_TFCS_PER_RES: usize = MAX_BANDWIDTH_BLOCKS_PER_RES / 4;


type ReadState = crate::service::ReadStateService;

pub fn get_tips_blocking(read_state: &ReadState) -> ((Height, Hash), (Height, Hash)) {
    loop {
        let (Some(tip), Some(finalized_tip)) = (read_state.best_tip(), read_state.finalized_tip())
        else {
            std::thread::sleep(std::time::Duration::from_millis(1));
            continue;
        };
        break (tip, finalized_tip)
    }
}

/// The heights we advertise: the last [`NEAR_TIP_CHAIN_LEN`] ending at `tip_h`.
fn near_tip_start_height(tip_h: u32) -> u32 {
    tip_h.saturating_sub(NEAR_TIP_CHAIN_LEN - 1)
}

// A peer far ahead supplies historical windows of up to 100 hashes. Advertise
// progress halfway through a window so the next can arrive while blocks remain.
// New peers, near-tip peers and changes at or below the last advertised height
// still get immediate updates. The heartbeat covers shorter or missed windows.
fn should_announce_tip(our_height: u32, peer_tip: u32, last_advertised: Option<u32>) -> bool {
    let Some(last) = last_advertised else {
        return true;
    };
    our_height >= near_tip_start_height(peer_tip)
        || our_height <= last
        || our_height.saturating_sub(last) >= NEAR_TIP_CHAIN_LEN / 2
}

/// Materialize one run of blocks over `[bgn_h ..= tip_h]`.
///
/// `in_chain` answers for the non-finalized part. Anything it declines comes from the finalized
/// state, which is the shared ancestry of every non-finalized chain.
fn shadow_run(
    db: &crate::service::finalized_state::ZebraDb,
    bgn_h: u32,
    tip_h: u32,
    in_chain: impl Fn(u32) -> Option<Hash>,
) -> Option<Vec<ShadowBlock>> {
    let hash_at = |h: u32| in_chain(h).or_else(|| db.hash(Height(h)));

    let mut parent_hash = if bgn_h == 0 { Hash([0; 32]) } else { hash_at(bgn_h - 1)? };

    let mut blocks = Vec::with_capacity((tip_h + 1 - bgn_h) as usize);
    for this_height in bgn_h..=tip_h {
        let this_hash = hash_at(this_height)?;
        blocks.push(ShadowBlock { parent_hash, this_hash, this_height });
        parent_hash = this_hash;
    }
    Some(blocks)
}

/// Build the near-tip chain tree from the state, rather than mirroring it.
///
/// The non-finalized state alone isn't enough. It is rooted at the finalized tip and is empty
/// on a fresh node, but a peer that is behind us needs a finalized tail to find an attach
/// point in. So every chain is extended backwards along the finalized best chain until the run
/// starts at the same height for all of them.
fn near_tip_chains_from_state(read_state: &ReadState) -> Option<NearTipChains> {
    let db = read_state.db_clone();
    let (finalized_height, _) = db.tip()?;

    read_state.with_non_finalized_state(|nfs| {
        let best_tip_h = match nfs.best_chain() {
            Some(chain) => chain.non_finalized_tip_height().0,
            None => finalized_height.0,
        };
        let bgn_h = near_tip_start_height(best_tip_h);

        let mut out = NearTipChains { finalized_height: finalized_height.0, chains: Vec::new() };

        // chain_iter() is best-first by real cumulative work, and we don't re-sort, so branch 0
        // of the status packet is the chain we actually consider best.
        for chain in nfs.chain_iter() {
            let tip_h  = chain.non_finalized_tip_height().0;
            let root_h = chain.non_finalized_root_height().0;
            if tip_h < bgn_h {
                continue; // aged out from under the window
            }
            let in_chain = |h| if h >= root_h { chain.hash_by_height(Height(h)) } else { None };
            if let Some(blocks) = shadow_run(&db, bgn_h, tip_h, in_chain) {
                out.push_chain_unchecked(blocks);
            }
        }

        if out.chains.is_empty() {
            // Nothing non-finalized: the finalized best chain is the only chain there is.
            out.push_chain_unchecked(shadow_run(&db, bgn_h, best_tip_h, |_| None)?);
        }

        debug_assert!(out.finalized_height <= out.tip_height().unwrap_or(0));
        Some(out)
    })
}

/// How many queued block hashes we advertise in a STATUS packet.
///
/// @Volatile: this is WIRE FORMAT. It sizes the status buffer and peers reject a status that
/// claims more than this. Changing it is a protocol change, not a tuning knob -- which is why
/// the local cache below is a separate limit.
const MAX_BLOCKS_TO_QUEUE_TO_COMMIT: usize = 10;

/// How many blocks to hold locally while they wait for something.
///
/// Two things make a block wait, and neither means it is invalid:
///   - its parent has not been committed yet (arrived out of order), or
///   - the crosslink gate cannot resolve its BFT pointer yet.
///
/// Both resolve on their own as the chain advances. Without this cache we drop the block and
/// re-download it, which on a fresh sync cost ~2 redundant downloads per commit. Holding it
/// costs memory and nothing else.
///
/// Every block still gets a commit attempt in the tick it arrives -- the cache is only where
/// it lands after that attempt defers.
const MAX_DEFERRED_BLOCKS: usize = 256;

/// Moves the decided chain's search past the blocks the commit queue holds without their parent,
/// as receiving each would have, and returns the hash to ask peers for. A response for a queued
/// block is dropped before the search can read its parent from it, so a search left on one would
/// ask for it again on every pass and never reach the parent. The search stops at a block at or
/// below the finalized height: the by-hash loop skips it while it is queued, the prune at the end
/// of the pass takes it out of the queue, and from the next pass it is fetched, so that the receipt
/// path compares it with the committed block there (Rule B4).
fn decided_search_below_the_queue(
    blocks_to_commit: &[(Hash, std::sync::Arc<Block>)],
    read_state: &ReadState,
    block_writer: &mut crate::service::write::WriteBlockWorkerTask,
    mut hash: Hash,
) -> Hash {
    let finalized_height = read_state.finalized_tip().map_or(0, |(height, _)| height.0);
    // Each step goes to the parent of a distinct queued block, so the queue's length bounds it.
    for _ in 0..blocks_to_commit.len() {
        if !bft::is_decided_missing_pow_block(hash) {
            break;
        }
        let Some((_, block)) = blocks_to_commit.iter().find(|(queued, _)| *queued == hash) else { break };
        let parent = block.header.previous_block_hash;
        let above_finality = block.coinbase_height().is_some_and(|height| height.0 > finalized_height);
        if !above_finality || read_state.known_block(parent).is_some() {
            break;
        }
        bft::decided_missing_pow_block_needs_parent(hash, parent);
        block_writer.trace_finality(network_trace::finality::Event::Need(parent));
        hash = parent;
    }
    hash
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeightAndHashOr0 {
    height:    block::Height,
    hash_or_0: block::Hash,
}
impl Default for HeightAndHashOr0 {
    fn default() -> Self {
        Self {
            height: block::Height(0), // NOTE: nobody needs to request the genesis
            hash_or_0: block::Hash([0u8; 32]),
        }
    }
}
impl SliceRead for HeightAndHashOr0 {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(Self{
            height: block::Height(SliceRead::read_from(buf)?),
            hash_or_0: block::Hash(SliceRead::read_from(buf)?),
        })
    }
}
impl SliceWrite for HeightAndHashOr0 {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.height.0.write_to(&mut buf[o..]);
        o += self.hash_or_0.0.write_to(&mut buf[o..]);
        o
    }
}


#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct PeerPowBlockRequest {
    height_hash: HeightAndHashOr0,
    offset: u32,
    with_signatures: bool, // whether the certificate's signatures are to follow the block
}

fn read_bool(buf: &mut &[u8]) -> Option<bool> {
    match u8::read_from(buf)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

impl SliceRead for PeerPowBlockRequest {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(Self{
            height_hash: SliceRead::read_from(buf)?,
            offset: SliceRead::read_from(buf)?,
            with_signatures: read_bool(buf)?,
        })
    }
}
impl SliceWrite for PeerPowBlockRequest {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.height_hash.write_to(&mut buf[o..]);
        o += self.offset.write_to(&mut buf[o..]);
        o += u8::from(self.with_signatures).write_to(&mut buf[o..]);
        o
    }
}


#[derive(Debug, Clone, PartialEq, Eq)]
struct PeerPowBlockDownload {
    height_hash: HeightAndHashOr0,
    with_signatures: bool, // whether the certificate's signatures were asked for too
    reassembly: BlockReassembly, // accumulates block fragments across (re)requests
    last_modified: std::time::Instant,
    timeout_strikes: u8, // quiet periods survived; fragments reset it (see dl-init timeout)
    last_requested: Option<std::time::Instant>, // when the last BLOCK_REQ for this slot went out
    request_attempts: u8, // BLOCK_REQs sent for this slot; sets the retry backoff
    // When the slot's FIRST BLOCK_REQ went out. Anchors the response deadline (see
    // `block_download_expired`); set once per slot generation and never moved by a retry, a
    // fragment or any other traffic from the peer.
    first_requested: Option<std::time::Instant>,
    observation: Option<block_observation::Request>,
}
impl Default for PeerPowBlockDownload {
    fn default() -> Self {
        Self {
            height_hash: HeightAndHashOr0::default(),
            with_signatures: true,
            reassembly: BlockReassembly::default(),
            last_modified: clock(),
            timeout_strikes: 0,
            last_requested: None,
            request_attempts: 0,
            first_requested: None,
            observation: None,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PeerPowBlockResponseChunkHdr {
    // block_request_i: u8, // generated by requester
    offset: u32,
    // (simpler: always send this; hyper-fitted: only send on first)
    size: u32,
    height_hash: HeightAndHashOr0, // expects non-0 hash
    with_signatures: bool, // as the request asked
} // followed by hdr? and then actual block data

impl SliceRead for PeerPowBlockResponseChunkHdr {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(Self {
            offset: SliceRead::read_from(buf)?,
            size: SliceRead::read_from(buf)?,
            height_hash: SliceRead::read_from(buf)?,
            with_signatures: read_bool(buf)?,
        })
    }
}
impl SliceWrite for PeerPowBlockResponseChunkHdr {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.offset.write_to(&mut buf[o..]);
        o += self.size.write_to(&mut buf[o..]);
        o += self.height_hash.write_to(&mut buf[o..]);
        o += u8::from(self.with_signatures).write_to(&mut buf[o..]);
        o
    }
}

const BLOCK_DOWNLOADS_N: usize = 32;

/// Largest block payload one BLOCK_CHUNK message carries. It is a whole consensus-max block and
/// the signatures of a certificate that every seat signed, so a block answers a request in one STP
/// message; the offset/size header and reassembly stay so a request can still resume from a prefix.
const BLOCK_RESPONSE_MAX_PAYLOAD: usize =
    zebra_chain::block::MAX_BLOCK_BYTES as usize + zebra_chain::block::MAX_BLOCK_SIGNATURE_BYTES;
/// Largest BLOCK_CHUNK message: payload plus type byte and chunk header.
const BLOCK_RESPONSE_MAX_MESSAGE: usize = BLOCK_RESPONSE_MAX_PAYLOAD + 1 + 4 + 4 + 4 + 32 + 1;
const_assert!(BLOCK_RESPONSE_MAX_MESSAGE <= tenderlink::transport::MAX_MESSAGE_SIZE);

/// First BLOCK_REQ retry for a slot that has seen no data, doubling per attempt up to the cap.
/// STP is best-effort: a whole-block message can be lost, and only a retry recovers it. The
/// backoff keeps a slow link from being sent the same block again every request tick.
const BLOCK_REQUEST_RETRY_BASE: std::time::Duration = std::time::Duration::from_millis(1000);
const BLOCK_REQUEST_RETRY_MAX:  std::time::Duration = std::time::Duration::from_millis(4000);

fn block_request_retry_delay(attempts: u8) -> std::time::Duration {
    BLOCK_REQUEST_RETRY_BASE
        .saturating_mul(1u32 << attempts.saturating_sub(1).min(8))
        .min(BLOCK_REQUEST_RETRY_MAX)
}

/// ASSUMED floor on the useful payload rate of one peer's Bulk flow to us. It is a design
/// assumption that sizes the response deadline, NOT a network guarantee: a link slower than
/// this can still lose a slot that was making progress.
const BLOCK_MIN_GOODPUT_BYTES_PER_SEC: u64 = 64 * 1024;
/// Added to the drain time for round trips, the request/respond/dl-init tick cadences and
/// decoding on both ends.
const BLOCK_RESPONSE_DEADLINE_ALLOWANCE: std::time::Duration = std::time::Duration::from_secs(8);

/// How long a requested download slot waits for its whole block, counted from the slot's
/// first BLOCK_REQ.
///
/// STP delivers only complete messages and reports no per-message receive progress, so a
/// block that is still arriving looks exactly like one that is lost. The responder admits a
/// response only while its Bulk backlog to us (outbox, send ring and STP queue: everything
/// not yet transmitted, including checkpoint-probe and stale responses queued earlier) plus
/// the response fits `peer_bulk_cap_bytes` (see `send_budget` and `admit_block_response`), so
/// at most that many bytes are ahead of and including our block. At the assumed floor rate
/// they drain in `cap / BLOCK_MIN_GOODPUT_BYTES_PER_SEC`. With the default 8 MiB cap this is
/// 128s + 8s = 136s.
///
/// Limit: the bound assumes the response is admitted at our first request. A response the
/// responder deferred (backlog full) and admitted on a later retry starts its drain later.
const fn block_response_deadline(peer_bulk_cap_bytes: u64) -> std::time::Duration {
    let drain_ms = peer_bulk_cap_bytes.saturating_mul(1000) / BLOCK_MIN_GOODPUT_BYTES_PER_SEC;
    std::time::Duration::from_millis(drain_ms).saturating_add(BLOCK_RESPONSE_DEADLINE_ALLOWANCE)
}

/// Whether the download in `dl` should be cancelled at `now`.
///
/// - A slot whose BLOCK_REQ never went out keeps the old rule: `DOWNLOAD_UNMODIFIED_TIMEOUT_DUR`
///   without change, one strike, then the same again (16s).
/// - A requested slot lives until `first_requested + deadline` (inclusive) and is cancelled
///   after it. Nothing renews it: retries, STATUS or other packets from the peer, and partial
///   fragments all leave `first_requested` alone, so a resumed download cannot extend forever.
///   A slot is re-anchored only when it is refilled (`BlockDownloads::fill_slot`).
fn block_download_expired(dl: &mut PeerPowBlockDownload, now: std::time::Instant, deadline: std::time::Duration) -> bool {
    if let Some(first_requested) = dl.first_requested {
        return now.saturating_duration_since(first_requested) > deadline;
    }
    if now.saturating_duration_since(dl.last_modified) > DOWNLOAD_UNMODIFIED_TIMEOUT_DUR {
        if dl.timeout_strikes == 0 {
            // one grace period before cancelling: cancelling throws away the partial
            // reassembly, and a slow tick can strand already-arrived fragments in the network
            // thread until *after* this pass runs. any fragment resets the strike (see
            // BLOCK_CHUNK), so only a genuinely dead download gets cancelled.
            dl.timeout_strikes = 1;
            dl.last_modified = now;
        } else {
            return true;
        }
    }
    false
}

/// How long a request for the block the chain waits for, or one BFT needs, holds one of the hash's
/// `MAX_REQUEST_DUPLICATES_N` places. Past it another peer may be asked too, while the first may
/// still answer until its deadline: without this, two peers that never answer keep the block from
/// every other peer for the whole deadline. A block comes in one message, so nothing shows that one
/// is on its way: this is long enough for that many copies of the largest block over a link at the
/// assumed floor, so at the tip, where a peer owes us a block or two, a slow link does not start
/// more copies by itself.
///
/// Limit: a node that catches up asks a peer for up to `BLOCK_DOWNLOADS_N` blocks at once. When they
/// are the largest, a link slower than about 960 kB/s does not bring them all in this time, so its
/// peer is marked `is_unreliable` although it answers every request.
pub const BLOCK_REQUEST_OVERDUE: std::time::Duration = block_response_deadline((MAX_REQUEST_DUPLICATES_N * BLOCK_RESPONSE_MAX_PAYLOAD) as u64);
/// With no block committed for this long, the chain waits for the next one.
pub const SYNC_STALLED_AFTER: std::time::Duration = std::time::Duration::from_secs(8);

/// Most requests for one block hash that hold a place at once, across peers.
const MAX_REQUEST_DUPLICATES_N: usize = 2; // TODO: reconsider @Prod

/// Most requests in flight, overdue ones included, for one block BFT needs. A block nobody has could
/// otherwise take all `MAX_TFCS_PER_RES` places and keep out the next block BFT needs.
const MAX_REQUESTS_FOR_ONE_BFT_BLOCK: usize = 4;
const_assert!(MAX_REQUESTS_FOR_ONE_BFT_BLOCK < MAX_TFCS_PER_RES);

fn is_overdue(dl: &PeerPowBlockDownload, now: std::time::Instant) -> bool {
    dl.first_requested.is_some_and(|first| now.saturating_duration_since(first) > BLOCK_REQUEST_OVERDUE)
}

/// The requests in flight for one hash: all of them, those not yet overdue, and how many of those
/// are to peers that are not `is_unreliable`.
#[derive(Default)]
struct HashRequests {
    all: usize,
    recent: usize,
    recent_to_reliable_peers: usize,
}

impl HashRequests {
    fn note(&mut self, is_overdue: bool, peer_is_unreliable: bool) {
        self.all += 1;
        self.recent += usize::from(!is_overdue);
        self.recent_to_reliable_peers += usize::from(!is_overdue && !peer_is_unreliable);
    }

    /// The places taken, to a peer that could be asked for a block we cannot go on without. An
    /// unreliable peer keeps no reliable one waiting, and is still asked when a place is left.
    fn places_taken_for(&self, peer_is_unreliable: bool) -> usize {
        if peer_is_unreliable { self.recent } else { self.recent_to_reliable_peers }
    }
}

/// Bookkeeping for a fragment that landed in `dl`. It resets only the never-requested rule's
/// quiet timer and strike. It moves neither the deadline anchor (`first_requested`) nor the
/// retry schedule: a suffix still missing is asked for at the next scheduled retry, so a peer
/// feeding partial fragments can neither extend the slot nor make us re-ask faster than the
/// 1/2/4/4s backoff.
fn note_block_fragment(dl: &mut PeerPowBlockDownload, now: std::time::Instant) {
    dl.last_modified = now;
    dl.timeout_strikes = 0;
}

/// Whether a BLOCK_REQ for `dl` goes out at `now`; if so, records it. Retries back off
/// 1/2/4/4...s (`block_request_retry_delay`) and stop once the slot is past its deadline,
/// so one slot sends at most about deadline/4s + 4 requests (36 for the default 136s).
fn block_request_due(dl: &mut PeerPowBlockDownload, now: std::time::Instant, deadline: std::time::Duration) -> bool {
    if dl.first_requested.is_some_and(|first| now.saturating_duration_since(first) > deadline) {
        return false;
    }
    // Retry with backoff: a block answers in one message, so re-asking every request tick
    // would only resend it while it is still in flight.
    if dl.last_requested.is_some_and(|at| now.saturating_duration_since(at) < block_request_retry_delay(dl.request_attempts)) {
        return false;
    }
    dl.first_requested.get_or_insert(now);
    dl.last_requested = Some(now);
    dl.request_attempts = dl.request_attempts.saturating_add(1);
    true
}

/// Most distinct (hash, offset) responses remembered per peer while its Bulk backlog is
/// undrained. Past it, new responses to that peer wait (the requester retries).
/// A requester may have up to `MAX_BANDWIDTH_BLOCKS_PER_RES` downloads active, so a burst
/// beyond the cap waits a drain: bounded batching, traded for a fixed-size record.
const MAX_QUEUED_BLOCK_RESPONSES_PER_PEER: usize = 32;

/// Responder side: block responses queued to one peer on the Bulk channel since its Bulk
/// backlog was last seen empty. A request for one of them is a retry of a response still in
/// flight; answering it again would queue a second copy (up to `BLOCK_RESPONSE_MAX_MESSAGE`)
/// behind the first. The record is forgotten once the backlog drains, so a response that was
/// lost on the wire can be sent again on the next retry. Lives in `Peer`, so it is freed with the peer.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct QueuedBlockResponses {
    queued: Vec<(Hash, u32)>, // at most MAX_QUEUED_BLOCK_RESPONSES_PER_PEER
    /// The first height of the BFT_DECISIONS response queued, by the same rule: a requester
    /// re-asks every `BFT_REQUEST_TIMEOUT` while a 2 MiB answer may take far longer to drain.
    bft_decisions_from: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResponseAdmission {
    Admit,
    /// already queued and not yet known transmitted
    Duplicate,
    /// the per-peer record is full until the backlog drains
    RecordFull,
    /// the peer's Bulk budget cannot take `reserved + needed` more bytes
    NoBudget,
}

impl QueuedBlockResponses {
    /// Call once per tick, before any response is reserved this tick and after the previous
    /// tick's responses reached the transport (`service`), with that peer's Bulk backlog.
    /// `None` (a synthetic peer, whose packets are handed over at once) also counts as drained.
    fn forget_if_drained(&mut self, bulk_backlog_bytes: Option<u64>) {
        if bulk_backlog_bytes.is_none_or(|bytes| bytes == 0) {
            self.queued.clear();
            self.bft_decisions_from = None;
        }
    }

    fn record(&mut self, hash: Hash, offset: u32) {
        debug_assert!(self.queued.len() < MAX_QUEUED_BLOCK_RESPONSES_PER_PEER);
        self.queued.push((hash, offset));
    }
}

/// Whether to answer a request for `(hash, offset)` with `needed` bytes, given what this tick
/// already reserved for the same peer. `budget` is the peer's `send_budget(Bulk)`, or `None`
/// for a synthetic peer, which is served around STP and so has no budget.
fn admit_block_response(queued: &QueuedBlockResponses, hash: Hash, offset: u32, budget: Option<u64>, reserved: u64, needed: u64) -> ResponseAdmission {
    if queued.queued.contains(&(hash, offset)) {
        return ResponseAdmission::Duplicate;
    }
    if queued.queued.len() >= MAX_QUEUED_BLOCK_RESPONSES_PER_PEER {
        return ResponseAdmission::RecordFull;
    }
    if budget.is_some_and(|budget| budget < reserved.saturating_add(needed)) {
        return ResponseAdmission::NoBudget;
    }
    ResponseAdmission::Admit
}

/// Reassembles one block from BLOCK_CHUNK fragments. The buffer never grows past the
/// fragment ends the caller admits, and the caller bounds those by the declared size, which
/// is itself bounded by `BLOCK_RESPONSE_MAX_PAYLOAD`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BlockReassembly {
    pub buf: Vec<u8>,
    pub total_len: Option<u32>,
    pub received: Vec<(u32, u32)>, // sorted non-overlapping non-adjacent ranges: [start, end)
}

impl BlockReassembly {
    /// returns (success, is_complete)
    pub fn insert(&mut self, offset: usize, data: &[u8], is_fin: bool) -> (bool, bool) {
        let start = offset as u32;
        let end = (offset + data.len()) as u32;

        // If this is the final fragment, derive total_len from offset + data.len()
        if is_fin {
            if let Some(existing) = self.total_len {
                if existing != end { return (false, false); }
            } else {
                if let Some(&(_, last_end)) = self.received.last() {
                    if last_end > end { return (false, false); }
                }
                self.total_len = Some(end);
                self.buf.resize(end as usize, 0);
            }
        }

        // Empty fragment: no data to insert, bounds check offset then check completion
        if data.is_empty() {
            if let Some(tl) = self.total_len {
                if start > tl { return (false, false); }
            }
            return (true, self.is_complete());
        }

        if let Some(tl) = self.total_len {
            if start >= tl || end > tl { return (false, false); }
        }

        if end as usize > self.buf.len() {
            self.buf.resize(end as usize, 0);
        }

        // Find all ranges that overlap or are adjacent to [start, end)
        let first = self.received.partition_point(|&(_, e)| e < start);
        let last = self.received.partition_point(|&(s, _)| s <= end);

        // Verify overlapping bytes match
        for &(rs, re) in &self.received[first..last] {
            let ov_start = start.max(rs) as usize;
            let ov_end = end.min(re) as usize;
            if ov_start < ov_end {
                let data_off = ov_start - offset;
                if self.buf[ov_start..ov_end] != data[data_off..data_off + (ov_end - ov_start)] {
                    return (false, false);
                }
            }
        }

        self.buf[offset..offset + data.len()].copy_from_slice(data);

        let merged_start = if first < last { self.received[first].0.min(start) } else { start };
        let merged_end = if first < last { self.received[last - 1].1.max(end) } else { end };
        self.received.splice(first..last, std::iter::once((merged_start, merged_end)));

        (true, self.is_complete())
    }

    fn is_complete(&self) -> bool {
        self.total_len.is_some_and(|tl| self.received.len() == 1 && self.received[0] == (0, tl))
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BlockDownloads {
    slots: [PeerPowBlockDownload; BLOCK_DOWNLOADS_N],
    used_flags: u64,
}
impl BlockDownloads {
    fn fill_slot(&mut self, dl_i: usize, height_hash: HeightAndHashOr0) -> Option<usize> {
        if dl_i < self.slots.len() {
            self.slots[dl_i] = PeerPowBlockDownload {
                height_hash,
                with_signatures: true,
                reassembly: BlockReassembly::default(),
                last_modified: clock(),
                timeout_strikes: 0,
                last_requested: None,
                request_attempts: 0,
                first_requested: None,
                observation: None,
            };
            self.used_flags |= 1 << dl_i;
            Some(dl_i)
        } else {
            None
        }
    }


    fn insert(&mut self, height_hash: HeightAndHashOr0) -> Option<usize> {
        // if TRACE { tracing::info!("Inserting new download for height {} hash {}", height_hash.height.0, height_hash.hash_or_0); }
        self.fill_slot(self.used_flags.trailing_ones() as usize, height_hash)
    }

    /// NOTE: doesn't enforce height match if going by hash
    fn position(&self, height_hash: HeightAndHashOr0) -> Option<usize> {
        self.slots.iter().position(|dl| if dl.height_hash.hash_or_0 == block::Hash([0;32]) || height_hash.hash_or_0 == block::Hash([0;32]) {
            dl.height_hash.height == height_hash.height
        } else {
            dl.height_hash.hash_or_0 == height_hash.hash_or_0
        })
    }

    #[allow(dead_code)]
    fn insert_or_position(&mut self, height_hash: HeightAndHashOr0) -> Option<usize> {
        self.position(height_hash).or_else(|| {
            self.insert(height_hash)
        })
    }

    fn remove(&mut self, dl_i: usize) -> PeerPowBlockDownload {
        let dl =  &mut self.slots[dl_i];
        let mut dl2 = PeerPowBlockDownload::default();

        std::mem::swap(&mut dl2, dl);

        self.used_flags &= !(1 << dl_i);
        self.slots[dl_i] = PeerPowBlockDownload::default();

        dl2
    }

    /// actual position if it's currently there, or where it would be inserted if it fits
    #[allow(dead_code)]
    fn prospective_position_or_end(&self, height_hash: HeightAndHashOr0) -> usize {
        self.position(height_hash).unwrap_or_else(|| {
            self.used_flags.trailing_ones() as usize
        })
    }

    fn slot_is_used(&self, dl_i: usize) -> bool {
        dl_i < self.slots.len() && ((self.used_flags >> dl_i) & 1) != 0
    }

    #[allow(dead_code)]
    fn used_count(&self) -> usize {
        self.used_flags.count_ones() as usize
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Peer {
    origin: PeerOrigin,
    latest_committed_request: Option<std::time::Instant>,
    recovery_commit: Option<([u8; 64], std::time::Instant)>,
    requested_timeouts: u64,
    requested_timeout_session: Option<[u8; 64]>,
    their_tree: NearTipBranches,
    their_queue: HashSet<Hash>,

    // sending to peer
    // TODO: handle requests arriving out of order, minimising oversending
    block_requests: BlockDownloads,

    // receiving from peer
    // TODO: this is a poor substitute for proper reliable streams
    // TODO: also handle PoS
    // TODO: cross-peer tracking
    block_downloads: BlockDownloads,

    // has served us the checkpoint block (see the checkpoint gate in dl-init)
    has_checkpoint_block: bool,

    /// It let a request for a block it advertised go overdue, or served a copy whose block
    /// commitment is wrong, and no block it served has committed since. Without this, such peers
    /// could hold up every new block, not only one. A request for a block it may never have
    /// advertised does not count: the checkpoint probe, or one by hash alone until the peer starts
    /// to answer it, which gives the request its height.
    is_unreliable: bool,

    // block responses queued to this peer and not yet known transmitted (duplicate guard)
    queued_block_responses: QueuedBlockResponses,

    // their last STATUS showed them wholly below our near-tip window: send them the next
    // historical window on the next tick rather than at the heartbeat
    history_wanted: bool,

    // The local tip height in the last PoW STATUS we queued to this peer.
    last_advertised_height: Option<u32>,

    // how many decided BFT heights they hold, from their last BFT_STATUS
    their_bft_len: u64,

    protocol: PeerProtocol,

    // when they last answered a BFT_REQ of ours: only then is their_bft_len evidence enough to
    // hold tenderlink back (`bft_catching_up`)
    bft_answered_at: Option<std::time::Instant>,
}

#[derive(Debug)]
pub enum BlockCommitError {
    Duplicate,
    Other(String),
}

// ---------------------------------------------------------------------------
// Synchronous verification: types shared with zebra-consensus.
//
// These live here, not in zebra-consensus, because of the crate dependency direction:
// zebra-consensus depends on zebra-state, so it can name these, but zebra-state can NOT
// name anything in zebra-consensus. Defining them here is what lets `sync()` hold plain
// `fn` pointers to the verification functions instead of boxed closures.
// ---------------------------------------------------------------------------

/// Values derived while running the cheap block checks.
///
/// Returned rather than recomputed: `transaction_hashes` costs a hash of every transaction
/// in the block, and the expensive pass needs it again for sighashing.
#[derive(Clone, Debug)]
pub struct CheapBlockChecks {
    pub hash: Hash,
    pub height: Height,
    pub transaction_hashes: std::sync::Arc<[zebra_chain::transaction::Hash]>,
    pub coinbase_tx: std::sync::Arc<zebra_chain::transaction::Transaction>,
    /// The block subsidy and the change it makes to the deferred pool, or `None` once the subsidy
    /// depends on the pools after the parent block. The state then checks the subsidy, funding
    /// streams and miner fees in contextual validation.
    pub expected_subsidy_and_deferred_pool_balance_change: Option<(
        zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>,
        zebra_chain::amount::DeferredPoolBalanceChange,
    )>,
}

/// A block verification failure.
///
/// `misbehavior_score` mirrors `zebra_consensus::RouterError::misbehavior_score()`, so the
/// caller can weight or drop a peer without needing to name the consensus error types.
#[derive(Clone, Debug)]
pub struct BlockVerifyError {
    pub msg: String,
    pub misbehavior_score: u32,
}

/// The synchronous verification entry points, injected from zebrad.
///
/// Plain `fn` pointers, not closures: these functions capture nothing, so there is no
/// allocation and no dynamic dispatch.
#[derive(Clone, Copy)]
pub struct VerifyFns {
    /// Header-only: PoW, difficulty, header time. Runs before the body is trusted.
    pub check_header: fn(
        &zebra_chain::block::Header,
        &zebra_chain::parameters::Network,
        Height,
        chrono::DateTime<chrono::Utc>,
        bool,
    ) -> Result<(), BlockVerifyError>,

    /// Body: binds the transactions to the header (merkle), then the subsidy rules.
    /// Must run before anything trusts the height, including the crosslink gate.
    /// Takes the height `check_header` ran at, and rejects a block whose coinbase disagrees.
    pub check_body: fn(
        &Block,
        &zebra_chain::parameters::Network,
        Height,
    ) -> Result<CheapBlockChecks, BlockVerifyError>,

    /// Whether this copy of a block is the one its header commits to, at the height given: the
    /// part of `check_body` that a peer's forgery fails and no valid block does.
    pub check_copy: fn(
        &Block,
        &zebra_chain::parameters::Network,
        Height,
    ) -> Result<(), BlockVerifyError>,

    pub check_cheap: fn(
        &Block,
        &zebra_chain::parameters::Network,
        chrono::DateTime<chrono::Utc>,
        bool,
    ) -> Result<CheapBlockChecks, BlockVerifyError>,

    pub verify_expensive: fn(
        &Block,
        &zebra_chain::parameters::Network,
        &CheapBlockChecks,
        &dyn Fn(&zebra_chain::transparent::OutPoint) -> Option<zebra_chain::transparent::Utxo>,
    ) -> Result<
        std::collections::HashMap<
            zebra_chain::transparent::OutPoint,
            zebra_chain::transparent::OrderedUtxo,
        >,
        BlockVerifyError,
    >,
}

/// Wait for CPU-only work, joining it unless shutdown discards the result.
///
/// The worker must own only immutable verification inputs: no database handles,
/// writer, chain/BFT locks, or runtime references. Dropping its handle on shutdown
/// leaves at most one read-only proof/key calculation until process exit, just as
/// the process-lifetime Rayon workers do. Database writes are never run here.
fn await_cpu_verification<T>(
    receiver: std::sync::mpsc::Receiver<T>,
    worker: std::thread::JoinHandle<()>,
    should_stop: impl Fn() -> bool,
) -> Option<T> {
    loop {
        if should_stop() { return None; }
        match receiver.recv_timeout(std::time::Duration::from_millis(5)) {
            Ok(result) => {
                if let Err(panic) = worker.join() { std::panic::resume_unwind(panic); }
                return Some(result);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {},
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                if let Err(panic) = worker.join() { std::panic::resume_unwind(panic); }
                panic!("verification worker exited without sending a result");
            }
        }
    }
}

fn verify_expensive_cancellable(
    verify_fns: VerifyFns,
    block: std::sync::Arc<Block>,
    network: zebra_chain::parameters::Network,
    cheap: CheapBlockChecks,
    spent_utxos: std::collections::HashMap<zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo>,
) -> Option<Result<
    std::collections::HashMap<zebra_chain::transparent::OutPoint, zebra_chain::transparent::OrderedUtxo>,
    BlockVerifyError,
>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new().name("block-verifier".to_string()).spawn(move || {
        let lookup = |outpoint: &zebra_chain::transparent::OutPoint| spent_utxos.get(outpoint).cloned();
        let result = (verify_fns.verify_expensive)(&block, &network, &cheap, &lookup);
        let _ = sender.send(result);
    }).expect("unable to start CPU-only verification worker");
    await_cpu_verification(receiver, worker, zebra_chain::shutdown::is_shutting_down)
}

// ---------------------------------------------------------------------------
// Block ingest: the doorway for everything that is NOT new_network's own downloads.
//
// Producers are submit_block (the RPC, and therefore the internal miner) and the crosslink
// test harness. Network-sourced blocks do NOT come through here -- they go straight into
// blocks_to_commit -- so every entry on this queue is a local submission with no retry path
// behind it. That is why the send side applies backpressure instead of dropping.
// ---------------------------------------------------------------------------

/// What happened to a submitted block.
#[derive(Clone, Debug)]
pub enum IngestOutcome {
    /// Verified and committed.
    Committed(Hash),
    /// The state already knows this hash.
    ///
    /// `location` distinguishes best chain from a side chain or the commit queue -- a
    /// distinction `is_duplicate_request()` throws away, and one miners care about.
    Known {
        location: crate::response::KnownBlockLocation,
        height: Height,
    },
    /// Rejected. `misbehavior_score` mirrors the consensus error's own score.
    Failed {
        reason: String,
        misbehavior_score: u32,
    },
    /// Held in the commit queue, waiting on its parent or a BFT decision. It may still commit or
    /// fail later; a submitter hears nothing more.
    Pending {
        reason: String,
    },
}

/// A block submitted from outside new_network, with a channel for the verdict.
pub struct BlockSubmission {
    pub block: std::sync::Arc<Block>,
    pub reply: tokio::sync::oneshot::Sender<IngestOutcome>,
    /// Skip `verify_expensive` (proofs, signatures, scripts) for this block: see
    /// [`submit_trusted_block_to_new_network`].
    pub trusted: bool,
}

/// Bounded, but sized for bulk: the legacy syncer submits here too, and it runs with a
/// download concurrency of 50 and a lookahead. Backpressure still applies -- submitters wait
/// for a slot rather than being dropped -- this just stops the common case blocking.
const BLOCK_SUBMISSION_QUEUE_LEN: usize = 256;

static BLOCK_SUBMISSION_SENDER: std::sync::OnceLock<tokio::sync::mpsc::Sender<BlockSubmission>> =
    std::sync::OnceLock::new();

/// Whether the sync thread has opened its channels, so the blocks and BFT requests sent from now
/// on queue until it takes them. A node on stored state has a tip before then.
pub fn sync_thread_open() -> bool {
    BLOCK_SUBMISSION_SENDER.get().is_some() && SYNC_WAKE_SENDER.get().is_some()
}

/// A stand-in for one STP peer, for tests. Packets sent on `inbound` reach the sync loop exactly
/// as if the network thread had just decrypted and reassembled them from this peer, and every
/// packet the node addresses to the peer comes out of `outbound` instead of a socket. Only the
/// transport is simulated: packet parsing, kill rules, download slots and the commit pipeline are
/// the real ones.
pub struct SyntheticPeer {
    pub address: STPAddress,
    pub inbound: std::sync::mpsc::Sender<Vec<u8>>,
    pub outbound: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    pub events: tokio::sync::mpsc::UnboundedReceiver<SyntheticPeerEvent>,
}

impl SyntheticPeer {
    /// Hands the node `packet` from this peer and wakes the sync loop, as a packet arriving on the
    /// transport does, so it is read on the next tick rather than after the tick's idle wait.
    pub fn send(&self, packet: Vec<u8>) {
        let _ = self.inbound.send(packet);
        wake_sync_thread();
    }
}

#[derive(Clone, Debug)]
pub enum SyntheticPeerEvent {
    /// The node disconnected the peer for misbehaving. The peer stays disconnected.
    Killed(String),
    /// What became of a block the peer delivered. A block held in the commit queue reports
    /// `Pending` once, then its final verdict when it leaves.
    Outcome { hash: Hash, outcome: IngestOutcome },
    /// What the mempool made of a transaction the peer relayed: `taken` when it accepted it or
    /// already had it, and the relay's outcome by name. A transaction left for a busy mempool to
    /// look at later has none yet.
    TxOutcome { id: zebra_chain::transaction::UnminedTxId, taken: bool, outcome: String },
}

/// The sync loop's end of a `SyntheticPeer`.
struct SyntheticPeerLink {
    address: STPAddress,
    inbound: std::sync::mpsc::Receiver<Vec<u8>>,
    outbound: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    events: tokio::sync::mpsc::UnboundedSender<SyntheticPeerEvent>,
    alive: bool,
}

/// Picked up by the sync loop at the top of its next tick.
static SYNTHETIC_PEERS_TO_ATTACH: std::sync::Mutex<Vec<SyntheticPeerLink>> = std::sync::Mutex::new(Vec::new());

/// Connects synthetic peer `index` to the running node. Distinct indices are distinct peers.
///
/// Turns the debug-build traps off for the process: a node killing a peer that sent it bad data
/// is behaviour tests assert on, and in debug builds the kill path would otherwise stop the
/// process.
pub fn attach_synthetic_peer(index: u16) -> SyntheticPeer {
    tenderlink::DBG_TRAPS.store(false, std::sync::atomic::Ordering::Relaxed);

    // 127.2.x.y is loopback nobody listens on, so if the address is ever gossiped or dialled,
    // nothing answers. The key's first two bytes make the ConnectionKey unique per index.
    let [hi, lo] = index.to_be_bytes();
    let mut key = vec![0x5e; 32];
    key[..2].copy_from_slice(&index.to_le_bytes());
    let address = STPAddress {
        ip: std::net::Ipv4Addr::new(127, 2, hi, lo).to_ipv6_mapped(),
        port: 8233,
        magic1: CRYPTO_MAGIC,
        key,
    };

    let (inbound_tx, inbound_rx) = std::sync::mpsc::channel();
    let (outbound_tx, outbound_rx) = tokio::sync::mpsc::unbounded_channel();
    let (events_tx, events_rx) = tokio::sync::mpsc::unbounded_channel();
    SYNTHETIC_PEERS_TO_ATTACH.lock().unwrap().push(SyntheticPeerLink {
        address: address.clone(),
        inbound: inbound_rx,
        outbound: outbound_tx,
        events: events_tx,
        alive: true,
    });
    SyntheticPeer { address, inbound: inbound_tx, outbound: outbound_rx, events: events_rx }
}

/// The largest STATUS packet `status_packet` makes. A node that gets a larger one drops its sender.
pub const STATUS_PACKET_MAX_SIZE: usize = 1 + 1 + MAX_BLOCKS_TO_QUEUE_TO_COMMIT * 32 + PACKET_STATUS_MAX_SIZE;

/// A STATUS packet: the queued hashes, then `chains` as a hash tree. The sync loop sends its own
/// status with this, so a synthetic peer's status is encoded identically.
pub fn status_packet(queued: &[Hash], chains: &NearTipChains, tip_height_override: Option<u32>) -> Vec<u8> {
    let queue_len = queued.len().min(MAX_BLOCKS_TO_QUEUE_TO_COMMIT);
    let (mut buf, mut o) = ([0u8; STATUS_PACKET_MAX_SIZE], 0);
    o += PACKET_TYPE_STATUS.write_to(&mut buf[o..]);
    o += (queue_len as u8)  .write_to(&mut buf[o..]);
    for queued_hash in &queued[..queue_len] {
        o += queued_hash.0.write_to(&mut buf[o..]);
    }
    o += chains.write_to(&mut buf[o..], tip_height_override);
    Vec::from(&buf[..o])
}

/// The BLOCK_CHUNK packets that answer a request for `serialized`, a block and its certificate's
/// signatures, from `offset` on.
///
/// A valid block fits in one STP message. Delivery is best effort, so keep the
/// download slot, backoff and timeout. Resume partial transfers at the end of
/// the highest contiguous prefix.
pub fn block_chunk_packets(serialized: &[u8], height: u32, hash: Hash, offset: usize) -> Vec<Vec<u8>> {
    chunk_packets(serialized, true, height, hash, offset)
}

fn chunk_packets(serialized: &[u8], with_signatures: bool, height: u32, hash: Hash, offset: usize) -> Vec<Vec<u8>> {
    let total_size: u32 = serialized.len().try_into().unwrap();
    let height_hash = HeightAndHashOr0 { height: block::Height(height), hash_or_0: hash };

    let mut packets = Vec::new();
    for (chunk_i, chunk) in serialized[offset..].chunks(BLOCK_RESPONSE_MAX_PAYLOAD).enumerate() {
        let hdr = PeerPowBlockResponseChunkHdr {
            offset: (offset + chunk_i * BLOCK_RESPONSE_MAX_PAYLOAD) as u32,
            size: total_size,
            height_hash,
            with_signatures,
        };
        let mut hdr_buf = [0u8; BLOCK_RESPONSE_MAX_MESSAGE - BLOCK_RESPONSE_MAX_PAYLOAD];
        let mut o = 0;
        o += PACKET_TYPE_BLOCK_CHUNK.write_to(&mut hdr_buf[o..]);
        o += hdr.write_to(&mut hdr_buf[o..]);
        let mut packet = Vec::with_capacity(o + chunk.len());
        packet.extend_from_slice(&hdr_buf[..o]);
        packet.extend_from_slice(chunk);
        packets.push(packet);
    }
    packets
}

/// A zero hash asks by height alone.
fn block_request_packet(height_hash: HeightAndHashOr0, with_signatures: bool, offset: u32) -> Vec<u8> {
    let mut buf = [0u8; JUMBO_FRAG_SIZE];
    let mut o = 0;
    o += PACKET_TYPE_BLOCK_REQ.write_to(&mut buf[o..]);
    o += PeerPowBlockRequest { height_hash, offset, with_signatures }.write_to(&mut buf[o..]);
    Vec::from(&buf[..o])
}

/// The height of the block under `hash`, or `u32::MAX` if it is not here. It comes from the index of
/// hashes: a request costs its sender a few bytes, and the block itself is read only once the send
/// budget admits the response.
fn height_or_max(read_state: &ReadState, hash: Hash) -> Height {
    read_state.known_block(hash).map_or(Height(u32::MAX), |known| known.height)
}

/// `block` with its certificate's signatures, if it or this node's database has them. They are as
/// unverified as the block's own.
fn with_stored_signatures(read_state: &ReadState, mut block: std::sync::Arc<Block>) -> std::sync::Arc<Block> {
    if !block.holds_signatures() {
        let pointer = read_state.db_clone().with_stored_signatures(block.fat_pointer_to_tfc.clone());
        std::sync::Arc::make_mut(&mut block).fat_pointer_to_tfc = pointer;
    }
    block
}

/// `(height, hash, offset)` if `packet` is a BLOCK_REQ for a block and its certificate's signatures.
/// A zero hash asks by height alone.
pub fn parse_block_request(packet: &[u8]) -> Option<(u32, Hash, u32)> {
    let mut msg = packet;
    if u8::read_from(&mut msg)? != PACKET_TYPE_BLOCK_REQ {
        return None;
    }
    let request = PeerPowBlockRequest::read_from(&mut msg).filter(|request| request.with_signatures)?;
    Some((request.height_hash.height.0, request.height_hash.hash_or_0, request.offset))
}

/// Blocks that peers claim to have (from the near-tip trees they send in STATUS
/// packets) but that are absent from our own near-tip chains. Deduplicated across
/// peers. Refreshed by the sync loop on the status cadence; readers (e.g. the
/// visualizer) lock and clone at any time.
///
/// NOTE: a branch sharing no run with our near-tip chains is attested whole, so it
/// may include old blocks we do have (below our comparison window); filter against
/// the state if that matters.
pub static PEER_ATTESTED_BLOCKS: std::sync::Mutex<Vec<ShadowBlock>> = std::sync::Mutex::new(Vec::new());

/// Connected STP peer sockets, shared by the GUI, RPCs and health checks. The sync loop
/// replaces this snapshot whenever it refreshes the connection set. Keep one entry per
/// connection, even if different STP identities use the same socket.
pub static POW_PEERS: std::sync::LazyLock<tokio::sync::watch::Sender<Vec<std::net::SocketAddr>>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::channel(Vec::new()).0);

/// Where block downloads are headed, and whether a proof backs it, for the GUI and for zebrad's
/// sync status. The sync loop replaces it on each download pass.
pub static SYNC_SIGNAL: std::sync::Mutex<flyclient::SyncSignal> =
    std::sync::Mutex::new(flyclient::SyncSignal {
        peers_with_tips: 0,
        blocks_behind: 0,
        asking_for_proof: false,
        our_tip_height: 0,
        target: flyclient::SyncTarget::AtTip,
        heavier_fork_height: None,
    });

/// The clock the sync loop's deadlines, backoffs and relay timers run on: the real one on a node,
/// and a test's supplied one (`zebra_debug_time::advance_instant`), which the BFT engine runs on
/// too, so one schedule moves both. Waits that only pace the loop, and measurements, stay on the
/// real clock.
fn clock() -> std::time::Instant {
    zebra_debug_time::std_instant_now()
}

/// Sync loop ticks finished: each has committed whatever in its queue could be, sent its requests
/// and handled the packets that reached it. Something waiting to see what the loop makes of work
/// already queued waits for this to move twice, since the tick in progress may be past its commits.
pub static SYNC_TICKS_DONE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Starts the sync loop's next tick at once, as a local block submission does.
pub fn wake_sync_loop_now() {
    wake_sync_thread_now();
}

/// The mining switch version at template acquisition. Never mark changes seen on
/// this receiver. Even a quick off/on cycle must retire work from the old session.
#[derive(Clone, Debug)]
pub struct MiningSession(tokio::sync::watch::Receiver<bool>);

impl MiningSession {
    pub fn new(enabled: &tokio::sync::watch::Receiver<bool>) -> Self {
        Self(enabled.clone())
    }

    pub fn is_current(&self) -> bool {
        self.if_current(|| ()).is_some()
    }

    /// The read guard excludes a switch change until the synchronous handoff finishes.
    pub fn if_current<T>(&self, handoff: impl FnOnce() -> T) -> Option<T> {
        let enabled = self.0.borrow();
        (*enabled && !enabled.has_changed()).then(handoff)
    }
}

#[test]
fn mining_switch_fences_work_even_after_reenable() {
    let (switch, mut enabled) = tokio::sync::watch::channel(true);
    let old = MiningSession::new(&enabled);
    assert_eq!(old.if_current(|| 1), Some(1));
    switch.send_replace(false);
    assert!(!old.is_current());
    switch.send_replace(true);
    enabled.borrow_and_update();
    assert!(old.if_current(|| panic!("stale block submitted")).is_none());
    assert!(MiningSession::new(&enabled).is_current());
}

/// Submit a block to new_network and wait for its verdict.
///
/// Applies backpressure rather than dropping: nothing re-submits a miner's solved block, so a
/// silent drop loses it. Never blocks the calling task -- `reserve()` yields instead.
pub async fn submit_block_to_new_network(
    block: std::sync::Arc<Block>,
    timeout: std::time::Duration,
) -> Result<IngestOutcome, String> {
    submit_to_new_network(block, false, timeout, None).await
}

/// Internal mining shares the RPC admission path, with one final check after backpressure.
pub async fn submit_mined_block(
    block: std::sync::Arc<Block>,
    timeout: std::time::Duration,
    session: &MiningSession,
) -> Result<IngestOutcome, String> {
    submit_to_new_network(block, false, timeout, Some(session)).await
}

/// Submit a block the caller vouches for, such as one from a chain prefix this node exported
/// earlier, and wait for its verdict.
///
/// It takes the same path as [`submit_block_to_new_network`] -- header and PoW, body, the
/// crosslink fat-pointer gate, and contextual validation with its staking and finality effects --
/// except that `verify_expensive` is skipped: no proofs, signatures or scripts are checked. The
/// transparent outputs that check would have returned are computed directly instead. Only for
/// bytes whose origin the caller trusts; blocks from the network are never trusted.
pub async fn submit_trusted_block_to_new_network(
    block: std::sync::Arc<Block>,
    timeout: std::time::Duration,
) -> Result<IngestOutcome, String> {
    submit_to_new_network(block, true, timeout, None).await
}

async fn submit_to_new_network(
    block: std::sync::Arc<Block>,
    trusted: bool,
    timeout: std::time::Duration,
    session: Option<&MiningSession>,
) -> Result<IngestOutcome, String> {
    let Some(tx) = BLOCK_SUBMISSION_SENDER.get() else {
        return Err("new_network is not running".to_string());
    };

    let permit = match tokio::time::timeout(timeout, tx.reserve()).await {
        Ok(Ok(permit)) => permit,
        Ok(Err(_)) => return Err("new_network stopped accepting blocks".to_string()),
        Err(_) => return Err("timed out waiting for the block ingest queue".to_string()),
    };

    let (reply, rx) = tokio::sync::oneshot::channel();
    let send = || permit.send(BlockSubmission { block, reply, trusted });
    if let Some(session) = session {
        session.if_current(send).ok_or("mining session ended")?;
    } else {
        send();
    }
    wake_sync_thread_now();

    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(_)) => Err("new_network dropped the reply channel".to_string()),
        Err(_) => Err("timed out waiting for the block verdict".to_string()),
    }
}

// The fate table: one entry per block in blocks_to_commit, holding everyone owed word of what
// becomes of it. Blocks leave the queue only through settle_fate(), so nobody is left waiting.
#[derive(Default)]
struct BlockFate {
    reply: Option<tokio::sync::oneshot::Sender<IngestOutcome>>,
    delivered_by: Option<ConnectionKey>,
    observation: Option<block_observation::Request>,
    cheap_checks: Option<CheapBlockChecks>,
    pending_told: bool,
    /// Submitted with [`submit_trusted_block_to_new_network`]: `verify_expensive` is skipped.
    trusted: bool,
    deferred_since: Option<std::time::Instant>,
    next_stall_warning: Option<std::time::Instant>,
}

impl BlockFate {
    /// Warns once the block has stayed deferred for `DEFERRED_BLOCK_WARN_INTERVAL`, and again
    /// each interval after. The retry itself is silent, so without this a deferral that never
    /// resolves shows only as a tip that stops moving.
    fn warn_if_stalled(&mut self, height: u32, hash: Hash, reason: std::fmt::Arguments) {
        let now = clock();
        let since = *self.deferred_since.get_or_insert(now);
        let next = self.next_stall_warning.get_or_insert(since + DEFERRED_BLOCK_WARN_INTERVAL);
        if now >= *next {
            *next = now + DEFERRED_BLOCK_WARN_INTERVAL;
            tracing::warn!(
                "NewNet: block @ {height}, {hash} has been deferred for {}s, and the chain cannot advance past it until it commits: {reason}",
                since.elapsed().as_secs(),
            );
        }
    }

    fn tell(&mut self, synthetic_peers: &[SyntheticPeerLink], hash: Hash, outcome: IngestOutcome) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(outcome.clone());
        }
        if let Some(key) = self.delivered_by {
            tell_synthetic_peer(synthetic_peers, key, hash, outcome);
        }
    }

    fn tell_pending(&mut self, synthetic_peers: &[SyntheticPeerLink], hash: Hash, reason: std::fmt::Arguments) {
        if !self.pending_told {
            self.pending_told = true;
            self.tell(synthetic_peers, hash, IngestOutcome::Pending { reason: reason.to_string() });
        }
    }
}

/// Takes the block's entry out of the fate table and answers everyone waiting on it. Returns the
/// peer that delivered it.
fn settle_fate(fates: &mut HashMap<Hash, BlockFate>, synthetic_peers: &[SyntheticPeerLink], hash: Hash, outcome: IngestOutcome) -> Option<ConnectionKey> {
    let mut fate = fates.remove(&hash).expect("every queued block has a fate");
    fate.tell(synthetic_peers, hash, outcome);
    fate.delivered_by
}

fn tell_synthetic_peer(synthetic_peers: &[SyntheticPeerLink], key: ConnectionKey, hash: Hash, outcome: IngestOutcome) {
    if let Some(synthetic) = synthetic_peers.iter().find(|p| p.address.connection_key() == key) {
        let _ = synthetic.events.send(SyntheticPeerEvent::Outcome { hash, outcome });
    }
}

fn known_outcome(read_state: &ReadState, hash: Hash) -> Option<IngestOutcome> {
    read_state.known_block(hash).map(|known| IngestOutcome::Known { location: known.location, height: known.height })
}

// Peer-served bytes that failed verification under a block hash. What failed decides who waits:
//
// - The block: the bytes are the ones its header commits to, or what fails is in the header, so
//   every peer's copy fails the same way. The hash goes unrequested from every peer until
//   `retry_at`, and longer after each strike, so a bad block that many honest peers hold is not
//   downloaded from each of them in turn.
// - The copy: the bytes are not the ones the header commits to, or the certificate's signatures,
//   which no header commits to, do not verify. The hash covers only the header, so any peer can
//   serve such a copy of an honest block, and no honest peer does. It says nothing about the block,
//   so no other peer waits. The merkle root, the height and the seats of the certificate's signers
//   are checked when the copy arrives (`check_served_block`), and a peer whose copy fails one of
//   them is dropped. The block commitment, which covers the transactions' signatures and proofs and
//   the fat pointer's vote and signers, needs the parent's histories, so it and the certificate's
//   signatures are checked once the parent is committed; until then such a copy keeps its hash's
//   place in the queue. A block whose own commitment is wrong looks the same as such a copy, so no
//   other peer waits for it either.
//
// Either way the peers that served it are not asked for the hash again while the entry lives, and
// each failure renews the entry, so a hash costs at most one bad copy per connection until
// REJECTED_BLOCK_BACKOFF_MAX passes without one.
struct Rejection {
    strikes: u32,
    retry_at: std::time::Instant,
    /// Only connected peers (pruned each download pass), so the connection caps bound it.
    served_by: Vec<ConnectionKey>,
}

/// Checks a block a peer served, whose coinbase names `height`, before it takes its hash's place in
/// the queue, where a forged body would keep the honest copies out until the parent commits. A
/// failure that scores is the server's fault: a node serves only blocks it has committed.
///
/// The header goes first: until its proof of work is checked a served block costs its sender
/// nothing, and hashing its transactions costs us. The commit loop checks it again, as a block
/// submitted to this node never comes through here and the clock moves while a block waits.
fn check_served_block(
    block: &Block,
    height: Height,
    network: &zebra_chain::parameters::Network,
    now: chrono::DateTime<chrono::Utc>,
    verify_fns: &VerifyFns,
) -> Result<(), BlockVerifyError> {
    if !network.disable_pow() {
        (verify_fns.check_header)(&block.header, network, height, now, true)
            .map_err(|err| BlockVerifyError { msg: format!("header: {}", err.msg), ..err })?;
    }
    // Full score: only a server's own forgery fails this, whatever the error would score elsewhere.
    (verify_fns.check_copy)(block, network, height)
        .map_err(|err| BlockVerifyError { misbehavior_score: 100, ..err })
}

/// Whether a block that failed its commitment check did so because this copy of it is bad. The
/// merkle root and the height held when the copy arrived, so copies can still differ in what else
/// the hash leaves out: the auth data and the fat pointer. The header commits to the first from NU5
/// and to the second from the Crosslink upgrade, and a pointer it cannot commit to, or one that
/// cannot follow the parent's, may be the copy's alone. Every other error is about the block: its
/// height does not follow its parent's, its commitment does not parse, its history root is wrong, or
/// its commitment binds a pointer that is invalid here.
fn commitment_blames_the_copy(commitment: Result<(), crate::ValidateContextError>) -> bool {
    use zebra_chain::block::CommitmentError::{FatPointerWithoutCommitment, InvalidChainHistoryBlockTxAuthCommitment, InvalidPointerHistory};
    matches!(commitment, Err(crate::ValidateContextError::InvalidBlockCommitment(
        InvalidChainHistoryBlockTxAuthCommitment { .. } | FatPointerWithoutCommitment | InvalidPointerHistory)))
}

/// Adds a strike against `key`, a block's hash or a peer, and backs off from it.
fn note_rejection<K: Eq + std::hash::Hash>(rejections: &mut HashMap<K, Rejection>, key: K) -> &mut Rejection {
    let now = clock();
    let rejection = rejections.entry(key).or_insert(Rejection { strikes: 0, retry_at: now, served_by: Vec::new() });
    rejection.strikes += 1;
    let backoff = REJECTED_BLOCK_BACKOFF_MIN.saturating_mul(1 << (rejection.strikes - 1).min(16));
    rejection.retry_at = now + backoff.min(REJECTED_BLOCK_BACKOFF_MAX);
    rejection
}

/// A copy of the block under `hash` is bad, which adds no strike and no wait. The entry then lives
/// as long as one whose backoff has just run out.
fn note_rejected_copy(rejections: &mut HashMap<Hash, Rejection>, hash: Hash) -> &mut Rejection {
    let now = clock();
    let rejection = rejections.entry(hash).or_insert(Rejection { strikes: 0, retry_at: now, served_by: Vec::new() });
    rejection.retry_at = rejection.retry_at.max(now);
    rejection
}

fn note_rejected_server(rejection: &mut Rejection, server: ConnectionKey) {
    if !rejection.served_by.contains(&server) {
        rejection.served_by.push(server);
    }
}

fn is_backing_off<K: Eq + std::hash::Hash>(rejections: &HashMap<K, Rejection>, key: K) -> bool {
    rejections.get(&key).is_some_and(|rejection| clock() < rejection.retry_at)
}

/// Whether `hash` should not be requested from `server` now: it is backing off, or `server`
/// already served bytes under it that failed.
fn is_backing_off_from(rejections: &HashMap<Hash, Rejection>, hash: Hash, server: ConnectionKey) -> bool {
    rejections.get(&hash).is_some_and(|rejection| clock() < rejection.retry_at || rejection.served_by.contains(&server))
}

fn kill_peer(
    current_connections: &mut Vec<(STPAddress, [u8; 64])>,
    peer_manager: &mut PeerManager,
    synthetic_peers: &mut [SyntheticPeerLink],
    address: &STPAddress,
    reason: String,
) {
    tracing::warn!(name: "network.peer_dropped", peer = ?address, %reason);
    let key = address.connection_key();
    // Leaving it out of the next wanted list is how the shared transport hears of the kill.
    let () = tenderlink::transport::ASSUME_WANTED_OMITS_ONLY_KILLS;
    peer_manager.forget(current_connections, address);
    if let Some(synthetic) = synthetic_peers.iter_mut().find(|p| p.address.connection_key() == key) {
        synthetic.alive = false;
        let _ = synthetic.events.send(SyntheticPeerEvent::Killed(reason));
    }
}

// Which cached block to evict when the cache is full. The queue is kept sorted by height,
// and the low blocks are the next in line to commit, so evict from the top: prefer the
// highest block whose parent is neither committed nor queued (a tail that can't commit any
// time soon); if everything connects, take the highest. The lowest block is never picked --
// even "dangling" it's the closest to committable (its parent is the most imminent arrival).
fn eviction_index(blocks_to_commit: &[(Hash, std::sync::Arc<Block>)], read_state: &ReadState) -> Option<usize> {
    if blocks_to_commit.is_empty() {
        return None;
    }
    let queued: HashSet<Hash> = blocks_to_commit.iter().map(|(hash, _)| *hash).collect();
    for (i, (_, block)) in blocks_to_commit.iter().enumerate().rev() {
        if i == 0 {
            break;
        }
        let parent = block.header.previous_block_hash;
        if !queued.contains(&parent) && read_state.known_block(parent).is_none() {
            return Some(i);
        }
    }
    Some(blocks_to_commit.len() - 1)
}

pub fn sync(
    config: &crate::config::Config,
    read_state: ReadState,
    rt: tokio::runtime::Handle,
    verify_fns: VerifyFns,
    // The finalizer identity and BFT peers; `None` runs no BFT at all (every non-null fat
    // pointer then stays unresolvable, so only pre-activation chains sync).
    bft: Option<bft::BftLaunch>,
    // The block writer. This loop owns it, so every mutation of the chain state happens on
    // this thread, in a known order, with the result available synchronously.
    mut block_writer: crate::service::write::WriteBlockWorkerTask,
    genesis: std::sync::Arc<Block>,
    // The mempool, for relaying transactions over our own connections; `None` relays none.
    tx_relay: Option<tx_relay::TxRelayLaunch>,
) {
    // Transaction relay over our own connections: the mempool bridge, relay's bookkeeping,
    // the connections it knows of, what it wants done, and whether it is active this tick.
    let tx_bridge = tx_relay.map(|launch| tx_relay_bridge::spawn(&rt, launch));
    let mut tx_state = tx_relay_state::TxRelay::default();
    let mut tx_live: HashSet<ConnectionKey> = HashSet::new();
    let mut tx_outs: Vec<tx_relay_state::Out> = Vec::new();
    let mut tx_relay_active = false;
    // Bytes of each peer's TX bodies queued to the bridge to decode.
    let mut tx_decoding: HashMap<ConnectionKey, u64> = HashMap::new();
    let (submit_tx, mut submit_rx) = tokio::sync::mpsc::channel(BLOCK_SUBMISSION_QUEUE_LEN);
    let _ = BLOCK_SUBMISSION_SENDER.set(submit_tx);
    // Opened with the submission channel, so `sync_thread_open` covers both: BFT requests sent
    // from then on queue until the loop starts.
    let (wake_tx, wake_rx) = std::sync::mpsc::channel();
    let _ = SYNC_WAKE_SENDER.set(wake_tx);
    let mut sync_wakes = SyncWakes { rx: wake_rx, woken: false, woken_now: false };

    // Commit genesis before anything waits on a tip. This loop owns the writer, so nothing else
    // can do it -- and `get_tips_blocking` below spins until a finalized tip exists, which would
    // never happen.
    if read_state.finalized_tip().is_none() {
        match block_writer.commit_genesis(genesis) {
            Ok(hash) => tracing::info!("NewNet: committed genesis {hash}"),
            Err(err) => panic!("could not commit genesis block: {err}"),
        }
    }
    let mut fates: HashMap<Hash, BlockFate> = HashMap::new();
    let mut rejections: HashMap<Hash, Rejection> = HashMap::new();
    // When the sync loop last committed a block, on any chain.
    let mut last_commit = clock();
    let mut peers_to_kill: Vec<(ConnectionKey, String)> = Vec::new();

    {
        let ((tip_height, tip_hash), (finalized_tip_height, finalized_tip_hash)) = get_tips_blocking(&read_state);
        tracing::info!(name: "sync.started", height = tip_height.0, hash = %tip_hash, finalized_height = finalized_tip_height.0, finalized_hash = %finalized_tip_hash);
        assert!(finalized_tip_height <= tip_height);
    }


    // Keypair setup
    let network_keypair;
    if let Some(string_seed) = &config.network_identity_seed_string {
        let hash = *blake3::hash(string_seed.as_bytes()).as_bytes();
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&hash);
        network_keypair = new_keypair_from_connect_magic1_with_seed(CRYPTO_MAGIC, seed).unwrap();
    }
    else {
        network_keypair = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
    }

    // STP networking setup
    socket_setup();
    monotonic_clock_setup();

    let actual_network_local_port : u16 = {
        if config.network_local_port == 0 {
            // A random port that a probe could bind: another process, or another node on this
            // machine, may hold any one of them, and the transport aborts on a port it cannot
            // bind. The probe and the transport's bind can still race, but rarely.
            use rand::Rng;
            let free = |port: u16| {
                std::net::UdpSocket::bind((std::net::Ipv6Addr::UNSPECIFIED, port)).is_ok()
                    && std::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).is_ok()
            };
            let random_port = || rand::rng().next_u32() as u16 % 45869 + 2000;
            (0..64).map(|_| random_port()).find(|&port| free(port)).unwrap_or_else(random_port)
        } else {
            config.network_local_port
        }
    };

    let my_keypairs = vec![network_keypair.clone()];
    // One endpoint, key and port for the node: tenderlink attaches to the same transport when
    // it starts (`bft::BftNetwork`).
    // small min keeps the send buffer rate-adaptive (clamp(1s * rate, 512KiB, 256MiB)) instead of a flat 256MiB/conn
    let limits = TransportLimits {
        application_id: application_id(read_state.network().magic().0),
        max_upload_bytes_per_second: config.network_max_upload_bytes_per_second,
        max_download_bytes_per_second: config.network_max_download_bytes_per_second,
        max_inbound_connections: config.network_max_stp_inbound_connections,
        max_outbound_connections: config.network_max_stp_outbound_connections,
        max_pending_connects: config.network_public_peer_policy.as_ref().map_or_else(
            || TransportLimits::default().max_pending_connects, |policy| policy.pending),
        rate_limits: RateLimits {
            out_total: config.network_stp_upload_pps,
            in_total: config.network_stp_download_pps,
            ..RateLimits::default()
        },
        ..TransportLimits::default()
    };
    tracing::info!(
        inbound_sessions = limits.max_inbound_connections,
        outbound_sessions = limits.max_outbound_connections,
        upload_pps = ?limits.rate_limits.out_total,
        download_pps = ?limits.rate_limits.in_total,
        "NewNet: STP limits configured"
    );
    let shared_transport = match config.network_bind_ip {
        Some(ip) => SharedTransport::with_bind_ip(
            my_keypairs.clone(), actual_network_local_port, None,
            (1_000_000, 512 * 1024, 256 * 1024 * 1024), limits, ip,
        ),
        None => SharedTransport::with_limits(
            my_keypairs.clone(), actual_network_local_port, None,
            (1_000_000, 512 * 1024, 256 * 1024 * 1024), limits,
        ),
    };
    // Packets that arrive between ticks start the next tick (WOKEN_TICK_MIN_MS apart), rather
    // than waiting out the tick's idle part.
    let mut network_thread_handle = shared_transport.attach_with_waker(Consumer::Base, std::sync::Arc::new(wake_sync_thread));
    // Sized from the per-(peer, channel) byte cap the transport actually enforces, which is
    // what bounds the responder's Bulk backlog ahead of our block (see `block_response_deadline`).
    let block_response_deadline = block_response_deadline(network_thread_handle.limits().peer_outbox_bytes as u64);
    tracing::info!("NewNet: Bound to port {}", actual_network_local_port);
    // A fresh peer string for other nodes' network_initial_peers (replace the IP with this
    // node's reachable one). 1.x and 0.x configs name peers with older selectors, which
    // `initial_peer` replaces with this one.
    let local_ip = config.network_bind_ip.map(|ip| match ip {
        std::net::IpAddr::V4(ip) => ip.to_ipv6_mapped(),
        std::net::IpAddr::V6(ip) => ip,
    }).unwrap_or(std::net::Ipv6Addr::LOCALHOST);
    let local_address = STPAddress::from(local_ip, actual_network_local_port, &network_keypair);
    tracing::info!(name: "network.listening", address = ?local_address);

    let mut current_connections = Vec::<(STPAddress, [u8; 64])>::new();
    let mut native_history_observations = NativeHistoryObservations::default();
    let mut initiate_connections = Vec::<STPAddress>::new();
    let mut packets_to_send: Vec<(ConnectionKey, Vec<u8>)> = Vec::new();
    // Whole-block responses travel on the transport's bulk channel, so this node's status and
    // requests to the same peer are not queued behind them.
    let mut bulk_packets_to_send: Vec<(ConnectionKey, Vec<u8>)> = Vec::new();
    let mut fly_peers: HashMap<ConnectionKey, flyclient::PeerState> = HashMap::new();
    let fly_nodes = flyclient::NodeCache::default();
    let fly_thread = flyclient::ProofThread::start(read_state.network().clone(), PACKET_TYPE_FLY_PROOF);
    // Our finalized height and best tip, and what our chain weighs there.
    let mut fly_our_work: (u32, Option<(Height, Hash)>, Option<flyclient::OurWork>) = (u32::MAX, None, None);
    let mut fly_lead_watch = flyclient::LeadWatch::default();
    let mut synthetic_peers: Vec<SyntheticPeerLink> = Vec::new();
    // Parse and connect to initial peers
    let mut initial_peer_addresses: Vec<STPAddress> = Vec::new();
    for peer_str in &config.network_initial_peers {
        let address = match initial_peer(peer_str) {
            InitialPeer::Dial(address) => address,
            InitialPeer::Skipped(why) => {
                tracing::warn!("NewNet: Not dialling initial peer {peer_str}: {why}");
                continue;
            }
        };
        tracing::info!("NewNet: Connecting to peer: {:?}", address);
        initiate_connections.push(address.clone());
        initial_peer_addresses.push(address);
    }

    let seed_capture = match network_trace::Capture::from_env(&initial_peer_addresses) {
        Ok(capture) => capture,
        Err(error) => {
            tracing::error!(%error, "Could not start seed trace");
            None
        }
    };
    if let Some(capture) = &seed_capture {
        shared_transport.set_seed_trace(capture.observer());
    }

    shared_transport.set_configured_seed_order(initial_peer_addresses.iter().map(|address| address.connection_key()));
    shared_transport.set_seed_recovery_floor(config.network_seed_recovery_min_ordinary);
    shared_transport.set_seed_recall_grace(std::time::Duration::from_secs(config.network_seed_recall_grace_secs));
    if let Some(policy) = &config.network_public_peer_policy {
        config.validate_public_peer_policy().expect("invalid public peer settings");
        shared_transport.set_joint_dial_policy(Some(policy.shares())).expect("validated joint capacity");
        shared_transport.set_shared_lease_policy(policy.shared_lease_policy()).expect("validated shared lease policy");
        shared_transport.set_authenticated_admission(Some(policy.admission(&network_thread_handle.limits())))
            .expect("validated inbox capacity");
    }
    if config.network_connect_only {
        shared_transport.dial_only(initial_peer_addresses.iter().map(|address| address.connection_key()).collect());
        tracing::info!("NewNet: Dialling only the {} initial peers (network_connect_only)", initial_peer_addresses.len());
    }

    tracing::info!("NewNet: STP setup complete, port={}, peers={}", actual_network_local_port, initial_peer_addresses.len());

    // Tenderlink shares this node's transport, key and port, and starts from its initial peers.
    let mut bft = bft;
    if let Some(launch) = bft.as_mut() {
        launch.network = Some(bft::BftNetwork {
            public_peer_policy: config.network_public_peer_policy.is_some(),
            transport: shared_transport.clone(),
            keypair: network_keypair.clone(),
            port: actual_network_local_port,
            seeds: initial_peer_addresses.clone(),
        });
    }
    // BFT restores its persisted chain against the bc-chain, so this runs after genesis is in.
    network_trace::status::start();
    let lifetime = block_writer.begin_finality_trace();
    let mut bft_runner = bft::BftRunner::new(bft, config, &read_state, &mut block_writer, rt.clone());
    block_writer.start_fork_trace(lifetime);
    let mut proof_threads = proof_threads::start(config, &block_writer.finalized_state.db);
    let mut proof_requests_to_serve: Vec<(ConnectionKey, proof_sync::Chain, proof_sync::Ask)> = Vec::new();
    let mut signatures_received = certificate_sync::SignaturesReceived::default();
    let mut bft_startup_hold_until = bft_runner.spawn_deferred.then(|| clock() + BFT_STARTUP_HOLD);
    let crosslink_params = read_state.network().crosslink_parameters();

    // Sync state
    let tick_duration = std::time::Duration::from_millis(IDLE_MS);
    let woken_tick_min = std::time::Duration::from_millis(WOKEN_TICK_MIN_MS);
    let status_interval = std::time::Duration::from_millis(STATUS_MS);
    let dl_init_interval = std::time::Duration::from_millis(BLOCK_SEND_MS);
    let peer_gossip_interval = std::time::Duration::from_millis(PEER_GOSSIP_MS);
    let peer_connect_interval = std::time::Duration::from_millis(PEER_CONNECT_MS);
    let peer_request_interval = std::time::Duration::from_millis(PEER_REQUEST_MS);

    let mut blocks_to_commit:  Vec<(Hash, std::sync::Arc<Block>)>     = Vec::new();
    let mut blocks_to_send:    Vec<(ConnectionKey, Hash, u32, usize, bool)> = Vec::new();
    let mut serialized_blocks = SerializedBlocks::new(config.network_serialized_block_cache_bytes);

    let mut peer_rng = rand::rng();
    let seed_count = shared_transport.connectivity().configured;
    let mut peer_manager = PeerManager::new(local_address, initial_peer_addresses, peer_rng.random());
    let mut public_policy = public_peers::Controller::start(&mut peer_manager, config, read_state.network(), seed_count)
        .expect("cannot initialize configured public peer policy");
    if let Some(capture) = &seed_capture {
        peer_manager.set_seed_trace(capture.observer());
    }
    let mut peers: HashMap<ConnectionKey, Peer> = HashMap::new();

    #[allow(non_snake_case)] // temporary counter, named so a later grep finds it
    let mut XXX_tick_loop_counter = 0usize;

    let mut next_status       = clock();
    // The tip hash in the last STATUS we sent, so a new one can be advertised immediately
    // instead of waiting out the heartbeat.
    let mut last_status_tip: Option<Hash> = None;
    let mut next_dl_init      = clock();
    // When the last download pass ran, in real time (see DL_INIT_WOKEN_MIN_MS), and whether a
    // STATUS has asked for one since.
    let mut last_dl_init      = std::time::Instant::now();
    let mut dl_init_wanted    = false;
    let mut next_peer_gossip  = clock();
    let mut next_peer_connect = clock();
    let mut next_peer_request = clock();
    let mut next_attested_publish = clock();


    // Lite checkpoint: enforced at the commit-queue push, and stays armed forever.
    let checkpoint = Checkpoint::from_config(&config.network_checkpoint);
    // while false we need to filter out peers who do not have the checkpoint
    let mut checkpoint_committed_locally = match &checkpoint {
        None => true,
        Some(cp) => read_state.best_chain_block_hash(Height(cp.height)) == Some(cp.hash),
    };
    if let Some(cp) = &checkpoint {
        tracing::info!("NewNet: Checkpoint {} @ height {} active.", cp.hash, cp.height);
        if let Some(local) = read_state.best_chain_block_hash(Height(cp.height)) {
            if local != cp.hash {
                // We synced past the checkpoint height on the wrong chain before this
                // checkpoint was configured; the commit rule can't undo that.
                tracing::error!("NewNet: local best chain has {local} at checkpoint height {}, expected {}! On the wrong chain; a resync is needed.", cp.height, cp.hash);
            }
        }
    }

    let mut sync_profile = SyncProfile::new();

    // Decided BFT heights fetched from peers and waiting for their snapshot, and the BFT_REQs still
    // open for an answer: (peer, first height asked for, count, when).
    let mut bft_fetched: std::collections::BTreeMap<zcash_primitives::bft::BftHeight64, (ConnectionKey, bft_sync::WireDecision)> = std::collections::BTreeMap::new();
    // The flag: asked for without signatures.
    let mut bft_requests: Vec<(ConnectionKey, u64, u16, bool, std::time::Instant)> = Vec::new();
    let mut signature_fallback = certificate_sync::Fallback::default();
    let mut block_fallback = certificate_sync::BlockFallback::default();
    let mut decision_overdue = certificate_sync::Overdue::default();
    let mut block_overdue = certificate_sync::Overdue::default();
    let mut signature_request_cursor = 0usize;
    // The peers last asked for signatures, oldest first. Each may answer once.
    let mut signatures_asked_of: std::collections::VecDeque<ConnectionKey> = std::collections::VecDeque::new();
    // Who sent the signatures of a fetched decision's own certificate, where they came apart from it.
    let mut signatures_from: std::collections::BTreeMap<zcash_primitives::bft::BftHeight64, ConnectionKey> = std::collections::BTreeMap::new();
    let mut bft_request_cursor = 0usize;
    let mut bft_peer_rejections: HashMap<ConnectionKey, Rejection> = HashMap::new();
    // BFT_REQs received, served under the block-response backpressure: at most one per peer.
    let mut bft_requests_to_serve: Vec<(ConnectionKey, u64, u16, bool)> = Vec::new();
    let mut signature_requests_to_serve: Vec<(ConnectionKey, Vec<certificate_sync::CertificateId>)> = Vec::new();

    // Stop only between writes. A commit and its chain/BFT bookkeeping finish
    // together on this thread; dropping it mid-commit is never a shutdown path.
    while !zebra_chain::shutdown::is_shutting_down() {
        let loop_start = std::time::Instant::now();

        bft_peer_rejections.retain(|_, rejection| clock() < rejection.retry_at + REJECTED_BLOCK_BACKOFF_MAX);
        if bft_startup_hold_until.is_some_and(|until| !bft_startup_holding(&peers, bft::decided_len(), until, clock())) {
            bft_startup_hold_until = None;
        }
        let catching_up = !bft::bft_is_dropped()
            && (bft_startup_hold_until.is_some()
                || bft_catching_up(&peers, &bft_peer_rejections, bft::decided_len(), clock()));
        bft_runner.catching_up = catching_up;
        bft_runner.tick(&read_state, &mut block_writer);
        sync_wakes.drain(&mut bft_runner, &read_state, &mut block_writer);
        feed_ready_decisions(&mut bft_fetched, &mut bft_runner, &read_state, &mut block_writer, &mut peers_to_kill, &mut bft_peer_rejections, &mut signatures_from);

        // Publish the blocks peers claim that we don't have ourselves (see
        // PEER_ATTESTED_BLOCKS). Display-facing housekeeping on its own timer, kept
        // out of the packet send/receive paths so they never touch the lock.
        if loop_start >= next_attested_publish {
            next_attested_publish = loop_start + std::time::Duration::from_millis(ATTESTED_PUBLISH_MS);

            if let Some(near_tip_chains) = near_tip_chains_from_state(&read_state) {
                let mut seen: HashSet<Hash> = HashSet::new(); // cross-peer dedup
                let mut attested: Vec<ShadowBlock> = Vec::new();
                for peer in peers.values() {
                    for branch in &peer.their_tree.branches {
                        // Everything above the longest run shared with any of our chains
                        // is the peer's claim beyond our knowledge. A shared run also
                        // vouches for the branch below it (parent-linked), so no run
                        // means the whole branch is unshared. One block per height, so
                        // the unshared part is just the suffix past the shared run.
                        let mut shared_n = 0;
                        for our_chain in &near_tip_chains.chains {
                            if let Some(last) = chain_intersect_prefix(branch, &our_chain.blocks).last() {
                                shared_n = shared_n.max((last.this_height + 1 - branch[0].this_height) as usize);
                            }
                        }
                        // never attest blocks we hold ourselves (a no-overlap branch from a
                        // far-behind peer is otherwise published whole, and the GUI would
                        // show real best-chain blocks as mere claims)
                        attested.extend(branch[shared_n..].iter().copied().filter(|b|
                            seen.insert(b.this_hash) && read_state.known_block(b.this_hash).is_none()));
                    }
                }
                *PEER_ATTESTED_BLOCKS.lock().unwrap() = attested;
            }
        }


        // Drain externally submitted blocks (submit_block RPC, miner, test harness) into the
        // same commit queue the network path uses, so they go through identical verification.
        loop {
            match submit_rx.try_recv() {
                Ok(BlockSubmission { block, reply, trusted }) => {
                    let hash = block.hash();

                    if let Some(known) = read_state.known_block(hash) {
                        let _ = reply.send(IngestOutcome::Known {
                            location: known.location,
                            height: known.height,
                        });
                        continue;
                    }
                    if blocks_to_commit.iter().any(|(queued, _)| *queued == hash) {
                        let _ = reply.send(IngestOutcome::Known {
                            location: crate::response::KnownBlockLocation::Queue,
                            height: block.coinbase_height().unwrap_or(Height(0)),
                        });
                        continue;
                    }
                    // The commit loop expects every queued block to have a coinbase height, and a
                    // block that parses with no transactions has none. The packet path refuses
                    // those before queueing; this is the same refusal for submissions. Mirrors
                    // zebra_consensus::BlockError::MissingHeight and its misbehavior score.
                    if block.coinbase_height().is_none() {
                        let _ = reply.send(IngestOutcome::Failed {
                            reason: format!("invalid block {hash:?}: missing block height"),
                            misbehavior_score: 100,
                        });
                        continue;
                    }

                    blocks_to_commit.push((hash, with_stored_signatures(&read_state, block)));
                    fates.insert(hash, BlockFate { reply: Some(reply), trusted, ..Default::default() });
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(err) => { tracing::error!("block submission queue: {err:?}"); break; }
            }
        }

        #[cfg(debug_assertions)]
        if false { // @Dev @Debug: Roundtrip test.
            if let Some(chains) = near_tip_chains_from_state(&read_state) {
                chains.roundtrip_to_branches(PACKET_STATUS_MAX_SIZE, if XXX_tick_loop_counter % 20 == 0 { 2 } else { 0 });
            }
            XXX_tick_loop_counter += 1;
        }

        peer_manager.reconnect_seeds(&current_connections, &mut initiate_connections);
        peer_manager.expire_addresses(monotonic_clock_ns());

        if clock() >= next_peer_connect {
            let first_discovery = initiate_connections.len();
            if public_policy.is_some() {
                // Only known local duplicate/backoff state is excluded. Global
                // capacity pressure must still submit a fair waiting dial intent.
                let available = shared_transport.dial_availability(std::time::Instant::now());
                peer_manager.select_peers_with_availability(
                    clock(), &current_connections, &mut peer_rng,
                    &mut initiate_connections, &mut packets_to_send,
                    |address| !available.known_dial_unavailable(address),
                );
            } else {
                peer_manager.select_peers(
                    clock(), &current_connections, &mut peer_rng,
                    &mut initiate_connections, &mut packets_to_send,
                );
            }
            let interval = if let Some(controller) = &mut public_policy {
                controller.selected(&shared_transport, &initiate_connections[first_discovery..]);
                controller.interval()
            } else { peer_connect_interval };
            next_peer_connect = clock() + interval;
        }
        if clock() >= next_peer_gossip {
            peer_manager.gossip(&current_connections, &mut peer_rng, &mut packets_to_send);
            next_peer_gossip = clock() + peer_gossip_interval;
        }

        // TODO: replace with a later block_packets_to_send, which should be sorted by (in-block offset, height)
        blocks_to_send.sort_by_key(|(_, _, height, ..)| *height);

        // Backpressure before work: a response is built only when the peer's untransmitted
        // backlog (our outbox plus STP's queue, see `send_budget`) leaves room for it, counting
        // what this tick already queued. A skipped request is not lost: the requester's slot
        // retries with backoff until its response deadline (`block_response_deadline`), counted
        // from its first request. A request for a response still queued to that peer is
        // skipped as a duplicate (`QueuedBlockResponses`).
        let mut reserved_send_bytes: HashMap<ConnectionKey, u64> = HashMap::new();
        let mut deferred_block_responses = 0usize;
        let mut duplicate_block_responses = 0usize;
        // The one point per tick where the duplicate guard may forget: last tick's responses
        // have been handed to the transport (and so counted in its backlog), and nothing has
        // been reserved yet this tick. Clearing anywhere after a reservation below and before
        // `service` would forget a response that is queued but not yet submitted.
        for (connection_key, peer) in peers.iter_mut() {
            let is_synthetic = synthetic_peers.iter().any(|p| p.address.connection_key() == *connection_key);
            let backlog = if is_synthetic { None } else { Some(network_thread_handle.send_backlog_bytes(*connection_key, Channel::Bulk).unwrap_or(0)) };
            peer.queued_block_responses.forget_if_drained(backlog);
        }
        for (connection_key, hash, height, offset, with_signatures) in &blocks_to_send {
            let (hash, with_signatures) = (*hash, *with_signatures);
            if !current_connections.iter().any(|(addr, _)| addr.connection_key() == *connection_key) {
                if TRACE { tracing::info!("Can't send block that was queued for sending: Peer was disconnected: {connection_key:?}"); }
                continue;
            }
            let Some(peer) = peers.get_mut(connection_key) else {
                if TRACE { tracing::info!("Can't send block that was queued for sending: Peer does not exist for connection: {connection_key:?}"); }
                continue;
            };
            let Ok(offset_u32) = u32::try_from(*offset) else { continue };

            let reserved = reserved_send_bytes.get(connection_key).copied().unwrap_or(0);
            let needed = match serialized_blocks.peek(&(hash, with_signatures)) {
                Some(serialized) => (serialized.len().saturating_sub(*offset) + BLOCK_RESPONSE_MAX_MESSAGE - BLOCK_RESPONSE_MAX_PAYLOAD) as u64,
                None => BLOCK_RESPONSE_MAX_MESSAGE as u64, // unknown until serialized: assume the max
            };
            // Synthetic peers are served around the network thread (see the outbound
            // interception before service_connections), so STP's backlog does not apply.
            let is_synthetic = synthetic_peers.iter().any(|p| p.address.connection_key() == *connection_key);
            let budget = if is_synthetic { None } else { Some(network_thread_handle.send_budget(*connection_key, Channel::Bulk)) };
            match admit_block_response(&peer.queued_block_responses, hash, offset_u32, budget, reserved, needed) {
                ResponseAdmission::Admit => {}
                ResponseAdmission::Duplicate => { duplicate_block_responses += 1; continue; }
                ResponseAdmission::RecordFull | ResponseAdmission::NoBudget => { deferred_block_responses += 1; continue; }
            }

            let Some(serialized_block) = serialized_blocks.get_or_insert_with((hash, with_signatures), || {
                let block = read_state.block_from_any_chain(hash.into())
                    .inspect_err(|error| tracing::error!(%error, %hash, "a block a peer asked for is unreadable in the database"))
                    .ok()??;
                let serialized = if with_signatures {
                    with_stored_signatures(&read_state, block).zcash_serialize_with_signatures()
                } else {
                    block.zcash_serialize_to_vec()
                };
                let serialized = match serialized {
                    Ok(serialized) => serialized,
                    Err(error) => {
                        tracing::warn!(name: "sync.block_not_served", %hash, %error);
                        return None;
                    }
                };
                assert!(serialized.len() <= BLOCK_RESPONSE_MAX_PAYLOAD, "Internal block is too big! {} B", serialized.len());
                Some(serialized)
            }) else { continue };

            if *offset >= serialized_block.len() {
                if TRACE { tracing::info!("Ignoring out-of-range block offset request: {offset} >= {}", serialized_block.len()); }
                continue;
            }

            if TRACE { tracing::info!("Sending BLOCK (Height: {height}, Hash: {hash}, {offset}-{})", serialized_block.len()); }

            // Reserve the exact bytes before building, so a later request this tick for the
            // same peer is checked against them.
            let exact = (serialized_block.len() - *offset + BLOCK_RESPONSE_MAX_MESSAGE - BLOCK_RESPONSE_MAX_PAYLOAD) as u64;
            if budget.is_some_and(|budget| budget < reserved.saturating_add(exact)) {
                deferred_block_responses += 1;
                continue;
            }
            *reserved_send_bytes.entry(*connection_key).or_insert(0) += exact;
            peer.queued_block_responses.record(hash, offset_u32);
            let packets = chunk_packets(&serialized_block, with_signatures, *height, hash, *offset);
            debug_assert_eq!(packets.iter().map(|p| p.len() as u64).sum::<u64>(), exact);
            for packet in packets {
                bulk_packets_to_send.push((*connection_key, packet));
            }
        }
        // Decided BFT heights asked for, under the same backpressure: a response is built only
        // when the peer's backlog leaves room for the largest one. A skipped request is not lost:
        // the requester asks again, or another peer, after its timeout.
        for (connection_key, from, count, without_signatures) in bft_requests_to_serve.drain(..) {
            if !current_connections.iter().any(|(addr, _)| addr.connection_key() == connection_key) {
                continue;
            }
            let reserved = reserved_send_bytes.get(&connection_key).copied().unwrap_or(0);
            let is_synthetic = synthetic_peers.iter().any(|p| p.address.connection_key() == connection_key);
            if !is_synthetic && network_thread_handle.send_budget(connection_key, Channel::Bulk) < reserved.saturating_add(bft_sync::DECISIONS_MESSAGE_BUDGET as u64) {
                deferred_block_responses += 1;
                continue;
            }
            // A retry of the answer still queued to this peer: a second copy would only queue
            // behind the first (see `QueuedBlockResponses`).
            let Some(peer) = peers.get_mut(&connection_key) else { continue };
            if peer.queued_block_responses.bft_decisions_from == Some(from) {
                duplicate_block_responses += 1;
                continue;
            }
            // Heights past u32 cannot be stored, so nothing is there to send.
            let Ok(from_height) = zcash_primitives::bft::BftHeight::try_from(zcash_primitives::bft::BftHeight64(from)) else { continue };
            // During recovery, never serve a corrupt row or its unverified successors.
            let available = bft::decided_len().saturating_sub(from);
            let count = u64::from(count).min(available) as u32;
            let db = &block_writer.finalized_state.db;
            let packet = if without_signatures {
                decisions_without_signatures(db, from_height, count)
            } else {
                let decisions = db.bft_decisions(from_height, count, bft_sync::DECISIONS_MESSAGE_BUDGET, true);
                // This node may have taken a certificate on a proof. It answers with the heights below
                // that, or not at all, and the requester asks another peer.
                let whole = decisions.iter().take_while(|decision| decision.holds_signatures()).count();
                (whole > 0).then(|| bft_sync::bft_decisions_packet(heights_from(from).zip(&decisions[..whole]).map(|(height, d)| (height, &d.block, &d.fat_pointer))))
            };
            let Some(packet) = packet else { continue };
            *reserved_send_bytes.entry(connection_key).or_insert(0) += packet.len() as u64;
            bulk_packets_to_send.push((connection_key, packet));
            peer.queued_block_responses.bft_decisions_from = Some(from);
        }
        // Signatures asked for, under the same backpressure.
        for (connection_key, wanted) in signature_requests_to_serve.drain(..) {
            if !current_connections.iter().any(|(addr, _)| addr.connection_key() == connection_key) {
                continue;
            }
            let reserved = reserved_send_bytes.entry(connection_key).or_insert(0);
            let is_synthetic = synthetic_peers.iter().any(|p| p.address.connection_key() == connection_key);
            if !is_synthetic && network_thread_handle.send_budget(connection_key, Channel::Bulk) < reserved.saturating_add(bft_sync::DECISIONS_MESSAGE_BUDGET as u64) {
                deferred_block_responses += 1;
                continue;
            }
            let db = &block_writer.finalized_state.db;
            let found = wanted.iter().filter_map(|wanted| db.certificate_with_signatures(wanted));
            let Some(packet) = certificate_sync::signatures_packet(found) else { continue };
            *reserved += packet.len() as u64;
            bulk_packets_to_send.push((connection_key, packet));
        }
        // Proofs of certificates and their lines asked for, under the same backpressure.
        for (connection_key, chain, ask) in proof_requests_to_serve.drain(..) {
            if !current_connections.iter().any(|(addr, _)| addr.connection_key() == connection_key) {
                continue;
            }
            let Some(packet) = proof_threads.packet(chain, ask) else { continue };
            let reserved = reserved_send_bytes.entry(connection_key).or_insert(0);
            let is_synthetic = synthetic_peers.iter().any(|p| p.address.connection_key() == connection_key);
            if !is_synthetic && network_thread_handle.send_budget(connection_key, Channel::Bulk) < reserved.saturating_add(packet.len() as u64) {
                deferred_block_responses += 1;
                continue;
            }
            *reserved += packet.len() as u64;
            bulk_packets_to_send.push((connection_key, packet));
        }
        if deferred_block_responses > 0 {
            tracing::debug!("NewNet: deferred {deferred_block_responses} block responses: peer send backlog full");
        }
        if duplicate_block_responses > 0 {
            tracing::debug!("NewNet: skipped {duplicate_block_responses} block requests already answered and still queued");
        }
        blocks_to_send.clear();

        // At the chain tip every new block matters to miners. Far-ahead peers serving our
        // historical sync need occasional progress reports to advance their windows.
        let tip_hash = read_state.best_tip().map(|(_, hash)| hash);
        let tip_is_news = tip_hash.is_some() && tip_hash != last_status_tip;

        // Peers catching up from far behind get their next historical window as soon as they
        // report progress; everyone else waits for news or the heartbeat.
        let heartbeat_due = clock() >= next_status;
        let history_due = peers.values().any(|peer| peer.history_wanted);

        if heartbeat_due || tip_is_news || history_due { 'send_status: {
            if heartbeat_due {
                next_status = clock() + status_interval;
            }
            last_status_tip = tip_hash;

            // Our chain tree, as of right now. Built here and dropped at the end of the block, so
            // it cannot go stale and nothing has to keep it up to date.
            let Some(near_tip_chains) = near_tip_chains_from_state(&read_state) else {
                tracing::warn!("NewNet: no tip yet; skipping STATUS");
                break 'send_status;
            };

            let queued: Vec<Hash> = blocks_to_commit.iter().take(MAX_BLOCKS_TO_QUEUE_TO_COMMIT).map(|(hash, _)| *hash).collect();
            let status = status_packet(&queued, &near_tip_chains, None);
            let our_height = near_tip_chains.tip_height().expect("near_tip_chains_from_state returns at least one chain");

            for (address, _) in &current_connections {
                let key = address.connection_key();

                let Some(peer) = peers.get_mut(&key) else {
                    if TRACE { tracing::info!("Trying to send a STATUS to {:?} but they haven't finished being created", address); }
                    continue;
                };
                if heartbeat_due || tip_is_news {
                    packets_to_send.push((key, bft_sync::bft_status_packet(bft::decided_len())));
                }
                let announce_tip = tip_is_news && should_announce_tip(
                    our_height, peer.their_tree.tip_height, peer.last_advertised_height,
                );
                if !heartbeat_due && !peer.history_wanted && !announce_tip {
                    continue;
                }
                peer.history_wanted = false;
                peer.last_advertised_height = Some(our_height);
                let peer = &*peer;

                let mut send_tip_chains = near_tip_chains.finalized_height < peer.their_tree.finalized_height;
                if ! send_tip_chains {
                    for our_chain in &near_tip_chains.chains {
                        if max_shared_height_with_tree(&peer.their_tree, &our_chain.blocks).is_some() {
                            send_tip_chains = true;
                            break;
                        }
                    }
                }

                if ! send_tip_chains {
                    send_tip_chains = 'try_send_historical: {
                        // they are very far behind us: construct & send them a historical status

                        // Root the window at the highest block of theirs that's on our best chain
                        // (their pre-fork blocks are ours too), so it lands right where they can
                        // attach, regardless of how far their finalized height lags their tip.
                        let mut shared_h = None;
                        for branch in &peer.their_tree.branches {
                            for b in branch.iter().rev() {
                                if shared_h.is_some_and(|sh| b.this_height <= sh) {
                                    break;
                                }
                                if read_state.best_chain_block_hash(block::Height(b.this_height)) == Some(b.this_hash) {
                                    shared_h = Some(b.this_height);
                                    break;
                                }
                            }
                        }

                        // subtract once so the first block of the window is one they provably have, confirming the attach point (because our chain_intersect_prefix() does not match parents),
                        // (in the fallback, subtract again because in order to send them that block we need to get that block's parent.)
                        let root_height = match shared_h {
                            Some(h) => h.saturating_sub(1),
                            None    => peer.their_tree.finalized_height.saturating_sub(2), // nothing of theirs is on our chain; old finalized-based rooting
                        };
                        let Some(root_hash) = read_state.best_chain_block_hash(block::Height(root_height)) else {
                            if TRACE { tracing::info!("Can't send a historical STATUS to {:?} as we don't have blocks @ {}", address, root_height); }
                            break 'try_send_historical true; // fallback to tip chains if we don't successfully send historical here
                        };

                        let hashes_from_root = read_state.find_block_hashes(vec![root_hash], None);
                        if hashes_from_root.len() == 0 {
                            if TRACE { tracing::info!("Can't send a historical STATUS to {:?} as we found 0 hashes after block @ {}, {}", address, root_height, root_hash); }
                            break 'try_send_historical true;
                        }

                        let mut parent_hash = root_hash;
                        let mut this_height = root_height + 1;
                        let mut historical_chain: Vec<ShadowBlock> = Vec::new();

                        // if the first block we send is the block-after-genesis,
                        // we need to manually include genesis.
                        if this_height <= 1 {
                            historical_chain.push(ShadowBlock {
                                parent_hash: block::Hash([0;32]),
                                this_height: 0,
                                this_hash:   parent_hash,
                            });
                        }

                        for &this_hash in &hashes_from_root {
                            historical_chain.push(ShadowBlock {
                                parent_hash,
                                this_height,
                                this_hash,
                            });
                            parent_hash = this_hash;
                            this_height += 1;
                        }

                        if let Some(h) = max_shared_height_with_tree(&peer.their_tree, &historical_chain) {
                            let h_d = h.saturating_sub(historical_chain[0].this_height).saturating_sub(2);
                            historical_chain.drain(..h_d as usize);
                        }

                        historical_chain.truncate(NEAR_TIP_CHAIN_LEN as usize);
                        let mut historical_chains = NearTipChains::default();
                        historical_chains.finalized_height = near_tip_chains.finalized_height;
                        historical_chains.push_chain_unchecked(historical_chain);

                        let historical_status = status_packet(&queued, &historical_chains, Some(near_tip_chains.tip_height().expect("near_tip_chains_from_state() always produces at least one chain")));

                        // if TRACE { tracing::info!("Send a historical STATUS to {:?} @ {}", address, their_final_parent_parent_height + 1); }
                        packets_to_send.push((key, historical_status));
                        false
                    };
                }

                if send_tip_chains {
                    packets_to_send.push((key, status.clone()));
                }
            }
        }}

        for (connection_key, done) in fly_thread.done() {
            let Some(address) = current_connections.iter().map(|(address, _)| address).find(|address| address.connection_key() == connection_key).cloned() else {
                continue;
            };
            let (result, received_at, bytes, ms) = match done {
                flyclient::Done::Packet(packet) => {
                    bulk_packets_to_send.push((connection_key, packet));
                    continue;
                }
                flyclient::Done::Verified { result, received_at, bytes, ms } => (result, received_at, bytes, ms),
            };
            let fly_peer = fly_peers.entry(connection_key).or_default();
            match result.map(|verified| fly_peer.on_verified(verified, received_at)) {
                Ok(Some((proven, shown))) => {
                    tracing::info!(name: "flyclient.proven", peer = ?address, tip_height = proven.tip_height, work = proven.work, bytes, ms);
                    if let Some(fork_height) = flyclient::fork_below_finality(&block_writer.finalized_state.db, &shown) {
                        let heavier = flyclient::outweighs_ours(fly_our_work.2.and_then(|ours| ours.total), &proven);
                        fly_peer.disown();
                        fly_peer.fork = Some(flyclient::Fork { height: fork_height, heavier });
                        if heavier {
                            tracing::error!(name: "flyclient.heavier_fork", peer = ?address, fork_height, tip_height = proven.tip_height, work = proven.work,
                                "a peer proved a chain with more work than ours that leaves ours below our finalized tip; this node cannot follow it");
                        }
                    }
                    dl_init_wanted = true;
                }
                Ok(None) => {}
                Err(reason) => {
                    kill_peer(&mut current_connections, &mut peer_manager, &mut synthetic_peers, &address, format!("FLY_PROOF refused: {reason}"));
                    dbg_panic!();
                }
            }
        }

        // Discard statuses of disconnected peers
        peers.retain(|connection_key, _| current_connections.iter().any(|(addr, _)| addr.connection_key() == *connection_key));
        fly_peers.retain(|connection_key, _| peers.contains_key(connection_key));
        packets_to_send.extend(proof_threads.poll(|| {
            peers
                .iter()
                .filter(|(_, peer)| peer.protocol.capabilities() & CAPABILITY_CERTIFICATE_PROOFS != 0)
                .map(|(key, peer)| proof_threads::ProofPeer { key: *key, decided_len: peer.their_bft_len, pow_final: peer.their_tree.finalized_height })
                .collect()
        }));

        let dl_init_floor_passed = std::time::Instant::now() >= last_dl_init + std::time::Duration::from_millis(DL_INIT_WOKEN_MIN_MS);
        if clock() >= next_dl_init || (dl_init_wanted && dl_init_floor_passed) { 'init_dls: {
            next_dl_init = clock() + dl_init_interval;
            last_dl_init = std::time::Instant::now();
            dl_init_wanted = false;
            let dls_before_pass: u32 = peers.values().map(|peer| peer.block_downloads.used_flags.count_ones()).sum();

            // An entry outlives its backoff by the max, so a hash failing again soon after keeps
            // its strike count and waits longer.
            rejections.retain(|_, rejection| {
                rejection.served_by.retain(|server| peers.contains_key(server));
                clock() < rejection.retry_at + REJECTED_BLOCK_BACKOFF_MAX
            });

            // Same deal as the STATUS block: built here, used here, dropped here.
            let Some(near_tip_chains) = near_tip_chains_from_state(&read_state) else {
                tracing::warn!("NewNet: no tip yet; skipping download init");
                break 'init_dls;
            };

            if !checkpoint_committed_locally {
                if let Some(cp) = &checkpoint {
                    checkpoint_committed_locally = read_state.best_chain_block_hash(Height(cp.height)) == Some(cp.hash);
                }
            }

            // Over the download cap, no new downloads start; those in flight carry on.
            let max_block_dls = if network_thread_handle.may_download() { MAX_BANDWIDTH_BLOCKS_PER_RES } else { 0 };
            let mut active_block_dls = 0;
            // By-hash requests for BFT, counted apart: they are capped at a share of the budget,
            // so hashes named in proposals can never crowd out near-tip sync.
            let mut tfc_dls = 0;
            let mut requests_by_hash: HashMap<Hash, HashRequests> = HashMap::new();
            let mut requests_by_height: HashMap<u32, usize> = HashMap::new();
            for (key, peer) in &mut peers {
                // A peer asked by hash alone (height u32::MAX) has not said it has the block until it
                // starts to answer, and one asked for the checkpoint block may not have it: a probe
                // outlives the block's commit.
                let downloads = &peer.block_downloads;
                peer.is_unreliable |= (0..downloads.slots.len()).any(|dl_i| {
                    let dl = &downloads.slots[dl_i];
                    let HeightAndHashOr0 { height, hash_or_0 } = dl.height_hash;
                    let is_advertised = height.0 != u32::MAX && !checkpoint.is_some_and(|cp| cp.height == height.0 && cp.hash == hash_or_0);
                    downloads.slot_is_used(dl_i) && is_advertised && is_overdue(dl, clock())
                });
                for dl_i in 0..peer.block_downloads.slots.len() {
                    if peer.block_downloads.slot_is_used(dl_i) {
                        let HeightAndHashOr0 { height: block::Height(height), hash_or_0 } = peer.block_downloads.slots[dl_i].height_hash;

                        if height <= near_tip_chains.finalized_height {
                            if TRACE { tracing::info!("Cancelling download request for block @ {}, {} - <= finalized @ {}", height, hash_or_0, near_tip_chains.finalized_height); }
                            peer.block_downloads.remove(dl_i);

                        } else if block_download_expired(&mut peer.block_downloads.slots[dl_i], clock(), block_response_deadline) {
                            if TRACE { tracing::info!("Cancelling download request for block @ {}, {} - timed out", height, hash_or_0); }
                            let expired = peer.block_downloads.remove(dl_i);
                            let observed = current_connections.iter().find(|(a, _)| a.connection_key() == *key);
                            let current = observed.map(|(_, handshake)| *handshake);
                            let unproven_checkpoint = !checkpoint_committed_locally && !peer.has_checkpoint_block
                                && checkpoint.is_some_and(|cp| cp.hash == hash_or_0);
                            let still_needed = unproven_checkpoint || hash_or_0 == block::Hash([0; 32])
                                || read_state.known_block(hash_or_0).is_none();
                            if public_policy.is_some() && expired.observation.is_some_and(|request| request.local_timeout(current, still_needed)) {
                                let (address, handshake) = observed.expect("matching observed request session");
                                if peer.requested_timeout_session != Some(*handshake) {
                                    peer.requested_timeouts = 0;
                                }
                                peer.requested_timeout_session = Some(*handshake);
                                peer.requested_timeouts = peer.requested_timeouts.saturating_add(1);
                                // Local-expiry availability diagnostic only: no actual-send,
                                // isolation-warning, persistent-penalty or remote-fault credit.
                                peer_manager.interrupt_record_good_behavior(address);
                            }

                        } else if hash_or_0 != block::Hash([0; 32]) {
                            requests_by_hash.entry(hash_or_0).or_default().note(is_overdue(&peer.block_downloads.slots[dl_i], clock()), peer.is_unreliable);
                            if height == u32::MAX {
                                tfc_dls += 1;
                            }
                            let is_probe = !checkpoint_committed_locally && checkpoint.is_some_and(|cp| cp.height == height && cp.hash == hash_or_0);
                            if !is_probe { active_block_dls += 1; }

                        } else {
                            requests_by_height.entry(height).and_modify(|c| *c += 1).or_insert(1);
                            active_block_dls += 1;
                        }
                    }
                }
            }
            let prev_active_block_dls = active_block_dls;
            let mut missing_bft_pow_blocks = Vec::new();
            for hash in bft::missing_pow_blocks(&read_state) {
                let hash = decided_search_below_the_queue(&blocks_to_commit, &read_state, &mut block_writer, hash);
                if !missing_bft_pow_blocks.contains(&hash) {
                    missing_bft_pow_blocks.push(hash);
                }
            }

            // FlyClient: ask each peer that is far ahead to prove its chain's work, and start no
            // download from a peer the proofs rule out (`flyclient::download_sources`).
            let fly_excluded: HashSet<ConnectionKey> = {
                let our_finalized_height = near_tip_chains.finalized_height;
                let views: Vec<(ConnectionKey, flyclient::PeerView)> = peers.iter().map(|(key, peer)| (*key, flyclient::PeerView {
                    offers_proofs: peer.protocol.capabilities() & CAPABILITY_FLYCLIENT != 0,
                    tip_height: peer.their_tree.tip_height,
                })).collect();
                let our_tip_height = near_tip_chains.tip_height().unwrap_or(our_finalized_height);
                for (key, view) in &views {
                    if fly_peers.entry(*key).or_default().ask(view, our_tip_height, our_finalized_height, std::time::Instant::now()) {
                        packets_to_send.push((*key, vec![PACKET_TYPE_FLY_PROOF_REQ]));
                    }
                }
                let states: Vec<(Option<&flyclient::PeerState>, flyclient::PeerView)> = views.iter().map(|(key, view)| (fly_peers.get(key), *view)).collect();
                let sources = flyclient::download_sources(our_finalized_height, &states);
                let our_best_tip = block_writer.non_finalized_state.best_tip();
                if (fly_our_work.0, fly_our_work.1) != (our_finalized_height, our_best_tip) || fly_our_work.2.is_none_or(|ours| ours.total.is_none()) {
                    let ours = flyclient::ProofChain::best(&block_writer.finalized_state.db, &block_writer.non_finalized_state, &fly_nodes).weigh();
                    fly_our_work = (our_finalized_height, our_best_tip, ours);
                }
                let (blocks_behind, asking_for_proof) = flyclient::blocks_behind(our_tip_height, fly_our_work.2.as_ref(), &states);
                // The deadline of one block download is the longest that a peer we still download
                // from may take between two blocks.
                let (blocks_behind, asking_for_proof) = fly_lead_watch.report(blocks_behind, asking_for_proof, block_response_deadline, clock());
                *SYNC_SIGNAL.lock().unwrap() = flyclient::SyncSignal {
                    peers_with_tips: peers.values().filter(|peer| peer.their_tree != NearTipBranches::default()).count(),
                    blocks_behind,
                    asking_for_proof,
                    our_tip_height,
                    target: flyclient::sync_target(our_tip_height, our_finalized_height, fly_our_work.2.and_then(|ours| ours.total), &states),
                    heavier_fork_height: flyclient::heavier_fork_height(&states),
                };
                views.iter().zip(sources).filter(|(_, is_source)| !is_source).map(|((key, _), _)| *key).collect()
            };

            // Where a proof can stand for them, PoW blocks are asked for without their certificate's
            // signatures. Proofs come for blocks once they are final.
            let blocks_by_proof = proof_threads.stand_for_signatures() && !block_fallback.is_in_full(std::time::Instant::now()) && bft_runner.next_height_is_provable();
            let blocks_covered = proof_threads.covered(proof_sync::Chain::Pow);

            // TODO: weight peers by observed quality
            const MAX_PEERS_TO_INIT_DLS_FROM: usize = 16;

            /*  Note(Sam): CRITICAL BUG THAT I AM ADDRESSING NOW. We cannot randomly select a fixed number of
                peers. We must first filter the peers by who has something we can download. Otherwise we will
                fail in the case where most of the peers are behind us.
            */

            let mut peer_random_keys: Vec<ConnectionKey> = peers.keys().cloned().collect();
            // shuffle in-place
            peer_random_keys.shuffle(&mut rand::rng());

            let mut count_of_peers_we_started_download_from = 0;
            'send_to_peers: for connection_key in peer_random_keys {
                let Peer { origin: _, their_tree, their_queue, ref mut block_downloads, has_checkpoint_block, is_unreliable, .. } = peers.get_mut(&connection_key).unwrap();
                let without_signatures_up_to = if blocks_by_proof {
                    let their_final = their_tree.finalized_height;
                    blocks_covered.map_or(their_final.saturating_sub(ASKED_IN_FULL_BEFORE_A_PROOF), |covered| covered.min(their_final))
                } else {
                    0
                };
                if count_of_peers_we_started_download_from >= MAX_PEERS_TO_INIT_DLS_FROM { break 'send_to_peers; }
                let is_unreliable = *is_unreliable;
                let active_block_dls_before_this_peer = active_block_dls; // to detect if we start any dl for this peer


                if *their_tree == NearTipBranches::default() {
                    continue 'send_to_peers; // No messages yet.
                }

                let _blocks_to_this_peer = their_queue.len();
                // Skip now-disconnected peers
                let connection_address = {
                    let Some((addr, _)) = current_connections.iter().find(|(addr, _)| addr.connection_key() == connection_key) else {
                        tracing::error!("NewNet: Peer is disconnected even after we filtered out disconnected peers. Impossible!: {connection_key:?}");
                        continue 'send_to_peers;
                    };
                    addr.clone()
                };

                // Checkpoint gate: until our own best chain contains the checkpoint block, only
                // sync from peers that have proven they hold it (served it to a by-hash request,
                // see BLOCK_CHUNK). Otherwise an eclipsing wrong-chain peer could feed us its
                // whole chain and we'd only find out at the checkpoint height. The probe slot
                // times out and gets reinserted, so it doubles as the retry pacing.
                if let Some(cp) = &checkpoint {
                    if !checkpoint_committed_locally && !*has_checkpoint_block {
                        let probe = HeightAndHashOr0 {
                            height: block::Height(cp.height),
                            hash_or_0: cp.hash,
                        };
                        if block_downloads.position(probe).is_none() {
                            block_downloads.insert(probe);
                        }
                        continue 'send_to_peers;
                    }
                }

                // A BFT proposal can arrive before its PoW tail. Request those exact hashes from
                // peers directly; waiting for a hash to reappear in a moving STATUS window can
                // deadlock BFT validation and every PoW block whose fat pointer names it.
                for &hash in &missing_bft_pow_blocks {
                    if active_block_dls >= max_block_dls || tfc_dls >= MAX_TFCS_PER_RES {
                        break;
                    }
                    // A response for a queued block is dropped on receipt, so asking for it again
                    // would only cost the peer a send.
                    if blocks_to_commit.iter().any(|(queued, _)| *queued == hash) {
                        continue;
                    }
                    let requests = requests_by_hash.entry(hash).or_default();
                    if requests.all >= MAX_REQUESTS_FOR_ONE_BFT_BLOCK
                        || requests.places_taken_for(is_unreliable) >= MAX_REQUEST_DUPLICATES_N
                        || is_backing_off_from(&rejections, hash, connection_key) {
                        continue;
                    }
                    let request = HeightAndHashOr0 {
                        // The hash is authoritative. The serving peer replaces this sentinel with
                        // the block's coinbase height in its response.
                        height: block::Height(u32::MAX),
                        hash_or_0: hash,
                    };
                    if block_downloads.position(request).is_none()
                        && block_downloads.insert(request).is_some()
                    {
                        tracing::debug!("Requesting PoW block {hash} needed by BFT validation from peer {connection_key:?}");
                        active_block_dls += 1;
                        tfc_dls += 1;
                        requests.note(false, is_unreliable);
                    }
                }

                #[allow(unused_macros)]
                macro_rules! warning {
                    ($($arg:tt)*) => {{
                        tracing::warn!("{}", format!("NewNet: Peer {:?}: {}", connection_address, format!($($arg)*)).to_string());
                    }};
                }

                // Request each peer branch above both the highest shared block and our finalized tip.
                // Unsolicited pushes based on branch intersections could reveal which forks we hold.
                let mut queue_blocks_to_request = || {
                    for their_branch in &their_tree.branches {
                        let their_branch_height_bgn = their_branch[0].this_height;
                        let their_branch_height_end = their_branch.last().unwrap().this_height + 1;

                        let mut max_height_we_both_share = None;

                        for our_chain in &near_tip_chains.chains {
                            assert!(our_chain.blocks.len() > 0);

                            let _our_chain_height_bgn = our_chain.blocks[0].this_height;
                            let our_chain_height_end = our_chain.blocks.last().unwrap().this_height + 1;


                            let prefix = chain_intersect_prefix(&their_branch, &our_chain.blocks);

                            let height_of_match = if !prefix.is_empty() {
                                prefix.last().unwrap().this_height
                            } else if their_branch_height_bgn > 0
                                   && our_chain.blocks.iter().any(|b| b.this_hash == their_branch[0].parent_hash
                                                                   && b.this_height + 1 == their_branch_height_bgn) {
                                // no common height, but their branch extends our chain by parent link
                                // (e.g. a fresh block mined right above our tip)
                                their_branch_height_bgn - 1
                            } else {
                                continue; // no overlap
                            };

                            assert!(height_of_match < our_chain_height_end);
                            assert!(height_of_match < their_branch_height_end);

                            max_height_we_both_share = max_height_we_both_share.max(Some(height_of_match));
                            // TODO: early out if fully contained
                        }

                        let Some(max_height_we_both_share) = max_height_we_both_share else {
                            continue;
                        };

                        let bgn_h = near_tip_chains.finalized_height.max(max_height_we_both_share) + 1;
                        if bgn_h < their_branch_height_end {
                            for height in bgn_h .. their_branch_height_end {
                                let chain_i = (height - their_branch_height_bgn) as usize;

                                let block_to_queue = &their_branch[chain_i];

                                let hash = block_to_queue.this_hash;

                                // The chain waits for the first block we lack. Once it has stood
                                // still for a while, neither that block's overdue requests, nor
                                // those to unreliable peers, nor a full budget keeps the block from
                                // being asked of a reliable peer, so peers that do not answer
                                // cannot hold the chain.
                                let requests = requests_by_hash.entry(hash).or_default();
                                let is_stalled_on_it = height == bgn_h && clock().saturating_duration_since(last_commit) > SYNC_STALLED_AFTER;
                                let places_taken = if is_stalled_on_it { requests.places_taken_for(is_unreliable) } else { requests.all };
                                let budget_allows = active_block_dls < max_block_dls || (is_stalled_on_it && max_block_dls > 0);
                                if !budget_allows {
                                    break;
                                }

                                if blocks_to_commit.iter().any(|(block_hash, _)| *block_hash == hash) {
                                    if TRACE { tracing::info!("Skipped requesting block already in our queue. Peer {connection_address:?}. Hash: {hash}"); }
                                    continue;
                                }
                                if is_backing_off_from(&rejections, hash, connection_key) {
                                    continue;
                                }

                                // We may submit the same block multiple times (visit >1 of our chains that share a short prefix with their branch), and that's valid
                                let height_hash = HeightAndHashOr0 {
                                    height: block::Height(height),
                                    hash_or_0: hash,
                                };

                                if let Some(_dl_i) = block_downloads.position(height_hash) {
                                    // already included
                                } else {
                                    if places_taken < MAX_REQUEST_DUPLICATES_N {
                                        if let Some(dl_i) = block_downloads.insert(height_hash) {
                                            block_downloads.slots[dl_i].with_signatures = height > without_signatures_up_to;
                                            active_block_dls += 1; // total in flight
                                            requests.note(false, is_unreliable); // duplicates of this block
                                            if TRACE { tracing::info!("Include request for near-tip   block @ {height}, {hash}, x{}! New DL count for peer: {}", requests.all, block_downloads.used_flags.count_ones()); }
                                        } else {
                                            break; // not enough space for more downloads
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // let mut req_h = our_tip_height + 1;
                    // while req_h < their_tree.finalized_height {
                    //     if active_block_dls >= MAX_BANDWIDTH_BLOCKS_PER_RES {
                    //         break;
                    //     }

                    //     let height_hash = HeightAndHashOr0 {
                    //         height: block::Height(req_h),
                    //         hash_or_0: block::Hash([0;32]),
                    //     };
                    //     if let Some(dl_i) = block_downloads.position(height_hash) {
                    //         // already included
                    //     } else {
                    //         let dups = requests_by_height.entry(req_h).or_insert(0);
                    //         if *dups < MAX_REQUEST_DUPLICATES_N {
                    //             if let Some(dl_i) = block_downloads.insert(height_hash) {
                    //                 active_block_dls += 1; // total in-flight
                    //                 *dups += 1; // duplicates of "this block"
                    //                 if TRACE { tracing::info!("Include request for historical block @ {req_h}, x{}, offset {}! New DL count for peer: {}", *dups, block_downloads.slots[dl_i].offset, block_downloads.used_flags.count_ones()); }
                    //             } else {
                    //                 break;
                    //             }
                    //         }
                    //     }
                    //     req_h += 1;
                    // }
                };

                if !fly_excluded.contains(&connection_key) {
                    queue_blocks_to_request();
                }

                // active_block_dls only advances inside queue_blocks_to_request, so a bump
                // means this peer started at least one download.
                if active_block_dls > active_block_dls_before_this_peer {
                    count_of_peers_we_started_download_from += 1;
                }
            }

            if TRACE { tracing::info!("Started {} new block dls (currently {active_block_dls}/{MAX_BANDWIDTH_BLOCKS_PER_RES})", active_block_dls - prev_active_block_dls); }

            // A new download's first request is due at once (block_request_due), so send it this
            // tick rather than at the next PEER_REQUEST_MS pass.
            let dls_after_pass: u32 = peers.values().map(|peer| peer.block_downloads.used_flags.count_ones()).sum();
            if dls_after_pass > dls_before_pass {
                next_peer_request = clock();
            }
        }}

        if clock() >= next_peer_request {
            for (connection_key, peer) in peers.iter_mut() {
                // TODO: can we pack these into packlets now?
                let dls_n = peer.block_downloads.used_flags.count_ones();
                if dls_n > 0 {
                    if TRACE { tracing::info!("Sending {} DL requests for peer", dls_n); }
                }
                'downloads: for dl_i in 0..peer.block_downloads.slots.len() {
                    if peer.block_downloads.slot_is_used(dl_i) {
                        // A late chunk can restart a download for a block we already committed.
                        let HeightAndHashOr0 { height: block::Height(height), hash_or_0 } = peer.block_downloads.slots[dl_i].height_hash;
                        if hash_or_0 != block::Hash([0;32]) && read_state.known_block(hash_or_0).is_some() {
                            tracing::debug!("Don't need to re-request: block @ {height}, {hash_or_0} was already committed!");
                            peer.block_downloads.remove(dl_i);
                            continue 'downloads;
                        }

                        if !block_request_due(&mut peer.block_downloads.slots[dl_i], clock(), block_response_deadline) {
                            continue 'downloads;
                        }
                        let dl = &mut peer.block_downloads.slots[dl_i];
                        if dl.request_attempts == 1 {
                            let session = current_connections.iter()
                                .find(|(address, _)| address.connection_key() == *connection_key)
                                .map(|(_, hash)| *hash);
                            dl.observation = dl.first_requested.and_then(|at| block_observation::Request::start(
                                if public_policy.is_some() { std::time::Instant::now() } else { at }, session,
                                synthetic_peers.iter().any(|p| p.address.connection_key() == *connection_key),
                                !dl.reassembly.received.is_empty(),
                            ));
                        }

                        // resume from the highest contiguous prefix we've already reassembled
                        let offset = match dl.reassembly.received.first() {
                            Some(&(0, end)) => end,
                            _ => 0,
                        };

                        tracing::debug!("Requesting height {} hash {} offset {offset} from peer {connection_key:?}", dl.height_hash.height.0, dl.height_hash.hash_or_0);

                        packets_to_send.push((*connection_key, block_request_packet(dl.height_hash, dl.with_signatures, offset)));
                    }
                }
            }

            next_peer_request = clock() + peer_request_interval;
        }

        peer_manager.expire_selections(clock());

        // Synthetic peers bypass STP. Divert their packets just before service and
        // restore them to the returned connection list until the node drops them.
        synthetic_peers.extend(SYNTHETIC_PEERS_TO_ATTACH.lock().unwrap().drain(..));

        // Service STP connections (send/recv). `None` means the network thread
        // did not answer in time because it died or wedged: keep our connection
        // list as it was instead of replacing it with an empty answer, so this
        // tick loop -- and with it Zebra's shutdown -- can continue.
        // Fetch decided BFT heights ahead of our own from a peer that holds them, one fresh request
        // at a time, so the decisions PoW blocks cite are here when those blocks are. As with block
        // downloads, slowness is no fault: an unanswered request is sent again after
        // BFT_REQUEST_TIMEOUT, and stays open for its answer until the block-response deadline,
        // since BFT_DECISIONS queue behind block responses on Bulk.
        let now = clock();
        bft_requests.retain(|&(key, .., sent)| peers.contains_key(&key) && now.saturating_duration_since(sent) < block_response_deadline);
        let request_fresh = bft_requests.iter().any(|&(.., sent)| now.saturating_duration_since(sent) < BFT_REQUEST_TIMEOUT);
        if !request_fresh && !bft::bft_is_dropped() && network_thread_handle.may_download() {
            let our_len = bft::decided_len();
            // On a chain-bootstrapped network genesis is derived, never fetched.
            let mut want = our_len.max(if bft_runner.rules.fetches_genesis() { 0 } else { 1 });
            while bft_fetched.contains_key(&zcash_primitives::bft::BftHeight64(want)) {
                want += 1;
            }
            let room = (our_len + BFT_FETCH_AHEAD).saturating_sub(want);
            // Round-robin among the peers that hold them and are not backing off, preferring one
            // not already waited on, so a silent or slow peer cannot hold up the fetch. With no
            // other, a waited-on peer is asked again: delivery is best-effort, the ask may be lost.
            let holders = bft_holders(&peers, &bft_peer_rejections, want);
            // Where a proof can stand for them, decisions are asked for without their signatures.
            let covered = proof_threads.covered(proof_sync::Chain::Tfc);
            let their_len_in_proofs = |key: &ConnectionKey| {
                let peer = peers.get(key).filter(|peer| peer.protocol.capabilities() & CAPABILITY_CERTIFICATE_PROOFS != 0);
                peer.map_or(0, |peer| match covered {
                    Some(height) => peer.their_bft_len.min(u64::from(height) + 1),
                    None => peer.their_bft_len.saturating_sub(ASKED_IN_FULL_BEFORE_A_PROOF.into()),
                })
            };
            let proving: Vec<ConnectionKey> = holders.iter().copied().filter(|key| their_len_in_proofs(key) > want).collect();
            let without_signatures =
                proof_threads.stand_for_signatures() && !signature_fallback.is_in_full(now) && !proving.is_empty() && bft_runner.next_height_is_provable();
            let holders = if without_signatures { proving } else { holders };
            let unasked: Vec<ConnectionKey> = holders.iter().copied().filter(|key| !bft_requests.iter().any(|(asked, ..)| asked == key)).collect();
            let holders = if unasked.is_empty() { holders } else { unasked };
            if let (false, true) = (holders.is_empty(), room > 0) {
                let key = holders[bft_request_cursor % holders.len()];
                bft_request_cursor = bft_request_cursor.wrapping_add(1);
                // A u16 count, at most the per-message cap.
                let count = room.min(u64::from(bft_sync::MAX_DECISIONS_PER_MESSAGE)) as u16;
                let (count, packet) = if without_signatures {
                    let count = (their_len_in_proofs(&key) - want).min(u64::from(count)) as u16;
                    (count, bft_sync::bft_req_without_signatures_packet(want, count))
                } else {
                    (count, bft_sync::bft_req_packet(want, count))
                };
                packets_to_send.push((key, packet));
                bft_requests.push((key, want, count, without_signatures, now));
            }
        }
        // No proof has come for the next height: get its signatures.
        let next_height = bft::next_height();
        let lacking = bft_fetched.get(&next_height).is_some_and(|(_, decision)| bft_runner.lacks_signatures(decision));
        let may_be_proven = proof_threads.covered(proof_sync::Chain::Tfc).is_none_or(|height| next_height.0 <= u64::from(height));
        signatures_received.log(now);
        match signature_fallback.step(lacking.then_some(next_height), may_be_proven, now) {
            certificate_sync::Step::Wait => {}
            certificate_sync::Step::AskForSignatures => {
                let wanted = certificate_sync::certificates_without_signatures(bft_fetched.values().map(|(_, decision)| decision));
                let mut holders = bft_holders(&peers, &bft_peer_rejections, next_height.0);
                holders.retain(|key| peers.get(key).is_some_and(|peer| peer.protocol.capabilities() & CAPABILITY_CERTIFICATE_PROOFS != 0));
                if !holders.is_empty() && !wanted.is_empty() {
                    let key = holders[signature_request_cursor % holders.len()];
                    signature_request_cursor = signature_request_cursor.wrapping_add(1);
                    if signatures_asked_of.len() == 8 {
                        signatures_asked_of.pop_front();
                    }
                    signatures_asked_of.push_back(key);
                    tracing::info!(name: "proofs.asking_for_signatures", peer = ?key, %next_height, certificates = wanted.len());
                    packets_to_send.push((key, certificate_sync::signatures_request_packet(&wanted)));
                }
            }
            certificate_sync::Step::FetchInFull => {
                tracing::warn!(name: "proofs.fetching_in_full", %next_height, "neither a proof nor signatures came for the decisions held; fetching them again whole");
                bft_fetched.retain(|_, (_, decision)| decision.holds_signatures());
                bft_requests.retain(|&(_, _, _, without_signatures, _)| !without_signatures);
            }
        }
        if config.keep_all_signatures {
            let is_missing = next_height.0 > 0
                && !bft::bft_is_dropped()
                && bft_runner.parked_decision.is_none()
                && !bft_fetched.contains_key(&next_height)
                && peers.values().any(|peer| peer.their_bft_len > next_height.0);
            if decision_overdue.step(is_missing.then_some(next_height.0), now) {
                tracing::warn!(name: "proofs.no_signatures_for_decision", %next_height, "waiting: no peer has sent the next TFC with its signatures for a minute, and state.keep_all_signatures is on");
            }
            let next_block = read_state.best_tip().map_or(0, |(height, _)| height.0) + 1;
            let is_missing = peers.values().any(|peer| peer.their_tree.finalized_height >= next_block)
                && !blocks_to_commit.iter().any(|(_, block)| block.coinbase_height().is_some_and(|height| height.0 == next_block));
            if block_overdue.step(is_missing.then_some(next_block.into()), now) {
                tracing::warn!(name: "proofs.no_signatures_for_block", height = next_block, "waiting: no peer has sent the next PoW block with its signatures for a minute, and state.keep_all_signatures is on");
            }
        }

        // Transaction relay: the bridge's answers, then what relay wants done, carried out.
        if let Some(bridge) = &tx_bridge {
            let now = clock();
            let live_now: HashSet<ConnectionKey> = current_connections.iter().map(|(a, _)| a.connection_key()).collect();
            let () = tx_relay_bridge::ASSUME_PEER_GONE_FOR_EVERY_KEY;
            for gone in tx_live.difference(&live_now) {
                tracing::debug!(name: "tx_relay.peer_gone", target: "tx_relay", peer = ?gone);
                tx_state.on_peer_gone(*gone);
                tx_decoding.remove(gone);
            }
            tx_live = live_now;
            // Near the PoW tip and not catching up on BFT: otherwise our mempool is judged
            // against a stale chain, and so would everything peers send. Peers' tips are their
            // unverified claims, so the lower median is used, of the peers we chose from our
            // address map if there are any (inbound connections are cheap to multiply), and only
            // of peers that have sent a status: a minority claiming a higher tip cannot turn
            // relay off.
            let our_tip = read_state.best_tip().map_or(0, |(height, _)| height.0);
            let was_active = tx_relay_active;
            let (peer_tip, active) = relay_tip::evaluate(
                peers.values().map(|p| (p.origin == PeerOrigin::Selected, p.their_tree.tip_height)),
                our_tip,
                catching_up,
            );
            tx_relay_active = active;
            if tx_relay_active != was_active {
                tracing::debug!(name: "tx_relay.active", target: "tx_relay", active = tx_relay_active, catching_up, our_tip, peer_tip);
            }

            for answer in bridge.answers() {
                match answer {
                    tx_relay_bridge::FromBridge::Added(entries) => {
                        tracing::debug!(name: "tx_relay.added", target: "tx_relay", ids = tx_relay::short_ids(entries.iter().map(|(id, _)| id)));
                        tx_state.on_added(entries)
                    }
                    tx_relay_bridge::FromBridge::Removed(ids) => {
                        tracing::debug!(name: "tx_relay.removed", target: "tx_relay", ids = tx_relay::short_ids(&ids));
                        tx_state.on_removed(ids)
                    }
                    tx_relay_bridge::FromBridge::Reset(entries) => {
                        tracing::debug!(name: "tx_relay.reset", target: "tx_relay", ids = tx_relay::short_ids(entries.iter().map(|(id, _)| id)));
                        tx_state.on_reset(entries)
                    }
                    tx_relay_bridge::FromBridge::Filtered { from, keep } => {
                        tracing::debug!(name: "tx_relay.filtered", target: "tx_relay", peer = ?from, keep = tx_relay::short_ids(keep.iter().map(|(id, _)| id)));
                        tx_outs.extend(tx_state.on_filtered(from, keep, now))
                    }
                    tx_relay_bridge::FromBridge::Decoded { from, body_len, txs } => {
                        if let Some(queued) = tx_decoding.get_mut(&from) {
                            *queued = queued.saturating_sub(body_len as u64);
                        }
                        let delivered: Vec<(zebra_chain::transaction::UnminedTxId, u32)> = txs.iter().map(|(id, len, _)| (*id, *len)).collect();
                        let take = tx_state.on_delivered(from, &delivered, now);
                        tracing::debug!(name: "tx_relay.delivered", target: "tx_relay", peer = ?from, ids = tx_relay::short_ids(delivered.iter().map(|(id, _)| id)), take = tx_relay::short_ids(&take));
                        if take.is_empty() {
                            continue;
                        }
                        // The mempool knows an STP peer by its static key.
                        let source: Option<[u8; 32]> = current_connections
                            .iter()
                            .find(|(address, _)| address.connection_key() == from)
                            .and_then(|(address, _)| address.key.as_slice().try_into().ok());
                        let submit = txs.into_iter().filter(|(id, _, _)| take.contains(id)).map(|(_, _, tx)| tx).collect();
                        let submitted = source.is_some_and(|source| bridge.send(tx_relay_bridge::ToBridge::Submit { from, source, txs: submit }));
                        if !submitted {
                            tracing::debug!(name: "tx_relay.submit_dropped", target: "tx_relay", peer = ?from, ids = tx_relay::short_ids(&take));
                            let () = tx_relay_bridge::ASSUME_ONE_OUTCOME_PER_SUBMITTED;
                            for id in take {
                                tx_state.on_outcome(from, id, tx_relay_state::Outcome::Busy, now);
                            }
                        }
                    }
                    tx_relay_bridge::FromBridge::Malformed { from, body_len } => {
                        if let Some(queued) = tx_decoding.get_mut(&from) {
                            *queued = queued.saturating_sub(body_len as u64);
                        }
                        peers_to_kill.push((from, "sent a malformed TX".to_string()));
                    }
                    tx_relay_bridge::FromBridge::Outcome { from, id, outcome } => {
                        tracing::debug!(name: "tx_relay.outcome", target: "tx_relay", peer = ?from, id = tx_relay::short_ids([&id]), ?outcome);
                        if outcome != tx_relay_state::Outcome::Busy {
                            if let Some(synthetic) = synthetic_peers.iter().find(|p| p.address.connection_key() == from) {
                                let taken = outcome == tx_relay_state::Outcome::Accepted;
                                let _ = synthetic.events.send(SyntheticPeerEvent::TxOutcome { id, taken, outcome: format!("{outcome:?}") });
                            }
                        }
                        tx_state.on_outcome(from, id, outcome, now)
                    }
                    tx_relay_bridge::FromBridge::Bodies { to, txs } => {
                        tracing::debug!(name: "tx_relay.bodies", target: "tx_relay", peer = ?to, ids = tx_relay::short_ids(txs.iter().map(|tx| &tx.id)), bytes = txs.iter().map(|tx| tx.size).sum::<usize>());
                        for packet in tx_relay::tx_packets(txs.iter().map(|tx| &*tx.transaction)) {
                            tx_outs.push(tx_relay_state::Out::Send { to, packet, bulk: true });
                        }
                    }
                }
            }

            if tx_relay_active {
                let live: Vec<ConnectionKey> = tx_live.iter().copied().collect();
                tx_outs.extend(tx_state.poll(&live, now));
            }

            // Relay sends only what each peer's channel takes now. A status leaves room on the
            // control channel for PoW's own status and requests. An ask or a MEMPOOL_REQ that
            // does not fit is rolled back, so it is made again rather than waited on.
            let may_download = network_thread_handle.may_download();
            let mut reserved: HashMap<(ConnectionKey, bool), u64> = HashMap::new();
            let mut try_send = |to: ConnectionKey, packet: Vec<u8>, bulk: bool| -> bool {
                let is_synthetic = synthetic_peers.iter().any(|p| p.address.connection_key() == to);
                let channel = if bulk { Channel::Bulk } else { Channel::Control };
                let budget = if is_synthetic { u64::MAX } else { network_thread_handle.send_budget(to, channel) };
                let headroom = if packet[0] == PACKET_TYPE_TX_STATUS { TX_STATUS_CONTROL_HEADROOM } else { 0 };
                let used = reserved.entry((to, bulk)).or_insert(0);
                if budget < *used + packet.len() as u64 + headroom {
                    return false;
                }
                *used += packet.len() as u64;
                if bulk {
                    bulk_packets_to_send.push((to, packet));
                } else {
                    packets_to_send.push((to, packet));
                }
                true
            };
            let relay_debug = tracing::enabled!(target: "tx_relay", tracing::Level::DEBUG);
            for out in tx_outs.drain(..) {
                match out {
                    tx_relay_state::Out::Send { to, packet, bulk } => {
                        let kind = packet[0];
                        let listed = (relay_debug && kind == PACKET_TYPE_TX_STATUS)
                            .then(|| tx_relay::read_tx_status(&packet[1..]).map(|(_, entries)| tx_relay::short_ids(entries.iter().map(|(id, _)| id))))
                            .flatten();
                        let len = packet.len();
                        let sent = try_send(to, packet, bulk);
                        tracing::debug!(name: "tx_relay.send", target: "tx_relay", peer = ?to, kind, bulk, len, sent, listed);
                    }
                    tx_relay_state::Out::Ask { to, ids, packet } => {
                        let sent = may_download && try_send(to, packet, false);
                        tracing::debug!(name: "tx_relay.ask", target: "tx_relay", peer = ?to, ids = tx_relay::short_ids(&ids), sent, may_download);
                        if !sent {
                            tx_state.on_ask_unsent(to, &ids);
                        }
                    }
                    tx_relay_state::Out::MempoolReq { to } => {
                        let sent = try_send(to, tx_relay::mempool_req_packet(), false);
                        tracing::debug!(name: "tx_relay.mempool_req", target: "tx_relay", peer = ?to, sent);
                        if !sent {
                            tx_state.on_mempool_req_unsent(to);
                        }
                    }
                    tx_relay_state::Out::Filter { from, entries } => {
                        let ids = relay_debug.then(|| tx_relay::short_ids(entries.iter().map(|(id, _)| id)));
                        let sent = bridge.send(tx_relay_bridge::ToBridge::Filter { from, entries });
                        tracing::debug!(name: "tx_relay.filter", target: "tx_relay", peer = ?from, ids, sent);
                    }
                    tx_relay_state::Out::Fetch { to, ids } => {
                        let short = relay_debug.then(|| tx_relay::short_ids(&ids));
                        let sent = bridge.send(tx_relay_bridge::ToBridge::Fetch { to, ids });
                        tracing::debug!(name: "tx_relay.fetch", target: "tx_relay", peer = ?to, ids = short, sent);
                    }
                }
            }
        }

        // Every session hears our version and capabilities, once. (STP does not keep order, so
        // it is not necessarily the first message a peer gets from us.) Synthetic peers sit
        // above the transport, which would drop a message to them.
        peer_manager.queue_hellos(
            current_connections.iter()
                .filter(|(addr, _)| !synthetic_peers.iter().any(|p| p.address == *addr))
                .map(|(addr, hash)| (addr.connection_key(), *hash)),
            &mut packets_to_send,
        );

        // Packets for synthetic peers go to them, not to the network thread. Last, so every
        // step above that sends (BFT requests, transaction relay) is covered.
        for queue in [&mut packets_to_send, &mut bulk_packets_to_send] {
            queue.retain(|(key, packet)| {
                let Some(synthetic) = synthetic_peers.iter().find(|p| p.address.connection_key() == *key) else {
                    return true;
                };
                let _ = synthetic.outbound.send(packet.clone());
                false
            });
        }

        // Offers identify application submission to service, not transport acceptance
        // or wire delivery. Synthetic packets have already left both queues above.
        native_history_observations.record(
            "NativeOffer", &current_connections,
            packets_to_send.iter().chain(bulk_packets_to_send.iter()),
        );
        let mut previous_sessions = None;
        let mut packets_received = match service_connections(&mut network_thread_handle, NetworkThreadPush {
            initiate_connections,
            wanted_connections: current_connections.iter().filter(|(addr, _)| !synthetic_peers.iter().any(|p| p.address == *addr)).cloned().collect(),
            send_unreliable: packets_to_send,
            send_bulk: std::mem::take(&mut bulk_packets_to_send),
            ..Default::default()
        }) {
            Some(resp) => {
                // Bind only actual service output to the returned current epochs,
                // before any synthetic session or packet is restored below.
                native_history_observations.record(
                    "NativeReceive", &resp.current_connections,
                    resp.received_unreliable_messages.iter(),
                );
                previous_sessions = Some(std::mem::replace(&mut current_connections, resp.current_connections));
                resp.received_unreliable_messages
            }
            None => Default::default(),
        };
        for synthetic in synthetic_peers.iter().filter(|p| p.alive) {
            let key = synthetic.address.connection_key();
            current_connections.push((synthetic.address.clone(), [0; 64]));
            packets_received.extend(synthetic.inbound.try_iter().map(|packet| (key, packet)));
        }
        // A replacement can arrive in the same poll that retired its
        // predecessor. Clear selection, download and proof state before the
        // first packet can reuse a previous session's capabilities or answers.
        if let Some(previous) = previous_sessions {
            peer_manager.retire_changed_sessions(&previous, &current_connections, |key| {
                peers.remove(&key);
                fly_peers.remove(&key);
            });
        }
        POW_PEERS.send_replace(
            current_connections
                .iter()
                .map(|(address, _)| std::net::SocketAddr::new(address.ip.into(), address.port))
                .collect(),
        );
        initiate_connections = Vec::new();
        packets_to_send = Vec::new();

        // Process received packets
        'process_packets: while let Some((connection_key, msg)) = packets_received.pop_front() {

            // Skip processing packets from now-disconnected peers
            let (connection_address, connection_session) = {
                let Some((addr, session)) = current_connections.iter().find(|(addr, _)| addr.connection_key() == connection_key) else {
                    tracing::debug!(name: "network.disconnected_peer_message", peer = ?connection_key);
                    continue 'process_packets;
                };
                (addr.clone(), *session)
            };

            let peer = peers.entry(connection_key).or_insert(Peer::default());
            // Selection is a full endpoint offer preceding local dial admission
            // accepted by STP and bound to this current authenticated session.
            // This does not identify a wire initiator or which consumer caused it.
            if peer_manager.has_selected_offer(&connection_address) {
                let admitted = shared_transport.outbound_admitted_at(&connection_address, connection_session);
                if peer_manager.take_selected(&connection_address, admitted, clock()) {
                    peer.origin = PeerOrigin::Selected;
                }
            }

            let mut msg = &msg[..];

            macro_rules! warning {
                ($($arg:tt)*) => {{
                    tracing::warn!(name: "network.peer_warning", peer = ?connection_address, message = %format_args!($($arg)*));
                }};
            }
            macro_rules! kill {
                ($($arg:tt)*) => {{
                    kill_peer(&mut current_connections, &mut peer_manager, &mut synthetic_peers, &connection_address, format!($($arg)*));
                    dbg_panic!();
                }};
            }
            macro_rules! some_or_kill {
                ($maybe_val:expr, $($arg:tt)*) => {{
                    let val = dbg_verify($maybe_val);
                    if val.is_none() {
                        kill!($($arg)*);
                    }
                    val
                }};
            }

            // if time_limit_exceeded {
            //     stp_library::signal_backpressure(PacketID(&msg));
            //     break; // Congested! Drop remainder!
            // }

            let Some(packet_type) = some_or_kill!(<u8>::read_from(&mut msg), "Packet type read failed") else {
                continue 'process_packets;
            };

            // if TRACE { tracing::info!("Got message type: {} ({})", packet_name_from_type(packet_type), packet_type); }

            // A synthetic relay cannot supply authenticated discovery provenance.
            if public_policy.is_some() && packet_type == PACKET_TYPE_PEER_ADDRESS_LIST
                && synthetic_peers.iter().any(|p| p.address.connection_key() == connection_key)
            {
                continue 'process_packets;
            }
            if let Some(result) = peer_manager.receive_discovery(
                packet_type,
                msg,
                &connection_address,
                &current_connections,
                clock(),
                &mut peer_rng,
            ) {
                match result {
                    Ok(Some(PeerAction::Dial(address))) => initiate_connections.push(address),
                    Ok(Some(PeerAction::SendControl(key, packet))) => packets_to_send.push((key, packet)),
                    Ok(None) => {}
                    Err(reason) => {
                        let _ = dbg_verify(None::<()>);
                        kill!("{reason}");
                        continue 'process_packets;
                    }
                }
            } else if packet_type == PACKET_TYPE_STATUS {
                // @Todo: rate limit consumption

                let packet_len = 1 + msg.len();
                if packet_len > STATUS_PACKET_MAX_SIZE {
                    kill!("Sent a status of {packet_len} bytes, max is {STATUS_PACKET_MAX_SIZE}.");
                    continue 'process_packets;
                }

                let Some(queue_len) = some_or_kill!(u8::read_from(&mut msg), "Failed to read block queue length") else {
                    continue 'process_packets;
                };
                if queue_len as usize > MAX_BLOCKS_TO_QUEUE_TO_COMMIT {
                    kill!("Too many queued block hashes sent in a peer status! Was {queue_len}, max is {MAX_BLOCKS_TO_QUEUE_TO_COMMIT}.");
                    continue 'process_packets;
                }

                let mut their_queue = HashSet::new();
                for _ in 0..queue_len {
                    let Some(hash) = some_or_kill!(<[u8; 32]>::read_from(&mut msg), "Failed to read block hash") else {
                        continue 'process_packets;
                    };
                    their_queue.insert(Hash(hash));
                };

                let Some(mut their_tree) = some_or_kill!(NearTipBranches::read_from(&mut msg), "NearTipBranches read failed") else {
                    continue 'process_packets;
                };

                // Lite checkpoint: don't track gossiped branches past a conflicting block at the
                // checkpoint height — we'd reject them at commit anyway, so don't request them.
                if let Some(cp) = &checkpoint {
                    for branch in &mut their_tree.branches {
                        if let Some(i) = branch.iter().position(|b| cp.rejects(b.this_height, b.this_hash)) {
                            branch.truncate(i);
                        }
                    }
                    their_tree.branches.retain(|b| !b.is_empty());
                }

                tracing::debug!(
                    "STATUS from {connection_address:?}: finalized {}, branches {:?}",
                    their_tree.finalized_height,
                    their_tree.branches.iter().map(|b| {
                        let first = &b[0];
                        let last = b.last().unwrap();
                        format!("{}..{} ({}..{})", first.this_height, last.this_height, first.this_hash, last.this_hash)
                    }).collect::<Vec<_>>(),
                );
                let branch_tips = |tree: &NearTipBranches| tree.branches.iter().filter_map(|b| b.last()).map(|b| (b.this_height, b.this_hash)).collect::<Vec<_>>();
                let tips_moved = branch_tips(&their_tree) != branch_tips(&peer.their_tree);
                peer.their_tree = their_tree;
                peer.their_queue = their_queue;
                // A peer's new tip is downloaded from as soon as it is heard of, not at the next
                // BLOCK_SEND_MS pass: on a real network each hop of a block's relay waited for it.
                if tips_moved {
                    dl_init_wanted = true;
                    wake_sync_thread();
                }

                // A far-behind peer learns what to fetch only from historical windows, 100 hashes
                // at a time. It sends a STATUS as it advances, so answering each one with
                // the next window moves it on once per round trip instead of once per heartbeat.
                let their_height = peer.their_tree.branches.iter().filter_map(|b| b.last()).map(|b| b.this_height).max().unwrap_or(peer.their_tree.finalized_height);
                let our_height = read_state.best_tip().map_or(0, |(h, _)| h.0);
                peer.history_wanted = their_height < near_tip_start_height(our_height);

            } else if packet_type == PACKET_TYPE_BLOCK_REQ {

                let Some(request) = some_or_kill!(PeerPowBlockRequest::read_from(&mut msg), "PeerPowBlockRequest read failed") else {
                    continue 'process_packets;
                };

                if TRACE { tracing::info!("Received request for height {} hash {} offset {} from peer {connection_key:?}", request.height_hash.height.0, request.height_hash.hash_or_0, request.offset); }

                let mut height_hash = request.height_hash;
                if height_hash.hash_or_0 == block::Hash([0;32]) {
                    if let Some(hash) = read_state.best_chain_block_hash(height_hash.height) {
                        height_hash.hash_or_0 = hash;
                    }
                } else if height_hash.height.0 == u32::MAX {
                    // A by-hash request from BFT validation does not know the PoW height. Return
                    // the real height so the receiver can apply its normal finalized/window checks.
                    height_hash.height = height_or_max(&read_state, height_hash.hash_or_0);
                }

                if height_hash.hash_or_0 != block::Hash([0;32])
                    && height_hash.height.0 != u32::MAX
                {
                    blocks_to_send.push((connection_key, height_hash.hash_or_0, height_hash.height.0, request.offset as usize, request.with_signatures));
                } else {
                    // by-height request for a block we don't have on the best chain; nothing to send
                    // println!("Height requested that doesn't exist on BC: {:?}", height_hash.height);
                }
            } else if packet_type == PACKET_TYPE_BLOCK_CHUNK {
                let Some(hdr) = some_or_kill!(PeerPowBlockResponseChunkHdr::read_from(&mut msg), "failed to read PoW chunk header") else {
                    continue 'process_packets;
                };
                tracing::debug!("BLOCK chunk @ {} {} offset {} from peer {connection_key:?}", hdr.height_hash.height.0, hdr.height_hash.hash_or_0, hdr.offset);

                // @Todo: rate limit consumption

                // NOTE: this has to change if we want to support both push & pull options
                let Some(dl_i) = peer.block_downloads.position(hdr.height_hash) else {
                    if TRACE { tracing::info!("block @ {}, {} not requested (any longer), skip it", hdr.height_hash.height.0, hdr.height_hash.hash_or_0); }
                    continue 'process_packets;
                };
                // A late answer to a request this slot has since been refilled over.
                if peer.block_downloads.slots[dl_i].with_signatures != hdr.with_signatures {
                    continue 'process_packets;
                }

                // @Todo: @Temporary. We will instead want to evict non-committable blocks and replace them with new blocks if they are committable.
                // if blocks_to_commit.len() >= MAX_BLOCKS_TO_QUEUE_TO_COMMIT {
                //     warning!("Block commit queue full! Dropping.");
                //     continue 'process_packets;
                // }

                // @Note: for valid blocks the height can be computed from block data, so this is an early-out optimization.
                let alleged_height = hdr.height_hash.height.0;
                // A by-hash request made without knowing the height (BFT validation) uses
                // `u32::MAX`. A peer may echo it back unchanged, so the height is only known once
                // the block is deserialized; the height checks below run then instead.
                let height_is_alleged = alleged_height != u32::MAX;

                // Real peers get no reply when we drop a block they served, but a synthetic peer
                // is told what became of it.
                macro_rules! drop_block {
                    ($hash:expr, $($arg:tt)*) => {{
                        drop_block!(tracing::Level::WARN; $hash, $($arg)*);
                    }};
                    ($level:expr; $hash:expr, $($arg:tt)*) => {{
                        let hash = $hash;
                        tracing::event!($level, "NewNet: Peer {:?}: {}", connection_address, format_args!($($arg)*));
                        let outcome = if let Some(known) = known_outcome(&read_state, hash) {
                            known
                        } else if blocks_to_commit.iter().any(|(queued, _)| *queued == hash) {
                            IngestOutcome::Known { location: crate::response::KnownBlockLocation::Queue, height: block::Height(alleged_height) }
                        } else {
                            IngestOutcome::Failed { reason: format!($($arg)*), misbehavior_score: 0 }
                        };
                        tell_synthetic_peer(&synthetic_peers, connection_key, hash, outcome);
                    }};
                }

                // @Note: Skip blocks older than the base of the window we advertise. Depending on
                // whether NEAR_TIP_CHAIN_LEN is < or > Zebra's MAX_BLOCK_REORG_HEIGHT, being below
                // it *may* or *may not* imply the block is "not even worth" submitting to Zebra
                // (rejected due to being too far back).
                let (best_tip_height, _) = read_state.best_tip().expect("genesis is committed before the sync loop starts");
                let min_height = near_tip_start_height(best_tip_height.0);

                // if TRACE { tracing::info!("Block @ {alleged_height}, offset {}...", hdr.offset); }

                // A block on the decided chain is downloaded whatever height the peer alleges:
                // where it sits against the committed tip is what decides whether BFT is
                // dropped, and that is read from the block itself below.
                let on_decided_chain = bft::is_decided_missing_pow_block(hdr.height_hash.hash_or_0);
                let height_is_alleged = height_is_alleged && !on_decided_chain;

                if height_is_alleged && alleged_height < min_height {
                    drop_block!(hdr.height_hash.hash_or_0, "Block at height {alleged_height} is below our near-tip-chain height {min_height}");
                    peer.block_downloads.remove(dl_i);
                    continue 'process_packets; // Deciding that it's "not even worth" sending to Zebra
                }

                let finalized_height = read_state.finalized_tip().map_or(0, |(h, _)| h.0);
                if height_is_alleged && alleged_height <= finalized_height {
                    drop_block!(hdr.height_hash.hash_or_0, "Block at height {alleged_height} is already finalized");
                    peer.block_downloads.remove(dl_i);
                    continue 'process_packets; // Definitely already committed :)
                }


                // @Note: the hash could be computed from the block header, so this is an early-out optimization.
                let alleged_hash = hdr.height_hash.hash_or_0;

                // if TRACE { tracing::info!("Block @ {alleged_height} hash {alleged_hash}, offset {}...", hdr.offset); }

                if alleged_hash == block::Hash([0;32]) {
                    kill!("the provided hash should not be 0");
                    continue 'process_packets;
                }


                {
                    if hdr.size as usize > BLOCK_RESPONSE_MAX_PAYLOAD {
                        kill!("peer tried to send a block larger than consensus allows: {}", hdr.size);
                        continue 'process_packets;
                    }
                    let dl = &mut peer.block_downloads.slots[dl_i];
                    if dl.height_hash.height.0 == u32::MAX {
                        // by-hash request; adopt whatever height the peer reports, verified below
                        dl.height_hash.height = hdr.height_hash.height;
                    } else if dl.height_hash.height != hdr.height_hash.height {
                        kill!("the hash matches but the height doesn't");
                        continue 'process_packets;
                    }
                    if let Some(existing) = dl.reassembly.total_len {
                        if existing != hdr.size {
                            kill!("peer tried to change size of block mid-send (from {} to {})", existing, hdr.size);
                            continue 'process_packets;
                        }
                    }
                    dl.height_hash.hash_or_0 = hdr.height_hash.hash_or_0;
                }


                // an unproven peer's checkpoint probe still needs to reassemble even if we
                // already have the block, so the possession proof lands; dropped post-proof below
                let is_unproven_checkpoint_probe = !checkpoint_committed_locally
                    && !peer.has_checkpoint_block
                    && checkpoint.is_some_and(|cp| cp.hash == alleged_hash);

                if !is_unproven_checkpoint_probe {
                    if blocks_to_commit.iter().any(|(queued_hash, _)| *queued_hash == alleged_hash) {
                        drop_block!(tracing::Level::DEBUG; alleged_hash, "Block was already queued to commit!: {alleged_hash}");
                        peer.block_downloads.remove(dl_i);
                        continue 'process_packets;
                    }

                    if read_state.known_block(alleged_hash).is_some() {
                        drop_block!(tracing::Level::DEBUG; alleged_hash, "Block was already committed!: {alleged_hash}");
                        peer.block_downloads.remove(dl_i);
                        continue 'process_packets;
                    }
                }

                // reject fragments that extend past the declared size (bounds the reassembly buffer)
                if hdr.offset as u64 + msg.len() as u64 > hdr.size as u64 {
                    // Both the offset and declared size belong to this authenticated
                    // message. Timeouts or local validation failures never enter here.
                    if let Some(controller) = &public_policy {
                        if !synthetic_peers.iter().any(|p| p.address.connection_key() == connection_key) {
                            controller.penalize_impossible_chunk(&mut peer_manager, &connection_address, connection_session);
                        }
                    }
                    kill!("block fragment extends beyond declared size ({} + {} > {})", hdr.offset, msg.len(), hdr.size);
                    continue 'process_packets;
                }

                // Insert this fragment; the final fragment (reaching `size`) carries the fin marker.
                let is_fin = hdr.offset as u64 + msg.len() as u64 == hdr.size as u64;
                let (success, complete) = {
                    let dl = &mut peer.block_downloads.slots[dl_i];
                    dl.reassembly.insert(hdr.offset as usize, msg, is_fin)
                };
                if !success {
                    kill!("overlapping/out-of-bounds block fragment");
                    continue 'process_packets;
                }
                note_block_fragment(&mut peer.block_downloads.slots[dl_i], clock());

                if !complete {
                    if TRACE { tracing::info!("Block @ {alleged_height} hash {alleged_hash}: fragment at offset {} ({} bytes); awaiting more", hdr.offset, msg.len()); }
                    continue 'process_packets;
                }

                if TRACE { tracing::info!("Block @ {alleged_height} hash {alleged_hash}: All fragments received ({} bytes)", hdr.size); }

                let download = peer.block_downloads.remove(dl_i);
                let observation = download.observation.and_then(|r| r.completed(connection_session));
                let block_data_vec = download.reassembly.buf;
                let block_data = &block_data_vec[..];

                // TODO: we should be able to early out once we have chunk 0 or a hdr-contained parent hash
                // @Volatile, depends on block header format.
                let parent_hash = {
                    let mut tmp = &block_data[..];
                    let Some(_version) = some_or_kill!(<u32>::read_from(&mut tmp), "Failed to read block version number") else {
                        continue 'process_packets;
                    };
                    let Some(parent_hash) = some_or_kill!(<[u8; 32]>::read_from(&mut tmp), "Failed to read parent hash") else {
                        continue 'process_packets;
                    };
                    Hash(parent_hash)
                };

                let _have_parent_in_chains           = read_state.known_block(parent_hash).is_some();
                let _have_parent_in_blocks_to_commit = blocks_to_commit.iter().any(|(queued_hash, _)| *queued_hash == parent_hash);

                // A parent may arrive after its child. TODO: Check whether disconnected
                // tails can crowd legitimate blocks out of the queue.
                if TRACE { tracing::info!("Block @ {alleged_height} hash {alleged_hash}, valid hash and height"); }

                let block = Block::zcash_deserialize_with_signatures(block_data)
                    .ok()
                    .filter(|block| block.holds_signatures() || !hdr.with_signatures);
                let Some(block) = some_or_kill!(block, "Failed to deserialize block") else {
                    continue 'process_packets;
                };

                signatures_received.count(&block.fat_pointer_to_tfc.certificate);

                // TODO: Share cheap block verification checks with the download path.
                if TRACE { tracing::info!("Block @ {alleged_height} hash {alleged_hash}, deserialized..."); }

                let hash = block.hash();
                if hash != alleged_hash {
                    kill!("Deserialized block hash did not match advertised hash");
                    continue 'process_packets;
                }

                if block.header.previous_block_hash != parent_hash {
                    kill!("Deserialized block parent hash did not match advertised parent hash");
                    continue 'process_packets;
                }

                let Some(height) = some_or_kill!(block.coinbase_height(), "Failed to read coinbase height") else {
                    continue 'process_packets;
                };

                if height_is_alleged && height != Height(alleged_height) {
                    kill!("Computed block height did not match advertised hash");
                    continue 'process_packets;
                }

                if let Err(err) = check_served_block(&block, height, read_state.network(), zebra_debug_time::now(), &verify_fns) {
                    if err.misbehavior_score > 0 {
                        kill!("served bad block {hash}: {}", err.msg);
                    } else {
                        // The header's time, checked after its proof of work, so remembering the
                        // hash does not let a peer add hashes for free.
                        note_rejected_server(note_rejection(&mut rejections, hash), connection_key);
                        drop_block!(hash, "{}", err.msg);
                    }
                    continue 'process_packets;
                }

                if on_decided_chain {
                    if height.0 <= finalized_height {
                        // The body must be valid here. Its height was checked when it arrived.
                        if let Err(err) = (verify_fns.check_body)(&block, read_state.network(), height) {
                            drop_block!(hash, "Block {hash} on the decided chain has an invalid body: {}", err.msg);
                            continue 'process_packets;
                        }
                        if read_state.known_block(hash).is_none() {
                            bft::drop_bft(
                                format!(
                                    "Finalizers holding at least two thirds of the stake decided a chain containing block {hash} at height {}, which conflicts with the block this node committed at that height.",
                                    height.0,
                                ),
                                (height, hash),
                                &block_writer.finalized_state.db,
                            );
                            block_writer.trace_finality(network_trace::finality::Event::Conflict(hash));
                        }
                        drop_block!(hash, "Block at height {} is already finalized", height.0);
                        continue 'process_packets;
                    } else if read_state.known_block(parent_hash).is_none() {
                        bft::decided_missing_pow_block_needs_parent(hash, parent_hash);
                        block_writer.trace_finality(network_trace::finality::Event::Need(parent_hash));
                    }
                } else if !height_is_alleged {
                    // Deferred height checks for a by-hash request (see `height_is_alleged`).
                    if height.0 < min_height {
                        drop_block!(hash, "Block at height {} is below our near-tip-chain height {min_height}", height.0);
                        continue 'process_packets;
                    }
                    if height.0 <= finalized_height {
                        drop_block!(hash, "Block at height {} is already finalized", height.0);
                        continue 'process_packets;
                    }
                }

                // Lite checkpoint: never commit a conflicting block at the pinned height. Just
                // drop the block, not the peer — they served what we asked for, and peers on the
                // wrong fork still share all their pre-fork blocks with us.
                if let Some(cp) = &checkpoint {
                    if cp.rejects(height.0, hash) {
                        drop_block!(hash, "block {hash} @ {} conflicts with checkpoint {} @ {}; dropping block", height.0, cp.hash, cp.height);
                        continue 'process_packets;
                    }
                    if hash == cp.hash {
                        // peer proved it holds the checkpoint block; passes the dl-init gate now
                        peer.has_checkpoint_block = true;
                        // re-run the dup checks skipped for probes; don't queue the block twice
                        if blocks_to_commit.iter().any(|(queued_hash, _)| *queued_hash == hash)
                            || read_state.known_block(hash).is_some() {
                            drop_block!(tracing::Level::DEBUG; hash, "Checkpoint block {hash} is already queued or committed");
                            continue 'process_packets;
                        }
                    }
                }

                if TRACE { tracing::info!("NewNet: \x1b[93mGOT BLOCK HASH\x1b[0m: {}", hash); }

                // @Todo(Phil): Semantic verification.

                // @Note: Make room if the cache is full. Anything evicted gets re-downloaded if
                // a peer still advertises it, so this is a cost, not a correctness issue.
                if blocks_to_commit.len() >= MAX_DEFERRED_BLOCKS {
                    if let Some(evict_i) = eviction_index(&blocks_to_commit, &read_state) {
                        let (evicted, _) = blocks_to_commit.remove(evict_i);
                        warning!("Block cache full ({MAX_DEFERRED_BLOCKS}); evicting: {}", evicted);
                        settle_fate(&mut fates, &synthetic_peers, evicted, IngestOutcome::Failed {
                            reason: "evicted from the full commit queue".to_string(),
                            misbehavior_score: 0,
                        });
                    }
                }

                tracing::debug!(name: "block.queued", %hash);
                blocks_to_commit.push((hash, with_stored_signatures(&read_state, std::sync::Arc::new(block))));
                fates.insert(hash, BlockFate { delivered_by: Some(connection_key), observation, ..Default::default() });
            } else if packet_type == PACKET_TYPE_HELLO {
                let Some((version, capabilities)) = some_or_kill!(peer.protocol.receive_hello(msg), "Malformed HELLO") else {
                    continue 'process_packets;
                };
                if version != PROTOCOL_VERSION {
                    tracing::debug!(name: "network.peer_version", peer = ?connection_address, version, local_version = PROTOCOL_VERSION, capabilities);
                }
            } else if packet_type == PACKET_TYPE_TX_STATUS {
                let Some((_total, entries)) = some_or_kill!(tx_relay::read_tx_status(msg), "Malformed TX_STATUS") else {
                    continue 'process_packets;
                };
                tracing::debug!(name: "tx_relay.status_in", target: "tx_relay", peer = ?connection_key, heard = tx_bridge.is_some() && tx_relay_active, listed = tx_relay::short_ids(entries.iter().map(|(id, _)| id)));
                // Heard only while relay is active: it is listed again within a heartbeat.
                if tx_bridge.is_some() && tx_relay_active {
                    tx_outs.extend(tx_state.on_status(connection_key, entries, clock()));
                }
            } else if packet_type == PACKET_TYPE_TX_REQ {
                let Some(ids) = some_or_kill!(tx_relay::read_tx_req(msg), "Malformed TX_REQ") else {
                    continue 'process_packets;
                };
                tracing::debug!(name: "tx_relay.req_in", target: "tx_relay", peer = ?connection_key, ids = tx_relay::short_ids(&ids));
                if tx_bridge.is_some() {
                    tx_outs.extend(tx_state.on_request(connection_key, ids, clock()));
                }
            } else if packet_type == PACKET_TYPE_TX {
                // Decoded on the bridge, and only if we are waiting on this peer; a malformed
                // body comes back as Malformed and kills it.
                // A peer's undecoded bodies are capped at what it was asked for plus one message,
                // so one peer cannot fill the bridge's queue; past it, bodies are dropped (the
                // asks go unanswered and are re-made, or made of someone else).
                if let Some(bridge) = &tx_bridge {
                    let mut fate = "unrequested";
                    if tx_state.has_requested(connection_key) {
                        let () = tx_relay_bridge::ASSUME_UNASKED_TX_NOT_DECODED;
                        let queued = tx_decoding.entry(connection_key).or_insert(0);
                        let cap = tx_state.requested_bytes(connection_key) + tx_relay::TX_MESSAGE_BUDGET as u64;
                        fate = "over_cap";
                        if *queued + msg.len() as u64 <= cap {
                            if bridge.send(tx_relay_bridge::ToBridge::Decode { from: connection_key, body: msg.to_vec() }) {
                                *queued += msg.len() as u64;
                                fate = "decoding";
                            } else {
                                tx_state.on_body_dropped(connection_key, clock());
                                fate = "bridge_full";
                            }
                        }
                    }
                    tracing::debug!(name: "tx_relay.tx_in", target: "tx_relay", peer = ?connection_key, len = msg.len(), fate);
                }
            } else if packet_type == PACKET_TYPE_MEMPOOL_REQ {
                if !msg.is_empty() {
                    kill!("Malformed MEMPOOL_REQ");
                    continue 'process_packets;
                }
                tracing::debug!(name: "tx_relay.mempool_req_in", target: "tx_relay", peer = ?connection_key);
                if tx_bridge.is_some() {
                    tx_outs.extend(tx_state.on_mempool_req(connection_key, clock()));
                }
            } else if packet_type == PACKET_TYPE_FLY_PROOF_REQ {
                if !msg.is_empty() {
                    kill!("Malformed FLY_PROOF_REQ");
                    continue 'process_packets;
                }
                if fly_peers.entry(connection_key).or_default().serve(std::time::Instant::now()) {
                    fly_thread.serve(connection_key, &block_writer.finalized_state.db, &block_writer.non_finalized_state);
                }

            } else if packet_type == PACKET_TYPE_FLY_PROOF {
                if fly_peers.entry(connection_key).or_default().take_proof() {
                    fly_thread.verify(connection_key, msg, zebra_debug_time::now_unix_time());
                }

            } else if packet_type == PACKET_TYPE_CERT_PROOF_REQ || packet_type == PACKET_TYPE_CERT_LINES_REQ {
                let Some((chain, number)) = some_or_kill!(proof_sync::read_request(msg), "Malformed CERT_PROOF_REQ or CERT_LINES_REQ") else {
                    continue 'process_packets;
                };
                let is_for_proof = packet_type == PACKET_TYPE_CERT_PROOF_REQ;
                let ask = if is_for_proof { proof_sync::Ask::Proof { have: number } } else { proof_sync::Ask::Lines { block: number } };
                proof_requests_to_serve.retain(|&(key, of, asked)| {
                    (key, of, matches!(asked, proof_sync::Ask::Proof { .. })) != (connection_key, chain, is_for_proof)
                });
                proof_requests_to_serve.push((connection_key, chain, ask));

            } else if packet_type == PACKET_TYPE_CERT_PROOF {
                let Some(proof) = some_or_kill!(proof_sync::read_proof(msg), "Malformed CERT_PROOF") else {
                    continue 'process_packets;
                };
                proof_threads.on_sent(connection_key, proof_threads::Sent::Proof(proof));

            } else if packet_type == PACKET_TYPE_CERT_LINES {
                let Some((chain, block, lines)) = some_or_kill!(proof_sync::read_lines(msg), "Malformed CERT_LINES") else {
                    continue 'process_packets;
                };
                proof_threads.on_sent(connection_key, proof_threads::Sent::Lines { chain, block, lines });

            } else if packet_type == PACKET_TYPE_BFT_STATUS {
                let Some(their_bft_len) = some_or_kill!(bft_sync::read_bft_status(msg), "Malformed BFT_STATUS") else {
                    continue 'process_packets;
                };
                peer.their_bft_len = their_bft_len;

            } else if packet_type == PACKET_TYPE_CERT_SIGNATURES_REQ {
                let Some(wanted) = some_or_kill!(certificate_sync::read_signatures_request(msg), "Malformed CERT_SIGNATURES_REQ") else {
                    continue 'process_packets;
                };
                signature_requests_to_serve.retain(|(key, _)| *key != connection_key);
                signature_requests_to_serve.push((connection_key, wanted));

            } else if packet_type == PACKET_TYPE_CERT_SIGNATURES {
                // Unasked for, or too late to be wanted.
                let asked = signatures_asked_of.iter().position(|key| *key == connection_key).and_then(|at| signatures_asked_of.remove(at));
                if asked.is_none() || !signature_fallback.is_asking() {
                    continue 'process_packets;
                }
                let Some(certificates) = some_or_kill!(certificate_sync::read_signatures(msg), "Malformed CERT_SIGNATURES") else {
                    continue 'process_packets;
                };
                certificates.iter().for_each(|pointer| signatures_received.count(&pointer.certificate));
                let mut filled = 0;
                for (&height, (_, decision)) in bft_fetched.iter_mut() {
                    let lacked_its_own = !decision.fat_pointer.certificate.holds_signatures();
                    filled += certificate_sync::fill_in_signatures([&mut *decision], &certificates);
                    if lacked_its_own && decision.fat_pointer.certificate.holds_signatures() {
                        signatures_from.insert(height, connection_key);
                    }
                }
                if filled > 0 {
                    signature_fallback.on_signatures();
                }

            } else if packet_type == PACKET_TYPE_BFT_REQ || packet_type == PACKET_TYPE_BFT_REQ_WITHOUT_SIGNATURES {
                let Some((from, count)) = some_or_kill!(bft_sync::read_bft_req(msg), "Malformed BFT_REQ") else {
                    continue 'process_packets;
                };
                // Served after this tick's block responses, under the same backpressure; a newer
                // request from the same peer replaces an unserved one.
                bft_requests_to_serve.retain(|(key, ..)| *key != connection_key);
                bft_requests_to_serve.push((connection_key, from, count, packet_type == PACKET_TYPE_BFT_REQ_WITHOUT_SIGNATURES));

            } else if packet_type == PACKET_TYPE_BFT_DECISIONS || packet_type == PACKET_TYPE_BFT_DECISIONS_WITHOUT_SIGNATURES {
                let without_signatures = packet_type == PACKET_TYPE_BFT_DECISIONS_WITHOUT_SIGNATURES;
                // Taken only as the answer to a request.
                if without_signatures && !bft_requests.iter().any(|&(key, _, _, without, _)| key == connection_key && without) {
                    continue 'process_packets;
                }
                let read = if without_signatures { bft_sync::read_bft_decisions_without_signatures(msg) } else { bft_sync::read_bft_decisions(msg) };
                let Some(decisions) = some_or_kill!(read, "Malformed BFT_DECISIONS") else {
                    continue 'process_packets;
                };
                // Each parent's certificate but the first's is the one before.
                let parents = decisions.first().map(|decision| &decision.block.previous_block_fat_ptr);
                parents.into_iter().chain(decisions.iter().map(|decision| &decision.fat_pointer)).for_each(|pointer| signatures_received.count(&pointer.certificate));
                if bft::bft_is_dropped() {
                    continue 'process_packets;
                }
                let next = bft::decided_len();
                let first_fetchable = if bft_runner.rules.fetches_genesis() { 0 } else { 1 };
                let requested = bft_requests.iter().position(|&(key, from, _, without, _)| {
                    key == connection_key && without == without_signatures && decisions.first().is_some_and(|d| d.height.0 == from)
                });
                if let Some((_, from, count, ..)) = requested.map(|i| bft_requests.swap_remove(i)) {
                    // The answer to a request still open, however late: keep the heights asked
                    // for, and who sent them.
                    for decision in decisions {
                        let height = decision.height;
                        if height.0 < from.max(first_fetchable) || height.0 >= from + u64::from(count) {
                            continue;
                        }
                        if height.0 < next {
                            // Decided here since we asked: the same block, or a conflicting quorum.
                            if let bft::DecidedCheck::Invalid { .. } = bft_runner.check_decided_height(&decision.block, &decision.fat_pointer, "a peer served") {
                                note_rejection(&mut bft_peer_rejections, connection_key);
                            }
                        } else if height.0 < next + BFT_FETCH_AHEAD && (decision.holds_signatures() || !bft_fetched.contains_key(&height)) {
                            bft_fetched.insert(height, (connection_key, decision));
                            signatures_from.remove(&height);
                        }
                    }
                    peer.bft_answered_at = Some(clock());
                } else if !without_signatures {
                    // Not asked for: a decision for our next height that can be stored at once is
                    // as good as one we asked for, since its certificate vouches for it. Nothing
                    // else is kept, so no peer can occupy the fetch window with what it chooses.
                    // A peer we are backing off is not heard: checking a decision costs PoW and
                    // signature checks on this thread.
                    if is_backing_off(&bft_peer_rejections, connection_key) {
                        continue 'process_packets;
                    }
                    for decision in decisions {
                        if decision.height.0 < first_fetchable {
                            continue;
                        }
                        if decision.height < bft::next_height() {
                            // A height decided here: the same block, or a conflicting quorum. A peer
                            // whose certificate does not hold is backed off, and so not heard here.
                            if let bft::DecidedCheck::Invalid { .. } = bft_runner.check_decided_height(&decision.block, &decision.fat_pointer, "a peer sent") {
                                note_rejection(&mut bft_peer_rejections, connection_key);
                                break;
                            }
                            continue;
                        }
                        if decision.height != bft::next_height() {
                            continue;
                        }
                        match bft_runner.feed_fetched(decision, &read_state, &mut block_writer) {
                            bft::FeedOutcome::Fed => {}
                            bft::FeedOutcome::NotReady(_) => break,
                            bft::FeedOutcome::Refused { why, peer_fault } => {
                                if peer_fault {
                                    kill!("Sent a malformed BFT decision: {why}");
                                    continue 'process_packets;
                                }
                                // Possibly our own state disagreeing, as for a fetched decision.
                                note_rejection(&mut bft_peer_rejections, connection_key);
                                break;
                            }
                        }
                    }
                }

            } else {
                // Logged once per peer and type: a newer peer sends what we do not know on
                // every tick, and that is not news after the first time.
                if peer.protocol.first_unknown(packet_type) {
                    warning!("NewNet: Got unknown msg type={packet_type:#04x} len={} from a peer of protocol version {:?}, ignoring it from them from now on.", msg.len(), peer.protocol.version());
                }
                continue 'process_packets;
            }

            peer_manager.mark_recent(connection_address, monotonic_clock_ns());
        }

        blocks_to_commit.sort_by_key(|(_, block)| block.coinbase_height().expect("all blocks in the commit queue should already have been confirmed to have a height"));

        // @Temporary: just pull one and wait to commit it.
        let mut any_blocks_in_the_queue_can_make_progress = false;
        let commit_start = std::time::Instant::now();
        let mut commit_head: Option<CommitHead> = None;
        let mut committed_this_tick = 0u64;
        let mut committed_blocks: Vec<(u32, Hash, i64)> = Vec::new();
        let mut waits_for_a_proof: Option<(Hash, u32)> = None;
        blocks_to_commit.retain(|(hash, block_arc)| {
            if zebra_chain::shutdown::is_shutting_down() { return true; }
            // A pass can verify many blocks, and tenderlink waits on this thread for every
            // Validate and Decided answer. Serve it between blocks, not only between ticks; a
            // decision stored here can also let the next block's fat pointer resolve.
            sync_wakes.drain(&mut bft_runner, &read_state, &mut block_writer);
            feed_ready_decisions(&mut bft_fetched, &mut bft_runner, &read_state, &mut block_writer, &mut peers_to_kill, &mut bft_peer_rejections, &mut signatures_from);
            let hash = *hash;
            let block_arc = block_arc.clone();

            let parent_hash = block_arc.header.previous_block_hash;
            let fate = fates.get_mut(&hash).expect("every queued block has a fate");

            if read_state.known_block(parent_hash).is_none() {
                commit_head.get_or_insert(CommitHead::ParentMissing);
                fate.tell_pending(&synthetic_peers, hash, format_args!("parent {parent_hash} is not committed yet"));
                return true; // keep
            }

            any_blocks_in_the_queue_can_make_progress = true;

            let height = block_arc.coinbase_height().expect("all blocks in the commit queue should already have been confirmed to have a height").0;
            // a deferred block gets retried every tick; only narrate the first attempt
            let first_attempt = fate.cheap_checks.is_none();
            // Verify synchronously, immediately before committing. This must NOT run at
            // packet-receipt time: the block that created the outputs this one spends may still
            // be sitting in this queue rather than committed, and the UTXO load would fail for a
            // perfectly valid block.
            let verdict = {
                let network = read_state.network().clone();
                // Matches SemanticBlockVerifier: PoW is skipped on networks that disable it.
                let check_pow = !network.disable_pow();

                // The agreed order: header (PoW gate) -> body (merkle binds the height) ->
                // commitment (binds the fat pointer to the PoW) -> crosslink gate -> expensive.
                // The crosslink gate MUST come after the body: it makes permanent, height-keyed
                // decisions, and until the merkle root is checked the height is not bound to the
                // PoW'd header.
                let cheap_result = if let Some(cheap) = &fate.cheap_checks {
                    Ok(cheap.clone())
                } else {
                    let res = (verify_fns.check_header)(&block_arc.header, &network, block::Height(height), zebra_debug_time::now(), check_pow)
                        .map_err(|err| ("header", err, false))
                        .and_then(|()| (verify_fns.check_body)(&block_arc, &network, block::Height(height)).map_err(|err| ("body", err, false)))
                        // Only the commitment binds the fat pointer to the proof of work, so
                        // check it before the gate and transaction verification (#303). Without
                        // this, a valid block with a swapped pointer costs a full verification.
                        .and_then(|cheap| {
                            read_state
                                .block_commitment_is_valid_for_parent(&block_arc)
                                .map(|()| cheap)
                                // Debug, to match the text a commit failure reports.
                                .map_err(|err| {
                                    let defer = matches!(err, crate::ValidateContextError::InvalidBlockCommitment(
                                        block::CommitmentError::UnavailablePointerHistory));
                                    ("commitment", BlockVerifyError { msg: format!("{err:?}"), misbehavior_score: 0 }, defer)
                                })
                        });
                    if let Ok(cheap) = &res {
                        fate.cheap_checks = Some(cheap.clone());
                    }
                    res
                };
                match cheap_result {
                    Err(outcome) => Err(outcome),
                    Ok(cheap) => {
                        // Hold unresolved pointers for retry. Only a permanent rejection
                        // drops the block and its descendants.
                        let child_fat_pointer = block_arc.fat_pointer_to_tfc.clone();
                        let parent_fat_pointer = read_state.any_chain_citation(parent_hash);

                        // Signatures dominate the Display form and never matter for "why is this
                        // stuck" -- hash + ovd + count is enough to identify the pointer.
                        let fp_brief = |fp: &zcash_primitives::bft::FatPointerToTFC| {
                            let v = &fp.vote_for_block_without_finalizer_public_key;
                            format!("{{hash:{} ovd:{} sigs:{}}}", hex::encode(&v[0..32]), hex::encode(&v[32..]), fp.certificate.len())
                        };

                        let (gate, defer_msg) = if let Some(parent_fp) = &parent_fat_pointer {
                            let msg = format!("child fp {} / parent fp {} not resolvable yet", fp_brief(&child_fat_pointer), fp_brief(parent_fp));
                            (bft::admit_fat_pointer(&bft::bft_chain().read().unwrap(), &crosslink_params, &read_state, parent_hash, parent_fp, &child_fat_pointer, block::Height(height)), msg)
                        } else {
                            // known_block() saw the parent but its citation is unavailable;
                            // the two views disagreeing is itself worth seeing in the log.
                            (None, format!("parent citation {parent_hash} not found (child fp {})", fp_brief(&child_fat_pointer)))
                        };

                        network_trace::ancestry::record(|| {
                            let verdict = match &gate {
                                None => "Defer",
                                Some(crate::CrosslinkVerdict::Reject | crate::CrosslinkVerdict::RejectSignatures) => "Reject",
                                Some(crate::CrosslinkVerdict::Accept { .. }) => "Accept",
                            };
                            let previous = parent_fat_pointer.as_ref()
                                .map_or_else(|| "?".to_owned(), bft::trace_pointer);
                            let cited = bft::trace_pointer(&child_fat_pointer);
                            format!("Gate {hash} {parent_hash} {previous} {cited} {verdict}")
                        });

                        match gate {
                            // Reversible: the TFC has not arrived. Hold the block and
                            // re-check next tick rather than dropping and re-downloading it.
                            None => Err(("crosslink", BlockVerifyError { msg: defer_msg, misbehavior_score: 0 }, true)),
                            // Permanent, per the gate's own documentation. Drop it.
                            Some(crate::CrosslinkVerdict::Reject) => {
                                let msg = match &parent_fat_pointer {
                                    Some(parent_fp) if bft::names_parents_tfc_by_another_certificate(parent_fp, &child_fat_pointer) => {
                                        "fat pointer names its parent's TFC by another certificate than its parent's pointer"
                                    }
                                    _ => "fat pointer regressed, is too early, or names no quorum",
                                };
                                Err(("crosslink", BlockVerifyError { msg: msg.to_string(), misbehavior_score: 0 }, false))
                            }
                            // This copy's signatures are bad, and the block may have good ones.
                            Some(crate::CrosslinkVerdict::RejectSignatures) => {
                                Err(("signatures", BlockVerifyError { msg: "the fat pointer's signatures do not verify".to_string(), misbehavior_score: 0 }, false))
                            }
                            // `pos_payout` travels with the block to `Chain::push`: the gate is the
                            // only place that resolves the certificate and what it finalizes.
                            Some(crate::CrosslinkVerdict::Accept { pos_payout }) => {
                                // Snapshot on the writer thread before giving pure crypto work
                                // to the worker. Same-block outputs are still resolved by the
                                // verifier itself; it never receives a ReadState or DB handle.
                                let mut spent_utxos = std::collections::HashMap::new();
                                for tx in &block_arc.transactions {
                                    if zebra_chain::shutdown::is_shutting_down() { return true; }
                                    for outpoint in tx.spent_outpoints() {
                                        if !spent_utxos.contains_key(&outpoint) {
                                            if let Some(utxo) = read_state.any_chain_utxo(&outpoint) {
                                                spent_utxos.insert(outpoint, utxo);
                                            }
                                        }
                                    }
                                }
                                let result = if fate.trusted {
                                    Ok(zebra_chain::transparent::new_ordered_outputs(&block_arc, &cheap.transaction_hashes))
                                } else {
                                    let Some(result) = verify_expensive_cancellable(
                                        verify_fns, block_arc.clone(), network, cheap.clone(), spent_utxos,
                                    ) else { return true; };
                                    result
                                };
                                match result {
                                    Err(err) => Err(("expensive", err, false)),
                                    Ok(new_outputs) => Ok((cheap, new_outputs, pos_payout)),
                                }
                            }
                        }
                    }
                }
            };

            // Shutdown is not a verification failure: keep the block and its pending
            // reply for teardown rather than reporting a bad peer or starting a write.
            // Once handle_commit starts, it and all bookkeeping below must finish.
            if zebra_chain::shutdown::is_shutting_down() { return true; }

            // A deferrable verdict means "not yet", not "no": keep the block so the next tick
            // can retry it, instead of dropping it and paying for another download.
            if let Err((phase, err, true)) = &verdict {
                commit_head.get_or_insert(if *phase == "crosslink" { CommitHead::BftGate } else { CommitHead::DeferredOther });
                if *phase == "crosslink"
                    && waits_for_a_proof.is_none()
                    && bft::waits_for_a_proof(&bft::bft_chain().read().unwrap(), &block_arc.fat_pointer_to_tfc)
                {
                    waits_for_a_proof = Some((hash, height));
                }
                if first_attempt { tracing::debug!(name: "block.deferred", height, %hash, phase, reason = %err.msg); }
                fate.warn_if_stalled(height, hash, format_args!("{phase}: {}", err.msg));
                fate.tell_pending(&synthetic_peers, hash, format_args!("{phase}: {}", err.msg));
                return true; // keep
            }

            // The sync path now GATES the commit: a rejection here means the block is never
            // submitted. The old route (verifier router -> StateService -> queue_and_commit ->
            // orphan queue -> sent-hash bookkeeping) is bypassed entirely; the write task is
            // handed a block we already verified, leaving only contextual validation.
            let res = match &verdict {
                Ok((cheap, new_outputs, pos_payout)) => {
                    let semantically_verified = crate::SemanticallyVerifiedBlock {
                        block: block_arc.clone(),
                        hash,
                        height: cheap.height,
                        new_outputs: new_outputs.clone(),
                        transaction_hashes: cheap.transaction_hashes.clone(),
                        pos_payout: *pos_payout,
                        received_time: Some(std::time::Instant::now()),
                    };
                    block_writer
                        .handle_commit(semantically_verified)
                        .map(|()| hash)
                        .map_err(|err| {
                            // Ask the state whether the block is there, not the error's text: the
                            // only commit errors named Duplicate are double spends
                            // (DuplicateTransparentSpend, Duplicate*Nullifier), which are rejections.
                            if known_outcome(&read_state, hash).is_some() {
                                BlockCommitError::Duplicate
                            } else {
                                use crate::ValidateContextError;
                                match &err {
                                    ValidateContextError::CommitTaskExited => {
                                        tracing::error!(name: "block.commit_failed", height, %hash, error = %err);
                                    }
                                    ValidateContextError::HistoryTreeError(cause)
                                        if matches!(cause.as_ref(), zebra_chain::history_tree::HistoryTreeError::IOError(_)) => {
                                        tracing::error!(name: "block.commit_failed", height, %hash, error = %err);
                                    }
                                    _ => tracing::warn!(name: "block.rejected", height, %hash, phase = "contextual", reason = %err),
                                }
                                BlockCommitError::Other(format!("{err:?}"))
                            }
                        })
                }
                Err((phase, err, _)) => {
                    tracing::warn!(name: "block.rejected", height, %hash, phase, reason = %err.msg);
                    Err(BlockCommitError::Other(format!("{phase}: {}", err.msg)))
                }
            };

            let outcome = match (&verdict, &res) {
                (_, Ok(committed)) => IngestOutcome::Committed(*committed),
                (_, Err(BlockCommitError::Duplicate)) => known_outcome(&read_state, hash).unwrap_or(IngestOutcome::Known {
                    location: crate::response::KnownBlockLocation::BestChain,
                    height: block::Height(height),
                }),
                (Err((phase, err, _)), _) => IngestOutcome::Failed {
                    reason: format!("{phase}: {}", err.msg),
                    misbehavior_score: err.misbehavior_score,
                },
                (_, Err(BlockCommitError::Other(why))) => IngestOutcome::Failed {
                    reason: why.clone(),
                    misbehavior_score: 0,
                },
            };
            let failed = matches!(outcome, IngestOutcome::Failed { .. });
            if res.is_ok() {
                committed_this_tick += 1;
                committed_blocks.push((height, hash, block_arc.header.time.timestamp()));
                last_commit = clock();
            }
            commit_head.get_or_insert(if failed { CommitHead::Failed } else { CommitHead::Committed });
            if let (Some(request), Some(key)) = (fate.observation, fate.delivered_by) {
                let session = current_connections.iter().find(|(a, _)| a.connection_key() == key)
                    .map(|(_, hash)| *hash);
                if let Some(peer) = peers.get_mut(&key) {
                    let before = peer.latest_committed_request;
                    request.committed(session, fate.trusted, res.is_ok(), &mut peer.latest_committed_request);
                    if let Some(controller) = &public_policy {
                        if peer.latest_committed_request != before {
                            peer.recovery_commit = session.zip(peer.latest_committed_request);
                            if let Some((handshake, requested)) = peer.recovery_commit {
                                controller.verified_progress(&mut peer_manager, handshake, requested, before);
                            }
                        }
                    }
                }
            }
            // The header checks read only what the hash covers. The body checks read what the merkle
            // root covers and the certificate's bitmap, and both held when the copy arrived. A copy
            // that passed the commitment check is the one its header commits to, but for the
            // certificate's signatures. So only those and the commitment can blame the copy.
            let is_bad_copy = match &verdict {
                Err(("commitment", ..)) => commitment_blames_the_copy(read_state.block_commitment_is_valid_for_parent(&block_arc)),
                Err(("signatures", ..)) => true,
                _ => false,
            };
            let delivered_by = settle_fate(&mut fates, &synthetic_peers, hash, outcome);

            // Here only a bad header gets the peer killed: the hash commits to the header and nothing
            // else, so the peer advertised a block that cannot exist. A bad body may be forged
            // under an honest block's hash, and the same peer may serve the honest one once its
            // rejection entry expires.
            if let Some(key) = delivered_by {
                if failed {
                    let rejection = if is_bad_copy { note_rejected_copy(&mut rejections, hash) } else { note_rejection(&mut rejections, hash) };
                    note_rejected_server(rejection, key);
                }
                if let Some(peer) = peers.get_mut(&key) {
                    peer.is_unreliable = is_bad_copy || (peer.is_unreliable && res.is_err());
                }
                if let Err(("header", err, _)) = &verdict {
                    if err.misbehavior_score > 0 {
                        peers_to_kill.push((key, format!("served block {hash} with an invalid header: {}", err.msg)));
                    }
                }
            }

            match res {
                Ok(_) => {
                    // handle_commit() already published the new chain state through the tip and
                    // non-finalized-state channels, on this thread, before returning. Anything
                    // that wants the chain view reads it back out of the state.
                    tracing::debug!(name: "block.committed", height, %hash);
                }
                Err(BlockCommitError::Duplicate) => tracing::debug!(name: "block.already_committed", height, %hash),
                Err(BlockCommitError::Other(_)) => {}
            }
            false // remove
        });

        let our_tip_height = fly_our_work.1.map_or(fly_our_work.0, |(height, _)| height.0);
        let ours = fly_our_work.2.as_ref();
        if committed_blocks.iter().any(|&(height, hash, mined_at)| {
            let chain = flyclient::ProofChain::holding(&block_writer.finalized_state.db, &block_writer.non_finalized_state, &fly_nodes, hash);
            fly_peers.values().any(|peer| peer.delivered(our_tip_height, ours, height, mined_at, |at| chain.hash(at)))
        }) {
            fly_lead_watch.delivered();
        }

        feed_ready_decisions(&mut bft_fetched, &mut bft_runner, &read_state, &mut block_writer, &mut peers_to_kill, &mut bft_peer_rejections, &mut signatures_from);
        if let Some(controller) = &mut public_policy {
            let interval = controller.observe(&mut peer_manager, &shared_transport, &peers, committed_this_tick != 0);
            next_peer_connect = next_peer_connect.min(clock() + interval);
        }
        sync_profile.record_tick(commit_head, committed_this_tick, commit_start.elapsed(), bft_runner.parked_decision.is_some());
        if sync_profile.since.elapsed() >= SYNC_PROFILE_INTERVAL {
            let height = read_state.best_tip().map_or(0, |(h, _)| h.0);
            let now = if public_policy.is_some() { std::time::Instant::now() } else { clock() };
            let window = std::time::Duration::from_millis(peer_networking::isolation::Config::default().window_ms);
            let recent_block_sessions = current_connections.iter()
                .filter_map(|(address, _)| peers.get(&address.connection_key()))
                .filter(|peer| block_observation::fresh(peer.latest_committed_request, now, window))
                .count();
            tracing::debug!(name: "network.connectivity", totals = ?shared_transport.connectivity(), recent_block_sessions);
            sync_profile.report(
                catching_up || peers.values().any(|p| p.their_tree.tip_height > height),
                height,
                bft::decided_len().checked_sub(1),
                bft_fetched.len(),
                blocks_to_commit.len(),
                peers.iter().map(|(_, peer)| peer.block_downloads.used_flags.count_ones()).sum(),
                current_connections.len(),
                peers.len(),
                peer_manager.address_counts(),
                || network_thread_handle.take_lock_times(),
            );
        }

        // No proof has come for the certificate the chain waits on: fetch it with its signatures.
        let may_be_proven = waits_for_a_proof
            .is_none_or(|(_, height)| proof_threads.covered(proof_sync::Chain::Pow).is_none_or(|covered| height <= covered));
        if block_fallback.step(waits_for_a_proof.map(|(hash, _)| hash), may_be_proven, std::time::Instant::now()) {
            tracing::warn!(name: "proofs.fetching_blocks_in_full", block = ?waits_for_a_proof, "no proof came for the certificate of a PoW block; fetching blocks again with their signatures");
            blocks_to_commit.retain(|(hash, block)| {
                if block.holds_signatures() {
                    return true;
                }
                settle_fate(&mut fates, &synthetic_peers, *hash, IngestOutcome::Failed {
                    reason: "no proof came for its certificate".to_string(),
                    misbehavior_score: 0,
                });
                false
            });
            for peer in peers.values_mut() {
                for dl_i in 0..peer.block_downloads.slots.len() {
                    if peer.block_downloads.slot_is_used(dl_i) && !peer.block_downloads.slots[dl_i].with_signatures {
                        peer.block_downloads.remove(dl_i);
                    }
                }
            }
            dl_init_wanted = true;
        }

        // Keep blocks awaiting a parent across idle ticks. Only discard heights
        // that can no longer commit because the finalized tip has reached them.
        let finalized_height = read_state.finalized_tip().map_or(0, |(h, _)| h.0);
        blocks_to_commit.retain(|(hash, block)| {
            let height = block.coinbase_height().map_or(0, |h| h.0);
            if height <= finalized_height {
                if TRACE { tracing::info!("Dropping cached block @ {height} {hash}: at or below finalized {finalized_height}"); }
                let outcome = known_outcome(&read_state, *hash).unwrap_or_else(|| IngestOutcome::Failed {
                    reason: format!("height {height} is at or below the finalized height {finalized_height}"),
                    misbehavior_score: 0,
                });
                settle_fate(&mut fates, &synthetic_peers, *hash, outcome);
                return false;
            }
            true
        });

        // Bound the cache. See MAX_DEFERRED_BLOCKS and eviction_index().
        while blocks_to_commit.len() > MAX_DEFERRED_BLOCKS {
            let Some(evict_i) = eviction_index(&blocks_to_commit, &read_state) else { break; };
            let (evicted, _) = blocks_to_commit.remove(evict_i);
            if TRACE { tracing::info!("Block cache full; evicting: {}", evicted); }
            settle_fate(&mut fates, &synthetic_peers, evicted, IngestOutcome::Failed {
                reason: "evicted from the full commit queue".to_string(),
                misbehavior_score: 0,
            });
        }
        debug_assert_eq!(fates.len(), blocks_to_commit.len());

        for (key, reason) in peers_to_kill.drain(..) {
            if let Some((address, _)) = current_connections.iter().find(|(addr, _)| addr.connection_key() == key).cloned() {
                kill_peer(&mut current_connections, &mut peer_manager, &mut synthetic_peers, &address, reason);
                dbg_panic!();
            }
        }

        let _ = any_blocks_in_the_queue_can_make_progress;

        // The remainder of the tick goes to BFT requests, so a round does not wait out the tick.
        // Work that arrives in it, such as a submitted block, starts the next tick early.
        // A download pass falling due inside the idle wait ends it then, so a STATUS that brought
        // the pass forward is acted on when the pass is due, not at the next full tick.
        SYNC_TICKS_DONE.fetch_add(1, std::sync::atomic::Ordering::Release);
        if !zebra_chain::shutdown::is_shutting_down() {
            // The periodic pass is due on `clock()`, one a STATUS wants once the real-time floor has
            // passed; the wait is in real time.
            let dl_due_at = if dl_init_wanted {
                last_dl_init + std::time::Duration::from_millis(DL_INIT_WOKEN_MIN_MS)
            } else {
                std::time::Instant::now() + next_dl_init.saturating_duration_since(clock())
            };
            let idle_until = (loop_start + tick_duration).min(dl_due_at.max(loop_start + woken_tick_min));
            sync_wakes.wait(loop_start + woken_tick_min, idle_until, &mut bft_runner, &read_state, &mut block_writer);
        }
    }
    if let Some(controller) = public_policy { controller.shutdown(&mut peer_manager); }
    rt.block_on(bft_runner.shutdown());
    rt.block_on(block_writer.finish_backup());
    wait_for_trace_writers(seal_traces(&mut block_writer, true));
    tracing::info!("NewNet: writer stopped after completing in-flight commits");
}

mod tests {
    #[allow(unused_imports)]
    use super::*;

    #[test]
    fn historical_progress_is_batched_only_for_far_ahead_peers() {
        let window = NEAR_TIP_CHAIN_LEN;
        let last = 200;
        let far = last + 3 * window;
        assert!(should_announce_tip(last, far, None));
        assert!(!should_announce_tip(last + 1, far, Some(last)));
        assert!(!should_announce_tip(last + window / 2 - 1, far, Some(last)));
        assert!(should_announce_tip(last + window / 2, far, Some(last)));
        // A replacement at the last announced height or a rollback.
        assert!(should_announce_tip(last, far, Some(last)));
        assert!(should_announce_tip(last - 1, far, Some(last)));
        // Peers at our tip, behind us, or within the advertised window.
        for peer_tip in [0, last + 1, last + window] {
            assert!(should_announce_tip(last + 1, peer_tip, Some(last)));
        }
    }

    #[cfg(test)]
    fn bft_peer(port: u16, their_bft_len: u64, answered_ago: Option<std::time::Duration>, now: std::time::Instant) -> (ConnectionKey, Peer) {
        let key = ConnectionKey { ip: std::net::Ipv6Addr::LOCALHOST, port, key_15_bits: 0 };
        let peer = Peer { their_bft_len, bft_answered_at: answered_ago.map(|ago| now - ago), ..Default::default() };
        (key, peer)
    }

    /// Random failed deliveries of a few hashes from a few peers, with backoffs run out at random:
    /// a hash is never asked of a peer that served it bad bytes while its entry lives. A bad copy
    /// leaves it open to every other peer at once, and a bad block once its backoff runs out.
    #[test]
    fn fuzz_rejected_servers() {
        use rand::{RngExt, SeedableRng};
        let seed: u64 = std::env::var("FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let (mut excluded, mut asked_after_backoff, mut asked_after_only_bad_copies) = (0, 0, 0);
        for case in 0..200 {
            let hashes: Vec<Hash> = (0..rng.random_range(1..4u8)).map(|i| Hash([i; 32])).collect();
            let servers: Vec<ConnectionKey> = (0..rng.random_range(1..40u16))
                .map(|port| ConnectionKey { ip: std::net::Ipv6Addr::LOCALHOST, port, key_15_bits: 0 })
                .collect();
            let mut rejections: HashMap<Hash, Rejection> = HashMap::new();
            let mut model: HashMap<Hash, (u32, bool, Vec<ConnectionKey>)> = HashMap::new(); // strikes, backing off, servers
            for op in 0..rng.random_range(1..300) {
                let hash = hashes[rng.random_range(0..hashes.len())];
                let server = servers[rng.random_range(0..servers.len())];
                match rng.random_range(0..4) {
                    0 | 1 => {
                        let is_bad_copy = op % 5 != 0;
                        let rejection = if is_bad_copy { note_rejected_copy(&mut rejections, hash) } else { note_rejection(&mut rejections, hash) };
                        note_rejected_server(rejection, server);
                        let (strikes, backing_off, served) = model.entry(hash).or_default();
                        if !is_bad_copy {
                            *strikes += 1;
                            *backing_off = true;
                        }
                        if !served.contains(&server) {
                            served.push(server);
                        }
                    }
                    2 => {
                        if let (Some(rejection), Some(entry)) = (rejections.get_mut(&hash), model.get_mut(&hash)) {
                            rejection.retry_at = std::time::Instant::now() - std::time::Duration::from_millis(1);
                            entry.1 = false;
                        }
                    }
                    _ => {
                        let asked = !is_backing_off_from(&rejections, hash, server);
                        let expected = match model.get(&hash) {
                            None => true,
                            Some((_, backing_off, served)) => !backing_off && !served.contains(&server),
                        };
                        assert_eq!(asked, expected, "seed {seed} case {case} op {op}: hash {hash} server {server:?}");
                        match model.get(&hash) {
                            Some((_, false, _)) if !asked => excluded += 1,
                            Some((0, ..)) => asked_after_only_bad_copies += 1,
                            Some((_, false, _)) => asked_after_backoff += 1,
                            _ => {}
                        }
                    }
                }
                for (hash, (strikes, _, served)) in &model {
                    let rejection = &rejections[hash];
                    assert_eq!(rejection.strikes, *strikes, "seed {seed} case {case} op {op}");
                    assert_eq!(&rejection.served_by, served, "seed {seed} case {case} op {op}");
                    assert_eq!(is_backing_off(&rejections, *hash), model[hash].1, "seed {seed} case {case} op {op}");
                }
            }
        }
        assert!(
            excluded > 100 && asked_after_backoff > 100 && asked_after_only_bad_copies > 100,
            "seed {seed}: {excluded} excluded, {asked_after_backoff} asked after a backoff, {asked_after_only_bad_copies} asked after only bad copies"
        );
    }

    /// Only a peer that has recently answered our requests can hold tenderlink back: a length
    /// advertised by a peer that never serves holds nothing, nor does one from a peer backing off.
    #[test]
    fn bft_catch_up_hold_needs_a_peer_that_serves() {
        let now = std::time::Instant::now();
        let mut peers = HashMap::new();
        let no_rejections = HashMap::new();

        let (liar, peer) = bft_peer(1, u64::MAX, None, now);
        peers.insert(liar, peer);
        assert!(!bft_catching_up(&peers, &no_rejections, 10, now), "an advertised length alone holds nothing");

        let (stale, peer) = bft_peer(2, 1_000, Some(BFT_EVIDENCE_WINDOW * 2), now);
        peers.insert(stale, peer);
        assert!(!bft_catching_up(&peers, &no_rejections, 10, now), "an answer long ago holds nothing");

        let (server, peer) = bft_peer(3, 10 + BFT_CATCH_UP_SLACK, Some(std::time::Duration::from_secs(1)), now);
        peers.insert(server, peer);
        assert!(!bft_catching_up(&peers, &no_rejections, 10, now), "within the slack is caught up");

        peers.get_mut(&server).unwrap().their_bft_len = 10 + BFT_CATCH_UP_SLACK + 1;
        assert!(bft_catching_up(&peers, &no_rejections, 10, now));

        let mut rejections = HashMap::new();
        note_rejection(&mut rejections, server);
        assert!(!bft_catching_up(&peers, &rejections, 10, now), "a peer backing off holds nothing");
    }

    /// A restarted node holds tenderlink until a peer answers, every peer that reported is within
    /// the slack, or the hold runs out.
    #[test]
    fn bft_startup_hold_ends_on_an_answer_on_peers_level_with_us_or_on_time() {
        let now = std::time::Instant::now();
        let until = now + BFT_STARTUP_HOLD;
        let mut peers = HashMap::new();
        assert!(bft_startup_holding(&peers, 10, until, now), "no peer heard from yet");
        assert!(!bft_startup_holding(&peers, 10, until, until), "the hold runs out");

        let (ahead, peer) = bft_peer(1, 100, None, now);
        peers.insert(ahead, peer);
        assert!(bft_startup_holding(&peers, 10, until, now), "a peer ahead that has not answered yet");

        peers.get_mut(&ahead).unwrap().bft_answered_at = Some(now);
        assert!(!bft_startup_holding(&peers, 10, until, now), "an answer hands over to bft_catching_up");

        let mut peers = HashMap::new();
        let (level, peer) = bft_peer(2, 10 + BFT_CATCH_UP_SLACK, None, now);
        peers.insert(level, peer);
        let (silent, peer) = bft_peer(3, 0, None, now);
        peers.insert(silent, peer);
        assert!(!bft_startup_holding(&peers, 10, until, now), "every peer that reported is level with us");
    }

    /// Requests go round all the peers that hold the wanted height, skipping those backing off.
    #[test]
    fn bft_holders_are_every_peer_with_the_height_and_not_backing_off() {
        let now = std::time::Instant::now();
        let mut peers = HashMap::new();
        for (port, len) in [(1, 50), (2, 80), (3, 80), (4, 20)] {
            let (key, peer) = bft_peer(port, len, None, now);
            peers.insert(key, peer);
        }
        let ports = |holders: Vec<ConnectionKey>| holders.iter().map(|key| key.port).collect::<Vec<_>>();
        assert_eq!(ports(bft_holders(&peers, &HashMap::new(), 30)), vec![1, 2, 3]);

        let mut rejections = HashMap::new();
        note_rejection(&mut rejections, ConnectionKey { ip: std::net::Ipv6Addr::LOCALHOST, port: 2, key_15_bits: 0 });
        assert_eq!(ports(bft_holders(&peers, &rejections, 30)), vec![1, 3]);
        assert_eq!(ports(bft_holders(&peers, &rejections, 60)), vec![3]);
    }

    #[cfg(test)]
    fn parse_chunk(packet: &[u8]) -> (PeerPowBlockResponseChunkHdr, &[u8]) {
        assert_eq!(packet[0], PACKET_TYPE_BLOCK_CHUNK);
        let mut msg = &packet[1..];
        let hdr = PeerPowBlockResponseChunkHdr::read_from(&mut msg).unwrap();
        (hdr, msg)
    }

    /// The harness runs only networks without proof of work, so no scenario reaches this order.
    #[test]
    fn a_served_block_is_hashed_only_after_its_header_is_checked() {
        use zebra_chain::{parameters::Network, serialization::ZcashDeserialize};
        let block = Block::zcash_deserialize(&zebra_test::vectors::BLOCK_MAINNET_1_BYTES[..]).unwrap();
        let accept = VerifyFns {
            check_header: |_, _, _, _, _| Ok(()),
            check_body: |_, _, _| unreachable!(),
            check_copy: |_, _, _| Ok(()),
            check_cheap: |_, _, _, _| unreachable!(),
            verify_expensive: |_, _, _, _| unreachable!(),
        };
        let bad_header = VerifyFns {
            check_header: |_, _, height, _, check_pow| {
                assert_eq!((height, check_pow), (Height(1), true));
                Err(BlockVerifyError { msg: "refused".to_string(), misbehavior_score: 7 })
            },
            check_copy: |_, _, _| unreachable!(),
            ..accept
        };
        let bad_copy = VerifyFns {
            check_copy: |_, _, height| {
                assert_eq!(height, Height(1));
                Err(BlockVerifyError { msg: "forged".to_string(), misbehavior_score: 0 })
            },
            ..accept
        };
        let check = |network: &Network, verify_fns: &VerifyFns| {
            check_served_block(&block, Height(1), network, chrono::Utc::now(), verify_fns).map_err(|err| (err.msg, err.misbehavior_score))
        };
        let forged = Err(("forged".to_string(), 100));
        let regtest = Network::new_regtest(Default::default());
        assert_eq!(check(&Network::Mainnet, &bad_header), Err(("header: refused".to_string(), 7)));
        assert_eq!(check(&Network::Mainnet, &bad_copy), forged);
        assert_eq!(check(&Network::Mainnet, &accept), Ok(()));
        // Without proof of work the header is left to the commit loop.
        assert_eq!(check(&regtest, &VerifyFns { check_header: |_, _, _, _, _| unreachable!(), ..bad_copy }), forged);
    }

    /// The height read for a block whose parent index names the fourth hash of a STATUS, at height 50.
    /// The second hash is at height 10.
    #[cfg(test)]
    fn height_on_the_fourth_hash(second: Hash, fourth: Hash) -> u32 {
        let (mut buf, mut o) = ([0u8; 256], 0);
        o += PacketHashTreeHdr { tip_height: 51, finalized_height: 0, hashes_start_offset: 10 + 3 * 4 + 2 * 4 }.write_to(&mut buf[o..]);
        for (parent_hash_idx, branch_end_idx, height) in [(0, 2, Some(10u32)), (2, 4, Some(50)), (3, 5, None)] {
            o += PacketHashBranch { parent_hash_idx, branch_end_idx }.write_to(&mut buf[o..]);
            if let Some(height) = height {
                o += height.write_to(&mut buf[o..]);
            }
        }
        for hash in [Hash([1; 32]), second, Hash([3; 32]), fourth, Hash([5; 32])] {
            o += hash.0.write_to(&mut buf[o..]);
        }
        let tree = NearTipBranches::read_from(&mut &buf[..o]).expect("the tree is well formed");
        let block = tree.branches[2][0];
        assert_eq!((block.parent_hash, block.this_hash), (fourth, Hash([5; 32])));
        block.this_height
    }

    /// The parent is looked up by the index the branch gives. A search for its hash through the
    /// branches before it would find the second hash here.
    #[test]
    fn a_status_branch_finds_its_parent_by_index() {
        assert_eq!(height_on_the_fourth_hash(Hash([2; 32]), Hash([2; 32])), 51);
    }

    /// As `a_status_branch_finds_its_parent_by_index`, with a hash only once in the packet.
    #[test]
    fn a_status_branch_finds_its_parent_by_index_control() {
        assert_eq!(height_on_the_fourth_hash(Hash([2; 32]), Hash([4; 32])), 51);
    }

    /// Asks for the height of the block at height 1, and of a block that is not here. If `no_body`, the
    /// first one's transactions are gone from the database, so nothing that reads them answers.
    #[cfg(test)]
    async fn heights_by_hash(no_body: bool) -> (Height, Height) {
        use crate::{DiskWriteBatch, TransactionLocation, WriteDisk};
        use zebra_chain::serialization::ZcashDeserialize;
        let blocks = [&zebra_test::vectors::BLOCK_MAINNET_GENESIS_BYTES[..], &zebra_test::vectors::BLOCK_MAINNET_1_BYTES[..]]
            .map(|bytes| std::sync::Arc::new(Block::zcash_deserialize(bytes).unwrap()));
        let hash = blocks[1].hash();
        let network = zebra_chain::parameters::Network::Mainnet;
        let (_state, read_state, _, _) = crate::service::arbitrary::populated_state_with_debug(blocks, &network, true).await;
        if no_body {
            let db = read_state.db();
            let mut batch = DiskWriteBatch::new();
            batch.zs_delete_range(
                &db.cf_handle("tx_by_loc").unwrap(),
                TransactionLocation::min_for_height(Height(1)),
                TransactionLocation::min_for_height(Height(2)),
            );
            db.write_batch(batch).unwrap();
        }
        assert_eq!(read_state.block_from_any_chain(hash.into()).is_err(), no_body);
        (height_or_max(&read_state, hash), height_or_max(&read_state, Hash([7; 32])))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_height_for_a_by_hash_request_is_found_without_the_blocks_body() {
        assert_eq!(heights_by_hash(true).await, (Height(1), Height(u32::MAX)));
    }

    /// As `the_height_for_a_by_hash_request_is_found_without_the_blocks_body`, with the body there.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_height_for_a_by_hash_request_is_found_without_the_blocks_body_control() {
        assert_eq!(heights_by_hash(false).await, (Height(1), Height(u32::MAX)));
    }

    #[test]
    fn max_size_block_is_answered_in_one_bounded_message() {
        let block: Vec<u8> = (0..BLOCK_RESPONSE_MAX_PAYLOAD).map(|i| (i * 7) as u8).collect();
        let hash = Hash([9; 32]);
        // Disabled, too small, and exactly enough: each still serves the full block and suffix.
        for budget in [0, block.len() - 1, block.len()] {
            let mut cache = SerializedBlocks::new(budget);
            for _ in 0..2 {
                let serialized = cache.get_or_insert_with(hash, || Some(block.clone())).unwrap();
                let packets = block_chunk_packets(&serialized, 5, hash, 0);
                assert_eq!(packets.len(), 1);
                assert!(packets[0].len() <= BLOCK_RESPONSE_MAX_MESSAGE);
                let (hdr, payload) = parse_chunk(&packets[0]);
                assert_eq!((hdr.offset, hdr.size, hdr.height_hash.height.0), (0, block.len() as u32, 5));
                assert_eq!(hdr.height_hash.hash_or_0, hash);
                let mut r = BlockReassembly::default();
                assert_eq!(r.insert(hdr.offset as usize, payload, true), (true, true));
                assert_eq!(r.buf, block);

                let packets = block_chunk_packets(&serialized, 5, hash, 1000);
                assert_eq!(packets.len(), 1);
                let (hdr, payload) = parse_chunk(&packets[0]);
                assert_eq!(hdr.offset, 1000);
                assert_eq!(payload, &block[1000..]);

                // Force eviction when caching is enabled, then request the original block again.
                cache.get_or_insert_with(Hash([10; 32]), || Some(vec![0; block.len()])).unwrap();
                assert!(cache.peek(&hash).is_none());
            }
        }
    }

    #[test]
    fn block_reassembly_resumes_and_rejects_inconsistent_fragments() {
        let block: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        let mut r = BlockReassembly::default();
        assert_eq!(r.insert(0, &block[..3000], false), (true, false));
        // a lost middle fragment leaves a gap; the prefix is what a retry resumes from
        assert_eq!(r.insert(6000, &block[6000..], true), (true, false));
        assert_eq!(r.received.first().map(|r| r.1), Some(3000));
        // overlapping retransmission with the same bytes is accepted and completes it
        assert_eq!(r.insert(2000, &block[2000..7000], false), (true, true));
        assert_eq!(r.buf, block);

        let mut r = BlockReassembly::default();
        assert_eq!(r.insert(0, &block[..100], false), (true, false));
        let mut forged = block[50..150].to_vec();
        forged[0] ^= 1;
        assert_eq!(r.insert(50, &forged, false).0, false, "conflicting overlap");
        assert_eq!(r.insert(100, &block[100..200], true), (true, true));
        assert_eq!(r.insert(150, &block[150..300], false).0, false, "past the declared end");
        assert_eq!(r.buf.len(), 200, "buffer never grows past the declared end");
    }

    #[test]
    fn block_request_retry_backs_off_to_a_cap() {
        let secs: Vec<u64> = (1..=6).map(|a| block_request_retry_delay(a).as_millis() as u64).collect();
        assert_eq!(secs, vec![1000, 2000, 4000, 4000, 4000, 4000]);
        assert_eq!(block_request_retry_delay(u8::MAX), BLOCK_REQUEST_RETRY_MAX);
        // the capped backoff leaves a requested slot many retries before its response deadline
        assert!(BLOCK_REQUEST_RETRY_MAX * 30 < default_block_response_deadline());
    }

    #[cfg(test)]
    fn default_block_response_deadline() -> std::time::Duration {
        block_response_deadline(tenderlink::transport::TransportLimits::default().peer_outbox_bytes as u64)
    }

    #[test]
    fn block_response_deadline_drains_the_whole_default_bulk_cap_at_the_floor_rate() {
        // 8 MiB / 64 KiB/s = 128s, + 8s allowance
        assert_eq!(default_block_response_deadline(), std::time::Duration::from_secs(136));
        assert_eq!(block_response_deadline(1 << 20), std::time::Duration::from_secs(16 + 8));
    }

    #[test]
    fn never_requested_slot_still_expires_after_16s() {
        let deadline = default_block_response_deadline();
        let t0 = std::time::Instant::now();
        let ms = std::time::Duration::from_millis;
        let mut dl = PeerPowBlockDownload { last_modified: t0, ..Default::default() };
        assert!(!block_download_expired(&mut dl, t0 + ms(8000), deadline));
        assert!(!block_download_expired(&mut dl, t0 + ms(8001), deadline), "first quiet period is a strike");
        assert_eq!(dl.timeout_strikes, 1);
        assert!(!block_download_expired(&mut dl, t0 + ms(16001), deadline));
        assert!(block_download_expired(&mut dl, t0 + ms(16002), deadline));
        assert!(dl.first_requested.is_none());
    }

    #[test]
    fn requested_slot_lives_until_its_original_deadline_and_nothing_renews_it() {
        let deadline = default_block_response_deadline();
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let mut dl = PeerPowBlockDownload { last_modified: t0, ..Default::default() };
        assert!(block_request_due(&mut dl, t0, deadline));
        assert_eq!(dl.first_requested, Some(t0));
        // well past the old 8s + strike, with no fragment at all
        for at in [s(9), s(17), s(40), s(100)] {
            assert!(!block_download_expired(&mut dl, t0 + at, deadline), "{at:?}");
        }
        // retries, a partial fragment and a refreshed quiet timer leave the anchor alone
        assert!(block_request_due(&mut dl, t0 + s(101), deadline));
        note_block_fragment(&mut dl, t0 + s(120));
        dl.reassembly.insert(0, &[1, 2, 3], false);
        assert!(block_request_due(&mut dl, t0 + s(125), deadline));
        assert_eq!(dl.first_requested, Some(t0));
        // exact boundary: alive at the deadline, gone just after it
        assert!(!block_download_expired(&mut dl, t0 + deadline, deadline));
        assert!(block_download_expired(&mut dl, t0 + deadline + std::time::Duration::from_nanos(1), deadline));
        // and no request goes out past it
        assert!(!block_request_due(&mut dl, t0 + deadline + s(5), deadline));
        // a refilled slot (new generation) starts unanchored
        let mut downloads = BlockDownloads::default();
        let hh = HeightAndHashOr0 { height: Height(1), hash_or_0: Hash([1; 32]) };
        let i = downloads.insert(hh).unwrap();
        downloads.slots[i] = dl;
        downloads.remove(i);
        assert_eq!(downloads.insert(hh), Some(i));
        assert_eq!(downloads.slots[i].first_requested, None);
    }

    #[test]
    fn missing_peer_slot_expires_on_time_after_a_bounded_number_of_requests() {
        // Production cadence on a virtual clock: dl-init (expiry) every 500ms, requests every
        // 300ms; simulated on a 100ms grid. The peer never answers anything.
        let deadline = default_block_response_deadline();
        let t0 = std::time::Instant::now();
        let mut dl = PeerPowBlockDownload { last_modified: t0, ..Default::default() };
        let (mut requests, mut request_times, mut expired_at) = (0, Vec::new(), None);
        for tick in 0..2000u64 {
            let ms = tick * 100;
            let now = t0 + std::time::Duration::from_millis(ms);
            if ms % 500 == 0 && block_download_expired(&mut dl, now, deadline) {
                expired_at = Some(ms);
                break;
            }
            if ms % 300 == 0 && block_request_due(&mut dl, now, deadline) {
                requests += 1;
                request_times.push(ms);
            }
        }
        assert_eq!(expired_at, Some(136_500), "first dl-init pass after the deadline");
        assert!(requests <= 36, "{requests} requests: {request_times:?}");
        assert!(requests >= 30, "{requests} requests: {request_times:?}");
        assert!(request_times.windows(2).all(|w| w[1] - w[0] >= 1000));
        assert!(*request_times.last().unwrap() <= 136_000);
    }

    #[test]
    fn queued_block_responses_skip_duplicates_until_the_bulk_backlog_drains() {
        let mut q = QueuedBlockResponses::default();
        let (a, b) = (Hash([1; 32]), Hash([2; 32]));
        assert_eq!(admit_block_response(&q, a, 0, Some(10_000), 0, 2_000), ResponseAdmission::Admit);
        q.record(a, 0);
        // retries of the queued response, any budget: skipped
        assert_eq!(admit_block_response(&q, a, 0, Some(u64::MAX), 0, 1), ResponseAdmission::Duplicate);
        assert_eq!(admit_block_response(&q, a, 0, None, 0, 1), ResponseAdmission::Duplicate);
        // a second, different block or suffix is not a duplicate
        assert_eq!(admit_block_response(&q, b, 0, Some(10_000), 2_000, 2_000), ResponseAdmission::Admit);
        assert_eq!(admit_block_response(&q, a, 100, Some(10_000), 2_000, 2_000), ResponseAdmission::Admit);
        // same-tick reservation counts against the budget
        assert_eq!(admit_block_response(&q, b, 0, Some(10_000), 8_001, 2_000), ResponseAdmission::NoBudget);
        assert_eq!(admit_block_response(&q, b, 0, Some(10_000), 8_000, 2_000), ResponseAdmission::Admit);
        // synthetic peers have no STP budget
        assert_eq!(admit_block_response(&q, b, 0, None, u64::MAX, u64::MAX), ResponseAdmission::Admit);
        // not drained: kept; drained: forgotten, so a lost response can be retried
        q.forget_if_drained(Some(1));
        assert_eq!(admit_block_response(&q, a, 0, Some(10_000), 0, 2_000), ResponseAdmission::Duplicate);
        q.forget_if_drained(Some(0));
        assert_eq!(admit_block_response(&q, a, 0, Some(10_000), 0, 2_000), ResponseAdmission::Admit);
        // the record is capped; full means wait for the drain, never evict
        for i in 0..MAX_QUEUED_BLOCK_RESPONSES_PER_PEER as u32 {
            q.record(a, i);
        }
        assert_eq!(admit_block_response(&q, b, 0, None, 0, 1), ResponseAdmission::RecordFull);
        assert_eq!(admit_block_response(&q, a, 3, None, 0, 1), ResponseAdmission::Duplicate);
        // a synthetic peer (no backlog) is drained every tick, never stuck
        q.forget_if_drained(None);
        assert_eq!(admit_block_response(&q, b, 0, None, 0, 1), ResponseAdmission::Admit);
        assert!(q.queued.is_empty());
    }

    /// Two real STP pumps on loopback. The responder's Bulk flow is rate-capped and already
    /// holds 24 other block responses for us (stale or probe-like: we have no slot for them),
    /// so our block, one whole STP message, lands only after the old 8s + strike
    /// timeout (16s) with no fragment before it. The requester runs the production slot,
    /// expiry, request and fragment helpers; the responder the production duplicate guard and
    /// Bulk budget. The block must complete into the SAME slot with its original anchor, with
    /// no second copy queued while the first is untransmitted, while Control pings stay fast.
    #[test]
    fn slow_whole_block_completes_in_its_original_slot() {
        use tenderlink::transport::{NetworkThreadHandle, TransportLimits};
        use std::time::{Duration, Instant};
        fn free_port() -> u16 {
            std::net::UdpSocket::bind("[::1]:0").unwrap().local_addr().unwrap().port()
        }
        fn node(max_pps: Option<u64>) -> (NetworkThreadHandle, STPAddress) {
            let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
            let port = free_port();
            let address = STPAddress::from(std::net::Ipv6Addr::LOCALHOST, port, &key);
            let h = NetworkThreadHandle::new(vec![key], port, max_pps, (1_000_000, 512 * 1024, 32 << 20), TransportLimits::default());
            (h, address)
        }
        fn pseudo_random(len: usize, mut x: u64) -> Vec<u8> {
            (0..len).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect()
        }
        const PING: u8 = 0xF0;
        const PONG: u8 = 0xF1;
        // 25 blocks of BLOCK_RESPONSE_MAX_PAYLOAD would overflow the responder's outbox and take
        // minutes at this rate.
        const BLOCK_LEN: usize = BUDGETED_BLOCK_BYTES;
        const AHEAD: usize = 24;
        // Measured on loopback: STP moves ~5 KB of payload per unit of `max_pps`, so 20 gives
        // ~100 KB/s and the 25 responses take ~20-30s.
        let pps = 20;

        let (mut req, req_addr) = node(None);
        let (mut resp, resp_addr) = node(Some(pps));
        let deadline = block_response_deadline(resp.limits().peer_outbox_bytes as u64);

        let mut push = NetworkThreadPush { initiate_connections: vec![resp_addr.clone()], ..Default::default() };
        let connect_by = Instant::now() + Duration::from_secs(10);
        let (to_resp, to_req) = loop {
            let pr = req.service(std::mem::take(&mut push));
            let ps = resp.service(NetworkThreadPush::default());
            if let (Some(a), Some(b)) = (pr.current_connections.first(), ps.current_connections.first()) {
                break (a.0.connection_key(), b.0.connection_key());
            }
            assert!(Instant::now() < connect_by, "connect timed out");
            std::thread::sleep(Duration::from_millis(5));
        };

        let block = pseudo_random(BLOCK_LEN, 0x9E37_79B9_7F4A_7C15);
        let hash = Hash([0x5A; 32]);
        let hh = HeightAndHashOr0 { height: Height(1234), hash_or_0: hash };
        let one_copy = (BLOCK_LEN + BLOCK_RESPONSE_MAX_MESSAGE - BLOCK_RESPONSE_MAX_PAYLOAD) as u64;

        // the responder's Bulk backlog to us, queued through the same guard and budget
        let mut queued = QueuedBlockResponses::default();
        let mut push_resp = NetworkThreadPush::default();
        let mut reserved = 0u64;
        for i in 0..AHEAD {
            let other = Hash([i as u8; 32]);
            assert_eq!(admit_block_response(&queued, other, 0, Some(resp.send_budget(to_req, Channel::Bulk)), reserved, one_copy), ResponseAdmission::Admit);
            reserved += one_copy;
            queued.record(other, 0);
            push_resp.send_bulk.extend(block_chunk_packets(&pseudo_random(BLOCK_LEN, i as u64 + 1), 1000 + i as u32, other, 0).into_iter().map(|p| (to_req, p)));
        }
        resp.service(push_resp);
        assert_eq!(resp.send_backlog_bytes(to_req, Channel::Bulk), Some(AHEAD as u64 * one_copy));

        let mut downloads = BlockDownloads::default();
        let slot = downloads.insert(hh).unwrap();
        // the old rule, for the counterexample: same slot, never anchored
        let mut old_rule = PeerPowBlockDownload { last_modified: Instant::now(), ..Default::default() };
        let mut old_rule_cancelled_at = None;

        let (mut admitted, mut duplicates, mut requests, mut stale_chunks) = (0u32, 0u32, 0u32, 0u32);
        let mut pings: HashMap<u32, Instant> = HashMap::new();
        let (mut ping_seq, mut max_rtt, mut pongs) = (0u32, Duration::ZERO, 0u32);
        let (mut next_request, mut next_init, mut next_ping) = (Instant::now(), Instant::now(), Instant::now());
        let mut req_inbox: Vec<Vec<u8>> = Vec::new();
        let mut first_requested = None;
        let mut ours_queued_since: Option<Instant> = None;
        let mut completed = None;
        let started = Instant::now();

        while completed.is_none() {
            let now = Instant::now();
            assert!(now < started + Duration::from_secs(90), "transfer did not complete");
            let mut push_req = NetworkThreadPush::default();
            if now >= next_init {
                next_init = now + Duration::from_millis(500);
                assert!(downloads.slot_is_used(slot));
                assert!(!block_download_expired(&mut downloads.slots[slot], now, deadline), "slot expired after {:?}", now - started);
                if old_rule_cancelled_at.is_none() && block_download_expired(&mut old_rule, now, deadline) {
                    old_rule_cancelled_at = Some(now - started);
                }
            }
            if now >= next_request {
                next_request = now + Duration::from_millis(300);
                if block_request_due(&mut downloads.slots[slot], now, deadline) {
                    requests += 1;
                    push_req.send_unreliable.push((to_resp, block_request_packet(downloads.slots[slot].height_hash, true, 0)));
                }
                first_requested = first_requested.or(downloads.slots[slot].first_requested);
                assert_eq!(downloads.slots[slot].first_requested, first_requested, "anchor moved");
            }
            if now >= next_ping {
                next_ping = now + Duration::from_millis(500);
                pings.insert(ping_seq, now);
                let mut p = vec![PING];
                p.extend_from_slice(&ping_seq.to_le_bytes());
                push_req.send_unreliable.push((to_resp, p));
                ping_seq += 1;
            }
            push_req.wanted_connections = vec![(resp_addr.clone(), [0; 64])];
            let pr = req.service(push_req);
            assert!(req.is_connected(to_resp));
            for (_, msg) in pr.received_unreliable_messages {
                match msg[0] {
                    PONG => {
                        let seq = u32::from_le_bytes(msg[1..5].try_into().unwrap());
                        max_rtt = max_rtt.max(pings.remove(&seq).unwrap().elapsed());
                        pongs += 1;
                    }
                    PACKET_TYPE_BLOCK_CHUNK => {
                        let (hdr, payload) = parse_chunk(&msg);
                        // like production: a response with no slot is discarded
                        let Some(dl_i) = downloads.position(hdr.height_hash) else {
                            assert_ne!(hdr.height_hash, hh);
                            stale_chunks += 1;
                            continue;
                        };
                        assert_eq!(dl_i, slot, "the response must find its original slot");
                        let is_fin = hdr.offset as usize + payload.len() == hdr.size as usize;
                        let dl = &mut downloads.slots[slot];
                        let (ok, complete) = dl.reassembly.insert(hdr.offset as usize, payload, is_fin);
                        assert!(ok && complete, "a block is one whole message");
                        note_block_fragment(dl, Instant::now());
                        let first = dl.first_requested.unwrap();
                        completed = Some((first.elapsed(), downloads.remove(slot).reassembly.buf));
                    }
                    other => panic!("unexpected packet {other}"),
                }
            }

            // responder tick: the forget point first, then answer what arrived last tick
            let backlog = resp.send_backlog_bytes(to_req, Channel::Bulk).unwrap_or(0);
            queued.forget_if_drained(Some(backlog));
            let mut push_resp = NetworkThreadPush::default();
            let mut reserved = 0u64;
            for msg in req_inbox.drain(..) {
                if msg[0] == PING {
                    push_resp.send_unreliable.push((to_req, [&[PONG][..], &msg[1..]].concat()));
                    continue;
                }
                let (height, hash, offset) = parse_block_request(&msg).unwrap();
                let needed = (BLOCK_LEN - offset as usize + BLOCK_RESPONSE_MAX_MESSAGE - BLOCK_RESPONSE_MAX_PAYLOAD) as u64;
                match admit_block_response(&queued, hash, offset, Some(resp.send_budget(to_req, Channel::Bulk)), reserved, needed) {
                    ResponseAdmission::Admit => {
                        // a second copy only once the first has left the responder entirely
                        assert!(ours_queued_since.is_none() || backlog == 0, "second copy queued behind an untransmitted first");
                        ours_queued_since = Some(Instant::now());
                        admitted += 1;
                        reserved += needed;
                        queued.record(hash, offset);
                        for packet in block_chunk_packets(&block, height, hash, offset as usize) {
                            push_resp.send_bulk.push((to_req, packet));
                        }
                    }
                    ResponseAdmission::Duplicate => duplicates += 1,
                    other => panic!("unexpected admission {other:?}"),
                }
            }
            push_resp.wanted_connections = vec![(req_addr.clone(), [0; 64])];
            let ps = resp.service(push_resp);
            req_inbox.extend(ps.received_unreliable_messages.into_iter().map(|(_, m)| m));
            let backlog = resp.send_backlog_bytes(to_req, Channel::Bulk).unwrap_or(0);
            assert!(backlog <= (AHEAD as u64 + 1) * one_copy, "Bulk backlog {backlog}: more than one copy of ours");
            std::thread::sleep(Duration::from_millis(10));
        }

        let (since_first_request, buf) = completed.unwrap();
        assert!(buf == block, "payload corrupted");
        assert!(since_first_request > 2 * DOWNLOAD_UNMODIFIED_TIMEOUT_DUR, "transfer too fast to test anything: {since_first_request:?}");
        assert!(since_first_request < deadline);
        assert!(old_rule_cancelled_at.is_some(), "the old 8s + strike rule would have cancelled this slot");
        assert_eq!(stale_chunks, AHEAD as u32, "every stale response arrived first and was discarded");
        // A retry landing after our copy left the responder but before the requester decoded
        // it may legitimately be answered again; the assertion above rules out a copy queued
        // behind an untransmitted one.
        assert!((1..=2).contains(&admitted), "{admitted} copies admitted");
        assert!(duplicates >= 3 && requests >= 4, "retries happened and were deduplicated: {requests} requests, {duplicates} duplicates");
        assert!(pongs >= 20, "{pongs} pongs");
        assert!(max_rtt < Duration::from_secs(1), "Control ping took {max_rtt:?} behind the Bulk backlog");
        eprintln!("slow block: {since_first_request:?}, {admitted} copies, {requests} requests, {duplicates} duplicates, max ping rtt {max_rtt:?}, pps {pps}, old rule cancelled at {old_rule_cancelled_at:?}");
    }

    #[test]
    fn cpu_verification_shutdown_does_not_wait_for_worker() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
        let (release_sender, release_receiver) = std::sync::mpsc::channel();
        let (finished_sender, finished_receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            ready_sender.send(()).unwrap();
            release_receiver.recv().unwrap();
            let _ = sender.send(42);
            finished_sender.send(()).unwrap();
        });
        ready_receiver.recv_timeout(std::time::Duration::from_secs(1)).unwrap();
        let checks = std::cell::Cell::new(0);
        let start = std::time::Instant::now();
        let result = await_cpu_verification(receiver, worker, || {
            checks.set(checks.get() + 1);
            checks.get() >= 2
        });
        assert_eq!(result, None, "cancelled result must not reach the commit path");
        assert!(start.elapsed() < std::time::Duration::from_millis(250));
        assert!(matches!(finished_receiver.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
        // Release and observe completion so this test leaves no background worker.
        release_sender.send(()).unwrap();
        finished_receiver.recv_timeout(std::time::Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn cpu_verification_success_joins_worker() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_finished = finished.clone();
        let worker = std::thread::spawn(move || {
            sender.send(42).unwrap();
            worker_finished.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        assert_eq!(await_cpu_verification(receiver, worker, || false), Some(42));
        assert!(finished.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    #[should_panic(expected = "synthetic verification panic")]
    fn cpu_verification_panic_is_propagated() {
        let (sender, receiver) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            let _sender = sender;
            panic!("synthetic verification panic");
        });
        let _ = await_cpu_verification(receiver, worker, || false);
    }

    #[test]
    fn create_packet_from_block_hashes() {
        let blocks = [
            ShadowBlock { parent_hash: Hash([0x01;32]), this_hash: Hash([0x02;32]), this_height: 2 },
            ShadowBlock { parent_hash: Hash([0x02;32]), this_hash: Hash([0x03;32]), this_height: 3 },
            ShadowBlock { parent_hash: Hash([0x03;32]), this_hash: Hash([0x04;32]), this_height: 4 },
            ShadowBlock { parent_hash: Hash([0x04;32]), this_hash: Hash([0x05;32]), this_height: 5 },
            ShadowBlock { parent_hash: Hash([0x05;32]), this_hash: Hash([0x06;32]), this_height: 6 },
            ShadowBlock { parent_hash: Hash([0x06;32]), this_hash: Hash([0x07;32]), this_height: 7 },
            ShadowBlock { parent_hash: Hash([0x07;32]), this_hash: Hash([0x08;32]), this_height: 8 },
            ShadowBlock { parent_hash: Hash([0x08;32]), this_hash: Hash([0x09;32]), this_height: 9 },
            ShadowBlock { parent_hash: Hash([0x09;32]), this_hash: Hash([0x0a;32]), this_height:10 },

            // fork off 05
            ShadowBlock { parent_hash: Hash([0x05;32]), this_hash: Hash([0x16;32]), this_height: 6 },
            ShadowBlock { parent_hash: Hash([0x16;32]), this_hash: Hash([0x17;32]), this_height: 7 },
            ShadowBlock { parent_hash: Hash([0x17;32]), this_hash: Hash([0x18;32]), this_height: 8 },
            ShadowBlock { parent_hash: Hash([0x18;32]), this_hash: Hash([0x19;32]), this_height: 9 },
            ShadowBlock { parent_hash: Hash([0x19;32]), this_hash: Hash([0x1a;32]), this_height:10 },
            ShadowBlock { parent_hash: Hash([0x1a;32]), this_hash: Hash([0x1b;32]), this_height:11 },
        ];

        // {
        //     let blocks2 = [
        //         ShadowBlock { parent_hash: Hash([0x01;32]), this_hash: Hash([0x02;32]), this_height: 2 },
        //         ShadowBlock { parent_hash: Hash([0x02;32]), this_hash: Hash([0x03;32]), this_height: 3 },
        //         ShadowBlock { parent_hash: Hash([0x03;32]), this_hash: Hash([0x04;32]), this_height: 4 },
        //         ShadowBlock { parent_hash: Hash([0x04;32]), this_hash: Hash([0x05;32]), this_height: 5 },
        //         ShadowBlock { parent_hash: Hash([0x05;32]), this_hash: Hash([0x16;32]), this_height: 6 },
        //         ShadowBlock { parent_hash: Hash([0x16;32]), this_hash: Hash([0x17;32]), this_height: 7 },
        //         ShadowBlock { parent_hash: Hash([0x17;32]), this_hash: Hash([0x18;32]), this_height: 8 },
        //         ShadowBlock { parent_hash: Hash([0x18;32]), this_hash: Hash([0x19;32]), this_height: 9 },
        //         ShadowBlock { parent_hash: Hash([0x19;32]), this_hash: Hash([0x1a;32]), this_height:10 },
        //         ShadowBlock { parent_hash: Hash([0x1a;32]), this_hash: Hash([0x1b;32]), this_height:11 },
        //     ];

        //     print_shadow_block_intersection(&blocks[0..8], &blocks2[2..9], 1);
        //     eprintln!("");
        // }

        let _buf = [0u8; PACKET_STATUS_MAX_SIZE];

        let mut chains = NearTipChains { finalized_height: 0, chains: Vec::new() };

        // (a, b), (b, c,), (c, d), (d, e), ..., (c, i), (i, j), ...
        // a b c d e f g h
        //     \ i j k l m n
        chains.push_blocks(&blocks);

        let mut chains2 = NearTipChains { finalized_height: 0, chains: Vec::new() };
        // (a, b), (b, c,), (c, d), (d, e), ..., (c, i), (i, j), ...
        // a b c d e f g h
        //     \ i j k l m n
        for block in &blocks {
            chains2.push_blocks(&[*block]);
        }
        let _tip_height = 11;

        debug_assert_eq!(chains, chains2, "building incrementally should be functionally equivalent to batch-built");
        debug_assert_eq!(chains.tip_height(), Some(11));
        print_shadow_block_slice(blocks[0].this_height, &blocks, 1);
        eprintln!("");

        chains.roundtrip_to_branches(PACKET_STATUS_MAX_SIZE, 1);

//         println!("{}", hex::encode(buf));
    }
}
