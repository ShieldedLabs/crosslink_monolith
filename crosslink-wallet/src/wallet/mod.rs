//! Internal wallet
#![allow(warnings)]

const AUTO_SPEND:     bool = false; // automatically make spends without requiring GUI interaction
const AUDIT_TXS:      bool = false;

// const PUSH_GUI_NOTES: bool = true;

const TEST_P2SH:      bool = true;

use zcash_client_backend::data_api::WalletCommitmentTrees;
// Ironwood notes use their own note-encryption domain: the plaintext lead byte is 0x03
// (NoteVersion::V3), and `OrchardDomain` accepts only 0x02, so decrypting an Ironwood
// note with the Orchard domain silently yields nothing. Crosslink is Ironwood-native,
// so every trial decryption here uses `IronwoodDomain`.
use orchard::note_encryption::{ CompactAction as OrchardCompactAction, IronwoodDomain };
use rand::{SeedableRng, TryRng, rngs::SysRng};
use secrecy::{ExposeSecret,SecretVec,Secret};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::convert::{identity, Infallible};
use std::future::Future;
use std::mem;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio_rustls::rustls;
use tonic::client::GrpcService;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};
use tonic::IntoRequest;
use zcash_client_backend::data_api::chain::{BlockCache, CommitmentTreeRoot};
use zcash_client_backend::data_api::wallet::{ConfirmationsPolicy, TargetHeight, create_proposed_transactions, propose_shielding, shield_transparent_funds};
use zcash_client_backend::proto::service::{GetSubtreeRootsArg, RawTransaction, SendResponse, FaucetRequest, TreeState, TxFilter};
use zcash_client_backend::wallet::WalletTransparentOutput;
use zcash_note_encryption::{try_compact_note_decryption, try_note_decryption, try_output_recovery_with_ovk, ShieldedOutput};
pub use zcash_primitives::bft;
pub use zcash_primitives::block::{BlockHash, BlockHeader};
pub use bft::{FinalizerRecencyStatus, TFLRecencyStatus, PubKeyID, ScanBond};
use bft::{BondKey, BondSalt, BondSigner, BondSigningKey, WalletSendReply, WalletStakingActionReply};
use zcash_primitives::transaction::builder::{self, BuildConfig, Builder as TxBuilder, BuildResult as TxBuildResult};
use zcash_transparent::bundle::TxOut;
use zcash_primitives::transaction::fees::{
    self,
    FeeRule,
    zip317,
};
use zcash_primitives::transaction::fees::transparent::{InputSize, OutputView, standard_p2pkh_input_size};
use zcash_primitives::transaction::{Authorized, Transaction, TransactionData, TxVersion};
pub use zcash_primitives::transaction::{RosterMember, StakingAction, StakingActionKind, StakingActionRequest, StakeTxId, TxId};
pub use zcash_primitives::transaction::{STAKING_DAY_WINDOW, STAKING_PERIOD};
use zcash_proofs::prover::LocalTxProver;
use zcash_protocol::consensus::{BlockHeight as LRZBlockHeight, BranchId};
use zcash_protocol::memo::MemoBytes;
use zcash_protocol::value::{ZatBalance, Zatoshis};
use zcash_protocol::{PoolType, ShieldedPool};
use zcash_primitives::transaction::builder::BundlePadding;
use zcash_primitives::ed25519_zebra::SigningKey;
use zcash_keys::keys::BondSpendingKey;
use zcash_keys::keys::transparent::{NonHardenedChildIndex, TransparentKeyScope};
use zcash_transparent::{
    address::TransparentAddress,
    builder::{NoPqKeys, SpendInfo, TransparentInputInfo, TransparentSigningSet},
    bundle::OutPoint,
};

use rustls::client::danger::ServerCertVerified;
use rustls::client::danger::ServerCertVerifier;
use rustls::crypto::ring;
use rustls::crypto::verify_tls12_signature;
use rustls::crypto::verify_tls13_signature;
use rustls::crypto::CryptoProvider;
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::CertificateError;
use tokio::runtime::Builder;
pub use zcash_client_backend::address::UnifiedAddress;
use zcash_client_backend::{
    data_api::{
        self,
        chain::{error::Error as ChainError, scan_cached_blocks, ChainState},
        scanning::{ScanPriority, ScanRange},
        Balance,
        wallet, Account as APIAccount, AccountBirthday, AccountPurpose, WalletRead, WalletWrite,
        Zip32Derivation,
    },
    encoding::AddressCodec,
    keys::{
        UnifiedAddressRequest, UnifiedFullViewingKey, UnifiedIncomingViewingKey, UnifiedSpendingKey,
    },
    proto::{
        compact_formats::{CompactBlock, CompactTx, CompactSaplingSpend, CompactSaplingOutput, CompactOrchardAction},
        service::{
            compact_tx_streamer_client::CompactTxStreamerClient, BlockId, BlockRange, ChainSpec,
            Empty, GetAddressUtxosArg, LightdInfo, TransparentAddressBlockFilter,
        },
    },
};

// @TODO (Giovanni): Move to better location
pub mod scanner;

/// The crosslink-wallet program: STP link to a node, config and seed, headless JSON-RPC.
pub mod link;
pub mod config;
pub mod rpc;
pub mod app;

use zcash_protocol::consensus::{NetworkType, Parameters, MAIN_NETWORK, TEST_NETWORK};

fn take_ready_staged_merge_notes(rpc: &WalletRpcState, merge_in_progress: bool, awaiting_confirmations: bool, shield_in_progress: bool) -> Option<tokio::sync::oneshot::Sender<Result<String, String>>> {
    let sender = rpc.take_merge_notes()?;
    // Consume busy requests now, never leave an explicit action queued for a later round.
    let reason = if merge_in_progress || awaiting_confirmations {
        "A merge is already in progress; wait for three confirmations."
    } else if shield_in_progress {
        "Wallet shielding is in progress; retry the merge explicitly when it finishes."
    } else {
        return Some(sender);
    };
    let _ = sender.send(Err(reason.to_string()));
    None
}

type StakingReplyTx = tokio::sync::oneshot::Sender<Result<WalletStakingActionReply, String>>;
type SendReplyTx = tokio::sync::oneshot::Sender<Result<WalletSendReply, String>>;
type MergeReplyTx = tokio::sync::oneshot::Sender<Result<String, String>>;
type PrepareConversionReplyTx = tokio::sync::oneshot::Sender<Result<(BondKey, BondSalt), String>>;

/// What the wallet's JSON-RPC server and the wallet engine share: one slot per explicit action
/// (taken by the engine when it is free to build it, answered on the oneshot), and snapshots
/// the engine keeps fresh for the read-only methods.
#[derive(Default)]
pub struct WalletRpcState {
    pub staking: Mutex<Option<(StakingActionRequest, StakingReplyTx)>>,
    pub basic_send: Mutex<Option<(u64, String, SendReplyTx)>>,
    pub merge_notes: Mutex<Option<MergeReplyTx>>,
    /// The address of the finalizer whose rewards are to be converted, and the amount.
    pub prepare_conversion: Mutex<Option<(String, u64, PrepareConversionReplyTx)>>,
    pub staking_positions: Mutex<zcash_primitives::bft::WalletStakingPositions>,
    pub spendable_funds: Mutex<Option<zcash_primitives::bft::WalletSpendableFunds>>,
    pub ufvk: Mutex<Option<String>>,
}

impl WalletRpcState {
    pub fn new() -> Arc<WalletRpcState> { Arc::new(WalletRpcState::default()) }

    /// Puts `item` in `slot` unless an earlier request is still waiting for the engine.
    fn stage<T>(slot: &Mutex<Option<T>>, item: T, is_closed: impl Fn(&T) -> bool) -> Result<(), T> {
        let mut slot = slot.lock().unwrap();
        if slot.as_ref().is_some_and(|old| !is_closed(old)) {
            return Err(item);
        }
        *slot = Some(item);
        Ok(())
    }
    /// Stages a staking action; Err(request) while another is waiting.
    pub fn stage_staking(&self, request: StakingActionRequest, reply: StakingReplyTx) -> Result<(), (StakingActionRequest, StakingReplyTx)> {
        Self::stage(&self.staking, (request, reply), |(_, tx)| tx.is_closed())
    }
    pub fn stage_basic_send(&self, value_zats: u64, address: String, reply: SendReplyTx) -> Result<(), (u64, String, SendReplyTx)> {
        Self::stage(&self.basic_send, (value_zats, address, reply), |(_, _, tx)| tx.is_closed())
    }
    pub fn stage_merge_notes(&self, reply: MergeReplyTx) -> Result<(), MergeReplyTx> {
        Self::stage(&self.merge_notes, reply, |tx| tx.is_closed())
    }
    pub fn stage_prepare_conversion(&self, finalizer: String, amount_zats: u64, reply: PrepareConversionReplyTx) -> Result<(), (String, u64, PrepareConversionReplyTx)> {
        Self::stage(&self.prepare_conversion, (finalizer, amount_zats, reply), |(_, _, tx)| tx.is_closed())
    }

    fn take_staking(&self) -> Option<(StakingActionRequest, StakingReplyTx)> {
        self.staking.lock().unwrap().take().filter(|(_, tx)| !tx.is_closed())
    }
    fn take_basic_send(&self) -> Option<(u64, String, SendReplyTx)> {
        self.basic_send.lock().unwrap().take().filter(|(_, _, tx)| !tx.is_closed())
    }
    fn take_merge_notes(&self) -> Option<MergeReplyTx> {
        self.merge_notes.lock().unwrap().take().filter(|tx| !tx.is_closed())
    }
    fn take_prepare_conversion(&self) -> Option<(String, u64, PrepareConversionReplyTx)> {
        self.prepare_conversion.lock().unwrap().take().filter(|(_, _, tx)| !tx.is_closed())
    }
    fn publish_staking_positions(&self, positions: zcash_primitives::bft::WalletStakingPositions) {
        *self.staking_positions.lock().unwrap() = positions;
    }
    fn publish_spendable_funds(&self, funds: zcash_primitives::bft::WalletSpendableFunds) {
        *self.spendable_funds.lock().unwrap() = Some(funds);
    }
    fn publish_ufvk(&self, ufvk: String) {
        *self.ufvk.lock().unwrap() = Some(ufvk);
    }
}

/// Authorizes converting a finalizer's reward into a bond. The finalizer's signing
/// key lives with the node; the standalone wallet asks the node over its STP link.
pub trait FinalizerSigner: Send + Sync {
    /// The finalizer whose reward is converted.
    fn finalizer(&self) -> Result<bft::PubKeyID, String>;
    /// The finalizer's last conversion, and the signature over (chain, finalizer, bond key,
    /// amount, last conversion) by the hot key the finalizer last published, as
    /// `bft::sign_finalizer_reward_conversion`.
    fn sign_reward_conversion(&self, bond_key: &BondKey, amount_zats: u64) -> Result<(TxId, bft::scheme::TaggedSignature), String>;
    /// The certificate the finalizer's cold key signs for its hot key of `key_version`, which
    /// its node co-signs with once the certificate is mined (PoC shortcut S5: the cold key lives
    /// on the node).
    fn sign_hot_key_certificate(&self, key_version: u64) -> Result<bft::hot_key::HotKeyCertificate, String>;
}

impl FinalizerSigner for SigningKey {
    fn finalizer(&self) -> Result<bft::PubKeyID, String> {
        Ok(bft::PubKeyID(<[u8; 32]>::from(zcash_primitives::ed25519_zebra::VerificationKeyBytes::from(self))))
    }
    fn sign_reward_conversion(&self, _bond_key: &BondKey, _amount_zats: u64) -> Result<(TxId, bft::scheme::TaggedSignature), String> {
        Err("A bare finalizer key holds no hot keys: its node signs reward conversions.".to_string())
    }
    fn sign_hot_key_certificate(&self, _key_version: u64) -> Result<bft::hot_key::HotKeyCertificate, String> {
        Err("A bare finalizer key holds no hot keys: its node signs hot-key certificates.".to_string())
    }
}

const NO_FINALIZER_SIGNER: &str = "No node is signing for a finalizer: connect the wallet to its node's STP endpoint (server.stp).";

/// Everything the wallet engine takes from the program hosting it.
pub struct WalletEnv {
    /// The user's wallet seed.
    pub seed: [u8; 32],
    /// The node's lightwalletd gRPC, with its TLS settings.
    pub grpc: tonic::transport::Endpoint,
    /// Signs finalizer-reward conversions; None when no node will (the action then fails with a reason).
    pub finalizer: Option<Arc<dyn FinalizerSigner>>,
    pub rpc: Arc<WalletRpcState>,
    /// This instance is the faucet: it syncs the built-in miner wallet, shields its coinbase and
    /// pays faucet requests from it. Exactly one wallet on a network should be; every other one
    /// would spend the same coins and conflict with it.
    pub faucet: bool,
}

// NOTE: this has slightly different semantics from the protocol version, hence the different type
// TODO: some code becomes simpler with a u64, but I'm leaving this the same as default for now
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockHeight(pub u32);
impl BlockHeight {
    // NOTE: these constants corresponds to the semantic that the lower-down it is,
    // the more sure we are about its continued existence
    pub const INVALID: Self = Self(u32::MAX); // NOTE: here for headroom for +1 to fake <= using <
    // ALT: maybe better to go the other way round: use <= and saturating_sub(1)
    pub const PROPOSED: Self = Self(u32::MAX-1); // NOTE: no valid txid here
    pub const BUILT:    Self = Self(u32::MAX-2);
    pub const SENT:     Self = Self(u32::MAX-3);
    pub const MEMPOOL:  Self = Self(u32::MAX-4);

    pub fn is_in_block(&self) -> bool {
        self.0 < Self::MEMPOOL.0
    }
    /// assumes non-insane `b`
    pub fn sat_add(&self, b: u32) -> Self {
        if self.is_in_block() {
            Self(self.0 + b)
        } else {
            *self
        }
    }
    pub fn sat_sub(&self, b: u32) -> Self {
        if self.is_in_block() {
            Self(self.0.saturating_sub(b))
        } else {
            *self
        }
    }
    /// Confirmations of something at this height when the chain tip is `tip`, counted inclusively
    /// as zcashd and librustzcash do: the tip block itself has 1. 0 if it is not in a block at or
    /// below `tip`.
    pub fn confirmations(&self, tip: BlockHeight) -> u32 {
        if self.is_in_block() && tip.is_in_block() && self.0 <= tip.0 {
            tip.0 - self.0 + 1
        } else {
            0
        }
    }
}

/// Confirmations (see [`BlockHeight::confirmations`]) a note needs before the wallet spends it or
/// reports it as spendable, and a transaction needs before the GUI shows it as confirmed.
pub const SPENDABLE_CONFIRMATIONS: u32 = 3;

/// The most inputs a transaction spends from each pool. An Ironwood action is about 3,156 bytes,
/// so 20 Ironwood spends plus 100 transparent inputs take under 100,000 bytes of a 2,000,000-byte
/// block.
pub const MAX_IRONWOOD_SPENDS: usize = 20;
pub const MAX_TRANSPARENT_SPENDS: usize = 100;

/// The height every fee here is priced at. The ZIP-317 marginal fee depends on the height only
/// through an upgrade that the test network has from its first block.
const FEE_H: LRZBlockHeight = LRZBlockHeight::from_u32(1);

/// The ZIP-317 marginal fee, in zats per logical action.
fn marginal_fee() -> u64 {
    zip317::marginal_fee(&TEST_NETWORK, FEE_H).into_u64()
}

/// The order to try spending `values` in: largest first, so a payment uses as few inputs as it
/// can, and without any worth no more than the ZIP-317 marginal fee. Past the two grace actions,
/// each input adds up to an action costing that fee, so such an input can't pay its own way, and anyone
/// can send a wallet as many of them as they like.
pub fn spend_order(values: &[u64]) -> Vec<usize> {
    let fee = marginal_fee();
    let mut order: Vec<usize> = (0..values.len()).filter(|&i| values[i] > fee).collect();
    order.sort_by(|&a, &b| values[b].cmp(&values[a]));
    order
}

// Status text is word-wrapped in the GUI. A full, unbroken txid would widen the
// modal past the wallet panel and put its close button outside the visible area.
fn merge_tx_label(id: TxId) -> String {
    let full = id.to_string();
    format!("{}..{}", &full[..8], &full[full.len() - 8..])
}

/// The coins and notes a transaction spends from `pools`, given in its order of preference as each
/// one's values (0 for one it may not spend) and the most inputs it may take from that pool. It
/// takes each pool's in `spend_order` before the next pool's, and stops at the first inputs that,
/// with the `held` it has from elsewhere, pay `target` and `fee(counts)`, the fee for that many
/// inputs from each pool. Returns the indices picked from each pool, and true if they pay it; if
/// not, they are the most it may spend. The builder spends exactly these, and `ironwood_funding`
/// previews it by asking the same of the same values. None if a fee can't be calculated.
fn pick_spends(pools: &[(&[u64], usize)], held: u64, target: u64, fee: impl Fn(&[usize]) -> Option<u64>) -> Option<(Vec<Vec<usize>>, bool)> {
    let mut picked = vec![Vec::new(); pools.len()];
    let mut total = held;
    for (pool, &(values, cap)) in pools.iter().enumerate() {
        for i in spend_order(values) {
            if picked[pool].len() >= cap { break; }
            picked[pool].push(i);
            total += values[i];
            let counts: Vec<usize> = picked.iter().map(Vec::len).collect();
            if target.checked_add(fee(&counts)?).is_some_and(|needed| total >= needed) {
                return Some((picked, true));
            }
        }
    }
    Some((picked, false))
}

/// The most inputs one transaction may take from one pool of `values`, as `pick_spends` takes them.
fn most_spends(values: &[u64], cap: usize) -> Vec<usize> {
    // u64::MAX plus any fee overflows, so no total pays it.
    let (mut picked, _) = pick_spends(&[(values, cap)], 0, u64::MAX, |_| Some(1)).expect("constant fee");
    picked.remove(0)
}

/// Why `ironwood_funding` can't fund a transaction, in the words the wallet shows.
#[derive(Clone, Debug)]
pub enum Unfunded {
    NoAmount,
    /// Merging the most notes one transaction may spend into one note would fund it.
    NeedsMerge { max_amount: u64 },
    Short { eligible_balance: u64, eligible_notes: usize, max_amount: u64 },
    /// Only mined coins that are still maturing are missing; enough of them mature in `blocks`.
    /// An `amount` of 0 is an action that pays only its fee.
    Maturing { amount: u64, eligible_balance: u64, maturing: u64, blocks: u32 },
}
impl std::fmt::Display for Unfunded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unfunded::NoAmount => write!(f, "Amount must be greater than zero."),
            Unfunded::NeedsMerge { max_amount } => write!(f, "This transaction can use at most {MAX_IRONWOOD_SPENDS} notes (capacity {max_amount} zats after fees). Merge notes explicitly, then wait {SPENDABLE_CONFIRMATIONS} confirmations before trying again."),
            Unfunded::Short { eligible_balance, eligible_notes, max_amount } => write!(f, "Insufficient eligible funds: {eligible_balance} zats in {eligible_notes} confirmed, positioned, unreserved non-dust notes; at most {max_amount} zats can be sent in one transaction after fees. Pending and unshielded funds cannot be used yet."),
            Unfunded::Maturing { amount, eligible_balance, maturing, blocks } => {
                let what = if *amount > 0 { format!("{} cTAZ and its fee", str_from_ctaz(*amount)) } else { "the network fee".to_string() };
                write!(f, "Not enough yet for {what}: {} cTAZ can be spent now, and {} cTAZ of mined coins are still maturing. Enough of them mature in {}; the wallet then shields them.",
                    str_from_ctaz(*eligible_balance), str_from_ctaz(*maturing), blocks_str(*blocks))
            }
        }
    }
}

/// The fee `send_zats_no_insert` prices for an Ironwood-only send of one output (a merge is one)
/// or a stake, which has none, before change, with `spends` notes.
fn ironwood_fee(spends: usize, staking: bool) -> u64 {
    zip317_fee(std::iter::empty(), &[], spends, usize::from(!staking), staking).expect("bounded Ironwood fee").into_u64()
}

/// The most one transaction can send, or stake when `staking`, from `values` after its fee.
fn max_ironwood_amount(values: &[u64], staking: bool) -> u64 {
    let picked = most_spends(values, MAX_IRONWOOD_SPENDS);
    picked.iter().map(|&i| values[i]).sum::<u64>().saturating_sub(ironwood_fee(picked.len(), staking))
}

/// The builder's funding of a send of `amount`, or a stake of it when `staking`, previewed from
/// `values` alone (as `ironwood_values` gives them), so the GUI can ask it every frame: its fee,
/// or why it can't be funded.
pub fn ironwood_funding(values: &[u64], amount: u64, staking: bool) -> Result<u64, Unfunded> {
    if amount == 0 { return Err(Unfunded::NoAmount); }
    let fee = |counts: &[usize]| Some(ironwood_fee(counts[0], staking));
    let (picked, paid) = pick_spends(&[(values, MAX_IRONWOOD_SPENDS)], 0, amount, fee).expect("bounded Ironwood fee");
    let picked = &picked[0];
    if paid { return Ok(ironwood_fee(picked.len(), staking)); }
    let max_amount = max_ironwood_amount(values, staking);
    // Unpaid, so `picked` is the most notes it may spend. A merge spends them into one note and
    // burns its own fee; suggest it only when that would fund this.
    let mut merged = values.to_vec();
    for &i in picked { merged[i] = 0; }
    if merged.iter().any(|&value| value > 0) {
        merged.push(picked.iter().map(|&i| values[i]).sum::<u64>().saturating_sub(ironwood_fee(picked.len(), false)));
        if pick_spends(&[(&merged, MAX_IRONWOOD_SPENDS)], 0, amount, fee).is_some_and(|(_, paid)| paid) {
            return Err(Unfunded::NeedsMerge { max_amount });
        }
    }
    let order = spend_order(values);
    Err(Unfunded::Short { eligible_balance: order.iter().map(|&i| values[i]).sum(), eligible_notes: order.len(), max_amount })
}

/// A coinbase output from block h can be spent from block h + this. The node enforces the same
/// constant (zebra-chain's `MIN_TRANSPARENT_COINBASE_MATURITY`) and rejects any earlier spend.
const COINBASE_MATURITY: u32 = zcash_protocol::consensus::COINBASE_MATURITY_BLOCKS;

fn utxo_is_mature(utxo: &Txo, spend_h: BlockHeight) -> bool {
    !utxo.is_coinbase || (utxo.recv_h.is_in_block() && utxo.recv_h.0.saturating_add(COINBASE_MATURITY) <= spend_h.0)
}

/// Each coin's value if a new transaction mined at `spend_h` may spend it, else 0, which
/// `spend_order` passes over. A coin stays in `utxos` until the wallet scans the block that spends
/// it, so a coin that a sent transaction spends still looks unspent; a second spend of it is
/// refused as a double spend.
fn spendable_utxo_values(utxos: &[Txo], in_flight: &[OutPoint], spend_h: BlockHeight) -> Vec<u64> {
    utxos.iter().map(|utxo| match utxo.t_addr {
        TransparentAddress::PublicKeyHash(_) if !in_flight.contains(&utxo.id) && utxo_is_mature(utxo, spend_h) => utxo.value.into_u64(),
        _ => 0,
    }).collect()
}

/// The mined coins among `utxos` too young to be spent by a transaction mined at `spend_h`: the
/// blocks each has left and its zats, soonest first.
fn maturing_coins(utxos: &[Txo], spend_h: BlockHeight) -> Vec<(u32, u64)> {
    let mut coins: Vec<(u32, u64)> = utxos.iter().filter(|utxo| !utxo_is_mature(utxo, spend_h))
        .map(|utxo| (utxo.recv_h.0.saturating_add(COINBASE_MATURITY).saturating_sub(spend_h.0), utxo.value.into_u64())).collect();
    coins.sort_unstable();
    coins
}

/// `Unfunded::Maturing` if `maturing` coins are all that `eligible` funds, and `arriving` ones that
/// are only confirming or being shielded, lack of `needed`, which is `amount` and its fee.
fn waits_for_maturing(amount: u64, needed: u64, eligible: u64, arriving: u64, maturing: &[(u32, u64)]) -> Option<Unfunded> {
    let mut have = eligible.saturating_add(arriving);
    if have >= needed { return None; }
    for &(blocks, zats) in maturing {
        have = have.saturating_add(zats);
        if have >= needed {
            return Some(Unfunded::Maturing { amount, eligible_balance: eligible, maturing: maturing.iter().map(|coin| coin.1).sum(), blocks });
        }
    }
    None
}

/// The user wallet shields its transparent coins once they are worth this much. A won block pays
/// its miner several times that, so one block is enough.
pub const USER_SHIELD_MIN_ZATS: u64 = 10_000_000;

/// The amount a shield of coins worth `values` should send: everything the transaction can spend,
/// less a fee allowance, so no coin is left behind. None while that is below `USER_SHIELD_MIN_ZATS`.
pub fn user_shield_zats(values: &[u64]) -> Option<u64> {
    let picked = most_spends(values, MAX_TRANSPARENT_SPENDS);
    let n = picked.len();
    let total: u64 = picked.iter().map(|&i| values[i]).sum();
    // Two marginal fees over the fee itself spare the shield from failing if the fee is off; the
    // excess comes back as change.
    let fee = zip317_fee(std::iter::repeat(InputSize::STANDARD_P2PKH).take(n), &[], 0, 1, false).expect("bounded shield fee").into_u64();
    let fee_allowance = fee + 2 * marginal_fee();
    total.checked_sub(fee_allowance).filter(|&zats| zats >= USER_SHIELD_MIN_ZATS)
}

impl ManualWallet {
    /// The tip that confirmations are counted against. The wallet can only witness notes in blocks
    /// it has scanned, so this trails the network tip while it catches up.
    pub fn confirmations_tip(&self) -> BlockHeight {
        self.chain_tip_h.min(self.sync_h)
    }

    /// Notes that the node has no record of `bond_key`, a bond of ours that no withdrawal the
    /// wallet has scanned ends. The bond was burned, unless its withdrawal is in a block the
    /// wallet has yet to scan. So it counts as burned from the second answer on, once the wallet
    /// has scanned to the tip, which is past every block the first answer could have seen.
    fn bond_record_missing(&mut self, bond_key: BondKey) {
        let scanned = self.sync_h >= self.chain_tip_h;
        match self.missing_bonds.get_mut(&bond_key) {
            Some(burned) => *burned |= scanned,
            None => { self.missing_bonds.insert(bond_key, false); }
        }
    }

    fn is_burned(&self, bond_key: &BondKey) -> bool {
        self.missing_bonds.get(bond_key) == Some(&true)
    }

    fn ironwood_values(&self) -> Vec<u64> {
        let sent_nfs: Vec<_> = self.sent_txs.values().flat_map(|sent| sent.o_spends.iter()).collect();
        self.accounts[0].unspent_orchard_notes.iter().map(|note| {
            if note.recv_h.confirmations(self.confirmations_tip()) >= SPENDABLE_CONFIRMATIONS &&
                note.position != unknown_tree_position() &&
                !self.reserved_orchard_nfs.contains(&note.nf) && !sent_nfs.contains(&&note.nf) {
                note.note.value().inner()
            } else { 0 }
        }).collect()
    }

    pub fn funding(&self, amount: u64, staking: bool) -> Result<u64, Unfunded> {
        ironwood_funding(&self.ironwood_values(), amount, staking)
    }

    /// What becomes spendable without mined coins maturing: notes still confirming, and coins that
    /// a transaction mined at `spend_h` could shield.
    fn arriving_zats(&self, spend_h: BlockHeight) -> u64 {
        let account = &self.accounts[0];
        let coins: u64 = spendable_utxo_values(&account.utxos, &self.t_spends_in_flight(), spend_h).iter().sum();
        let notes: u64 = account.unspent_orchard_notes.iter().filter(|note| note.recv_h.confirmations(self.confirmations_tip()) < SPENDABLE_CONFIRMATIONS)
            .map(|note| note.note.value().inner()).sum();
        coins + notes
    }

    /// The transparent coins spent by transactions this wallet has sent and not yet seen expire.
    pub fn t_spends_in_flight(&self) -> Vec<OutPoint> {
        self.sent_txs.values().flat_map(|sent| sent.t_spends.iter().cloned()).collect()
    }
}
impl From<LRZBlockHeight> for BlockHeight {
    fn from(h: LRZBlockHeight) -> BlockHeight {
        BlockHeight(<u32>::from(h))
    }
}

impl std::fmt::Debug for BlockHeight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BlockHeight(")?;
        match *self {
            Self::INVALID  => write!(f, "<invalid>"),
            Self::PROPOSED => write!(f, "<proposed>"),
            Self::BUILT    => write!(f, "<built>"),
            Self::SENT     => write!(f, "<sent>"),
            Self::MEMPOOL  => write!(f, "<mempool>"),
            _ => self.0.fmt(f)
        }?;
        write!(f, ")")
    }
}
impl std::fmt::Display for BlockHeight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::INVALID  => write!(f, "<invalid>"),
            Self::PROPOSED => write!(f, "<proposed>"),
            Self::BUILT    => write!(f, "<built>"),
            Self::SENT     => write!(f, "<sent>"),
            Self::MEMPOOL  => write!(f, "<mempool>"),
            _ => self.0.fmt(f)
        }
    }
}


// if unspent, this is a UTXO; the notion of a "spent unspent transaction output" is slightly silly
#[derive(Clone, Debug, PartialEq)]
struct Txo {
    pub recv_h: BlockHeight,
    pub spent_h: BlockHeight,
    pub id: OutPoint, // txid + index in tx // (kind of nullifier-like)
    // both from TxOut
    pub value: Zatoshis,
    pub t_addr: TransparentAddress, // convertible to/from pubkey_script
    pub is_coinbase: bool,
}
impl Txo {
    pub fn txout(&self) -> TxOut<Zatoshis> {
        TxOut::new(self.value, self.t_addr.script().into())
    }
    pub fn txid(&self) -> TxId {
        TxId::from_bytes(*self.id.hash())
    }
}

pub struct NL<'a, T>(pub &'a [T]);
impl<T: std::fmt::Debug> std::fmt::Debug for NL<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut i = 0;
        write!(f, "[")?;
        for it in self.0 {
            write!(f, "\n  {:?}", self.0[i])?;
            i += 1;
        }
        if i > 0 {
            write!(f, "\n]")?;
        } else {
            write!(f, "]")?;
        }
        Ok(())
    }
}

// NOTE: only a function because from() isn't const
// This is u64::MAX in large part to operate correctly on anchor comparison
// ALT: Option
fn unknown_tree_position() -> incrementalmerkletree::Position { incrementalmerkletree::Position::from(u64::MAX) }

// ALT: collapse into Txo with internal enum(s)
#[derive(Clone, Copy, PartialEq)]
struct OrchardNote {
    // NOTE: the reason we want to keep witnesses up-to-date is to increase the time-domain anonymity
    pub recv_h: BlockHeight,
    pub spent_h: BlockHeight,
    pub nf: orchard::note::Nullifier,
    pub txid: TxId,
    // TODO: could be compressed by decomposition
    pub note: orchard::note::Note,
    // TODO: commitment? ephemeralkey?
    pub position: incrementalmerkletree::Position,
    // pub witness: OrchardWitness, // includes position
}
impl std::fmt::Debug for OrchardNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OrchardNote{{ recv:{:?}, spent:{:?}, txid:{}, nf:{:?}, value:{}, pos:{}}}",
            self.recv_h, self.spent_h, self.txid, self.nf, self.note.value().inner(),
            u64::from(self.position)
            // u64::from(self.witness.witnessed_position()), self.witness.root()
            )
    }
}

impl OrchardNote {
    fn monotonically_update(&mut self, mut new_note: OrchardNote) {
        // A mempool sighting can arrive after the block scan (the mempool fetch isn't
        // sequenced with chain reading); a real height is never demoted to a sentinel.
        if !new_note.recv_h.is_in_block() {
            new_note.recv_h = self.recv_h;
        }
        if new_note.position < unknown_tree_position() {
            if (self.position < unknown_tree_position() &&
                self.position != new_note.position)
            {
                tracing::error!(name: "wallet.note_position_mismatch", "ERROR: orchard note has 2 different valid positions: {:?} vs {:?}", self.position, new_note.position);
            }
            // println!("updating note position at {:?} {:?} => {:?}", self.recv_h, self.position, new_note.position);
            self.position = new_note.position;
        } else {
            new_note.position = self.position; // NOTE: just for cmp
        }

        if self != &new_note {
            tracing::error!(name: "wallet.note_mismatch", "Stored Orchard note differs from the scanned note");
        }
    }

    fn value(&self) -> Zatoshis {
        Zatoshis::from_u64(self.note.value().inner()).expect("already validated")
    }
}

struct ProposedTransparentOutput {
    pub dst: TransparentAddress,
    pub zats: Zatoshis,
}

struct ProposedOrchardSpend {
    pub fvk: orchard::keys::FullViewingKey,
    pub note: OrchardNote,
    pub witness_merkle_path: orchard::tree::MerklePath,
}

struct ProposedOrchardOutput {
    pub ovk: Option<orchard::keys::OutgoingViewingKey>,
    pub dst: orchard::Address,
    pub zats: Zatoshis,
    pub memo: MemoBytes,
}

struct BuildPrep {
    block_h: u32,
    build_config: BuildConfig,

    t_keys: TransparentSigningSet,
    s_keys: Vec<sapling_crypto::zip32::ExtendedSpendingKey>,
    o_keys: Vec<orchard::keys::SpendAuthorizingKey>,

    t_inputs: Vec<TransparentInputInfo<Zatoshis>>,
    t_outputs: Vec<ProposedTransparentOutput>,
    o_inputs: Vec<ProposedOrchardSpend>,
    o_outputs: Vec<ProposedOrchardOutput>,

    staking_action: Option<StakingAction>,
    staking_signing_key: Option<BondSigningKey>,
}
impl BuildPrep {
    fn fee_required(&self) -> Result<Zatoshis, builder::FeeError<zip317::FeeError>> {
        self.fee_with_outputs(self.o_outputs.len())
    }

    /// The fee if the transaction had `o_outputs` Ironwood outputs.
    fn fee_with_outputs(&self, o_outputs: usize) -> Result<Zatoshis, builder::FeeError<zip317::FeeError>> {
        // NOTE: we can impl these ourselves
        use zcash_primitives::transaction::fees::transparent::InputView;
        let staking = self.staking_action.is_some();
        zip317_fee(self.t_inputs.iter().map(|input| input.serialized_size(tx_version(staking))), &self.t_outputs, self.o_inputs.len(), o_outputs, staking)
    }
}

/// The version the builder gives a transaction: a staking action needs version 7.
fn tx_version(staking: bool) -> TxVersion {
    if staking { TxVersion::V7 } else { TxVersion::V6 }
}

/// The ZIP-317 fee for a transaction of these parts, whether prepared (`BuildPrep::fee_required`),
/// being picked (`pick_spends`) or previewed (`ironwood_fee`).
fn zip317_fee(
    t_inputs: impl IntoIterator<Item = InputSize>, t_outputs: &[ProposedTransparentOutput], o_spends: usize, o_outputs: usize, staking: bool,
) -> Result<Zatoshis, builder::FeeError<zip317::FeeError>> {
    let orchard_actions = orchard::builder::BundleType::DEFAULT.num_actions(
        // Match TxBuilder::add_ironwood_*: Ironwood pairs spends and outputs.
        orchard::bundle::BundleVersion::ironwood_v3().default_flags(),
        o_spends,
        o_outputs,
    ).map_err(|e| builder::FeeError::Bundle(e))?;

    zip317::FeeRule::standard().fee_required(
        &TEST_NETWORK,
        FEE_H,
        t_inputs,
        // @P2SH
        // self.t_inputs.iter().map(|input| match input.kind() {
        //     TransparentInputKind::P2pkh{ pubkey } => {
        //         println!("### FEE CALC: P2PKH {pubkey} => {:?}", input.serialized_size());
        //         input.serialized_size()
        //     },

        //     TransparentInputKind::P2sh{ redeem_script } => {
        //         // NOTE: serialized size treat non-P2PKH inputs as unknown, so we handle manually
        //         use zcash_script::script::Evaluable;
        //         println!("### FEE CALC: P2SH  {redeem_script:?} => {} / {}", redeem_script.0.len(), redeem_script.byte_len());
        //         InputSize::Legacy(redeem_script.byte_len())
        //     },
        // }),
        t_outputs.iter().map(|output| TxOut::new(output.zats, output.dst.script().into()).serialized_size()),
        0, 0, // sapling
        0, // orchard: Crosslink builds no Orchard bundle (Ironwood-native)
        orchard_actions + usize::from(staking), // a staking action is one more logical action
    ).map_err(|e| builder::FeeError::FeeRule(e))
}


/// Await pure proof work and join it on every normal return, propagating worker panics.
///
/// Cancellation drops the receiver and thread handle without waiting. The worker may
/// therefore own only proof inputs, never a wallet, database, client, or runtime handle.
/// Do not use Tokio's blocking pool here: runtime shutdown waits for that pool.
async fn await_wallet_proof<T>(
    receiver: tokio::sync::oneshot::Receiver<T>,
    worker: std::thread::JoinHandle<()>,
) -> T {
    let result = receiver.await;
    if let Err(panic) = worker.join() {
        std::panic::resume_unwind(panic);
    }
    result.expect("wallet proof worker exited without sending a result")
}

struct ProposedTx {
    pub tx: WalletTx,
    pub prep: Option<BuildPrep>,
    pub tx_res: Option<TxBuildResult>,
    pub is_user_faucet: bool, // and NOT an RPC faucet
    // pub orchard_anchor_h: u32,
    // pub orchard_fvk: Option<orchard::keys::FullViewingKey>,
    // pub src_usk: UnifiedSpendingKey,
    // pub outputs: Vec<TxOutput>,
}
impl ProposedTx {
    const EMPTY: Self = Self {
        tx: WalletTx::EMPTY,
        prep: None,
        tx_res: None,
        is_user_faucet: false,
    };

    fn is_in_progress(&self) -> bool {
        let result = BlockHeight::SENT <= self.tx.h && self.tx.h <= BlockHeight::PROPOSED
            && self.tx.is_on_bc();
        result
    }
}

const CHEAT_UNSTAKING: bool = false;

const LIGHTWALLET_RPC_TIMEOUT: Duration = Duration::from_secs(30);

// Bound the entire call, including readiness, response headers, and unary bodies/trailers.
// Endpoint::timeout alone stops timing at the response headers. For streaming calls this
// only bounds opening the stream; each sync-stream read has its own idle timeout below.
async fn lightwallet_rpc<T>(call: impl Future<Output = Result<T, tonic::Status>>) -> Result<T, tonic::Status> {
    tokio::time::timeout(LIGHTWALLET_RPC_TIMEOUT, call)
        .await
        .unwrap_or_else(|_| Err(tonic::Status::deadline_exceeded("lightwallet RPC did not finish in 30 s")))
}

/// The status of a transaction whose SendTransaction call failed at `stage`. The bundled zebrad
/// refuses a transaction with a gRPC status carrying the consensus error, which the user needs
/// to see (#248); a connection failure or timeout says nothing about the transaction itself.
fn send_failure_status(stage: BlockHeight, status: &tonic::Status) -> TxStatus {
    use tonic::Code;
    match status.code() {
        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled => TxStatus::SoftFail(stage),
        _ => {
            let reason = status.message().trim_start_matches("failed to validate tx: ");
            TxStatus::HardFail(stage, ErrBuf::from_str(&format!("Rejected by the node: {reason}")))
        }
    }
}

// A lightwallet server can accept a streaming request and then never send the next message, which would
// park the sync loop forever with no error. A timeout turns that into an error the loop already handles.
async fn next_stream_message<T>(stream: &mut tonic::Streaming<T>) -> Result<Option<T>, tonic::Status> {
    match tokio::time::timeout(std::time::Duration::from_secs(30), stream.message()).await {
        Ok(res) => res,
        Err(_) => Err(tonic::Status::deadline_exceeded("no stream message in 30 s")),
    }
}


pub const TIMERS_LOUD: bool = false;

pub struct Timer<'a> { t_bgn: std::time::Instant, name: &'a str, loud: bool }
impl<'a> Timer<'a> {
    pub fn scope_(name: &'a str, loud: bool) -> Self {
        if loud {
            tracing::debug!(name: "wallet.operation_started", operation = name);
        }
        Self { name, t_bgn: std::time::Instant::now(), loud }
    }

    pub fn scope(name: &'a str) -> Self {
        Timer::scope_(name, TIMERS_LOUD || tracing::enabled!(tracing::Level::DEBUG))
    }
}
impl Drop for Timer<'_> {
    fn drop(&mut self) {
        if self.loud {
            tracing::debug!(name: "wallet.operation_finished", operation = self.name, elapsed_us = %self.t_bgn.elapsed().as_micros());
        }
    }
}


// fn block_policy_10() -> ConfirmationsPolicy { ConfirmationsPolicy::new(std::num::NonZeroU32::new(5).unwrap(), std::num::NonZeroU32::new(5).unwrap(), false).unwrap() }

#[derive(Debug, Clone, PartialEq)]
enum WalletAction {
    RequestFromFaucet,
    TestStakeAction,
    MergeNotes,
    StakeToFinalizer(Zatoshis, bft::FinalizerAddress),
    UnstakeFromFinalizer(BondKey),
    RedelegateBond(BondKey, bft::FinalizerAddress),
    ClaimBond(BondKey),
    SendToAddress(UnifiedAddress, Zatoshis),
    /// Convert this node's own finalizer rewards into a bond.
    ConvertFinalizerReward(Zatoshis),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WalletTxKind {
    Send,
    Receive,
    Mine,
    SelfSend,
    Shield, // a form of SelfSend
    Stake,
    BeginUnstake,
    Redelegate,
    ClaimUnstake,
    /// Finalizer rewards converted into a bond we own.
    ConvertReward,
}

// #[derive(Debug, Clone, Copy, PartialEq)]
// pub enum WalletTxLoc {
//     Internal
//     Mempool,
//     Block(u32), // confirmations or 0 if sidechain
//     Finalized, // by crosslink
// }

// NOTE: needed because we get shielded & transparent transactions at different times
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalletTxPart {
    // NOTE: spend is our UTXOs that we consume, sent is created from those & transferred
    pub spent_note_count: usize,
    pub spent_zats: Zatoshis,
    // TODO: calculate rather than store
    pub sent_note_count: usize,
    pub sent_zats: Zatoshis,
    pub recv_note_count: usize,
    pub recv_zats: Zatoshis,
    // TODO: differentiate change?
}
impl WalletTxPart {
    pub const TRANSPARENT: usize = 0;
    pub const SHIELDED: usize = 1;
    pub const ZERO: Self = Self {
        spent_note_count: 0,
        spent_zats: Zatoshis::ZERO,
        sent_note_count: 0,
        sent_zats: Zatoshis::ZERO,
        recv_note_count: 0,
        recv_zats: Zatoshis::ZERO,
    };

    pub fn from_staking_action(staking_action: &Option<StakingAction>) -> Self {
        let mut b = WalletTxPart::ZERO;

        if let Some(staking_action) = staking_action {
            match staking_action.kind() {
                StakingActionKind::Null => (),

                StakingActionKind::Create => {
                    b.sent(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                    b.recv(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                },

                StakingActionKind::Unbond | StakingActionKind::Redelegate => {},

                StakingActionKind::Withdraw => {
                    b.spent(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                },

                // Funded by the finalizer's bank, not by us: the bond only arrives.
                StakingActionKind::ConvertFinalizerReward => {
                    b.recv(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                },

                // A hot-key certificate moves no value.
                StakingActionKind::PublishHotKey => {},
            }
        }

        b
    }

    pub fn checked_add(&self, rhs: &WalletTxPart) -> Option<WalletTxPart> {
        Some(WalletTxPart {
            spent_note_count: self.spent_note_count.checked_add(rhs.spent_note_count)?,
            sent_note_count:  self.sent_note_count.checked_add(rhs.sent_note_count)?,
            recv_note_count:  self.recv_note_count.checked_add(rhs.recv_note_count)?,
            spent_zats:       (self.spent_zats       + rhs.spent_zats)?,
            sent_zats:        (self.sent_zats        + rhs.sent_zats)?,
            recv_zats:        (self.recv_zats        + rhs.recv_zats)?,
        })
    }

    pub fn unchecked_add(&self, rhs: &WalletTxPart) -> WalletTxPart {
        WalletTxPart {
            spent_note_count: (self.spent_note_count + rhs.spent_note_count),
            sent_note_count:  (self.sent_note_count  + rhs.sent_note_count),
            recv_note_count:  (self.recv_note_count  + rhs.recv_note_count),
            spent_zats:       (self.spent_zats       + rhs.spent_zats).expect("already checked"),
            sent_zats:        (self.sent_zats        + rhs.sent_zats).expect("already checked"),
            recv_zats:        (self.recv_zats        + rhs.recv_zats).expect("already checked"),
        }
    }

    pub fn checked_sum(parts: &[WalletTxPart]) -> Option<WalletTxPart> {
        let mut v = WalletTxPart::ZERO;
        for part in parts {
            v = v.checked_add(part)?;
        }
        Some(v)
    }

    pub fn unchecked_sum(parts: &[WalletTxPart]) -> WalletTxPart {
        let mut v = WalletTxPart::ZERO;
        for part in parts {
            v = v.unchecked_add(part);
        }
        v
    }


    // NOTE: the count is only bumped once the add succeeds, so a `None` leaves the part untouched
    pub fn spent(&mut self, zats: Zatoshis, loud: bool) -> Option<()> {
        match self.spent_zats + zats {
            Some(v) => {
                self.spent_zats = v;
                self.spent_note_count += 1;
                Some(())
            }
            None => {
                if loud {
                    tracing::error!(name: "wallet.amount_overflow", "note spend error: couldn't add {:?} to {:?}", self.spent_zats, zats);
                }
                None
            }
        }
    }

    pub fn sent(&mut self, zats: Zatoshis, loud: bool) -> Option<()> {
        match self.sent_zats + zats {
            Some(v) => {
                self.sent_zats = v;
                self.sent_note_count += 1;
                Some(())
            }
            None => {
                if loud {
                    tracing::error!(name: "wallet.amount_overflow", "note send error: couldn't add {:?} to {:?}", self.sent_zats, zats);
                }
                None
            }
        }
    }

    pub fn recv(&mut self, zats: Zatoshis, loud: bool) -> Option<()> {
        match self.recv_zats + zats {
            Some(v) => {
                self.recv_zats = v;
                self.recv_note_count += 1;
                Some(())
            }
            None => {
                if loud {
                    tracing::error!(name: "wallet.amount_overflow", "note receive error: couldn't add {:?} to {:?}", self.recv_zats, zats);
                }
                None
            }
        }
    }
    pub fn maybe_recv(&mut self, is_me: bool, zats: Zatoshis, loud: bool) -> Option<()> {
        match self.recv_zats + Zatoshis::from_u64(zats.into_u64() * is_me as u64).expect("prev val or 0") {
            Some(v) => {
                self.recv_zats = v;
                self.recv_note_count += is_me as usize; // allow branchless
                Some(())
            }
            None => {
                if loud {
                    tracing::error!(name: "wallet.amount_overflow", "note receive error: couldn't add {:?} to {:?}", self.recv_zats, zats);
                }
                None
            }
        }
    }
}

type TxPartFlags = u8;
pub struct TxParts(pub TxPartFlags);
impl TxParts {
    pub const NONE:           TxPartFlags = 0;
    pub const TRANSPARENT:    TxPartFlags = 1 << WalletTxPart::TRANSPARENT;
    pub const SHIELDED_RECV:  TxPartFlags = 1 << WalletTxPart::SHIELDED;
    pub const SHIELDED_SENT:  TxPartFlags = 1 << 2;
    pub const MEMO:           TxPartFlags = 1 << 3;
    pub const STAKING_ACTION: TxPartFlags = 1 << 4;

    pub const FULL_TX: TxPartFlags = (
        Self::TRANSPARENT | Self::SHIELDED_RECV | Self::SHIELDED_SENT | Self::MEMO | Self::STAKING_ACTION
    );
}


#[derive(Clone, Copy, PartialEq)]
pub struct ErrBuf(pub [u8; 256]); // fits a consensus error with its bond key and heights
// The text, not 256 byte values: TxStatus's Debug output reaches RPC replies and logs.
impl std::fmt::Debug for ErrBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.to_string())
    }
}
impl ErrBuf {
    pub fn from_str(err_str: &str) -> ErrBuf {
        let mut buf = ErrBuf([0;256]);
        let err_bytes = err_str.as_bytes();
        let len = err_bytes.len().min(buf.0.len());
        buf.0[..len].copy_from_slice(&err_bytes[..len]);
        buf
    }
    pub fn to_string(&self) -> String {
        String::from_utf8_lossy(&self.0).trim_end_matches('\0').to_string()
    }
}


// @Todo: off-chain/finality representation — model best-chain membership and finality
// independently, so the GUI can distinguish an ordinary side-chain transaction from one
// finalized as off-chain because its expiry passed or a nullifier was finalized spent elsewhere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TxStatus {
    OnBc,
    SoftFail(BlockHeight),
    HardFail(BlockHeight, ErrBuf),
}
impl TxStatus {
    pub fn to_any_fail(&self) -> Option<BlockHeight> {
        match self {
            TxStatus::OnBc => None,
            TxStatus::SoftFail(h) => Some(*h),
            TxStatus::HardFail(h, _) => Some(*h),
        }
    }

    pub fn is_on_bc(&self) -> bool {
        match self {
            TxStatus::OnBc => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DevNoteActionKind {
    Recv,
    Unrecv,
    Spend,
    Unspend,
    // OntoBc,
    // OffBc,
    // ChangeHeight,
}
#[derive(Debug, Clone, PartialEq)]
pub enum DevNote {
    Txo(Txo),
    OrchardNote(OrchardNote),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DevNoteAction {
    pub seq:   u64,
    pub action_h: BlockHeight,
    pub kind: DevNoteActionKind,
    pub note: DevNote,
    pub tip_h: BlockHeight,
}

// NOTE: trying to not store data that can be computed directly
#[derive(Debug, Clone, PartialEq)]
pub struct WalletTx {
    pub account_id: usize,
    pub txid: zcash_protocol::TxId,
    pub expiry_h: Option<BlockHeight>,
    // Where the record sits on the single stage/height axis (see BlockHeight): a mined height,
    // or a lifecycle stage for anything not yet in a block. Sort key. For a failed tx it is the
    // real height at which the failure was established; the stage it failed *from* lives in
    // `status`, so "failed to build" and "failed in the mempool" stay expressible.
    pub h: BlockHeight,

    // TODO: track whether full Transaction has been read
    pub is_coinbase: bool,
    // NOTE: this is whether we have checked for parts, not whether we have any
    pub part_flags: TxPartFlags,
    pub parts: [WalletTxPart; 2], // 0=>transparent, 1=>shielded(, 2=>bonded?)

    // TODO: keep all memos in single contiguous array as ((txid, index), memo)
    pub memo_count: usize,
    pub memo: [u8; 512],

    pub status: TxStatus,
    pub staking_action: Option<StakingAction>,
}
impl Default for WalletTx { fn default() -> Self { WalletTx::EMPTY } }


impl WalletTx {
    const EMPTY: WalletTx = WalletTx {
        account_id: 0,
        txid: TxId::from_bytes([0; 32]),
        expiry_h: None,
        h: BlockHeight::INVALID,
        is_coinbase: false,
        status: TxStatus::SoftFail(BlockHeight::INVALID),
        part_flags: 0,
        parts: [WalletTxPart::ZERO; 2],
        memo_count: 0,
        memo: EMPTY_MEMO_BYTES,
        staking_action: None,
    };

    pub fn reported_height(&self) -> BlockHeight {
        self.status.to_any_fail().unwrap_or(self.h)
    }

    pub fn is_on_bc(&self) -> bool {
        self.status.is_on_bc()
    }

    pub fn with_fake_data(kind: WalletTxKind, sent: u64, recv: u64, shielding: bool, is_outside_bc: bool, memo: &str, mined_h: u32) -> Self {
        let mut memo_as_bytes = EMPTY_MEMO_BYTES;
        &memo_as_bytes[0..memo.len()].copy_from_slice(memo.as_bytes());

        Self {
            account_id: 0,//AccountUuid::default(),
            txid: TxId::from_bytes([0; 32]),
            expiry_h: None,
            h: if mined_h != 0 { (BlockHeight(mined_h)) } else { BlockHeight::MEMPOOL },
            part_flags: TxParts::FULL_TX,
            parts: [
                WalletTxPart { // Transparent
                    spent_note_count: (sent > 0 && shielding) as usize,
                    sent_note_count:  (sent > 0 && shielding) as usize,
                    recv_note_count:  0,
                    spent_zats: Zatoshis::from_u64(sent * shielding as u64).unwrap(),
                    sent_zats:  Zatoshis::from_u64(sent * shielding as u64).unwrap(),
                    recv_zats:  Zatoshis::ZERO,
                },
                WalletTxPart { // Shielded
                    spent_note_count: (sent > 0 && !shielding) as usize,
                    sent_note_count:  (sent > 0 && !shielding) as usize,
                    recv_note_count:  (recv > 0) as usize,
                    spent_zats: Zatoshis::from_u64(sent * !shielding as u64).unwrap(),
                    sent_zats:  Zatoshis::from_u64(sent * !shielding as u64).unwrap(),
                    recv_zats: Zatoshis::from_u64(if shielding { sent } else { recv }).unwrap(),
                },
            ],
            memo_count: if memo.len() != 0 { 1 } else { 0 },
            memo: memo_as_bytes,
            is_coinbase: false,
            status: if is_outside_bc { TxStatus::SoftFail(BlockHeight(mined_h)) } else { TxStatus::OnBc }, // may need to change...
            staking_action: None,
        }
    }

    pub fn totals(&self, include_staking: bool) -> WalletTxPart {
        let res = self.parts[0].unchecked_add(&self.parts[1]);
        if include_staking {
            let b = WalletTxPart::from_staking_action(&self.staking_action);
            res.unchecked_add(&b)
        } else {
            res
        }
    }

    pub fn account_value_delta(&self, include_staking: bool) -> ZatBalance {
        let all = self.totals(include_staking);
        // NOTE: into_i64 isn't pub...
        ZatBalance::from_i64(all.recv_zats.into_u64() as i64 - all.spent_zats.into_u64() as i64).expect("checked before")
    }

    pub fn fee(&self) -> Option<Zatoshis> {
        let all = self.totals(true);
        // NOTE: into_i64 isn't pub...
        let spent = all.spent_zats.into_u64();
        let sent = all.sent_zats.into_u64();
        if spent >= sent {
            let fee = spent - sent;

            if tracing::enabled!(tracing::Level::DEBUG) {
                let recv = all.recv_zats.into_u64();
                if 0 < recv  && recv < fee {
                    tracing::debug!(name: "wallet.unexpected_fee", txid = %self.txid, fee = %fee);
                }
            }

            Some(Zatoshis::from_u64(fee).ok()?)
        } else {
            None
        }
    }

    // TODO:
    // pub fn expired_unmined() -> bool {}

    // @Todo: Unshield kind and explicit shielded-pool transition kinds (originally
    // Sapling -> Orchard; use the current Ironwood equivalents), kept independent from
    // send/receive/self-send/coinbase so transparent, shielded, and mixed flows are visible.
    // Also recover and define the meeting notes' unspecified "other" transaction kinds and
    // finish the transaction-presentation cleanup left over from the previous workshop.
    // TODO: staking
    pub fn kind(&self) -> WalletTxKind {
        if let Some(staking_action) = &self.staking_action {
            match staking_action {
                StakingAction::Create { .. } => return WalletTxKind::Stake,
                StakingAction::Unbond { .. } => return WalletTxKind::BeginUnstake,
                StakingAction::Redelegate { .. } => return WalletTxKind::Redelegate,
                StakingAction::Withdraw { .. } => return WalletTxKind::ClaimUnstake,
                StakingAction::ConvertFinalizerReward { .. } => return WalletTxKind::ConvertReward,
                // Moves no value: shown as what its fee makes it (PoC, no kind of its own).
                StakingAction::PublishHotKey(_) => {}
            }
        }
        let all = self.totals(true);

        if self.is_coinbase && all.spent_zats == Zatoshis::ZERO && all.recv_zats > Zatoshis::ZERO {
            return WalletTxKind::Mine;
        }

        // if *all* of the sent zats go to ourself we assume this was the purpose
        // otherwise we assume the self-sent zats are change
        // ALT: only consider it change if a single note is received (per pool?)
        let is_self_send = all.sent_zats == all.recv_zats;
        if is_self_send {
            let all_spent_is_t     = self.parts[0].spent_zats == all.spent_zats;
            let all_recv_is_shield = self.parts[1].recv_zats == all.recv_zats;
            if all_spent_is_t && all_recv_is_shield && all.recv_zats > Zatoshis::ZERO {
                WalletTxKind::Shield
            } else {
                WalletTxKind::SelfSend
            }
        } else if all.spent_zats > Zatoshis::ZERO {
            WalletTxKind::Send
        } else {
            WalletTxKind::Receive
        }
    }

//     pub fn loc(&self, finalized_h: BlockHeight, bc_tip_h: BlockHeight) -> (WalletTxLoc, u32, bool/*finalized*/, bool/*outside_bc*/) {
//         match self.h {
//             BlockHeight::MEMPOOL  => (WalletTxLoc::Mempool,  falsself.is_outside_bc),
//             BlockHeight::INTERNAL => (WalletTxLoc::Internal, falsself.is_outside_bc),
//             _ => {
//                 if self.is_outside_bc {
//                     (WalletTxLoc::Block(0), self.is_outside_bc)
//                 } else if self.h > bc_tip_h {
//                     println!("ERROR: mined h on best chain ({}) higher than tip ({})", self.h, bc_tip_h);
//                     return (WalletTxLoc::Block(0), true);
//                 } else if self.h <= finalized_h {
//                     (WalletTxLoc::Finalized, self.is_outside_bc)
//                 } else {
//                     (WalletTxLoc::Block(bc_tip_h - self.h), self.is_outside_bc)
//                 }
//             }
//         }
//     }
}

// Defined in crosslink-visualizer-link: the node sends it to the visualizer.
pub use crosslink_visualizer_link::WalletRosterMember;

/// The roster the node sent, keeping a member's finalizer address only where it names that
/// member's identity on the chain `chain_id` and its stamp passes there.
fn decode_roster_bytes(bytes: &[u8], chain_id: &[u8; 32]) -> std::io::Result<Vec<RosterMember>> {
    let mut reader = std::io::Cursor::new(bytes);
    let mut roster = Vec::new();
    while reader.position() < bytes.len() as u64 {
        let mut member = RosterMember::read_from(&mut reader)?;
        member.finalizer_address = member.finalizer_address.filter(|address| address.checked_identity(chain_id) == Some(member.pub_key));
        roster.push(member);
    }
    Ok(roster)
}

#[derive(Debug, Clone, Copy)]
pub struct FinalizerFilters{
    pub show_popup: bool,
    pub popup_pos: Option<(f32, f32)>,
    pub filter_height: bool,
    pub filter_seconds_since_connected: u32,
}
impl Default for FinalizerFilters {
    fn default() -> Self {
        Self {
            show_popup: false,
            popup_pos: None,
            filter_height: false,
            filter_seconds_since_connected: 15,
        }
    }
}

#[derive(Default, Debug, Clone)]
pub enum SeedSetup {
    #[default] Inactive,
    Waiting { reply: tokio::sync::mpsc::Sender<[u8; 32]>, error: String },
    Saving,
}

/// The standalone wallet program's connection to its node, as the GUI shows and steers it.
#[derive(Default, Debug, Clone)]
pub struct NodeConnection {
    /// Set by the standalone wallet program. Off for the dev harness, whose viz feed is always
    /// live and whose MINING toggle drives nothing.
    pub managed: bool,
    /// One line for the GUI: "No node configured", "Connecting to ...", "Connected to ...".
    pub status: String,
    /// An STP link to the node is configured: viz and node control are possible.
    pub link_configured: bool,
    pub link_connected: bool,
    /// The user's visualizer toggle; the program follows it.
    pub viz_wanted: bool,
    /// The node's viz feed is reaching the GUI. While false, what only the feed knows shows N/A.
    pub viz_live: bool,
    /// A MINING toggle the program has yet to send to the node (ControlCmd::SetMining).
    pub mining_request: Option<bool>,
    /// The node's miner as last set from here.
    pub mining: bool,
    /// The result of the last node control call, when it failed (e.g. not allowlisted).
    pub control_error: String,
    /// This wallet's STP public key, for the node operator's control allowlist.
    pub client_key: String,
    /// The finalizer the node runs, once it told us (needs control authorization).
    pub finalizer: Option<bft::PubKeyID>,
}

/// The chain the wallet's node is on, both halves as the node names them: its network, whose
/// text form a finalizer address takes (`zfinregtest1` on Regtest, not `zfintest1`), and its
/// genesis block hash, the chain id an address names an identity on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeChain {
    pub network: NetworkType,
    pub id:      [u8; 32],
}

/// The network a node's `LightdInfo::chain_name` names, as lightwalletd names zcashd's chains.
pub fn network_from_chain_name(chain_name: &str) -> Option<NetworkType> {
    match chain_name {
        "main"    => Some(NetworkType::Main),
        "test"    => Some(NetworkType::Test),
        "regtest" => Some(NetworkType::Regtest),
        _         => None,
    }
}

#[derive(Default, Debug, Clone)]
pub struct WalletState {
    pub seed_setup: SeedSetup,
    pub node: NodeConnection,
    pub wallet_is_init: bool,
    pub miner_seen_h: u32,
    /// This wallet runs the built-in faucet (--faucet); the miner figures stay zero otherwise.
    pub is_faucet: bool,
    pub miner_unshielded_funds: u64, // without miner_maturing
    /// Mined coins that can't be spent yet: the blocks each has left and its zats, soonest first.
    /// No other figure here counts them.
    pub miner_maturing: Vec<(u32, u64)>,
    pub miner_shielded_pending_funds: u64,
    pub miner_shielded_spendable_funds: u64,
    // pub faucet_funds_available: u64,

    pub user_unshielded_funds: u64, // without user_maturing
    pub user_maturing: Vec<(u32, u64)>, // as miner_maturing
    pub user_shielded_pending_funds: u64,
    pub user_shielded_spendable_funds: u64,

    pub staked_balance:  u64, // in zats
    pub withdrawable_balance:  u64, // in zats

    // @Todo: note view — expose received, unspent, and spent transparent and shielded
    // notes through WalletState so the GUI can render them.
    // pub debug_user_account: Option<ManualAccount>,

    pub user_local_txs_n: usize,
    pub user_local_txs: [WalletTx; 3],
    pub user_txs:      Vec<WalletTx>,
    pub miner_local_txs_n: usize,
    pub miner_local_txs: [WalletTx; 3],
    pub miner_txs:     Vec<WalletTx>,
    pub roster:        Vec<WalletRosterMember>,
    /// The node's chain, once the sync loop has asked the node for it: what a finalizer address
    /// is written in and names an identity on ([decode_finalizer_address]).
    pub chain: Option<NodeChain>,

    pub waiting_for_faucet: bool,
    pub waiting_for_stake_to_finalizer: bool,
    pub waiting_for_send: bool,
    /// Why the last GUI send could not be built; cleared by the next send.
    pub send_error: String,
    pub stake_error: String,
    pub waiting_for_merge: bool,
    pub merge_status: String,
    pub merge_error: String,
    funding_values: Vec<u64>,

    pub wallets_sync_h: u64,
    pub wallets_tip_h: u64,

    pub user_recv_ua: String,
    pub user_seed_mnemonic: String, // @insecure
    pub user_ufvk: String, // @assume_1_account

    pub actions_in_flight: VecDeque<WalletAction>,

    pub stake_positions_bonded: Vec<(ScanBond, PubKeyID /* target finalizer */, u64 /* latest zats */)>,
    pub stake_positions_unbonded: Vec<(ScanBond, u64 /* latest zats */, u32 /* unbonded height */)>, // waiting or withdrawable; no longer finalizer-targeted
    /// Bonds a slash burned, each with the last value the wallet saw. In neither list above.
    pub stake_positions_burned: Vec<(ScanBond, u64)>,

    pub filters: FinalizerFilters,
}

impl WalletState {
    pub fn request_seed(&mut self, error: String) -> tokio::sync::mpsc::Receiver<[u8; 32]> {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        self.seed_setup = SeedSetup::Waiting { reply: tx, error };
        rx
    }

    pub fn new() -> Self {
        WalletState {
            ..Default::default()
        }
    }

    fn record_proposal_progress(&mut self, was_in_progress: bool, is_stake: bool, progress: WalletTx) {
        // An idle slot returns WalletTx::EMPTY, whose status is not a transaction failure.
        if !was_in_progress || progress.status == TxStatus::OnBc { return; }
        let reason = match progress.status {
            TxStatus::HardFail(_, error) => error.to_string().trim_end_matches('\0').to_string(),
            _ => "The node could not accept the transaction. Check connectivity and retry explicitly.".to_string(),
        };
        if is_stake { self.stake_error = reason; self.waiting_for_stake_to_finalizer = false; }
        else { self.send_error = reason; self.waiting_for_send = false; }
    }

    pub fn user_balance(&self)          -> u64 { self.user_unshielded_funds + self.user_shielded_spendable_funds + self.user_shielded_pending_funds }
    pub fn user_pending_balance(&self)  -> u64 { self.user_shielded_pending_funds }
    pub fn miner_balance(&self)         -> u64 { self.miner_unshielded_funds + self.miner_shielded_spendable_funds + self.miner_shielded_pending_funds }
    pub fn miner_pending_balance(&self) -> u64 { self.miner_shielded_pending_funds }
    pub fn user_maturing_balance(&self)  -> u64 { self.user_maturing.iter().map(|coin| coin.1).sum() }
    pub fn miner_maturing_balance(&self) -> u64 { self.miner_maturing.iter().map(|coin| coin.1).sum() }

    fn funding(&self, amount: u64, staking: bool) -> Result<u64, Unfunded> {
        match ironwood_funding(&self.funding_values, amount, staking) {
            Err(Unfunded::Short { eligible_balance, eligible_notes, max_amount }) => {
                let needed = amount.saturating_add(ironwood_fee(eligible_notes.min(MAX_IRONWOOD_SPENDS), staking));
                let arriving = self.user_unshielded_funds + self.user_shielded_pending_funds;
                Err(waits_for_maturing(amount, needed, eligible_balance, arriving, &self.user_maturing)
                    .unwrap_or(Unfunded::Short { eligible_balance, eligible_notes, max_amount }))
            }
            quote => quote,
        }
    }
    pub fn stake_funding(&self, amount: u64) -> Result<u64, Unfunded> { self.funding(amount, true) }
    pub fn send_funding(&self, amount: u64) -> Result<u64, Unfunded> { self.funding(amount, false) }
    /// The notes a send or stake may spend. A merge has something to combine when there are two.
    pub fn eligible_notes(&self) -> usize { spend_order(&self.funding_values).len() }

    /// User-approved consolidation only. Never queues a stake or retries a failed payment.
    pub fn merge_notes(&mut self) {
        if self.waiting_for_merge { return; }
        self.merge_error.clear();
        self.merge_status = "Preparing merge (one self note, minus the transaction fee).".to_string();
        self.waiting_for_merge = true;
        self.actions_in_flight.push_back(WalletAction::MergeNotes);
    }

    pub fn request_from_faucet(&mut self) {
        self.waiting_for_faucet = true;

        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::RequestFromFaucet => true, _ => false }).count() != 0 {
            return;
        }

        self.actions_in_flight.push_back(WalletAction::RequestFromFaucet);
    }

    pub fn stake_to_finalizer(&mut self, amount: u64, target_finalizer: bft::FinalizerAddress) {
        self.stake_error.clear();
        let Ok(amount) = Zatoshis::from_u64(amount) else {
            self.stake_error = "Stake amount exceeds the monetary range.".to_string();
            return;
        };
        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::StakeToFinalizer(_,_) => true, _ => false }).count() != 0 {
            return;
        }

        self.waiting_for_stake_to_finalizer = true;
        self.actions_in_flight.push_back(WalletAction::StakeToFinalizer(amount, target_finalizer));
    }

    pub fn unstake_from_finalizer(&mut self, bond_key: BondKey) {
        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::UnstakeFromFinalizer(id) if id.eq(&bond_key) => true, _ => false }).count() != 0 {
            return;
        }
        self.actions_in_flight.push_back(WalletAction::UnstakeFromFinalizer(bond_key));
    }

    /// Queue a conversion of `amount` zats of this node's finalizer rewards into a new
    /// bond. Shares `waiting_for_stake_to_finalizer` with staking: both build into the
    /// same proposed-stake slot.
    pub fn convert_finalizer_reward(&mut self, amount: u64) {
        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::ConvertFinalizerReward(_) => true, _ => false }).count() != 0 {
            return;
        }
        self.waiting_for_stake_to_finalizer = true;
        self.actions_in_flight.push_back(WalletAction::ConvertFinalizerReward(Zatoshis::from_u64(amount).expect("Invalid amount given to convert_finalizer_reward")));
    }

    pub fn redelegate_bond(&mut self, bond_key: BondKey, new_target: bft::FinalizerAddress) {
        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::RedelegateBond(id, _to) if id.eq(&bond_key) => true, _ => false }).count() != 0 {
            return;
        }
        self.actions_in_flight.push_back(WalletAction::RedelegateBond(bond_key, new_target));
    }

    pub fn claim_bond(&mut self, bond_key: BondKey) {
        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::ClaimBond(id) if id.eq(&bond_key) => true, _ => false }).count() != 0 {
            return;
        }
        self.actions_in_flight.push_back(WalletAction::ClaimBond(bond_key));
    }

    /// `address` comes from `decode_send_address`, so the wallet loop only has to build the spend.
    pub fn send_to_address(&mut self, address: UnifiedAddress, amount: u64) {
        self.send_error.clear();

        if self.actions_in_flight.iter().filter(|a| match a {
            WalletAction::SendToAddress(addr, amt) if amt.into_u64() == amount && addr.eq(&address) => true,
            _ => false
        }).count() != 0 {
            return;
        }

        self.waiting_for_send = true;
        self.actions_in_flight.push_back(WalletAction::SendToAddress(address, Zatoshis::from_u64(amount).expect("send amounts are the GUI's fixed buttons, all far below MAX_MONEY")));
    }
}

/// The one rule for "a finalizer address this wallet can stake to", shared by the GUI and the RPC:
/// a zfinv2 address in the node's network's text form whose stamp passes on the node's chain
/// ([WalletState::chain]). The reason it fails is for the GUI to show under the pasted address.
pub fn decode_finalizer_address(text: &str, chain: &NodeChain) -> Result<bft::FinalizerAddress, String> {
    bft::FinalizerAddress::decode(text.trim(), chain.network, &chain.id).map_err(|error| format!("Not a finalizer address: {error}."))
}

/// A hot-key certificate given as the hex of its bytes, refused unless it checks on the node's
/// chain: publishing one that consensus refuses would only cost the fee.
pub fn decode_hot_key_certificate(hex_text: &str, chain: &NodeChain) -> Result<bft::hot_key::HotKeyCertificate, String> {
    let bytes = hex::decode(hex_text.trim()).map_err(|error| format!("Not a hot-key certificate: not hex ({error})."))?;
    let certificate = bft::hot_key::HotKeyCertificate::from_bytes(&bytes).ok_or_else(|| "Not a hot-key certificate: its bytes do not parse.".to_string())?;
    certificate.check(&chain.id).map_err(|error| format!("The hot-key certificate does not check on this chain: {error}."))?;
    Ok(certificate)
}

/// A finalizer address's text form on the node's network, as the node writes it.
pub fn finalizer_address_text(address: &bft::FinalizerAddress, network: NetworkType) -> String {
    address.encode(network)
}

/// The one rule for "an address this wallet can send to", shared by the GUI and the RPC send:
/// a unified address for the wallet's network that carries an Ironwood (Orchard) receiver.
/// Each way of failing gets its own reason, because the GUI shows it under the pasted address.
pub fn decode_send_address(address: &str) -> Result<UnifiedAddress, String> {
    use zcash_address::{ConversionError, ZcashAddress};
    use zcash_client_backend::address::Address;

    let network = TEST_NETWORK.network_type(); // @todo: the wallet loop is hard-wired to TEST_NETWORK too

    let zaddr = match ZcashAddress::try_from_encoded(address) {
        Ok(zaddr) => zaddr,
        Err(_) => {
            for net in [NetworkType::Main, NetworkType::Test, NetworkType::Regtest] {
                if address.to_ascii_lowercase().starts_with(&format!("{}1", bft::address::finalizer_address_prefix(net))) {
                    return Err("This is a finalizer address, not a payment address".to_string());
                }
                if address.starts_with(&format!("{}1", zcash_address::constants::hrp_unified_address(net))) {
                    return Err("Unified address is damaged or incomplete, copy it again".to_string());
                }
            }
            return Err("Not a Zcash address".to_string());
        }
    };

    match zaddr.convert_if_network::<Address>(network) {
        Ok(Address::Unified(ua)) => {
            if ua.orchard().is_none() {
                return Err("Unified address has no Ironwood receiver".to_string());
            }
            Ok(*ua)
        }
        Ok(Address::Transparent(_)) => Err("Transparent addresses are not supported, use a unified address".to_string()),
        Ok(Address::Sapling(_)) => Err("Sapling addresses are not supported, use a unified address".to_string()),
        Ok(Address::Tex(_)) => Err("TEX addresses are not supported, use a unified address".to_string()),
        Err(ConversionError::IncorrectNetwork { actual, .. }) => {
            let actual = match actual {
                NetworkType::Main => "mainnet",
                NetworkType::Test => "testnet",
                NetworkType::Regtest => "regtest",
            };
            Err(format!("This is a {actual} address, this wallet is on testnet"))
        }
        Err(ConversionError::Unsupported(_)) => Err("This address type is not supported, use a unified address".to_string()),
        Err(ConversionError::User(err)) => Err(format!("Invalid unified address: {err}")),
    }
}

pub fn blocks_str(n: u32) -> String {
    format!("{n} block{}", if n == 1 { "" } else { "s" })
}

pub fn str_from_ctaz(val: u64) -> String {
    let full = val / 100_000_000;
    let part = val % 100_000_000;
    let mut part_str = format!("{:08}", part);
    if part_str.len() > 5 {
        part_str = part_str[..5].to_string();
    }
    let trim_part = part_str.trim_end_matches("0");
    format!("{full}.{}", &part_str[..trim_part.len().max(3)])
}

enum TxOutput {
    // TODO: bool "allow fee deduction from here"
    Transparent {
        dst: TransparentAddress,
        zats: Zatoshis,
    },
    // TODO: sprout, sapling?
    Ironwood {
        ovk: Option<orchard::keys::OutgoingViewingKey>,
        dst: orchard::Address,
        zats: Zatoshis,
        memo: MemoBytes,
    }
}

struct TxOptions<'a> {
    src_pools: &'a [TxPool<'a>], // in descending preference order
    staking_action: Option<StakingAction>,
    staking_signing_key: Option<BondSigningKey>,
}
impl<'a> TxOptions<'a> {
    // TODO: reconsider
    // pub const DEFAULT_SRC_POOLS: [TxPool; 2] = [TxPool::Sapling, TxPool::Ironwood];
    // pub const DEFAULT_SRC_POOLS: [TxPool; 1] = [TxPool::Ironwood];
}
impl<'a> Default for TxOptions<'a> {
    fn default() -> Self {
        Self {
            // TODO: does a default anchor make sense for shielded pools?
            src_pools: &[], //TxOptions::DEFAULT_SRC_POOLS,
            staking_action: None,
            staking_signing_key: None,
        }
    }
}

pub enum TxPool<'a> {
    Transparent,
    // Sprout,
    // Sapling,
    // Orchard(orchard::Anchor),
    Ironwood(&'a OrchardShardTree),
}

/// 32 bytes from the OS's secure random source.
pub(crate) fn os_random_bytes() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    SysRng.try_fill_bytes(&mut bytes).expect("the OS random source works");
    bytes
}

fn bond_key_of(usk: &UnifiedSpendingKey) -> Result<&BondSpendingKey, String> {
    usk.bond().ok_or_else(|| "This wallet's spending key has no bond key.".to_string())
}

/// Whether `action` creates a bond that `bond_sk` holds: its detection tag is the account's tag of
/// the bond, and the key the account derives from the action's terms is the bond's key. The tag is
/// one hash and turns every other account's bond away; the key, which takes tens of milliseconds,
/// is made only for a bond whose tag matches. The tag alone does not suffice: whoever holds the
/// account's bond viewing key can tag a bond key of their own with it.
fn holds_bond(bond_sk: &BondSpendingKey, action: &StakingAction) -> bool {
    match (action.bond_terms(), action.bond_tag(), action.bond_key()) {
        (Some((target, amount_zats, bond_salt)), Some(tag), Some(bond_key)) => bond_sk.recover_signing_key(&target, amount_zats, &bond_salt, bond_key, &tag).is_some(),
        _ => false,
    }
}

/// The key of the bond that converts `amount_zats` of `finalizer`'s rewards under `bond_salt`.
fn conversion_bond_key(usk: &UnifiedSpendingKey, finalizer: PubKeyID, amount_zats: u64, bond_salt: &BondSalt) -> Result<(BondSigningKey, BondKey), String> {
    let signing_key = bond_key_of(usk)?.derive_signing_key(&finalizer.0, amount_zats, bond_salt);
    let bond_key = signing_key.public_key();
    Ok((signing_key, bond_key))
}

fn transparent_keys_from_usk(usk: &UnifiedSpendingKey, index: u32) -> Option<(secp256k1::PublicKey, secp256k1::SecretKey)> {
    let transparent = usk.transparent()?;
    let account_pubkey = transparent.to_account_pubkey();
    let child_index = NonHardenedChildIndex::const_from_index(index);
    let address_pubkey = account_pubkey.derive_address_pubkey(TransparentKeyScope::EXTERNAL, child_index).ok()?;
    let address_privkey = transparent.derive_external_secret_key(child_index).ok()?;
    Some((address_pubkey, address_privkey))
}


pub fn p2sh_from_p2pkh(p2pkh: &TransparentAddress) -> (TransparentAddress, [u8; 25]) {
    use sha2::Digest;

    // REF: copied from zebra-chain/src/transparent/opcodes.rs
    // Opcodes used to generate P2SH scripts.
    const OP_EQUAL: u8 = 0x87;
    const OP_HASH_160: u8 = 0xa9;
    const OP_PUSH_20_BYTES: u8 = 0x14;
    // Additional opcodes used to generate P2PKH scripts.
    const OP_DUP: u8 = 0x76;
    const OP_EQUAL_VERIFY: u8 = 0x88;
    const OP_CHECK_SIG: u8 = 0xac;

    let TransparentAddress::PublicKeyHash(pubkey_hash) = p2pkh else {
        panic!("expects P2PKH as input");
    };

    let mut redeem_script = [0u8; 25];
    redeem_script[0..3].copy_from_slice(&[
        OP_DUP,
        OP_HASH_160,
        OP_PUSH_20_BYTES,
    ]);
    redeem_script[3..23].copy_from_slice(&pubkey_hash[..]);
    redeem_script[23..25].copy_from_slice(&[
        OP_EQUAL_VERIFY,
        OP_CHECK_SIG
    ]);

    let script_hash = ripemd::Ripemd160::digest(sha2::Sha256::digest(&redeem_script));
    let t_addr = TransparentAddress::ScriptHash(script_hash.into());

    (t_addr, redeem_script)
}

pub fn p2pkh_from_ufvk(ufvk: &UnifiedFullViewingKey, index: u32) -> Option<TransparentAddress> {
    let account_pubkey: &zcash_keys::keys::transparent::AccountPubKey = ufvk.transparent()?;
    let child_index = NonHardenedChildIndex::const_from_index(index);
    let address_pubkey: secp256k1::PublicKey = account_pubkey.derive_address_pubkey(TransparentKeyScope::EXTERNAL, child_index).ok()?;
    let p2pkh = TransparentAddress::from_pubkey(&address_pubkey);
    Some(p2pkh)
}

pub fn addrs_from_ufvk(ufvk: &UnifiedFullViewingKey, index: u32) -> Option<(TransparentAddress, TransparentAddress, UnifiedAddress)> {
    // NOTE: the wallet auto-increments the child index so this isn't recognized
    let (ua, di_) = ufvk.find_address(orchard::keys::DiversifierIndex::new(), UnifiedAddressRequest::ORCHARD).ok()?;
    let t_addr = p2pkh_from_ufvk(ufvk, index)?;
    let p2sh   = p2sh_from_p2pkh(&t_addr).0;
    Some((t_addr, p2sh, ua))
}

fn addrs_from_account(account: &ManualAccount, index: u32) -> Option<(TransparentAddress, TransparentAddress, UnifiedAddress)> {
    addrs_from_ufvk(&account.ufvk, index)
}

fn update_insert_i(txs: &[WalletTx], insert_i: &mut usize, block_h: BlockHeight) {
    // put at the *end* of txs at the same height
    // i.e. primarily sorted by mined height, secondarily by discovered_time
    *insert_i += txs[*insert_i..].partition_point(|tx| tx.h <= block_h);
}

fn update_with_tx(wallet: &mut ManualWallet, mut new_tx: WalletTx, insert_i: &mut usize) {
    if AUDIT_TXS { wallet.audit_tx(&new_tx); } // pre-edit

    let txid = new_tx.txid;
    // find if there's an existing height/transaction for this txid
    let new_totals = new_tx.totals(false);
    // `read_full_tx` leaves a staking action on a transaction only if the action is ours.
    if (new_totals.spent_note_count == 0 &&
        new_totals.recv_note_count == 0 &&
        new_totals.sent_note_count == 0 &&
        new_tx.staking_action.is_none())
    {
        // not our transaction; ignore
        return;
    }
    // TODO: more specifics on the staking action check
    // debug_assert!(new_totals.sent_zats == Zatoshis::const_from_u64(0) || new_totals.sent_zats < new_totals.spent_zats, "must spend for send");
    if !(new_totals.sent_zats == Zatoshis::const_from_u64(0) || new_totals.sent_zats < new_totals.spent_zats) {
        tracing::error!(name: "wallet.missing_spend", "TX ERROR: no spend seen for send {new_totals:?}")
    }

    if tracing::enabled!(tracing::Level::DEBUG) && new_tx.is_coinbase {
        let all = new_tx.totals(true);
        if all.recv_zats.into_u64() > 10 * 100_000_000 {
            tracing::debug!(name: "wallet.unexpected_coinbase", txid = %new_tx.txid);
        }
    }

    if let Some(tx_h) = wallet.tx_h_map.get_mut(&txid) {
        if let Some(tx_i) = tx_h_position(&wallet.txs, *tx_h, &txid) {
            let old_tx = &wallet.txs[tx_i];
            if old_tx != &new_tx {
                if new_tx.h >= BlockHeight::MEMPOOL && old_tx.h.is_in_block() && old_tx.is_on_bc() {
                    // NOTE: mempool fetch is not synced to chain reading
                    tracing::debug!(name: "wallet.transaction_known", "transient tx already in best chain; skipping");
                    return;
                }

                tracing::debug!(name: "wallet.transaction_updated", wallet = wallet.name, %txid, previous_height = %old_tx.h, height = %new_tx.h);
                // println!("{} wallet updated existing transaction {txid} {old_tx:?} => {new_tx:?}", wallet.name);

                // leave the tx-parts from the components not provided here
                if (new_tx.part_flags & TxParts::TRANSPARENT) == 0 {
                    new_tx.parts[WalletTxPart::TRANSPARENT] = old_tx.parts[WalletTxPart::TRANSPARENT];
                }
                if (new_tx.part_flags & TxParts::SHIELDED_RECV) == 0 {
                    new_tx.parts[WalletTxPart::SHIELDED].recv_note_count = old_tx.parts[WalletTxPart::SHIELDED].recv_note_count;
                    new_tx.parts[WalletTxPart::SHIELDED].recv_zats = old_tx.parts[WalletTxPart::SHIELDED].recv_zats;
                }
                if (new_tx.part_flags & TxParts::SHIELDED_SENT) == 0 {
                    // The compact-block scan only declares SHIELDED_RECV, but it does detect our
                    // spends (nullifier match); don't let the old record clobber those.
                    if new_tx.parts[WalletTxPart::SHIELDED].spent_note_count == 0 {
                        new_tx.parts[WalletTxPart::SHIELDED].spent_note_count = old_tx.parts[WalletTxPart::SHIELDED].spent_note_count;
                        new_tx.parts[WalletTxPart::SHIELDED].spent_zats       = old_tx.parts[WalletTxPart::SHIELDED].spent_zats;
                    }
                    new_tx.parts[WalletTxPart::SHIELDED].sent_note_count  = old_tx.parts[WalletTxPart::SHIELDED].sent_note_count;
                    new_tx.parts[WalletTxPart::SHIELDED].sent_zats        = old_tx.parts[WalletTxPart::SHIELDED].sent_zats;
                }
                if (new_tx.part_flags & TxParts::MEMO) == 0 {
                    new_tx.memo_count = old_tx.memo_count;
                    new_tx.memo       = old_tx.memo;
                }
                if (new_tx.part_flags & TxParts::STAKING_ACTION) == 0 {
                    new_tx.staking_action = old_tx.staking_action.clone();
                }

                // // if "shielding", we only see the incoming part in the compact blocks
                // if (components == (1 << WalletTxPart::SHIELDED) &&
                //     new_tx.parts[WalletTxPart::TRANSPARENT].spent_note_count > 0 &&
                //     new_tx.parts[WalletTxPart::SHIELDED].sent_note_count == 0)
                // {
                //     new_tx.parts[WalletTxPart::SHIELDED].sent_note_count = new_tx.parts[WalletTxPart::SHIELDED].recv_note_count;
                //     new_tx.parts[WalletTxPart::SHIELDED].sent_zats = new_tx.parts[WalletTxPart::SHIELDED].recv_zats;
                // }

                new_tx.part_flags |= old_tx.part_flags;
            }

            if tx_i < *insert_i {
                *insert_i -= 1;
            }
            wallet.txs.remove(tx_i);
        } else {
            // The map and the vector disagree; leaving the orphan in place would duplicate
            // the tx (and the orphan could never be found again).
            tracing::error!(name: "wallet.transaction_missing", %txid, height = ?tx_h);
            let mut orphan_i = None;
            for (i, tx) in wallet.txs.iter().enumerate() {
                if tx.txid == txid {
                    orphan_i = Some(i);
                    break;
                }
            }
            if let Some(tx_i) = orphan_i {
                tracing::warn!(name: "wallet.transaction_height_corrected", %txid, height = %wallet.txs[tx_i].h);
                if tx_i < *insert_i {
                    *insert_i -= 1;
                }
                wallet.txs.remove(tx_i);
            }
        }
        *tx_h = new_tx.h;
    } else {
        wallet.tx_h_map.insert(txid, new_tx.h);
        tracing::debug!(name: "wallet.transaction_inserted", wallet = wallet.name, %txid, height = %new_tx.h);
    }

    if AUDIT_TXS { wallet.audit_tx(&new_tx); } // post-edit
    wallet.txs.insert(*insert_i, new_tx);
    *insert_i += 1;

    if AUDIT_TXS { wallet.audit_txs(); }
}

fn to_zats_or_dump_err(src: &str, z: u64) -> Option<Zatoshis> {
    match Zatoshis::from_u64(z) {
        Ok(zats) => Some(zats),
        Err(err) => {
            tracing::error!(name: "wallet.invalid_amount", "{src} error: couldn't convert {z} to Zatoshis: {err:?}");
            None
        }
    }
}

const EMPTY_MEMO_BYTES: [u8; 512] = {
    let mut bytes = [0; 512];
    bytes[0] = 0xf6;
    bytes
};
fn memo_is_empty(memo_bytes: &[u8; 512]) -> bool {
    memo_bytes[0] == 0xf6
}

#[derive(Clone, Debug)]
pub struct ManualAccount {
    // NOTE: this is per account so that you can scan historically for e.g. a new transparent address
    // without losing all the rest of your info
    // (if you add a new account with an earlier birthday, everything from then forward has to be rescanned)
    pub fully_detected_h: BlockHeight,
    pub fully_decoded_h: BlockHeight,
    pub ufvk: UnifiedFullViewingKey,
    /// Tells our bonds from everyone else's: a viewing key can't, as nothing public ties a bond's
    /// key to the account that derived it.
    pub bond_sk: Option<BondSpendingKey>,
    pub birthday: BlockHeight,
    pub balance_changes: Vec<(BlockHeight, data_api::AccountBalance)>, // TODO: account for mempool

    // unspent: sorted by recv height
    // ALT: store stxos by both recv & spend height
    // ALT: hashmap txo to both heights
    // ALT: utxos & stxos just store (height, index into recv_txos) (careful with stability)
    pub recv_txos: Vec<Txo>,
    pub utxos: Vec<Txo>,
    // TODO: handle partial spends i.e. spend created locally but not seen in block
    // spent: sorted by spend height
    pub stxos: Vec<Txo>,

    pub recv_orchard_notes: Vec<OrchardNote>,
    pub unspent_orchard_notes: Vec<OrchardNote>,
    pub spent_orchard_notes: Vec<OrchardNote>,
}

#[cfg(debug_assertions)]
pub struct NoteLog(Option<HashMap<(TxId, &'static str), Vec<DevNoteAction>>>, u64);

#[cfg(debug_assertions)]
impl NoteLog {
    pub fn get_expected<'a>(&'a mut self, wallet_name: &'static str, txid: &TxId, action: &str) -> Option<(&'a mut Vec<DevNoteAction>, u64)> {
        if self.0.is_none() {
            self.0 = Some(HashMap::new());
        }

        let seq = self.1;
        self.1 += 1;
        if let Some(log) = self.0.as_mut().unwrap().get_mut(&(*txid, wallet_name)) {
            Some((log, seq))
        } else {
            tracing::error!(name: "wallet.note_transaction_missing", action, %txid, "Missing transaction for note operation");
            None
        }
    }

    pub fn get_or_new<'a>(&'a mut self, wallet_name: &'static str, txid: &TxId, action: &str) -> (&'a mut Vec<DevNoteAction>, u64) {
        if self.0.is_none() {
            self.0 = Some(HashMap::new());
        }

        let seq = self.1;
        self.1 += 1;
        let log = self.0.as_mut().unwrap().entry((*txid, wallet_name)).or_insert(Vec::new());
        (log, seq)
    }
}

#[cfg(debug_assertions)]
static NOTE_LOG: Mutex<NoteLog> = Mutex::new(NoteLog(None, 0));

#[derive(Clone, Debug)]
pub struct ManualStream {
    pub account_id: usize,
    pub sync_h: BlockHeight,
    pub t_addr: TransparentAddress, // TODO: other pools
}


// NOTE: WalletDb doesn't store spending key, so we'll do the same here...
#[derive(Clone, Debug)]
pub struct ManualWallet {
    pub name: &'static str,
    pub accounts: Vec<ManualAccount>,
    pub strms: Vec<ManualStream>,
    pub chain_tip_h: BlockHeight, // network tip as reported by the light server
    pub sync_h: BlockHeight,      // last block scanned into this wallet; lags chain_tip_h while catching up
    /// The node's and the wallet's consensus branch IDs at the node's tip, while they disagree.
    pub branch_mismatch: Option<(u32, u32)>,
    // TODO: change type
    // TODO: to avoid nested variably-sized data, we could split these into actions that are
    // txid-linked, then reconstruct on request
    /// sorted by (h, discovery_time)
    pub txs: Vec<WalletTx>,
    pub tx_h_map: HashMap<TxId, BlockHeight>, // NOTE: not a direct index because txs get inserted
    // data_api has max_scanned in case they're scanned out of order
    // pub next_sapling_subtree_index: u64,
    // pub next_orchard_subtree_index: u64,

    // TODO: have a finalized balance etc and everything above that be a single volatile system

    // TODO: tiered tx definitiveness:
    // - local-only
    // - sent to lightwallet_server
    // - seen in mempool
    // - any best-chain block
    // - best-chain block confirmed by N
    // - finalized block

    pub seen_bond_values: HashMap<BondKey, u64>,
    /// The bond txids the node last reported, so an action spends the right bond txid even
    /// when another wallet holding the bond's key acted on it.
    pub seen_bond_txids: HashMap<BondKey, TxId>,
    pub care_about_bonds: Vec<BondKey>,
    /// Our bonds that the node last said it has no record of, each true once it counts as burned
    /// ([ManualWallet::bond_record_missing]).
    pub missing_bonds: HashMap<BondKey, bool>,
    pub sent_txs: HashMap<TxId, SentTx>,
    /// Includes preparations not yet proved; refreshed from live proposals every wallet round.
    pub reserved_orchard_nfs: Vec<orchard::note::Nullifier>,
}

/// A transaction this wallet sent, kept until it expires so it can be sent again if a reorg
/// drops the block that mined it.
#[derive(Clone, Debug)]
pub struct SentTx {
    pub data: Vec<u8>,
    pub expiry_h: Option<BlockHeight>,
    pub resent_h: BlockHeight,
    pub t_spends: Vec<OutPoint>,
    pub o_spends: Vec<orchard::note::Nullifier>,
}
// N.B. using some of the same API as WalletDb to allow smooth transition/comparison
impl ManualWallet {
    pub fn chain_height(&self)          -> BlockHeight { self.chain_tip_h }
    pub fn fully_detected_height(&self) -> BlockHeight {
        let mut h = BlockHeight::INVALID;
        for account in &self.accounts {
            h = h.min(account.fully_detected_h);
        }
        if h == BlockHeight::INVALID { BlockHeight(0) } else { h }
    }

    pub fn fully_decoded_height(&self) -> BlockHeight {
        let mut h = BlockHeight::INVALID;
        for account in &self.accounts {
            h = h.min(account.fully_decoded_h);
        }
        if h == BlockHeight::INVALID { BlockHeight(0) } else { h }
    }

    // TODO: confirmations_policy should be overridden by finalized height
    pub fn get_wallet_summary(&self, confirmations_policy: ConfirmationsPolicy) -> Result<Option<data_api::WalletSummary<usize>>, Infallible> {
        let mut account_balances = HashMap::with_capacity(self.accounts.len());
        for account_i in 0..self.accounts.len() {
            account_balances.insert(account_i, self.accounts[account_i].balance_changes.last().unwrap().1);
        }

        Ok(Some(data_api::WalletSummary::new(
            account_balances,
            LRZBlockHeight::from_u32(self.chain_tip_h.0),
            LRZBlockHeight::from_u32(self.fully_decoded_height().0), // TODO: fully_detected_height?
            // ignored:
            data_api::Progress::new(data_api::Ratio::new(0,0), None),
            0,// sapling subtree
            0,// orchard subtree
            0,// ironwood subtree
        )))
    }

    // TODO: always return full tx if created
    async fn send_built_tx<P: Parameters>(&mut self, network: P, client: &mut CompactTxStreamerClient<Channel>, wallet_tx: &mut WalletTx, tx: &Transaction) -> bool {
        let tz = Timer::scope_("send_built_tx", tracing::enabled!(tracing::Level::DEBUG));

        //-- EXPENSIVE NETWORK SEND
        // TODO: don't block, maybe return a future?
        // On failure the status keeps the stage it failed from (BUILT here: the GUI reads that
        // as "failed to send") and the record itself is pinned at the wallet's own synced
        // height. Not the network tip: that can be far above anything scanned, which floated
        // the entry above every real tx.
        let fail_stage = wallet_tx.h;
        let fail_h = self.sync_h;
        let mut raw_tx = RawTransaction{ data: Vec::new(), height: 0 };
        if let Err(err) = tx.write(&mut raw_tx.data) {
            tracing::error!(name: "wallet.serialization_failed", error = ?err);
            let err_buf = ErrBuf::from_str(&format!("couldn't serialize: {err:?}"));
            wallet_tx.status = TxStatus::HardFail(fail_stage, err_buf);
            wallet_tx.h = fail_h;
        } else {
            let tx_size = raw_tx.data.len();
            let data = raw_tx.data.clone();
            let mut res = lightwallet_rpc(client.send_transaction(raw_tx.clone())).await;
            // A node answers "verification cancelled" when a new tip resets its mempool while
            // the transaction is being verified, and "timeout waiting for verification result"
            // when verification outlasts its wait: neither judged the transaction, and on a fast
            // chain both are common. Send it again; a resend the node refuses as already held
            // (in its mempool, its verification queue or its chain) means it has the transaction.
            for _ in 0..3 {
                match &res {
                    Err(status) if matches!(status.message(), "verification cancelled" | "timeout waiting for verification result") => {}
                    _ => break,
                }
                tracing::info!(name: "wallet.send_retry", txid = %tx.txid(), reason = res.as_ref().err().map_or("", |s| s.message()));
                res = lightwallet_rpc(client.send_transaction(raw_tx.clone())).await;
                if let Err(status) = &res {
                    if matches!(status.message(), "transaction already exists in mempool or best chain"
                        | "transaction is already in the mempool or queued for verification") {
                        res = Ok(tonic::Response::new(SendResponse { error_code: 0, error_message: String::new() }));
                    }
                }
            }
            tracing::debug!(name: "wallet.send_completed", txid = %tx.txid(), size_bytes = tx_size);
            // Transport/gRPC failures come back as Err; a node *rejection* comes back as Ok
            // with a non-zero error_code (stock lightwalletd/zaino). The bundled zebrad server
            // maps rejections to a gRPC status instead and puts the txid in error_message on
            // success, so only error_code can be tested here.
            match res {
                Ok(resp) => {
                    let resp = resp.into_inner();
                    if resp.error_code == 0 {
                        wallet_tx.h = BlockHeight::SENT;
                        let expiry_h = BlockHeight::from(tx.expiry_height());
                        let t_spends = tx.transparent_bundle().map_or(Vec::new(), |bundle| bundle.vin().iter().map(|input| input.prevout().clone()).collect());
                        self.sent_txs.insert(tx.txid(), SentTx {
                            data,
                            expiry_h: if expiry_h.0 == 0 { None } else { Some(expiry_h) },
                            resent_h: BlockHeight::INVALID,
                            t_spends,
                            o_spends: [tx.orchard_bundle(), tx.ironwood_bundle()].into_iter().flatten()
                                .flat_map(|bundle| bundle.actions().iter().map(|action| *action.nullifier())).collect(),
                        });
                    } else {
                        tracing::warn!(name: "wallet.transaction_rejected", txid = %tx.txid(), code = resp.error_code, error = %resp.error_message);
                        let err_buf = ErrBuf::from_str(&format!("rejected ({}): {}", resp.error_code, resp.error_message));
                        wallet_tx.status = TxStatus::HardFail(fail_stage, err_buf);
                        wallet_tx.h = fail_h;
                    }
                }
                Err(status) => {
                    tracing::warn!(name: "wallet.transaction_send_failed", txid = %tx.txid(), error = %status);
                    wallet_tx.status = send_failure_status(fail_stage, &status);
                    wallet_tx.h = fail_h;
                }
            }
        }

        wallet_tx.is_on_bc()
    }

    async fn build_tx_from_prep_async<P: Parameters + Send + 'static>(network: P, prep: BuildPrep) -> Result<TxBuildResult, String> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        // These owned inputs are the entire worker state: no wallet/DB/client/runtime.
        let worker = std::thread::Builder::new().name("wallet-proof".to_string()).spawn(move || {
            let result = Self::build_tx_from_prep(network, prep);
            let _ = sender.send(result); // Cancellation intentionally discards the proof.
        }).expect("unable to start pure wallet proof worker");
        await_wallet_proof(receiver, worker).await
    }

    fn build_tx_from_prep<P: Parameters>(network: P, prep: BuildPrep) -> Result<TxBuildResult, String> {
        let tz = Timer::scope_("build_tx_from_prep", tracing::enabled!(tracing::Level::DEBUG));
        let BuildPrep{
            block_h, build_config,
            t_keys, s_keys, o_keys,
            t_inputs, t_outputs, o_inputs, o_outputs,
            staking_action, staking_signing_key,
        } = prep;

        let mut txb = TxBuilder::new(network, LRZBlockHeight::from_u32(block_h), build_config);

        // Upstream now takes the whole `TransparentInputInfo` (which already carries its
        // `SpendInfo`, P2PKH or P2SH) and is infallible: validation moved into
        // `TransparentInputInfo::from_parts`, which the caller has already been through.
        for t_input in t_inputs {
            txb.add_transparent_input(t_input);
        }

        for ProposedTransparentOutput{ dst, zats } in t_outputs {
            if let Err(err) = txb.add_transparent_output(&dst, zats) {
                return Err(format!("Could not construct transparent output: {err:?}"));
            }
        }

        for ProposedOrchardSpend{ fvk, note, witness_merkle_path } in o_inputs {
            if let Err(err) = txb.add_ironwood_spend::<zip317::FeeError>(fvk, note.note, witness_merkle_path) {
                return Err(format!("Could not construct orchard spend: {err:?}"));
            }
        }

        for ProposedOrchardOutput{ ovk, dst, zats, memo: spend_memo } in o_outputs {
            if let Err(err) = txb.add_ironwood_output::<zip317::FeeError>(ovk, dst, zats, spend_memo) {
                return Err(format!("Could not construct orchard output: {err:?}"));
            }
        }

        if let Some(staking_action) = staking_action {
            txb.put_staking_action(staking_action, staking_signing_key.map(|key| Box::new(key) as Box<dyn BondSigner>));
        }

        //-- VERY EXPENSIVE TX CREATION (PARTICULARLY IF SHIELDED OUTPUT)
        use rand_chacha::ChaCha20Rng;
        // bundled() re-parses the Sapling proving parameters; once per process is plenty
        static PROVER: OnceLock<LocalTxProver> = OnceLock::new();
        let prover = PROVER.get_or_init(LocalTxProver::bundled);
        let rng = ChaCha20Rng::from_seed(os_random_bytes());

        match txb.build(
            &t_keys,
            &NoPqKeys,
            &s_keys,
            &o_keys,
            rng,
            prover,
            prover,
            &zip317::FeeRule::standard(),
        ) {
            Ok(tx_res) => Ok(tx_res),

            Err(err) => {
                Err(format!("Transaction proof/build failed: {err:?}"))
            }
        }
    }


    // TODO: fee API (need to account for paying for fee forcing more notes, changing the fee)
    // TODO: allow one destination to have an empty value for "send the rest here" (this could be
    // change or normal recipient)
    pub fn send_zats_no_insert<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>, outputs: &[TxOutput],
        src_usk: &UnifiedSpendingKey, opts: &TxOptions<'_>
    ) -> Result<(), String>
    {
        if let Some((node_branch, wallet_branch)) = self.branch_mismatch {
            return Err(format!("tx build refused: the node is on consensus branch {node_branch:08x}, but the wallet's network parameters give {wallet_branch:08x}"));
        }

        let block_h = self.chain_tip_h.0 + 1;
        if opts.staking_action.is_some() {
            // The builder refuses this too, but only once the transaction is being proven.
            let staking_from_h = BranchId::Crosslink.height_bounds(&network).map(|(from_h, _)| u32::from(from_h));
            if staking_from_h.is_none_or(|from_h| block_h < from_h) {
                return Err(match staking_from_h {
                    Some(from_h) => format!("Staking starts at height {from_h}; the next block is {block_h}."),
                    None => "This network has no staking.".to_string(),
                });
            }
        }

        let account_id = 0;
        let account = &self.accounts[account_id];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        let (t_addr, p2sh, ua) = addrs_from_account(account, account_id.try_into().unwrap()).unwrap(); // @Hack
        let orchard_addr = ua.orchard().unwrap();

        tx.tx.account_id = account_id;

        //- CHECK SOURCES, FIND ANCHORS
        let (mut sapling_anchor, mut orchard_anchor) = (None, orchard::Anchor::empty_tree());
        let (mut has_transparent_src, mut has_orchard_src) = (false, false);
        let mut orchard_anchor_h = BlockHeight(0);

        for pool in opts.src_pools {
            match pool {
                TxPool::Transparent => {
                    if has_transparent_src {
                        tracing::error!(name: "wallet.source_pool_repeated", "build error: repeated transparent source pool (can only have 1)");
                        // ALT: ignore the latter ones?
                        return Err("Repeated source pool in transaction options.".to_string());
                    }
                    has_transparent_src = true;
                }

                TxPool::Ironwood(shardtree) => {
                    if has_orchard_src {
                        tracing::error!(name: "wallet.source_pool_repeated", "build error: repeated orchard source pool (can only have 1)");
                        // ALT: ignore the latter ones (maybe iff they have the same anchor)?
                        return Err("Repeated source pool in transaction options.".to_string());
                    }
                    has_orchard_src = true;
                    // TODO: balance:
                    // - up-to-date anchor (privacy)
                    // - not too close to tip (reduced probability of loss through reorg)
                    // - spendable note heights (must be higher than all needed)
                    //   - more notes needed if fees change -> change in anchor
                    // The newest block whose notes are spendable, so every spendable note has a
                    // witness here. Balances use the same rule, so what they report as spendable
                    // is exactly what this can spend.
                    orchard_anchor_h = self.confirmations_tip().sat_sub(SPENDABLE_CONFIRMATIONS - 1);
                    orchard_anchor = match shardtree.root_at_checkpoint_id(&orchard_anchor_h).expect("Infallible MemoryShardStore") {
                        Some(root) => orchard::Anchor::from(root),
                        None => {
                            return Err(format!("tx build: couldn't get anchor at {orchard_anchor_h:?}"));
                        }
                    }
                }
            }
        }

        //- KEYS/SIGNING
        let mut signing_set = TransparentSigningSet::new();
        let mut t_pubkey = None;
        if has_transparent_src {
            let Some((pubkey, privkey)) = transparent_keys_from_usk(&src_usk, 0) else {
                return Err(format!("tried to send from transparent source without available transparent keys"));
            };
            signing_set.add_key(privkey);
            t_pubkey = Some(pubkey);
        }

        let orchard_sk = src_usk.orchard().ok_or_else(|| "This wallet's spending key has no Ironwood key.".to_string())?;

        let mut prep = BuildPrep {
            build_config: BuildConfig::Standard {
                sapling_anchor,
                // Crosslink is Ironwood-native: from NU6.3 the Orchard pool mandates the
                // cross-address restriction (ZIP 229) and so can only hold wallet-controlled
                // change, while a coinbase Orchard bundle cannot be built at all. Every value
                // this wallet moves -- mining rewards, faucet payments, bonds --
                // therefore lives in the Ironwood pool, and no Orchard bundle is constructed.
                orchard_anchor: None,
                ironwood_anchor: Some(orchard_anchor),
                orchard_padding: BundlePadding::DEFAULT,
                ironwood_padding: BundlePadding::DEFAULT,
            },
            block_h,

            t_keys: signing_set,
            s_keys: vec![],
            o_keys: vec![orchard::keys::SpendAuthorizingKey::from(orchard_sk)],

            t_inputs: Vec::new(),
            t_outputs: Vec::new(),
            o_inputs: Vec::new(),
            o_outputs: Vec::new(),
            staking_action: None,
            staking_signing_key: None,
        };

        let mut txb = TxBuilder::new(
            network,
            LRZBlockHeight::from_u32(block_h),
            // `BuildConfig` gained the Ironwood anchor/padding fields and is no longer `Copy`.
            prep.build_config.clone(),
        );

        let (mut t, mut s, mut b) = (WalletTxPart::ZERO, WalletTxPart::ZERO, WalletTxPart::ZERO);

        //- OUTPUTS/SENDS
        // NOTE: staking actions are currently in-themselves free (piggy back on orchard)
        match opts.staking_action.clone() {
            None => (),

            Some(StakingAction::PublishHotKey(certificate)) => {
                tracing::debug!(name: "wallet.bond_action", action = "publish_hot_key", key_version = certificate.key_version);
            },

            Some(StakingAction::Create { amount_zats, .. }) => {
                b.sent(to_zats_or_dump_err("tx build: new bond", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                b.recv(to_zats_or_dump_err("tx build: new bond", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                tracing::debug!(name: "wallet.bond_action", action = "stake", %amount_zats);
            },

            Some(StakingAction::Unbond { .. }) => {
                // TODO: check it hasn't already been unstaked
                // no direct send - fee for transitioning between 2 pools we don't touch directly
                // TODO: (fallback to) pay for fee from bond?
                tracing::debug!(name: "wallet.bond_action", action = "unstake");
            },

            Some(StakingAction::Redelegate { .. }) => {
                // TODO: check it hasn't already been unstaked
                // no direct send - fee for transitioning between 2 pools we don't touch directly
                // TODO: (fallback to) pay for fee from bond?
                tracing::debug!(name: "wallet.bond_action", action = "redelegate");
            },

            Some(StakingAction::Withdraw { amount_zats, unique_pubkey, .. }) => {
                let bond_key = &unique_pubkey; // TODO is this always true?
                // TODO: check it hasn't already been unbonded
                let Some(bond_tx) = self.txs.iter().find(|t| t.staking_action.as_ref().filter(|s| s.kind() == StakingActionKind::Unbond).and_then(|s| s.bond_key()) == Some(*bond_key)) else {
                    tracing::warn!(name: "wallet.claimable_bond_missing", "Could not find bond {} that was ready to claim.", bond_key);
                    return Err("Could not find the unbonding action for this bond; it is not ready to claim.".to_string());
                };

                // fee comes from bond itself
                // TODO: does this now have the correct amount?
                b.spent(to_zats_or_dump_err("tx build: new bond", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                tracing::debug!(name: "wallet.bond_action", action = "withdraw", %amount_zats);
            },

            Some(StakingAction::ConvertFinalizerReward { amount_zats, .. }) => {
                b.recv(to_zats_or_dump_err("tx build: convert finalizer reward", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                tracing::debug!(name: "wallet.bond_action", action = "convert_finalizer_reward", %amount_zats);
            },
        }

        let staking_action = if let Some(staking_action) = opts.staking_action.clone() {
            txb.put_staking_action(staking_action.clone(), opts.staking_signing_key.clone().map(|key| Box::new(key) as Box<dyn BondSigner>));
            prep.staking_action = Some(staking_action.clone());
            prep.staking_signing_key = opts.staking_signing_key.clone();
            tx.tx.staking_action = Some(staking_action.clone());
            Some(staking_action)
        } else {
            None
        };

        for output in outputs {
            match output {
                &TxOutput::Transparent{ dst, zats } => {
                    t.sent(zats, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                    let is_to_me = t_addr_belongs_to_account(account, dst);
                    t.maybe_recv(is_to_me, zats, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;

                    if let Err(err) = txb.add_transparent_output(&dst, zats) {
                        return Err(format!("tx build error: {err:?}"));
                    }
                    prep.t_outputs.push(ProposedTransparentOutput{ dst, zats });
                    tracing::debug!(name: "wallet.output_added", pool = "transparent", amount_zats = zats.into_u64());
                }
                &TxOutput::Ironwood{ ref ovk, dst, zats, memo: ref note_memo } => {
                    s.sent(zats, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                    let is_to_me = (dst == *orchard_addr); // TODO: more comprehensive address matching
                    s.maybe_recv(is_to_me, zats, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;

                    tx.tx.memo_count += !memo_is_empty(note_memo.as_array()) as usize;
                    tx.tx.memo = *note_memo.as_array(); // TODO: handle multiple memos

                    if let Err(err) = txb.add_ironwood_output::<zip317::FeeError>(ovk.clone(), dst.clone(), zats, note_memo.clone()) {
                        return Err(format!("tx build error: {err:?}"));
                    }
                    prep.o_outputs.push(ProposedOrchardOutput{ ovk: ovk.clone(), dst: dst.clone(), zats, memo: note_memo.clone() });
                    tracing::debug!(name: "wallet.output_added", pool = "orchard", amount_zats = zats.into_u64());
                }
            }
        }



        //- SPENDS
        let target_send = t.sent_zats.into_u64() + s.sent_zats.into_u64() + b.sent_zats.into_u64();
        let mut total_spend = b.spent_zats.into_u64(); // TODO: maybe treat as WalletTxPart (but t actions are slightly distinct from spends...)
        // Every pool's spendable values, in the order the options prefer them. A pool with no
        // spending key spends nothing.
        let t_values = spendable_utxo_values(&account.utxos, &self.t_spends_in_flight(), BlockHeight(block_h));
        let o_values = if keys.orchard_fvk.is_some() { self.ironwood_values() } else { Vec::new() };
        let pools: Vec<(&[u64], usize)> = opts.src_pools.iter().map(|pool| match pool {
            TxPool::Transparent => (&t_values[..], MAX_TRANSPARENT_SPENDS),
            TxPool::Ironwood(_) => (&o_values[..], MAX_IRONWOOD_SPENDS),
        }).collect();
        let fee = |counts: &[usize]| {
            let (mut t_inputs, mut o_inputs) = (0, 0);
            for (pool, &n) in opts.src_pools.iter().zip(counts) {
                match pool { TxPool::Transparent => t_inputs += n, TxPool::Ironwood(_) => o_inputs += n }
            }
            // `spendable_utxo_values` passes over every coin but P2PKH ones. The change output is
            // priced in: it costs more only where the rest has too few Ironwood actions to pair it.
            let staking = prep.staking_action.is_some();
            let t_input = InputSize::Legacy(standard_p2pkh_input_size(tx_version(staking)));
            zip317_fee(std::iter::repeat(t_input).take(t_inputs), &prep.t_outputs, o_inputs, prep.o_outputs.len() + 1, staking)
                .ok().map(|fee| fee.into_u64())
        };
        let (picked, _) = pick_spends(&pools, total_spend, target_send, fee)
            .ok_or_else(|| "Could not calculate transaction fee.".to_string())?;

        // A failure below fails the whole build, not just this input, so the build spends exactly
        // what `pick_spends` picked, as the funding preview expects.
        for (pool, picked) in opts.src_pools.iter().zip(picked) {
            match pool {
                TxPool::Transparent => {
                    let t_pubkey = t_pubkey.expect("checked above");
                    for i in picked {
                        let utxo = &account.utxos[i];
                        // @P2SH: `spendable_utxo_values` passes over P2SH coins, so this is P2PKH.
                        let res = TransparentInputInfo::from_parts(
                            utxo.id.clone(),
                            utxo.txout(),
                            SpendInfo::P2pkh { pubkey: t_pubkey },
                        )
                        .map(|input| txb.add_transparent_input(input));
                        if let Err(err) = res {
                            return Err(format!("tx build: transparent/UTXO spend failed: {err:?}, {:?}", utxo.t_addr));
                        }
                        t.spent(utxo.value, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                        tracing::debug!(name: "wallet.spend_added", pool = "transparent", amount_zats = utxo.value.into_u64());

                        prep.t_inputs = txb.transparent_inputs().to_vec(); // ALT: do something *not* bad

                        total_spend += utxo.value.into_u64();
                    }
                }

                TxPool::Ironwood(tree) => {
                    let Some(fvk) = &keys.orchard_fvk else { continue; };
                    // determine the anchor height
                    // TODO: max this with tip_h - 10 or so
                    // let mut max_note_h = BlockHeight(0);
                    // let s_spend_z_check = 0;
                    // for note in &account.unspent_orchard_notes {
                    //     max_note_h = max_note_h.max(note.recv_h);
                    //     s_spend_z_check += note.note.value().inner();
                    //     if ((t_spend_z + s_spend_z_check) >= min_spend) {
                    //         break;
                    //     }
                    // }

                    for i in picked {
                        let note = account.unspent_orchard_notes[i];
                        let witness = match tree.witness_at_checkpoint_id(note.position, &orchard_anchor_h) {
                            // NOTE: presumably can fail from too-recent note
                            Ok(Some(witness)) => witness,
                            Ok(None) => {
                                return Err(format!("tx build: no orchard checkpoint exists at {orchard_anchor_h:?}"));
                            }
                            Err(err) => {
                                return Err(format!("tx build: orchard witness error: {err:?}"));
                            }
                        };
                        let merkle_path = orchard::tree::MerklePath::from(witness);
                        if let Err(err) = txb.add_ironwood_spend::<zip317::FeeError>(fvk.clone(), note.note, merkle_path.clone()) {
                            return Err(format!("tx build: orchard note spend failed: {err:?}"));
                        }
                        let note_val = note.note.value().inner();

                        s.spent(to_zats_or_dump_err("tx build orchard note", note_val).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                        tracing::debug!(name: "wallet.spend_added", pool = "orchard", amount_zats = %note_val);

                        prep.o_inputs.push(ProposedOrchardSpend{ fvk: fvk.clone(), note, witness_merkle_path: merkle_path });


                        total_spend   += note_val;
                    }
                }
            }
        }

        // The builder accepts only the exact fee, and a change output can raise it, so without
        // change the inputs must match one total exactly, and with it they must reach another.
        let no_change_spend = target_send + prep.fee_required().map_err(|_| "Could not calculate transaction fee.".to_string())?.into_u64();
        let min_spend = target_send + prep.fee_with_outputs(prep.o_outputs.len() + 1).map_err(|_| "Could not calculate transaction fee.".to_string())?.into_u64();
        let change = match total_spend.cmp(&min_spend) {
            _ if total_spend == no_change_spend => Zatoshis::ZERO,
            std::cmp::Ordering::Less => {
                let eligible = b.spent_zats.into_u64() + pools.iter()
                    .map(|&(values, _)| spend_order(values).iter().map(|&i| values[i]).sum::<u64>()).sum::<u64>();
                let arriving = if has_transparent_src { 0 } else { self.arriving_zats(BlockHeight(block_h)) };
                let maturing = if opts.src_pools.is_empty() { Vec::new() } else { maturing_coins(&account.utxos, BlockHeight(block_h)) };
                let waits = waits_for_maturing(target_send, min_spend, eligible, arriving, &maturing);
                if let Some(waits) = &waits {
                    tracing::warn!(name: "wallet.funds_maturing", "tx build error: {waits}");
                } else if prep.o_inputs.len() >= MAX_IRONWOOD_SPENDS || txb.transparent_inputs().len() >= MAX_TRANSPARENT_SPENDS {
                    tracing::warn!(name: "wallet.insufficient_funds", "tx build error: can't afford {min_spend} within {MAX_IRONWOOD_SPENDS} Ironwood and {MAX_TRANSPARENT_SPENDS} transparent inputs; only {total_spend} available from the largest; send a smaller amount to yourself first to merge notes");
                } else {
                    tracing::warn!(name: "wallet.insufficient_funds", "tx build error: can't afford {min_spend}; only {total_spend} available from given sources");
                }
                // The quote refuses an amount of zero, which is what an action that only pays its fee sends.
                let why = waits.or_else(|| if target_send > 0 { self.funding(target_send, opts.staking_action.is_some()).err() } else { None });
                return Err(why.map(|why| why.to_string()).unwrap_or_else(|| format!("Insufficient funds: need {min_spend} zats including fee; only {total_spend} available.")))
            }, // can't afford
            std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
                let change = to_zats_or_dump_err("tx build change", total_spend - min_spend).ok_or_else(|| "Amount is outside the monetary range.".to_string())?;
                let ovk = keys.orchard_ovk.ok_or_else(|| "Ironwood viewing keys are unavailable, so the transaction can't pay its change.".to_string())?;
                s.sent(change, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                s.recv(change, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                if let Err(err) = txb.add_ironwood_output::<zip317::FeeError>(Some(ovk.clone()), orchard_addr.clone(), change, MemoBytes::empty()) {
                    return Err(format!("tx build: failed to add change: {err:?}"));
                };
                prep.o_outputs.push(ProposedOrchardOutput{ ovk: Some(ovk), dst: orchard_addr.clone(), zats: change, memo: MemoBytes::empty() });
                tracing::debug!(name: "wallet.change_added", pool = "orchard", amount_zats = change.into_u64());
                change
            }
        };

        // A fee the builder disagrees with fails the build, so refuse here, before the notes are
        // reserved and the send shows as under way.
        let builder_fee = txb.get_fee(&zip317::FeeRule::standard()).map_err(|_| "Could not calculate transaction fee.".to_string())?.into_u64();
        let paid_fee = total_spend - target_send - change.into_u64();
        if paid_fee != builder_fee {
            tracing::error!(name: "wallet.fee_mismatch", paid_fee, builder_fee, "The prepared transaction pays a fee the builder refuses.");
            return Err(format!("The wallet prepared a fee of {paid_fee} zats, but the transaction needs exactly {builder_fee}."));
        }

        tx.tx = WalletTx {
            part_flags: TxParts::FULL_TX,
            parts: [t, s],
            h: BlockHeight::PROPOSED,
            status: TxStatus::OnBc,
            ..tx.tx.clone()
        };
        tx.prep = Some(prep);
        self.reserved_orchard_nfs.extend(tx.prep.as_ref().unwrap().o_inputs.iter().map(|spend| spend.note.nf));
        Ok(())
    }

    pub fn send_zats<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>, outputs: &[TxOutput],
        src_usk: &UnifiedSpendingKey, opts: &TxOptions<'_>
    ) -> Result<(), String>
    {
        let res = self.send_zats_no_insert(network, tx, client, outputs, src_usk, opts);
        // let mut insert_i = 0;
        // update_insert_i(&self.txs, &mut insert_i, tx.tx.h);
        // update_with_tx(self, tx.tx, &mut insert_i);
        res
    }

    // NOTE: because we get 2 grace actions, we don't need to try and special-case getting all
    // change outputs within a single output, although that might be better for later note use...
    pub fn shield_transparent_zats<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, min_zats_to_shield: u64, orchard_tree: &OrchardShardTree,
        memo: MemoBytes
    ) -> Result<(), String>
    {
        let tz = Timer::scope("shield_transparent_zats");
        let account = &self.accounts[0];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        let (_t_addr, _p2sh, ua) = addrs_from_account(account, 0).unwrap(); // @Hack
        if let (Some(ovk), Some(&dst)) = (keys.orchard_ovk, ua.orchard()) {
            let zats = to_zats_or_dump_err("shielding zats", min_zats_to_shield).ok_or_else(|| "Amount exceeds monetary range.".to_string())?;
            let out = &[TxOutput::Ironwood{ ovk: Some(ovk), dst, zats, memo }];
            let opts = &TxOptions{ src_pools: &[TxPool::Transparent], ..TxOptions::default() };
            self.send_zats(network, tx, client, out, src_usk, opts)
        } else {
            Err("Ironwood spending keys or self address are unavailable.".to_string())
        }
    }

    pub fn send_ironwood_to_ironwood_zats<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, exact_amount_to_send: u64, orchard_tree: &OrchardShardTree, dst: orchard::Address,
        memo: MemoBytes
    ) -> Result<(), String>
    {
        let tz = Timer::scope("send_ironwood_to_ironwood_zats");
        let account = &self.accounts[0];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        if let Some(ovk) = keys.orchard_ovk {
            let zats = to_zats_or_dump_err("shielding zats", exact_amount_to_send).ok_or_else(|| "Amount exceeds monetary range.".to_string())?;
            let out = &[TxOutput::Ironwood{ ovk: Some(ovk), dst, zats, memo }];
            let opts = &TxOptions{ src_pools: &[TxPool::Ironwood(orchard_tree)], ..TxOptions::default() };
            self.send_zats(network, tx, client, out, src_usk, opts)
        } else {
            Err("Ironwood spending keys or self address are unavailable.".to_string())
        }
    }


    pub fn merge_ironwood_notes<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, tree: &OrchardShardTree,
    ) -> Result<(), String> {
        let values = self.ironwood_values();
        let picked = most_spends(&values, MAX_IRONWOOD_SPENDS);
        let count = picked.len();
        if count < 2 { return Err("Merge requires at least two eligible confirmed notes.".to_string()); }
        let total: u64 = picked.iter().map(|&i| values[i]).sum();
        let fee = ironwood_fee(count, false);
        let amount = total.checked_sub(fee).filter(|&amount| amount > marginal_fee())
            .ok_or_else(|| "Merge output would be dust after paying the fee.".to_string())?;
        let account = &self.accounts[0];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        let (_, _, ua) = addrs_from_account(account, 0).ok_or_else(|| "Self address is unavailable.".to_string())?;
        let dst = *ua.orchard().ok_or_else(|| "Ironwood self address is unavailable.".to_string())?;
        let output = TxOutput::Ironwood { ovk: keys.orchard_ovk, dst,
            zats: Zatoshis::from_u64(amount).map_err(|_| "Merge amount exceeds monetary range.".to_string())?, memo: MemoBytes::empty() };
        self.send_zats_no_insert(network, tx, client, &[output], src_usk,
            &TxOptions { src_pools: &[TxPool::Ironwood(tree)], ..TxOptions::default() })?;
        debug_assert_eq!(tx.prep.as_ref().unwrap().o_inputs.len(), count);
        debug_assert_eq!(tx.prep.as_ref().unwrap().o_outputs.len(), 1);
        Ok(())
    }

    /// The signing key for one of our bonds, recovered from the action that created it
    /// (Create or Convert) in our history. The scan makes the key to take the bond and keeps only
    /// the action, so the key is made again here, when the wallet signs for the bond.
    fn bond_signing_key(&self, bond_key: BondKey, bond_sk: &BondSpendingKey) -> Result<BondSigningKey, String> {
        for wallet_tx in &self.txs {
            let Some(action) = &wallet_tx.staking_action else { continue; };
            let (Some((target_finalizer, amount_zats, bond_salt)), Some(tag)) = (action.bond_terms(), action.bond_tag()) else { continue; };
            if action.bond_key() != Some(bond_key) {
                continue;
            }
            return bond_sk.recover_signing_key(&target_finalizer, amount_zats, &bond_salt, bond_key, &tag).ok_or_else(|| format!("Signing key for bond {bond_key} could not be recovered."));
        }
        Err(format!("Could not find the create action for bond {bond_key}; this wallet does not have its signing key."))
    }

    /// Moves `amount_zats` of a finalizer's earned commission into a new bond we own,
    /// targeting that same finalizer, whose node signs the authorization.
    pub fn convert_finalizer_reward_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, amount_zats: u64, finalizer_key: &dyn FinalizerSigner,
    ) -> Result<(), String>
    {
        let finalizer = finalizer_key.finalizer()?;
        self.convert_authorized_finalizer_reward_using_ironwood(network, tx, client, src_usk, orchard_tree, amount_zats, finalizer,
            BondSalt(os_random_bytes()), |bond_key| finalizer_key.sign_reward_conversion(bond_key, amount_zats))
    }

    /// Moves `amount_zats` of `finalizer`'s earned commission into a new bond we own, targeting
    /// that same finalizer. `authorize` gives the finalizer's last conversion and its hot key's
    /// signature for the bond key it is passed. The bond key is derived exactly like a Create's so
    /// `bond_signing_key` recovers it later from the mined action.
    pub fn convert_authorized_finalizer_reward_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, amount_zats: u64, finalizer: bft::PubKeyID,
        bond_salt: BondSalt, authorize: impl FnOnce(&BondKey) -> Result<(TxId, bft::scheme::TaggedSignature), String>,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("convert_finalizer_reward_using_ironwood");
        let (signing_key, unique_pubkey) = conversion_bond_key(src_usk, finalizer, amount_zats, &bond_salt)?;
        // Consensus checks the signature against the finalizer's current hot key and last
        // conversion, which only the chain knows.
        let (last_conversion, finalizer_signature) = authorize(&unique_pubkey)?;

        let opts = &TxOptions{
            src_pools: &[TxPool::Ironwood(orchard_tree)],
            staking_action: Some(StakingAction::ConvertFinalizerReward {
                unique_pubkey,
                signature: None,
                bond_salt,
                tag: bond_key_of(src_usk)?.viewing_key().tag(&unique_pubkey, &finalizer.0, amount_zats, &bond_salt),
                this_finalizer: finalizer,
                amount_zats,
                last_conversion,
                finalizer_signature,
            }),
            staking_signing_key: Some(signing_key),
        };
        self.send_zats(network, tx, client, &[], src_usk, opts)
    }

    /// Publishes the certificate the node's cold key signs for its hot key of `key_version`,
    /// paying the fee from our notes. The certificate authorizes itself, so no bond key signs.
    pub fn publish_hot_key_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, key_version: u64, finalizer_key: &dyn FinalizerSigner,
    ) -> Result<(), String>
    {
        let certificate = finalizer_key.sign_hot_key_certificate(key_version)?;
        if certificate.identity() != finalizer_key.finalizer()?.0 || certificate.key_version != key_version {
            return Err("The node signed a hot-key certificate for another identity or version.".to_string());
        }
        self.publish_hot_key_certificate_using_ironwood(network, tx, client, src_usk, orchard_tree, certificate)
    }

    /// Publishes `certificate`, signed by any custody of its cold key, paying the fee from our
    /// notes. The certificate authorizes itself, so no bond key signs, and any wallet may pay.
    pub fn publish_hot_key_certificate_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, certificate: bft::hot_key::HotKeyCertificate,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("publish_hot_key_certificate_using_ironwood");
        let opts = &TxOptions{
            src_pools: &[TxPool::Ironwood(orchard_tree)],
            staking_action: Some(StakingAction::PublishHotKey(std::sync::Arc::new(certificate))),
            staking_signing_key: None,
        };
        self.send_zats(network, tx, client, &[], src_usk, opts)
    }

    pub fn stake_ironwood_to_finalizer<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, exact_amount_to_send: u64, orchard_tree: &OrchardShardTree, target_finalizer: bft::FinalizerAddress,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("stake_ironwood_to_finalizer");
        // `target_finalizer` was checked on the chain when decoded ([decode_finalizer_address]).
        // Consensus only accepts new bonds of a power of 10 zats.
        if !zcash_primitives::transaction::is_power_of_10(exact_amount_to_send) {
            return Err(format!("Bond amount {exact_amount_to_send} zats must be a power of ten."));
        }
        let account = &self.accounts[0];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        if let Some(ovk) = keys.orchard_ovk {
            let bond_salt = BondSalt(os_random_bytes());
            let bond_sk = bond_key_of(src_usk)?;
            let signing_key = bond_sk.derive_signing_key(&target_finalizer.cold_key_hash, exact_amount_to_send, &bond_salt);
            let unique_pubkey = signing_key.public_key();
            let tag = bond_sk.viewing_key().tag(&unique_pubkey, &target_finalizer.cold_key_hash, exact_amount_to_send, &bond_salt);

            let opts = &TxOptions{
                src_pools: &[TxPool::Ironwood(orchard_tree)],
                staking_action: Some(StakingAction::Create {
                    amount_zats: exact_amount_to_send,
                    unique_pubkey,
                    bond_salt,
                    tag,
                    target_finalizer,
                    signature: None,
                }),
                staking_signing_key: Some(signing_key),
            };
            self.send_zats(network, tx, client, &[], src_usk, opts)
        } else {
            Err("Ironwood spending keys or self address are unavailable.".to_string())
        }
    }

    pub fn unbond_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, bond_key: BondKey,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("unbond_using_ironwood");
        let signing_key = self.bond_signing_key(bond_key, bond_key_of(src_usk)?)?;
        let account = &self.accounts[0];
        let opts = &TxOptions{
            src_pools: &[TxPool::Ironwood(orchard_tree)],
            staking_action: Some(StakingAction::Unbond {
                unique_pubkey: bond_key,
                signature: None,
                spends: self.bond_spends(bond_key)?,
            }),
            staking_signing_key: Some(signing_key),
        };
        self.send_zats(network, tx, client, &[], src_usk, opts)
    }

    /// The address of the bond's current target, replayed from this wallet's own mined
    /// transactions. Consensus checks a redelegate's `from` against the bond's target on chain,
    /// so only mined actions count. A Create or Redelegate carries the address. A
    /// ConvertFinalizerReward names its finalizer by identity alone, so the address comes from
    /// `roster` (as [decode_roster_bytes] checked it) or from another of this wallet's actions.
    pub fn current_bond_target_address(&self, bond_key: BondKey, chain_id: &[u8; 32], roster: &[RosterMember]) -> Result<bft::FinalizerAddress, String> {
        let (mut created, mut redelegated) = (None, None);
        for tx in &self.txs {
            if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
            let Some(action) = tx.staking_action.as_ref().filter(|action| action.bond_key() == Some(bond_key)) else { continue };
            if action.bond_terms().is_some() {
                created = Some(action);
            } else if matches!(action, StakingAction::Redelegate { .. }) {
                redelegated = Some(action);
            }
        }
        let action = redelegated.or(created).ok_or_else(|| format!("No mined transaction found that created bond {bond_key}."))?;
        if let Some(address) = action.target_finalizer_address() {
            return Ok(address);
        }

        let finalizer = action.target_finalizer(chain_id);
        roster.iter().find(|member| member.pub_key == finalizer).and_then(|member| member.finalizer_address)
            .or_else(|| self.txs.iter()
                .filter_map(|tx| tx.staking_action.as_ref())
                .flat_map(|action| [action.target_finalizer_address(), action.from_finalizer_address()])
                .flatten()
                .find(|address| address.checked_identity(chain_id) == Some(finalizer)))
            .ok_or_else(|| format!("Bond {bond_key} is staked to finalizer {finalizer}, whose address a redelegation must name. The node's roster does not give that address, and no staking action of this wallet does."))
    }

    /// The bond txid this wallet's next action on `bond_key` must spend. The bond txid starts as
    /// the txid of the transaction that created the bond, and each mined action that spends it moves it to that
    /// action's txid. The search starts from the bond txid the node last reported, which covers
    /// actions other wallets mined, or else from this wallet's own mined create, and follows
    /// this wallet's own mined actions from there, which covers ones the node reported before.
    /// It is an error when the wallet knows neither starting point.
    pub fn bond_spends(&self, bond_key: BondKey) -> Result<TxId, String> {
        let own_create = || {
            self.txs
                .iter()
                .filter(|tx| tx.is_on_bc() && tx.h.is_in_block())
                .find(|tx| tx.staking_action.as_ref().is_some_and(|action| action.bond_key() == Some(bond_key) && !action.acts_on_existing_bond()))
                .map(|tx| tx.txid)
        };
        let mut bond_txid = self.seen_bond_txids.get(&bond_key).copied().or_else(own_create)
            .ok_or_else(|| format!("No mined transaction found that created bond {bond_key}."))?;
        'follow: loop {
            for tx in &self.txs {
                if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
                let Some(action) = tx.staking_action.as_ref() else { continue };
                if action.bond_key() == Some(bond_key) && action.spends() == Some(bond_txid) {
                    bond_txid = tx.txid;
                    continue 'follow;
                }
            }
            return Ok(bond_txid);
        }
    }

    pub fn redelegate_bond_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, bond_key: BondKey, new_target: bft::FinalizerAddress,
        chain_id: &[u8; 32], roster: &[RosterMember],
    ) -> Result<(), String>
    {
        let tz = Timer::scope("unbond_using_ironwood");
        // `new_target` was checked on the chain when decoded ([decode_finalizer_address]).
        let signing_key = self.bond_signing_key(bond_key, bond_key_of(src_usk)?)?;
        let from_finalizer = self.current_bond_target_address(bond_key, chain_id, roster)?;
        let account = &self.accounts[0];
        let opts = &TxOptions{
            src_pools: &[TxPool::Ironwood(orchard_tree)],
            staking_action: Some(StakingAction::Redelegate {
                unique_pubkey: bond_key,
                signature: None,
                from_finalizer,
                to_finalizer: new_target,
                spends: self.bond_spends(bond_key)?,
            }),
            staking_signing_key: Some(signing_key),
        };
        self.send_zats(network, tx, client, &[], src_usk, opts)
    }

    pub async fn claim_bond_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, bond_key: BondKey,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("claim_bond_using_ironwood");
        let signing_key = self.bond_signing_key(bond_key, bond_key_of(src_usk)?)?;
        let account = &self.accounts[0];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        let (_t_addr, _p2sh, ua) = addrs_from_account(account, 0).unwrap(); // @Hack
        // the payout arrives as change, which needs an ovk and our own Ironwood address
        if let (Some(_ovk), Some(&_dst)) = (keys.orchard_ovk, ua.orchard()) {
            let amount_zats = match lightwallet_rpc(client.get_bond_info(zcash_client_backend::proto::service::BondInfoRequest { bond_key: bond_key.as_bytes().to_vec(), })).await {
                Ok(response) => {
                    let info = response.into_inner();
                    if let Ok(bond_txid) = <[u8; 32]>::try_from(info.version.as_slice()) {
                        self.seen_bond_txids.insert(bond_key, TxId::from_bytes(bond_txid));
                    }
                    // Refuse a withdrawal the node would reject on the calendar (#248). Status 1 is unbonding.
                    let next_h = self.chain_tip_h.0.saturating_add(1);
                    let from = withdrawable_from(info.last_action_height, next_h);
                    if info.status == 1 && from > next_h {
                        return Err(format!("Bond {bond_key} cannot be withdrawn yet: a withdrawal must be in a Staking Day after the unbonding's, so from height {from}."));
                    }
                    info.amount
                }
                Err(e) => {
                    return Err(format!("Could not query bond {bond_key}: {e}"));
                }
            };
            self.seen_bond_values.insert(bond_key, amount_zats);

            // No explicit output: the withdrawal is the sole spend, so the builder's change
            // path pays the bond (less fee) back to our own Ironwood address. An explicit
            // output of the full amount would fail as unaffordable once the fee is added.
            let opts = &TxOptions{
                src_pools: &[],
                staking_action: Some(StakingAction::Withdraw {
                    amount_zats,
                    unique_pubkey: bond_key,
                    signature: None,
                    spends: self.bond_spends(bond_key)?,
                }),
                staking_signing_key: Some(signing_key),
            };
            self.send_zats(network, tx, client, &[], src_usk, opts)
        } else {
            Err("Ironwood spending keys or self address are unavailable.".to_string())
        }
    }

    pub fn audit_tx(&self, tx: &WalletTx) {
        if tx.is_coinbase ||
            !(tx.reported_height() < BlockHeight::MEMPOOL && tx.is_on_bc())
        {
            return;
        }
        // println!("auditing {}", tx.txid);

        let (mut t, mut s, mut b) = (WalletTxPart::ZERO, WalletTxPart::ZERO, WalletTxPart::ZERO);
        for account in &self.accounts {
            // for note in &account.recv_txos {
            //     if note.txid() == tx.txid {
            //         let Some(_) = t.recv(note.value, true) else {
            //             continue;
            //         };
            //     }
            // }
            // for note in &account.stxos {
            //     if note.txid() == tx.txid {
            //         let Some(_) = t.spent(note.value, true) else {
            //             continue;
            //         };
            //     }
            // }

            for note in &account.recv_orchard_notes {
                if note.txid == tx.txid {
                    let Some(_) = s.recv(note.value(), true) else {
                        continue;
                    };
                }
            }
            // for note in &account.spent_orchard_notes {
            //     if note.txid == tx.txid {
            //         let Some(_) = s.spent(note.value(), true) else {
            //             continue;
            //         };
            //     }
            // }
        }

        let checks = [t, s, b];
        if let Some(check_all) = WalletTxPart::checked_sum(&checks) {
            let part_strs = ["transparent", "shielded", "bonded"];
            let tx_parts = [tx.parts[0], tx.parts[1], WalletTxPart::from_staking_action(&tx.staking_action)];
            for i in 1..2 { // ignore bonded for now
                let mut ok = true;
                ok &= tx_parts[i].recv_zats == checks[i].recv_zats;
                ok &= tx_parts[i].recv_note_count == checks[i].recv_note_count;
                // ok &= tx_parts[i].spent_zats == checks[i].spent_zats;
                // ok &= tx_parts[i].spent_note_count == checks[i].spent_note_count;
                // ok &= tx_parts[i].sent_zats == checks[i].sent_zats;
                // ok &= tx_parts[i].sent_note_count == checks[i].sent_note_count;
                if !ok {
                    tracing::error!(name: "wallet.transaction_totals_mismatch", "TX SYNC ERROR in {}/{} {} part mismatches check:\n  {:?} vs\n  {:?}", self.name, tx.txid, part_strs[i], tx_parts[i], checks[i]);
                    #[cfg(debug_assertions)]
                    {
                        let mut g_log = NOTE_LOG.lock().unwrap();
                        if let Some((tx_log, seq)) = g_log.get_expected(self.name, &tx.txid, "read") {
                            tracing::debug!(name: "wallet.note_history", wallet = self.name, txid = %tx.txid, entries = tx_log.len());
                        }
                    }
                }
                ok = true; // breakpoint
            }
        } else {
            tracing::error!(name: "wallet.transaction_totals_mismatch", "TX SYNC ERROR in {}/{}: invalid sum for [{t:?}, {s:?}, {b:?}]", self.name, tx.txid);
        }
    }

    pub fn audit_txs(&self) {
        // let tz = Timer::scope("audit_txs");
        // NOTE: this could be significantly optimized if we want it running a lot
        for tx in &self.txs {
            self.audit_tx(tx);
        }
    }
}

struct PoWCache {
    pub hashes: Vec<[u8; 32]>,
    // pub hashes: [[u8;32]; 512],
    // pub h_o: usize, // trails tip
    /// ideally hashes.len() ahead of height_o, but not when initially syncing or after reorgs
    pub next_tip_h: u64,
}
impl PoWCache {
    pub fn new(init_h: u64, init_hash: [u8; 32]) -> Self {
        Self {
            hashes: vec![init_hash],
            // hashes: [[0;32]; 512],
            // h_o: 0,
            next_tip_h: init_h + 1,
        }
    }
    pub fn push_new_tip(&mut self, h: u64, hash: [u8; 32]) {
        tracing::debug!(name: "wallet.cache_tip", height = %h, hash = %zcash_primitives::block::BlockHash(hash));
        assert!(h <= self.next_tip_h as u64);
        if h < self.next_tip_h as u64 {
            self.hashes.truncate(h as usize + 1);
            self.hashes[h as usize] = hash;
        } else {
            self.hashes.push(hash);
        }
        self.next_tip_h = h + 1;
    }
    pub fn hash_at_h(&self, h: u64) -> Option<[u8;32]> {
        if h < self.next_tip_h {
            Some(self.hashes[h as usize])
        } else {
            None
        }
    }
    pub fn tip_hash(&self) -> [u8;32] {
        self.hashes[self.next_tip_h as usize - 1]
    }
}
//     2                  1
// #############-------------------
//              ###################

/// The block's hash, or None (with a warning) if it is not 32 bytes: the server may be somebody else's.
fn block_hash(block: &CompactBlock) -> Option<[u8;32]> {
    let hash = <[u8;32]>::try_from(&block.hash[..]).ok();
    if hash.is_none() {
        tracing::warn!(name: "wallet.invalid_block_hash", height = block.height, length = block.hash.len());
    }
    hash
}

/// Reads the blocks of the range asked for, both ends included, and no more, however many the
/// server sends. A stream that fails part way still gives the blocks before the failure.
async fn read_block_range(stream: &mut tonic::Streaming<CompactBlock>, (first_h, last_h): (u64, u64)) -> Vec<CompactBlock> {
    let mut blocks = Vec::new();
    while (blocks.len() as u64) < last_h + 1 - first_h {
        match next_stream_message(stream).await { // TODO: bulk await these?
            Ok(Some(block)) if block.height <= last_h => blocks.push(block),
            Ok(_) => break,
            Err(err) => {
                if err.code() != tonic::Code::OutOfRange {
                    tracing::warn!(name: "wallet.block_fetch_failed", error = %err);
                }
                break; // we can still update with the blocks we got, we don't need to fully reset
            }
        }
    }
    blocks
}

/// Where to look next for the block a reorg left from, after a range from `req_start_h` did not
/// join the cached chain. None once the search has been to the start of the chain.
fn rewound_start_h(req_start_h: u64, distance: u64) -> Option<u64> {
    (req_start_h > 0).then(|| req_start_h.saturating_sub(distance))
}

/// Adds a downloaded range to the cache, up to the first block that is malformed or does not follow
/// the one before it. That block and the rest are dropped from the range; the next pass asks for
/// them again. The blocks left have 32-byte block hashes and txids, and heights that fit 32 bits.
fn cache_valid_blocks(pow_cache: &mut PoWCache, new_blocks: &mut Vec<CompactBlock>) {
    for block_i in 0..new_blocks.len() {
        // TODO: more data validation?
        let block = &new_blocks[block_i];
        let new_tip_h = block.height;
        let hash = block_hash(block);
        let prev_hash = <[u8;32]>::try_from(&block.prev_hash[..]);
        let mut data_is_invalid = false;
        if prev_hash.is_err() {
            tracing::warn!(name: "wallet.invalid_parent_hash", height = new_tip_h, length = block.prev_hash.len());
            data_is_invalid = true;
        }
        if <u32>::try_from(new_tip_h).is_err() {
            tracing::warn!(name: "wallet.invalid_height", "block height cannot be stored in 32 bits: {}", new_tip_h);
            data_is_invalid = true;
        }
        // The first block may replace cached ones, after a reorg.
        let lowest_h = if block_i == 0 { 1 } else { pow_cache.next_tip_h };
        if new_tip_h < lowest_h || new_tip_h > pow_cache.next_tip_h {
            tracing::warn!(name: "wallet.invalid_height", "block height {} is not the next one, {}", new_tip_h, pow_cache.next_tip_h);
            data_is_invalid = true;
        }
        // TODO: are TxIds LE or BE?
        if let Some(tx) = block.vtx.iter().find(|tx| tx.txid.len() != 32) {
            tracing::warn!(name: "wallet.invalid_transaction_hash", height = new_tip_h, length = tx.txid.len());
            data_is_invalid = true;
        }

        let (Some(hash), Ok(prev_hash), false) = (hash, prev_hash, data_is_invalid) else {
            new_blocks.truncate(block_i);
            return;
        };
        if pow_cache.hash_at_h(new_tip_h - 1) != Some(prev_hash) {
            // NOTE: there appears to be no guarantee of atomicity within range, e.g.:
            // request       v--------v
            // original #######################
            // reorg    ###--------------------------
            // switch at       |
            // invalid res   ##--------
            // valid 1       ##########
            // valid 2       ----------
            tracing::debug!(name: "wallet.reorg_detected", "reorg occurred in the middle of the returned blocks, caching up to the reorg, then we'll update to the other chain on the next iteration");
            new_blocks.truncate(block_i);
            return;
        }
        pow_cache.push_new_tip(new_tip_h, hash);
    }
}

/// The height from which a transparent scan that failed part way has to be read again: the one
/// after the last transaction it delivered. A height outside the range asked for, such as a side
/// chain transaction's u64::MAX, says nothing about how far the scan got.
fn failed_scan_h(delivered: &[RawTransaction], last_h: u64) -> u64 {
    delivered.iter().rev().find(|tx| tx.height <= last_h).map_or(0, |tx| tx.height + 1)
}

/// PUSH NOTE/TXS IN HEIGHT ORDER
// ALT: dump non mempool
// ALT: linear search backwards
// TODO: this makes notes within a height slightly unstable within a height, could sub-sort by nf,
// then we can binary search exactly
fn orchard_recv_h_insert(notes: &mut Vec<OrchardNote>, note: OrchardNote) {
    let mut i = notes.len(); // common case append
    if let Some(last) = notes.last() {
        if last.recv_h > note.recv_h {
            i = notes.partition_point(|n| n.recv_h <= note.recv_h);
        }
    }
    debug_assert!(i == 0 || notes[i-1].recv_h <= note.recv_h, "{} <= {}", notes[i-1].recv_h, note.recv_h);
    notes.insert(i, note);
}
fn orchard_spent_h_insert(notes: &mut Vec<OrchardNote>, note: OrchardNote) {
    let mut i = notes.len(); // common case append
    if let Some(last) = notes.last() {
        if last.spent_h > note.spent_h {
            i = notes.partition_point(|n| n.spent_h <= note.spent_h);
        }
    }
    debug_assert!(i == 0 || notes[i-1].spent_h <= note.spent_h, "{} <= {}", notes[i-1].spent_h, note.spent_h);
    notes.insert(i, note);
}
fn txo_recv_h_insert(notes: &mut Vec<Txo>, note: Txo) {
    let mut i = notes.len(); // common case append
    if let Some(last) = notes.last() {
        if last.recv_h > note.recv_h {
            i = notes.partition_point(|n| n.recv_h <= note.recv_h);
        }
    }
    debug_assert!(i == 0 || notes[i-1].recv_h <= note.recv_h, "{} <= {}", notes[i-1].recv_h, note.recv_h);
    notes.insert(i, note);
}
fn txo_spent_h_insert(notes: &mut Vec<Txo>, note: Txo) {
    let mut i = notes.len(); // common case append
    if let Some(last) = notes.last() {
        if last.spent_h > note.spent_h {
            i = notes.partition_point(|n| n.spent_h <= note.spent_h);
        }
    }
    debug_assert!(i == 0 || notes[i-1].spent_h <= note.spent_h, "{} <= {}", notes[i-1].spent_h, note.spent_h);
    notes.insert(i, note);
}

/// GET NOTE/TX INDEXES WITH KNOWN HEIGHTS IN SORTED SLICES
fn orchard_recv_h_position(notes: &[OrchardNote], block_h: BlockHeight, nf: &orchard::note::Nullifier) -> Option<usize> {
    let mut i = notes.partition_point(|txo| txo.recv_h < block_h);
    while i < notes.len() && notes[i].recv_h == block_h {
        if &notes[i].nf == nf {
            return Some(i);
        }
        i += 1;
    }
    None
}
fn orchard_spent_h_position(notes: &[OrchardNote], block_h: BlockHeight, nf: &orchard::note::Nullifier) -> Option<usize> {
    let mut i = notes.partition_point(|txo| txo.spent_h < block_h);
    while i < notes.len() && notes[i].spent_h == block_h {
        if &notes[i].nf == nf {
            return Some(i);
        }
        i += 1;
    }
    None
}
fn txo_recv_h_position(notes: &[Txo], block_h: BlockHeight, utxo_id: &OutPoint) -> Option<usize> {
    let mut i = notes.partition_point(|txo| txo.recv_h < block_h);
    while i < notes.len() && notes[i].recv_h == block_h {
        if &notes[i].id == utxo_id {
            return Some(i);
        }
        i += 1;
    }
    None
}
fn txo_spent_h_position(notes: &[Txo], block_h: BlockHeight, utxo_id: &OutPoint) -> Option<usize> {
    let mut i = notes.partition_point(|txo| txo.spent_h < block_h);
    while i < notes.len() && notes[i].spent_h == block_h {
        if &notes[i].id == utxo_id {
            return Some(i);
        }
        i += 1;
    }
    None
}
/// RECONCILE A KNOWN NOTE WITH A FRESH SIGHTING, MOVING IT IF ITS HEIGHT CHANGED
// A note first seen in the mempool sits at `recv_h == MEMPOOL`. When the block holding it is
// scanned the record has to physically move: `recv_h` is the key the `*_h_position` lookups
// binary-search on, so an in-place height change would strand it (and the next sighting would
// insert a duplicate). Heights only ever move from a sentinel to a block, never back.
// Returns whether the record moved.
fn orchard_recv_h_update(notes: &mut Vec<OrchardNote>, i: usize, new_note: OrchardNote) -> bool {
    let moved = new_note.recv_h.is_in_block() && !notes[i].recv_h.is_in_block();
    if moved {
        let mut note = notes.remove(i);
        note.recv_h = new_note.recv_h;
        note.monotonically_update(new_note);
        orchard_recv_h_insert(notes, note);
    } else {
        notes[i].monotonically_update(new_note);
    }
    moved
}
fn txo_recv_h_update(notes: &mut Vec<Txo>, i: usize, new_txo: &Txo) -> bool {
    let moved = new_txo.recv_h.is_in_block() && !notes[i].recv_h.is_in_block();
    let i = if moved {
        let mut txo = notes.remove(i);
        txo.recv_h = new_txo.recv_h;
        txo_recv_h_insert(notes, txo);
        txo_recv_h_position(notes, new_txo.recv_h, &new_txo.id).expect("just inserted")
    } else {
        i
    };
    let expected = Txo { recv_h: notes[i].recv_h, ..new_txo.clone() };
    if notes[i] != expected {
        tracing::error!(name: "wallet.utxo_mismatch", "Stored UTXO differs from the scanned output");
    }
    moved
}

fn tx_h_position(txs: &[WalletTx], block_h: BlockHeight, txid: &TxId) -> Option<usize> {
    let mut i = txs.partition_point(|tx| tx.h < block_h);
    while i < txs.len() && txs[i].h == block_h {
        if &txs[i].txid == txid {
            return Some(i);
        }
        i += 1;
    }
    None
}

// GET NOTE/TX INDEXES WITH UNKNOWN HEIGHTS IN SORTED SLICES
fn tx_position(wallet: &ManualWallet, txid: &TxId) -> Option<usize> {
    if let Some(&tx_h) = wallet.tx_h_map.get(txid) {
        tx_h_position(&wallet.txs, tx_h, txid)
    } else {
        None
    }
}

// TODO: track both internal and external in here?
pub struct PreparedKeys {
    pub orchard_fvk: Option<orchard::keys::FullViewingKey>,
    pub orchard_ivk: Option<orchard::keys::PreparedIncomingViewingKey>,
    pub orchard_ovk: Option<orchard::keys::OutgoingViewingKey>,
    // TODO: transparent, sapling
}
impl PreparedKeys {
    pub fn from_ufvk_all_scoped(ufvk: &UnifiedFullViewingKey, scope: orchard::keys::Scope) -> Self {
        let mut keys = PreparedKeys {
            orchard_fvk: None,
            orchard_ivk: None,
            orchard_ovk: None,
        };

        if let Some(fvk) = ufvk.orchard() {
            // TODO: other scopes?
            keys.orchard_fvk = Some(fvk.clone());
            keys.orchard_ivk = Some(fvk.to_ivk(scope).prepare());
            keys.orchard_ovk = Some(fvk.to_ovk(scope));
        };

        keys
    }

    pub fn from_ufvk_all(ufvk: &UnifiedFullViewingKey) -> Self {
        Self::from_ufvk_all_scoped(ufvk, orchard::keys::Scope::External)
    }

    pub fn from_ufvk_all_internal(ufvk: &UnifiedFullViewingKey) -> Self {
        Self::from_ufvk_all_scoped(ufvk, orchard::keys::Scope::Internal)
    }

    pub fn from_ufvk_ivks(ufvk: &UnifiedFullViewingKey) -> Self {
        let mut keys = PreparedKeys {
            orchard_fvk: None,
            orchard_ivk: None,
            orchard_ovk: None,
        };

        if let Some(fvk) = ufvk.orchard() {
            // TODO: other scopes?
            keys.orchard_fvk = Some(fvk.clone());
            keys.orchard_ivk = Some(fvk.to_ivk(orchard::keys::Scope::External).prepare());
        };

        keys
    }
}

// Some(None) => sidechain
// None => read error
// may return BlockHeight::MEMPOOL
fn bc_h_from_raw_tx_h(height: u64) -> Option<Option<BlockHeight>> {
    // height can be 0 for mempool, 0xff..ff for sidechain
    if height == u64::MAX {
        return Some(None);
    }
    let Ok(height) = <u32>::try_from(height) else {
        tracing::warn!(name: "wallet.invalid_height", "transparent tx's height can't be represented in 32 bits: {}", height);
        return None;
    };

    Some(Some(if height == 0 {
        BlockHeight::MEMPOOL
    } else {
        BlockHeight(height)
    }))
}

// TODO: handle memo here instead of caller?
// TODO: replace orchard_action_tree_position_by_cmx with position
fn handle_orchard_action(wallet: &mut ManualWallet, account_i: usize, keys: &PreparedKeys, position: incrementalmerkletree::Position, block_h: BlockHeight, txid: &TxId, spent_nf: &orchard::note::Nullifier, recv_note_addr: Option<(orchard::note::Note, orchard::Address)>, send_note_addr_memo: Option<(orchard::note::Note, orchard::Address, [u8; 512])>) -> Option<WalletTxPart> {
    let account = &mut wallet.accounts[account_i];

    //- HANDLE SPENT NOTES
    let mut s = WalletTxPart::ZERO;
    // TODO: map/index acceleration
    // NOTE: action.nullifier() is like prevout, it's the spent id (if a recv action)
    for (note_i, note) in account.unspent_orchard_notes.iter().enumerate() {
        if note.nf == *spent_nf {
            // this action is a spend by us with this note/nullifier: move it to spent
            // (fallible work first: a `?` between the remove and the insert would drop the note)
            s.spent(to_zats_or_dump_err("read orchard action spend", note.note.value().inner())?, true)?;
            let unspent_note = account.unspent_orchard_notes.remove(note_i);
            let spent_note = OrchardNote { spent_h: block_h, ..unspent_note };
            orchard_spent_h_insert(&mut account.spent_orchard_notes, spent_note.clone());
            // println!("{} found new spent note at {block_h:?}, tree pos={:02}: spent_nf:{:?}", wallet.name, u64::from(position), *spent_nf);

            #[cfg(debug_assertions)]
            {
                let mut g_log = NOTE_LOG.lock().unwrap();
                let (tx_log, seq) = g_log.get_or_new(wallet.name, txid, "spend");
                tx_log.push(DevNoteAction{
                    seq,
                    kind: DevNoteActionKind::Spend,
                    note: DevNote::OrchardNote(spent_note),
                    action_h: block_h,
                    tip_h: wallet.chain_tip_h,
                });
            }

            break;
        }
    }
    if s.spent_note_count == 0 {
        let mut spent_i = None;
        for (i, note) in account.spent_orchard_notes.iter().enumerate() {
            if note.nf == *spent_nf {
                spent_i = Some(i);
                break;
            }
        }
        if let Some(i) = spent_i {
            s.spent(to_zats_or_dump_err("read orchard action spend", account.spent_orchard_notes[i].note.value().inner())?, true)?;
            // println!("{} found old spent note at {block_h:?}, tree pos={:02}", wallet.name, u64::from(position));
            // A spend first seen in the mempool sits at `spent_h == MEMPOOL`; this is where the
            // block scan finds it, so this is where it moves to its mined height (spent_h is the
            // sort key, see orchard_recv_h_update). Left at MEMPOOL, the next reorg pass would
            // truncate it and un-spend the note.
            if block_h.is_in_block() && !account.spent_orchard_notes[i].spent_h.is_in_block() {
                let mut note = account.spent_orchard_notes.remove(i);
                note.spent_h = block_h;
                orchard_spent_h_insert(&mut account.spent_orchard_notes, note);
            }
        }
    }

    //- HANDLE KNOWN-SENT
    if let Some((note, _addr, _memo)) = send_note_addr_memo {
        s.sent(to_zats_or_dump_err("read orchard action send", note.value().inner())?, true)?;
    }

    //- PUSH NEW RECEIVED/UNSPENT NOTES
    if let Some((note, _recipient)) = recv_note_addr {
        s.recv(to_zats_or_dump_err("read orchard action receive", note.value().inner())?, true)?;
        // if s_spend_c > 0 && s_send_c  {
        //     s_send_c += 1;
        //     s_send_z += note.value().inner();
        // }
        // NOTE: s_send_c/s_send_z equivalent handled inside update_with_tx

        let orchard_note = OrchardNote{
            recv_h: block_h,
            spent_h: BlockHeight(0),
            txid: *txid,
            note,
            position,
            // witness: OrchardWitness::from_tree(orchard_tree.clone()).expect("just appended"),
            // in note:
            // value: match Zatoshis::from_u64(note.value().inner()) {
            //     Ok(v) => v,
            //     Err(err) => {
            //         println!("couldn't convert {:?} to Zatoshis: {err:?}", note.value());
            //         continue 'tx_iter;
            //     }
            // },
            nf: note.nullifier(keys.orchard_fvk.as_ref().expect("implied by ivk presence")), // TODO: cache or recompute?
        };
        // println!("{} got new note at {block_h:?}, tree pos={:02}: {orchard_note:?}", wallet.name, u64::from(position));

        let txid_h = if let Some(&txid_h) = wallet.tx_h_map.get(txid) {
            txid_h
        } else {
            block_h
        };

        // TODO: can we just check if we've seen the tx && tx.is_on_bc()
        let have_seen = if let Some(i) = orchard_recv_h_position(&account.recv_orchard_notes, txid_h, &orchard_note.nf) {
            if orchard_recv_h_update(&mut account.recv_orchard_notes, i, orchard_note) {
                #[cfg(debug_assertions)]
                {
                    let mut g_log = NOTE_LOG.lock().unwrap();
                    let (tx_log, seq) = g_log.get_or_new(wallet.name, txid, "receive");
                    tx_log.push(DevNoteAction{
                        seq,
                        kind: DevNoteActionKind::Recv,
                        note: DevNote::OrchardNote(orchard_note),
                        action_h: block_h,
                        tip_h: wallet.chain_tip_h,
                    });
                }
            }
            true
        } else {
            #[cfg(debug_assertions)]
            {
                let mut g_log = NOTE_LOG.lock().unwrap();
                let (tx_log, seq) = g_log.get_or_new(wallet.name, txid, "receive");
                tx_log.push(DevNoteAction{
                    seq,
                    kind: DevNoteActionKind::Recv,
                    note: DevNote::OrchardNote(orchard_note.clone()),
                    action_h: block_h,
                    tip_h: wallet.chain_tip_h,
                });
            }

            orchard_recv_h_insert(&mut account.recv_orchard_notes, orchard_note.clone());
            false
        };

        if let Some(i) = orchard_recv_h_position(&account.unspent_orchard_notes, txid_h, &orchard_note.nf) {
            orchard_recv_h_update(&mut account.unspent_orchard_notes, i, orchard_note);
        } else if !have_seen {
            orchard_recv_h_insert(&mut account.unspent_orchard_notes, orchard_note);
        }

        // A full-tx replay can spend this note before its compact receive supplies the position,
        // leaving the spent copy at the unknown position. A rewind would then restore it as
        // unspent with no position, and every spend that picks it fails. Duplicate records can
        // leave more than one spent copy, so update every match.
        if orchard_note.position < unknown_tree_position() {
            for saved in account.spent_orchard_notes.iter_mut().filter(|saved| saved.nf == orchard_note.nf) {
                if saved.position == unknown_tree_position() {
                    saved.position = orchard_note.position;
                } else if saved.position != orchard_note.position {
                    tracing::error!(name: "wallet.note_position_mismatch", "ERROR: spent orchard note has 2 different valid positions: {:?} vs {:?}", saved.position, orchard_note.position);
                }
            }
        }
    }

    Some(s)
}


fn t_addr_belongs_to_ufvk_index(ufvk: &UnifiedFullViewingKey, index: u32, t_addr: TransparentAddress) -> bool {
    if let Some((p2pkh, p2sh, _ua)) = addrs_from_ufvk(ufvk, index) {
        t_addr == p2pkh || t_addr == p2sh
    } else {
        tracing::error!(name: "wallet.address_derivation_failed", "Couldn't determine account t-addresses");
        false
    }
}

// TODO: prebuild array of addresses & check membership
fn t_addr_belongs_to_account(account: &ManualAccount, t_addr: TransparentAddress) -> bool {
    t_addr_belongs_to_ufvk_index(&account.ufvk, 0, t_addr)
}

fn read_full_tx(wallet: &mut ManualWallet, account_i: usize, keys: &PreparedKeys, block_h: BlockHeight, tx: &Transaction, insert_i: &mut usize, status: TxStatus) -> Option<()> {
    // TODO: we probably want to early-out if our existing tx data is complete
    // (after checking that this doesn't get modified)

    let mut expiry_h = Some(BlockHeight::from(tx.expiry_height()));
    if expiry_h.unwrap().0 == 0 {
        expiry_h = None;
    }

    let txid = tx.txid();
    // println!("at h: {block_h}, transparent tx {txid} contains {} orchard actions", tx.orchard_bundle().map_or(0, |b| b.actions().len()));

    // NOTE: these are only from *our* perspective
    let mut t = WalletTxPart::ZERO;
    // A version 7 coinbase has no transparent input to know it by.
    let is_coinbase = zcash_primitives::transaction::coinbase::is_coinbase(tx);
    let account = &mut wallet.accounts[account_i];

    if let Some(t_bundle) = tx.transparent_bundle() {
        // TODO: t_bundle.authorization

        // println!("t_bundle: {t_bundle:?}");
        // HANDLE SPENT TXIDS
        if !is_coinbase {
            for input in t_bundle.vin() {
                if let Some(&prevout_txid_h) = wallet.tx_h_map.get(&TxId::from_bytes(*input.prevout().hash())) {
                    if let Some(utxo_i) = txo_recv_h_position(&account.utxos, prevout_txid_h, input.prevout()) {
                        // fallible work first: a `?` between the remove and the insert would drop the txo
                        t.spent(account.utxos[utxo_i].value, true)?;
                        let utxo = account.utxos.remove(utxo_i);
                        let stxo = Txo { spent_h: block_h, ..utxo };

                        #[cfg(debug_assertions)]
                        {
                            let mut g_log = NOTE_LOG.lock().unwrap();
                            let (tx_log, seq) = g_log.get_or_new(wallet.name,  &txid, "spend");
                            tx_log.push(DevNoteAction{
                                seq,
                                kind: DevNoteActionKind::Spend,
                                note: DevNote::Txo(stxo.clone()),
                                action_h: block_h,
                                tip_h: wallet.chain_tip_h,
                            });
                        }

                        // if let Some(last_stxo) = account.stxos.last() {
                        //     if last_stxo.spent_h > stxo.spent_h {
                        //         println!("ERROR: out of sequence spent UTXO: {} > {}", last_stxo.spent_h, stxo.spent_h);
                        //     }
                        //     debug_assert!(last_stxo.spent_h <= stxo.spent_h, "{} <= {}", last_stxo.spent_h, stxo.spent_h);
                        // }
                        txo_spent_h_insert(&mut account.stxos, stxo);
                    } else if let Some(txo_i) = txo_recv_h_position(&account.recv_txos, prevout_txid_h, input.prevout()) {
                        // NOTE: we need to use our own tracking of the TXO as otherwise we don't know the value
                        t.spent(account.recv_txos[txo_i].value, true)?;
                    } else {
                        // accounted for by moving it into stxos(?)
                    }
                } else {
                    // not spent by us in a block(?)
                }
            }
        }

        // PUSH NEW UNSPENT UTXOS
        for (out_i, txout) in t_bundle.vout().iter().enumerate() {
            let value = txout.value();
            if t.spent_note_count > 0 {
                // we spent money in this TX, so we must be responsible for the sends as well
                t.sent(value, true)?;
            }

            if let Some(t_addr) = txout.recipient_address() {
                if t_addr_belongs_to_account(account, t_addr) {
                    let utxo = Txo {
                        recv_h: block_h,
                        spent_h: BlockHeight(0),
                        id: OutPoint::new(txid.into(), out_i.try_into().unwrap()),
                        value,
                        t_addr,
                        is_coinbase,
                    };
                    t.recv(value, true)?;

                    let txid_h = if let Some(&txid_h) = wallet.tx_h_map.get(&txid) {
                        txid_h
                    } else {
                        block_h
                    };
                    if let Some(utxo_i) = txo_recv_h_position(&account.utxos, txid_h, &utxo.id) {
                        txo_recv_h_update(&mut account.utxos, utxo_i, &utxo);
                        if let Some(txo_i) = txo_recv_h_position(&account.recv_txos, txid_h, &utxo.id) {
                            txo_recv_h_update(&mut account.recv_txos, txo_i, &utxo);
                        }
                    } else if let Some(txo_i) = txo_recv_h_position(&account.recv_txos, txid_h, &utxo.id) {
                        // already spent; only the receive record is left to reconcile
                        txo_recv_h_update(&mut account.recv_txos, txo_i, &utxo);
                    } else {
                        #[cfg(debug_assertions)]
                        {
                            let mut g_log = NOTE_LOG.lock().unwrap();
                            let (tx_log, seq) = g_log.get_or_new(wallet.name, &txid, "receive");
                            tx_log.push(DevNoteAction{
                                seq,
                                kind: DevNoteActionKind::Recv,
                                note: DevNote::Txo(utxo.clone()),
                                action_h: block_h,
                                tip_h: wallet.chain_tip_h,
                            });
                        }

                        txo_recv_h_insert(&mut account.recv_txos, utxo.clone());
                        txo_recv_h_insert(&mut account.utxos, utxo.clone());
                    }
                }
            }
        }
    }

    let mut memo_count = 0;
    let mut memo = EMPTY_MEMO_BYTES;
    let mut s = WalletTxPart::ZERO;

    // Ironwood-native, like the compact-block scan: our notes are in the Ironwood
    // bundle. Reading the Orchard bundle here found nothing of ours, so the merge
    // dropped every full download as "not our transaction" and re-requested it forever,
    // and rescanned rows never got their staking action.
    if let Some(bundle) = tx.ironwood_bundle() {
        for action in bundle.actions() {
            let action: &orchard::Action<_> = action; // type-check
            let domain = orchard::note_encryption::IronwoodDomain::for_action(action);

            let (mut recv_note_addr, mut recv_memo) = (None, None);
            if let Some(ivk) = &keys.orchard_ivk {
                if let Some((note, addr, note_memo)) = try_note_decryption(&domain, ivk, action) {
                    (recv_note_addr, recv_memo) = (Some((note, addr)), Some(note_memo));
                }
            }

            let send_res = if let Some(ovk) = &keys.orchard_ovk {
                // TODO: do we get more useful info if we do both?
                // we use the nullifier to detect spends anyway,
                // and we've already got any memos from the above
                try_output_recovery_with_ovk(&domain, ovk, action, action.cv_net(), &action.encrypted_note().out_ciphertext)
            } else {
                None
            };

            let note_memo = if recv_memo.is_some() {
                recv_memo
            } else if let Some((_note, _addr, send_memo)) = send_res {
                Some(send_memo)
            } else {
                None
            };
            if let Some(note_memo) = note_memo {
                if !memo_is_empty(&note_memo) {
                    memo_count += 1;
                    memo = note_memo; // TODO: handle multiple memos
                }
            }

            let Some(part) = handle_orchard_action(wallet, account_i, keys, unknown_tree_position(), block_h, &txid, action.nullifier(), recv_note_addr, send_res) else {
                // error creating zats (already printed)
                // TODO: can we validly continue at all?
                continue;
            };

            s = if let Some(s) = s.checked_add(&part) {
                s
            } else {
                tracing::error!(name: "wallet.amount_overflow", "invalid addition in orchard action");
                // TODO: can we validly continue at all?
                continue;
            };
        }
    }

    // A staking action is ours if it creates a bond whose key we derive, or if this wallet built the
    // tx: it spent our coin or note, or our OVK opens one of its outputs (a claim's change). A tx
    // that only pays us is not ours (#295).
    let we_built_it = t.spent_note_count > 0 || s.spent_note_count > 0 || s.sent_note_count > 0;
    let staking_action = tx.staking_action().filter(|action| we_built_it || wallet.accounts[account_i].bond_sk.as_ref().is_some_and(
        |bond_sk| holds_bond(bond_sk, action)));

    let new_tx = WalletTx {
        account_id: 0,
        txid,
        expiry_h,
        h: block_h,
        part_flags: TxParts::FULL_TX,
        parts: [t, s],
        memo_count,
        memo,
        is_coinbase,
        status,
        staking_action,
    };

    update_insert_i(&wallet.txs, insert_i, block_h);
    update_with_tx(wallet, new_tx, insert_i);
    Some(())
}

type OrchardTree = incrementalmerkletree::frontier::CommitmentTree<orchard::tree::MerkleHashOrchard, { orchard::NOTE_COMMITMENT_TREE_DEPTH as u8 }>;
type OrchardFrontier = incrementalmerkletree::frontier::Frontier<orchard::tree::MerkleHashOrchard, { orchard::NOTE_COMMITMENT_TREE_DEPTH as u8 }>;
type OrchardWitness = incrementalmerkletree::witness::IncrementalWitness<orchard::tree::MerkleHashOrchard, { orchard::NOTE_COMMITMENT_TREE_DEPTH as u8 }>;
const SHARD_HEIGHT: u8 = 16; // default => 65536 leaves per shard
type OrchardShardTree = shardtree::ShardTree::<
    shardtree::store::memory::MemoryShardStore::<
        orchard::tree::MerkleHashOrchard,
        // shardtree::Node<orchard::tree::MerkleHashOrchard, (), ()>,
        BlockHeight
    >,
    { orchard::NOTE_COMMITMENT_TREE_DEPTH as u8 },
    SHARD_HEIGHT
>;

fn shard_tree_size(tree: &OrchardShardTree) -> u64 {
    tree.max_leaf_position(None)
        .expect("Infallible Memory Store")
        .map_or(0, |pos| u64::from(pos)+1)
}

fn shard_tree_root(tree: &OrchardShardTree) -> orchard::tree::MerkleHashOrchard {
    tree.root_at_checkpoint_depth(None)
        .expect("Infallible Memory Store")
        .unwrap()
}

const FAUCET_Q_LEN: usize = 16;
struct FaucetQ {
    pub read_o: u8,
    pub write_o: u8,
    pub data: [Option<orchard::Address>; FAUCET_Q_LEN],
}
impl FaucetQ {
    fn len(&self) -> usize {
        self.write_o.wrapping_sub(self.read_o).into()
    }
}
// TODO: atomic
static FAUCET_Q: Mutex<FaucetQ> = Mutex::new(FaucetQ {
    read_o: 0,
    write_o: 0,
    data: [None; FAUCET_Q_LEN],
});
const TEST_FAUCET: bool = false;
const FAUCET_VALUE: u64 = 50_000_000;
/// The ZIP-317 fee of the smallest faucet payment (two actions).
const FAUCET_MIN_FEE: u64 = 2_000;

// CHEAT
fn user_view_of_faucet_tx(tx: &WalletTx) -> WalletTx {
    WalletTx {
        parts: [
            WalletTxPart::ZERO,
            WalletTxPart {
                recv_note_count: 1,
                recv_zats: Zatoshis::from_u64(tx.parts[1].sent_zats.into_u64()
                    .saturating_sub(tx.parts[1].recv_zats.into_u64()))
                    .unwrap_or(Zatoshis::const_from_u64(0)),
                    ..WalletTxPart::ZERO
            }
        ],
        ..tx.clone()
    }
}

pub fn phrase_from_entropy(entropy: &[u8; 32]) -> bip39::Mnemonic {
    bip39::Mnemonic::from_entropy_in(bip39::Language::English, entropy).expect("256 bits is valid BIP39 entropy")
}

pub fn entropy_from_phrase(phrase: &str) -> Result<[u8; 32], &'static str> {
    if phrase.split_whitespace().count() != 24 {
        return Err("Enter exactly 24 English words.");
    }
    let mnemonic = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, phrase)
        .map_err(|_| "Invalid seed phase entered.")?;
    Ok(mnemonic.to_entropy().try_into().expect("24 words encode 32 bytes"))
}

pub fn generate_wallet_entropy() -> [u8; 32] {
    let phrase = phrase_from_entropy(&rand::random());
    entropy_from_phrase(&phrase.to_string()).expect("generated a valid 24-word phrase")
}

#[test]
fn wallet_phrase_recovers_exact_entropy() {
    let zero_phrase = format!("{}art", "abandon ".repeat(23));
    assert_eq!(entropy_from_phrase(&zero_phrase), Ok([0; 32]));
    assert_eq!(phrase_from_entropy(&[0; 32]).to_string(), zero_phrase);
    let bytes = std::array::from_fn(|i| i as u8);
    assert_eq!(entropy_from_phrase(&phrase_from_entropy(&bytes).to_string()), Ok(bytes));
    assert!(entropy_from_phrase(&"abandon ".repeat(24)).is_err());
    assert!(entropy_from_phrase(&format!("{}about", "abandon ".repeat(11))).is_err());
}

fn stuff_from_seed_phrase<P: Parameters>(params: P, phrase: &str) -> (
    SecretVec<u8>,
    UnifiedSpendingKey,
) {
    use secrecy::ExposeSecret;

    let mnemonic = bip39::Mnemonic::parse(phrase).unwrap();
    let bip39_passphrase = ""; // optional
    let seed64 = mnemonic.to_seed(bip39_passphrase);
    // ZIP 32 takes the whole 64-byte BIP 39 seed, as zingo-lib and other Zcash wallets do (#401).
    let seed = SecretVec::new(seed64.to_vec());
    let seed_fp = zip32::fingerprint::SeedFingerprint::from_seed(seed.expose_secret()).unwrap();
    let account_id = zip32::AccountId::try_from(0).unwrap();

    let usk = UnifiedSpendingKey::from_seed(&params, seed.expose_secret(), account_id).unwrap();
    // let birthday = &AccountBirthday::from_parts(
    //     ChainState::empty(LRZBlockHeight::from_u32(0), zcash_primitives::block::BlockHash([0; 32])),
    //     None,
    // );

    (seed, usk)
}

pub fn default_p2pkh_from_entropy<P: Parameters>(params: P, entropy: &[u8; 32]) -> Option<TransparentAddress> {
    let mnemonic = phrase_from_entropy(entropy);
    let phrase = mnemonic.words().map(|s| s.to_string()).collect::<Vec<String>>().join(" ");
    let (_seed, usk) = stuff_from_seed_phrase(&params, &phrase);
    let ufvk = usk.to_unified_full_viewing_key();
    p2pkh_from_ufvk(&ufvk, 0)
}

pub fn string_from_t_addr<P: Parameters>(params: P, t_addr: TransparentAddress) -> String {
    t_addr.encode(&params)
}

/// Undoes everything `wallet` learned at `block_h` and above: the notes received and spent
/// there, and the txs mined there or waiting in the mempool, which become soft failures until
/// a block or the mempool shows them again. Returns the txs it failed.
fn rewind_wallet(wallet: &mut ManualWallet, block_h: BlockHeight, network_tip_h: BlockHeight) -> Vec<TxId> {
    let last_block_h = block_h.sat_sub(1);

    //-- INVALIDATE SYNC >= NEW BLOCKS HEIGHT
    for strm in &mut wallet.strms {
        strm.sync_h = strm.sync_h.min(last_block_h);
    }

    //-- INVALIDATE TXS >= NEW BLOCKS HEIGHT
    for account in &mut wallet.accounts {
        account.fully_detected_h = account.fully_detected_h.min(last_block_h);
        account.fully_decoded_h = account.fully_decoded_h.min(last_block_h);

        // TODO: do we want to track balance changes or keep balances updated as chain changes occur?
        let truncate_to_i = account.balance_changes.partition_point(|(b,_)| *b < block_h);
        account.balance_changes.truncate(truncate_to_i);

        //- UNRECEIVE NOTES
        {
            let utxos_at_h_start = account.utxos.partition_point(|txo| txo.recv_h < block_h);
            account.utxos.truncate(utxos_at_h_start);
            let recv_txos_at_h_start = account.recv_txos.partition_point(|txo| txo.recv_h < block_h);

            #[cfg(debug_assertions)]
            for txo in &account.recv_txos[recv_txos_at_h_start..] {
                let mut g_log = NOTE_LOG.lock().unwrap();
                if let Some((tx_log, seq)) = g_log.get_expected(wallet.name, &txo.txid(), "unreceive") {
                    tx_log.push(DevNoteAction{
                        seq,
                        kind: DevNoteActionKind::Unrecv,
                        note: DevNote::Txo(txo.clone()),
                        action_h: block_h,
                        tip_h: network_tip_h,
                    });
                }
            }

            account.recv_txos.truncate(recv_txos_at_h_start);
        }

        {
            let unspent_orchard_notes_at_h_start = account.unspent_orchard_notes.partition_point(|txo| txo.recv_h < block_h);
            account.unspent_orchard_notes.truncate(unspent_orchard_notes_at_h_start);
            let recv_orchard_notes_at_h_start = account.recv_orchard_notes.partition_point(|txo| txo.recv_h < block_h);
            #[cfg(debug_assertions)]
            for note in &account.recv_orchard_notes[recv_orchard_notes_at_h_start..] {
                let mut g_log = NOTE_LOG.lock().unwrap();
                if let Some((tx_log, seq)) = g_log.get_expected(wallet.name, &note.txid, "unreceive") {
                    tx_log.push(DevNoteAction{
                        seq,
                        kind: DevNoteActionKind::Unrecv,
                        note: DevNote::OrchardNote(note.clone()),
                        action_h: block_h,
                        tip_h: network_tip_h,
                    });
                }
            }
            account.recv_orchard_notes.truncate(recv_orchard_notes_at_h_start);
        }

        //- UNSPEND NOTES
        // NOTE: spent notes are in spend_h order, NOT recv_h order
        {
            let stxos_at_h_start = account.stxos.partition_point(|txo| txo.spent_h < block_h);
            for stxo in &account.stxos[stxos_at_h_start..] {
                #[cfg(debug_assertions)]
                {
                    let mut g_log = NOTE_LOG.lock().unwrap();
                    if let Some((tx_log, seq)) = g_log.get_expected(wallet.name, &stxo.txid(), "unspend") {
                        tx_log.push(DevNoteAction{
                            seq,
                            kind: DevNoteActionKind::Unspend,
                            note: DevNote::Txo(stxo.clone()),
                            action_h: block_h,
                            tip_h: network_tip_h,
                        });
                    }
                }

                if stxo.recv_h < block_h {
                    txo_recv_h_insert(&mut account.utxos, Txo{ spent_h: BlockHeight(0), ..stxo.clone() });
                }
            }
            account.stxos.truncate(stxos_at_h_start);
        }

        {
            let spent_orchard_notes_at_h_start = account.spent_orchard_notes.partition_point(|note| note.spent_h < block_h);
            for note in &account.spent_orchard_notes[spent_orchard_notes_at_h_start..] {
                #[cfg(debug_assertions)]
                {
                    let mut g_log = NOTE_LOG.lock().unwrap();
                    if let Some((tx_log, seq)) = g_log.get_expected(wallet.name, &note.txid, "unspend") {
                        tx_log.push(DevNoteAction{
                            seq,
                            kind: DevNoteActionKind::Unspend,
                            note: DevNote::OrchardNote(note.clone()),
                            action_h: block_h,
                            tip_h: network_tip_h,
                        });
                    }
                }

                if note.recv_h < block_h {
                    orchard_recv_h_insert(&mut account.unspent_orchard_notes, OrchardNote{ spent_h: BlockHeight(0), ..note.clone() });
                }
            }
            account.spent_orchard_notes.truncate(spent_orchard_notes_at_h_start);
        }
    }

    //  higher blocks & mempool
    let mut failed = Vec::new();
    let invalidate_from_i = wallet.txs.partition_point(|tx| tx.h < block_h);
    for tx in &mut wallet.txs[invalidate_from_i..] {
        if tx.h > BlockHeight::MEMPOOL {
            // mid-construction items aren't auto-invalidated
            // (sent ones are handled by the expiry sweep after the block scan)
            break;
        }
        if !tx.is_on_bc() {
            continue; // already failed: keep its fail height and reason
        }
        // N.B. these may get revalidated later if the same txs are found in the new blocks
        // The status keeps where it fell from (its block, or MEMPOOL); the record
        // is pinned at the last block still believed in, not the network tip: the
        // tip can be far above the scan front and the entry would float above every
        // real tx (and be re-invalidated, and climb, every batch).
        failed.push(tx.txid);
        tx.status = TxStatus::SoftFail(tx.h);
        tx.h = last_block_h;
        wallet.tx_h_map.insert(tx.txid, tx.h);
    }
    // skipped entries keep heights >= block_h while the rest dropped to
    // last_block_h; restore the h order the position lookups depend on
    wallet.txs[invalidate_from_i..].sort_by_key(|tx| tx.h);
    failed
}

/// Whether `rewind_wallet` failed `txid` and no block or mempool copy read since has put it back,
/// so the node should be asked about it. Coinbase txs are left to the block scan.
fn awaits_restore(wallet: &ManualWallet, txid: &TxId) -> bool {
    tx_position(wallet, txid).is_some_and(|i| {
        let tx = &wallet.txs[i];
        !tx.is_coinbase && matches!(tx.status, TxStatus::SoftFail(h) if h == BlockHeight::MEMPOOL || h.is_in_block())
    })
}

/// Puts `tx`, which `rewind_wallet` failed, back as waiting at MEMPOOL if the node, asked after
/// this pass's block scan, still holds it in its mempool or best chain (`raw_h` is not the
/// side-chain marker). Returns whether it did. The block scan moves it to its block on reaching it.
///
/// A height at or below the scan front is no reason to leave it failed: the scan would have put
/// it at that block, so the node has moved on since (a reorg the next pass reads), or it is an
/// older node that answers a mempool hit with its tip height.
fn restore_pending_tx(wallet: &mut ManualWallet, keys: &PreparedKeys, raw_h: u64, tx: &Transaction) -> bool {
    awaits_restore(wallet, &tx.txid()) && raw_h != u64::MAX && read_full_tx(wallet, 0, keys, BlockHeight::MEMPOOL, tx, &mut 0, TxStatus::OnBc).is_some()
}

/// NOTE: this *must* only be called in sequential order without gaps (including after reorg/truncate)
fn read_compact_tx(wallet: &mut ManualWallet, account_i: usize, keys: &PreparedKeys, block_h: BlockHeight, tx: &CompactTx, next_orchard_pos: &mut u64, insert_i: &mut usize, orchard_tree: &mut OrchardShardTree) -> (TxId, bool/*ours*/, bool/*ok*/) {
    let txid = TxId::from_bytes(<[u8;32]>::try_from(&tx.txid[..]).expect("successfully converted above"));

    let mut shielded_part = WalletTxPart::ZERO;

    // Ironwood-native: our notes live in the Ironwood bundle (see the build config).
    for orchard_action in &tx.ironwood_actions {
        let action = match OrchardCompactAction::try_from(orchard_action) {
            Ok(v) => v,
            Err(err) => {
                // TODO: we can't keep position updated if we fail here
                // TODO: should we fail validation for the entire block above if we can't do this?
                tracing::warn!(name: "wallet.invalid_compact_action", error = ?err);
                continue;
            }
        };
        let domain = IronwoodDomain::for_compact_action(&action);

        let note_addr: Option<(orchard::note::Note, orchard::Address)> = if let Some(ivk) = &keys.orchard_ivk {
             try_compact_note_decryption(&domain, ivk, &action)
        } else {
            None
        };

        let orchard_pos = incrementalmerkletree::Position::from(*next_orchard_pos);
        //- GLOBAL-VIEW UPDATES
        // TODO: we want to mark if *any* of the wallets care about this.
        let retention = incrementalmerkletree::Retention::Marked;
        // NOTE: we don't care to mark our sent(-only) actions
        // Track a frontier & insert_frontier[_nodes] if its ours & behind
        // let retention = if note_addr.is_some() {
        //     incrementalmerkletree::Retention::Marked
        // let retention = if note_addr.is_some() {
        //     incrementalmerkletree::Retention::Marked
        // } else {
        //     incrementalmerkletree::Retention::Ephemeral
        // };
        //
        // TODO: batch_insert
        // Some kind of problem with batch insert. TODO for later / Sam
        // let position = orchard_tree.max_leaf_position(None).unwrap().unwrap_or(incrementalmerkletree::Position::from(0));
        // let res = orchard_tree.batch_insert(position, append_iter).expect("Infallible Memory Store");
        // println!("****** orchard_tree.batch_insert result {:?}", res);
        if *next_orchard_pos >= shard_tree_size(&orchard_tree) {
            assert_eq!(*next_orchard_pos, shard_tree_size(&orchard_tree), "should be appending sequentially");
            orchard_tree.append(orchard::tree::MerkleHashOrchard::from_cmx(&action.cmx()), retention).expect("Infallible Memory Store");
            tracing::debug!(name: "wallet.orchard_root", "new orchard root at {:?} tree size={:02} {:?}", block_h, shard_tree_size(orchard_tree), shard_tree_root(orchard_tree));
            // let position = orchard_tree.max_leaf_position(None).expect("Infallible Memory Store").expect("just appended");
        }
        *next_orchard_pos += 1;

        let Some(part) = handle_orchard_action(wallet, account_i, keys, orchard_pos, block_h, &txid, &action.nullifier(), note_addr, None) else {
            // error creating zats (already printed)
            // TODO: can we validly continue at all?
            continue;
        };
        shielded_part = if let Some(shielded_part) = shielded_part.checked_add(&part) {
            shielded_part
        } else {
            tracing::error!(name: "wallet.amount_overflow", "invalid addition in orchard action");
            // TODO: can we validly continue at all?
            continue;
        };
    }

    // TODO: sapling

    // TODO: do we want to always recompute or can we assume data is constant
    // if txid is the same? (N.B. the txid is a hash of some transaction data
    // but not all)
    // Conservative approach: always recompute
    // TODO: decrypt our transactions & fill in actual data here
    // TODO: get full info with memos

    if (shielded_part.spent_note_count | shielded_part.sent_note_count | shielded_part.recv_note_count) != 0 {
        let new_tx = WalletTx {
            account_id: account_i,
            txid,
            expiry_h: None, // TODO
            h: block_h,
            part_flags: TxParts::SHIELDED_RECV,
            parts: [ WalletTxPart::ZERO, shielded_part ],
            memo_count: 0,
            memo: EMPTY_MEMO_BYTES,
            is_coinbase: false,
            status: TxStatus::OnBc,
            staking_action: None,
        };

        update_with_tx(wallet, new_tx, insert_i);
        (txid, true, true)
    } else {
        (txid, false, true)
    }
}


/// The first height, `next_h` or later, at which the staking calendar allows withdrawing a bond
/// unbonded at `unbonded_h`: in a staking day, at least the action delay after the unbonding.
fn withdrawable_from(unbonded_h: u32, next_h: u32) -> u32 {
    let s = bft::PROTOTYPE_STAKING;
    let from = next_h.max(unbonded_h.saturating_add(s.action_delay));
    if from % s.period < s.day_window { from } else { (from / s.period + 1) * s.period }
}

/// Bonded positions (bond, target finalizer, zats) and unbonding positions (bond, zats, unbonded
/// height), from the staking actions recorded on `txs`.
fn stake_positions(txs: &[WalletTx], chain_id: &[u8; 32]) -> (Vec<(ScanBond, PubKeyID, u64)>, Vec<(ScanBond, u64, u32)>) {
    let mut stake_positions_bonded: Vec<(ScanBond, PubKeyID, u64)> = Vec::new();
    let mut stake_positions_unbonded: Vec<(ScanBond, u64, u32)> = Vec::new();
    // Two passes, creates first: txs are sorted by (height, discovery), so an
    // unbond can be iterated before its same-height create; a single pass then
    // mints a value-unknown placeholder that coexists with (and double-counts)
    // the real bond once the create is reached.
    for tx in txs {
        if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
        // Create and ConvertFinalizerReward both mint a bond we own
        let Some(action) = tx.staking_action.as_ref() else { continue; };
        if let (Some((_target, amount_zats, _salt)), Some(pk)) = (action.bond_terms(), action.bond_key()) {
            stake_positions_bonded.push((ScanBond {
                pk,
                initial_val: amount_zats,
                create_height: tx.h.0,
                create_txid: tx.txid,
            }, action.target_finalizer(chain_id), amount_zats));
        }
    }
    for tx in txs {
        if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
        match tx.staking_action.as_ref() {
            Some(&StakingAction::Redelegate { unique_pubkey, to_finalizer, .. }) => {
                if let Some((_bond, finalizer, _latest_zats)) = stake_positions_bonded.iter_mut().find(|(bond, _, _)| bond.pk == unique_pubkey) {
                    *finalizer = to_finalizer.identity(chain_id);
                }
            }
            Some(&StakingAction::Unbond { unique_pubkey, .. }) => {
                if let Some(existing_i) = stake_positions_bonded.iter().position(|(bond, _, _)| bond.pk == unique_pubkey) {
                    let (bond, _finalizer, latest) = stake_positions_bonded.remove(existing_i);
                    stake_positions_unbonded.push((bond, latest, tx.h.0));
                } else {
                    // unbonding whose create-bond tx we haven't seen: value unknown,
                    // marked with u64::MAX until seen_bond_values can correct it
                    stake_positions_unbonded.push((ScanBond {
                        pk: unique_pubkey,
                        initial_val: u64::MAX,
                        create_height: 0,
                        create_txid: TxId::NULL,
                    }, u64::MAX, tx.h.0));
                }
            }
            Some(&StakingAction::Withdraw { unique_pubkey, .. }) => {
                if let Some(existing_i) = stake_positions_unbonded.iter().position(|(bond, _, _)| bond.pk == unique_pubkey) {
                    stake_positions_unbonded.remove(existing_i);
                }
            }
            _ => {}
        }
    }
    (stake_positions_bonded, stake_positions_unbonded)
}

/// Queues a faucet donation of [FAUCET_VALUE] to `ua_str`, paid by the faucet (miner) wallet
/// when the engine is next idle. Returns the amount.
pub fn faucet_request(ua_str: String) -> Result<u64, String> {
    let network = &TEST_NETWORK;
    // let ua = zcash_address::unified::Address::decode(&ua_str).map_err(|err|
    //     Err(format!("invalid address: \"{ua_str}\" failed: {err}"))
    // )?.1;
    let ua = match zcash_keys::address::Address::decode(network, &ua_str) {
        Some(zcash_keys::address::Address::Unified(ua)) => ua,
        Some(_) => return Err(format!("must be an orchard-containing UA")),
        None => return Err(format!("couldn't decode address")),
    };
    let Some(orchard_addr) = ua.orchard() else {
        return Err(format!("must contain an orchard receiver"));
    };

    let mut q = FAUCET_Q.lock().unwrap();
    if q.len() == q.data.len() {
        return Err(format!("faucet too busy, come back later"));
    }

    for idx in 0..q.len() {
        let i = (q.read_o as usize + idx) % q.data.len();
        if let Some(existing_addr) = &q.data[i] {
            if orchard_addr == existing_addr {
                return Err(format!("the last request for this address is still pending, come back later"));
            }
        } else {
            tracing::error!(name: "wallet.faucet_queue_inconsistent", "Expected an entry at the faucet queue's read position");
        }
    }

    let i = q.write_o as usize % q.data.len();
    q.write_o += 1;
    q.data[i] = Some(orchard_addr.clone());

    Ok(FAUCET_VALUE)
}

/// The wallet engine: syncs the user's wallet over `env.grpc`, builds what the GUI and the
/// JSON-RPC ask for, and keeps `wallet_state` current for the GUI.
pub async fn wallet_main_env(wallet_state: Arc<Mutex<WalletState>>, env: WalletEnv) {
    fn wallet_from_usk<P: Parameters + 'static>(params: P, name: &'static str, usk: &UnifiedSpendingKey) -> (ManualWallet, ManualAccount) {
        // TODO: skip this by changing API slightly
        let account_id = zip32::AccountId::try_from(0).unwrap();

        let account = ManualAccount {
            ufvk: usk.to_unified_full_viewing_key(),
            bond_sk: usk.bond().cloned(),
            birthday: BlockHeight(0),
            balance_changes: vec![(BlockHeight(0), data_api::AccountBalance::ZERO)],
            fully_decoded_h: BlockHeight(0),
            fully_detected_h: BlockHeight(0),
            recv_txos: Vec::new(),
            utxos: Vec::new(),
            stxos: Vec::new(),
            recv_orchard_notes: Vec::new(),
            unspent_orchard_notes: Vec::new(),
            spent_orchard_notes: Vec::new(),
        };

        let wallet = ManualWallet {
            name,
            accounts: vec![account.clone()],
            strms: Vec::new(),
            chain_tip_h: BlockHeight(0),
            sync_h: BlockHeight(0),
            branch_mismatch: None,
            txs: Vec::new(),
            tx_h_map: HashMap::new(),
            seen_bond_values: HashMap::new(),
            seen_bond_txids: HashMap::new(),
            care_about_bonds: Vec::new(),
            missing_bonds: HashMap::new(),
            sent_txs: HashMap::new(), reserved_orchard_nfs: Vec::new(),
        };

        (wallet, account)
    }

    fn get_transaction_history(wallet: &ManualWallet) -> Result<Vec<WalletTx>, Infallible> {
        Ok(wallet.txs.clone())
    }

    async fn get_received_memos_and_actions<P: zcash_protocol::consensus::Parameters>(client: &mut CompactTxStreamerClient<Channel>, wallet: &ManualWallet, params: P, history: &[WalletTx])
        -> Option<(HashMap<TxId, (Option<StakingAction>, Vec<String>)>, HashMap<TxId, (Option<StakingAction>, Vec<String>)>)> {
        fn try_get_orchard_memos(tx: &TransactionData<zcash_primitives::transaction::Authorized>, ivk: &orchard::keys::PreparedIncomingViewingKey) -> Vec<String> {
            let mut memos = Vec::new();
            let Some(bundle) = tx.ironwood_bundle() else { return memos; };

            for action in bundle.actions() {
                let domain = orchard::note_encryption::IronwoodDomain::for_action(action);
                if let Some((_, _, memo)) = try_note_decryption(&domain, ivk, action) {
                    let memo = String::from_utf8_lossy(&memo[..]);
                    if memo.len() == 0 {
                        continue;
                    }

                    memos.push(memo.to_string());
                }
            }

            return memos;
        }
        fn try_get_orchard_sent_memos(tx: &TransactionData<zcash_primitives::transaction::Authorized>, ovk: &orchard::keys::OutgoingViewingKey) -> Vec<String> {
            // TODO: this is primarily for syncing txs that our wallet didn't observe sending; we
            // can optimize ones we sent directly
            let mut memos = Vec::new();
            let Some(bundle) = tx.ironwood_bundle() else { return memos; };

            for action in bundle.actions() {
                let domain = orchard::note_encryption::IronwoodDomain::for_action(action);
                if let Some((_, _, memo)) = try_output_recovery_with_ovk(&domain, ovk, action, action.cv_net(), &action.encrypted_note().out_ciphertext) {
                    let memo = String::from_utf8_lossy(&memo[..]);
                    if memo.len() == 0 {
                        continue;
                    }

                    memos.push(memo.to_string());
                }
            }

            return memos;
        }

        let mut txid_map = HashMap::new();
        let mut out_txid_map = HashMap::new();
        let txids: Vec<TxId> = history.iter().map(|h| h.txid).collect();

        // let Ok(ids) = wallet.get_account_ids() else { return None; };
        // let accounts: Vec<zcash_client_sqlite::wallet::Account> = ids
        //     .into_iter()
        //     .map(|id| wallet.get_account(id))
        //     .filter_map(|acc| acc.ok())
        //     .filter_map(|acc| acc)
        //     .collect();
        let ufvks: Vec<UnifiedFullViewingKey> = wallet.accounts
            .iter()
            .map(|acc| acc.ufvk.clone())
            .collect();

        for txid in &txids {
            let filter = TxFilter{ hash: txid.as_ref().to_vec(), ..Default::default() };
            let Ok(rawtx) = lightwallet_rpc(client.get_transaction(filter)).await else { continue; };
            let rawtx = rawtx.into_inner();

            let block_h = LRZBlockHeight::from_u32(rawtx.height as u32);
            let Ok(tx) = Transaction::read(&*rawtx.data, BranchId::for_height(&params, block_h)) else {
                continue;
            };

            // TODO: compress
            // TODO: sapling
            // TODO: sprout?
            let action = tx.staking_action().clone();
            let mut memos = Vec::new();
            let txdata = &tx.into_data();
            for ufvk in &ufvks {
                let uivk = ufvk.to_unified_incoming_viewing_key();
                let possible_orchard_ivk = if let Some(orchard_ivk) = uivk.orchard() { Some(orchard_ivk.prepare()) } else { None };
                if let Some(orchard_ivk) = possible_orchard_ivk {
                    let m: Vec<String> = try_get_orchard_memos(txdata, &orchard_ivk)
                        .iter()
                        .map(|memo| memo.clone())
                        .collect();

                    for memo in m {
                        memos.push(memo);
                    }
                }
            }
            txid_map.insert(*txid, (action.clone(), memos));


            let mut memos = Vec::new();
            for ufvk in &ufvks {
                let Some(ufvk_orchard) = ufvk.orchard() else { continue; };
                let ovk = ufvk_orchard.to_ovk(orchard::keys::Scope::External);
                let m: Vec<String> = try_get_orchard_sent_memos(txdata, &ovk)
                    .iter()
                    .map(|memo| memo.clone())
                    .collect();

                for memo in m {
                    memos.push(memo.clone());
                }
            }
            if memos.len() > 0 {
                out_txid_map.insert(*txid, (action, memos));
            }
        }

        Some((txid_map, out_txid_map))
    }

    // let send_zats = async |client: &mut CompactTxStreamerClient<_>, dst_ua: &UnifiedAddress, src_wallet: &mut WalletDb<_, _, _, _>, src_usk: &UnifiedSpendingKey, zats: Zatoshis, params, opts: &TxOptions| -> Option<[u8;32]> {
    //     let t = Timer::scope("send_zats");

    //     // @todo(judah): handle multiple accounts?
    //     let Ok(src_ids)  = src_wallet.get_account_ids() else { return None; };
    //     let Some(src_id) = src_ids.first() else { return None; };
    //     let Ok(Some(src_account)) = src_wallet.get_account(*src_id) else { return None; };

    //     const FALLBACK_CHANGE_POOL: zcash_protocol::ShieldedPool = zcash_protocol::ShieldedPool::Ironwood;

    //     match wallet::propose_standard_transfer_to_address::<_, _, Infallible>(
    //         src_wallet,
    //         params,
    //         zcash_client_backend::fees::StandardFeeRule::Zip317,
    //         src_account.id(),
    //         block_policy_10(),
    //         &zcash_client_backend::address::Address::Unified(dst_ua.clone()),
    //         zats,
    //         opts.memo.clone(),
    //         None,
    //         FALLBACK_CHANGE_POOL)
    //     {
    //         Err(err) => {
    //             println!("propose_transfer error: {err:?}");
    //             None
    //         },
    //         Ok(mut proposal) => {
    //             let mut different: Vec<_> = proposal.steps.clone().into_iter().map(|mut x| { if opts.staking_action.is_some() { x.payment_pools = BTreeMap::new(); } x }).collect();
    //             proposal.steps.head = different.remove(0);
    //             proposal.steps.tail = different;
    //             let prover = LocalTxProver::bundled();
    //             match wallet::create_proposed_transactions::<_, _, Infallible, _, Infallible, _>(
    //                 src_wallet,
    //                 params,
    //                 &prover,
    //                 &prover,
    //                 &wallet::SpendingKeys::from_unified_spending_key(src_usk.clone()),
    //                 zcash_client_backend::wallet::OvkPolicy::Sender,
    //                 &proposal,
    //                 opts.staking_action.clone(),
    //             ) {
    //                 Err(err) => {
    //                     println!("create_proposed_transactions error: {err:?}");
    //                     None
    //                 },
    //                 Ok(txids) => {
    //                     if txids.len() > 1 {
    //                         println!("Unexpectedly created {} transactions", txids.len());
    //                     }

    //                     let txid = txids[0];
    //                     let tx = match src_wallet.get_transaction(txid) {
    //                         Err(err) => {
    //                             println!("failed to get tx {txid:?} immediately after making it: {err:?}");
    //                             return None;
    //                         }
    //                         Ok(Some(tx)) => tx,
    //                         Ok(None) => {
    //                             println!("failed to get tx {txid:?} immediately after making it: (None)");
    //                             return None;
    //                         }
    //                     };

    //                     let mut data = Vec::new();
    //                     if let Err(err) = tx.write(&mut data) {
    //                         println!("Serialization error for tx {:?}: {:?}", txid, err);
    //                         return None;
    //                     }

    //                     let raw_tx = RawTransaction { data, height: 0 };
    //                     match client.send_transaction(raw_tx).await {
    //                         Ok(res)  => println!("sent transaction: {res:?}"),
    //                         Err(err) => {
    //                             return None;
    //                         }
    //                     }

    //                     println!("created transaction {txid:?}");
    //                     Some(*txid.as_ref())
    //                 }
    //             }
    //         }
    //     }
    // };

    // let send_zats_to_wallet = async |client: &mut CompactTxStreamerClient<_>, dst_wallet: &mut WalletDb<_, _, _, _>, src_wallet: &mut WalletDb<_, _, _, _>, src_usk: &UnifiedSpendingKey, zats: Zatoshis, params, opts: &TxOptions| -> Option<[u8;32]> {
    //     match addrs_from_wallet(dst_wallet) {
    //         Some((_, dst_ua)) => send_zats(client, &dst_ua, src_wallet, src_usk, zats, params, opts).await,
    //         None => None,
    //     }
    // };

    // let send_unstake_reward = async |client: &mut CompactTxStreamerClient<_>, roster: &[RosterMember], txid_map: &HashMap<TxId, (Option<StakingAction>, Vec<String>)>, txid: &TxId, src_wallet: &mut WalletDb<_, _, _, _>, src_usk: &UnifiedSpendingKey, params, thing: &mut Vec::<TxId>| -> Option<[u8;32]> {
    //     println!("SENDING UNSTAKE REWARD");

    //     let Some(staked_txid) = ('find_txid: {
    //         for mem in roster {
    //             for mem_txid in &mem.txids {
    //                 if TxId::from_bytes(mem_txid.txid) == *txid {
    //                     break 'find_txid Some(mem_txid.clone());
    //                 }
    //             }
    //         }
    //         None
    //     }) else {
    //         println!("*** Failed to find member with txid: {:?}", txid);
    //         return None;
    //     };

    //     let Some((action, memos)) = txid_map.get(&txid) else {
    //         println!("*** Failed to find miner staking transaction via txid {:?}", txid);
    //         return None;
    //     };

    //     let Some(destination_address) = memos.iter().find(|memo| memo.starts_with("utest")) else {
    //         println!("*** Failed to find destination address memo in txid {:?}", txid);
    //         return None;
    //     };

    //     let destination_address = destination_address.trim_end_matches(|c| c == '\0');
    //     let Ok(destination_ua) = UnifiedAddress::decode(params, destination_address) else {
    //         println!("*** Failed to decode destination address {:?}", destination_address);
    //         return None;
    //     };

    //     let memo_str = &format!("@UNSTAKE_RECEIVE: {}\nThanks for staking!", StakingAction::str_from_addr(staked_txid.txid));
    //     let options = TxOptions{
    //         memo: Some(zcash_protocol::memo::MemoBytes::from_bytes(memo_str.as_bytes()).unwrap()),
    //         ..Default::default()
    //     };

    //     match send_zats(client, &destination_ua, src_wallet, &src_usk, Zatoshis::from_u64(staked_txid.zats).unwrap(), params, &options).await {
    //         None => {
    //             println!("Failed to send reward to user");
    //             None
    //         }
    //         Some(_) => {
    //             println!("Successfully sent reward to user");
    //             if CHEAT_UNSTAKING {
    //                 thing.push(*txid);
    //             }
    //             Some(*txid.as_ref())
    //         }
    //     }
    // };

    let WalletEnv { seed: global_seed, grpc: endpoint, finalizer: finalizer_signer, rpc: rpc_state, faucet: run_faucet } = env;
    let network = &TEST_NETWORK;


    let (
        mut miner_wallet,
        mut miner_account,
        miner_seed,
        miner_usk,
        miner_pubkey,
        miner_privkey,
        miner_t_address,
        miner_ua,
        mut miner_txid_map,
        mut miner_sent_txid_map,
    ) = {
        let (seed, miner_usk) = stuff_from_seed_phrase(network,
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
        );
        let (mut miner_wallet, miner_account) = wallet_from_usk(network, "miner", &miner_usk);

        let (miner_t_addr, miner_p2sh, miner_ua) = addrs_from_account(&miner_account, 0).unwrap();
        let miner_t_addr_str = miner_t_addr.encode(network);
        let (miner_pubkey, miner_privkey) = transparent_keys_from_usk(&miner_usk, 0).unwrap();
        // Only the faucet follows the miner's transparent coinbase; elsewhere the miner wallet stays
        // empty and costs nothing to sync.
        if run_faucet {
            miner_wallet.strms.push(ManualStream{ account_id: 0, sync_h: BlockHeight(0), t_addr: miner_t_addr });
            if TEST_P2SH {
                miner_wallet.strms.push(ManualStream{ account_id: 0, sync_h: BlockHeight(0), t_addr: miner_p2sh });
            }
        }
        (miner_wallet, miner_account, seed, miner_usk, miner_pubkey, miner_privkey, miner_t_addr, miner_ua, HashMap::<TxId, (Option<StakingAction>, Vec<String>)>::new(), HashMap::<TxId, (Option<StakingAction>, Vec<String>)>::new())
    };

    let (
        mut user_wallet,
        mut user_account,
        user_mnemonic,
        user_usk,
        user_pubkey,
        user_privkey,
        user_t_address,
        user_ua,
        mut user_txid_map,
    ) = {
        // roundtrip seed through mnemonic phrase
        // NOTE: the mnemonic is just an encoding of the *entropy*, & the seed is derived from
        // that. The seed cannot be converted back to the mnemonic
        let mnemonic = phrase_from_entropy(&global_seed);
        // {
        //     let mnemonic_entropy = mnemonic.to_entropy_array();
        //     let entropy = &mnemonic_entropy.0[..mnemonic_entropy.1];
        //     println!("USER MNEMONIC is entropy {}", global_seed == entropy);
        //     for b in entropy { print!("{b:02x}"); }
        // }
        let phrase = mnemonic.to_string(); // == mnemonic.words().map(|s| s.to_string()).collect::<Vec<String>>().join(" ");
        let (seed, user_usk) = stuff_from_seed_phrase(network, &phrase);
        let (mut user_wallet, user_account) = wallet_from_usk(network, "user", &user_usk);
        let (user_t_addr, user_p2sh, user_ua) = addrs_from_account(&user_account, 0).unwrap();
        let user_t_addr_str = user_t_addr.encode(network);
        let (user_pubkey, user_privkey) = transparent_keys_from_usk(&user_usk, 0).unwrap();
        // TODO: *create the stream from given diversifier info so it's hard to make a mistake*
        user_wallet.strms.push(ManualStream{ account_id: 0, sync_h: BlockHeight(0), t_addr: user_t_addr });
        if TEST_P2SH {
            user_wallet.strms.push(ManualStream{ account_id: 0, sync_h: BlockHeight(0), t_addr: user_p2sh });
        }

        // let user_t_addr1 = user_t_recs.into_iter().filter(|(addr, _)| addr == &user_t_addr).next().unwrap().0;
        // NOTE: the default isn't the same as below, but I think this is because it forces a diversifier index
        // println!("User wallet: {}/{:?}", user_t_addr_str, user_t_addr1.encode(network));

        (user_wallet, user_account, mnemonic, user_usk, user_pubkey, user_privkey, user_t_addr, user_ua, HashMap::<TxId, (Option<StakingAction>, Vec<String>)>::new())
    };

    let miner_ua_str = miner_ua.encode(network);
    let user_ua_str = user_ua.encode(network);
    tracing::info!(name: "wallet.addresses", wallet = "miner",
        transparent = %miner_t_address.encode(network), p2sh = %p2sh_from_p2pkh(&miner_t_address).0.encode(network),
        unified = %miner_ua_str);
    tracing::info!(name: "wallet.addresses", wallet = "user",
        transparent = %user_t_address.encode(network), p2sh = %p2sh_from_p2pkh(&user_t_address).0.encode(network),
        unified = %user_ua_str);

    {
        let mut state = wallet_state.lock().unwrap();
        state.user_recv_ua = user_ua_str.clone();
        state.is_faucet = run_faucet;
        state.user_seed_mnemonic = user_mnemonic.to_string();
        state.user_ufvk = user_account.ufvk.encode(network).expect("a key with shielded items has an encoding");
        rpc_state.publish_ufvk(state.user_ufvk.clone());
    }


    // @todo(judah): investigate why requests get randomly dropped in a strange way:
    // transport error, service not ready, etc.
    let endpoint = endpoint.connect_timeout(LIGHTWALLET_RPC_TIMEOUT);
    let mut last_connect_error = String::new();
    let mut client = loop {
        // Include the whole connection attempt, not just opening its TCP socket.
        let error = match tokio::time::timeout(LIGHTWALLET_RPC_TIMEOUT, endpoint.connect()).await {
            Ok(Ok(channel)) => break CompactTxStreamerClient::new(channel),
            Ok(Err(e)) => {
                // tonic's Display says only "transport error"; the cause (a refused
                // connection, a certificate that does not name the host) is in the chain.
                let mut text = e.to_string();
                let mut source = std::error::Error::source(&e);
                while let Some(s) = source {
                    let s_text = s.to_string();
                    if !text.contains(&s_text) {
                        text = format!("{text}: {s_text}");
                    }
                    source = s.source();
                }
                text
            }
            Err(_) => format!("no answer in {} s", LIGHTWALLET_RPC_TIMEOUT.as_secs()),
        };
        // Say why once per distinct failure, and retry calmly rather than spinning.
        if error != last_connect_error {
            let hint = if error.contains("not valid for name") {
                " (connect by a name the certificate is valid for, or give one with --tls-server-name)"
            } else {
                ""
            };
            println!("wallet: cannot connect to gRPC {}: {error}{hint}; retrying", endpoint.uri());
            last_connect_error = error;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    };

    if TEST_FAUCET {
        let response = lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await;
        tracing::debug!(name: "wallet.faucet_result", success = response.is_ok());
        let response = lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: "arosienarsoienaroisetn".to_owned() })).await;
        tracing::debug!(name: "wallet.faucet_result", success = response.is_ok());
        let response = lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await;
        tracing::debug!(name: "wallet.faucet_result", success = response.is_ok());
        FAUCET_Q.lock().unwrap().read_o += 1; // fake read
        let response = lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await;
        tracing::debug!(name: "wallet.faucet_result", success = response.is_ok());
    }

    const MAX_BLOCKS_TO_DOWNLOAD_AT_TIME: u64 = 1024;

    // NOTE: current model is to reorg this many blocks back
    // @Todo: checkpoint batching and rounded reorg rewinds. The meeting notes proposed
    // checkpoints every 8 or 16 blocks and rounding a reorg target down to the nearest
    // checkpoint; a later alternative considered 16/32 blocks and always syncing from the
    // start of one. Choose and document the interval before replacing per-block checkpoints.
    // @Todo: Wallets should follow a reorganization of any depth: rewind to the fork point the node
    // reports, bounded by the finalized height. The checkpoints below cover one rewind of this
    // distance, the same as librustzcash's PRUNING_DEPTH. The node follows reorganizations up to
    // MAX_BLOCK_REORG_HEIGHT deep, and one deeper than this distance needs a rescan, which a restart does.
    const REWIND_DISTANCE: u64 = 100;

    const T_ADDR_RECHECK_WINDOW: u64 = REWIND_DISTANCE;

    let mut stupid_thing_because_judah_is_tired_and_wants_this_to_work_properly = Vec::<TxId>::new();

    let genesis_hash = loop {
        match lightwallet_rpc(client.get_block(BlockId { height: 0, hash: Vec::new() })).await {
            Ok(block) => if let Some(hash) = block_hash(&block.into_inner()) { break hash },
            Err(err) => { tracing::warn!(name: "wallet.genesis_fetch_failed", error = %err) },
        }
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
    };
    // The node's network, for finalizer addresses' text form. A node that names no network the
    // wallet knows gets asked again: an address written for the wrong network is refused there.
    let node_chain = loop {
        match lightwallet_rpc(client.get_lightd_info(Empty {})).await {
            Ok(info) => {
                let chain_name = info.into_inner().chain_name;
                match network_from_chain_name(&chain_name) {
                    Some(network) => break NodeChain { network, id: genesis_hash },
                    None => tracing::warn!(name: "wallet.unknown_chain_name", chain_name = %chain_name),
                }
            }
            Err(err) => { tracing::warn!(name: "wallet.lightd_info_fetch_failed", error = %err) },
        }
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
    };

    wallet_state.lock().unwrap().chain = Some(node_chain);

    let mut roster: Vec<RosterMember> = Vec::new();
    let mut pow_cache = PoWCache::new(0, genesis_hash);
    // NOTE: checkpoints allow us to reset the tree after a reorg & also create spend anchors.
    // Retention must exceed one rewind.
    const CHECKPOINTS_N: usize = (REWIND_DISTANCE + 1) as usize;
    let mut orchard_tree = OrchardShardTree::new(shardtree::store::memory::MemoryShardStore::empty(), CHECKPOINTS_N);
    orchard_tree.checkpoint(BlockHeight(0)).unwrap();

    const MAX_TXS_TO_DOWNLOAD_AT_TIME: u64 = 512;
    // TODO: this is bad and should be replaced
    let mut in_flight_tx_requests = HashSet::<TxId>::new();
    let mut in_flight_tx_join_set = tokio::task::JoinSet::new();

    // TODO: full sync should have continously-full circular-buffer pipeline of requests for chunks
    // of increasing height that gets cleared when a reorg is found or we know we're at the tip.
    // TODO: randomly sync from a list of multiple lightwalletd servers to reduce info leakage/blind trust.
    //       difficulty: handling discrepancies between them

    let mut mempool_client = client.clone();
    // NOTE: having a channel/queue that we push into async lets us do reasonable sync event reading
    let (mempool_send, mut mempool_recv) = tokio::sync::mpsc::channel::<RawTransaction>(512);
    tokio::spawn(async move {
        'mempool_reconnect: loop {
            match lightwallet_rpc(mempool_client.get_mempool_stream(Empty {})).await {
                Ok(s) => {
                    let mut strm = s.into_inner();
                    loop {
                        // An idle mempool is normal, unlike an incomplete sync response.
                        // This separate task must not reconnect just because no transactions arrive.
                        match strm.message().await {
                            Ok(Some(tx)) => {
                                // println!("MEMPOOL: got new message");
                                if let Err(err) = mempool_send.send(tx).await {
                                    tracing::warn!(name: "wallet.mempool_channel_closed", "Wallet mempool receiver closed");
                                    break;
                                }
                            }
                            Ok(None) => {
                                // println!("MEMPOOL: no more messages (will reconnect shortly)");
                                break;
                            }
                            Err(err) => {
                                tracing::warn!(name: "wallet.mempool_stream_failed", error = %err);
                                break; // we can still update with the blocks we got, we don't need to fully reset
                            }
                        }
                    }
                }

                Err(err) => {
                    tracing::warn!(name: "wallet.mempool_stream_failed", error = %err);
                }
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
        }
    });

    fn block_rng_from_heights(heights: (u64, u64)) -> BlockRange {
        BlockRange {
            // Empty means the server's default: all shielded pools.
            pool_types: Vec::new(),
            start: Some(BlockId { height: heights.0, hash: Vec::new() }),
            end:   Some(BlockId { height: heights.1, hash: Vec::new() }),
        }
    }

    wallet_state.lock().unwrap().wallet_is_init = true; // TODO: consider only doing this after an initial sync success

    let mut auto_spend = (false,);

    // Instant counts from boot on Windows, so plain subtraction panics when the machine has
    // been up for less than the offset. Fall back to no backdating: the first shield then
    // waits out one cooldown period instead of being eligible immediately.
    let mut faucet_shield_cooldown_instant = Instant::now()
        .checked_sub(Duration::from_secs(1000))
        .unwrap_or_else(Instant::now);

    // The count and total of the miner's transparent outputs when its shield last failed to
    // build. The same outputs fail the same way, so the shield waits for them to change.
    let mut failed_shield_utxos: Option<(usize, u64)> = None;
    let mut failed_user_shield_utxos: Option<(usize, u64)> = None;

    let mut proposed_faucet = ProposedTx::EMPTY;
    let mut proposed_miner_shield = ProposedTx::EMPTY;
    let mut proposed_user_shield = ProposedTx::EMPTY;
    let mut proposed_stake = ProposedTx::EMPTY;
    let mut proposed_send = ProposedTx::EMPTY;
    let mut proposed_merge = ProposedTx::EMPTY;
    let mut merge_sender: Option<tokio::sync::oneshot::Sender<Result<String, String>>> = None;
    let mut merge_txid: Option<TxId> = None;

    let mut rpc_stake: Option<(ProposedTx, tokio::sync::oneshot::Sender<Result<WalletStakingActionReply, String>>)> = None;
    let mut rpc_send:  Option<(ProposedTx, tokio::sync::oneshot::Sender<Result<WalletSendReply, String>>)> = None;

    let mut wallet_state_push_time = Instant::now();

    let mut just_init_new_tx = false;
    // Debug: WALLET_FORCE_REWIND_AT=<height> fires a single deep rewind of the request
    // window once the scan front passes that height, reproducing the reorg rewind path
    // without needing a real reorg.
    let mut forced_rewind_at: Option<u64> = std::env::var("WALLET_FORCE_REWIND_AT").ok().and_then(|s| s.parse().ok());

    let mut resync_c = 0;
    'outer_sync: loop {
        if TEST_FAUCET {
            let response = lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await;
            tracing::debug!(name: "wallet.faucet_result", success = response.is_ok());
            let response = lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: miner_ua_str.clone() })).await;
            tracing::debug!(name: "wallet.faucet_result", success = response.is_ok());
        }

        if !just_init_new_tx && resync_c > 0 {
            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
        }
        resync_c += 1;
        just_init_new_tx = false;

        // NOTE: this is desynced from local_tip because we need to speculatively request blocks
        // further back than the chain divergence on reorg to find out where it occurred
        let mut req_start_h = pow_cache.next_tip_h-1;

        if let Some(at) = forced_rewind_at {
            if req_start_h > at {
                forced_rewind_at = None;
                req_start_h = req_start_h.saturating_sub(REWIND_DISTANCE);
                tracing::debug!(name: "wallet.rewind_forced", blocks = REWIND_DISTANCE, height = pow_cache.next_tip_h - 1);
            }
        }

        // NOTE: if you're dealing with multiple wallets, you don't want to resync all blocks for each
        // of them. They can all sync from the same blocks.
        // TODO: this needs to be a bit more complicated to handle arbitrarily many transparent addresses
        let (new_blocks, t_txs, mut sync_from_i, req_rng, prev_tip_chain_state):
            (Vec<CompactBlock>, Vec<(BlockHeight, Transaction, usize, usize)>, Option<usize>, (u64, u64), ChainState) =
             'sync_find_continuation_point: loop
        {
            // GET THE CURRENT STATE OF THE WORLD ////////////////////
            // BATCH NETWORK REQUESTS
            let (tree_state_res, lightd_res, block_range_res, req_rng) = {
                use std::future::Ready;
                // NOTE: clients are cheap to clone, and this is recommended in docs:
                // REF: https://docs.rs/tonic/0.14.2/tonic/client/index.html
                let (mut client0, mut client1) = (client.clone(), client.clone());
                let req_rng = (req_start_h + 1, req_start_h + MAX_BLOCKS_TO_DOWNLOAD_AT_TIME);

                // println!("cache at {}, downloading blocks: {}-{}",
                //     pow_cache.next_tip_h-1, block_range.start.clone().unwrap().height, block_range.end.clone().unwrap().height);
                let (tree_state_res, lightd_res, block_range_res) = tokio::join!(
                    lightwallet_rpc(client.get_tree_state(BlockId {height: req_start_h, hash: Vec::new()})),
                    lightwallet_rpc(client0.get_lightd_info(Empty {})),
                    lightwallet_rpc(client1.get_block_range(block_rng_from_heights(req_rng))),
                );
                (tree_state_res, lightd_res, block_range_res, req_rng)
            };

            //- ROSTER
            // TODO: batch
            match lightwallet_rpc(client.get_roster(Empty{})).await {
                Err(err) => tracing::warn!(name: "wallet.roster_fetch_failed", error = %err),
                Ok(res) => {
                    let roster_bytes = res.into_inner().data;
                    match decode_roster_bytes(&roster_bytes, &genesis_hash) {
                        Ok(new_roster) => {
                            for member in &new_roster {
                                let voting_power_check: u64 = member.txids.iter().map(|txid| txid.zats).sum();
                                if member.voting_power != voting_power_check {
                                    tracing::warn!(name: "wallet.voting_power_mismatch", reported = member.voting_power, computed = voting_power_check);
                                }
                            }
                            roster = new_roster;
                        }
                        Err(err) => tracing::warn!(name: "wallet.roster_decode_failed", error = ?err),
                    }

                    let wallet_roster = roster
                        .iter()
                        .map(|member| WalletRosterMember{
                            pub_key: member.pub_key,
                            voting_power: member.voting_power,
                            txids: member.txids.clone(),
                            finalizer_address: member.finalizer_address
                        })
                    .collect::<Vec<WalletRosterMember>>();
                    tracing::debug!(name: "wallet.roster", members = wallet_roster.len());
                    wallet_state.lock().unwrap().roster = wallet_roster;
                }
            }


            // NETWORK TIP HEIGHT
            // NOTE: I think this is only needed for telling the user how sync'd we are?
            match lightd_res {
                Ok(info) => {
                    let info = info.into_inner();
                    let h = info.block_height;
                    let Ok(network_tip_h) = <u32>::try_from(h) else {
                        tracing::warn!(name: "wallet.invalid_height", "lightd network tip height not representable in 32 bits: {h}");
                        continue 'outer_sync; // TODO: don't continue if it's not actually critical
                    };

                    // The wallet builds transactions against its own hardcoded network parameters, and the
                    // node rejects every transaction whose branch ID differs from its own.
                    let branch_mismatch = u32::from_str_radix(&info.consensus_branch_id, 16).ok().and_then(|node_branch| {
                        let wallet_branch = u32::from(BranchId::for_height(network, LRZBlockHeight::from_u32(network_tip_h)));
                        (node_branch != wallet_branch).then_some((node_branch, wallet_branch))
                    });
                    if branch_mismatch != user_wallet.branch_mismatch {
                        match branch_mismatch {
                            Some((node_branch, wallet_branch)) => tracing::error!(name: "wallet.branch_mismatch", height = %network_tip_h, node_branch = %format_args!("{node_branch:08x}"), wallet_branch = %format_args!("{wallet_branch:08x}"), "Transaction building suspended"),
                            None => tracing::info!(name: "wallet.branch_recovered", height = %network_tip_h),
                        }
                    }

                    // AFAICT there's no downside to updating these as frequently as possible, even if the
                    // rest of sync is lagging behind
                    for wallet in [&mut miner_wallet, &mut user_wallet] {
                        wallet.chain_tip_h = BlockHeight(network_tip_h);
                        wallet.branch_mismatch = branch_mismatch;
                    }
                },
                Err(err) => {
                    tracing::warn!(name: "wallet.server_info_failed", error = %err);
                    continue 'outer_sync; // TODO: don't continue if it's not actually critical
                }
            }


            // PREV CHAIN STATE
            // TODO: do we need to redownload this? surely we have it locally (and catch reorgs without it)
            //       maybe we don't get enough info to compute it in CompactBlocks...
            let prev_tip_chain_state: ChainState = {
                let tree_state = match tree_state_res {
                    Ok(tree_state) => tree_state.into_inner(),
                    Err(err) => {
                        tracing::warn!(name: "wallet.tree_state_fetch_failed", error = %err);
                        continue 'outer_sync;
                    }
                };

                match tree_state.to_chain_state() {
                    Ok(chain_state) => chain_state,
                    Err(err) => {
                        tracing::warn!(name: "wallet.tree_state_invalid", height = ?req_start_h, error = ?err);
                        continue 'outer_sync;
                    }
                }
            };

            // START DOWNLOADS FOR FULL TRANSACTIONS
            // TODO: fairer requests
            for (wallet_i, wallet) in [&mut miner_wallet, &mut user_wallet].into_iter().enumerate() {
                for tx in &wallet.txs {
                    // TODO: trigger whenever we see a tx we want more info on
                    if in_flight_tx_requests.len() >= MAX_TXS_TO_DOWNLOAD_AT_TIME as usize {
                        break;
                    }

                    if tx.is_on_bc() &&
                        tx.part_flags != TxParts::FULL_TX &&
                        // (tx.part_flags & TxParts::MEMO) == 0 &&
                            in_flight_tx_requests.get(&tx.txid).is_none()
                    {
                        in_flight_tx_requests.insert(tx.txid);

                        let mut client = client.clone();
                        let txid = tx.txid;
                        let filter = TxFilter{ hash: txid.as_ref().to_vec(), ..Default::default() };
                        let _abort_handle = in_flight_tx_join_set.spawn(async move {
                            let str = format!("download {txid:?}");
                            let tz = Timer::scope(&str);
                            (
                                txid,
                                wallet_i,
                                match lightwallet_rpc(client.get_transaction(filter)).await {
                                    Err(err) => {
                                        tracing::warn!(name: "wallet.transaction_fetch_failed", error = %err);
                                        None
                                    }
                                    Ok(v) => Some(v.into_inner())
                                }
                            )
                        });
                    }
                }
            }

            // COMPACT BLOCKS - DOWNLOAD
            let mut new_blocks: Vec<CompactBlock> = match block_range_res {
                Ok(blocks) => read_block_range(&mut blocks.into_inner(), req_rng).await,
                Err(err) => {
                    tracing::warn!(name: "wallet.block_range_failed", error = %err);
                    continue 'outer_sync;
                }
            };

            // COMPACT BLOCKS - VALIDATE & CACHE
            let nothing_to_sync = (Vec::new(), Vec::new(), None, req_rng, ChainState::empty(LRZBlockHeight::from_u32(0), zcash_primitives::block::BlockHash([0; 32])));
            let mut sync_from_i = None;
            if new_blocks.len() > 0 {
                // TODO: max of this & finalised height
                {
                    let i = 0;
                    // NOTE: here we always truncate back to the first block in a range that overlaps ours
                    // ALT: loop over the range to find the discontiguity. The downside of this is that
                    // we'd need to be serially dependent on requesting the tree state at that point,
                    // and that also provides another race condition for out-of-sync data.
                    // TODO: determine whether we actually need tree/chain state (commitment trees etc) for syncing
                    // for i in 0..new_blocks.len()
                    let Ok(prev_hash) = <[u8;32]>::try_from(&new_blocks[i].prev_hash[..]) else {
                        tracing::warn!(name: "wallet.invalid_parent_hash", height = new_blocks[i].height, length = new_blocks[i].prev_hash.len());
                        continue 'outer_sync;
                    };

                    let expected_prev_hash = new_blocks[i].height.checked_sub(1).and_then(|h| pow_cache.hash_at_h(h));
                    if i == 0 {
                        let mut needs_resync = false;
                        if prev_hash != prev_tip_chain_state.block_hash().0 {
                            tracing::debug!(name: "wallet.reorg_detected", "non-atomic API meant block range & chain-state are torn reads: {} vs {}", zcash_primitives::block::BlockHash(prev_hash), prev_tip_chain_state.block_hash());
                            needs_resync = true;
                        }
                        if Some(prev_hash) != expected_prev_hash {
                            tracing::debug!(name: "wallet.reorg_detected", height = new_blocks[0].height, received = %zcash_primitives::block::BlockHash(prev_hash), expected = ?expected_prev_hash.map(zcash_primitives::block::BlockHash));
                            needs_resync = true;
                        }
                        if needs_resync {
                            tracing::debug!(name: "wallet.reorg_detected", "Restarting scan after a chain discontinuity");
                            let Some(lower_start_h) = rewound_start_h(req_start_h, REWIND_DISTANCE) else {
                                tracing::warn!(name: "wallet.no_common_block", "The server's blocks do not join the wallet's chain at any height");
                                break 'sync_find_continuation_point nothing_to_sync;
                            };
                            req_start_h = lower_start_h;
                            continue 'sync_find_continuation_point;
                        }
                    }
                    // else {
                    //     if Some(prev_hash) != expected_prev_hash {
                    //         // desync occurred within the existing range
                    //         first_new_block_i = i-1;
                    //         break;
                    //     }
                    // }
                }


                cache_valid_blocks(&mut pow_cache, &mut new_blocks);
                // TODO: if this changes we need to skip to the equivalent on the transparent txs
                sync_from_i = (!new_blocks.is_empty()).then_some(0);
            }

            if sync_from_i.is_none() {
                // println!("nothing to sync");
                break nothing_to_sync;
            }
            tracing::debug!(name: "wallet.blocks_downloaded", from_height = new_blocks.first().unwrap().height, to_height = new_blocks.last().unwrap().height);

            let compact_block_max_h = new_blocks.last().expect("non-empty vector").height;

            // TRANSPARENT TRANSACTIONS
            // TODO: this should no longer be tied to updating when compact blocks do now that we have independent streams
            let mut new_t_txs = Vec::<(BlockHeight, Transaction, /*wallet_i*/usize, /*strm_i*/usize)>::new();
            let wallets = [&mut miner_wallet, &mut user_wallet]; // wallet_i order: miner, user (everywhere)
            for wallet_i in 0..2 {
                'strms_t_sync: for strm_i in 0..wallets[wallet_i].strms.len() {
                    // ********************************************************************************
                    // TODO IMPORTANT: the indexer can "succeed" without actually giving us all the txs
                    // in the range we requested...
                    // So we keep re-requesting the info in a trailing window...
                    // LRZ/lightwallet_server/Zebra *should* return an error when iterating through the t_txs
                    // they also *shouldn't* return out-of-range responses
                    // ********************************************************************************
                    let strm_sync_h = wallets[wallet_i].strms[strm_i].sync_h;
                    let t_addr_str = wallets[wallet_i].strms[strm_i].t_addr.encode(network);
                    let t_req_rng = (
                        (strm_sync_h.0 as u64).saturating_sub(T_ADDR_RECHECK_WINDOW).max(1),
                        compact_block_max_h.min(strm_sync_h.0 as u64 + MAX_BLOCKS_TO_DOWNLOAD_AT_TIME)
                    );
                    let t_txs_res = lightwallet_rpc(client.get_taddress_txids(TransparentAddressBlockFilter {
                        address: t_addr_str.clone(),
                        range: Some(block_rng_from_heights(t_req_rng)),
                    })).await;

                    let mut t_failed_at_h = None;
                    let mut new_raw_t_txs: Vec<RawTransaction> = Vec::new();
                    let (mut min_t_h, mut max_t_h) = (u64::MAX, 0);
                    match t_txs_res {
                        Ok(t_txs) => {
                            tracing::debug!(name: "wallet.transparent_scan", "Downloading t txs in {}-{} for {wallet_i}.{strm_i}/{t_addr_str}", t_req_rng.0, t_req_rng.1);
                            let mut tx_stream = t_txs.into_inner();
                            loop {
                                match next_stream_message(&mut tx_stream).await { // TODO: bulk await these?
                                    Ok(Some(tx)) => {
                                        min_t_h = min_t_h.min(tx.height);
                                        max_t_h = max_t_h.max(tx.height);
                                        new_raw_t_txs.push(tx)
                                    }
                                    Ok(None) => break,
                                    Err(err) => {
                                        if err.code() != tonic::Code::OutOfRange {
                                            tracing::warn!(name: "wallet.transaction_fetch_failed", error = %err);
                                            // NOTE: this is overly conservative
                                            t_failed_at_h = Some(failed_scan_h(&new_raw_t_txs, t_req_rng.1));
                                        }
                                        break; // we can still update with the txs we got, we don't need to fully reset
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            tracing::warn!(name: "wallet.block_range_failed", error = %err);
                            continue 'strms_t_sync;
                        }
                    };
                    if new_raw_t_txs.len() > 0 {
                        tracing::debug!(name: "wallet.transparent_scan", "downloaded transparent txs for {} at heights {}-{} (fail: {:?})", t_addr_str, min_t_h, max_t_h, t_failed_at_h);
                    }

                    // convert from RawTransactions to Transactions
                    for tx_i in 0..new_raw_t_txs.len() {
                        // ********************************************************************************
                        // TODO IMPORTANT: we can get the mined block hash for txs *individually* if we
                        // go through the JSON-RPC version of getrawtransaction (but none of the stream
                        // wrappers for it). Otherwise we're blindly assuming these match up with the
                        // previous CompactBlocks by height... This can be bad at least between syncs.
                        // I'm not currently clear if this causes persistent issues, as we *should* be
                        // dropping these if they're above a reorg next time we detect it via CompactBlock.
                        // ********************************************************************************

                        let raw_tx = &new_raw_t_txs[tx_i];

                        let h = match bc_h_from_raw_tx_h(raw_tx.height) {
                            Some(None) => {
                                tracing::debug!(name: "wallet.sidechain_transaction_skipped", "found sidechain transparent tx that we don't have height for, skipping...");
                                continue;
                            }
                            Some(Some(h)) => h,
                            None => break, // read error
                        };

                        if ! h.is_in_block() {
                            break;
                        }
                        if u64::from(h.0) > compact_block_max_h {
                            break; // @in_step_sync
                        }

                        let tx = match Transaction::read(&raw_tx.data[..], BranchId::for_height(network, LRZBlockHeight::from_u32(h.0))) {
                            Ok(tx) => tx,
                            Err(err) => {
                                tracing::warn!(name: "wallet.transaction_decode_failed", height = %h);
                                t_failed_at_h = Some(raw_tx.height); // this will be < the previous val
                                                                     // @in_step_sync
                                                                     // remove everything at the failed height
                                while new_t_txs.len() > 0 {
                                    if new_t_txs.last().unwrap().0 != h {
                                        break;
                                    }
                                    new_t_txs.pop();
                                }
                                break;
                            }
                        };
                        new_t_txs.push((h, tx, wallet_i, strm_i));
                    }

                    let sync_h = BlockHeight(if let Some(fail_h) = t_failed_at_h {
                        fail_h.saturating_sub(1).try_into().unwrap() // NOTE: this means we can *advance* past (theoretically) empty heights up to the first failure
                    } else {
                        t_req_rng.1.try_into().unwrap() // NOTE: the heights are inclusive
                    });
                    wallets[wallet_i].strms[strm_i].sync_h = strm_sync_h.max(sync_h); // TODO: *all* at height?
                }
            }

            // truncate compact blocks to match transparent // @in_step_sync
            // if let Some(h) = t_failed_at_h {
            //     // ALT: partition_point then truncate
            //     while new_blocks.len() > 0 {
            //         if new_blocks.last().unwrap().height < h {
            //             break;
            //         }
            //         new_blocks.pop();
            //     }

            //     if new_blocks.len() == 0 {
            //         sync_from_i = None;
            //     }

            //     if let Some(hash) = pow_cache.hash_at_h(h) {
            //         pow_cache.push_new_tip(h, hash);
            //     }
            // }

            break (new_blocks, new_t_txs, sync_from_i, req_rng, prev_tip_chain_state);
        };

        let wallets_sync_h = BlockHeight((pow_cache.next_tip_h-1).try_into().unwrap());
        let network_tip_h = user_wallet.chain_tip_h;
        for wallet in [&mut miner_wallet, &mut user_wallet] {
            wallet.sync_h = wallets_sync_h;
        }

        // let mut orchard_frontier = prev_tip_chain_state.final_orchard_tree().clone();
        // let mut orchard_tree = incrementalmerkletree::frontier::CommitmentTree::from_frontier(&orchard_frontier);
        // println!("orchard root at {:?} tree: size={} {:?}", prev_tip_chain_state.block_height(), shard_tree_size(orchard_tree), shard_tree_root(orchard_tree));


        //-- REORG
        // TODO: double check mempool invalidation sequences correctly with async read (account for tip height on downloaded tx)
        let mut reorg_failed: Vec<(usize, TxId)> = Vec::new();
        if let Some(start_block_i) = sync_from_i {
            // the regime is basically "always reorg", but that's often a no-op
            // truncate wallet for everything below height
            let sync_start_h = <u32>::try_from(new_blocks[start_block_i].height).expect("successfully converted above");
            let block_h = BlockHeight(sync_start_h);
            let last_block_h = block_h.sat_sub(1);

            match orchard_tree.truncate_to_checkpoint(&last_block_h) { // N.B. checkpoints are at the *end* of their block
                Ok(true) => (),
                res => tracing::error!(name: "wallet.checkpoint_rewind_failed", height = %last_block_h, result = ?res, tree_size = shard_tree_size(&orchard_tree), "Rewind exceeded checkpoint retention; spends will be invalid until restart"),
            }

            for (wallet_i, wallet) in [&mut miner_wallet, &mut user_wallet].into_iter().enumerate() {
                for txid in rewind_wallet(wallet, block_h, network_tip_h) {
                    reorg_failed.push((wallet_i, txid));
                }
            }
        }

        // Cross-check our commitment tree against the node's own, at the height just
        // before the downloaded range. `orchard_tree` holds Ironwood actions (see
        // read_compact_tx), so it is compared with the node's Ironwood tree. Silent while healthy; prints every iteration once
        // the tree has diverged (e.g. after a rewind deeper than checkpoint retention).
        if sync_from_i.is_some() {
            let check_h = req_rng.0.saturating_sub(1);
            if (u32::from(prev_tip_chain_state.block_height()) as u64) == check_h {
                if let Ok(Some(wallet_root)) = orchard_tree.root_at_checkpoint_id_caching(&BlockHeight(check_h as u32)) {
                    let node_root = prev_tip_chain_state.final_ironwood_tree().root();
                    if wallet_root.to_bytes() != node_root.to_bytes() {
                        tracing::error!(name: "wallet.tree_mismatch", height = check_h, wallet_root = ?wallet_root, node_root = ?node_root, tree_size = shard_tree_size(&orchard_tree));
                    }
                }
            }
        }

        //-- ADD/REVALIDATE TRANSPARENT TXS (and attached shielded data)
        {
            // see note above on transparent syncing
            // let sync_start_h = if let Some(start_block_i) = sync_from_i {
            //     <u32>::try_from(new_blocks[start_block_i].height).expect("successfully converted above")
            // } else {
            //     req_rng.0.try_into.expect("fits in u32")
            // };
            let wallets = [&mut miner_wallet, &mut user_wallet]; // wallet_i order: miner, user (everywhere)
            let keys = [
                PreparedKeys::from_ufvk_all(&wallets[0].accounts[0].ufvk),
                PreparedKeys::from_ufvk_all(&wallets[1].accounts[0].ufvk),
            ];
            for t_tx_i in 0..t_txs.len() {
                // kinda @in_step_sync
                let block_h = t_txs[t_tx_i].0;
                let tx = &t_txs[t_tx_i].1;
                let wallet_i = t_txs[t_tx_i].2;
                let strm_i   = t_txs[t_tx_i].3;

                let mut insert_i = 0;
                if let Some(()) = read_full_tx(wallets[wallet_i], wallets[wallet_i].strms[strm_i].account_id, &keys[wallet_i], block_h, tx, &mut insert_i, TxStatus::OnBc) {
                }
            }
        }

        //-- READ DOWNLOADED MEMPOOL TXS (if we're close to sync'd)
        // if network_tip_h.0 <= wallets_sync_h.0 + 10 // TODO: we want this on the download start
        {
            // TODO: maybe wait until we're ~block-synced before doing this
            // NOTE: assumes we can keep up... maybe dropping with some feedback about that is better?
            let wallets = [&mut miner_wallet, &mut user_wallet];
            let keys = [
                PreparedKeys::from_ufvk_all(&wallets[0].accounts[0].ufvk),
                PreparedKeys::from_ufvk_all(&wallets[1].accounts[0].ufvk),
            ];
            let insert_idxs = [&mut 0, &mut 0];

            while let Ok(raw_tx) = mempool_recv.try_recv() {
                tracing::debug!(name: "wallet.mempool_transaction_received", height = raw_tx.height, tip_height = wallets[0].chain_tip_h.0);
                // NOTE: expected LRZ height different from abstract mempool height
                match Transaction::read(&raw_tx.data[..], BranchId::for_height(network, LRZBlockHeight::from_u32(network_tip_h.0 + 1))) {
                    Err(err) => {
                        tracing::warn!(name: "wallet.mempool_transaction_invalid", error = ?err);
                        // NOTE: as mempool txs are not sequenced, it seems reasonable to just ignore
                        // invalid ones without skipping the rest
                    }
                    Ok(tx) => {
                        for i in (if run_faucet { 0 } else { 1 })..2 {
                            read_full_tx(wallets[i], 0, &keys[i], BlockHeight::MEMPOOL, &tx, insert_idxs[i], TxStatus::OnBc);
                        }
                    }
                }
            }
        }


        //-- ADD/REVALIDATE SHIELDED TXS FROM NEW BLOCKS -- CANONICAL "SPINE"
        if let Some(start_block_i) = sync_from_i {
            let sync_start_h = <u32>::try_from(new_blocks[start_block_i].height).expect("successfully converted above");
            tracing::debug!(name: "wallet.scan_range", cache_height = pow_cache.next_tip_h - 1, from_height = new_blocks.first().unwrap().height, to_height = new_blocks.last().unwrap().height);

            let rng_start_orchard_tree_size = shard_tree_size(&orchard_tree);

            // A wallet that is not the faucet skips trial-decrypting for the miner wallet; the
            // user wallet then appends the tree's leaves.
            let first_wallet_i = if run_faucet { 0 } else { 1 };
            for (wallet_i, wallet) in [&mut miner_wallet, &mut user_wallet].into_iter().enumerate().skip(first_wallet_i) {
                let mut next_orchard_pos = rng_start_orchard_tree_size;
                let keys = PreparedKeys::from_ufvk_ivks(&wallet.accounts[0].ufvk); // NOTE: can't use ovk for CompactTx
                let mut insert_i = 0;
                for block in &new_blocks {
                    let block_h = BlockHeight(block.height.try_into().unwrap());
                    update_insert_i(&wallet.txs, &mut insert_i, block_h);


                    //-- INCORPORATE SHIELDED TRANSACTIONS FROM COMPACT BLOCK
                    'tx_iter: for tx in &block.vtx {
                        if let (txid, true, true) = read_compact_tx(wallet, 0, &keys, block_h, tx, &mut next_orchard_pos, &mut insert_i, &mut orchard_tree) {
                            // println!("found our compact tx: {txid:?}");
                        }
                    }

                    // NOTE: simple approach: checkpoint every block
                    // => allows for easy reorgs & witnesses
                    // @Cleanup: the tree is shared by every wallet, so the block loop should be
                    // the outer one and each block checkpointed once, after every wallet has
                    // scanned it. As written, later passes only ever re-offer ids the tree already
                    // has, and the equality guard exists solely to suppress that.
                    if next_orchard_pos == shard_tree_size(&orchard_tree) {
                        orchard_tree.checkpoint(block_h);
                        // println!("checkpoint: orchard root at {:?} tree: size={} {:?}", block_h, shard_tree_size(&orchard_tree), shard_tree_root(&orchard_tree));
                    } else if wallet_i == first_wallet_i {
                        // Only the first wallet scanned appends leaves. By the time the later ones
                        // walk the same blocks the tree already holds the whole range, so being
                        // unequal here is normal for them and means nothing. On the appending pass
                        // the scan position and the tree size advance in step, so being unequal
                        // means the tree holds leaves this scan did not put there. That block then
                        // gets no checkpoint, checkpoint ids stop being consecutive, and a reorg
                        // rewind can no longer find the exact id it truncates to.
                        tracing::error!(name: "wallet.checkpoint_missing", height = %block_h, position = %next_orchard_pos, tree_size = shard_tree_size(&orchard_tree), "Rewind target may be missing; spends will be invalid until restart");
                    }
                }
            }
        }


        //-- READ ANY DOWNLOADED FULL TXS
        if in_flight_tx_requests.len() > 0 {
            tracing::debug!(name: "wallet.downloads_in_flight", count = in_flight_tx_requests.len());
            let wallets = [&mut miner_wallet, &mut user_wallet];
            while let Some(tx_completion) = in_flight_tx_join_set.try_join_next() {
                let (txid, wallet_i, dl_result): (TxId, usize, Option<RawTransaction>) = match tx_completion {
                    Ok(v) => v,
                    Err(err) => {
                        tracing::warn!(name: "wallet.download_join_failed", error = ?err);
                        continue
                    }
                };

                // ALT: do (most of) this work in the task
                // ALT: we have the option for best-chain/height info of:
                // - update individual transactions ASAP (-> use returned height & is_outside_bc)
                // - try to keep all blocks self-consistent (-> use *current* height/is_outside_bc)
                //   (this may be different from the requested height)
                //   * Choosing this because currently block-reading is the only way we detect
                //     inconsistency around reorg; we don't want to add stale data here that never
                //     gets fixed
                tracing::debug!(name: "wallet.transaction_downloaded", %txid);
                in_flight_tx_requests.remove(&txid);
                if let (Some(raw_tx), Some(existing_tx_i)) = (dl_result, tx_position(&wallets[wallet_i], &txid)) {
                    let existing_tx = &wallets[wallet_i].txs[existing_tx_i];

                    let found_h = match bc_h_from_raw_tx_h(raw_tx.height) {
                        Some(None) => existing_tx.h, // on sidechain: use previously-spec'd height
                        Some(Some(h)) => {
                            if h != existing_tx.h {
                                tracing::debug!(name: "wallet.transaction_moved", %txid, from_height = %existing_tx.h, to_height = %h);
                            }
                            h
                        },
                        None => continue, // read error
                    };

                    // NOTE: there's a potential inconsistency here around branch id changes if we
                    // see it both before and after the change
                    let lrz_h = LRZBlockHeight::from_u32(if found_h.is_in_block() { found_h.0 } else { network_tip_h.0 });
                    let tx = match Transaction::read(&raw_tx.data[..], BranchId::for_height(network, lrz_h)) {
                        Ok(tx) => tx,
                        Err(err) => {
                            tracing::warn!(name: "wallet.transaction_unreadable", "failed to read tx at height {:?}/{found_h:?}/{lrz_h:?}", existing_tx.h);
                            continue;
                        }
                    };

                    tracing::debug!(name: "wallet.transaction_downloaded", %txid);
                    let keys = PreparedKeys::from_ufvk_all(&wallets[wallet_i].accounts[0].ufvk);

                    // read at the height the node reports, not the stale one we requested at:
                    // a mempool-requested tx that has since been mined must land at its block
                    read_full_tx(wallets[wallet_i], 0, &keys, found_h, &tx, &mut 0, existing_tx.status);
                }
            }
            tracing::debug!(name: "wallet.downloads_in_flight", count = in_flight_tx_requests.len());
        }

        //-- PUT BACK THE TXS THE REORG PASS FAILED THAT THE NODE STILL HOLDS
        // The reorg pass fails every tx at MEMPOOL on each new block, and counts on the mempool
        // stream to deliver the ones still waiting again. The stream starts over only once the
        // node has the new tip, so that copy mostly lands a pass late, and meanwhile the user sees
        // the send fail and its change vanish. A reorg rewinds REWIND_DISTANCE blocks, and a batch
        // cut short leaves mined txs above it showing as on a side chain. So ask the node about
        // each one neither the block scan nor the mempool stream has put back.
        if !reorg_failed.is_empty() {
            let mut lookups = tokio::task::JoinSet::new();
            let wallets = [&miner_wallet, &user_wallet];
            for (wallet_i, txid) in reorg_failed {
                if !awaits_restore(wallets[wallet_i], &txid) { continue; }
                let mut client = client.clone();
                let filter = TxFilter{ hash: txid.as_ref().to_vec(), ..Default::default() };
                lookups.spawn(async move { (wallet_i, lightwallet_rpc(client.get_transaction(filter)).await) });
            }
            let wallets = [&mut miner_wallet, &mut user_wallet];
            while let Some(lookup) = lookups.join_next().await {
                let Ok((wallet_i, Ok(raw_tx))) = lookup else { continue; };
                let raw_tx = raw_tx.into_inner();
                let Ok(tx) = Transaction::read(&raw_tx.data[..], BranchId::for_height(network, LRZBlockHeight::from_u32(network_tip_h.0 + 1))) else { continue; };
                let keys = PreparedKeys::from_ufvk_all(&wallets[wallet_i].accounts[0].ufvk);
                restore_pending_tx(wallets[wallet_i], &keys, raw_tx.height, &tx);
            }
        }

        //-- EXPIRE UNMINED TXS
        // The mempool stream delivers a tx once and nothing re-delivers a dropped one, so a tx
        // that hasn't reached a block by its expiry height is dead: no later block can hold it.
        // This runs after the block scan so the scan front is current.
        let wallets_sync_h = BlockHeight(u32::try_from(pow_cache.next_tip_h-1).unwrap());
        for wallet in [&mut miner_wallet, &mut user_wallet] {
            wallet.sync_h = wallets_sync_h;
            for account in &mut wallet.accounts {
                account.fully_detected_h = wallets_sync_h;
            }

            let mut expired = Vec::new();
            for tx in &wallet.txs {
                let Some(expiry_h) = tx.expiry_h else { continue; };
                let unmined = !tx.h.is_in_block() || !tx.is_on_bc();
                let already_hard = matches!(tx.status, TxStatus::HardFail(..));
                if unmined && !already_hard && expiry_h < wallets_sync_h {
                    expired.push((tx.txid, expiry_h));
                }
            }
            for (txid, expiry_h) in expired {
                let Some(tx_i) = tx_position(wallet, &txid) else { continue; };
                tracing::info!(name: "wallet.transaction_expired", wallet = wallet.name, %txid, expiry_height = %expiry_h);
                let mut tx = wallet.txs[tx_i].clone();
                // keep the stage it died from (SENT/MEMPOOL, or an earlier soft-fail's stage)
                let fail_stage = tx.status.to_any_fail().unwrap_or(tx.h);
                tx.status = TxStatus::HardFail(fail_stage, ErrBuf::from_str("expired unmined"));
                tx.h = expiry_h;
                let mut insert_i = 0;
                update_insert_i(&wallet.txs, &mut insert_i, tx.h);
                update_with_tx(wallet, tx, &mut insert_i);
            }
        }

        //-- RESEND REORGED-OUT TXS
        // The node does not return the transactions of a block that lost a reorg to its mempool,
        // so a tx of ours mined only there would never be mined again. Send every tx the reorg
        // pass soft-failed, from a block or the mempool, again once per scanned block until it
        // is back on the best chain or expires. A tx the node still holds is merely refused.
        let mut resends = Vec::new();
        for wallet in [&mut miner_wallet, &mut user_wallet] {
            wallet.sent_txs.retain(|_, sent| sent.expiry_h.map_or(true, |expiry_h| expiry_h >= wallets_sync_h));
            for tx in &wallet.txs {
                let TxStatus::SoftFail(stage) = tx.status else { continue; };
                if !(stage.is_in_block() || stage == BlockHeight::MEMPOOL) { continue; }
                let Some(sent) = wallet.sent_txs.get_mut(&tx.txid) else { continue; };
                if sent.resent_h == wallets_sync_h { continue; }
                sent.resent_h = wallets_sync_h;
                resends.push((wallet.name, tx.txid, sent.data.clone()));
            }
        }
        for (name, txid, data) in resends {
            match lightwallet_rpc(client.send_transaction(RawTransaction { data, height: 0 })).await {
                Ok(resp) if resp.get_ref().error_code == 0 => tracing::info!(name: "wallet.transaction_resent", wallet = name, %txid),
                Ok(resp) => tracing::warn!(name: "wallet.resend_rejected", wallet = name, %txid, error = %resp.get_ref().error_message),
                Err(status) => tracing::warn!(name: "wallet.resend_failed", wallet = name, %txid, error = %status),
            }
        }

        // Refresh reservations from both preparations and completed proofs, not just broadcasts.
        // Successful preparations add reservations immediately, so later actions in this round
        // cannot select the same note. Failed/cleared proposals release them next round.
        fn proposal_nullifiers(proposals: &[&ProposedTx]) -> Vec<orchard::note::Nullifier> {
            let mut nfs = Vec::new();
            for proposed in proposals {
                if !proposed.is_in_progress() { continue; }
                if let Some(prep) = proposed.prep.as_ref() {
                    nfs.extend(prep.o_inputs.iter().map(|spend| spend.note.nf));
                }
                if let Some(result) = proposed.tx_res.as_ref() {
                    for bundle in [result.transaction().orchard_bundle(), result.transaction().ironwood_bundle()].into_iter().flatten() {
                        nfs.extend(bundle.actions().iter().map(|action| *action.nullifier()));
                    }
                }
            }
            nfs
        }
        let mut user_proposals = vec![&proposed_send, &proposed_stake, &proposed_merge, &proposed_user_shield];
        if let Some((tx, _)) = rpc_send.as_ref() { user_proposals.push(tx); }
        if let Some((tx, _)) = rpc_stake.as_ref() { user_proposals.push(tx); }
        user_wallet.reserved_orchard_nfs = proposal_nullifiers(&user_proposals);
        miner_wallet.reserved_orchard_nfs = proposal_nullifiers(&[&proposed_faucet, &proposed_miner_shield]);
        let funding_values = user_wallet.ironwood_values();
        let eligible_balance: u64 = spend_order(&funding_values).iter().map(|&i| funding_values[i]).sum();
        let mut merge_update = None;
        if let Some(id) = merge_txid {
            let label = merge_tx_label(id);
            let merge = user_wallet.txs.iter().find(|tx| tx.txid == id);
            if let Some(tx) = merge {
                if let TxStatus::HardFail(_, error) = tx.status {
                    let mut state = wallet_state.lock().unwrap();
                    state.merge_error = format!("Merge {label} failed: {}", error.to_string().trim_end_matches('\0'));
                    state.merge_status.clear();
                    state.waiting_for_merge = false;
                    merge_txid = None;
                }
            }
            let mined = merge.filter(|tx| tx.is_on_bc() && tx.h.is_in_block());
            let confirmations = mined.map_or(0, |tx| tx.h.confirmations(user_wallet.confirmations_tip()));
            if merge_txid.is_none() { /* failure reported above */ }
            else if confirmations >= SPENDABLE_CONFIRMATIONS {
                merge_update = Some((false, format!("Merge confirmed ({SPENDABLE_CONFIRMATIONS} confirmations). You can now retry the payment.")));
                merge_txid = None;
            } else {
                merge_update = Some((true, format!("Merge {label}: waiting for confirmations ({confirmations}/{SPENDABLE_CONFIRMATIONS}).")));
            }
        }

        //-- SEND DATA TO UI
        {
            let mut miner_unshielded_funds = 0;
            let mut miner_shielded_pending_funds = 0;
            let mut miner_shielded_spendable_funds = 0;
            let miner_spend_h = BlockHeight(miner_wallet.chain_tip_h.0 + 1);
            let miner_maturing = maturing_coins(&miner_wallet.accounts[0].utxos, miner_spend_h);
            for txo in &miner_wallet.accounts[0].utxos {
                if utxo_is_mature(txo, miner_spend_h) { miner_unshielded_funds += txo.value.into_u64(); }
            }
            for note in &miner_wallet.accounts[0].unspent_orchard_notes {
                let val = note.note.value().inner();
                if note.recv_h.confirmations(miner_wallet.confirmations_tip()) >= SPENDABLE_CONFIRMATIONS {
                    miner_shielded_spendable_funds += val;
                } else {
                    miner_shielded_pending_funds += val;
                }
            }

            let mut user_unshielded_funds = 0;
            let mut user_shielded_pending_funds = 0;
            let mut user_shielded_spendable_funds = 0;
            let mut user_shielded_committed_funds = 0;
            let user_spend_h = BlockHeight(user_wallet.chain_tip_h.0 + 1);
            let user_maturing = maturing_coins(&user_wallet.accounts[0].utxos, user_spend_h);
            for txo in &user_wallet.accounts[0].utxos {
                if utxo_is_mature(txo, user_spend_h) { user_unshielded_funds += txo.value.into_u64(); }
            }

            let committed_nfs: Vec<_> = user_wallet.reserved_orchard_nfs.iter().copied()
                .chain(user_wallet.sent_txs.values().flat_map(|sent| sent.o_spends.iter().copied())).collect();

            for note in &user_wallet.accounts[0].unspent_orchard_notes {
                let val = note.note.value().inner();
                if committed_nfs.contains(&note.nf) {
                    user_shielded_committed_funds += val;
                } else if note.recv_h.confirmations(user_wallet.confirmations_tip()) >= SPENDABLE_CONFIRMATIONS {
                    user_shielded_spendable_funds += val;
                } else {
                    user_shielded_pending_funds += val;
                }
            }

            let user_txs = user_wallet.txs.clone();
            let miner_txs = miner_wallet.txs.clone();

            let (mut stake_positions_bonded, mut stake_positions_unbonded) = stake_positions(&user_wallet.txs, &genesis_hash);
            user_wallet.care_about_bonds = stake_positions_bonded.iter().map(|(bond, _, _)| bond.pk).chain(stake_positions_unbonded.iter().map(|(bond, _, _)| bond.pk)).collect();
            let ManualWallet { missing_bonds, care_about_bonds, .. } = &mut user_wallet;
            missing_bonds.retain(|bond_key, _| care_about_bonds.contains(bond_key));
            let stake_positions_burned: Vec<(ScanBond, u64)> = stake_positions_bonded.iter().map(|(bond, _, zats)| (bond, zats))
                .chain(stake_positions_unbonded.iter().map(|(bond, zats, _)| (bond, zats)))
                .filter(|(bond, _)| user_wallet.is_burned(&bond.pk))
                .map(|(bond, zats)| (bond.clone(), user_wallet.seen_bond_values.get(&bond.pk).copied().unwrap_or(*zats)))
                .collect();
            stake_positions_bonded.retain(|(bond, _, _)| !user_wallet.is_burned(&bond.pk));
            stake_positions_unbonded.retain(|(bond, _, _)| !user_wallet.is_burned(&bond.pk));
            let mut user_staked_funds = 0;
            let mut user_withdrawable_funds = 0;
            for (bond, _finalizer, latest_zats) in &mut stake_positions_bonded {
                if let Some(zats) = user_wallet.seen_bond_values.get(&bond.pk) {
                    *latest_zats = *zats;
                }
                user_staked_funds += *latest_zats;
            }
            for (bond, latest_zats, _) in &mut stake_positions_unbonded {
                if let Some(zats) = user_wallet.seen_bond_values.get(&bond.pk) {
                    *latest_zats = *zats;
                }
                // u64::MAX is the not-yet-known placeholder from above; adding it would
                // overflow (aborts under overflow-checks) and garble the balance.
                if *latest_zats != u64::MAX {
                    user_withdrawable_funds += *latest_zats;
                }
            }

            // Publish the latest positions snapshot for the wallet_staking_positions RPC:
            // active bonds grouped by target finalizer, unbonded ones split by the staking calendar.
            {
                let mut active: BTreeMap<PubKeyID, Vec<(ScanBond, u64)>> = BTreeMap::new();
                for (bond, finalizer, latest) in &stake_positions_bonded {
                    active.entry(*finalizer).or_default().push((bond.clone(), *latest));
                }
                let next_h = user_wallet.chain_tip_h.0.saturating_add(1);
                let (mut unbonding, mut withdrawable) = (Vec::new(), Vec::new());
                for (bond, latest_zats, unbonded_h) in &stake_positions_unbonded {
                    // don't serialize placeholders: latest still unknown, or initial never
                    // learned (seen_bond_values can correct latest but not initial)
                    if *latest_zats == u64::MAX || bond.initial_val == u64::MAX { continue; }
                    let from_h = withdrawable_from(*unbonded_h, next_h);
                    if from_h > next_h {
                        unbonding.push((bond.clone(), *latest_zats, from_h));
                    } else {
                        withdrawable.push((bond.clone(), *latest_zats));
                    }
                }
                rpc_state.publish_staking_positions((active, unbonding, withdrawable));
            }

            // is_in_progress() covers the whole SENT..=PROPOSED range (the stage constants
            // *descend* with progress, so a `>= PROPOSED` bound would admit only PROPOSED)
            fn push_if_proposed_tx(arr: &mut[WalletTx], n: &mut usize, proposed: &ProposedTx) -> bool {
                if proposed.is_in_progress() {
                    // TODO: ordering by sequence number?
                    arr[*n] = proposed.tx.clone();
                    *n += 1;
                    true
                } else {
                    false
                }
            }
            let mut user_local_txs = [WalletTx::EMPTY; 3];
            let mut user_local_txs_n = 0;
            let mut miner_local_txs = [WalletTx::EMPTY; 3];
            let mut miner_local_txs_n = 0;
            let waiting_for_send = push_if_proposed_tx(&mut user_local_txs, &mut user_local_txs_n, &proposed_send);
            let waiting_for_stake_to_finalizer = push_if_proposed_tx(&mut user_local_txs, &mut user_local_txs_n, &proposed_stake);
            let waiting_for_faucet = push_if_proposed_tx(&mut miner_local_txs, &mut miner_local_txs_n, &proposed_faucet);
            let waiting_for_shield = push_if_proposed_tx(&mut miner_local_txs, &mut miner_local_txs_n, &proposed_miner_shield);

            // CHEATING USER-VIEW OF FAUCET BUILD
            if proposed_faucet.is_user_faucet {
                let user_view_of_faucet_tx = ProposedTx {
                    tx: user_view_of_faucet_tx(&proposed_faucet.tx),
                    prep: None,
                    tx_res: None,
                    is_user_faucet: false,
                };
                push_if_proposed_tx(&mut user_local_txs, &mut user_local_txs_n, &user_view_of_faucet_tx);
            }

            let new_wallet_state_push_time = Instant::now();
            // println!("\n################ Wallet state period: {:#?}\n", new_wallet_state_push_time.duration_since(wallet_state_push_time));
            wallet_state_push_time = new_wallet_state_push_time;
            rpc_state.publish_spendable_funds(zcash_primitives::bft::WalletSpendableFunds {
                address: user_ua.encode(network),
                spendable_zats: eligible_balance,
                max_send_zats: max_ironwood_amount(&funding_values, false),
                max_stake_zats: max_ironwood_amount(&funding_values, true),
                eligible_note_count: spend_order(&funding_values).len(),
                max_notes_per_tx: MAX_IRONWOOD_SPENDS,
                pending_zats: user_shielded_pending_funds,
                committed_zats: user_shielded_committed_funds,
                unshielded_zats: user_unshielded_funds,
                maturing_zats: user_maturing.iter().map(|coin| coin.1).sum(),
                maturing_blocks: user_maturing.first().map_or(0, |coin| coin.0),
                tip_height: user_wallet.chain_tip_h.0,
            });

            // DO NOT DO ANY WORK AFTER THIS LOCK IS TAKEN
            let mut lock = wallet_state.lock().unwrap();
            lock.funding_values = funding_values;
            if let Some((waiting, status)) = merge_update {
                lock.waiting_for_merge = waiting;
                lock.merge_status = status;
            }
            lock.waiting_for_send = waiting_for_send;
            lock.waiting_for_faucet = waiting_for_faucet;
            lock.waiting_for_stake_to_finalizer = waiting_for_stake_to_finalizer;

            lock.user_local_txs = user_local_txs;
            lock.user_local_txs_n = user_local_txs_n;
            lock.miner_local_txs = miner_local_txs;
            lock.miner_local_txs_n = miner_local_txs_n;

            lock.user_txs = user_txs;
            lock.miner_txs = miner_txs;
            lock.miner_unshielded_funds = miner_unshielded_funds;
            lock.miner_maturing = miner_maturing;
            lock.miner_shielded_pending_funds = miner_shielded_pending_funds;
            lock.miner_shielded_spendable_funds = miner_shielded_spendable_funds;
            lock.miner_seen_h = miner_wallet.chain_tip_h.0;

            lock.user_unshielded_funds = user_unshielded_funds;
            lock.user_maturing = user_maturing;
            lock.user_shielded_pending_funds = user_shielded_pending_funds;
            lock.user_shielded_spendable_funds = user_shielded_spendable_funds;

            lock.stake_positions_bonded = stake_positions_bonded;
            lock.stake_positions_unbonded = stake_positions_unbonded;
            lock.stake_positions_burned = stake_positions_burned;

            lock.wallets_sync_h = wallets_sync_h.0.into();
            lock.wallets_tip_h = network_tip_h.0.into();

            lock.staked_balance = user_staked_funds;
            lock.withdrawable_balance = user_withdrawable_funds;
        }


        // Anchor debugging
        // {
        //     for i in 0..miner_wallet.chain_tip_h.0 {
        //         let orchard_anchor_h = BlockHeight(i);
        //         let try_anchor = match orchard_tree.root_at_checkpoint_id(&orchard_anchor_h).expect("Infallible MemoryShardStore") {
        //             Some(root) => Some(orchard::Anchor::from(root)),
        //             None => {
        //                 println!("tx build: couldn't get anchor at {orchard_anchor_h:?}");
        //                 None
        //             }
        //         };
        //         println!("wallet compute anchor {} => {:?}", i, try_anchor);
        //     }
        // }

        if faucet_shield_cooldown_instant.elapsed().as_secs() > 15 && !proposed_miner_shield.is_in_progress() {
            // The spendable coins, so a coinbase coming of age retries a shield it was too young for.
            let values = spendable_utxo_values(&miner_wallet.accounts[0].utxos, &miner_wallet.t_spends_in_flight(), BlockHeight(miner_wallet.chain_tip_h.0 + 1));
            let utxo_state = (values.iter().filter(|&&v| v > 0).count(), values.iter().sum::<u64>());
            if run_faucet && failed_shield_utxos != Some(utxo_state) {
                let memo = MemoBytes::from_bytes("shielding notes".as_bytes()).unwrap();
                let ok = miner_wallet.shield_transparent_zats(network, &mut proposed_miner_shield, &mut client, &miner_usk, 1000000000, &orchard_tree, memo).is_ok();
                tracing::debug!(name: "wallet.action_attempt", action = "miner shield", ok);
                failed_shield_utxos = if ok { None } else { Some(utxo_state) };
            }

            // Mining to the default (transparent) address lands coinbase in the user wallet, so shield it too.
            // Sent transactions' coins are skipped when building, but one still being built or proven
            // isn't sent yet, so wait for those; the user's stakes and sends wait for this one likewise.
            let user_spend_in_progress = proposed_stake.is_in_progress() || proposed_send.is_in_progress()
                || rpc_stake.is_some() || rpc_send.is_some() || proposed_merge.is_in_progress();
            if !proposed_user_shield.is_in_progress() && !user_spend_in_progress {
                let values = spendable_utxo_values(&user_wallet.accounts[0].utxos, &user_wallet.t_spends_in_flight(), BlockHeight(user_wallet.chain_tip_h.0 + 1));
                // The spendable coins, not all of them, so a coin freed by an expired send or a
                // coinbase coming of age is retried.
                let utxo_state = (values.iter().filter(|&&v| v > 0).count(), values.iter().sum::<u64>());
                if let Some(zats) = user_shield_zats(&values) {
                    if failed_user_shield_utxos != Some(utxo_state) {
                        let memo = MemoBytes::from_bytes("shielding notes".as_bytes()).unwrap();
                        let ok = user_wallet.shield_transparent_zats(network, &mut proposed_user_shield, &mut client, &user_usk, zats, &orchard_tree, memo).is_ok();
                        tracing::debug!(name: "wallet.action_attempt", action = "user shield", ok);
                        failed_user_shield_utxos = if ok { None } else { Some(utxo_state) };
                    }
                }
            }
            faucet_shield_cooldown_instant = Instant::now();

            // also inspect bonds
            for bond_key in &user_wallet.care_about_bonds.clone() {
                match lightwallet_rpc(client.get_bond_info(zcash_client_backend::proto::service::BondInfoRequest { bond_key: bond_key.as_bytes().to_vec(), })).await {
                    Ok(response) => {
                        let info = response.into_inner();
                        user_wallet.missing_bonds.remove(bond_key);
                        user_wallet.seen_bond_values.insert(*bond_key, info.amount);
                        if let Ok(bond_txid) = <[u8; 32]>::try_from(info.version.as_slice()) {
                            user_wallet.seen_bond_txids.insert(*bond_key, TxId::from_bytes(bond_txid));
                        }
                    }
                    Err(e) if e.code() == tonic::Code::NotFound => {
                        let was_burned = user_wallet.is_burned(bond_key);
                        user_wallet.bond_record_missing(*bond_key);
                        if !was_burned && user_wallet.is_burned(bond_key) {
                            tracing::warn!(name: "wallet.bond_burned", %bond_key, "a slash burned this bond");
                        }
                    }
                    Err(e) => {
                        tracing::warn!(name: "wallet.bond_info_failed", error = %e);
                    }
                };
            }
        }

        if AUTO_SPEND && run_faucet {
            if /*user_wallet.accounts[0].unspent_orchard_notes.len() == 0 &&*/ !proposed_faucet.is_in_progress() {
                // the user needs money, try to send some (doesn't matter if we fail until we've mined some)
                let ok = miner_wallet.send_ironwood_to_ironwood_zats(network, &mut proposed_faucet, &mut client, &miner_usk, FAUCET_VALUE, &orchard_tree, *user_ua.orchard().unwrap(),
                    MemoBytes::from_bytes("auto-sent from miner".as_bytes()).unwrap()
                ).is_ok();
            } else if ! auto_spend.0 {
                // auto_spend.0 = true;
                // proposed_stake = user_wallet.stake_ironwood_to_finalizer(network, &mut client, &user_usk, 100_000_000, &orchard_tree, [0xcd;32]);
            }
        }

        if let Some(sender) = take_ready_staged_merge_notes(&rpc_state, proposed_merge.is_in_progress(), merge_txid.is_some(), proposed_user_shield.is_in_progress()) {
            match user_wallet.merge_ironwood_notes(network, &mut proposed_merge, &mut client, &user_usk, &orchard_tree) {
                Ok(()) => {
                    just_init_new_tx = true;
                    merge_sender = Some(sender);
                    let mut state = wallet_state.lock().unwrap();
                    state.waiting_for_merge = true;
                    state.merge_error.clear();
                    state.merge_status = "Preparing explicitly requested merge.".to_string();
                }
                Err(reason) => { let _ = sender.send(Err(reason)); }
            }
        }

        if let Some((finalizer, amount_zats, sender)) = rpc_state.take_prepare_conversion() {
            let bond_salt = BondSalt(os_random_bytes());
            let _ = sender.send(decode_finalizer_address(&finalizer, &node_chain).and_then(|finalizer|
                conversion_bond_key(&user_usk, finalizer.identity(&node_chain.id), amount_zats, &bond_salt)).map(|(_, bond_key)| (bond_key, bond_salt)));
        }

        if rpc_stake.is_none() && !proposed_user_shield.is_in_progress() {
            let staged_action = rpc_state.take_staking();
            if let Some((request, sender)) = staged_action {
                let mut tx = ProposedTx::EMPTY;
                let res = match request {
                    StakingActionRequest::Create{ amount_zats, target_finalizer } =>
                        decode_finalizer_address(&target_finalizer, &node_chain).and_then(|target_finalizer|
                            user_wallet.stake_ironwood_to_finalizer(network, &mut tx, &mut client, &user_usk, amount_zats, &orchard_tree, target_finalizer)),
                    StakingActionRequest::Redelegate{ bond_key, target_finalizer } =>
                        decode_finalizer_address(&target_finalizer, &node_chain).and_then(|target_finalizer|
                            user_wallet.redelegate_bond_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, bond_key, target_finalizer, &node_chain.id, &roster)),
                    StakingActionRequest::Unbond{ bond_key } =>
                        user_wallet.unbond_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, bond_key),
                    StakingActionRequest::Withdraw{ bond_key  } =>
                        user_wallet.claim_bond_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, bond_key).await,
                    StakingActionRequest::ConvertFinalizerReward{ amount_zats } => {
                        match &finalizer_signer {
                            Some(signer) => user_wallet.convert_finalizer_reward_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, amount_zats, signer.as_ref()),
                            None => Err(NO_FINALIZER_SIGNER.to_string()),
                        }
                    }
                    StakingActionRequest::ConvertFinalizerRewardSigned{ amount_zats, finalizer, bond_salt, last_conversion, finalizer_signature } =>
                        decode_finalizer_address(&finalizer, &node_chain).and_then(|finalizer| {
                            let signature = hex::decode(finalizer_signature.trim()).ok()
                                .and_then(|bytes| bft::scheme::TaggedSignature::from_bytes(&bytes))
                                .ok_or_else(|| "finalizer_signature is no tagged signature in hex.".to_string())?;
                            user_wallet.convert_authorized_finalizer_reward_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, amount_zats,
                                finalizer.identity(&node_chain.id), bond_salt, |_| Ok((last_conversion, signature)))
                        }),
                    StakingActionRequest::PublishHotKey{ key_version } => {
                        match &finalizer_signer {
                            Some(signer) => user_wallet.publish_hot_key_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, key_version, signer.as_ref()),
                            None => Err(NO_FINALIZER_SIGNER.to_string()),
                        }
                    }
                    StakingActionRequest::PublishHotKeyCertificate{ certificate } =>
                        decode_hot_key_certificate(&certificate, &node_chain).and_then(|certificate|
                            user_wallet.publish_hot_key_certificate_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, certificate)),
                };

                match res {
                    Err(reason) => {
                        let _ = sender.send(Err(reason));
                    }
                    Ok(()) => {
                        tracing::debug!(name: "wallet.notes_prepared", "prepared notes for RPC-requested staking action");
                        just_init_new_tx = true;
                        rpc_stake = Some((tx, sender));
                    }
                }
            }
        }

        if rpc_send.is_none() && !proposed_user_shield.is_in_progress() {
            let staged_send = rpc_state.take_basic_send();
            if let Some((value_zats, address, sender)) = staged_send {
                // The same rule as the GUI's Send modal, so both refuse the same addresses for the same reasons.
                match decode_send_address(&address) {
                    Err(reason) => {
                        let _ = sender.send(Err(format!("{reason}: {address}")));
                    }
                    Ok(ua) => {
                        let dst = *ua.orchard().expect("decode_send_address only accepts addresses with an Orchard receiver");
                        let mut tx = ProposedTx::EMPTY;
                        let result = user_wallet.send_ironwood_to_ironwood_zats(network, &mut tx, &mut client, &user_usk,
                                                                           value_zats, &orchard_tree, dst, MemoBytes::empty());
                        if result.is_ok() {
                            tracing::debug!(name: "wallet.notes_prepared", "prepared notes for RPC-requested send of {value_zats} zats");
                            just_init_new_tx = true;
                            rpc_send = Some((tx, sender));
                        } else {
                            let _ = sender.send(Err(result.unwrap_err()));
                        }
                    }
                }
            }
        }

        // @todo(judah): I'm thinking the weird frame hitch we get in the UI is caused by this loop,
        // since it's probably waiting for the wallet_state mutex to unlock.
        let mut retries_this_round = 6;
        loop {
            // Check lock availability without storing the MutexGuard type
            if wallet_state.try_lock().is_err() {
                if retries_this_round > 0 {
                    retries_this_round -= 1;
                    tracing::debug!(name: "wallet.lock_retry", retries_remaining = retries_this_round);
                    tokio::time::sleep(tokio::time::Duration::from_millis(9)).await;
                    continue;
                } else {
                    break;
                }
            }

            let action: WalletAction = {
                let mut wallet_state = wallet_state.lock().unwrap();

                tracing::debug!(name: "wallet.actions_in_flight", count = wallet_state.actions_in_flight.len());
                let Some(action) = wallet_state.actions_in_flight.front() else {
                    // if we're not doing anything else, process a faucet RPC request
                    // A request waits in the queue until the faucet can pay it: right after start
                    // its coinbase is still being shielded, and a build that cannot afford the
                    // payment would drop the request.
                    if run_faucet && ! proposed_faucet.is_in_progress() && wallet_state.miner_shielded_spendable_funds >= FAUCET_VALUE + FAUCET_MIN_FEE {
                        let mut q = FAUCET_Q.lock().unwrap();
                        tracing::debug!(name: "wallet.faucet_queue", read_index = q.read_o, write_index = q.write_o);
                        if q.len() > 0 {
                            let i = q.read_o as usize % q.data.len();
                            tracing::debug!(name: "wallet.faucet_request", index = i);
                            if let Some(orchard_addr) = q.data[i] {
                                let memo = MemoBytes::from_bytes("With love from your favourite faucet... Don't spend it all at once!".as_bytes()).unwrap();
                                let ok = miner_wallet.send_ironwood_to_ironwood_zats(network, &mut proposed_faucet, &mut client, &miner_usk, FAUCET_VALUE, &orchard_tree, orchard_addr, memo).is_ok();
                                proposed_faucet.is_user_faucet = false;
                                tracing::debug!(name: "wallet.action_attempt", action = "rpc faucet send", ok);
                                just_init_new_tx |= ok;
                                q.read_o += 1;
                            } else {
                                tracing::error!(name: "wallet.faucet_queue_inconsistent", "Expected an entry at the faucet queue's read position");
                            }
                        }
                    }

                    break;
                };
                // The user shield's coins are only skipped once it is sent, so a user spend waits for that.
                if proposed_user_shield.is_in_progress() && !matches!(action, WalletAction::RequestFromFaucet) {
                    break;
                }
                action.clone()
            };

            fn gui_build_result(result: Result<(), String>, state: &Arc<Mutex<WalletState>>, staking: bool) -> bool {
                match result {
                    Ok(()) => true,
                    Err(reason) => {
                        let mut state = state.lock().unwrap();
                        if staking { state.stake_error = reason; state.waiting_for_stake_to_finalizer = false; }
                        else { state.send_error = reason; state.waiting_for_send = false; }
                        false
                    }
                }
            }
            let ok: bool = match &action {
                &WalletAction::RequestFromFaucet => {
                    let memo = MemoBytes::from_bytes("With love from your favourite faucet... Don't spend it all at once!".as_bytes()).unwrap();
                    let ok = run_faucet && miner_wallet.send_ironwood_to_ironwood_zats(network, &mut proposed_faucet, &mut client, &miner_usk, FAUCET_VALUE, &orchard_tree, *user_ua.orchard().unwrap(), memo).is_ok();
                    proposed_faucet.is_user_faucet = true;
                    just_init_new_tx |= ok;
                    tracing::debug!(name: "wallet.action_attempt", action = "miner send", ok);
                    true // ALT ok
                }

                &WalletAction::StakeToFinalizer(amount, target_finalizer) => {
                    let ok = gui_build_result(user_wallet.stake_ironwood_to_finalizer(network, &mut proposed_stake, &mut client, &user_usk, amount.into_u64(), &orchard_tree, target_finalizer), &wallet_state, true);
                    tracing::debug!(name: "wallet.action_attempt", action = "stake", ok);
                    just_init_new_tx |= ok;
                    ok
                }

                WalletAction::SendToAddress(address, amount) => {
                    if let Some(orchard_address) = address.orchard() {
                        let memo = MemoBytes::from_bytes("send from user wallet".as_bytes()).unwrap();
                        let ok = gui_build_result(user_wallet.send_ironwood_to_ironwood_zats(network, &mut proposed_send, &mut client, &user_usk, amount.into_u64(), &orchard_tree, *orchard_address, memo), &wallet_state, false);
                        just_init_new_tx |= ok;
                        tracing::debug!(name: "wallet.action_attempt", action = "user send", ok);
                        true // ALT ok
                    } else {
                        false
                    }
                }

                &WalletAction::UnstakeFromFinalizer(bond_key) => {
                    let ok = gui_build_result(user_wallet.unbond_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, bond_key), &wallet_state, true);
                    just_init_new_tx |= ok;
                    tracing::debug!(name: "wallet.action_attempt", action = "unstake", ok);
                    ok
                }

                &WalletAction::RedelegateBond(bond_key, new_target) => {
                    let ok = gui_build_result(user_wallet.redelegate_bond_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, bond_key, new_target, &node_chain.id, &roster), &wallet_state, true);
                    just_init_new_tx |= ok;
                    tracing::debug!(name: "wallet.action_attempt", action = "redelegate", ok);
                    ok
                }

                &WalletAction::ConvertFinalizerReward(amount) => {
                    let ok = match &finalizer_signer {
                        Some(signer) => gui_build_result(user_wallet.convert_finalizer_reward_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, amount.into_u64(), signer.as_ref()), &wallet_state, true),
                        None => gui_build_result(Err(NO_FINALIZER_SIGNER.to_string()), &wallet_state, true)
                    };
                    just_init_new_tx |= ok;
                    tracing::debug!(name: "wallet.action_attempt", action = "convert_finalizer_reward", ok);
                    ok
                }

                &WalletAction::ClaimBond(bond_key) => {
                    let ok = gui_build_result(user_wallet.claim_bond_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, bond_key).await, &wallet_state, true);
                    just_init_new_tx |= ok;
                    tracing::debug!(name: "wallet.action_attempt", action = "withdraw stake", ok);
                    ok
                }

                &WalletAction::MergeNotes => {
                    let result = if proposed_merge.is_in_progress() || merge_txid.is_some() {
                        Err("A merge is already in progress; wait for three confirmations.".to_string())
                    } else {
                        user_wallet.merge_ironwood_notes(network, &mut proposed_merge, &mut client, &user_usk, &orchard_tree)
                    };
                    let mut state = wallet_state.lock().unwrap();
                    match result {
                        Ok(()) => { just_init_new_tx = true; state.waiting_for_merge = true; }
                        Err(reason) => { state.merge_error = reason; state.waiting_for_merge = false; state.merge_status.clear(); }
                    }
                    true // explicit action is consumed even on failure: no automatic retry
                }
                &WalletAction::TestStakeAction => true,
            };

            if !ok {
                tracing::warn!(name: "wallet.action_failed", "Could not process wallet action");
            }

            wallet_state.lock().unwrap().actions_in_flight.pop_front();
        }


        //-- INCREMENTALLY SEND TXS
        // (we want to skip this slow work to send tx data to UI while this is still single-threaded to show the started tx immediately)
        if ! just_init_new_tx {
            async fn continue_proposed_tx<P: Parameters + Send + 'static>(wallet: &mut ManualWallet, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>, desc: &str) -> WalletTx {
                let pre_mined_h = tx.tx.h;
                match tx.tx.h {
                    BlockHeight::PROPOSED => {
                        let mut ok = false;
                        let mut build_error = "Transaction values exceed the monetary range.".to_string();
                        if let None = tx.tx.parts[0]
                            .checked_add(&tx.tx.parts[1])
                            .and_then(|a| a.checked_add(&WalletTxPart::from_staking_action(&tx.tx.staking_action)))
                        {
                            tracing::error!(name: "wallet.amount_overflow", "Transaction total exceeds the monetary range");
                        } else if let Some(prep) = tx.prep.take() {
                            match ManualWallet::build_tx_from_prep_async(network, prep).await {
                                Err(reason) => { build_error = reason; }
                                Ok(tx_res) => {
                                // Apply the result only after the cancellable proof work has joined.
                                let expiry_h = BlockHeight::from(tx_res.transaction().expiry_height());
                                tx.tx = WalletTx {
                                    txid: tx_res.transaction().txid(),
                                    expiry_h: if expiry_h.0 == 0 { None } else { Some(expiry_h) },
                                    h: BlockHeight::BUILT,
                                    status: TxStatus::OnBc,
                                    ..tx.tx.clone()
                                };
                                tx.tx_res = Some(tx_res);
                                ok = true;
                                }
                            }
                        } else {
                            build_error = "Transaction preparation is unavailable.".to_string();
                        };

                        if ! ok { // status keeps the PROPOSED stage ("failed to build"); see send_built_tx for why sync_h
                            tx.tx.status = TxStatus::HardFail(tx.tx.h, ErrBuf::from_str(&build_error));
                            tx.tx.h = wallet.sync_h;
                        } else {
                            // A failed build has no txid (only a successful proof assigns one);
                            // recording it would file every failed build under the all-zero id and
                            // merge their parts into one phantom entry. Same guard as the faucet
                            // user-copy below.
                            let mut insert_i = 0;
                            update_insert_i(&wallet.txs, &mut insert_i, tx.tx.h);
                            update_with_tx(wallet, tx.tx.clone(), &mut insert_i);
                        }
                        let result = tx.tx.clone();

                        tracing::debug!(name: "wallet.transaction_progress", operation = desc, phase = "build", ok, previous_height = %pre_mined_h, height = %tx.tx.h, status = ?tx.tx.status);
                        if ! ok {
                            *tx = ProposedTx::EMPTY; // Meaningless to retry
                        }
                        result
                    }

                    // NOTE: do a full loop before returning here
                    BlockHeight::BUILT => {
                        let mut ok = false;
                        if let Some(tx_res) = &tx.tx_res {
                            ok = wallet.send_built_tx(network, client, &mut tx.tx, tx_res.transaction()).await;
                            tracing::debug!(name: "wallet.transaction_progress", operation = desc, phase = "send", ok, previous_height = %pre_mined_h, height = %tx.tx.h, status = ?tx.tx.status);
                        } else {
                            *tx = ProposedTx::EMPTY; // not enough info to retry; bail
                            tracing::error!(name: "wallet.built_transaction_missing", "Missing built transaction at send time");
                        }

                        let mut insert_i = 0;
                        update_insert_i(&wallet.txs, &mut insert_i, tx.tx.h);
                        update_with_tx(wallet, tx.tx.clone(), &mut insert_i);
                        let result = tx.tx.clone();

                        if ok {
                            *tx = ProposedTx::EMPTY; // Done. Don't retry
                        } else {
                            *tx = ProposedTx::EMPTY; // TODO: fixed number of retries
                        }

                        result
                    }

                    _ => WalletTx::EMPTY,
                }
            }

            let is_user_faucet = proposed_faucet.is_user_faucet; // continue_proposed_tx resets the slot on completion
            let faucet_tx = continue_proposed_tx(&mut miner_wallet, network, &mut proposed_faucet, &mut client, "faucet send").await;
            // The donation reply carries no txid, so a headless run finds its transaction here.
            if faucet_tx.h == BlockHeight::SENT && faucet_tx.status == TxStatus::OnBc {
                println!("faucet: sent tx {}", faucet_tx.txid);
            }
            if is_user_faucet && faucet_tx.txid != TxId::from_bytes([0;32]) {
                let user_faucet_tx = user_view_of_faucet_tx(&faucet_tx);
                let mut insert_i = 0;
                update_insert_i(&user_wallet.txs, &mut insert_i, user_faucet_tx.h);
                update_with_tx(&mut user_wallet, user_faucet_tx, &mut insert_i);
            }

            continue_proposed_tx(&mut miner_wallet, network, &mut proposed_miner_shield, &mut client, "miner shield").await;
            continue_proposed_tx(&mut user_wallet,  network, &mut proposed_user_shield, &mut client, "user shield").await;
            let stake_was_in_progress = proposed_stake.is_in_progress();
            let send_was_in_progress = proposed_send.is_in_progress();
            let stake_progress = continue_proposed_tx(&mut user_wallet, network, &mut proposed_stake, &mut client, "stake").await;
            let send_progress = continue_proposed_tx(&mut user_wallet, network, &mut proposed_send, &mut client, "send").await;
            {
                let mut state = wallet_state.lock().unwrap();
                state.record_proposal_progress(stake_was_in_progress, true, stake_progress);
                state.record_proposal_progress(send_was_in_progress, false, send_progress);
            }

            if proposed_merge.is_in_progress() {
                let progress = continue_proposed_tx(&mut user_wallet, network, &mut proposed_merge, &mut client, "merge notes").await;
                if progress.h == BlockHeight::SENT && progress.status == TxStatus::OnBc {
                    merge_txid = Some(progress.txid);
                    if let Some(sender) = merge_sender.take() { let _ = sender.send(Ok(progress.txid.to_string())); }
                } else if !proposed_merge.is_in_progress() {
                    let reason = format!("Merge transaction failed: {:?}. No payment was retried.", progress.status);
                    let mut state = wallet_state.lock().unwrap();
                    state.merge_error = reason.clone();
                    state.merge_status.clear();
                    state.waiting_for_merge = false;
                    if let Some(sender) = merge_sender.take() { let _ = sender.send(Err(reason)); }
                }
            }

            if let Some((mut tx, sender)) = rpc_stake.take() {
                let tx_progress = continue_proposed_tx(&mut user_wallet, network, &mut tx, &mut client, "rpc stake").await;
                match tx_progress.h {
                    _ if !tx.is_in_progress() && tx_progress.h != BlockHeight::SENT => {
                        sender.send(Err(format!("Staking transaction failed: {:?}", tx_progress.status)));
                        rpc_stake = None;
                    }
                    BlockHeight::SENT => {
                        // Every staking request builds a transaction that carries its action. If one
                        // somehow doesn't, it was still sent: answer with its txid, not a failure a
                        // caller might retry.
                        let reply = match &tx_progress.staking_action {
                            Some(staking_action) => WalletStakingActionReply::new(tx_progress.txid, staking_action),
                            None => WalletStakingActionReply::without_action(tx_progress.txid),
                        };
                        sender.send(Ok(reply));
                        rpc_stake = None;
                    }

                    _ => {
                        tracing::debug!(name: "wallet.rpc_transaction_progress", height = %tx_progress.h);
                        rpc_stake = Some((tx, sender))
                    }
                }
            }

            if let Some((mut tx, sender)) = rpc_send.take() {
                let tx_progress = continue_proposed_tx(&mut user_wallet, network, &mut tx, &mut client, "rpc send").await;
                match tx_progress.h {
                    _ if !tx.is_in_progress() && tx_progress.h != BlockHeight::SENT => {
                        let _ = sender.send(Err(format!("Send transaction failed: {:?}", tx_progress.status)));
                    }
                    BlockHeight::SENT => {
                        let _ = sender.send(Ok(WalletSendReply { txid: tx_progress.txid }));
                    }

                    _ => {
                        tracing::debug!(name: "wallet.rpc_transaction_progress", height = %tx_progress.h);
                        rpc_send = Some((tx, sender))
                    }
                }
            }
        }
    }
}

/*
#[derive(Debug)]
struct DerVerifier {
    certificate: &'static [u8],
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for DerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &tonic::transport::CertificateDer<'_>,
        _intermediates: &[tonic::transport::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if end_entity.as_ref() == self.certificate {
            Ok(ServerCertVerified::assertion())
        }
        else {
            Err(rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &tonic::transport::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &tonic::transport::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
*/

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;

    /// The chain the tests name finalizer identities on.
    const TEST_CHAIN_ID: [u8; 32] = [0x7e; 32];

    /// A finalizer address whose stamp passes on [TEST_CHAIN_ID], ground from `seed`.
    fn test_finalizer_address(seed: u8) -> bft::FinalizerAddress {
        let cold_key_hash = [seed; 32];
        let (_, intent_secret) = bft::identity::grind_intent_secret(&[seed; 32], &TEST_CHAIN_ID, &cold_key_hash);
        bft::FinalizerAddress { cold_key_hash, intent_secret }
    }

    /// #248: a node's refusal reaches the history row whole; a lost connection stays a soft fail.
    #[test]
    fn send_failure_keeps_the_nodes_reason() {
        let reason = format!("staking action delay not met: bond {} last action at height 42323, current height 42351, required delay is 3457 blocks", "03".repeat(32));
        let refused = tonic::Status::unknown(format!("failed to validate tx: {reason}"));
        let TxStatus::HardFail(stage, msg) = send_failure_status(BlockHeight::BUILT, &refused) else { panic!("not a hard fail") };
        assert_eq!((stage, msg.to_string()), (BlockHeight::BUILT, format!("Rejected by the node: {reason}")));
        let lost = tonic::Status::unavailable("connection refused");
        assert_eq!(send_failure_status(BlockHeight::BUILT, &lost), TxStatus::SoftFail(BlockHeight::BUILT));
    }

    struct StalledBody;

    impl http_body::Body for StalledBody {
        type Data = tonic::codegen::Bytes;
        type Error = tonic::Status;

        fn poll_frame(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
            std::task::Poll::Pending
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum RpcWait {
        Readiness,
        Headers,
        Body,
        Trailers,
    }

    // In-process transport fixtures: no sockets, node, or wallet data are involved.
    struct WaitingRpc(RpcWait);
    struct WaitingRpcBody(Option<tonic::codegen::Bytes>);

    impl http_body::Body for WaitingRpcBody {
        type Data = tonic::codegen::Bytes;
        type Error = tonic::Status;

        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
            match self.0.take() {
                Some(message) => std::task::Poll::Ready(Some(Ok(http_body::Frame::data(message)))),
                None => std::task::Poll::Pending,
            }
        }
    }

    impl tonic::codegen::Service<tonic::codegen::http::Request<tonic::body::Body>> for WaitingRpc {
        type Response = tonic::codegen::http::Response<WaitingRpcBody>;
        type Error = tonic::Status;
        type Future = std::pin::Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

        fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Self::Error>> {
            if matches!(self.0, RpcWait::Readiness) {
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(Ok(()))
            }
        }

        fn call(&mut self, _: tonic::codegen::http::Request<tonic::body::Body>) -> Self::Future {
            let wait = self.0;
            Box::pin(async move {
                if matches!(wait, RpcWait::Headers) {
                    std::future::pending::<()>().await;
                }
                // A valid, empty protobuf response, followed by missing trailers.
                let message = matches!(wait, RpcWait::Trailers)
                    .then(|| tonic::codegen::Bytes::from_static(&[0, 0, 0, 0, 0]));
                Ok(tonic::codegen::http::Response::new(WaitingRpcBody(message)))
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn lightwallet_rpc_bounds_every_unary_wait() {
        for wait in [RpcWait::Readiness, RpcWait::Headers, RpcWait::Body, RpcWait::Trailers] {
            let mut client = CompactTxStreamerClient::new(WaitingRpc(wait));
            let start = tokio::time::Instant::now();
            let result = tokio::time::timeout(
                LIGHTWALLET_RPC_TIMEOUT * 2,
                lightwallet_rpc(client.get_lightd_info(Empty {})),
            ).await.expect("the RPC deadline must fire before the test deadline");
            assert_eq!(result.unwrap_err().code(), tonic::Code::DeadlineExceeded, "{wait:?}");
            assert_eq!(start.elapsed(), LIGHTWALLET_RPC_TIMEOUT, "{wait:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn lightwallet_rpc_bounds_opening_a_stream() {
        for wait in [RpcWait::Readiness, RpcWait::Headers] {
            let mut client = CompactTxStreamerClient::new(WaitingRpc(wait));
            let result = tokio::time::timeout(
                LIGHTWALLET_RPC_TIMEOUT * 2,
                lightwallet_rpc(client.get_block_range(BlockRange::default())),
            ).await.expect("opening the stream must have a deadline");
            assert_eq!(result.unwrap_err().code(), tonic::Code::DeadlineExceeded, "{wait:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn lightwallet_rpc_does_not_limit_stream_lifetime() {
        let mut client = CompactTxStreamerClient::new(WaitingRpc(RpcWait::Trailers));
        let mut stream = lightwallet_rpc(client.get_block_range(BlockRange::default()))
            .await.unwrap().into_inner();
        tokio::time::sleep(LIGHTWALLET_RPC_TIMEOUT * 2).await;
        assert!(next_stream_message(&mut stream).await.unwrap().is_some());
        let start = tokio::time::Instant::now();
        assert_eq!(next_stream_message(&mut stream).await.unwrap_err().code(), tonic::Code::DeadlineExceeded);
        assert_eq!(start.elapsed(), Duration::from_secs(30));
    }

    #[tokio::test(start_paused = true)]
    async fn lightwallet_rpc_preserves_success_and_errors() {
        assert_eq!(lightwallet_rpc(async { Ok(42) }).await.unwrap(), 42);
        let error = lightwallet_rpc::<()>(async { Err(tonic::Status::unavailable("retry later")) })
            .await.unwrap_err();
        assert_eq!(error.code(), tonic::Code::Unavailable);
        assert_eq!(error.message(), "retry later");
    }

    struct UnitDecoder;

    impl tonic::codec::Decoder for UnitDecoder {
        type Item = ();
        type Error = tonic::Status;

        fn decode(&mut self, _: &mut tonic::codec::DecodeBuf<'_>) -> Result<Option<()>, tonic::Status> {
            Ok(Some(()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_stream_read_times_out() {
        let mut stream = tonic::Streaming::new_response(
            UnitDecoder,
            StalledBody,
            tonic::codegen::http::StatusCode::OK,
            None,
            None,
        );
        let err = next_stream_message(&mut stream).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::DeadlineExceeded);
    }

    #[test]
    fn wallet_proof_cancellation_does_not_wait_for_worker() {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
        let (release_sender, release_receiver) = std::sync::mpsc::channel();
        let (finished_sender, finished_receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            ready_sender.send(()).unwrap();
            release_receiver.recv().unwrap();
            // The cancelled receiver must discard the result, not apply wallet updates.
            finished_sender.send(sender.send(42).is_err()).unwrap();
        });
        ready_receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut proof = Box::pin(await_wallet_proof(receiver, worker));
        runtime.block_on(std::future::poll_fn(|cx| {
            assert!(proof.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        }));
        let start = Instant::now();
        drop(proof);
        drop(runtime);
        assert!(start.elapsed() < Duration::from_millis(250));
        assert!(matches!(finished_receiver.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
        // Release and observe completion so the test leaves no blocked background work.
        release_sender.send(()).unwrap();
        assert!(finished_receiver.recv_timeout(Duration::from_secs(1)).unwrap());
    }

    #[tokio::test]
    async fn wallet_proof_success_joins_worker() {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_finished = finished.clone();
        let worker = std::thread::spawn(move || {
            sender.send(42).unwrap();
            worker_finished.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        assert_eq!(await_wallet_proof(receiver, worker).await, 42);
        assert!(finished.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    #[should_panic(expected = "synthetic wallet proof panic")]
    async fn wallet_proof_panic_is_propagated() {
        let (sender, receiver) = tokio::sync::oneshot::channel::<()>();
        let worker = std::thread::spawn(move || {
            let _sender = sender;
            panic!("synthetic wallet proof panic");
        });
        await_wallet_proof(receiver, worker).await;
    }

    #[tokio::test]
    #[should_panic(expected = "synthetic wallet proof panic after result")]
    async fn wallet_proof_received_result_still_joins_worker() {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let worker = std::thread::spawn(move || {
            sender.send(42).unwrap();
            panic!("synthetic wallet proof panic after result");
        });
        // Deterministically detects skipping the join when a result is already available.
        await_wallet_proof(receiver, worker).await;
    }

    #[test]
    fn confirmations_count_the_tip_block() {
        let tip = BlockHeight(100);
        assert_eq!(BlockHeight(100).confirmations(tip), 1);
        assert_eq!(BlockHeight(98).confirmations(tip), SPENDABLE_CONFIRMATIONS);
        assert_eq!(BlockHeight(101).confirmations(tip), 0);
        assert_eq!(BlockHeight::MEMPOOL.confirmations(tip), 0);
        assert_eq!(BlockHeight(0).confirmations(BlockHeight::INVALID), 0);
        // The anchor is the newest block whose notes are spendable.
        let anchor = tip.sat_sub(SPENDABLE_CONFIRMATIONS - 1);
        assert_eq!(anchor.confirmations(tip), SPENDABLE_CONFIRMATIONS);
        assert_eq!(BlockHeight(anchor.0 + 1).confirmations(tip), SPENDABLE_CONFIRMATIONS - 1);
    }

    #[test]
    fn roster_client_downgrades_invalid_addresses_and_rejects_bad_tags() {
        let address = test_finalizer_address(1);
        let pk = address.identity(&TEST_CHAIN_ID);
        let member = RosterMember { pub_key: pk, voting_power: 42, txids: vec![StakeTxId { txid: TxId::from_bytes([7; 32]), zats: 42 }], finalizer_address: Some(address), hot_key: None };
        let mut bytes = Vec::new();
        member.write_to_vec(&mut bytes);
        member.write_to_vec(&mut bytes);
        assert_eq!(decode_roster_bytes(&bytes, &TEST_CHAIN_ID).unwrap(), vec![member.clone(), member.clone()]);

        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let roster = decode_roster_bytes(&bytes, &TEST_CHAIN_ID).unwrap();
        assert_eq!(roster[0].finalizer_address, Some(address));
        assert_eq!(roster[1].finalizer_address, None);
        bytes.truncate(last);
        assert!(decode_roster_bytes(&bytes, &TEST_CHAIN_ID).is_err());
        bytes[last - bft::FinalizerAddress::BYTES] = 2;
        assert!(decode_roster_bytes(&bytes, &TEST_CHAIN_ID).is_err());
    }

    /// Random user wallets: P2PKH and P2SH coins worth dust, a few fees, a won block and random
    /// amounts, some spent by transactions already sent, sometimes more than one transaction can
    /// spend. Selection runs the way `send_zats_no_insert` spends transparent coins, under the real
    /// ZIP-317 fee rule. The shield must be affordable, skip every coin a sent transaction spends,
    /// and leave behind no more than the fee allowance's spare.
    #[test]
    fn user_shield_spends_every_free_coin() {
        use rand_chacha::ChaCha20Rng;
        let fee_unit = marginal_fee();
        let flags = orchard::bundle::BundleVersion::ironwood_v3().default_flags();
        let fee = |inputs: usize, ironwood_outputs: usize| {
            let actions = orchard::builder::BundleType::DEFAULT.num_actions(flags, 0, ironwood_outputs).unwrap();
            zip317::FeeRule::standard().fee_required(
                &TEST_NETWORK, FEE_H,
                std::iter::repeat(InputSize::STANDARD_P2PKH).take(inputs), std::iter::empty::<usize>(),
                0, 0, 0, actions,
            ).unwrap().into_u64()
        };
        // The change output joins the shielded one's action, so both must cost the same.
        let fee_table: Vec<u64> = (0..=MAX_TRANSPARENT_SPENDS).map(|k| {
            assert_eq!(fee(k, 1), fee(k, 2));
            assert!(fee(k, 1) <= fee_unit * (k as u64 + 4), "the allowance is short at {k} inputs");
            fee(k, 1)
        }).collect();

        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        println!("user_shield_spends_every_free_coin seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let (mut shielded, mut too_little, mut hit_cap, mut immature, mut came_of_age) = (0, 0, 0, 0, 0);
        for _ in 0..5_000 {
            let n = if rng.random_ratio(1, 4) { rng.random_range(0..6) } else { rng.random_range(0..250) };
            let tip = BlockHeight(rng.random_range(0..2_000_000));
            let spend_h = BlockHeight(tip.0 + 1);
            let utxos: Vec<Txo> = (0..n).map(|i| {
                let value = match rng.random_range(0..6) {
                    0 => rng.random_range(1..=fee_unit),
                    1 => rng.random_range(fee_unit + 1..10 * fee_unit),
                    2 => 250_000_000,
                    3 => 250_000_000 + rng.random_range(0..100_000),
                    4 => rng.random_range(1..USER_SHIELD_MIN_ZATS),
                    _ => rng.random_range(1..1_000_000_000),
                };
                let t_addr = if rng.random_ratio(1, 8) { TransparentAddress::ScriptHash([1; 20]) } else { TransparentAddress::PublicKeyHash([2; 20]) };
                let age = match rng.random_range(0..4) {
                    0 => rng.random_range(0..2),
                    1 => rng.random_range(COINBASE_MATURITY - 3..=COINBASE_MATURITY),
                    _ => rng.random_range(0..1_000),
                }.min(tip.0);
                let recv_h = if rng.random_ratio(1, 20) { BlockHeight::MEMPOOL } else { BlockHeight(tip.0 - age) };
                // Coinbase never reaches the mempool.
                let is_coinbase = recv_h.is_in_block() && rng.random_ratio(1, 2);
                Txo { recv_h, spent_h: BlockHeight(0), id: OutPoint::new(rng.random(), i as u32), value: Zatoshis::const_from_u64(value), t_addr, is_coinbase }
            }).collect();
            let mut in_flight: Vec<OutPoint> = utxos.iter().filter(|_| rng.random_ratio(1, 5)).map(|utxo| utxo.id.clone()).collect();
            in_flight.push(OutPoint::new(rng.random(), 0));

            let values = spendable_utxo_values(&utxos, &in_flight, spend_h);
            let next_values = spendable_utxo_values(&utxos, &in_flight, BlockHeight(spend_h.0 + 1));
            for ((utxo, &value), &next) in utxos.iter().zip(&values).zip(&next_values) {
                // The node's rule (zebra-state check/utxo.rs): spendable from recv_h + COINBASE_MATURITY.
                let mature = !utxo.is_coinbase || spend_h.0 >= utxo.recv_h.0 + COINBASE_MATURITY;
                let free = matches!(utxo.t_addr, TransparentAddress::PublicKeyHash(_)) && !in_flight.contains(&utxo.id);
                assert_eq!(value, if free && mature { utxo.value.into_u64() } else { 0 }, "{utxo:?} at {}", spend_h.0);
                assert!(next >= value, "a coin stopped being spendable as the chain grew: {utxo:?}");
                immature += (free && !mature) as usize;
                came_of_age += (free && !mature && next > 0) as usize;
            }

            // Every coin is mature or maturing, and one with n blocks left matures in exactly n.
            let maturing = maturing_coins(&utxos, spend_h);
            let zats_in = |blocks: std::ops::Range<u32>| maturing.iter().filter(|coin| blocks.contains(&coin.0)).map(|coin| coin.1).sum::<u64>();
            let later = rng.random_range(0..=COINBASE_MATURITY);
            assert_eq!(maturing_coins(&utxos, BlockHeight(spend_h.0 + later)).iter().map(|coin| coin.1).sum::<u64>(), zats_in(later + 1..u32::MAX));
            let all_zats: u64 = utxos.iter().map(|utxo| utxo.value.into_u64()).sum();
            let mature_zats: u64 = utxos.iter().filter(|utxo| utxo_is_mature(utxo, spend_h)).map(|utxo| utxo.value.into_u64()).sum();
            assert_eq!(zats_in(0..u32::MAX) + mature_zats, all_zats);
            // The wait named is the shortest that is long enough, and is named only if there is one.
            let eligible: u64 = rng.random_range(0..1_000_000_000);
            let arriving: u64 = rng.random_range(0..1_000_000_000);
            let needed: u64 = rng.random_range(0..=all_zats + 2_000_000_000);
            match waits_for_maturing(needed, needed, eligible, arriving, &maturing) {
                Some(Unfunded::Maturing { blocks, .. }) => assert!(blocks > 0
                    && eligible + arriving + zats_in(0..blocks + 1) >= needed && eligible + arriving + zats_in(0..blocks) < needed),
                Some(other) => panic!("{other:?}"),
                None => assert!(eligible + arriving >= needed || eligible + arriving + zats_in(0..u32::MAX) < needed),
            }

            let order = spend_order(&values);
            let cap = order.len().min(MAX_TRANSPARENT_SPENDS);
            let best: u64 = order[..cap].iter().map(|&i| values[i]).sum();
            let Some(zats) = user_shield_zats(&values) else {
                assert!(best.saturating_sub(fee_table[cap]) < USER_SHIELD_MIN_ZATS + 2 * fee_unit, "gave up on {best} zats in {cap} coins");
                too_little += 1;
                continue;
            };
            assert!(zats >= USER_SHIELD_MIN_ZATS);

            let mut spent = 0;
            let mut total = 0;
            for &i in &order {
                if spent >= MAX_TRANSPARENT_SPENDS { break; }
                assert!(values[i] > 0 && !in_flight.contains(&utxos[i].id));
                spent += 1;
                total += values[i];
                if total >= zats + fee_table[spent] { break; }
            }
            assert!(total >= zats + fee_table[spent], "can't afford {zats} from {total} in {spent} coins");
            let left: u64 = order[spent..cap].iter().map(|&i| values[i]).sum();
            assert!(left <= fee_unit * (cap - spent + 2) as u64, "left {left} zats in {} coins", cap - spent);

            shielded += 1;
            hit_cap += (cap == MAX_TRANSPARENT_SPENDS) as usize;
        }
        assert!(shielded > 1_000 && too_little > 100 && hit_cap > 300, "shielded {shielded}, too little {too_little}, hit the cap {hit_cap}");
        assert!(immature > 10_000 && came_of_age > 1_000, "immature {immature}, came of age {came_of_age}");
    }

    fn note_fixture() -> (ManualWallet, PreparedKeys, orchard::Note, orchard::Address) {
        let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[7; 32], zip32::AccountId::ZERO).unwrap();
        let ufvk = usk.to_unified_full_viewing_key();
        let keys = PreparedKeys::from_ufvk_all(&ufvk);
        let recipient = keys.orchard_fvk.as_ref().unwrap().address_at(0u32, orchard::keys::Scope::External);
        let rho = orchard::note::Rho::from_bytes(&[1; 32]).unwrap();
        let rseed = (0u8..=255).find_map(|b| orchard::note::RandomSeed::from_bytes([b; 32], &rho).into_option()).unwrap();
        let note = orchard::Note::from_parts(recipient, orchard::value::NoteValue::from_raw(1_000_000_000), rho, rseed, orchard::note::NoteVersion::V3).unwrap();
        let account = ManualAccount {
            ufvk, bond_sk: usk.bond().cloned(), birthday: BlockHeight(0), balance_changes: vec![],
            fully_decoded_h: BlockHeight(0), fully_detected_h: BlockHeight(0),
            recv_txos: vec![], utxos: vec![], stxos: vec![],
            recv_orchard_notes: vec![], unspent_orchard_notes: vec![], spent_orchard_notes: vec![],
        };
        let wallet = ManualWallet {
            name: "note-position-test", accounts: vec![account], strms: vec![],
            chain_tip_h: BlockHeight(100), sync_h: BlockHeight(100), branch_mismatch: None,
            txs: vec![], tx_h_map: HashMap::new(), seen_bond_values: HashMap::new(), seen_bond_txids: HashMap::new(), care_about_bonds: vec![], missing_bonds: HashMap::new(),
            sent_txs: HashMap::new(), reserved_orchard_nfs: Vec::new(),
        };
        (wallet, keys, note, recipient)
    }

    fn record_note_action(wallet: &mut ManualWallet, txid: TxId, h: BlockHeight, part: WalletTxPart, position: incrementalmerkletree::Position) {
        // The full-tx reader passes the unknown position; the compact reader passes the tree position.
        let part_flags = if position == unknown_tree_position() { TxParts::FULL_TX } else { TxParts::SHIELDED_RECV };
        let tx = WalletTx { txid, h, status: TxStatus::OnBc, part_flags, parts: [WalletTxPart::ZERO, part], ..WalletTx::EMPTY };
        let mut insert_i = 0;
        update_insert_i(&wallet.txs, &mut insert_i, h);
        update_with_tx(wallet, tx, &mut insert_i);
    }

    fn receive_note(wallet: &mut ManualWallet, keys: &PreparedKeys, note: orchard::Note, addr: orchard::Address, h: BlockHeight, position: incrementalmerkletree::Position) {
        let txid = TxId::from_bytes([9; 32]);
        let unrelated_nf = orchard::note::Nullifier::from_bytes(&[2; 32]).unwrap();
        let part = handle_orchard_action(wallet, 0, keys, position, h, &txid, &unrelated_nf, Some((note, addr)), None).unwrap();
        record_note_action(wallet, txid, h, part, position);
    }

    fn spend_note(wallet: &mut ManualWallet, keys: &PreparedKeys, note: orchard::Note, position: incrementalmerkletree::Position) {
        let nf = note.nullifier(keys.orchard_fvk.as_ref().unwrap());
        let txid = TxId::from_bytes([8; 32]);
        let h = BlockHeight(11);
        let part = handle_orchard_action(wallet, 0, keys, position, h, &txid, &nf, None, None).unwrap();
        record_note_action(wallet, txid, h, part, position);
    }

    #[test]
    fn mempool_resighting_keeps_the_compact_position() {
        let (mut wallet, keys, note, addr) = note_fixture();
        receive_note(&mut wallet, &keys, note, addr, BlockHeight::MEMPOOL, unknown_tree_position());
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), 0.into());
        receive_note(&mut wallet, &keys, note, addr, BlockHeight::MEMPOOL, unknown_tree_position());
        assert_eq!(wallet.tx_h_map[&TxId::from_bytes([9; 32])], BlockHeight(10));
        assert_eq!(wallet.accounts[0].unspent_orchard_notes.len(), 1);
        assert_eq!(wallet.accounts[0].unspent_orchard_notes[0].recv_h, BlockHeight(10));
        assert_eq!(wallet.accounts[0].unspent_orchard_notes[0].position, 0.into());
    }

    #[test]
    fn compact_receive_fills_in_the_position_of_a_spent_copy() {
        let (mut wallet, keys, note, addr) = note_fixture();
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), unknown_tree_position());
        spend_note(&mut wallet, &keys, note, unknown_tree_position());
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), 0.into());
        let account = &wallet.accounts[0];
        assert_eq!(account.recv_orchard_notes[0].position, 0.into());
        // A rewind of the spending block restores this copy as unspent.
        assert_eq!(account.spent_orchard_notes[0].position, 0.into());
    }

    #[test]
    fn spent_copy_stays_witnessable_after_the_compact_scan_sees_the_spend() {
        let (mut wallet, keys, note, addr) = note_fixture();
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), unknown_tree_position());
        spend_note(&mut wallet, &keys, note, unknown_tree_position());
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), 0.into());
        spend_note(&mut wallet, &keys, note, 1.into());

        let mut tree = OrchardShardTree::new(shardtree::store::memory::MemoryShardStore::empty(), 100);
        let cmx = orchard::note::ExtractedNoteCommitment::from(note.commitment());
        tree.append(orchard::tree::MerkleHashOrchard::from_cmx(&cmx), incrementalmerkletree::Retention::Marked).unwrap();
        tree.checkpoint(BlockHeight(10)).unwrap();
        let saved = wallet.accounts[0].spent_orchard_notes[0];
        assert_eq!(saved.recv_h, BlockHeight(10));
        assert_eq!(saved.spent_h, BlockHeight(11));
        let witness = tree.witness_at_checkpoint_id(saved.position, &BlockHeight(10));
        assert!(matches!(witness, Ok(Some(_))), "{:?}", witness.as_ref().err());
    }

    /// A transaction that spends one of our notes and pays nothing back to us, as a staking action
    /// funded exactly has no change output, is still ours (#384): the compact scan matches the
    /// spend by its nullifier, and queues the transaction for the full download that reads its
    /// staking action.
    #[test]
    fn a_spend_with_no_output_to_us_is_found_by_its_nullifier() {
        let (mut wallet, keys, note, addr) = note_fixture();
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), 0.into());

        // One Ironwood action: our note's nullifier, and an output to someone else, which no trial
        // decryption with our keys opens.
        let nf = note.nullifier(keys.orchard_fvk.as_ref().unwrap());
        let cmx = orchard::note::ExtractedNoteCommitment::from(note.commitment());
        let txid = TxId::from_bytes([7; 32]);
        let compact = CompactTx {
            txid: txid.as_ref().to_vec(),
            ironwood_actions: vec![CompactOrchardAction {
                nullifier: nf.to_bytes().to_vec(),
                cmx: cmx.to_bytes().to_vec(),
                ephemeral_key: vec![0; 32],
                ciphertext: vec![0; 52],
            }],
            ..CompactTx::default()
        };

        let mut tree = OrchardShardTree::new(shardtree::store::memory::MemoryShardStore::empty(), 100);
        let (mut next_pos, mut insert_i) = (0, 0);

        // The control: the same action spending someone else's note is not ours.
        let mut unrelated = compact.clone();
        unrelated.txid = vec![6; 32];
        unrelated.ironwood_actions[0].nullifier = orchard::note::Nullifier::from_bytes(&[2; 32]).unwrap().to_bytes().to_vec();
        let (_, ours, ok) = read_compact_tx(&mut wallet, 0, &keys, BlockHeight(11), &unrelated, &mut next_pos, &mut insert_i, &mut tree);
        assert_eq!((ours, ok), (false, true));

        let (found, ours, ok) = read_compact_tx(&mut wallet, 0, &keys, BlockHeight(11), &compact, &mut next_pos, &mut insert_i, &mut tree);
        assert_eq!((found, ours, ok), (txid, true, true));

        let tx = wallet.txs.iter().find(|tx| tx.txid == txid).expect("the spend is recorded as ours");
        assert_eq!((tx.parts[1].spent_note_count, tx.parts[1].recv_note_count), (1, 0));
        assert!(tx.is_on_bc() && tx.part_flags != TxParts::FULL_TX, "queued for the full download");
        assert!(wallet.accounts[0].unspent_orchard_notes.is_empty());
        assert_eq!(wallet.accounts[0].spent_orchard_notes[0].spent_h, BlockHeight(11));
    }

    #[test]
    fn spend_after_the_compact_receive_keeps_the_position() {
        let (mut wallet, keys, note, addr) = note_fixture();
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), 0.into());
        receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), unknown_tree_position());
        spend_note(&mut wallet, &keys, note, unknown_tree_position());
        assert_eq!(wallet.accounts[0].spent_orchard_notes.len(), 1);
        assert_eq!(wallet.accounts[0].spent_orchard_notes[0].position, 0.into());
    }

    fn random_orchard_fvk(rng: &mut rand_chacha::ChaCha20Rng) -> orchard::keys::FullViewingKey {
        loop {
            if let Some(sk) = orchard::keys::SpendingKey::from_bytes(rng.random()).into_option() {
                break orchard::keys::FullViewingKey::from(&sk);
            }
        }
    }

    fn random_note(addr: orchard::Address, zats: u64, rng: &mut rand_chacha::ChaCha20Rng) -> orchard::Note {
        loop {
            let Some(rho) = orchard::note::Rho::from_bytes(&rng.random()).into_option() else { continue; };
            let Some(rseed) = orchard::note::RandomSeed::from_bytes(rng.random(), &rho).into_option() else { continue; };
            if let Some(note) = orchard::Note::from_parts(addr, orchard::value::NoteValue::from_raw(zats), rho, rseed, orchard::note::NoteVersion::V3).into_option() {
                break note;
            }
        }
    }

    /// An Ironwood bundle that spends the `note` of `fvk`, at tree position 0, and pays `outputs`.
    /// It carries no real proof or signatures: the wallet reads transactions and never verifies them.
    fn unproven_ironwood_bundle(
        fvk: &orchard::keys::FullViewingKey, note: orchard::Note, outputs: &[(Option<orchard::keys::OutgoingViewingKey>, orchard::Address, u64)],
        rng: &mut rand_chacha::ChaCha20Rng,
    ) -> orchard::Bundle<orchard::bundle::Authorized, ZatBalance> {
        use incrementalmerkletree::Hashable;
        use orchard::primitives::redpallas;
        let cmx = orchard::note::ExtractedNoteCommitment::from(note.commitment());
        let path = orchard::tree::MerklePath::from_parts(0, [orchard::tree::MerkleHashOrchard::empty_leaf(); 32]);
        let version = orchard::bundle::BundleVersion::ironwood_v3();
        let mut builder = orchard::builder::Builder::new(orchard::builder::BundleType::DEFAULT, version, version.default_flags(), path.root(cmx)).unwrap();
        builder.add_spend(fvk.clone(), note, path).unwrap();
        for (ovk, addr, zats) in outputs {
            builder.add_output(ovk.clone(), *addr, orchard::value::NoteValue::from_raw(*zats), [0; 512]).unwrap();
        }
        let (bundle, _) = builder.build::<ZatBalance>(&mut *rng).unwrap().unwrap();
        let actions = bundle.actions().len();
        bundle.map_authorization(
            &mut (),
            |_, _, _| redpallas::Signature::<redpallas::SpendAuth>::from([0; 64]),
            |_, _| orchard::bundle::Authorized::from_parts(
                orchard::Proof::new(vec![0; orchard::Proof::expected_proof_size(actions)]),
                redpallas::Signature::<redpallas::Binding>::from([0; 64]),
            ),
        )
    }

    /// An Ironwood transaction spending our `note`, at tree position 0, that pays `sent` to a
    /// stranger and the rest less the fee back to us, and its compact form. Its bundle is an
    /// [unproven_ironwood_bundle].
    fn unproven_send(keys: &PreparedKeys, note: orchard::Note, sent: u64, rng: &mut rand_chacha::ChaCha20Rng) -> (Transaction, CompactTx) {
        let fvk = keys.orchard_fvk.as_ref().unwrap();
        let ours = fvk.address_at(0u32, orchard::keys::Scope::External);
        let stranger = random_orchard_fvk(rng).address_at(0u32, orchard::keys::Scope::External);
        let change = note.value().inner() - sent - 2 * marginal_fee();
        let ovk = Some(fvk.to_ovk(orchard::keys::Scope::External));
        let bundle = unproven_ironwood_bundle(fvk, note, &[(ovk.clone(), stranger, sent), (ovk, ours, change)], rng);
        let branch = BranchId::for_height(&TEST_NETWORK, LRZBlockHeight::from_u32(1_000_000));
        let tx = TransactionData::<Authorized>::from_parts_v6(branch, 0, LRZBlockHeight::from_u32(1_000_000), None, None, None, Some(bundle)).freeze().unwrap();
        let mut bytes = Vec::new();
        tx.write(&mut bytes).unwrap();
        let tx = Transaction::read(&bytes[..], branch).unwrap();
        let compact = CompactTx {
            txid: tx.txid().as_ref().to_vec(),
            ironwood_actions: tx.ironwood_bundle().unwrap().actions().iter().map(|action| CompactOrchardAction {
                nullifier: action.nullifier().to_bytes().to_vec(),
                cmx: action.cmx().to_bytes().to_vec(),
                ephemeral_key: action.encrypted_note().epk_bytes.to_vec(),
                ciphertext: action.encrypted_note().enc_ciphertext.0[..52].to_vec(),
            }).collect(),
            ..CompactTx::default()
        };
        (tx, compact)
    }

    /// A send of ours waits in the mempool while blocks without it arrive, gets mined, and may
    /// lose its block to a reorg, while the mempool stream's copies land late or stale and block
    /// ranges come back short or empty. After every wallet pass, a send the node still holds, or
    /// has mined above the scan front, shows as waiting with its spend and change in place; one
    /// mined at or below the front shows at its block; and the record always agrees with the notes.
    #[test]
    fn mempool_send_stays_pending_across_blocks() {
        use rand_chacha::ChaCha20Rng;
        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        println!("mempool_send_stays_pending_across_blocks seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        // How often each path ran: restored from the mempool, restored as mined above the front,
        // left failed as gone, stale stream copies, sends lost to a reorg, sends found by the
        // block scan, and restores after failing from a block.
        let mut seen = [0usize; 7];
        // Deriving keys and building a send are slow in a debug build, so the campaigns share them.
        let (empty_wallet, keys, _, addr) = note_fixture();
        let sends: Vec<_> = (0..6).map(|_| {
            let value = rng.random_range(100_000..10_000_000_000u64);
            let note = random_note(addr, value, &mut rng);
            let sent = rng.random_range(1..value - 2 * marginal_fee());
            let (tx, compact) = unproven_send(&keys, note, sent, &mut rng);
            (note, tx, compact)
        }).collect();
        for campaign in 0..150 {
            let mut wallet = empty_wallet.clone();
            let (note, tx, compact) = &sends[rng.random_range(0..sends.len())];
            let (note, txid) = (*note, tx.txid());
            let nf = note.nullifier(keys.orchard_fvk.as_ref().unwrap());
            receive_note(&mut wallet, &keys, note, addr, BlockHeight(10), 0.into());
            let mut tree = OrchardShardTree::new(shardtree::store::memory::MemoryShardStore::empty(), 100);
            let cmx = orchard::note::ExtractedNoteCommitment::from(note.commitment());
            tree.append(orchard::tree::MerkleHashOrchard::from_cmx(&cmx), incrementalmerkletree::Retention::Marked).unwrap();
            tree.checkpoint(BlockHeight(10)).unwrap();

            // The node: its tip, the send's place, and the first height it replaced since the
            // wallet last read blocks. `lost` holds from a reorg dropping the send until the
            // wallet next reads a copy of it.
            let (mut tip, mut front, mut fork) = (10u32, 10u32, None::<u32>);
            let (mut sent_yet, mut in_mempool, mut mined_at, mut lost) = (false, false, None::<u32>, false);
            let mut copies: Vec<usize> = Vec::new(); // The pass that reads each copy in flight.
            let mine_p = rng.random_range(0.05..0.7);
            let delay = rng.random_range(0..4);
            let rounds = rng.random_range(4..40);
            for round in 0..=rounds {
                let pass = round;
                let event = if round == rounds { 9 } else { rng.random_range(0..10) };
                match event {
                    0 | 1 if !sent_yet => {
                        sent_yet = true;
                        in_mempool = true;
                        copies.push(pass + rng.random_range(0..=delay));
                    }
                    2 | 3 | 4 => {
                        for _ in 0..rng.random_range(1..=3) {
                            tip += 1;
                            if in_mempool && rng.random_bool(mine_p) {
                                in_mempool = false;
                                mined_at = Some(tip);
                            }
                            // The stream starts over at every new tip with the whole mempool.
                            if in_mempool { copies.push(pass + rng.random_range(0..=delay)); }
                        }
                    }
                    5 if tip > 11 => {
                        let depth = rng.random_range(1..=(tip - 10).min(5));
                        let replaced = tip - depth + 1;
                        fork = Some(fork.map_or(replaced, |f| f.min(replaced)));
                        if mined_at.is_some_and(|h| h >= replaced) {
                            // Zebra drops the txs of a block that lost; another node may relay it.
                            mined_at = None;
                            in_mempool = rng.random_bool(0.4);
                            lost = true;
                            seen[4] += 1;
                        }
                        tip = replaced - 1 + depth + rng.random_range(0..=1);
                        for h in replaced..=tip {
                            if in_mempool && rng.random_bool(mine_p) {
                                in_mempool = false;
                                mined_at = Some(h);
                            }
                        }
                        if in_mempool { copies.push(pass + rng.random_range(0..=delay)); }
                    }
                    _ => {
                        // One pass of the wallet loop, in its order: rewind, mempool, blocks, restore.
                        let start = match fork {
                            // The wallet rewinds well below a fork it finds (REWIND_DISTANCE).
                            Some(f) if f <= front => f.saturating_sub(rng.random_range(0..=8)).max(11),
                            _ => front + 1,
                        };
                        // A batch is cut short when its stream breaks or a reorg lands inside it.
                        let end = if fork.is_some() && rng.random_bool(0.7) {
                            rng.random_range(start - 1..=tip.min(start + 2))
                        } else if rng.random_bool(0.3) {
                            rng.random_range(start - 1..=tip)
                        } else {
                            tip
                        };
                        let mut undone = Vec::new();
                        if end >= start {
                            fork = None;
                            undone = rewind_wallet(&mut wallet, BlockHeight(start), BlockHeight(tip));
                            assert!(tree.truncate_to_checkpoint(&BlockHeight(start - 1)).unwrap());
                        }

                        let due = copies.iter().filter(|&&p| p <= pass).count();
                        copies.retain(|&p| p > pass);
                        for _ in 0..due {
                            seen[3] += usize::from(!in_mempool);
                            lost = false;
                            read_full_tx(&mut wallet, 0, &keys, BlockHeight::MEMPOOL, &tx, &mut 0, TxStatus::OnBc);
                        }

                        if end >= start {
                            let mut pos = shard_tree_size(&tree);
                            let mut insert_i = 0;
                            for h in start..=end {
                                update_insert_i(&wallet.txs, &mut insert_i, BlockHeight(h));
                                if mined_at == Some(h) {
                                    read_compact_tx(&mut wallet, 0, &keys, BlockHeight(h), &compact, &mut pos, &mut insert_i, &mut tree);
                                    seen[5] += 1;
                                }
                                tree.checkpoint(BlockHeight(h)).unwrap();
                            }
                            front = end;
                        }

                        for undone_txid in undone {
                            assert_eq!(undone_txid, txid);
                            if !awaits_restore(&wallet, &txid) { continue; }
                            // Older nodes answer a mempool hit with their tip height.
                            let raw_h = if in_mempool { Some(if rng.random() { 0 } else { u64::from(tip) }) } else { mined_at.map(u64::from) };
                            let Some(raw_h) = raw_h else { seen[2] += 1; continue; };
                            let from_block = tx_position(&wallet, &txid).is_some_and(|i| matches!(wallet.txs[i].status, TxStatus::SoftFail(h) if h.is_in_block()));
                            if restore_pending_tx(&mut wallet, &keys, raw_h, &tx) {
                                seen[usize::from(!in_mempool)] += 1;
                                seen[6] += usize::from(from_block);
                            }
                        }

                        let ctx = format!("seed {seed}, campaign {campaign}, pass {pass}: tip {tip}, front {front}, mined {mined_at:?}, mempool {in_mempool}, lost {lost}");
                        let account = &wallet.accounts[0];
                        let spent: Vec<BlockHeight> = account.spent_orchard_notes.iter().filter(|n| n.nf == nf).map(|n| n.spent_h).collect();
                        let unspent = account.unspent_orchard_notes.iter().filter(|n| n.nf == nf).count();
                        let change: Vec<BlockHeight> = account.unspent_orchard_notes.iter().filter(|n| n.txid == txid).map(|n| n.recv_h).collect();
                        assert_eq!(spent.len() + unspent, 1, "{ctx}: one copy of the spent note");
                        assert!(account.spent_orchard_notes.iter().all(|n| n.txid != txid), "{ctx}: the change is never spent");
                        assert!(wallet.txs.windows(2).all(|w| w[0].h <= w[1].h), "{ctx}: txs out of height order");
                        let record = tx_position(&wallet, &txid).map(|i| (wallet.txs[i].h, wallet.txs[i].status));
                        match record {
                            Some((h, TxStatus::OnBc)) => {
                                assert_eq!((spent.as_slice(), change.as_slice()), ([h].as_slice(), [h].as_slice()), "{ctx}: the send at {h} disagrees with its notes");
                            }
                            Some((_, TxStatus::SoftFail(_))) | None => {
                                assert_eq!((unspent, change.len()), (1, 0), "{ctx}: an undone send keeps its spend or change");
                            }
                            Some(other) => panic!("{ctx}: unexpected record {other:?}"),
                        }
                        // Until a pass reads the blocks a reorg replaced, the wallet rightly
                        // believes the old ones.
                        if fork.is_some_and(|f| f <= front) { continue; }
                        let known = wallet.tx_h_map.contains_key(&txid);
                        match (mined_at, in_mempool) {
                            (Some(h), _) if h <= front => {
                                assert_eq!(record, Some((BlockHeight(h), TxStatus::OnBc)), "{ctx}: a scanned send shows at its block");
                            }
                            (Some(_), _) | (None, true) if known && !lost => {
                                assert_eq!(record, Some((BlockHeight::MEMPOOL, TxStatus::OnBc)), "{ctx}: a send the node holds shows as waiting");
                            }
                            _ => {
                                assert!(!matches!(record, Some((h, TxStatus::OnBc)) if h.is_in_block()), "{ctx}: a send off the chain shows at a block");
                            }
                        }
                    }
                }
            }
        }
        println!("restored from the mempool {}, mined above the front {}, left failed {}, stale copies {}, lost to reorgs {}, scanned {}, restored from a block {}",
            seen[0], seen[1], seen[2], seen[3], seen[4], seen[5], seen[6]);
        assert!(seen.iter().all(|&n| n >= 5), "a path went unexercised: {seen:?}");
    }

    #[test]
    fn str_from_ctaz_pads_the_fraction() {
        assert_eq!(str_from_ctaz(0), "0.000");
        assert_eq!(str_from_ctaz(100_000), "0.001");
        assert_eq!(str_from_ctaz(1_000_000), "0.010");
        assert_eq!(str_from_ctaz(10_000_000), "0.100");
        assert_eq!(str_from_ctaz(105_000_000), "1.050");
        assert_eq!(str_from_ctaz(150_000_000), "1.500");
        assert_eq!(str_from_ctaz(500_000_000), "5.000");
        assert_eq!(str_from_ctaz(100_012_345), "1.00012");
    }

    #[test]
    fn decode_send_address_accepts_only_testnet_unified_addresses_with_orchard() {
        use zcash_client_backend::address::Address;

        let account = zip32::AccountId::try_from(0).unwrap();
        let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[7u8; 32], account).unwrap();
        let (full_ua, _) = usk.to_unified_full_viewing_key().default_address(UnifiedAddressRequest::ALLOW_ALL).unwrap();
        assert!(full_ua.orchard().is_some());
        // This wallet's keys derive Orchard receivers only, so the other kinds are built directly.
        let (_, sapling) = sapling_crypto::zip32::ExtendedSpendingKey::master(&[7u8; 32]).unwrap().default_address();
        let transparent = TransparentAddress::PublicKeyHash([1; 20]);

        let orchard_ua = full_ua.encode(&TEST_NETWORK);
        let ok = decode_send_address(&orchard_ua).unwrap();
        assert_eq!(ok, full_ua);

        let reason = |s: &str| decode_send_address(s).unwrap_err();
        let mut reasons = vec![
            reason(&Address::Transparent(transparent).encode(&TEST_NETWORK)),
            reason(&Address::Sapling(Box::new(sapling)).encode(&TEST_NETWORK)),
            reason(&Address::Tex([3; 20]).encode(&TEST_NETWORK)),
            reason(&full_ua.encode(&MAIN_NETWORK)),
            reason(&full_ua.to_zcash_address(NetworkType::Regtest).to_string()),
            reason(&finalizer_address_text(&test_finalizer_address(1), NetworkType::Test)),
            reason(&orchard_ua[..orchard_ua.len() - 1]),
            reason("send it to my friend please"),
            reason(&UnifiedAddress::from_receivers(None, Some(sapling), Some(transparent), None, None).unwrap().encode(&TEST_NETWORK)),
        ];
        println!("{reasons:#?}");
        assert!(reasons[0].starts_with("Transparent"));
        assert!(reasons[1].starts_with("Sapling"));
        assert!(reasons[2].starts_with("TEX"));
        assert!(reasons[3].contains("mainnet"));
        assert!(reasons[4].contains("regtest"));
        assert!(reasons[5].contains("finalizer address"));
        assert!(reasons[6].contains("damaged"));
        assert_eq!(reasons[7], "Not a Zcash address");
        assert!(reasons[8].contains("no Ironwood receiver"));
        assert_eq!(reason(""), "Not a Zcash address");

        let n = reasons.len();
        reasons.sort();
        reasons.dedup();
        assert_eq!(reasons.len(), n, "each kind of wrong address gets its own reason");
    }

    /// Random wallets salted with dust: notes worth 1 zat, exactly the marginal fee, just above
    /// it, and ordinary amounts, with duplicates. `spend_order` keeps every note worth more than
    /// the marginal fee, largest first.
    #[test]
    fn spend_order_resists_dust() {
        use rand_chacha::ChaCha20Rng;
        let fee_unit = marginal_fee();
        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        println!("spend_order_resists_dust seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        for _ in 0..20_000 {
            let n = rng.random_range(0..400);
            let values: Vec<u64> = (0..n).map(|_| match rng.random_range(0..6) {
                0 => 1,
                1 => fee_unit,
                2 => rng.random_range(0..=fee_unit),
                3 => fee_unit + rng.random_range(1..100),
                4 => rng.random_range(fee_unit + 1..10 * fee_unit),
                _ => rng.random_range(1..1_000_000_000),
            }).collect();

            let order = spend_order(&values);
            let mut eligible: Vec<usize> = (0..n).filter(|&i| values[i] > fee_unit).collect();
            assert_eq!(order.len(), eligible.len());
            let mut sorted = order.clone();
            sorted.sort();
            eligible.sort();
            assert_eq!(sorted, eligible);
            assert!(order.windows(2).all(|w| values[w[0]] >= values[w[1]]));
            assert!(order.windows(2).all(|w| values[w[0]] > values[w[1]] || w[0] < w[1]), "ties keep wallet order");
        }
    }

    /// Random wallets through the real Ironwood send path (`send_zats_no_insert`): notes of random
    /// value salted with dust, some too new to spend, some with no known tree position, some
    /// reserved by an earlier preparation, and a random amount, often at the edge of what the
    /// wallet can pay. The send succeeds exactly when the quote says it can. A send spends the
    /// eligible notes in `spend_order`, as few as cover the amount and the builder's own fee, at
    /// most `MAX_IRONWOOD_SPENDS`; a refused one reserves nothing, and no choice of notes would
    /// have paid it.
    #[tokio::test]
    async fn ironwood_send_spends_the_fewest_largest_eligible_notes() {
        use rand_chacha::ChaCha20Rng;
        let fee_unit = marginal_fee();
        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        println!("ironwood_send_spends_the_fewest_largest_eligible_notes seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
        let (mut paid, mut refused, mut hit_cap, mut beyond_cap, mut passed_over, mut exact) = (0, 0, 0, 0, 0, 0);
        for case in 0..100 {
            let n = match case % 4 { 0 => rng.random_range(0..4), 1 => rng.random_range(60..80), _ => rng.random_range(0..45) };
            let values: Vec<u64> = (0..n).map(|_| match rng.random_range(0..6) {
                0 => 1,
                1 => fee_unit,
                2 => fee_unit + rng.random_range(1..100),
                3 => rng.random_range(fee_unit + 1..10 * fee_unit),
                _ => rng.random_range(1..1_000_000_000),
            }).collect();
            let (mut wallet, usk, tree, addr) = funding_fixture(&values);
            // receive_note keeps one note per nullifier, in the order received.
            assert_eq!(wallet.accounts[0].unspent_orchard_notes.len(), n);
            for i in 0..n {
                let note = &mut wallet.accounts[0].unspent_orchard_notes[i];
                match rng.random_range(0..12) {
                    0 => note.recv_h = BlockHeight(rng.random_range(FUNDED_TIP - 1..=FUNDED_TIP)),
                    1 => note.recv_h = BlockHeight::MEMPOOL,
                    2 => note.position = unknown_tree_position(),
                    3 => { let nf = note.nf; wallet.reserved_orchard_nfs.push(nf); }
                    _ => {}
                }
            }
            let eligible = wallet.ironwood_values();
            for (i, note) in wallet.accounts[0].unspent_orchard_notes.iter().enumerate() {
                let spendable = note.recv_h.confirmations(wallet.confirmations_tip()) >= SPENDABLE_CONFIRMATIONS
                    && note.position != unknown_tree_position() && !wallet.reserved_orchard_nfs.contains(&note.nf);
                assert_eq!(eligible[i], if spendable { values[i] } else { 0 });
                passed_over += (!spendable && values[i] > fee_unit) as usize;
            }

            let order = spend_order(&eligible);
            let best = |k: usize| order[..k].iter().map(|&i| eligible[i]).sum::<u64>();
            let max_k = order.len().min(MAX_IRONWOOD_SPENDS);
            let fee = |k: usize| ironwood_fee(k, false);
            // A third of the large wallets need exactly the cap, a third need more inputs than it allows.
            let mode = match case % 12 {
                1 if order.len() > MAX_IRONWOOD_SPENDS => 1,
                5 if order.len() > MAX_IRONWOOD_SPENDS => 4,
                _ => rng.random_range(0..4),
            };
            let amount = match mode {
                0 if max_k > 0 => {
                    let k = rng.random_range(1..=max_k);
                    (best(k).saturating_sub(fee(k)) as i64 + rng.random_range(-2..=2)).max(1) as u64
                }
                1 => best(max_k).saturating_sub(fee(max_k)).max(1),
                2 => rng.random_range(1..=fee_unit * 3),
                4 => {
                    // Every note past the cap is worth more than its marginal fee, so this needs all k.
                    let k = rng.random_range(MAX_IRONWOOD_SPENDS + 1..=order.len());
                    best(k) - fee(k)
                }
                _ => rng.random_range(1..4_000_000_000),
            };

            let quote = wallet.funding(amount, false);
            let reserved_before = wallet.reserved_orchard_nfs.clone();
            let mut tx = ProposedTx::EMPTY;
            let result = wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut tx, &mut client, &usk, amount, &tree, addr, MemoBytes::empty());
            let what = format!("seed {seed}: {n} notes, amount {amount}, eligible {:?}", order.iter().map(|&i| eligible[i]).collect::<Vec<_>>());
            assert_eq!(result.is_ok(), quote.is_ok(), "{what}: {result:?} {quote:?}");
            let Ok(()) = result else {
                assert_eq!(wallet.reserved_orchard_nfs, reserved_before, "{what}: a refused send reserved notes");
                // Fee depends only on the input count, so the largest k notes are the best k.
                assert!((1..=max_k).all(|k| best(k) < amount + fee(k)), "{what}: refused a payable send");
                refused += 1;
                hit_cap += (order.len() > MAX_IRONWOOD_SPENDS) as usize;
                beyond_cap += (best(order.len()) >= amount + fee(order.len())) as usize;
                continue;
            };

            let prep = tx.prep.as_ref().unwrap();
            let notes = &wallet.accounts[0].unspent_orchard_notes;
            let spent: Vec<usize> = prep.o_inputs.iter()
                .map(|spend| notes.iter().position(|note| note.nf == spend.note.nf).expect("spends a wallet note"))
                .collect();
            let k = spent.len();
            assert!(k >= 1 && k <= MAX_IRONWOOD_SPENDS, "{what}: {k} inputs");
            assert_eq!(spent[..], order[..k], "{what}: not the largest eligible notes in order");
            let actual_fee = prepared_builder_fee(prep);
            assert_eq!(actual_fee, prep.fee_required().unwrap().into_u64(), "{what}");
            assert_eq!(quote.as_ref().ok(), Some(&actual_fee), "{what}: the quote priced a different fee");
            assert!(best(k) >= amount + actual_fee, "{what}: underfunded");
            assert!(k == 1 || best(k - 1) < amount + fee(k - 1), "{what}: one input fewer would have paid");
            let output_total: u64 = prep.o_outputs.iter().map(|output| output.zats.into_u64()).sum();
            assert_eq!(best(k), output_total + actual_fee, "{what}: inputs, outputs and fee do not balance");
            assert_eq!(prep.o_outputs[0].zats.into_u64(), amount);
            for &i in &spent { assert!(wallet.reserved_orchard_nfs.contains(&notes[i].nf), "{what}: an input is not reserved"); }
            assert_eq!(wallet.reserved_orchard_nfs.len(), reserved_before.len() + k);
            paid += 1;
            hit_cap += (k == MAX_IRONWOOD_SPENDS) as usize;
            exact += (prep.o_outputs.len() == 1) as usize;
        }
        let counts = format!("paid {paid}, refused {refused}, hit the cap {hit_cap}, beyond the cap {beyond_cap}, passed over {passed_over}, exact {exact}");
        println!("{counts}");
        assert!(paid > 20 && refused > 8 && hit_cap > 3 && beyond_cap > 3 && passed_over > 200 && exact > 3, "{counts}");
    }
    #[test]
    fn funding_planner_prices_cap_fees_and_does_not_confuse_total_balance() {
        let twenty = vec![50_000_000; 20];
        let max_amount = 1_000_000_000 - ironwood_fee(20, true);
        assert!(matches!(ironwood_funding(&twenty, 1_000_000_000, true),
            Err(Unfunded::Short { eligible_balance: 1_000_000_000, eligible_notes: 20, max_amount: m }) if m == max_amount));
        assert_eq!(max_ironwood_amount(&twenty, true), max_amount);
        let mut fragmented = twenty;
        fragmented.push(50_000_000);
        let unfunded = ironwood_funding(&fragmented, 1_000_000_000, true).unwrap_err();
        assert!(matches!(unfunded, Unfunded::NeedsMerge { .. }));
        assert!(unfunded.to_string().contains("20 notes"));
        assert_eq!(ironwood_funding(&[1_000_000_000 + ironwood_fee(1, true)], 1_000_000_000, true).unwrap(), ironwood_fee(1, true));
        assert!(ironwood_funding(&[u64::MAX / 2], u64::MAX, true).is_err());
        assert!(matches!(ironwood_funding(&[50_000_000], 0, false), Err(Unfunded::NoAmount)));
        assert!(matches!(ironwood_funding(&[50_000_000; 100], 4_000_000_000, false), Err(Unfunded::Short { .. })));
    }

    /// The notes a send or stake may spend from `wallet`, and their total.
    fn eligible(wallet: &ManualWallet) -> (usize, u64) {
        let values = wallet.ironwood_values();
        let order = spend_order(&values);
        (order.len(), order.iter().map(|&i| values[i]).sum())
    }

    /// The tip of a funded wallet's chain, on which staking has started.
    const FUNDED_TIP: u32 = zcash_protocol::consensus::CROSSLINK_ACTIVATION_HEIGHT + 50;

    /// A wallet at `FUNDED_TIP` whose notes, worth `values`, have three confirmations.
    fn funding_fixture(values: &[u64]) -> (ManualWallet, UnifiedSpendingKey, OrchardShardTree, orchard::Address) {
        let (mut wallet, keys, _, addr) = note_fixture();
        (wallet.chain_tip_h, wallet.sync_h) = (BlockHeight(FUNDED_TIP), BlockHeight(FUNDED_TIP));
        let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[7; 32], zip32::AccountId::ZERO).unwrap();
        let mut tree = OrchardShardTree::new(shardtree::store::memory::MemoryShardStore::empty(), 100);
        for (i, &value) in values.iter().enumerate() {
            let mut rho_bytes = [0; 32];
            rho_bytes[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
            let rho = orchard::note::Rho::from_bytes(&rho_bytes).unwrap();
            let rseed = (0u8..=255).find_map(|b| orchard::note::RandomSeed::from_bytes([b; 32], &rho).into_option()).unwrap();
            let note = orchard::Note::from_parts(addr, orchard::value::NoteValue::from_raw(value), rho, rseed, orchard::note::NoteVersion::V3).unwrap();
            let cmx = orchard::note::ExtractedNoteCommitment::from(note.commitment());
            tree.append(orchard::tree::MerkleHashOrchard::from_cmx(&cmx), incrementalmerkletree::Retention::Marked).unwrap();
            receive_note(&mut wallet, &keys, note, addr, BlockHeight(FUNDED_TIP - 2), (i as u64).into());
        }
        tree.checkpoint(BlockHeight(FUNDED_TIP - 2)).unwrap();
        (wallet, usk, tree, addr)
    }

    /// Replays preparation into the real transaction builder, without proving or networking.
    fn prepared_builder_fee(prep: &BuildPrep) -> u64 {
        let mut txb = TxBuilder::new(TEST_NETWORK, LRZBlockHeight::from_u32(prep.block_h), prep.build_config.clone());
        for input in &prep.t_inputs {
            txb.add_transparent_input(input.clone());
        }
        for output in &prep.t_outputs {
            txb.add_transparent_output(&output.dst, output.zats).unwrap();
        }
        for spend in &prep.o_inputs {
            txb.add_ironwood_spend::<zip317::FeeError>(spend.fvk.clone(), spend.note.note, spend.witness_merkle_path.clone()).unwrap();
        }
        for output in &prep.o_outputs {
            txb.add_ironwood_output::<zip317::FeeError>(output.ovk.clone(), output.dst, output.zats, output.memo.clone()).unwrap();
        }
        if let Some(action) = &prep.staking_action {
            txb.put_staking_action(action.clone(), prep.staking_signing_key.clone().map(|key| Box::new(key) as Box<dyn BondSigner>));
        }
        txb.get_fee(&zip317::FeeRule::standard()).unwrap().into_u64()
    }

    /// Prepares random sends, from random notes and coins of either pool or both to random outputs,
    /// and staking actions of every kind, which consensus lets touch Ironwood only. The fee the
    /// wallet estimates for each is the fee the real builder charges, the transaction's values leave
    /// exactly that fee, and where the GUI previews the fee, the preview is the same.
    #[tokio::test]
    async fn estimated_fee_is_the_builders_for_every_transaction_kind() {
        use rand_chacha::ChaCha20Rng;
        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        println!("estimated_fee_is_the_builders_for_every_transaction_kind seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());

        // Prepared transactions of each kind, in the order of the match below.
        let mut kinds = [0usize; 7];
        let (mut both_pools, mut to_p2sh, mut no_change, mut previewed, mut refused) = (0, 0, 0, 0, 0);
        for _ in 0..400 {
            let value = |rng: &mut ChaCha20Rng| match rng.random_range(0..5) {
                0 => rng.random_range(1..=2 * marginal_fee()),
                1 => rng.random_range(10_000..1_000_000u64),
                _ => rng.random_range(10_000_000..10_000_000_000u64),
            };
            let notes: Vec<u64> = (0..rng.random_range(1..=MAX_IRONWOOD_SPENDS + 4)).map(|_| value(&mut rng)).collect();
            let max_coins = if rng.random_ratio(1, 4) { MAX_TRANSPARENT_SPENDS + 5 } else { 8 };
            let coins: Vec<u64> = (0..rng.random_range(0..=max_coins)).map(|_| value(&mut rng)).collect();
            let (mut wallet, usk, tree, addr) = funding_fixture(&notes);
            let (t_addr, p2sh, _) = addrs_from_account(&wallet.accounts[0], 0).unwrap();
            wallet.accounts[0].utxos = coins.iter().enumerate().map(|(i, &value)| Txo {
                recv_h: BlockHeight(10), spent_h: BlockHeight(0), id: OutPoint::new(rng.random(), i as u32), value: Zatoshis::from_u64(value).unwrap(),
                t_addr: if rng.random_ratio(1, 10) { p2sh } else { t_addr }, is_coinbase: false,
            }).collect();

            let kind = if rng.random_ratio(2, 5) { 0 } else { rng.random_range(1..kinds.len()) };
            let bond_salt = BondSalt(rng.random());
            let finalizer = bft::FinalizerAddress { cold_key_hash: rng.random(), intent_secret: rng.random() };
            let bond_zats = match kind {
                1 => 10u64.pow(rng.random_range(0..=10)),
                _ if rng.random_ratio(1, 4) => rng.random_range(1..=4 * marginal_fee()),
                _ => rng.random_range(1..=10_000_000_000),
            };
            let signing_key = usk.bond().unwrap().derive_signing_key(&finalizer.cold_key_hash, bond_zats, &bond_salt);
            let unique_pubkey = signing_key.public_key();
            let tag = usk.bond().unwrap().viewing_key().tag(&unique_pubkey, &finalizer.cold_key_hash, bond_zats, &bond_salt);
            let signature = None;
            let spends = TxId::from_bytes(rng.random());
            let action = match kind {
                0 => None,
                1 => Some(StakingAction::Create { amount_zats: bond_zats, unique_pubkey, bond_salt, tag, target_finalizer: finalizer, signature }),
                2 => Some(StakingAction::ConvertFinalizerReward {
                    unique_pubkey, signature, bond_salt, tag, this_finalizer: bft::PubKeyID(finalizer.cold_key_hash), amount_zats: bond_zats,
                    last_conversion: spends, finalizer_signature: bft::scheme::TaggedSignature::ed25519(rng.random()),
                }),
                3 => Some(StakingAction::PublishHotKey(Arc::new(bft::hot_key::HotKeyCertificate {
                    chain_id: rng.random(), key_version: rng.random(), hot_key: bft::scheme::PublicKey::Blincs(rng.random()),
                    cold_key: bft::scheme::ColdPublicKey::Blincs(rng.random()), intent_commitment: rng.random(),
                    cold_signature: bft::scheme::ColdSignature::Blincs(Box::new(rng.random())),
                }))),
                4 => Some(StakingAction::Unbond { unique_pubkey, signature, spends }),
                5 => Some(StakingAction::Redelegate { unique_pubkey, signature, from_finalizer: finalizer, to_finalizer: finalizer, spends }),
                _ => {
                    // The wallet withdraws only a bond that it saw unbonded.
                    wallet.txs.push(WalletTx { txid: spends, h: BlockHeight(FUNDED_TIP - 1), status: TxStatus::OnBc, part_flags: TxParts::FULL_TX,
                        staking_action: Some(StakingAction::Unbond { unique_pubkey, signature: None, spends }), ..WalletTx::EMPTY });
                    Some(StakingAction::Withdraw { amount_zats: bond_zats, unique_pubkey, signature, spends })
                }
            };
            let withdrawn = if kind == 6 { bond_zats } else { 0 };
            let bonded = if kind == 1 { bond_zats } else { 0 };

            let pools = match (kind, rng.random_range(0..5)) {
                (0, 0) => vec![TxPool::Transparent],
                (0, 1 | 2) => vec![TxPool::Transparent, TxPool::Ironwood(&tree)],
                (0, 3) => vec![TxPool::Ironwood(&tree), TxPool::Transparent],
                (6, 0) => vec![],
                _ => vec![TxPool::Ironwood(&tree)],
            };
            let available = withdrawn + pools.iter().map(|pool| match pool {
                TxPool::Transparent => coins.iter().sum::<u64>(),
                TxPool::Ironwood(_) => notes.iter().sum(),
            }).sum::<u64>();
            // Each output's value, and its transparent address, or None for an Ironwood one.
            let more_outputs = if rng.random_ratio(1, 2) { 0 } else { rng.random_range(0..=3) };
            let mut outputs: Vec<(u64, Option<TransparentAddress>)> = (0..usize::from(kind == 0) + more_outputs).map(|_| {
                let dst = match rng.random_range(0..4) {
                    0 if kind == 0 => Some(TransparentAddress::PublicKeyHash(rng.random())),
                    1 if kind == 0 => Some(TransparentAddress::ScriptHash(rng.random())),
                    _ => None,
                };
                // Half aim near all the funds, which the first pool alone often can't cover.
                let max_shift = if rng.random() { 3 } else { 20 };
                let max_zats = (available >> rng.random_range(0..max_shift)).max(1);
                (rng.random_range(1..=max_zats), dst)
            }).collect();

            // The second attempt sends what the first left as change, less what the change cost.
            for attempt in 0..2 {
                let built: Vec<TxOutput> = outputs.iter().map(|&(zats, dst)| {
                    let zats = Zatoshis::from_u64(zats).unwrap();
                    match dst {
                        Some(dst) => TxOutput::Transparent { dst, zats },
                        None => TxOutput::Ironwood { ovk: None, dst: addr, zats, memo: MemoBytes::empty() },
                    }
                }).collect();
                let ironwood_outputs = outputs.iter().filter(|(_, dst)| dst.is_none()).count();
                // The GUI previews an Ironwood send of one output, and a stake.
                let preview = (matches!(pools[..], [TxPool::Ironwood(_)]) && outputs.len() == ironwood_outputs && [(0, 1), (1, 0)].contains(&(kind, outputs.len())))
                    .then(|| wallet.funding(if kind == 1 { bond_zats } else { outputs[0].0 }, kind == 1));
                let opts = TxOptions { src_pools: &pools, staking_action: action.clone(), staking_signing_key: (kind != 3).then(|| signing_key.clone()) };
                let mut tx = ProposedTx::EMPTY;
                let result = wallet.send_zats_no_insert(TEST_NETWORK, &mut tx, &mut client, &built, &usk, &opts);
                if let Some(preview) = &preview {
                    assert_eq!(preview.is_ok(), result.is_ok(), "preview {preview:?}, build {result:?}");
                }
                if let Err(error) = result {
                    assert!(["Insufficient", "Merge notes explicitly"].iter().any(|why| error.contains(why)), "{error}");
                    assert!(wallet.reserved_orchard_nfs.is_empty());
                    refused += 1;
                    break;
                }

                let prep = tx.prep.as_ref().unwrap();
                let fee = prepared_builder_fee(prep);
                assert_eq!(prep.fee_required().unwrap().into_u64(), fee, "kind {kind}, {} coins, {} notes, outputs {outputs:?}", prep.t_inputs.len(), prep.o_inputs.len());
                if let Some(preview) = preview {
                    assert_eq!(preview.unwrap(), fee);
                    previewed += 1;
                }
                let spent = prep.t_inputs.iter().map(|input| input.coin().value().into_u64()).sum::<u64>()
                    + prep.o_inputs.iter().map(|spend| spend.note.note.value().inner()).sum::<u64>();
                let paid = prep.t_outputs.iter().map(|output| output.zats.into_u64()).sum::<u64>()
                    + prep.o_outputs.iter().map(|output| output.zats.into_u64()).sum::<u64>();
                assert_eq!(spent + withdrawn, paid + bonded + fee, "kind {kind}, outputs {outputs:?}");

                kinds[kind] += 1;
                both_pools += usize::from(!prep.t_inputs.is_empty() && !prep.o_inputs.is_empty());
                to_p2sh += usize::from(outputs.iter().any(|(_, dst)| matches!(dst, Some(TransparentAddress::ScriptHash(_)))));
                no_change += usize::from(prep.o_outputs.len() == ironwood_outputs);

                if attempt == 1 || outputs.is_empty() { break; }
                let sent: u64 = outputs.iter().map(|&(zats, _)| zats).sum();
                let without_change = prep.fee_with_outputs(ironwood_outputs).unwrap().into_u64();
                outputs[0].0 += spent + withdrawn - bonded - sent - without_change;
                wallet.reserved_orchard_nfs.clear();
            }
        }
        let counts = format!("prepared of each kind {kinds:?}, both pools {both_pools}, to P2SH {to_p2sh}, no change {no_change}, previewed {previewed}, refused {refused}");
        println!("{counts}");
        assert!(kinds.iter().all(|&n| n > 5) && both_pools > 3 && to_p2sh > 10 && no_change > 20 && previewed > 3 && refused > 5,"{counts}");
    }

    #[tokio::test]
    async fn funding_real_builder_prices_send_and_stake_at_exact_boundary_and_cap() {
        let target = test_finalizer_address(1);
        for staking in [false, true] {
            for count in [1, 3, MAX_IRONWOOD_SPENDS] {
                // Keep the bond amount a valid power of ten; vary the input balance instead.
                let amount = 1_000_000_000;
                // Ironwood pairs spends/outputs; staking adds one ZIP-317 action.
                let expected_fee = marginal_fee() * (count.max(2) + usize::from(staking)) as u64;
                for surplus in [-1i64, 0, 12_345] {
                    let total = (amount + expected_fee) as i64 + surplus;
                    let total = total as u64;
                    let mut values = vec![total / count as u64; count];
                    values[0] += total % count as u64;
                    let (mut wallet, usk, tree, addr) = funding_fixture(&values);
                    let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
                    let funding = wallet.funding(amount, staking);
                    assert_eq!(funding.is_ok(), surplus >= 0, "{count} notes, staking={staking}: {funding:?}");
                    assert_eq!(max_ironwood_amount(&wallet.ironwood_values(), staking), total - expected_fee);
                    if surplus < 0 {
                        // A valid amount one zat short of amount + actual fee must not reserve notes.
                        let mut rejected = ProposedTx::EMPTY;
                        let result = if staking {
                            wallet.stake_ironwood_to_finalizer(TEST_NETWORK, &mut rejected, &mut client, &usk, amount, &tree, target)
                        } else {
                            wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut rejected, &mut client, &usk, amount, &tree, addr, MemoBytes::empty())
                        };
                        assert!(result.unwrap_err().contains("Insufficient eligible funds"));
                        assert!(wallet.reserved_orchard_nfs.is_empty());
                        continue;
                    }
                    assert_eq!(funding.unwrap(), expected_fee);
                    let change = surplus as u64;
                    let mut tx = ProposedTx::EMPTY;
                    if staking {
                        wallet.stake_ironwood_to_finalizer(TEST_NETWORK, &mut tx, &mut client, &usk, amount, &tree, target).unwrap();
                    } else {
                        wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut tx, &mut client, &usk, amount, &tree, addr, MemoBytes::empty()).unwrap();
                    }
                    let prep = tx.prep.as_ref().unwrap();
                    assert_eq!(prep.o_inputs.len(), count);
                    assert_eq!(prep.o_outputs.len(), usize::from(!staking) + usize::from(change > 0));
                    let actual_fee = prepared_builder_fee(prep);
                    assert_eq!(actual_fee, expected_fee);
                    assert_eq!(prep.fee_required().unwrap().into_u64(), actual_fee);
                    assert_eq!(wallet.reserved_orchard_nfs.len(), count);
                    let output_total: u64 = prep.o_outputs.iter().map(|output| output.zats.into_u64()).sum();
                    assert_eq!(total - output_total - if staking { amount } else { 0 }, actual_fee);
                }
            }
        }
    }

    #[tokio::test]
    async fn funding_builder_matches_quote_and_reserves_prepared_notes() {
        let (mut wallet, usk, tree, addr) = funding_fixture(&[50_000_000; 21]);
        let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
        let target = test_finalizer_address(1);
        let mut stake = ProposedTx::EMPTY;
        let error = wallet.stake_ironwood_to_finalizer(TEST_NETWORK, &mut stake, &mut client, &usk, 1_000_000_000, &tree, target).unwrap_err();
        assert!(error.contains("Merge notes explicitly"));
        assert!(wallet.reserved_orchard_nfs.is_empty());
        let fee = wallet.funding(100_000_000, false).unwrap();
        let mut send = ProposedTx::EMPTY;
        assert!(wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut send, &mut client, &usk, 100_000_000, &tree, addr, MemoBytes::empty()).is_ok());
        let prep = send.prep.as_ref().unwrap();
        assert_eq!(prep.o_inputs.len(), 3);
        assert_eq!(prep.fee_required().unwrap().into_u64(), fee);
        assert_eq!(prepared_builder_fee(prep), fee);
        assert_eq!(eligible(&wallet).0, 18);
        for spend in &prep.o_inputs { assert!(wallet.reserved_orchard_nfs.contains(&spend.note.nf)); }
        let mut send2 = ProposedTx::EMPTY;
        assert!(wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut send2, &mut client, &usk, 100_000_000, &tree, addr, MemoBytes::empty()).is_ok());
        assert!(send2.prep.as_ref().unwrap().o_inputs.iter().all(|other| prep.o_inputs.iter().all(|first| first.note.nf != other.note.nf)));
    }

    /// A shield through the real transparent send path: it spends the fewest largest P2PKH coins
    /// that pay it, at most `MAX_TRANSPARENT_SPENDS`, passes over a P2SH coin worth more than any,
    /// and its inputs pay its outputs and the ZIP-317 fee exactly.
    #[tokio::test]
    async fn shield_spends_the_fewest_largest_p2pkh_coins() {
        let fee_unit = marginal_fee();
        // The two Ironwood actions, and one for each 160 bytes of P2PKH inputs, 150 bytes each.
        let fee = |k: usize| fee_unit * ((150 * k as u64).div_ceil(160) + 2);
        let coins = MAX_TRANSPARENT_SPENDS + 5;
        let values: Vec<u64> = (0..coins as u64).map(|i| 1_000_000 + i * 10_000).collect();
        let mut largest: Vec<usize> = (0..coins).collect();
        largest.sort_by(|&a, &b| values[b].cmp(&values[a]));
        let best = |k: usize| largest[..k].iter().map(|&i| values[i]).sum::<u64>();
        let all = user_shield_zats(&values).unwrap();
        for (zats, k) in [(all, MAX_TRANSPARENT_SPENDS), (best(3) - fee(3), 3)] {
            let (mut wallet, usk, tree, _) = funding_fixture(&[]);
            let (t_addr, p2sh, _) = addrs_from_account(&wallet.accounts[0], 0).unwrap();
            let utxo = |i: usize, value: u64, t_addr| Txo { recv_h: BlockHeight(10), spent_h: BlockHeight(0),
                id: OutPoint::new([i as u8 + 1; 32], i as u32), value: Zatoshis::from_u64(value).unwrap(), t_addr, is_coinbase: false };
            wallet.accounts[0].utxos = values.iter().enumerate().map(|(i, &value)| utxo(i, value, t_addr)).collect();
            wallet.accounts[0].utxos.push(utxo(coins, 1_000_000_000, p2sh));
            let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
            let mut tx = ProposedTx::EMPTY;
            wallet.shield_transparent_zats(TEST_NETWORK, &mut tx, &mut client, &usk, zats, &tree, MemoBytes::empty()).unwrap();
            let prep = tx.prep.as_ref().unwrap();
            let spent: Vec<OutPoint> = prep.t_inputs.iter().map(|input| input.outpoint().clone()).collect();
            let expected: Vec<OutPoint> = largest[..k].iter().map(|&i| wallet.accounts[0].utxos[i].id.clone()).collect();
            assert_eq!(spent, expected, "shielding {zats}");
            assert!(best(k) >= zats + fee(k) && (k == 1 || best(k - 1) < zats + fee(k - 1)), "shielding {zats}");
            assert_eq!(prep.fee_required().unwrap().into_u64(), fee(k));
            let output_total: u64 = prep.o_outputs.iter().map(|output| output.zats.into_u64()).sum();
            assert_eq!(best(k), output_total + fee(k));
        }
    }

    /// A send, a stake and a shield that only maturing mined coins could pay say so, with the
    /// blocks left, and the GUI's preview says the same. Once mature, the coin is just unshielded.
    #[tokio::test]
    async fn unfunded_spends_say_how_long_mined_coins_mature() {
        for (age, left) in [(0, 99), (59, 40), (98, 1), (99, 0)] {
            let (mut wallet, usk, tree, addr) = funding_fixture(&[50_000_000]);
            let (t_addr, _, _) = addrs_from_account(&wallet.accounts[0], 0).unwrap();
            wallet.accounts[0].utxos = vec![Txo { recv_h: BlockHeight(FUNDED_TIP - age), spent_h: BlockHeight(0),
                id: OutPoint::new([1; 32], 0), value: Zatoshis::const_from_u64(250_000_000), t_addr, is_coinbase: true }];
            let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
            let send = wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut ProposedTx::EMPTY, &mut client, &usk, 100_000_000, &tree, addr, MemoBytes::empty()).unwrap_err();
            let stake = wallet.stake_ironwood_to_finalizer(TEST_NETWORK, &mut ProposedTx::EMPTY, &mut client, &usk, 100_000_000, &tree, test_finalizer_address(1)).unwrap_err();
            let shield = wallet.shield_transparent_zats(TEST_NETWORK, &mut ProposedTx::EMPTY, &mut client, &usk, 100_000_000, &tree, MemoBytes::empty());
            let state = WalletState {
                funding_values: wallet.ironwood_values(),
                user_maturing: maturing_coins(&wallet.accounts[0].utxos, BlockHeight(FUNDED_TIP + 1)),
                user_unshielded_funds: if left == 0 { 250_000_000 } else { 0 },
                ..WalletState::new()
            };
            assert_eq!(send, state.send_funding(100_000_000).unwrap_err().to_string());
            assert_eq!(stake, state.stake_funding(100_000_000).unwrap_err().to_string());
            if left == 0 {
                assert!(send.contains("Insufficient eligible funds") && stake.contains("Insufficient eligible funds"), "{send} {stake}");
                shield.unwrap();
            } else {
                let wait = format!("mature in {};", blocks_str(left));
                for error in [send, stake, shield.unwrap_err()] { assert!(error.contains(&wait), "{error}"); }
            }
        }
    }

    #[tokio::test]
    async fn funding_merge_constructs_one_self_output_for_twenty_notes_minus_actual_fee() {
        let (mut wallet, usk, tree, addr) = funding_fixture(&[50_000_000; 21]);
        let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
        let mut merge = ProposedTx::EMPTY;
        wallet.merge_ironwood_notes(TEST_NETWORK, &mut merge, &mut client, &usk, &tree).unwrap();
        let prep = merge.prep.as_ref().unwrap();
        assert_eq!(prep.o_inputs.len(), 20);
        assert_eq!(prep.o_outputs.len(), 1);
        assert_eq!(prep.o_outputs[0].dst, addr);
        let actual_fee = prepared_builder_fee(prep);
        assert_eq!(actual_fee, 20 * marginal_fee());
        assert_eq!(prep.fee_required().unwrap().into_u64(), actual_fee);
        assert_eq!(prep.o_outputs[0].zats.into_u64(), 1_000_000_000 - actual_fee);
        assert!(prep.t_inputs.is_empty() && prep.t_outputs.is_empty() && prep.staking_action.is_none());
        assert_eq!(eligible(&wallet).0, 1);
        // A second explicit merge cannot consume notes reserved by the first preparation.
        assert!(wallet.merge_ironwood_notes(TEST_NETWORK, &mut ProposedTx::EMPTY, &mut client, &usk, &tree).unwrap_err().contains("at least two"));
    }

    #[test]
    fn funding_eligibility_excludes_dust_unknown_positions_pending_and_sent_notes() {
        let fee = marginal_fee();
        let (mut wallet, _, _, _) = funding_fixture(&[1, fee, fee + 1, 50_000_000, 50_000_000, 50_000_000, 50_000_000]);
        wallet.accounts[0].unspent_orchard_notes[3].position = unknown_tree_position();
        wallet.accounts[0].unspent_orchard_notes[4].recv_h = BlockHeight(FUNDED_TIP - 1); // two confirmations
        let nf = wallet.accounts[0].unspent_orchard_notes[5].nf;
        wallet.reserved_orchard_nfs.push(nf);
        let (notes, balance) = eligible(&wallet);
        assert_eq!((notes, balance), (2, fee + 1 + 50_000_000));
        wallet.reserved_orchard_nfs.clear();
        wallet.sent_txs.insert(TxId::from_bytes([3; 32]), SentTx { data: vec![], expiry_h: None,
            resent_h: BlockHeight::INVALID, t_spends: vec![], o_spends: vec![nf] });
        assert_eq!(eligible(&wallet).1, balance);
        // Scan lag is authoritative; a network tip alone cannot create confirmations.
        wallet.sync_h = BlockHeight(FUNDED_TIP - 1);
        assert_eq!(eligible(&wallet).0, 0);
    }

    #[test]
    fn idle_proposals_preserve_useful_send_and_stake_errors() {
        let mut state = WalletState::new();
        let idle = ProposedTx::EMPTY;
        assert!(!idle.is_in_progress());
        state.send_error = "Not enough confirmed notes to cover the payment and fee.".to_string();
        state.stake_error = "Merge notes explicitly before staking.".to_string();
        state.waiting_for_send = true;
        state.waiting_for_stake_to_finalizer = true;
        for _ in 0..3 {
            state.record_proposal_progress(idle.is_in_progress(), false, WalletTx::EMPTY);
            state.record_proposal_progress(idle.is_in_progress(), true, WalletTx::EMPTY);
        }
        assert_eq!(state.send_error, "Not enough confirmed notes to cover the payment and fee.");
        assert_eq!(state.stake_error, "Merge notes explicitly before staking.");
        assert!(state.waiting_for_send && state.waiting_for_stake_to_finalizer);

        // A real proposal's failure is still reported after its slot has been reset.
        let failed = WalletTx { status: TxStatus::HardFail(BlockHeight::PROPOSED, ErrBuf::from_str("Proof failed.")), ..WalletTx::EMPTY };
        state.record_proposal_progress(true, false, failed.clone());
        state.record_proposal_progress(true, true, failed);
        assert_eq!(state.send_error, "Proof failed.");
        assert_eq!(state.stake_error, "Proof failed.");
        assert!(!state.waiting_for_send && !state.waiting_for_stake_to_finalizer);
    }

    #[test]
    fn busy_staged_merge_is_rejected_without_a_deferred_action() {
        let rpc = WalletRpcState::new();
        // Accept the first request, as the wallet does before preparing its merge.
        let (first_sender, _first_receiver) = tokio::sync::oneshot::channel();
        rpc.stage_merge_notes(first_sender).unwrap();
        let first = take_ready_staged_merge_notes(&rpc, false, false, false).unwrap();
        for (merging, confirming, shielding, expected_reason) in [
            (true, false, false, "A merge is already in progress"),
            (false, true, false, "A merge is already in progress"),
            (false, false, true, "Wallet shielding is in progress"),
        ] {
            let (sender, mut receiver) = tokio::sync::oneshot::channel();
            rpc.stage_merge_notes(sender).unwrap();
            assert!(take_ready_staged_merge_notes(&rpc, merging, confirming, shielding).is_none());
            let reason = receiver.try_recv().unwrap().unwrap_err();
            assert!(reason.starts_with(expected_reason), "{reason}");
            assert!(rpc.merge_notes.lock().unwrap().is_none());
            // Finishing the first operation must not start the rejected second request.
            assert!(take_ready_staged_merge_notes(&rpc, false, false, false).is_none());
        }
        drop(first);
    }

    #[test]
    fn merge_tx_label_fits_word_wrapped_wallet_dialogs() {
        let id = TxId::from_bytes(std::array::from_fn(|i| i as u8));
        let full = id.to_string();
        let label = merge_tx_label(id);
        assert_eq!(label, format!("{}..{}", &full[..8], &full[56..]));
        assert_eq!(label.len(), 18);
        let status = format!("Merge {label}: waiting for confirmations (1/{SPENDABLE_CONFIRMATIONS}).");
        assert!(status.split_whitespace().all(|word| word.len() <= 20));
        assert!(!status.contains(&full));
    }

    #[test]
    fn funding_merge_is_explicit_and_never_queues_or_retries_a_stake() {
        let mut state = WalletState::new();
        state.funding_values = vec![50_000_000; 21];
        assert!(matches!(state.stake_funding(1_000_000_000), Err(Unfunded::NeedsMerge { .. })));
        assert!(state.actions_in_flight.is_empty());
        state.merge_notes();
        state.merge_notes();
        assert_eq!(state.actions_in_flight.len(), 1);
        assert_eq!(state.actions_in_flight.pop_front(), Some(WalletAction::MergeNotes));
        assert!(state.waiting_for_merge);
        assert!(state.actions_in_flight.is_empty());
    }

    #[tokio::test]
    async fn funding_staking_missing_bond_and_branch_mismatch_return_specific_errors() {
        let (mut wallet, usk, tree, addr) = funding_fixture(&[50_000_000; 2]);
        let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
        let target = test_finalizer_address(1);
        let mut tx = ProposedTx::EMPTY;
        let key = BondKey::from_blincs([9; BondKey::BLINCS_KEY_BYTES]);
        assert!(wallet.unbond_using_ironwood(TEST_NETWORK, &mut tx, &mut client, &usk, &tree, key).unwrap_err().contains("create action for bond"));
        assert!(wallet.redelegate_bond_using_ironwood(TEST_NETWORK, &mut tx, &mut client, &usk, &tree, key, target, &TEST_CHAIN_ID, &[]).unwrap_err().contains("create action for bond"));
        assert!(wallet.claim_bond_using_ironwood(TEST_NETWORK, &mut tx, &mut client, &usk, &tree, key).await.unwrap_err().contains("create action for bond"));
        let withdrawal = TxOptions {
            staking_action: Some(StakingAction::Withdraw {
                amount_zats: 50_000_000, unique_pubkey: key, signature: None, spends: TxId::from_bytes([0; 32]),
            }),
            ..TxOptions::default()
        };
        assert_eq!(wallet.send_zats_no_insert(TEST_NETWORK, &mut tx, &mut client, &[], &usk, &withdrawal).unwrap_err(),
            "Could not find the unbonding action for this bond; it is not ready to claim.");
        wallet.chain_tip_h = BlockHeight(zcash_protocol::consensus::CROSSLINK_ACTIVATION_HEIGHT - 2);
        assert!(wallet.stake_ironwood_to_finalizer(TEST_NETWORK, &mut tx, &mut client, &usk, 10_000_000, &tree, target).unwrap_err().contains("Staking starts at height"));
        wallet.branch_mismatch = Some((1, 2));
        assert!(wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut tx, &mut client, &usk, 100_000, &tree, addr, MemoBytes::empty()).unwrap_err().contains("consensus branch"));
        assert!(wallet.reserved_orchard_nfs.is_empty());
    }

    /// A bond tx that pays us 1 zat is not our bond (#295); our own bond and its claim still are.
    #[tokio::test]
    async fn staking_positions_ignore_a_foreign_bond_that_pays_us() {
        // The attacker bonds 10 cTAZ in a tx that also pays the victim 1 zat of its change.
        let (mut attacker, attacker_usk, tree, attacker_addr) = funding_fixture(&[2_000_000_000]);
        let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
        let target = test_finalizer_address(3);
        let mut stake = ProposedTx::EMPTY;
        attacker.stake_ironwood_to_finalizer(TEST_NETWORK, &mut stake, &mut client, &attacker_usk, 1_000_000_000, &tree, target).unwrap();
        let mut prep = stake.prep.take().unwrap();
        let build_config = prep.build_config.clone();
        let victim_usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[42; 32], zip32::AccountId::ZERO).unwrap();
        let victim_keys = PreparedKeys::from_ufvk_all(&victim_usk.to_unified_full_viewing_key());
        let victim_addr = victim_keys.orchard_fvk.as_ref().unwrap().address_at(0u32, orchard::keys::Scope::External);
        let one = Zatoshis::from_u64(1).unwrap();
        let ovk = prep.o_outputs[0].ovk.clone();
        prep.o_outputs[0].zats = (prep.o_outputs[0].zats - one).unwrap();
        prep.o_outputs.push(ProposedOrchardOutput { ovk: ovk.clone(), dst: victim_addr, zats: one, memo: MemoBytes::empty() });
        let bond_tx = ManualWallet::build_tx_from_prep(TEST_NETWORK, prep).unwrap();
        let bond_tx = bond_tx.transaction();
        let bond = bond_tx.staking_action().unwrap();

        let account = ManualAccount {
            ufvk: victim_usk.to_unified_full_viewing_key(), bond_sk: victim_usk.bond().cloned(), birthday: BlockHeight(0), balance_changes: vec![],
            fully_decoded_h: BlockHeight(0), fully_detected_h: BlockHeight(0),
            recv_txos: vec![], utxos: vec![], stxos: vec![],
            recv_orchard_notes: vec![], unspent_orchard_notes: vec![], spent_orchard_notes: vec![],
        };
        let mut victim = ManualWallet {
            name: "victim", accounts: vec![account], strms: vec![],
            chain_tip_h: BlockHeight(FUNDED_TIP), sync_h: BlockHeight(FUNDED_TIP), branch_mismatch: None,
            txs: vec![], tx_h_map: HashMap::new(), seen_bond_values: HashMap::new(), seen_bond_txids: HashMap::new(), care_about_bonds: vec![], missing_bonds: HashMap::new(),
            sent_txs: HashMap::new(), reserved_orchard_nfs: Vec::new(),
        };
        read_full_tx(&mut victim, 0, &victim_keys, BlockHeight(FUNDED_TIP + 1), bond_tx, &mut 0, TxStatus::OnBc).unwrap();
        let seen = victim.txs.iter().find(|tx| tx.txid == bond_tx.txid()).unwrap();
        assert_eq!(seen.parts[WalletTxPart::SHIELDED].recv_zats, one);
        assert_eq!(seen.staking_action, None);
        let (bonded, unbonding) = stake_positions(&victim.txs, &TEST_CHAIN_ID);
        assert!(bonded.is_empty() && unbonding.is_empty());

        // The attacker paid for it, so it is the attacker's bond.
        let attacker_keys = PreparedKeys::from_ufvk_all(&attacker.accounts[0].ufvk);
        read_full_tx(&mut attacker, 0, &attacker_keys, BlockHeight(FUNDED_TIP + 1), bond_tx, &mut 0, TxStatus::OnBc).unwrap();
        let (bonded, _) = stake_positions(&attacker.txs, &TEST_CHAIN_ID);
        assert_eq!(bonded.iter().map(|(b, _, zats)| (b.pk, *zats)).collect::<Vec<_>>(), vec![(bond.bond_key().unwrap(), 1_000_000_000)]);

        // A claim spends none of our notes: its only proof of ownership is change we can open.
        let (fin, amount, salt) = bond.bond_terms().unwrap();
        let withdraw = StakingAction::Withdraw {
            amount_zats: amount, unique_pubkey: bond.bond_key().unwrap(), signature: None, spends: bond_tx.txid(),
        };
        let mut claim = BuildPrep {
            block_h: FUNDED_TIP + 2, build_config, t_keys: TransparentSigningSet::new(), s_keys: vec![], o_keys: vec![],
            t_inputs: vec![], t_outputs: vec![], o_inputs: vec![],
            o_outputs: vec![ProposedOrchardOutput { ovk, dst: attacker_addr, zats: Zatoshis::ZERO, memo: MemoBytes::empty() }],
            staking_action: Some(withdraw),
            staking_signing_key: attacker_usk.bond().unwrap().recover_signing_key(&fin, amount, &salt, bond.bond_key().unwrap(), &bond.bond_tag().unwrap()),
        };
        claim.o_outputs[0].zats = Zatoshis::from_u64(amount - claim.fee_required().unwrap().into_u64()).unwrap();
        let claim_tx = ManualWallet::build_tx_from_prep(TEST_NETWORK, claim).unwrap();
        read_full_tx(&mut attacker, 0, &attacker_keys, BlockHeight(FUNDED_TIP + 2), claim_tx.transaction(), &mut 0, TxStatus::OnBc).unwrap();
        let claimed = attacker.txs.iter().find(|tx| tx.txid == claim_tx.transaction().txid()).unwrap();
        assert_eq!(claimed.staking_action, claim_tx.transaction().staking_action());
        assert!(claimed.staking_action.is_some());
    }

    /// The transaction of `action` whose costs and `fee` an unproven `bundle` pays, as a wallet reads
    /// it from the node's bytes. It passes every consensus rule that needs neither the chain nor a
    /// proof or signature.
    fn unproven_staking_tx(action: &StakingAction, bundle: orchard::Bundle<orchard::bundle::Authorized, ZatBalance>, fee: u64) -> Transaction {
        use zcash_primitives::transaction::bytes::{V7AuthBundleBytes, V7EffectBundleBytes};
        use zcash_primitives::transaction::uninterpreted;
        use zcash_primitives::transaction::zip248::{BundleId, BundleType, BundleVariant, ValuePoolDeltas};
        let h = LRZBlockHeight::from_u32(FUNDED_TIP + 1);
        let branch = BranchId::for_height(&TEST_NETWORK, h);
        let mut deltas = action.value_pool_deltas().unwrap();
        deltas.push((BundleType::IRONWOOD, *bundle.value_balance()));
        deltas.push((BundleType::FEE, -Zatoshis::from_u64(fee).unwrap()));
        let deltas = deltas.into_iter().map(|(ty, value)| (BundleId::new(ty, BundleVariant::DEFAULT), value));
        let bundle_type = action.bundle_type();
        let staking = uninterpreted::Bundle::from_parts(
            V7EffectBundleBytes::Staking(action.unsigned()),
            Some(V7AuthBundleBytes::Staking { bundle_type, signature: action.signature().expect("a bond action signed").clone() }),
        ).unwrap();
        let tx = TransactionData::<Authorized>::from_parts_with_value_pool_deltas(
            TxVersion::V7, branch, 0, h + 100, ValuePoolDeltas::from_entries(deltas).unwrap(),
            None, None, None, None, Some(bundle), None, BTreeMap::from([(bundle_type, staking)]),
        ).unwrap().freeze().unwrap();
        let mut bytes = Vec::new();
        tx.write(&mut bytes).unwrap();
        let tx = Transaction::read(&bytes[..], branch).unwrap();
        tx.check_v7_contextual_rules(&TEST_NETWORK, h).unwrap();
        assert_eq!(tx.staking_action().as_ref(), Some(action));
        tx
    }

    /// Wallets restored from their seeds read transactions that hold a Create or a Convert and no
    /// note that they know of, except that some pay one of them. Exactly the owner of each
    /// bond keeps its action, recovers its signing key and shows its stake. A bond whose published
    /// terms are not the ones its key and detection tag were made from has no owner, and nor does
    /// one whose tag is not its owner's: a wallet finds its bonds by their tags.
    #[test]
    fn a_restored_wallet_finds_its_bonds_from_the_action_alone() {
        use rand_chacha::ChaCha20Rng;
        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        println!("a_restored_wallet_finds_its_bonds_from_the_action_alone seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let usks: Vec<UnifiedSpendingKey> = (0..4).map(|_| UnifiedSpendingKey::from_seed(&TEST_NETWORK, &rng.random::<[u8; 32]>(), zip32::AccountId::ZERO).unwrap()).collect();
        let mut wallets: Vec<(ManualWallet, PreparedKeys)> = usks.iter().map(|usk| {
            let (mut wallet, _, _, _) = note_fixture();
            wallet.accounts[0].ufvk = usk.to_unified_full_viewing_key();
            wallet.accounts[0].bond_sk = usk.bond().cloned();
            let keys = PreparedKeys::from_ufvk_all(&wallet.accounts[0].ufvk);
            (wallet, keys)
        }).collect();
        let mut owned = vec![Vec::new(); usks.len()];
        let (mut creates, mut converts, mut altered_terms, mut wrong_tags, mut paid_a_stranger_to_the_bond) = (0, 0, 0, 0, 0);
        for _ in 0..200 {
            let owner = rng.random_range(0..usks.len());
            let mut finalizer = bft::FinalizerAddress { cold_key_hash: rng.random(), intent_secret: rng.random() };
            let mut bond_salt = BondSalt(rng.random());
            let create = rng.random();
            let amount_zats = if create { 10u64.pow(rng.random_range(0..=12)) } else { rng.random_range(1..=1_000_000_000_000) };
            let bond_sk = usks[owner].bond().unwrap();
            let signing_key = bond_sk.derive_signing_key(&finalizer.cold_key_hash, amount_zats, &bond_salt);
            let unique_pubkey = signing_key.public_key();
            let mut tag = bond_sk.viewing_key().tag(&unique_pubkey, &finalizer.cold_key_hash, amount_zats, &bond_salt);
            let altered = rng.random_ratio(1, 5);
            if altered {
                let bit = 1u8 << rng.random_range(0..8);
                let byte = rng.random_range(0..32);
                if rng.random() { finalizer.cold_key_hash[byte] ^= bit; } else { bond_salt.0[byte] ^= bit; }
            }
            // The owner's key on the owner's terms, under a tag the owner's viewing key did not make.
            let wrong_tag = !altered && rng.random_ratio(1, 8);
            if wrong_tag {
                tag = bft::BondTag(rng.random());
            }
            let mut signature_body = [0u8; bft::scheme::BLINCS_BOND_SIGNATURE_BYTES];
            rng.fill(&mut signature_body[..]);
            let signature = Some(bft::BondSignature::from_blincs(&signature_body));
            let action = if create {
                StakingAction::Create { amount_zats, unique_pubkey, bond_salt, tag, target_finalizer: finalizer, signature }
            } else {
                StakingAction::ConvertFinalizerReward {
                    unique_pubkey, signature, bond_salt, tag, this_finalizer: bft::PubKeyID(finalizer.cold_key_hash), amount_zats,
                    last_conversion: TxId::from_bytes(rng.random()), finalizer_signature: bft::scheme::TaggedSignature::ed25519(rng.random()),
                }
            };

            // A stranger pays, so no wallet knows the transaction by its spend or its outgoing key.
            let payer = random_orchard_fvk(&mut rng);
            let paid = rng.random_ratio(1, 2).then(|| rng.random_range(0..usks.len()));
            let outputs: Vec<_> = paid.iter().map(|&paid| {
                let addr = wallets[paid].1.orchard_fvk.as_ref().unwrap().address_at(0u32, orchard::keys::Scope::External);
                (None, addr, rng.random_range(1..1_000_000_000u64))
            }).collect();
            let fee = ironwood_fee(1, true);
            let spent = outputs.iter().map(|(_, _, zats)| zats).sum::<u64>() + if create { amount_zats } else { 0 } + fee;
            let note = random_note(payer.address_at(0u32, orchard::keys::Scope::External), spent, &mut rng);
            let bundle = unproven_ironwood_bundle(&payer, note, &outputs, &mut rng);
            let tx = &unproven_staking_tx(&action, bundle, fee);

            let mined_h = BlockHeight(FUNDED_TIP + 1 + rng.random_range(0..50));
            let in_mempool_first = rng.random_ratio(1, 3);
            for (w, (wallet, keys)) in wallets.iter_mut().enumerate() {
                if in_mempool_first {
                    read_full_tx(wallet, 0, keys, BlockHeight::MEMPOOL, tx, &mut 0, TxStatus::OnBc).unwrap();
                }
                read_full_tx(wallet, 0, keys, mined_h, tx, &mut 0, TxStatus::OnBc).unwrap();
                let kept: Vec<&WalletTx> = wallet.txs.iter().filter(|kept| kept.txid == tx.txid()).collect();
                let bond_sk = usks[w].bond().unwrap();
                if w == owner && !altered && !wrong_tag {
                    assert_eq!(kept.len(), 1, "wallet {w} keeps its own bond once");
                    assert_eq!((kept[0].h, &kept[0].staking_action), (mined_h, &tx.staking_action()));
                    let recovered = wallet.bond_signing_key(unique_pubkey, bond_sk).unwrap();
                    assert_eq!(recovered.public_key(), unique_pubkey);
                    // A redelegation needs the target's address, which a Convert does not carry.
                    let roster = [RosterMember { pub_key: bft::PubKeyID(finalizer.cold_key_hash), finalizer_address: Some(finalizer), ..RosterMember::default() }];
                    assert_eq!(wallet.current_bond_target_address(unique_pubkey, &TEST_CHAIN_ID, &roster), Ok(finalizer));
                    assert_eq!(wallet.current_bond_target_address(unique_pubkey, &TEST_CHAIN_ID, &[]).is_ok(), create);
                    owned[w].push((unique_pubkey, amount_zats));
                } else {
                    assert_eq!(kept.len(), usize::from(paid == Some(w)), "wallet {w} keeps the transaction only if it is paid");
                    assert!(kept.iter().all(|kept| kept.staking_action.is_none()), "wallet {w} took a bond that is not its own");
                    assert!(wallet.bond_signing_key(unique_pubkey, bond_sk).is_err());
                    paid_a_stranger_to_the_bond += usize::from(paid == Some(w));
                }
            }
            creates += usize::from(create && !altered && !wrong_tag);
            converts += usize::from(!create && !altered && !wrong_tag);
            altered_terms += usize::from(altered);
            wrong_tags += usize::from(wrong_tag);
        }
        for ((wallet, _), owned) in wallets.iter().zip(&mut owned) {
            let (bonded, unbonding) = stake_positions(&wallet.txs, &TEST_CHAIN_ID);
            let mut shown: Vec<_> = bonded.iter().map(|(bond, _, zats)| (bond.pk, *zats)).collect();
            shown.sort();
            owned.sort();
            assert_eq!(&shown, owned);
            assert!(unbonding.is_empty());
        }
        let counts = format!("creates {creates}, converts {converts}, altered terms {altered_terms}, wrong tags {wrong_tags}, paid a stranger to the bond {paid_a_stranger_to_the_bond}");
        println!("{counts}");
        assert!(creates > 40 && converts > 40 && altered_terms > 10 && wrong_tags > 5 && paid_a_stranger_to_the_bond > 20, "{counts}");
    }

    /// A wallet of the account seeded with 7s reads a Create it did not pay for, whose bond key and
    /// tag `bond` makes from the terms, and keeps it as its own bond or not.
    fn reads_create_as_its_bond(bond: impl FnOnce(&bft::FinalizerAddress, u64, &BondSalt) -> (BondKey, bft::BondTag)) -> (ManualWallet, BondKey, bool) {
        use rand_chacha::ChaCha20Rng;
        let mut rng = ChaCha20Rng::seed_from_u64(478);
        let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[7; 32], zip32::AccountId::ZERO).unwrap();
        let (mut wallet, _, _, _) = note_fixture();
        wallet.accounts[0].ufvk = usk.to_unified_full_viewing_key();
        wallet.accounts[0].bond_sk = usk.bond().cloned();
        let keys = PreparedKeys::from_ufvk_all(&wallet.accounts[0].ufvk);

        let finalizer = bft::FinalizerAddress { cold_key_hash: rng.random(), intent_secret: rng.random() };
        let (amount_zats, bond_salt) = (1_000_000_000, BondSalt(rng.random()));
        let (unique_pubkey, tag) = bond(&finalizer, amount_zats, &bond_salt);
        let action = StakingAction::Create {
            amount_zats, unique_pubkey, bond_salt, tag, target_finalizer: finalizer,
            signature: Some(bft::BondSignature::from_blincs(&[0x5a; bft::scheme::BLINCS_BOND_SIGNATURE_BYTES])),
        };
        let payer = random_orchard_fvk(&mut rng);
        let fee = ironwood_fee(1, true);
        let note = random_note(payer.address_at(0u32, orchard::keys::Scope::External), amount_zats + fee, &mut rng);
        let bundle = unproven_ironwood_bundle(&payer, note, &[], &mut rng);
        let tx = unproven_staking_tx(&action, bundle, fee);
        read_full_tx(&mut wallet, 0, &keys, BlockHeight(FUNDED_TIP + 1), &tx, &mut 0, TxStatus::OnBc).unwrap();
        let kept = wallet.txs.iter().any(|kept| kept.txid == tx.txid() && kept.staking_action.is_some());
        (wallet, unique_pubkey, kept)
    }

    /// The bond of the account seeded with `seed`: the key it derives from the terms, under its tag.
    fn bond_of(seed: u8) -> impl FnOnce(&bft::FinalizerAddress, u64, &BondSalt) -> (BondKey, bft::BondTag) {
        move |finalizer, amount_zats, bond_salt| {
            let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[seed; 32], zip32::AccountId::ZERO).unwrap();
            let bond_sk = usk.bond().unwrap();
            let bond_key = bond_sk.derive_pub_key(&finalizer.cold_key_hash, amount_zats, bond_salt);
            (bond_key, bond_sk.viewing_key().tag(&bond_key, &finalizer.cold_key_hash, amount_zats, bond_salt))
        }
    }

    /// A bond under the account's own detection tag whose key the account does not derive from
    /// the terms is not taken: whoever holds the account's bond viewing key can make that tag for
    /// a key of their own, and the wallet could never sign for the bond.
    #[test]
    fn the_scan_refuses_a_bond_under_its_tag_with_a_foreign_key() {
        use rand_chacha::ChaCha20Rng;
        let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[7; 32], zip32::AccountId::ZERO).unwrap();
        let viewing_key = usk.bond().unwrap().viewing_key();
        let foreign_key = BondKey::from_blincs(ChaCha20Rng::seed_from_u64(0xf0).random());
        let (wallet, bond_key, kept) = reads_create_as_its_bond(|finalizer, amount_zats, bond_salt| {
            (foreign_key, viewing_key.tag(&foreign_key, &finalizer.cold_key_hash, amount_zats, bond_salt))
        });
        assert!(!kept, "a bond under the account's tag with a key it does not derive is not the account's");
        let (bonded, unbonding) = stake_positions(&wallet.txs, &TEST_CHAIN_ID);
        assert!(bonded.is_empty() && unbonding.is_empty());
        assert!(wallet.bond_signing_key(bond_key, usk.bond().unwrap()).is_err());
    }

    /// The account's own bond, its derived key under its tag, is taken, shown in its stake and
    /// signed for; another account's bond is not taken.
    #[test]
    fn the_scan_refuses_a_bond_under_its_tag_with_a_foreign_key_control() {
        let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[7; 32], zip32::AccountId::ZERO).unwrap();
        let (wallet, bond_key, kept) = reads_create_as_its_bond(bond_of(7));
        assert!(kept, "the account's own bond is the account's");
        let (bonded, _) = stake_positions(&wallet.txs, &TEST_CHAIN_ID);
        assert_eq!(bonded.iter().map(|(b, _, zats)| (b.pk, *zats)).collect::<Vec<_>>(), vec![(bond_key, 1_000_000_000)]);
        assert_eq!(wallet.bond_signing_key(bond_key, usk.bond().unwrap()).unwrap().public_key(), bond_key);

        let (wallet, _, kept) = reads_create_as_its_bond(bond_of(8));
        assert!(!kept, "another account's bond is not the account's");
        assert!(stake_positions(&wallet.txs, &TEST_CHAIN_ID).0.is_empty());
    }

    #[test]
    fn seed_phrase_keys_follow_zip32_on_the_full_bip39_seed() {
        // Expected address is BIP 44 m/44'/1'/0'/0/0 of the full 64-byte seed, computed outside this crate.
        let (_seed, usk) = stuff_from_seed_phrase(TEST_NETWORK,
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about");
        let t_addr = p2pkh_from_ufvk(&usk.to_unified_full_viewing_key(), 0).unwrap();
        assert_eq!(t_addr.encode(&TEST_NETWORK), "tmF1xjfhsSzhy55dmhorzTnKjtHhZmPKzts");
    }

    /// A cache holding blocks 0 to 2, and the four blocks after them, one transaction in each.
    fn downloaded_range() -> (PoWCache, Vec<CompactBlock>) {
        let hash = |h: u64| [h as u8 + 1; 32];
        let mut cache = PoWCache::new(0, hash(0));
        for h in 1..=2 {
            cache.push_new_tip(h, hash(h));
        }
        let blocks = (3..=6).map(|height| CompactBlock {
            height,
            hash: hash(height).to_vec(),
            prev_hash: hash(height - 1).to_vec(),
            vtx: vec![CompactTx { txid: vec![height as u8; 32], ..CompactTx::default() }],
            ..CompactBlock::default()
        }).collect();
        (cache, blocks)
    }

    /// A light-client server is somebody else's: a block with malformed fields, or one that does not
    /// follow the block before it, ends the range there and never panics.
    #[test]
    fn a_malformed_compact_block_ends_the_range_before_it() {
        let faults: [(&str, fn(&mut CompactBlock)); 9] = [
            ("short block hash", |b| b.hash.truncate(31)),
            ("no parent hash", |b| b.prev_hash.clear()),
            ("long parent hash", |b| b.prev_hash.push(0)),
            ("short txid", |b| b.vtx[0].txid.truncate(31)),
            ("no txid", |b| b.vtx[0].txid.clear()),
            ("height skips one", |b| b.height += 1),
            ("height past 32 bits", |b| b.height = u64::MAX),
            ("height repeats", |b| { b.height -= 1; b.prev_hash = vec![b.height as u8; 32]; }),
            ("height zero", |b| b.height = 0),
        ];
        for (fault, apply) in faults {
            for at in 0..4 {
                if at == 0 && fault == "height repeats" { continue; } // the first block may replace one
                let (mut cache, mut blocks) = downloaded_range();
                apply(&mut blocks[at]);
                let kept = blocks[..at].to_vec();
                cache_valid_blocks(&mut cache, &mut blocks);
                assert_eq!(blocks, kept, "{fault} at {at}");
                assert_eq!(cache.next_tip_h, 3 + at as u64, "{fault} at {at}");
            }
        }
    }

    #[test]
    fn a_malformed_compact_block_ends_the_range_before_it_control() {
        let (mut cache, mut blocks) = downloaded_range();
        let all = blocks.clone();
        cache_valid_blocks(&mut cache, &mut blocks);
        assert_eq!(blocks, all);
        assert_eq!((cache.next_tip_h, cache.tip_hash()), (7, [7; 32]));

        // A range that starts below the tip replaces what it overlaps.
        let mut other = all[1..3].to_vec();
        other[0].hash = vec![0x44; 32];
        other[1].prev_hash = vec![0x44; 32];
        let kept = other.clone();
        cache_valid_blocks(&mut cache, &mut other);
        assert_eq!(other, kept);
        assert_eq!((cache.next_tip_h, cache.hash_at_h(4)), (6, Some([0x44; 32])));

        // A reorg between two of its blocks ends it there.
        let (mut cache, mut blocks) = downloaded_range();
        blocks[2].prev_hash = vec![0x55; 32];
        cache_valid_blocks(&mut cache, &mut blocks);
        assert_eq!(blocks, all[..2]);
    }

    /// Gives a block at each of these heights in turn, one for every message.
    struct HeightDecoder(std::vec::IntoIter<u64>);

    impl tonic::codec::Decoder for HeightDecoder {
        type Item = CompactBlock;
        type Error = tonic::Status;

        fn decode(&mut self, _: &mut tonic::codec::DecodeBuf<'_>) -> Result<Option<CompactBlock>, tonic::Status> {
            Ok(self.0.next().map(|height| CompactBlock { height, ..CompactBlock::default() }))
        }
    }

    /// The heights the wallet keeps of a stream of blocks at `heights`, when it asked for `req_rng`.
    async fn heights_read(heights: Vec<u64>, req_rng: (u64, u64)) -> Vec<u64> {
        let empty_messages = tonic::codegen::Bytes::from(vec![0; 5 * heights.len()]); // five bytes of framing each
        let mut stream = tonic::Streaming::new_response(HeightDecoder(heights.into_iter()),
            http_body_util::Full::new(empty_messages), tonic::codegen::http::StatusCode::OK, None, None);
        read_block_range(&mut stream, req_rng).await.iter().map(|block| block.height).collect()
    }

    /// A light-client server decides what it sends: a genesis hash of another length is asked for
    /// again, no more blocks are read than were asked for, and a chain that joins the wallet's at no
    /// height ends the search for where it left.
    #[tokio::test]
    async fn an_answer_past_the_question_is_not_followed() {
        for length in [0, 31, 33] {
            assert_eq!(block_hash(&CompactBlock { hash: vec![7; length], ..CompactBlock::default() }), None);
        }
        assert_eq!(heights_read((11..5000).collect(), (11, 20)).await, Vec::from_iter(11..=20));
        assert_eq!(heights_read(vec![12; 5000], (11, 20)).await, [12; 10]);
        assert_eq!(heights_read(vec![11, 12, u64::MAX, 13], (11, 20)).await, [11, 12]);
        assert_eq!(rewound_start_h(0, 100), None);
    }

    #[tokio::test]
    async fn an_answer_past_the_question_is_not_followed_control() {
        assert_eq!(block_hash(&CompactBlock { hash: vec![7; 32], ..CompactBlock::default() }), Some([7; 32]));
        assert_eq!(heights_read((11..=20).collect(), (11, 20)).await, Vec::from_iter(11..=20));
        assert_eq!(heights_read(vec![11, 12, 13], (11, 20)).await, [11, 12, 13]);
        assert!(heights_read(vec![], (11, 20)).await.is_empty());
        // A reorg is looked for further and further back, down to genesis.
        assert_eq!([250, 100, 40].map(|h| rewound_start_h(h, 100)), [Some(150), Some(0), Some(0)]);
    }

    fn delivered_at(heights: &[u64]) -> Vec<RawTransaction> {
        heights.iter().map(|&height| RawTransaction { data: Vec::new(), height }).collect()
    }

    /// A transparent scan that fails after a transaction with a height no chain has, or with the side
    /// chain marker, goes on from the last transaction in the range.
    #[test]
    fn a_failed_scan_ignores_heights_outside_the_range() {
        for outside in [101, u64::from(u32::MAX), u64::from(u32::MAX) + 2, u64::MAX - 1, u64::MAX] {
            assert_eq!(failed_scan_h(&delivered_at(&[40, 50, outside]), 100), 51);
            assert_eq!(failed_scan_h(&delivered_at(&[outside]), 100), 0);
        }
    }

    #[test]
    fn a_failed_scan_ignores_heights_outside_the_range_control() {
        assert_eq!(failed_scan_h(&[], 100), 0);
        assert_eq!(failed_scan_h(&delivered_at(&[40, 50]), 100), 51);
        assert_eq!(failed_scan_h(&delivered_at(&[100]), 100), 101);
    }
}
