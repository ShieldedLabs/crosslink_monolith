//! The wire protocol between a Crosslink node (zebrad) and the wallet app.
//!
//! Chain data for the wallet stays on lightwalletd gRPC. This crate describes what the
//! node's separate STP endpoint carries: discovery of that gRPC endpoint (port, TLS
//! certificate to pin, TLS server name), the visualizer feed ([viz]) and authorized
//! control calls ([ControlCmd]). It depends on no zebra-* crate and not on the wallet
//! crate; the block, BFT and staking types it carries are zcash_primitives' own.
//!
//! # Messages
//!
//! A client sends [ToNode], the node answers with [FromNode]. Each is one STP message,
//! encoded with [encode] and read with [decode]. The first message of a connection is
//! [ClientMsg::Hello]; the node answers [NodeMsg::Hello] with its [PROTOCOL_VERSION], and
//! either side drops a connection whose version it does not speak.
//!
//! STP has no close message: disconnecting is local, and the far end only notices by timeout
//! (shielded_transport_pigeon-6.0.0 src/stp.rs `disconnect`). A client that quits therefore
//! sends [ClientMsg::Disconnect] first, so the node frees that connection at once. It was
//! appended without a version bump: older encodings are unchanged, and an older node answers
//! it with [NodeMsg::Error] as an undecodable request.
//!
//! # Codec: MessagePack (rmp-serde), structs as arrays
//!
//! Compact like postcard or bincode (a struct is its fields in order, no names), but
//! self-describing. That matters here: zcash_primitives' own serde for `TFCHash` (inside
//! [TFLRecencyStatus]'s conflicting quorums) deserializes with `deserialize_any`, which
//! postcard and bincode reject at run time. MessagePack reads it. Hashes in the bulk viz
//! types are written as raw 32-byte strings ([raw]), not zcash_primitives' 64-character hex.
//!
//! # STP 6.0 facts this protocol relies on
//!
//! Paths are in `~/.cargo/registry/src/*/shielded_transport_pigeon-6.0.0/`.
//! - Delivery: STP carries **unordered, best-effort messages**, not streams (README.md:21-25).
//!   The sender forgets a message about 250 ms after its last send, so a message can be lost
//!   and replies can arrive out of order. Hence every message carries an `id`: a reply
//!   names the request it answers, a client resends what got no answer, and the node must
//!   answer a repeated id from a cache rather than run a non-idempotent [ControlCmd] twice.
//! - A received message arrives whole as `Event::Message { peer, data: Vec<u8> }`
//!   (src/lockfree.rs:259-283), from `LockfreeEndpoint::try_recv` (src/lockfree.rs:467).
//!   Sending is `try_send(peer, queue, class, &mut Vec<u8>) -> bool` (src/lockfree.rs:338):
//!   one message per call, on one of the connection's send queues. No extra framing needed.
//! - Size: `max_message_size` is local configuration given to `new_pump_with_options`
//!   (src/stp.rs:7701), clamped to `MAX_JUMBOGRAM_LEN` = 1 GiB (src/stp.rs:7350) and *not*
//!   negotiated (src/stp.rs:7799-7801): both ends must configure compatible limits, see
//!   [MAX_MESSAGE_SIZE]. The receive cap must fit the process receive budget, 4 GiB by
//!   default (src/wire.rs:565-568), or the constructor panics (src/stp.rs:7845-7856).
//!   Messages over 2 MiB are FEC-segmented (src/stp.rs:1992). Tenderlink uses 4 MiB
//!   (tenderlink/src/transport.rs:162).
//! - Identity: `new_keypair_from_connect_magic1_with_seed(CONNECT_MAGIC1_PQ3,
//!   seed: [u8; 32])` (src/stp.rs:295, magic at :20) derives an x25519 keypair from a seed via
//!   ChaCha20. The node's 32-byte seed comes from hashing the seed text in its config.
//! - Address: `STPAddress { ip: Ipv6Addr, port, magic1, key }` (src/stp.rs:333), built with
//!   `STPAddress::from(ip, port, &keypair)` (src/stp.rs:346), printed by its Debug impl and
//!   read by `STPAddress::parse` (src/stp.rs:357) as `[ip]:port:<b64 magic1>:<b64 public key>`
//!   (IPv4 as an IPv4-mapped IPv6). The key in the address is the node's, and the Noise IK
//!   handshake only completes with the holder of that key: what arrives is authenticated.
//! - Connecting: `LockfreeEndpoint::try_connect(address)` (src/lockfree.rs:455), then
//!   `Event::Connected { peer, address, handshake_hash, magic2 }` or `Event::ConnectFailed`.
//!   The responder learns the initiator's static key in the handshake (src/stp.rs:8585);
//!   control calls can be authorized by an allowlist of client keys.
//! - Application protocol: a pump lists the `magic2` IDs it speaks
//!   (`NetworkThreadOptions::application_protocols`, src/stp.rs:7748); the default is
//!   `MAGIC2_APP_CROSSLINK` (src/stp.rs:35). Nodes talk to each other under one ID per network
//!   (tenderlink's `transport::application_id`). This endpoint uses its own, [STP_APP_PROTOCOL].

use serde::{Deserialize, Serialize};
use zcash_primitives::bft::{FinalizerAddress, PubKeyID};
#[allow(unused_imports)] // named in the docs
use zcash_primitives::bft::TFLRecencyStatus;
use zcash_primitives::transaction::StakeTxId;

pub mod delta;
pub mod raw;
pub mod viz;
pub use delta::*;
pub use viz::*;

/// The version of this protocol. Bump on any change to a message's encoding.
///
/// 2: the visualizer feed is pushed as changes ([delta]): `VizSubscribe`, `VizAck` and
/// `VizUnsubscribe` replace the polled `Viz` request, and `VizUpdate` its snapshot reply.
///
/// 3: [ControlResult::FinalizerRewardConversionSignature] carries the finalizer's last conversion.
///
/// 4: [ControlCmd::SignFinalizerRewardConversion] carries a tagged BLINCS bond key.
pub const PROTOCOL_VERSION: u32 = 4;

/// The `max_message_size` both ends give their STP pump. Fits a whole .zeccltf chain
/// prefix or test file and a block inspection of the largest block.
pub const MAX_MESSAGE_SIZE: usize = 64 << 20;

/// The STP application protocol (`magic2`) of the node's wallet endpoint, distinct from
/// every ID that nodes use between themselves (tenderlink's `transport::application_id`).
pub const STP_APP_PROTOCOL: u64 = 0x6c6e_6b31_c2a7_5d93;

/// The TLS server name of the node's self-signed gRPC certificate.
pub const DEFAULT_TLS_SERVER_NAME: &str = "crosslink-node";

// @note(judah): needed so the visualizer doesn't take a dependency on zcash_primitives
/// A member of the validator set at a PoW block, as the wallet and the visualizer see it.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletRosterMember {
    pub pub_key: PubKeyID,
    pub voting_power: u64,
    pub txids: std::vec::Vec<StakeTxId>,
    #[serde(with = "raw::opt_finalizer_address")]
    pub finalizer_address: Option<FinalizerAddress>,
}

/// A message from a client (the wallet app) to the node.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToNode {
    /// Chosen by the client, unique per connection; a resend reuses it.
    pub id: u64,
    pub msg: ClientMsg,
}

/// A message from the node to a client.
#[derive(Serialize, Deserialize)]
pub struct FromNode {
    /// The id of the [ToNode] this answers.
    pub id: u64,
    pub msg: NodeMsg,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ClientMsg {
    /// First message of a connection.
    Hello { protocol_version: u32 },
    /// Where and how to reach this node's gRPC endpoint.
    Discover,
    /// Starts or changes this connection's visualizer subscription: the node pushes
    /// [NodeMsg::VizUpdate]s while the picture changes, plus one at least every
    /// [VIZ_KEEPALIVE]. `stream` and `seq` are what the client holds ([VizMirror::position]),
    /// (0, 0) for nothing. A client resends it every few seconds; an unchanged one only
    /// refreshes the acknowledgement. The ID is unused: updates answer with id 0.
    VizSubscribe { request: RequestToZebra, stream: u64, seq: u64 },
    /// A control call; only from an authorized client.
    Control(ControlCmd),
    /// The client is closing this connection; the node drops it and answers nothing.
    Disconnect,
    /// The client applied update `seq` of `stream` ([delta]). Not answered.
    VizAck { stream: u64, seq: u64 },
    /// Ends the visualizer subscription. Not answered.
    VizUnsubscribe,
}

/// The longest a subscribed client goes without a [NodeMsg::VizUpdate].
pub const VIZ_KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
pub enum NodeMsg {
    Hello { protocol_version: u32 },
    Discovery(Discovery),
    /// A pushed visualizer update, with id 0.
    VizUpdate(VizUpdate),
    ControlResult(ControlResult),
    Error(String),
}

/// What the wallet needs to open the node's lightwalletd gRPC endpoint. Received over
/// STP from the node's own key, so the certificate can be pinned as is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery {
    /// The gRPC port, on the same host as the STP endpoint.
    pub grpc_port: u16,
    /// The gRPC server's TLS certificate, DER. `None` when gRPC is plain text.
    pub tls_cert_der: Option<Vec<u8>>,
    /// The name to verify that certificate against ([DEFAULT_TLS_SERVER_NAME] for the
    /// node's self-signed one; the operator's for a configured certificate).
    pub tls_server_name: String,
    /// The network the node runs, e.g. "Mainnet", "Testnet" or a test network's name.
    pub network: String,
    /// The node's version string.
    pub node_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlCmd {
    /// While set, the node proposes no new TFCs.
    SetBftPause(bool),
    /// Internal miner on or off.
    SetMining(bool),
    /// Load a .zeccltf test-format file, given as its bytes.
    LoadTestFormat(Vec<u8>),
    /// Serialize the node's current chains as .zeccltf; answered by [ControlResult::ChainPrefix].
    ExportChainPrefix,
    /// The node's finalizer key; answered by [ControlResult::FinalizerPubKey]. The wallet
    /// needs it to derive the bond key it then asks to have signed.
    FinalizerPubKey,
    /// Sign a finalizer-reward conversion with the hot key the node's finalizer last published
    /// on its best chain, as `bft::sign_finalizer_reward_conversion`; answered by
    /// [ControlResult::FinalizerRewardConversionSignature].
    SignFinalizerRewardConversion {
        #[serde(with = "raw::bond_key")]
        bond_key: zcash_primitives::bft::BondKey,
        amount_zats: u64,
    },
    /// Prepare the request for the certificate of the node's hot key of `key_version`, for the
    /// cold key's custody to sign; answered by [ControlResult::ColdSignRequest]. The node keeps
    /// the request for [ControlCmd::SubmitColdSigned].
    PrepareHotKeyCertificate { key_version: u64 },
    /// Sign a cold sign request's bytes with the node's own cold key (PoC shortcut S5: the cold
    /// key lives on the node), after the checks any custody makes; answered by
    /// [ControlResult::ColdSignResponse].
    SignColdRequestWithNodeKey(Vec<u8>),
    /// Complete a request the node prepared with a cold sign response's bytes, from whichever
    /// custody signed it; answered by [ControlResult::HotKeyCertificate]. The node co-signs with
    /// the certified key once the certificate is in its best chain, while the roster names an
    /// older one.
    SubmitColdSigned(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlResult {
    /// The command was carried out.
    Done,
    /// The .zeccltf bytes of the node's chains.
    ChainPrefix(Vec<u8>),
    FinalizerPubKey(PubKeyID),
    FinalizerRewardConversionSignature {
        finalizer: PubKeyID,
        /// The txid the signature names as the finalizer's last conversion, which the staking
        /// action must carry; zero for its first.
        #[serde(with = "raw::bytes32")]
        last_conversion: [u8; 32],
        /// The tagged signature (`zcash_primitives::bft::scheme::TaggedSignature`).
        signature: Vec<u8>,
    },
    /// A hot-key certificate's bytes (`zcash_primitives::bft::hot_key::HotKeyCertificate`).
    HotKeyCertificate(Vec<u8>),
    /// A cold sign request's bytes (`zcash_primitives::bft::cold_sign::ColdSignRequest`).
    ColdSignRequest(Vec<u8>),
    /// A cold sign response's bytes (`zcash_primitives::bft::cold_sign::ColdSignResponse`).
    ColdSignResponse(Vec<u8>),
    /// The client may not make control calls.
    Unauthorized,
    Failed(String),
}

#[derive(Debug)]
pub enum CodecError {
    Encode(rmp_serde::encode::Error),
    Decode(rmp_serde::decode::Error),
    TooLarge(usize),
}
impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::Encode(e) => write!(f, "encode: {e}"),
            CodecError::Decode(e) => write!(f, "decode: {e}"),
            CodecError::TooLarge(n) => write!(f, "message of {n} bytes is over {MAX_MESSAGE_SIZE}"),
        }
    }
}
impl std::error::Error for CodecError {}

/// One message's bytes, at most [MAX_MESSAGE_SIZE].
pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, CodecError> {
    let bytes = rmp_serde::to_vec(msg).map_err(CodecError::Encode)?;
    if bytes.len() > MAX_MESSAGE_SIZE {
        return Err(CodecError::TooLarge(bytes.len()));
    }
    Ok(bytes)
}

/// A message read from its bytes.
pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, CodecError> {
    if bytes.len() > MAX_MESSAGE_SIZE {
        return Err(CodecError::TooLarge(bytes.len()));
    }
    rmp_serde::from_slice(bytes).map_err(CodecError::Decode)
}

#[cfg(test)]
mod tests;
