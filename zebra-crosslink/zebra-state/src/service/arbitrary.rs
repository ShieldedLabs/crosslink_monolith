//! Arbitrary data generation and test setup for Zebra's state.

use std::{sync::Arc, time::Duration};

use futures::FutureExt;
use proptest::{
    num::usize::BinarySearch,
    prelude::*,
    strategy::{NewTree, ValueTree},
    test_runner::TestRunner,
};
use tower::{buffer::Buffer, service_fn, util::BoxService, Service};

use zebra_chain::{
    block::{Block, Height},
    fmt::SummaryDebug,
    history_tree::HistoryTree,
    parameters::{Network, NetworkUpgrade, ShieldedPoolFreezes},
    primitives::zcash_history::BlockCommitmentTreeRoots,
    LedgerState,
};

use crate::{
    arbitrary::Prepare,
    service::{check, write::WriteBlockWorkerTask, ReadStateService, StateService},
    BoxError, ChainTipChange, CheckpointVerifiedBlock, CommitBlockError,
    CommitSemanticallyVerifiedError, Config, LatestChainTip, Request, Response,
    SemanticallyVerifiedBlock,
};

pub use zebra_chain::block::arbitrary::MAX_PARTIAL_CHAIN_BLOCKS;

/// How long we wait for chain tip updates before skipping them.
pub const CHAIN_TIP_UPDATE_WAIT_LIMIT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct PreparedChainTree {
    chain: Arc<SummaryDebug<Vec<SemanticallyVerifiedBlock>>>,
    count: BinarySearch,
    network: Network,
    history_tree: Arc<HistoryTree>,
}

impl ValueTree for PreparedChainTree {
    type Value = (
        Arc<SummaryDebug<Vec<SemanticallyVerifiedBlock>>>,
        <BinarySearch as ValueTree>::Value,
        Network,
        Arc<HistoryTree>,
    );

    fn current(&self) -> Self::Value {
        (
            self.chain.clone(),
            self.count.current(),
            self.network.clone(),
            self.history_tree.clone(),
        )
    }

    fn simplify(&mut self) -> bool {
        self.count.simplify()
    }

    fn complicate(&mut self) -> bool {
        self.count.complicate()
    }
}

#[derive(Debug, Default)]
pub struct PreparedChain {
    // the proptests are threaded (not async), so we want to use a threaded mutex here
    chain: std::sync::Mutex<
        Option<(
            Network,
            Arc<SummaryDebug<Vec<SemanticallyVerifiedBlock>>>,
            Arc<HistoryTree>,
        )>,
    >,
    // the strategy for generating LedgerStates. If None, it calls [`LedgerState::genesis_strategy`].
    ledger_strategy: Option<BoxedStrategy<LedgerState>>,
    generate_valid_commitments: bool,
}

impl PreparedChain {
    /// Create a PreparedChain strategy with Heartwood-onward blocks.
    // dead_code is allowed because the function is called only by tests,
    // but the code is also compiled when proptest-impl is activated.
    #[allow(dead_code)]
    pub(crate) fn new_heartwood() -> Self {
        // The history tree only works with Heartwood onward.
        // Since the network will be chosen later, we pick the larger
        // between the mainnet and testnet Heartwood activation heights.
        let height = Network::iter()
            .map(|network| {
                NetworkUpgrade::Heartwood
                    .activation_height(&network)
                    .expect("must have height")
            })
            .max()
            .expect("Network::iter() must return non-empty iterator");

        PreparedChain {
            ledger_strategy: Some(LedgerState::height_strategy(
                height,
                NetworkUpgrade::Nu5,
                None,
                false,
            )),
            ..Default::default()
        }
    }

    /// Transform the strategy to use valid commitments in the block.
    ///
    /// This is slower so it should be used only when needed.
    #[allow(dead_code)]
    pub(crate) fn with_valid_commitments(mut self) -> Self {
        self.generate_valid_commitments = true;
        self
    }

    /// Set the ledger strategy for the prepared chain.
    #[allow(dead_code)]
    pub(crate) fn with_ledger_strategy(
        mut self,
        ledger_strategy: BoxedStrategy<LedgerState>,
    ) -> Self {
        self.ledger_strategy = Some(ledger_strategy);
        self
    }
}

impl Strategy for PreparedChain {
    type Tree = PreparedChainTree;
    type Value = <PreparedChainTree as ValueTree>::Value;

    #[allow(clippy::unwrap_in_result)]
    fn new_tree(&self, runner: &mut TestRunner) -> NewTree<Self> {
        let mut chain = self.chain.lock().unwrap();
        if chain.is_none() {
            // TODO: use the latest network upgrade (#1974)
            let default_ledger_strategy =
                LedgerState::genesis_strategy(None, NetworkUpgrade::Nu5, None, false);
            let ledger_strategy = self
                .ledger_strategy
                .as_ref()
                .unwrap_or(&default_ledger_strategy);

            let (network, blocks) = ledger_strategy
                .prop_flat_map(|ledger| {
                    (
                        Just(ledger.network.clone()),
                        Block::partial_chain_strategy(
                            ledger,
                            MAX_PARTIAL_CHAIN_BLOCKS,
                            check::utxo::transparent_coinbase_spend,
                            self.generate_valid_commitments,
                        ),
                    )
                })
                .prop_map(|(network, vec)| {
                    (
                        network,
                        vec.iter()
                            .map(|blk| blk.clone().prepare())
                            .collect::<Vec<_>>(),
                    )
                })
                .new_tree(runner)?
                .current();
            // Generate a history tree from the first block
            let history_tree = HistoryTree::from_block(
                &network,
                blocks[0].block.clone(),
                // Dummy roots since this is only used for tests
                BlockCommitmentTreeRoots {
                    sapling: &Default::default(),
                    orchard: &Default::default(),
                    ironwood: &Default::default(),
                },
            )
            .expect("history tree should be created");
            *chain = Some((
                network,
                Arc::new(SummaryDebug(blocks)),
                Arc::new(history_tree),
            ));
        }

        let chain = chain.clone().expect("should be generated");
        // The generated chain should contain at least two blocks:
        // 1. the zeroth genesis block, and
        // 2. a first block.
        let count = (2..chain.1.len()).new_tree(runner)?;
        Ok(PreparedChainTree {
            chain: chain.1,
            count,
            network: chain.0,
            history_tree: chain.2,
        })
    }
}

/// Joins `state` to its block writer, so the service commits the blocks it is asked to.
///
/// In a node, `new_network` owns the writer and the state service refuses blocks. A test that
/// drives a block verifier has no `new_network`. A block whose parent isn't in the state is an
/// error here, because there is no queue for it to wait in.
fn committing(
    mut state: StateService,
    read_state: ReadStateService,
    mut block_writer: WriteBlockWorkerTask,
) -> BoxService<Request, Response, BoxError> {
    BoxService::new(service_fn(move |request| match request {
        Request::CommitCheckpointVerifiedBlock(block) => {
            let result = block_writer
                .commit_checkpoint_verified(block)
                .map(Response::Committed);
            std::future::ready(result).boxed()
        }
        Request::CommitSemanticallyVerifiedBlock(block) => {
            let hash = block.hash;
            let result = match read_state.known_block(hash) {
                Some(location) => Err(CommitBlockError::Duplicate {
                    hash_or_height: Some(hash.into()),
                    location,
                }
                .into()),
                None => block_writer
                    .handle_commit(block)
                    .map(|()| Response::Committed(hash))
                    .map_err(CommitSemanticallyVerifiedError::from),
            };
            std::future::ready(result.map_err(BoxError::from)).boxed()
        }
        Request::CommitContextuallyVerifiedBlock(block) => {
            let hash = block.hash;
            let result = block_writer
                .handle_commit((*block).into())
                .map(|()| Response::Committed(hash))
                .map_err(CommitSemanticallyVerifiedError::from);
            std::future::ready(result.map_err(BoxError::from)).boxed()
        }
        request => state.call(request),
    }))
}

/// Like [`crate::init`], but the returned service commits blocks itself, for tests that have no
/// `new_network` to own the block writer.
pub async fn init_committing(
    config: Config,
    network: &Network,
    max_checkpoint_height: Height,
    shielded_pool_freezes: ShieldedPoolFreezes,
    checkpoint_verify_concurrency_limit: usize,
) -> (
    BoxService<Request, Response, BoxError>,
    ReadStateService,
    LatestChainTip,
    ChainTipChange,
) {
    let (state, read_state, latest_chain_tip, chain_tip_change, block_writer) =
        StateService::new_with_debug(
            config,
            network,
            max_checkpoint_height,
            shielded_pool_freezes,
            checkpoint_verify_concurrency_limit,
            false,
        )
        .await;
    let state = committing(state, read_state.clone(), block_writer);

    (state, read_state, latest_chain_tip, chain_tip_change)
}

/// Initialize a state service with blocks, and return:
/// - a read-write [`StateService`]
/// - a read-only [`ReadStateService`]
/// - a [`LatestChainTip`]
/// - a [`ChainTipChange`] tracker
pub async fn populated_state(
    blocks: impl IntoIterator<Item = Arc<Block>>,
    network: &Network,
) -> (
    Buffer<BoxService<Request, Response, BoxError>, Request>,
    ReadStateService,
    LatestChainTip,
    ChainTipChange,
) {
    populated_state_with_debug(blocks, network, false).await
}

/// Like [`populated_state`], with optional format checks disabled for corruption tests.
pub async fn populated_state_with_debug(
    blocks: impl IntoIterator<Item = Arc<Block>>,
    network: &Network,
    debug_skip_format_upgrades: bool,
) -> (
    Buffer<BoxService<Request, Response, BoxError>, Request>,
    ReadStateService,
    LatestChainTip,
    ChainTipChange,
) {
    // TODO: write a test that checks the finalized to non-finalized transition with UTXOs,
    //       and set max_checkpoint_height and checkpoint_verify_concurrency_limit correctly.
    let (state, read_state, latest_chain_tip, mut chain_tip_change, mut block_writer) =
        StateService::new_with_debug(
            Config::ephemeral(),
            network,
            Height::MAX,
            ShieldedPoolFreezes::builtin(network),
            0,
            debug_skip_format_upgrades,
        )
        .await;

    // Commit straight through the writer, the way new_network does. The state service does not
    // accept blocks any more, and there is no separate write thread left to wait on, so this
    // needs neither the request/response round trip nor the chain-tip-change wait it used to.
    for block in blocks {
        block_writer
            .commit_checkpoint_verified(block.into())
            .expect("unexpected block commit failure");
    }

    let state = committing(state, read_state.clone(), block_writer);
    let state = Buffer::new(state, 1);

    // Mark the current tip as seen, so callers only see tip changes after these blocks.
    let _ = chain_tip_change.last_tip_change();

    (state, read_state, latest_chain_tip, chain_tip_change)
}
