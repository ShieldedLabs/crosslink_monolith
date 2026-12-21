//! `fin`, the node-local finalized marker, and the rule that moves it.
//!
//! `fin` is not a function of the chain: it is memory of what this node has already called
//! final, and the fork-choice floor that memory imposes (Rules L1 and F2 of the Trailing Finality ZIP). It advances
//! from the roster block at activation (L3) to later candidates on the best chain (L1).
//!
//! The in-memory copy here is a cache of the database row, so readers do not touch rocksdb; the
//! row is what survives a restart. Both are written by [`advance`], which runs on the sync
//! thread that owns the block writer, so there is exactly one writer.

use std::sync::RwLock;

use network_trace::citation::{self, Lookup};
use network_trace::fin::{observe, Event};
use network_trace::wallet;
use zcash_primitives::bft::{BftHeight, FatPointerToTFC};
use zebra_chain::block::{Hash, Height};

use crate::service::finalized_state::ZebraDb;
use crate::service::non_finalized_state::{Chain, NonFinalizedState};

static FIN: RwLock<Option<(Height, Hash)>> = RwLock::new(None);

/// Published beside the chain-tip channels, and read through the state service rather than
/// imported. A watch rather than a broadcast: `fin` is monotone, so a
/// subscriber that fell behind wants the latest value and nothing else.
static FIN_CHANGE: std::sync::LazyLock<tokio::sync::watch::Sender<Option<(Height, Hash)>>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::channel(None).0);

/// The block this node has finalized, or `None` before it has finalized any.
pub fn fin() -> Option<(Height, Hash)> {
    *FIN.read().unwrap()
}

/// A subscription to every advance of `fin`.
pub fn fin_change_rx() -> tokio::sync::watch::Receiver<Option<(Height, Hash)>> {
    FIN_CHANGE.subscribe()
}

/// Load the stored `fin` into the cache at startup.
pub(crate) fn load(db: &ZebraDb) {
    let stored = db.crosslink_fin();
    observe(Event::Load, || stored.map(|(h, id)| (h.0, id)));
    if let Some((height, hash)) = stored {
        publish(height, hash);
        tracing::info!("crosslink fin: restored at height {} ({})", height.0, hash);
    }
}

/// Record that `fin` has moved to `hash` at `height`.
///
/// The caller has established that the block is committed and is either the initial
/// marker (L3) or a descendant of the old one (L1). A regression is a programmer error rather
/// than a recoverable condition, so it aborts instead of being silently ignored -- a `fin` that
/// moved back would let the node abandon a block it had already called final.
pub(crate) fn advance(db: &ZebraDb, height: Height, hash: Hash) -> Result<(), rocksdb::Error> {
    let previous = *FIN.read().unwrap();
    if let Some((previous_height, _)) = previous {
        assert!(
            height >= previous_height,
            "fin regressed from {} to {}",
            previous_height.0,
            height.0,
        );
    }

    db.write_crosslink_fin(height, hash)?;
    publish(height, hash);
    Ok(())
}

/// L2 covers both reader interfaces, including the first publication after restart.
fn publish(height: Height, hash: Hash) {
    *FIN.write().unwrap() = Some((height, hash));
    observe(Event::Cache, || fin().map(|(h, id)| (h.0, id)));
    FIN_CHANGE.send_replace(Some((height, hash)));
    observe(Event::Notify, || FIN_CHANGE.borrow().map(|(h, id)| (h.0, id)));
}

/// The finality status of the bc-block `hash` (the block status view of Rule WL1 of the Trailing
/// Finality ZIP).
///
/// The three states are at or below `fin` on the best chain, on the best chain above
/// it, or not on the best chain at all -- which is also the answer for a block this node has
/// never seen.
///
/// @Todo: The block status view of Rule WL1 carries a confirmation count with the middle state. The count is not carried
/// here because it would change `TFLBlockFinality`, and with it the test format stage 3 set.
/// Classify a block using a marker sampled with the selected-chain snapshot.
pub(crate) fn block_finality_with_marker(
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    hash: Hash,
    marker: Option<(Height, Hash)>,
) -> crate::crosslink::TFLBlockFinality {
    use crate::crosslink::TFLBlockFinality::*;

    let height = non_finalized_state
        .best_chain()
        .and_then(|chain| chain.height_by_hash(hash))
        .or_else(|| db.height(hash));

    // A missing block needs no marker lookup unless we are tracing the query.
    if height.is_none() && !network_trace::status::enabled() && !wallet::enabled() {
        return CantBeFinalized;
    }
    let answer = height.map_or(CantBeFinalized, |h| classify(h, marker));
    network_trace::status::observe(hash, marker.map(|(_, id)| id), &answer);
    wallet::record(|| {
        let tip = crate::service::read::best_tip(non_finalized_state, db);
        let best = wallet::point(tip.map(|(h, id)| (h.0, id)));
        let fin = wallet::point(marker.map(|(h, id)| (h.0, id)));
        let found = height.map_or_else(|| "-".into(), |h| h.0.to_string());
        format!("Block {hash} {best} {fin} {found} {answer:?}")
    });
    answer
}

/// A marker must be on the selected chain used for the answer.
pub(crate) fn marker_on_best(
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    marker: Option<(Height, Hash)>,
) -> bool {
    marker.is_none_or(|(height, hash)| {
        non_finalized_state
            .best_chain()
            .and_then(|chain| chain.hash_by_height(height))
            .or_else(|| db.hash(height)) == Some(hash)
    })
}

/// Sample the marker around a selected-chain snapshot. The writer can publish
/// the marker before publishing its new chain, so also check chain membership.
pub(crate) fn sample_status_view<S>(
    mut marker: impl FnMut() -> Option<(Height, Hash)>,
    mut selected: impl FnMut() -> S,
    mut contains: impl FnMut(&S, Option<(Height, Hash)>) -> bool,
) -> Option<(S, Option<(Height, Hash)>)> {
    let start = std::time::Instant::now();
    loop {
        let before = marker();
        let chain = selected();
        if before == marker() && contains(&chain, before) {
            return Some((chain, before));
        }
        if start.elapsed() > std::time::Duration::from_secs(2) {
            return None;
        }
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod status_view_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn retries_when_the_marker_changes_or_the_chain_lags() {
        let old = Some((Height(1), Hash([1; 32])));
        let new = Some((Height(2), Hash([2; 32])));
        let calls = Cell::new(0);
        let view = sample_status_view(
            || {
                let n = calls.get();
                calls.set(n + 1);
                if n == 0 { old } else { new }
            },
            || if calls.get() <= 3 { "old chain" } else { "new chain" },
            |chain, marker| chain == &"new chain" && marker == new,
        );
        assert_eq!(view, Some(("new chain", new)));
        assert!(calls.get() >= 6);
    }
}

/// Classify against the marker captured with this transaction's selected chain.
pub(crate) fn mined_finality(
    hash: zebra_chain::transaction::Hash,
    tx: &crate::MinedTx,
    marker: Option<(Height, Hash)>,
) -> crate::crosslink::TFLBlockFinality {
    let answer = classify(tx.height, marker);
    wallet::record(|| {
        let fin = wallet::point(marker.map(|(h, id)| (h.0, id)));
        format!("Tx {hash} {} {fin} {} {} {answer:?}", tx.best_chain_tip_hash, tx.height.0, tx.confirmations)
    });
    answer
}

fn classify(height: Height, marker: Option<(Height, Hash)>) -> crate::crosslink::TFLBlockFinality {
    use crate::crosslink::TFLBlockFinality::*;

    match marker {
        Some((fin_height, _)) if height <= fin_height => Finalized,
        _ => NotYetFinalized,
    }
}

/// `candidate(H) = lca(snapshot(LF(H)), prune_σ(H))` for the best chain `H` (Local finality in the Trailing Finality ZIP).
///
/// `None` while the best chain is empty, and otherwise as [`chain_candidate`].
pub fn candidate(
    chain: &crate::new_network::bft::BftChain,
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    sigma: u64,
) -> Option<(Height, Hash)> {
    let best_chain = non_finalized_state.best_chain()?;
    best_chain.tip_block()?;
    chain_candidate(chain, Some(best_chain), db, sigma, Lookup::Finality)
}

/// A trace identity includes the vote template, ordered signers and signatures.
/// The same TFC may have distinct certificates. Only an explicit null is "-".
pub(crate) fn pointer_id(pointer: &FatPointerToTFC) -> String {
    if *pointer == FatPointerToTFC::null() {
        return "-".to_owned();
    }
    let vote = pointer.get_vote_template();
    let digest = zebra_chain::block::fat_pointer_commitment(pointer);
    format!("{}:{}:{}:{}", pointer.points_at_block_hash(), vote.height.0, vote.round, hex::encode(digest))
}

/// The pointer as seen independently of its leaf encoding. Replay joins the
/// fingerprint sequence to the voted roster, then constructs the bitmap itself.
pub(crate) fn trace_certificate(pointer: &FatPointerToTFC) -> String {
    use zebra_chain::block::{fat_pointer_signatures_digest, fat_pointer_signers_digest};
    if *pointer == FatPointerToTFC::null() {
        return "- - - -".to_owned();
    }
    let keys: Vec<_> = pointer.signatures.iter().map(|sig| sig.pub_key).collect();
    let signers = if keys.is_empty() {
        "-".to_owned()
    } else {
        keys.iter().map(|key| blake3::hash(&key.0).to_hex().to_string()).collect::<Vec<_>>().join(",")
    };
    format!("{} {} {} {signers}", pointer_id(pointer), hex::encode(fat_pointer_signers_digest(&keys)),
            hex::encode(fat_pointer_signatures_digest(pointer)))
}

/// The frontier actually used. Pre-activation and an empty active tree differ.
pub(crate) fn trace_history(tree: Option<&zebra_chain::block::fat_pointer_history::History>) -> String {
    let Some(tree) = tree else { return "- - -".to_owned() };
    let leaf = tree.last().map_or_else(|| "-".to_owned(), |leaf| hex::encode(leaf.bytes()));
    format!("{} {leaf} {}", tree.count(), hex::encode(tree.root()))
}

/// `candidate(H) = lca(snapshot(LF(H)), prune_σ(H))` for `H` the tip of `chain`, or the finalized
/// tip when `chain` holds no blocks or is `None` (Local finality in the Trailing Finality ZIP).
///
/// Both arguments are ancestors of `H` -- Last Final Snapshot puts the snapshot on `H`'s own
/// chain, and `prune_σ(H)` is `H` walked back -- so their lca is whichever of the two is lower,
/// and no ancestry walk is needed. The clamp is what keeps a subverted `Π_bft` from finalizing a
/// block this node has buried only a block or two deep (the properties that follow Rule L4 of the Trailing Finality ZIP).
///
/// A function of `H` and its ancestry alone, unlike `fin`, so a consensus rule may read it: a
/// node that accepted `H` resolved `H`'s bft pointer against its store of decided bft-blocks, and
/// the database keeps every decided block memory has let go of.
///
/// `None` while the tip carries no bft pointer, while the bft-block it names has not reached
/// this node, or while the snapshot it finalizes is not a block this node holds.
pub(crate) fn chain_candidate(
    bft: &crate::new_network::bft::BftChain,
    chain: Option<&Chain>,
    db: &ZebraDb,
    sigma: u64,
    lookup: Lookup,
) -> Option<(Height, Hash)> {
    let stored;
    let (tip_height, tip_hash, prefix) = match chain.and_then(Chain::tip_block) {
        Some(tip) => (tip.height, tip.hash, Some((&*tip.block.header, &tip.block.fat_pointer_to_tfc))),
        None => {
            let (height, hash) = db.tip()?;
            stored = db.block_prefix(hash.into());
            (height, hash, stored.as_ref().map(|(h, p)| (&**h, p)))
        }
    };

    let pointer = prefix.map(|(_, p)| p);
    let snapshot = pointer.and_then(|p| cited_snapshot(bft, db, p));
    let candidate = snapshot.and_then(|snapshot_hash| {
        let snapshot_height = chain
            .and_then(|chain| chain.height_by_hash(snapshot_hash))
            .or_else(|| db.height(snapshot_hash))?;
        let sigma_height = Height(tip_height.0.saturating_sub(sigma as u32));
        if snapshot_height <= sigma_height {
            Some((snapshot_height, snapshot_hash))
        } else {
            let hash = chain
                .and_then(|chain| chain.hash_by_height(sigma_height))
                .or_else(|| db.hash(sigma_height))?;
            Some((sigma_height, hash))
        }
    });
    citation::record(|| {
        let owner = prefix.map_or_else(|| "?".into(), |(h, _)| h.hash().to_string());
        let cited = pointer.map_or_else(|| "?".into(), pointer_id);
        let absent = if cited == "-" { "-" } else { "?" };
        let raw = snapshot.map_or_else(|| absent.into(), |hash| hash.to_string());
        let result = candidate.map_or_else(|| absent.into(), |(h, id)| format!("{}:{id}", h.0));
        format!("{lookup:?} {} {tip_hash} {owner} {cited} {raw} {sigma} {result}", tip_height.0)
    });
    candidate
}

/// Resolve the raw TFC snapshot before applying confirmation depth or the local marker.
pub(crate) fn cited_snapshot(
    bft: &crate::new_network::bft::BftChain,
    db: &ZebraDb,
    fat_pointer: &FatPointerToTFC,
) -> Option<Hash> {
    if *fat_pointer == FatPointerToTFC::null() {
        return None;
    }
    let tfc_hash = fat_pointer.points_at_block_hash();
    let tfc = match bft.hash_to_height.get(&tfc_hash) {
        Some(&bft_height) => crate::new_network::bft::decided_block(bft, bft_height.index())?,
        // The bft-chain is empty until the sync runner restores it, after the state has replayed
        // its non-finalized backup through block validation. The pointer names the height, and
        // the database holds every decided block.
        None => {
            let decision = db.bft_decision(BftHeight::try_from(fat_pointer.get_vote_template().height).ok()?)?;
            if decision.block.blake3_hash() != tfc_hash {
                return None;
            }
            std::borrow::Cow::Owned(decision.block)
        }
    };
    if tfc.headers.is_empty() {
        return None;
    }
    Some(Hash(tfc.snapshot_block_hash().0))
}
