//! The calls the Crosslink tooling makes into the rest of the node.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use zcash_primitives::bft::ZcashCrosslinkParameters;
use zebra_node_services::mempool::{Request as MempoolRequest, Response as MempoolResponse};
use zebra_state::{ReadRequest as StateReadRequest, ReadResponse as StateReadResponse, Request as StateRequest, Response as StateResponse};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Calls the state service.
pub type StateServiceProcedure =
    Arc<dyn Fn(StateRequest) -> Pin<Box<dyn Future<Output = Result<StateResponse, BoxError>> + Send>> + Send + Sync>;

/// Calls the read-only state service.
pub type ReadStateServiceProcedure =
    Arc<dyn Fn(StateReadRequest) -> Pin<Box<dyn Future<Output = Result<StateReadResponse, BoxError>> + Send>> + Send + Sync>;

/// Calls the mempool.
pub type MempoolServiceProcedure =
    Arc<dyn Fn(MempoolRequest) -> Pin<Box<dyn Future<Output = Result<MempoolResponse, BoxError>> + Send>> + Send + Sync>;

/// Delivers raw wire bytes to the node's inbound peer-request service as if the peer at the
/// address had just sent them: they are decoded with the peer codec and routed as a connection
/// routes an unsolicited message.
pub type InboundWireProcedure =
    Arc<dyn Fn(std::net::SocketAddr, Vec<u8>) -> Pin<Box<dyn Future<Output = Result<(), BoxError>> + Send>> + Send + Sync>;

/// Builds a block from the node's getblocktemplate response, as the node's own miner does,
/// without submitting it.
pub type BlockFromTemplateProcedure =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<zebra_chain::block::Block, String>> + Send>> + Send + Sync>;

/// Calls the RPC method named by the first argument with the JSON params in the second, through
/// the node's own JSON-RPC method table, and answers its JSON result, or its JSON error.
pub type RpcCallProcedure =
    Arc<dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>> + Send + Sync>;

/// The node's services, as plain async functions.
#[derive(Clone)]
pub struct NodeCalls {
    pub state: StateServiceProcedure,
    pub read_state: ReadStateServiceProcedure,
    pub mempool: MempoolServiceProcedure,
    pub inbound_wire: InboundWireProcedure,
    /// Set once the RPC implementation exists. It is built after this, and the RPC's chain export
    /// calls back into the tooling, so it cannot be passed in when this is made.
    pub block_from_template: Arc<std::sync::OnceLock<BlockFromTemplateProcedure>>,
    /// Set at the same point as `block_from_template`, for the same reason.
    pub rpc_call: Arc<std::sync::OnceLock<RpcCallProcedure>>,
}

impl fmt::Debug for NodeCalls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeCalls")
    }
}

/// What the Crosslink tooling knows of the node it runs in. Cheap to clone.
#[derive(Clone, Debug)]
pub struct NodeHandle {
    pub call: NodeCalls,
    pub config: crate::crosslink::config::Config,
    /// The network's Crosslink consensus parameters.
    pub params: ZcashCrosslinkParameters,
    /// The network, for the staking share of the block subsidy (`pos_subsidy`) in replays.
    pub network: zebra_chain::parameters::Network,
}
