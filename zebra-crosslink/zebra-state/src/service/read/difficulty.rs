//! Get context and calculate difficulty for the next block.

use std::sync::Arc;

use chrono::{DateTime, Utc};

use zebra_chain::{
    block::{self, Hash, Height},
    history_tree::HistoryTree,
    parameters::{Network, NetworkUpgrade},
    serialization::{DateTime32, Duration32},
    work::difficulty::{CompactDifficulty, PartialCumulativeWork, Work},
};

use crate::{
    service::{
        block_iter::any_chain_ancestor_iter,
        check::{
            self, block_commitment_is_valid_for_chain_history,
            difficulty::{
                pow_adjustment_block_span, BLOCK_MAX_TIME_SINCE_MEDIAN, POW_MEDIAN_BLOCK_SPAN,
            },
            difficulty_threshold_and_time_are_valid, AdjustedDifficulty,
        },
        finalized_state::ZebraDb,
        read::{
            self, find::calculate_median_time_past, tree::history_tree,
            FINALIZED_STATE_QUERY_RETRIES,
        },
        NonFinalizedState,
    },
    BoxError, GetBlockTemplateChainInfo,
};

/// Returns the [`GetBlockTemplateChainInfo`] for the current best chain.
///
/// # Panics
///
/// - If we don't have enough blocks in the state.
pub fn get_block_template_chain_info(
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    network: &Network,
) -> Result<GetBlockTemplateChainInfo, BoxError> {
    let mut best_relevant_chain_and_history_tree_result =
        best_relevant_chain_and_history_tree(non_finalized_state, db, network);

    // Retry the finalized state query if it was interrupted by a finalizing block.
    //
    // TODO: refactor this into a generic retry(finalized_closure, process_and_check_closure) fn
    for _ in 0..FINALIZED_STATE_QUERY_RETRIES {
        if best_relevant_chain_and_history_tree_result.is_ok() {
            break;
        }

        best_relevant_chain_and_history_tree_result =
            best_relevant_chain_and_history_tree(non_finalized_state, db, network);
    }

    let (best_tip_height, best_tip_hash, best_relevant_chain, best_tip_history_tree) =
        best_relevant_chain_and_history_tree_result?;

    let chain_value_pools = {
        let (_, tip_hash, chain_value_pools) =
            read::find::tip_with_value_balance(non_finalized_state.best_chain(), db)?
                .ok_or("Zebra's state is empty, wait until it syncs to the chain tip")?;

        if tip_hash != best_tip_hash {
            return Err("Zebra is committing too many blocks to the state, \
                        wait until it syncs to the chain tip"
                .into());
        }

        chain_value_pools
    };

    difficulty_time_and_history_tree(
        best_relevant_chain,
        best_tip_height,
        best_tip_hash,
        network,
        best_tip_history_tree,
        chain_value_pools,
        DateTime32::now_dilated(),
    )
}

/// Accepts a `non_finalized_state`, [`ZebraDb`], `num_blocks`, and a block hash to start at.
///
/// Iterates over up to the last `num_blocks` blocks, summing up their total work.
/// Divides that total by the number of seconds between the timestamp of the
/// first block in the iteration and 1 block below the last block.
///
/// Returns the solution rate per second for the current best chain, or `None` if
/// the `start_hash` and at least 1 block below it are not found in the chain.
#[allow(unused)]
pub fn solution_rate(
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    num_blocks: usize,
    start_hash: Hash,
) -> Option<u128> {
    // Take 1 extra header for calculating the number of seconds between when mining on the first
    // block likely started. The work for the extra header is not added to `total_work`.
    //
    // Since we can't take more headers than are actually in the chain, this automatically limits
    // `num_blocks` to the chain length, like `zcashd` does.
    let mut header_iter =
        any_chain_ancestor_iter::<block::Header>(non_finalized_state, db, start_hash)
            .take(num_blocks.checked_add(1).unwrap_or(num_blocks))
            .peekable();

    let get_work = |header: &block::Header| {
        header
            .difficulty_threshold
            .to_work()
            .expect("work has already been validated")
    };

    // If there are no blocks in the range, we can't return a useful result.
    let last_header = header_iter.peek()?;

    // Initialize the cumulative variables.
    let mut min_time = last_header.time;
    let mut max_time = last_header.time;

    let mut last_work = Work::zero();
    let mut total_work = PartialCumulativeWork::zero();

    for header in header_iter {
        min_time = min_time.min(header.time);
        max_time = max_time.max(header.time);

        last_work = get_work(&header);
        total_work += last_work;
    }

    // We added an extra header so we could estimate when mining on the first block
    // in the window of `num_blocks` likely started. But we don't want to add the work
    // for that header.
    total_work -= last_work;

    let work_duration = (max_time - min_time).num_seconds();

    // Avoid division by zero errors and negative average work.
    // This also handles the case where there's only one block in the range.
    if work_duration <= 0 {
        return None;
    }

    Some(total_work.as_u128() / work_duration as u128)
}

/// Do a consistency check by checking the finalized tip before and after all other database
/// queries.
///
/// Returns the best chain tip, recent header difficulties and times in reverse height order,
/// and the tip history tree.
/// Returns an error if the tip obtained before and after is not the same.
///
/// # Panics
///
/// - If we don't have enough blocks in the state.
fn best_relevant_chain_and_history_tree(
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    network: &Network,
) -> Result<
    (
        Height,
        block::Hash,
        Vec<(CompactDifficulty, DateTime<Utc>)>,
        Arc<HistoryTree>,
    ),
    BoxError,
> {
    let state_tip_before_queries = read::best_tip(non_finalized_state, db).ok_or_else(|| {
        BoxError::from("Zebra's state is empty, wait until it syncs to the chain tip")
    })?;

    // The candidate block is the one after the tip, and ZIP 218 makes the span depend on its
    // height, so only fetch as many headers as that height actually needs.
    let candidate_height = state_tip_before_queries.0.next()?;
    let block_span = pow_adjustment_block_span(network, candidate_height);

    let best_relevant_chain = any_chain_ancestor_iter::<block::Header>(
        non_finalized_state,
        db,
        state_tip_before_queries.1,
    )
    .take(block_span)
    .map(|header| (header.difficulty_threshold, header.time))
    .collect::<Vec<_>>();

    if best_relevant_chain.is_empty() {
        return Err("missing genesis block, wait until it is committed".into());
    };

    let history_tree = history_tree(
        non_finalized_state.best_chain(),
        db,
        state_tip_before_queries.into(),
    )
    .expect("tip hash should exist in the chain");

    let state_tip_after_queries =
        read::best_tip(non_finalized_state, db).expect("already checked for an empty tip");

    if state_tip_before_queries != state_tip_after_queries {
        return Err("Zebra is committing too many blocks to the state, \
                    wait until it syncs to the chain tip"
            .into());
    }

    Ok((
        state_tip_before_queries.0,
        state_tip_before_queries.1,
        best_relevant_chain,
        history_tree,
    ))
}

/// Checks that `header` at `height` is a direct child of the best tip, and that its difficulty
/// threshold and time are valid in that context.
///
/// Returns the history tree of the best tip, which is the parent of the candidate block.
/// This does not check the header's proof of work.
pub fn check_best_tip_header(
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    network: &Network,
    header: &block::Header,
    height: Height,
) -> Result<Arc<HistoryTree>, BoxError> {
    let extends_tip = |tip_height: Height, tip_hash: block::Hash| {
        header.previous_block_hash == tip_hash && tip_height.next().ok() == Some(height)
    };

    // Reject a header that doesn't extend the best tip before loading the blocks for the
    // difficulty adjustment and the history tree. Peers send these headers, and most stale ones
    // stop here.
    if read::best_tip(non_finalized_state, db)
        .is_some_and(|(tip_height, tip_hash)| !extends_tip(tip_height, tip_hash))
    {
        return Err("header does not extend the committed best tip".into());
    }

    // The finalized tip can change between the two reads, so check the loaded tip as well.
    let (tip_height, tip_hash, relevant_data, history_tree) =
        best_relevant_chain_and_history_tree(non_finalized_state, db, network)?;

    if !extends_tip(tip_height, tip_hash) {
        return Err("header does not extend the committed best tip".into());
    }

    // The difficulty adjustment needs a representable time, and its work calculation needs a
    // valid threshold. Peers control both fields.
    if header.difficulty_threshold.to_work().is_none() || DateTime32::try_from(header.time).is_err()
    {
        return Err("header has an invalid difficulty threshold or time".into());
    }

    difficulty_threshold_and_time_are_valid(
        header.difficulty_threshold,
        AdjustedDifficulty::new_from_header_time(header.time, tip_height, network, relevant_data),
    )?;

    Ok(history_tree)
}

/// Checks that `block` is an NU5 or later direct child of the best tip, and that its header commits
/// to the best tip's chain history and to the block's own authorizing data.
///
/// This does not check the block's proof of work, Merkle root, or transactions.
pub fn check_best_tip_block_commitments(
    non_finalized_state: &NonFinalizedState,
    db: &ZebraDb,
    network: &Network,
    block: Arc<block::Block>,
) -> Result<(), BoxError> {
    let height = block
        .coinbase_height()
        .ok_or("block has no coinbase height")?;

    // Earlier blocks do not commit to their transactions' authorizing data.
    if NetworkUpgrade::current(network, height) < NetworkUpgrade::Nu5 {
        return Err("block is before the NU5 block commitments".into());
    }

    let history_tree =
        check_best_tip_header(non_finalized_state, db, network, &block.header, height)?;

    check::fat_pointer_is_null_where_unbindable(&block, network)?;
    // The header also commits to the certificate citation that follows it, so the check needs the
    // PoW certificate history up to this block.
    let parent_hash = block.header.previous_block_hash;
    let parent = non_finalized_state
        .chain_iter()
        .find_map(|chain| chain.block(parent_hash.into()));
    let pointer_history = check::pow_history(
        db,
        parent,
        parent_hash,
        &block.fat_pointer_to_tfc,
        check::PointerSource::Live(&crate::new_network::bft::bft_chain().read().unwrap()),
    )?;

    block_commitment_is_valid_for_chain_history(block, network, &history_tree, &pointer_history)?;

    Ok(())
}

/// Returns the [`GetBlockTemplateChainInfo`] for the supplied `relevant_data`, tip, `network`,
/// `history_tree`, and captured local time `now`, or an error if no valid timestamp is available.
///
/// The `relevant_data` has header difficulties and times in reverse height order from the tip.
///
/// See [`get_block_template_chain_info()`] for details.
fn difficulty_time_and_history_tree(
    relevant_data: Vec<(CompactDifficulty, DateTime<Utc>)>,
    tip_height: Height,
    tip_hash: block::Hash,
    network: &Network,
    history_tree: Arc<HistoryTree>,
    chain_value_pools: zebra_chain::value_balance::ValueBalance<zebra_chain::amount::NonNegative>,
    now: DateTime32,
) -> Result<GetBlockTemplateChainInfo, BoxError> {
    // > For each block other than the genesis block , nTime MUST be strictly greater than
    // > the median-time-past of that block.
    // https://zips.z.cash/protocol/protocol.pdf#blockheader
    let median_time_past = calculate_median_time_past(
        relevant_data
            .iter()
            .take(POW_MEDIAN_BLOCK_SPAN)
            .map(|(_, time)| *time)
            .collect(),
    );

    let min_time = median_time_past
        .checked_add(Duration32::from_seconds(1))
        .ok_or("median-time-past leaves no representable block timestamp")?;

    // The context-free local-clock bound applies independently of the network's MTP rule.
    let max_time = now.saturating_add(Duration32::from_hours(2));
    let candidate_height = (tip_height + 1).ok_or("next block height is out of range")?;
    let max_time = if network.is_max_block_time_enforced(candidate_height) {
        max_time.min(
            median_time_past.saturating_add(Duration32::from_seconds(BLOCK_MAX_TIME_SINCE_MEDIAN)),
        )
    } else {
        max_time
    };

    if min_time > max_time {
        return Err("median-time-past is too far ahead of the local clock".into());
    }

    // Match zcashd's Regtest behavior by advancing time minimally rather than jumping
    // from the historical genesis timestamp to the wall clock. This keeps mined
    // timestamps tightly clustered just above the median-time-past.
    let cur_time = if network.is_regtest() {
        min_time
    } else {
        now.clamp(min_time, max_time)
    };

    // Now that we have a valid time, get the difficulty for that time.
    let difficulty_adjustment = AdjustedDifficulty::new_from_header_time(
        cur_time.into(),
        tip_height,
        network,
        relevant_data.iter().cloned(),
    );
    let expected_difficulty = difficulty_adjustment.expected_difficulty_threshold();

    Ok(GetBlockTemplateChainInfo {
        tip_hash,
        tip_height,
        chain_history_root: history_tree.hash(),
        expected_difficulty,
        cur_time,
        min_time,
        max_time,
        chain_value_pools,
    })
}
