use super::*;

/// The node's state service, as zebrad's start command builds it.
pub type StateService = tower::buffer::Buffer<
    tower::util::BoxService<StateRequest, StateResponse, BoxError>,
    StateRequest,
>;

/// The node's mempool service, as zebrad's start command builds it.
pub type MempoolService = tower::buffer::Buffer<
    tower::util::BoxService<MempoolRequest, MempoolResponse, BoxError>,
    MempoolRequest,
>;

/// Delivers raw wire bytes to the node's inbound peer-request service as if the peer at the
/// address had just sent them: they are decoded with the peer codec and routed as a connection
/// routes an unsolicited message. A closure because the inbound layer stack has no nameable type.
pub type InboundWireProcedure = Arc<
    dyn Fn(
            std::net::SocketAddr,
            Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(), BoxError>> + Send>>
        + Send
        + Sync,
>;

/// Builds a block from the node's getblocktemplate response, as the node's own miner does,
/// without submitting it.
pub type BlockFromTemplateProcedure = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<zebra_chain::block::Block, String>> + Send>>
        + Send
        + Sync,
>;

/// Calls the RPC method named by the first argument with the JSON params in the second, through
/// the node's own JSON-RPC method table, and answers its JSON result, or its JSON error.
pub type RpcCallProcedure = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>> + Send + Sync,
>;

/// The node's services the test harness, the STP endpoint and the chain export call.
#[derive(Clone)]
pub struct NodeCalls {
    pub state_service: StateService,
    pub read_state_service: zebra_state::ReadStateService,
    pub mempool_service: MempoolService,
    pub inbound_wire: InboundWireProcedure,
    /// Set once the RPC implementation exists: it is built after this handle, and takes the
    /// handle's request service as an input, so it cannot be passed in at construction.
    pub block_from_template: Arc<std::sync::OnceLock<BlockFromTemplateProcedure>>,
    /// Set at the same point as `block_from_template`, for the same reason.
    pub rpc_call: Arc<std::sync::OnceLock<RpcCallProcedure>>,
}

impl fmt::Debug for NodeCalls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeCalls")
    }
}

impl NodeCalls {
    /// One request to the state service.
    pub fn state(
        &self,
        request: StateRequest,
    ) -> impl Future<Output = Result<StateResponse, BoxError>> + Send + 'static {
        self.state_service.clone().oneshot(request)
    }

    /// One request to the read-only state service.
    pub fn read_state(
        &self,
        request: StateReadRequest,
    ) -> impl Future<Output = Result<StateReadResponse, BoxError>> + Send + 'static {
        self.read_state_service.clone().oneshot(request)
    }

    /// One request to the mempool.
    pub fn mempool(
        &self,
        request: MempoolRequest,
    ) -> impl Future<Output = Result<MempoolResponse, BoxError>> + Send + 'static {
        self.mempool_service.clone().oneshot(request)
    }
}

/// What the Crosslink code in zebrad needs from the running node: its services, the slashfork
/// rules and finalizer secret from the config, and the network. Cheap to clone.
#[derive(Clone, Debug)]
pub struct NodeHandle {
    /// The node's services.
    pub call: NodeCalls,
    /// The canonical (merged with the shipped rules) slashfork list, `state.slashforks` after
    /// config load.
    pub slashforks: Vec<SlashForkConfig>,
    /// `state.explicit_bft_key_secret`, decoded.
    pub bft_key_secret: Option<[u8; 32]>,
    /// The network's Crosslink consensus parameters.
    pub params: ZcashCrosslinkParameters,
    /// The network, for the staking share of the block subsidy (`pos_subsidy`) in replays.
    pub network: zebra_chain::parameters::Network,
}

/// Answers the requests zebra-rpc makes of the Crosslink code (`TotalIssuanceFromKey`,
/// `ExportChainPrefix`), as the service the RPC implementation takes.
pub fn rpc_request_service(
    handle: NodeHandle,
) -> tower::util::BoxService<TFLServiceRequest, TFLServiceResponse, TFLServiceError> {
    tower::util::BoxService::new(tower::service_fn(move |request| {
        let handle = handle.clone();
        async move { Ok::<_, TFLServiceError>(handle_rpc_request(handle, request).await) }
    }))
}

async fn handle_rpc_request(handle: NodeHandle, request: TFLServiceRequest) -> TFLServiceResponse {
    match request {
        TFLServiceRequest::TotalIssuanceFromKey(ufvks, first_height, last_height) => {
            TFLServiceResponse::TotalIssuanceFromKey(
                total_issuance_from_key(handle, ufvks, first_height, last_height).await,
            )
        }
        TFLServiceRequest::ExportChainPrefix { max_height, bft } => {
            TFLServiceResponse::ExportChainPrefix(export_from_node(&handle, max_height, bft).await)
        }
    }
}

/// Starts the Crosslink side tasks of a running node: the test harness in test mode, and a
/// chain import queued by `zebrad import-chain`.
pub fn start_node_tasks(handle: &NodeHandle) {
    if *TEST_MODE.lock().unwrap() {
        run_tfl_test(handle.clone());
    }
    if let Some(import) = CHAIN_IMPORT.lock().unwrap().take() {
        tokio::task::spawn(run_import(handle.clone(), import));
    }
}
