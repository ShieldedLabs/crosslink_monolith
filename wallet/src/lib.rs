//! Internal wallet
#![allow(warnings)]

const AUTO_SPEND:     bool = false; // automatically make spends without requiring GUI interaction
const DUMP_ACTIONS:   bool = false;
const DUMP_CACHE_TIP: bool = false;
const DUMP_FAUCET:    bool = false;
const DUMP_NOTES:     bool = false;
const DUMP_ODD_FEE:   bool = false;
const DUMP_ROSTER:    bool = false;
const DUMP_SYNC:      bool = false;
const DUMP_TREES:     bool = false;
const DUMP_TX_BUILD:  bool = false;
const DUMP_TX_RECV:   bool = false;
const DUMP_TX_SEND:   bool = false;
const AUDIT_TXS:      bool = false;

// const PUSH_GUI_NOTES: bool = true;

const TEST_P2SH:      bool = true;

use zcash_client_backend::data_api::WalletCommitmentTrees;
// Ironwood notes use their own note-encryption domain: the plaintext lead byte is 0x03
// (NoteVersion::V3), and `OrchardDomain` accepts only 0x02, so decrypting an Ironwood
// note with the Orchard domain silently yields nothing. Crosslink is Ironwood-native,
// so every trial decryption here uses `IronwoodDomain`.
use orchard::note_encryption::{ CompactAction as OrchardCompactAction, IronwoodDomain };
use rand_chacha::rand_core::SeedableRng;
use rand_core::OsRng;
use rand::{Rng, thread_rng};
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
use zcash_client_backend::proto::service::{GetSubtreeRootsArg, RawTransaction, FaucetRequest, TreeState, TxFilter};
use zcash_client_backend::wallet::WalletTransparentOutput;
use zcash_client_sqlite::error::SqliteClientError;
use zcash_client_sqlite::util::SystemClock;
use zcash_client_sqlite::{AccountUuid, WalletDb};
use zcash_note_encryption::{try_compact_note_decryption, try_note_decryption, try_output_recovery_with_ovk, ShieldedOutput};
pub use zcash_primitives::bft;
pub use zcash_primitives::block::{BlockHash, BlockHeader};
pub use bft::{FinalizerRecencyStatus, TFLRecencyStatus, PubKeyID, ScanBond};
use bft::{BondKey, BondSalt, PubKeyIDExt, WalletSendReply, WalletStakingActionReply};
use zcash_primitives::transaction::builder::{self, BuildConfig, Builder as TxBuilder, BuildResult as TxBuildResult};
use zcash_transparent::bundle::TxOut;
use zcash_primitives::transaction::fees::{
    self,
    FeeRule,
    zip317,
};
use zcash_primitives::transaction::fees::transparent::InputSize;
use zcash_primitives::transaction::sighash::{signature_hash, SignableInput};
use zcash_primitives::transaction::txid::TxIdDigester;
use zcash_primitives::transaction::{Authorized, Transaction, TransactionData, TxVersion, Unauthorized};
pub use zcash_primitives::transaction::{RosterMember, StakingAction, StakingActionKind, StakingActionRequest, StakeTxId, TxId};
pub use zcash_primitives::transaction::{STAKING_DAY_WINDOW, STAKING_PERIOD};
use zcash_proofs::prover::LocalTxProver;
use zcash_protocol::consensus::{BlockHeight as LRZBlockHeight, BranchId, MAX_BLOCK_REORG_HEIGHT};
use zcash_protocol::memo::MemoBytes;
use zcash_protocol::value::{ZatBalance, Zatoshis};
use zcash_protocol::{PoolType, ShieldedProtocol};
use zcash_primitives::transaction::builder::BundlePadding;
use zcash_primitives::transaction::magic_memo::{self, MagicMemo, MagicMemoContent, MagicMemoField, MagicMemoKind, MagicMemoPlan, MagicMemoRecipients, MAGIC_MEMO_ACTION_BYTES, MAGIC_MEMO_CIPHERTEXT_BYTES};
use zcash_primitives::transaction::builder::MAGIC_MEMO_PLACEMENT_TRIES;
use zcash_primitives::ed25519_zebra::SigningKey;
use zcash_keys::keys::BondSpendingKey;
use zcash_transparent::{
    address::TransparentAddress,
    builder::{SpendInfo, TransparentInputInfo, TransparentSigningSet},
    bundle::OutPoint,
    keys::{IncomingViewingKey, TransparentKeyScope, NonHardenedChildIndex},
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

use zcash_protocol::consensus::{NetworkType, Parameters, MAIN_NETWORK, TEST_NETWORK};

#[derive(Clone)]
pub struct FaucetRequestClosure(pub Arc<dyn Fn(String) -> Result<u64, String> + Sync + Send + 'static>);
pub static FAUCET_REQUEST: Mutex<Option<FaucetRequestClosure>> = Mutex::new(None);
pub static USER_UFVK_STRING: Mutex<Option<String>> = Mutex::new(None);
pub static GUI_ENABLE_MINE: Mutex<bool> = Mutex::new(true);

pub static STAKING_STAGE: Mutex<Option<(StakingActionRequest, tokio::sync::oneshot::Sender<Result<WalletStakingActionReply, String>>)>> = Mutex::new(None);

/// Staged basic send requested over RPC: (value in zatoshis, unified address string, result channel).
pub static BASIC_SEND_STAGE: Mutex<Option<(u64, String, tokio::sync::oneshot::Sender<Result<WalletSendReply, String>>)>> = Mutex::new(None);

/// Explicit, user-approved RPC consolidation. Returns the submitted transaction id.
pub static MERGE_NOTES_STAGE: Mutex<Option<tokio::sync::oneshot::Sender<Result<String, String>>>> = Mutex::new(None);
pub fn take_staged_merge_notes() -> Option<tokio::sync::oneshot::Sender<Result<String, String>>> {
    MERGE_NOTES_STAGE.lock().unwrap().take().filter(|sender| !sender.is_closed())
}

fn take_ready_staged_merge_notes(merge_in_progress: bool, awaiting_confirmations: bool, shield_in_progress: bool) -> Option<tokio::sync::oneshot::Sender<Result<String, String>>> {
    let sender = take_staged_merge_notes()?;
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

/// Experimental: a magic memo requested over RPC: (text, unified address to encrypt it to or `None` for plaintext,
/// reply).
pub static MAGIC_MEMO_RPC_STAGE: Mutex<Option<(String, Option<String>, tokio::sync::oneshot::Sender<Result<WalletSendReply, String>>)>> = Mutex::new(None);

/// Experimental: a magic memo for the user wallet to publish (see `zcash_primitives::transaction::magic_memo`).
#[derive(Clone, Debug, PartialEq)]
pub struct StagedMagicMemo {
    pub content: MagicMemoContent,
    /// Encrypt to this address, which then holds the memo's zero-value outputs; publish in plaintext if `None`.
    pub to: Option<orchard::Address>,
}

/// Experimental: a magic memo found while scanning compact blocks, reassembled from all of its tx's chunk actions.
#[derive(Clone, Debug)]
pub struct SeenMagicMemo {
    pub h: BlockHeight,
    pub txid: TxId,
    pub content: MagicMemoContent,
    /// The wallet whose incoming viewing key decrypted it, or `None` for a public memo.
    pub decrypted_by: Option<&'static str>,
    pub plan: MagicMemoPlan,
    /// Where the memo's actions start among the tx's Ironwood actions, and how many the tx has.
    pub first_action_i: usize,
    pub tx_actions_n: usize,
    /// Whether `decrypted_by` recovered it as its sender, with its outgoing viewing key.
    pub sent: bool,
}

/// How a memo typed into the GUI is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoKind {
    /// A standard memo in the recipient's note: at most 512 bytes, read from the full transaction.
    #[default]
    Normal,
    /// A magic memo anyone can read from compact blocks.
    MagicPublic,
    /// A magic memo only the recipient (and the sender) can read, from compact blocks.
    MagicEncrypted,
}

/// Whether a magic memo's transaction is padded with filler actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoPadding {
    #[default]
    None,
    /// Up to the next power of two actions, so the action count says less about the memo's size.
    PowerOfTwo,
}

/// The bytes one Ironwood action adds to a transaction: its 820 bytes of fields (`cv_net`, `nf`, `rk`, `cmx`, `epk`,
/// the 580-byte note ciphertext and the 80-byte out ciphertext), its 2,272 bytes of the bundle's proof, and its
/// 64-byte spend signature.
pub const IRONWOOD_ACTION_BYTES: usize = ACTION_IDS_BYTES + EPK_BYTES + NOTE_CIPHERTEXT_BYTES + OUT_CIPHERTEXT_BYTES + PROOF_SHARE_BYTES;
/// An action's `cv_net`, `nf`, `rk` and `cmx`, which its proof binds, so no memo can use them.
const ACTION_IDS_BYTES: usize = 4 * 32;
/// Of those, what compact blocks carry: `nf` and `cmx`.
const COMPACT_IDS_BYTES: usize = 2 * 32;
/// The length of an `epk`.
const EPK_BYTES: usize = MAGIC_MEMO_ACTION_BYTES - MAGIC_MEMO_CIPHERTEXT_BYTES;
/// A note's ciphertext: its 564-byte plaintext and a 16-byte tag.
const NOTE_CIPHERTEXT_BYTES: usize = NOTE_COMPACT_BYTES + NORMAL_MEMO_BYTES + NOTE_TAG_BYTES;
/// The bytes of a note ciphertext that compact blocks carry: version, diversifier, value and rseed.
const NOTE_COMPACT_BYTES: usize = MAGIC_MEMO_CIPHERTEXT_BYTES;
/// The largest normal memo.
pub const NORMAL_MEMO_BYTES: usize = 512;
/// The AEAD tag that closes a note ciphertext.
const NOTE_TAG_BYTES: usize = 16;
/// The ciphertext that lets the sender's outgoing viewing key recover a note.
const OUT_CIPHERTEXT_BYTES: usize = 80;
/// An action's share of the bundle's proof (2,720 bytes plus 2,272 per action) and its spend signature.
const PROOF_SHARE_BYTES: usize = 2_272 + 64;
/// What compact blocks carry of each action: `nf`, `cmx`, `epk` and the start of the note ciphertext.
pub const COMPACT_ACTION_BYTES: usize = COMPACT_IDS_BYTES + EPK_BYTES + NOTE_COMPACT_BYTES;
/// Of a magic memo action's compact bytes, those it sets: the start of the note ciphertext, then `epk`.
const MAGIC_ACTION_BYTES: usize = MAGIC_MEMO_ACTION_BYTES;
/// A transaction's bytes besides its Ironwood actions, when it has no transparent part: its header (about 50
/// bytes) and the bundle's own fields (flags, value balance, anchor, the proof's fixed 2,720 bytes and the binding
/// signature, about 2,830). A 4-action memo transaction on regtest measured 15,478 bytes: 2,854 besides its actions.
pub const IRONWOOD_TX_FIXED_BYTES: usize = 3_000;
/// The largest transaction the wallet builds: a block's 100,000 bytes (`MAX_BLOCK_BYTES`) less 10,000 for its
/// header, finality pointer and coinbase.
pub const TX_BYTES_BUDGET: usize = 90_000;
/// The most Ironwood actions a transaction may have and stay within `TX_BYTES_BUDGET`.
pub const MAX_TX_ACTIONS: usize = (TX_BYTES_BUDGET - IRONWOOD_TX_FIXED_BYTES) / IRONWOOD_ACTION_BYTES;
const _: () = assert!(MAX_IRONWOOD_SPENDS <= MAX_TX_ACTIONS);

/// What a run of an action's bytes holds, as the memo diagram shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRole {
    /// The memo's length (a magic memo's first action).
    Header,
    /// "MEMO", which opens a public magic memo.
    Marker,
    /// The random salt of an encrypted magic memo.
    Salt,
    /// Memo text.
    MemoText,
    /// Room for memo text that the memo leaves empty.
    Unused,
    /// An `epk` that is a genuine key agreement.
    KeyAgreement,
    /// The last byte of a magic memo action's `epk`, chosen to make it a valid point.
    Tweak,
    /// Random bytes that pad the action count.
    Filler,
    /// The start of a note: version, diversifier, value and rseed.
    Note,
    /// The tag that closes a note's ciphertext.
    Tag,
    /// The rest of a note's ciphertext that no one can read: a magic memo or filler action's zero-value note.
    Spare,
    /// `cv_net`, `nf`, `rk` and `cmx` (in compact blocks, `nf` and `cmx` only).
    Ids,
    /// The sender's out ciphertext.
    OutCiphertext,
    /// The action's share of the proof, and its spend signature.
    Proof,
}

/// A run of an action's bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRun {
    pub role: ByteRole,
    pub len: usize,
    /// Whether the bytes look random to everyone but the memo's recipient (and its sender).
    pub encrypted: bool,
}

/// What one action of a memo's transaction is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionRole {
    /// Pays the recipient; carries a normal memo.
    Payment,
    /// Returns the change to the sender.
    Change,
    /// The memo's nth action.
    Memo(usize),
    /// Pads the action count.
    Filler,
    /// A spend with no output beside it.
    SpendOnly,
    /// An action the memo's reader knows nothing about.
    Other,
}

/// How a memo sits in its transaction, or would: each action and the bytes it holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TxLayout {
    pub kind: MemoKind,
    /// The memo's bytes as stored: its text, with a lead byte for content that is not text.
    pub memo_len: usize,
    /// Every action of the transaction, in order. A planned transaction lists them in this order, and the builder
    /// shuffles them, keeping a magic memo's together.
    pub actions: Vec<ActionRole>,
    /// Whether this is a transaction still to be built.
    pub planned: bool,
    /// Whether `actions` is the whole transaction. A normal memo read from the history is shown in its one action.
    pub whole_tx: bool,
    /// The fee a planned transaction pays.
    pub fee_zats: Option<u64>,
    /// Why the wallet cannot fund a planned transaction now. Its layout assumes one spend.
    pub unfunded: Option<String>,
    /// Why the builder could not keep a planned magic memo's actions together.
    pub unplaceable: Option<String>,
    /// A magic memo's actions' bytes, as the encoder lays them out: the compact ciphertext, then `epk`.
    magic_fields: Vec<Vec<(MagicMemoField, usize)>>,
}

impl TxLayout {
    /// The layout of a memo of `kind` carrying `text`, alone: its actions only, or the payment that carries a
    /// normal memo.
    fn of_memo(text: &str, kind: MemoKind) -> Result<TxLayout, String> {
        let magic_kind = match kind {
            MemoKind::Normal => {
                if text.len() > NORMAL_MEMO_BYTES {
                    return Err(format!("{} bytes; a normal memo holds at most {NORMAL_MEMO_BYTES}.", text.len()));
                }
                return Ok(TxLayout { kind, memo_len: text.len(), actions: vec![ActionRole::Payment], ..TxLayout::default() });
            }
            MemoKind::MagicPublic => MagicMemoKind::Public,
            MemoKind::MagicEncrypted => MagicMemoKind::Encrypted,
        };
        let plan = MagicMemoPlan::new(&MagicMemoContent::Text(text.to_owned()), magic_kind)
            .ok_or_else(|| format!("{} bytes do not fit in a magic memo.", text.len()))?;
        Ok(TxLayout::of_plan(&plan))
    }

    fn of_plan(plan: &MagicMemoPlan) -> TxLayout {
        let kind = if plan.kind() == MagicMemoKind::Encrypted { MemoKind::MagicEncrypted } else { MemoKind::MagicPublic };
        TxLayout { kind, memo_len: plan.stored_len(), actions: (0..plan.actions_n()).map(ActionRole::Memo).collect(), magic_fields: plan.layout(), ..TxLayout::default() }
    }

    /// The layout of a magic memo read from a transaction of `tx_actions_n` actions, from its `first_action_i`.
    fn of_read(plan: &MagicMemoPlan, first_action_i: usize, tx_actions_n: usize) -> TxLayout {
        TxLayout::of_plan(plan).placed(first_action_i, tx_actions_n)
    }

    /// The layout of a magic memo carrying `text` in a transaction of `tx_actions_n` actions, from its
    /// `first_action_i`, as the scanner reports one (for showing a memo without a chain).
    pub fn of_magic_text(text: &str, encrypted: bool, first_action_i: usize, tx_actions_n: usize) -> Result<TxLayout, String> {
        let kind = if encrypted { MemoKind::MagicEncrypted } else { MemoKind::MagicPublic };
        Ok(TxLayout::of_memo(text, kind)?.placed(first_action_i, tx_actions_n))
    }

    fn placed(self, first_action_i: usize, tx_actions_n: usize) -> TxLayout {
        let mut layout = self;
        let memo_n = layout.actions.len();
        layout.actions = (0..tx_actions_n.max(first_action_i + memo_n))
            .map(|i| if (first_action_i..first_action_i + memo_n).contains(&i) { ActionRole::Memo(i - first_action_i) } else { ActionRole::Other })
            .collect();
        layout.whole_tx = true;
        layout
    }

    /// How a normal memo read from the history sits in the one action that carries it.
    pub fn of_normal_memo(text: &str) -> TxLayout {
        TxLayout { kind: MemoKind::Normal, memo_len: text.len().min(NORMAL_MEMO_BYTES), actions: vec![ActionRole::Payment], ..TxLayout::default() }
    }

    /// The memo's own actions.
    pub fn memo_actions_n(&self) -> usize { self.actions.iter().filter(|role| matches!(role, ActionRole::Memo(_))).count() }

    /// The transaction's size: an estimate for one with no transparent part.
    pub fn tx_bytes(&self) -> usize { IRONWOOD_TX_FIXED_BYTES + self.actions.len() * IRONWOOD_ACTION_BYTES }

    /// What compact blocks carry of the transaction's actions.
    pub fn compact_bytes(&self) -> usize { self.actions.len() * COMPACT_ACTION_BYTES }

    /// Whether the transaction fits in a block, with room for the block's own parts.
    pub fn fits_block(&self) -> bool { self.actions.len() <= MAX_TX_ACTIONS }

    /// The bytes of action `i` in the order the transaction holds them, or in the order compact blocks hold them if
    /// `compact`, each with what it holds.
    pub fn runs(&self, i: usize, compact: bool) -> Vec<ByteRun> {
        let run = |role, len, encrypted| ByteRun { role, len, encrypted };
        let encrypted_memo = self.kind != MemoKind::MagicPublic;
        let mut runs = vec![run(ByteRole::Ids, if compact { COMPACT_IDS_BYTES } else { ACTION_IDS_BYTES }, false)];
        // An action holds `epk`, then the note ciphertext. A magic memo's action data is the ciphertext's compact
        // part, then `epk`; so its runs are split where `epk` begins, and the halves swapped.
        let magic = |data: Vec<ByteRun>| {
            let mut ciphertext = Vec::new();
            let mut epk = Vec::new();
            let mut at = 0;
            for r in data {
                let into_ciphertext = NOTE_COMPACT_BYTES.saturating_sub(at).min(r.len);
                if into_ciphertext > 0 { ciphertext.push(ByteRun { len: into_ciphertext, ..r }); }
                if r.len > into_ciphertext { epk.push(ByteRun { len: r.len - into_ciphertext, ..r }); }
                at += r.len;
            }
            epk.extend(ciphertext);
            epk
        };
        let (data, rest_role) = match self.actions[i] {
            ActionRole::Memo(k) => {
                let fields = &self.magic_fields[k];
                let data = fields.iter().map(|&(field, len)| {
                    let role = match field {
                        MagicMemoField::Header => ByteRole::Header,
                        MagicMemoField::Marker => ByteRole::Marker,
                        MagicMemoField::Salt => ByteRole::Salt,
                        MagicMemoField::Payload => ByteRole::MemoText,
                        MagicMemoField::Padding => ByteRole::Unused,
                        MagicMemoField::KeyAgreement => ByteRole::KeyAgreement,
                        MagicMemoField::Tweak => ByteRole::Tweak,
                    };
                    run(role, len, encrypted_memo && role != ByteRole::KeyAgreement)
                }).collect();
                (magic(data), ByteRole::Spare)
            }
            ActionRole::Filler => (magic(vec![run(ByteRole::Filler, MAGIC_ACTION_BYTES, true)]), ByteRole::Spare),
            // The sender's own payment and change hold an empty memo field. Whatever another action's note holds,
            // the memo's reader cannot read it, nor a spend's dummy output.
            ActionRole::Payment | ActionRole::Change => {
                (vec![run(ByteRole::KeyAgreement, EPK_BYTES, false), run(ByteRole::Note, NOTE_COMPACT_BYTES, true)], ByteRole::Unused)
            }
            ActionRole::SpendOnly | ActionRole::Other => {
                (vec![run(ByteRole::KeyAgreement, EPK_BYTES, false), run(ByteRole::Note, NOTE_COMPACT_BYTES, true)], ByteRole::Spare)
            }
        };
        runs.extend(data);
        if compact { return runs; }
        let memo_n = if self.actions[i] == ActionRole::Payment && self.kind == MemoKind::Normal { self.memo_len } else { 0 };
        if memo_n > 0 { runs.push(run(ByteRole::MemoText, memo_n, true)); }
        match rest_role {
            ByteRole::Spare => runs.push(run(ByteRole::Spare, NORMAL_MEMO_BYTES + NOTE_TAG_BYTES, true)),
            _ => {
                runs.push(run(ByteRole::Unused, NORMAL_MEMO_BYTES - memo_n, true));
                runs.push(run(ByteRole::Tag, NOTE_TAG_BYTES, true));
            }
        }
        runs.push(run(ByteRole::OutCiphertext, OUT_CIPHERTEXT_BYTES, true));
        runs.push(run(ByteRole::Proof, PROOF_SHARE_BYTES, false));
        runs
    }
}

/// How a send carrying `text` as a memo of `kind`, paying `amount` to a recipient if it is not 0, would be built
/// from notes of `values` (in `ironwood_values`' order): its actions in a fixed order, its fee, and the filler that
/// `padding` adds. The builder picks the same notes (`pick_spends`), so this is what it builds, shuffled.
pub fn plan_memo_send(values: &[u64], text: &str, kind: MemoKind, padding: MemoPadding, amount: u64) -> Result<TxLayout, String> {
    let mut layout = TxLayout::of_memo(text, kind)?;
    let memo_n = layout.actions.len();
    let payment_n = usize::from(amount > 0 && kind != MemoKind::Normal);
    // The change output is counted as the builder counts it before adding it (`PendingChange`).
    let mut filler_n = 0;
    let mut rounds = 0;
    let (spends_n, fee) = loop {
        rounds += 1;
        let outputs_n = memo_n + payment_n + filler_n + 1;
        let fee = |counts: &[usize]| zip317_fee(std::iter::empty(), &[], counts[0], outputs_n, false).ok().map(|fee| fee.into_u64());
        let (picked, paid) = pick_spends(&[(values, MAX_IRONWOOD_SPENDS)], 0, amount, fee).ok_or("Could not calculate the fee.")?;
        if !paid && layout.unfunded.is_none() {
            layout.unfunded = Some(ironwood_funding(values, amount.max(1), false).err().map(|why| why.to_string())
                .unwrap_or_else(|| "Not enough spendable funds for this memo's fee.".to_string()));
        }
        let spends_n = if paid { picked[0].len() } else { 1 };
        let want = match padding {
            MemoPadding::None => 0,
            // Filler outputs bring the action count, the larger of spends and outputs, to a power of two.
            MemoPadding::PowerOfTwo => (spends_n.max(outputs_n - filler_n).next_power_of_two()).saturating_sub(outputs_n - filler_n),
        };
        // More filler costs more fee, which can take more spends, which can call for more filler; it settles in a
        // round or two. Filler only grows: filler the notes cannot pay for counts its spends as one, and would call for
        // less, so it is kept and reported unfunded rather than chased back and forth.
        if kind == MemoKind::Normal || want <= filler_n || rounds == 8 {
            break (spends_n, fee(&[spends_n]).ok_or("Could not calculate the fee.")?);
        }
        filler_n = want;
    };
    let mut actions = Vec::new();
    if payment_n > 0 || kind == MemoKind::Normal { actions.push(ActionRole::Payment); }
    actions.push(ActionRole::Change);
    if kind != MemoKind::Normal { actions.extend(layout.actions.iter().copied()); }
    actions.extend(std::iter::repeat(ActionRole::Filler).take(filler_n));
    let outputs_n = actions.len();
    actions.extend(std::iter::repeat(ActionRole::SpendOnly).take(spends_n.saturating_sub(outputs_n)));
    // An Ironwood bundle has at least two actions.
    actions.extend(std::iter::repeat(ActionRole::SpendOnly).take(2usize.saturating_sub(actions.len())));
    debug_assert!(memo_n <= actions.len());
    // The builder shuffles the bundle until the memo's run (its actions and filler) lands together, at most
    // MAGIC_MEMO_PLACEMENT_TRIES times. With `a` actions a run of `n` lands together with probability
    // (a - n + 1) / C(a, n) per shuffle: likely unless many spends make many more actions than the run.
    if kind != MemoKind::Normal {
        let (a, n) = (actions.len(), memo_n + filler_n);
        let per_try = (a - n + 1) as f64 / (0..n).map(|k| (a - k) as f64 / (n - k) as f64).product::<f64>();
        let placed = 1.0 - (1.0 - per_try).powi(MAGIC_MEMO_PLACEMENT_TRIES as i32);
        if placed < 0.99 {
            layout.unplaceable = Some(format!("This would spend {spends_n} notes, too many for the memo's {n} actions to stay together: merge notes first, or send less."));
        }
    }
    layout.actions = actions;
    layout.planned = true;
    layout.whole_tx = true;
    layout.fee_zats = layout.unfunded.is_none().then_some(fee);
    Ok(layout)
}

/// Why a planned memo transaction cannot be built, if it is too big for a block.
fn too_big_for_block(layout: &TxLayout) -> Option<String> {
    (!layout.fits_block()).then(|| format!(
        "This needs {} actions, about {} KB; a transaction must fit in a 100 KB block, so it can have at most {MAX_TX_ACTIONS}.",
        layout.actions.len(), layout.tx_bytes().div_ceil(1000)))
}

/// A magic memo the wallets have seen, for display.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenMemoView {
    pub h: u32,
    pub txid: TxId,
    /// The memo's text, or a description of non-text content.
    pub text: String,
    /// "public", or which wallet decrypted it.
    pub how: String,
    /// The wallet that decrypted it ("user" or "miner"), or `None` for a public memo.
    pub wallet: Option<&'static str>,
    /// Whether `wallet` sent it rather than received it.
    pub sent: bool,
    pub layout: TxLayout,
}

/// Whether the wallets try to decrypt the encrypted magic memos they scan. Public ones are always read.
pub static MAGIC_MEMO_DECRYPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn seen_memo_views() -> Vec<SeenMemoView> {
    MAGIC_MEMOS_SEEN.lock().unwrap().iter().map(|m| SeenMemoView {
        h: m.h.0,
        txid: m.txid,
        text: match &m.content {
            MagicMemoContent::Text(text) => text.clone(),
            other => format!("{} bytes, not text: {other:?}", other.to_bytes().len()),
        },
        how: match (m.decrypted_by, m.sent) {
            (None, _) => "public".to_owned(),
            (Some(name), true) => format!("sent by {name} wallet"),
            (Some(name), false) => format!("decrypted by {name} wallet"),
        },
        wallet: m.decrypted_by,
        sent: m.sent,
        layout: TxLayout::of_read(&m.plan, m.first_action_i, m.tx_actions_n),
    }).collect()
}

/// Puts each magic memo `wallet_name` can read into its history: as the memo of its tx's row when that row has
/// none, or, for one it received with no payment (so no row), as a row of its own.
fn attach_magic_memos(txs: &mut Vec<WalletTx>, wallet_name: &'static str) {
    for m in MAGIC_MEMOS_SEEN.lock().unwrap().iter() {
        let readable = m.decrypted_by.map_or(true, |name| name == wallet_name);
        if !readable { continue; }
        let mut memo = EMPTY_MEMO_BYTES;
        let text = match &m.content { MagicMemoContent::Text(text) => text.clone(), other => format!("{other:?}") };
        let mut end = text.len().min(memo.len());
        while !text.is_char_boundary(end) { end -= 1; }
        memo[..end].copy_from_slice(&text.as_bytes()[..end]);
        if let Some(tx) = txs.iter_mut().find(|tx| tx.txid == m.txid) {
            if memo_is_empty(&tx.memo) {
                tx.memo = memo;
                tx.memo_count += 1;
                tx.magic_memo = true;
            }
        } else if m.decrypted_by == Some(wallet_name) && !m.sent {
            let row = WalletTx { txid: m.txid, h: m.h, part_flags: TxParts::FULL_TX, status: TxStatus::OnBc, memo_count: 1, memo, magic_memo: true, ..WalletTx::EMPTY };
            let at = txs.partition_point(|tx| tx.h <= m.h);
            txs.insert(at, row);
        }
    }
}

/// Experimental: every magic memo seen while scanning, in scan order, without repeats from rescans or from
/// scanning with several wallets.
pub static MAGIC_MEMOS_SEEN: Mutex<Vec<SeenMagicMemo>> = Mutex::new(Vec::new());

/// Takes the staged RPC staking request for the wallet to build, unless its caller has gone (an RPC
/// client that timed out): nobody would be told about it, and the caller may well have sent it again.
pub fn take_staged_staking_action() -> Option<(StakingActionRequest, tokio::sync::oneshot::Sender<Result<WalletStakingActionReply, String>>)> {
    STAKING_STAGE.lock().unwrap().take().filter(|(_, sender)| !sender.is_closed())
}

/// Takes the staged RPC send for the wallet to build, unless its caller has gone, as with staking.
pub fn take_staged_basic_send() -> Option<(u64, String, tokio::sync::oneshot::Sender<Result<WalletSendReply, String>>)> {
    BASIC_SEND_STAGE.lock().unwrap().take().filter(|(_, _, sender)| !sender.is_closed())
}

/// Takes the staged RPC magic memo for the wallet to build, unless its caller has gone, as with a basic send.
pub fn take_staged_magic_memo() -> Option<(String, Option<String>, tokio::sync::oneshot::Sender<Result<WalletSendReply, String>>)> {
    MAGIC_MEMO_RPC_STAGE.lock().unwrap().take().filter(|(_, _, sender)| !sender.is_closed())
}

pub static STAKING_POSITIONS: Mutex<zcash_primitives::bft::WalletStakingPositions> = Mutex::new((BTreeMap::new(), Vec::new()));
/// Read by the `wallet_spendable_funds` RPC; kept fresh by `wallet_main` beside the balances
/// it already computes for the GUI.
pub static SPENDABLE_FUNDS: Mutex<Option<zcash_primitives::bft::WalletSpendableFunds>> = Mutex::new(None);

#[derive(Clone)]
pub struct RecencyRequestClosure(pub Arc<dyn Fn() -> Option<String> + Sync + Send + 'static>);
pub static RECENCY_REQUEST: Mutex<Option<RecencyRequestClosure>> = Mutex::new(None);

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
/// so 20 Ironwood spends plus 100 transparent inputs stay well under the 100,000-byte block limit.
pub const MAX_IRONWOOD_SPENDS: usize = 20;
pub const MAX_TRANSPARENT_SPENDS: usize = 100;

/// The order to try spending `values` in: largest first, so a payment uses as few inputs as it
/// can, and without any worth no more than the ZIP-317 marginal fee. Past the two grace actions,
/// each input adds an action costing that fee, so such an input can't pay its own way, and anyone
/// can send a wallet as many of them as they like.
pub fn spend_order(values: &[u64]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).filter(|&i| values[i] > zip317::MARGINAL_FEE.into_u64()).collect();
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
}
impl std::fmt::Display for Unfunded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unfunded::NoAmount => write!(f, "Amount must be greater than zero."),
            Unfunded::NeedsMerge { max_amount } => write!(f, "This transaction can use at most {MAX_IRONWOOD_SPENDS} notes (capacity {max_amount} zats after fees). Merge notes explicitly, then wait {SPENDABLE_CONFIRMATIONS} confirmations before trying again."),
            Unfunded::Short { eligible_balance, eligible_notes, max_amount } => write!(f, "Insufficient eligible funds: {eligible_balance} zats in {eligible_notes} confirmed, positioned, unreserved non-dust notes; at most {max_amount} zats can be sent in one transaction after fees. Pending and unshielded funds cannot be used yet."),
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

/// The user wallet shields its transparent coins once they are worth this much. A won block pays
/// its miner 2.5 cTAZ, so one block is enough.
pub const USER_SHIELD_MIN_ZATS: u64 = 10_000_000;

/// The amount a shield of coins worth `values` should send: everything the transaction can spend,
/// less a fee allowance, so no coin is left behind. None while that is below `USER_SHIELD_MIN_ZATS`.
pub fn user_shield_zats(values: &[u64]) -> Option<u64> {
    let picked = most_spends(values, MAX_TRANSPARENT_SPENDS);
    let n = picked.len();
    let total: u64 = picked.iter().map(|&i| values[i]).sum();
    // ZIP-317 charges n + 2 marginal fees here: one per input and two for the Ironwood actions.
    // Two more spare the shield from failing if that count is off; the excess comes back as change.
    let fee_allowance = zip317::MARGINAL_FEE.into_u64() * (n as u64 + 4);
    total.checked_sub(fee_allowance).filter(|&zats| zats >= USER_SHIELD_MIN_ZATS)
}

impl ManualWallet {
    /// The tip that confirmations are counted against. The wallet can only witness notes in blocks
    /// it has scanned, so this trails the network tip while it catches up.
    pub fn confirmations_tip(&self) -> BlockHeight {
        self.chain_tip_h.min(self.sync_h)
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
    pub fn txout(&self) -> TxOut {
        TxOut::new(self.value, self.t_addr.script().into())
    }
    pub fn txid(&self) -> TxId {
        *self.id.txid()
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
                println!("ERROR: orchard note has 2 different valid positions: {:?} vs {:?}", self.position, new_note.position);
            }
            // println!("updating note position at {:?} {:?} => {:?}", self.recv_h, self.position, new_note.position);
            self.position = new_note.position;
        } else {
            new_note.position = self.position; // NOTE: just for cmp
        }

        if self != &new_note {
            println!("ERROR: orchard_note mismatch:\n  {:?} vs\n  {:?}", self, new_note);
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

    t_inputs: Vec<TransparentInputInfo>,
    t_outputs: Vec<ProposedTransparentOutput>,
    o_inputs: Vec<ProposedOrchardSpend>,
    o_outputs: Vec<ProposedOrchardOutput>,
    o_magic_memos: Vec<MagicMemo>, // each adds `outputs_n()` Ironwood outputs

    staking_action: Option<StakingAction>,
    staking_signing_key: Option<SigningKey>,
}
/// Whether a transaction's change output is still to be added when its fee is computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingChange { Pending, Added }

impl BuildPrep {
    /// Ironwood outputs, counting each magic memo chunk as one.
    fn o_outputs_n(&self) -> usize {
        let magic_n: usize = self.o_magic_memos.iter().map(|memo| memo.outputs_n()).sum();
        self.o_outputs.len() + magic_n
    }

    /// The fee for the transaction prepared so far, counting one more Ironwood output if `change` is pending: the
    /// change output is added only once the fee is known, and where outputs outnumber spends, as with a magic memo,
    /// it adds an action that must be paid for in advance.
    fn fee_required(&self, change: PendingChange) -> Result<Zatoshis, builder::FeeError<zip317::FeeError>> {
        // NOTE: we can impl these ourselves
        use zcash_primitives::transaction::fees::transparent::InputView;
        let change_n = match change { PendingChange::Pending => 1, PendingChange::Added => 0 };
        zip317_fee(self.t_inputs.iter().map(|input| input.serialized_size()), &self.t_outputs, self.o_inputs.len(), self.o_outputs_n() + change_n, self.staking_action.is_some())
    }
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
        LRZBlockHeight::from_u32(0), // ZIP 317 does not depend on the height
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
        //         InputSize::Known(redeem_script.byte_len())
        //     },
        // }),
        t_outputs.iter().map(|output| 8 + output.dst.script().0.len()), // DUP from zcash_primitives/src/transaction/fees/transparent.rs
        0, 0, // sapling
        0, // orchard: Crosslink builds no Orchard bundle (Ironwood-native)
        orchard_actions,
        usize::from(staking),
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

pub static GLOBAL_SEED: Mutex<Option<[u8; 32]>> = Mutex::new(None);

pub static TENDERLINK_PUBLIC_KEY: Mutex<bft::PubKeyID> = Mutex::new(bft::PubKeyID([0;32]));

/// Self-certifying address for this node's finalizer key; None until the crosslink service starts.
pub static TENDERLINK_ADDRESS: Mutex<Option<bft::FinalizerAddress>> = Mutex::new(None);

/// This node's finalizer signing key, so the in-process wallet can authorize converting the
/// finalizer's own commission into a bond. None until the crosslink service starts.
pub static TENDERLINK_SIGNING_KEY: Mutex<Option<SigningKey>> = Mutex::new(None);

pub fn get_tfl_recency_status_str() -> Option<String> {
    let lock = RECENCY_REQUEST.lock().unwrap();
    let closure = lock.as_ref()?;
    closure.0()
}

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

async fn wait_for_lightwalletd() {
    let mut interval = tokio::time::interval(tokio::time::Duration::from_millis(500));
    for _ in 0..10 {
        let ready_port = *wallet_main_lightwalletd_ready_port.lock().unwrap();
        if ready_port == 0 {
            interval.tick().await;
            continue;
        }
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(2))
            .timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();

        let request_body = r#"{"jsonrpc":"2.0","method":"getinfo","params":[],"id":1}"#;
        let request_builder = client
            .post(format!("http://localhost:{ready_port}"))
            .header("Content-Type", "application/json")
            .body(request_body);

        if let Ok(res) = request_builder.send().await {
            if res.status().is_success() {
                // A body cut short, by a server that went away while answering, is no more ready
                // than no answer: try again rather than take the process down.
                if let Ok(body) = res.text().await {
                    println!("LIGHTWALLET_SERVER IS READY: {body}");
                    return;
                }
            }
        }


        interval.tick().await;
    }
}

pub const TIMERS_LOUD: bool = false;

pub struct Timer<'a> { t_bgn: std::time::Instant, name: &'a str, loud: bool }
impl<'a> Timer<'a> {
    pub fn scope_(name: &'a str, loud: bool) -> Self {
        if loud {
            println!("started {}", name);
        }
        Self { name, t_bgn: std::time::Instant::now(), loud }
    }

    pub fn scope(name: &'a str) -> Self {
        Timer::scope_(name, TIMERS_LOUD)
    }
}
impl Drop for Timer<'_> {
    fn drop(&mut self) {
        if self.loud {
            println!("{} took {}us", self.name, self.t_bgn.elapsed().as_micros());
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
    RetargetBond(BondKey, bft::FinalizerAddress),
    ClaimBond(BondKey),
    SendToAddress(UnifiedAddress, Zatoshis),
    /// Send `text` as a memo of the given kind, with a payment of the amount to the address if it is nonzero. A
    /// public magic memo needs no address.
    SendWithMemo(Option<UnifiedAddress>, Zatoshis, String, MemoKind, MemoPadding),
    /// Convert this node's own finalizer commission into a bond.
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
    Retarget,
    ClaimUnstake,
    /// Finalizer commission converted into a bond we own.
    ConvertReward,
    /// A memo, with no value sent to or from us.
    Memo,
    /// A memo we sent with no payment: only the fee left the wallet.
    MemoSent,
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

    pub fn from_staking_action(staking_action: Option<StakingAction>) -> Self {
        let mut b = WalletTxPart::ZERO;

        if let Some(staking_action) = staking_action {
            match staking_action.kind() {
                StakingActionKind::Null => (),

                StakingActionKind::CreateNewDelegationBond => {
                    b.sent(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                    b.recv(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                },

                StakingActionKind::BeginDelegationUnbonding | StakingActionKind::RetargetDelegationBond => {},

                StakingActionKind::WithdrawDelegationBond => {
                    b.spent(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                },

                // Funded by the finalizer's bank, not by us: the bond only arrives.
                StakingActionKind::ConvertFinalizerRewardToDelegationBond => {
                    b.recv(Zatoshis::from_u64(staking_action.amount_zats()).expect("already converted"), true).unwrap();
                },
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
                    println!("note spend error: couldn't add {:?} to {:?}", self.spent_zats, zats);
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
                    println!("note send error: couldn't add {:?} to {:?}", self.sent_zats, zats);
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
                    println!("note receive error: couldn't add {:?} to {:?}", self.recv_zats, zats);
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
                    println!("note receive error: couldn't add {:?} to {:?}", self.recv_zats, zats);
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


#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ErrBuf(pub [u8; 256]); // fits a consensus error with its bond key and heights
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
#[derive(Debug, Clone, Copy, PartialEq)]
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
    /// Whether `memo` holds a magic memo, set when the history is published.
    pub magic_memo: bool,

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
        magic_memo: false,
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
            magic_memo: false,
            is_coinbase: false,
            status: if is_outside_bc { TxStatus::SoftFail(BlockHeight(mined_h)) } else { TxStatus::OnBc }, // may need to change...
            staking_action: None,
        }
    }

    pub fn totals(&self, include_staking: bool) -> WalletTxPart {
        let res = self.parts[0].unchecked_add(&self.parts[1]);
        if include_staking {
            let b = WalletTxPart::from_staking_action(self.staking_action);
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

            if DUMP_ODD_FEE {
                let recv = all.recv_zats.into_u64();
                if 0 < recv  && recv < fee {
                    println!("Suspicious fees: {fee} for {}: (flags: {}){:?}, {:?}", self.txid, self.part_flags, self.parts, WalletTxPart::from_staking_action(self.staking_action));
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
            return match staking_action {
                StakingAction::CreateNewDelegationBond { .. } => WalletTxKind::Stake,
                StakingAction::BeginDelegationUnbonding { .. } => WalletTxKind::BeginUnstake,
                StakingAction::RetargetDelegationBond { .. } => WalletTxKind::Retarget,
                StakingAction::WithdrawDelegationBond { .. } => WalletTxKind::ClaimUnstake,
                StakingAction::ConvertFinalizerRewardToDelegationBond { .. } => WalletTxKind::ConvertReward,
            };
        }
        let all = self.totals(true);

        if all.spent_zats == Zatoshis::ZERO && all.recv_zats == Zatoshis::ZERO && self.magic_memo {
            return WalletTxKind::Memo;
        }

        if self.is_coinbase && all.spent_zats == Zatoshis::ZERO && all.recv_zats > Zatoshis::ZERO {
            return WalletTxKind::Mine;
        }

        // if *all* of the sent zats go to ourself we assume this was the purpose
        // otherwise we assume the self-sent zats are change
        // ALT: only consider it change if a single note is received (per pool?)
        let is_self_send = all.sent_zats == all.recv_zats;
        if is_self_send && self.magic_memo && all.spent_zats > Zatoshis::ZERO {
            return WalletTxKind::MemoSent;
        }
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

// @note(judah): needed so the visualizer doesn't take a dependency on zcash_primitives
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct WalletRosterMember {
    pub pub_key: PubKeyID,
    pub voting_power: u64,
    pub txids: std::vec::Vec<StakeTxId>,
    pub finalizer_address: Option<bft::FinalizerAddress>,
}

fn decode_roster_bytes(bytes: &[u8]) -> std::io::Result<Vec<RosterMember>> {
    let mut reader = std::io::Cursor::new(bytes);
    let mut roster = Vec::new();
    while reader.position() < bytes.len() as u64 {
        let mut member = RosterMember::read_from(&mut reader)?;
        member.finalizer_address = member.finalizer_address.filter(|address| address.pub_key == member.pub_key && address.verify());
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

#[derive(Default, Debug, Clone)]
pub struct WalletState {
    pub seed_setup: SeedSetup,
    pub wallet_is_init: bool,
    pub miner_seen_h: u32,
    pub miner_unshielded_funds: u64,
    pub miner_shielded_pending_funds: u64,
    pub miner_shielded_spendable_funds: u64,
    // pub faucet_funds_available: u64,

    pub user_unshielded_funds: u64,
    pub user_shielded_pending_funds: u64,
    pub user_shielded_spendable_funds: u64,

    pub staked_balance:  u64, // in zats
    pub withdrawable_balance:  u64, // in zats

    // @Todo: note view — expose received, unspent, and spent transparent and shielded
    // notes through WalletState so zebra-gui can render them; DUMP_NOTES is console-only.
    // pub debug_user_account: Option<ManualAccount>,

    pub user_local_txs_n: usize,
    pub user_local_txs: [WalletTx; 3],
    pub user_txs:      Vec<WalletTx>,
    pub miner_local_txs_n: usize,
    pub miner_local_txs: [WalletTx; 3],
    pub miner_txs:     Vec<WalletTx>,
    pub roster:        Vec<WalletRosterMember>,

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
    pub stake_positions_unbonded: Vec<(ScanBond, u64 /* latest zats */, u32 /* unbonded height */)>, // withdrawable; no longer finalizer-targeted

    pub filters: FinalizerFilters,

    /// The magic memos the wallets have seen, oldest first.
    pub magic_memos: Vec<SeenMemoView>,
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

    pub fn stake_funding(&self, amount: u64) -> Result<u64, Unfunded> { ironwood_funding(&self.funding_values, amount, true) }
    pub fn send_funding(&self, amount: u64) -> Result<u64, Unfunded> { ironwood_funding(&self.funding_values, amount, false) }
    /// How a send of `amount` (0 for none) carrying `text` as a memo would be built now; see `plan_memo_send`.
    pub fn memo_send_plan(&self, text: &str, kind: MemoKind, padding: MemoPadding, amount: u64) -> Result<TxLayout, String> {
        plan_memo_send(&self.funding_values, text, kind, padding, amount)
    }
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

    /// Queue a conversion of `amount` zats of this node's finalizer commission into a new
    /// bond. Shares `waiting_for_stake_to_finalizer` with staking: both build into the
    /// same proposed-stake slot.
    pub fn convert_finalizer_reward(&mut self, amount: u64) {
        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::ConvertFinalizerReward(_) => true, _ => false }).count() != 0 {
            return;
        }
        self.waiting_for_stake_to_finalizer = true;
        self.actions_in_flight.push_back(WalletAction::ConvertFinalizerReward(Zatoshis::from_u64(amount).expect("Invalid amount given to convert_finalizer_reward")));
    }

    pub fn retarget_bond(&mut self, bond_key: BondKey, new_target: bft::FinalizerAddress) {
        if self.actions_in_flight.iter().filter(|a| match a { WalletAction::RetargetBond(id, _to) if id.eq(&bond_key) => true, _ => false }).count() != 0 {
            return;
        }
        self.actions_in_flight.push_back(WalletAction::RetargetBond(bond_key, new_target));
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

    /// Sends `text` as a memo of `kind`, paying `amount` to `address` if it is nonzero. `address` comes from
    /// `decode_send_address`; a public magic memo needs none.
    pub fn send_with_memo(&mut self, address: Option<UnifiedAddress>, amount: u64, text: String, kind: MemoKind, padding: MemoPadding) {
        self.send_error.clear();
        let amount = Zatoshis::from_u64(amount).expect("send amounts are the GUI's fixed buttons, all far below MAX_MONEY");
        let action = WalletAction::SendWithMemo(address, amount, text, kind, padding);
        if self.actions_in_flight.contains(&action) { return; }
        self.waiting_for_send = true;
        self.actions_in_flight.push_back(action);
    }
}

/// The one rule for "an address this wallet can send to", shared by the GUI and the RPC send:
/// a unified address for the wallet's network that carries an Ironwood (Orchard) receiver.
/// Each way of failing gets its own reason, because the GUI shows it under the pasted address.
pub fn decode_send_address(address: &str) -> Result<UnifiedAddress, String> {
    use zcash_address::{ConversionError, ZcashAddress};
    use zcash_client_backend::address::Address;
    use zcash_protocol::consensus::NetworkConstants;

    let network = TEST_NETWORK.network_type(); // @todo: the wallet loop is hard-wired to TEST_NETWORK too

    let zaddr = match ZcashAddress::try_from_encoded(address) {
        Ok(zaddr) => zaddr,
        Err(_) => {
            if bft::FinalizerAddress::decode(address).is_some() {
                return Err("This is a finalizer identity, not a payment address".to_string());
            }
            for net in [NetworkType::Main, NetworkType::Test, NetworkType::Regtest] {
                if address.starts_with(&format!("{}1", net.hrp_unified_address())) {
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
            Ok(ua)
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
    },
    /// Experimental: `memo.actions_n()` zero-value Ironwood outputs to `memo.recipient()`, carrying `memo`.
    IronwoodMagicMemo {
        memo: MagicMemo,
    },
}

struct TxOptions<'a> {
    src_pools: &'a [TxPool<'a>], // in descending preference order
    staking_action: Option<StakingAction>,
    staking_signing_key: Option<SigningKey>,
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

pub static wallet_main_lightwalletd_port : Mutex<u16> = Mutex::new(0);
/// The port of lightwallet_server's readiness endpoint on loopback, 0 until the server starts.
pub static wallet_main_lightwalletd_ready_port : Mutex<u16> = Mutex::new(0);

pub enum TxPool<'a> {
    Transparent,
    // Sprout,
    // Sapling,
    // Orchard(orchard::Anchor),
    Ironwood(&'a OrchardShardTree),
}

fn transparent_keys_from_usk(usk: &UnifiedSpendingKey, index: u32) -> Option<(secp256k1::PublicKey, secp256k1::SecretKey)> {
    let transparent = usk.transparent();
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
    let account_pubkey: &zcash_transparent::keys::AccountPubKey = ufvk.transparent()?;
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
    // NOTE: we ignore staking here because we don't track if they're ours properly without
    // signatures, and we always spend for fee or receive in orchard with them
    let new_totals = new_tx.totals(false);
    if (new_totals.spent_note_count == 0 &&
        new_totals.recv_note_count == 0 &&
        new_totals.sent_note_count == 0)
    {
        // not our transaction; ignore
        return;
    }
    // TODO: more specifics on the staking action check
    // debug_assert!(new_totals.sent_zats == Zatoshis::const_from_u64(0) || new_totals.sent_zats < new_totals.spent_zats, "must spend for send");
    if !(new_totals.sent_zats == Zatoshis::const_from_u64(0) || new_totals.sent_zats < new_totals.spent_zats) {
        println!("TX ERROR: no spend seen for send {new_totals:?}")
    }

    if DUMP_ODD_FEE && new_tx.is_coinbase {
        let all = new_tx.totals(true);
        if all.recv_zats.into_u64() > 10 * 100_000_000 {
            println!("Suspicious coinbase: {new_tx:?}");
        }
    }

    if let Some(tx_h) = wallet.tx_h_map.get_mut(&txid) {
        if let Some(tx_i) = tx_h_position(&wallet.txs, *tx_h, &txid) {
            let old_tx = &wallet.txs[tx_i];
            if old_tx != &new_tx {
                if new_tx.h >= BlockHeight::MEMPOOL && old_tx.h.is_in_block() && old_tx.is_on_bc() {
                    // NOTE: mempool fetch is not synced to chain reading
                    println!("transient tx already in best chain; skipping");
                    return;
                }

                if DUMP_TX_RECV {
                    println!("{} wallet updated existing transaction {txid} {:?} => {:?}", wallet.name, old_tx.h, new_tx.h);
                }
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
                    new_tx.staking_action = old_tx.staking_action;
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
            println!("ERROR: {txid:?} not found at associated height {tx_h:?}");
            let mut orphan_i = None;
            for (i, tx) in wallet.txs.iter().enumerate() {
                if tx.txid == txid {
                    orphan_i = Some(i);
                    break;
                }
            }
            if let Some(tx_i) = orphan_i {
                println!("ERROR: {txid:?} was actually at {:?}; removing before re-insert", wallet.txs[tx_i].h);
                if tx_i < *insert_i {
                    *insert_i -= 1;
                }
                wallet.txs.remove(tx_i);
            }
        }
        *tx_h = new_tx.h;
    } else {
        wallet.tx_h_map.insert(txid, new_tx.h);
        if DUMP_TX_RECV {
            println!("{} wallet inserted new transaction {txid} at {:?}", wallet.name, new_tx.h);
        }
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
            println!("{src} error: couldn't convert {z} to Zatoshis: {err:?}");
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
            println!("TX LOG ERROR: trying to {action} notes with no matching tx: {txid:?}");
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
        let tz = Timer::scope_("send_built_tx", DUMP_TX_SEND);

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
            println!("couldn't serialize transaction for network send: {err:?}");
            let err_buf = ErrBuf::from_str(&format!("couldn't serialize: {err:?}"));
            wallet_tx.status = TxStatus::HardFail(fail_stage, err_buf);
            wallet_tx.h = fail_h;
        } else {
            let tx_size = raw_tx.data.len();
            let data = raw_tx.data.clone();
            let res = lightwallet_rpc(client.send_transaction(raw_tx)).await;
            if DUMP_TX_SEND { println!("******* res for {:?} ({} B): {:?}", tx.txid(), tx_size, res); }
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
                        let t_spends = tx.transparent_bundle().map_or(Vec::new(), |bundle| bundle.vin.iter().map(|input| input.prevout.clone()).collect());
                        self.sent_txs.insert(tx.txid(), SentTx {
                            data,
                            expiry_h: if expiry_h.0 == 0 { None } else { Some(expiry_h) },
                            resent_h: BlockHeight::INVALID,
                            t_spends,
                            o_spends: [tx.orchard_bundle(), tx.ironwood_bundle()].into_iter().flatten()
                                .flat_map(|bundle| bundle.actions().iter().map(|action| *action.nullifier())).collect(),
                        });
                    } else {
                        println!("node rejected transaction {:?} ({}): {}", tx.txid(), resp.error_code, resp.error_message);
                        let err_buf = ErrBuf::from_str(&format!("rejected ({}): {}", resp.error_code, resp.error_message));
                        wallet_tx.status = TxStatus::HardFail(fail_stage, err_buf);
                        wallet_tx.h = fail_h;
                    }
                }
                Err(status) => {
                    println!("failed to send transaction {:?}: {status}", tx.txid());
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
        let tz = Timer::scope_("build_tx_from_prep", DUMP_TX_SEND | DUMP_TX_BUILD);
        let prep_fee = prep.fee_required(PendingChange::Added);

        let BuildPrep{
            block_h, build_config,
            t_keys, s_keys, o_keys,
            t_inputs, t_outputs, o_inputs, o_outputs, o_magic_memos,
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

        for memo in o_magic_memos {
            if let Err(err) = txb.add_ironwood_magic_memo::<zip317::FeeError>(memo) {
                return Err(format!("Could not construct magic memo outputs: {err:?}"));
            }
        }

        if let Some(staking_action) = staking_action {
            if let Err(err) = txb.put_staking_action(staking_action) {
                return Err(format!("Could not construct staking action: {err:?}"));
            }
        }

        if let Ok(txb_fee) = txb.get_fee(&zip317::FeeRule::standard()) {
            if prep_fee.is_err() || &txb_fee != prep_fee.as_ref().unwrap() {
                println!("WARNING: fees calculated in 2 ways don't match: {txb_fee:?} vs {prep_fee:?}");
            }
        }


        //-- VERY EXPENSIVE TX CREATION (PARTICULARLY IF SHIELDED OUTPUT)
        use rand_chacha::ChaCha20Rng;
        // bundled() re-parses the Sapling proving parameters; once per process is plenty
        static PROVER: OnceLock<LocalTxProver> = OnceLock::new();
        let prover = PROVER.get_or_init(LocalTxProver::bundled);
        let rng = ChaCha20Rng::from_rng(OsRng).unwrap();

        match txb.build(
            &t_keys,
            &s_keys,
            &o_keys,
            staking_signing_key,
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
                        println!("build error: repeated transparent source pool (can only have 1)");
                        // ALT: ignore the latter ones?
                        return Err("Repeated source pool in transaction options.".to_string());
                    }
                    has_transparent_src = true;
                }

                TxPool::Ironwood(shardtree) => {
                    if has_orchard_src {
                        println!("build error: repeated orchard source pool (can only have 1)");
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

        let mut prep = BuildPrep {
            build_config: BuildConfig::Standard {
                sapling_anchor,
                // Crosslink is Ironwood-native: from NU6.3 the Orchard pool mandates the
                // cross-address restriction (ZIP 229) and so can only hold wallet-controlled
                // change, while a coinbase Orchard bundle cannot be built at all. Every value
                // this wallet moves -- mining rewards, faucet payments, delegation bonds --
                // therefore lives in the Ironwood pool, and no Orchard bundle is constructed.
                orchard_anchor: None,
                ironwood_anchor: Some(orchard_anchor),
                orchard_padding: BundlePadding::DEFAULT,
                ironwood_padding: BundlePadding::DEFAULT,
            },
            block_h,

            t_keys: signing_set,
            s_keys: vec![],
            o_keys: vec![orchard::keys::SpendAuthorizingKey::from(src_usk.orchard())],

            t_inputs: Vec::new(),
            t_outputs: Vec::new(),
            o_inputs: Vec::new(),
            o_outputs: Vec::new(),
            o_magic_memos: Vec::new(),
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
        match opts.staking_action {
            None => (),

            Some(StakingAction::CreateNewDelegationBond { amount_zats, .. }) => {
                b.sent(to_zats_or_dump_err("tx build: new bond", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                b.recv(to_zats_or_dump_err("tx build: new bond", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                if DUMP_TX_BUILD { println!("  added new staking position: {}", amount_zats); }
            },

            Some(StakingAction::BeginDelegationUnbonding { .. }) => {
                // TODO: check it hasn't already been unstaked
                // no direct send - fee for transitioning between 2 pools we don't touch directly
                // TODO: (fallback to) pay for fee from bond?
                if DUMP_TX_BUILD { println!("  unstaking bond"); }
            },

            Some(StakingAction::RetargetDelegationBond { .. }) => {
                // TODO: check it hasn't already been unstaked
                // no direct send - fee for transitioning between 2 pools we don't touch directly
                // TODO: (fallback to) pay for fee from bond?
                if DUMP_TX_BUILD { println!("  retargeting bond"); }
            },

            Some(StakingAction::WithdrawDelegationBond { amount_zats, unique_pubkey, .. }) => {
                let bond_key = &unique_pubkey; // TODO is this always true?
                // TODO: check it hasn't already been unbonded
                let Some(bond_tx) = self.txs.iter().find(|t| t.staking_action.filter(|s| s.kind() == StakingActionKind::BeginDelegationUnbonding).map(|s| s.bond_key()).unwrap_or_default() == *bond_key) else {
                    println!("Could not find bond {} that was ready to claim.", bond_key);
                    return Err("Could not find the unbonding action for this bond; it is not ready to claim.".to_string());
                };

                // fee comes from bond itself
                // TODO: does this now have the correct amount?
                b.spent(to_zats_or_dump_err("tx build: new bond", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                if DUMP_TX_BUILD { println!("  withdrawing bond: {}", amount_zats); }
            },

            Some(StakingAction::ConvertFinalizerRewardToDelegationBond { amount_zats, .. }) => {
                b.recv(to_zats_or_dump_err("tx build: convert finalizer reward", amount_zats).ok_or_else(|| "Amount is outside the monetary range.".to_string())?, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                if DUMP_TX_BUILD { println!("  converting finalizer reward into a bond: {}", amount_zats); }
            },
        }

        let staking_action = if let Some(staking_action) = opts.staking_action {
            if let Err(err) = txb.put_staking_action(staking_action) {
                return Err(format!("tx build staking action error: {err:?}"));
            }
            prep.staking_action = Some(staking_action);
            prep.staking_signing_key = opts.staking_signing_key;
            tx.tx.staking_action = Some(staking_action);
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
                    if DUMP_TX_BUILD { println!("  added transparent output: {}", zats.into_u64()); }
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
                    if DUMP_TX_BUILD { println!("  added orchard output: {}", zats.into_u64()); }
                }
                &TxOutput::IronwoodMagicMemo{ ref memo } => {
                    // Zero value: nothing sent or received, but each of its actions can raise the fee.
                    if let Err(err) = txb.add_ironwood_magic_memo::<zip317::FeeError>(memo.clone()) {
                        return Err(format!("tx build: magic memo outputs failed: {err:?}"));
                    }
                    prep.o_magic_memos.push(memo.clone());
                    if DUMP_TX_BUILD { println!("  added magic memo outputs: {}", memo.outputs_n()); }
                }
            }
        }



        //- SPENDS
        // TODO: use fee_required with our own data directly
        fn calc_fee<P: Parameters>(txb: &TxBuilder<P, ()>, prep: &BuildPrep) -> Option<u64> {
            let prep_fee = prep.fee_required(PendingChange::Pending);

            {
                // NOTE: comparison is only a warning while we're using P2SH, which the
                // zip317 standard doesn't account for. prep's estimate pays in advance for
                // the change output that the builder has not seen yet, and a higher estimate
                // just overpays the minimum fee, which is valid; only a lower one is a problem.
                let txb_fee = txb.get_fee(&zip317::FeeRule::standard());
                let underpays = match (&prep_fee, &txb_fee) {
                    (Ok(prep_fee), Ok(txb_fee)) => prep_fee < txb_fee,
                    (Err(_), Err(_)) => false,
                    _ => true,
                };
                if underpays {
                    println!("fee estimate below the builder's (expected with P2SH inputs): prep_fee {prep_fee:?}, txb_fee {txb_fee:?}");
                }
            }

            match prep_fee {
                Ok(zats) => Some(zats.into_u64()),
                Err(err) => {
                    println!("tx build fee calc error: {err:?}");
                    None
                }
            }
        }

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
            // `spendable_utxo_values` passes over every coin but P2PKH ones.
            // The change output counts as pending, as in `calc_fee`.
            zip317_fee(std::iter::repeat(InputSize::STANDARD_P2PKH).take(t_inputs), &prep.t_outputs, o_inputs, prep.o_outputs_n() + 1, prep.staking_action.is_some())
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
                        if DUMP_TX_BUILD { println!("  added transparent spend: {}", utxo.value.into_u64()); }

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
                        if DUMP_TX_BUILD { println!("  added orchard spend: {}", note_val); }

                        prep.o_inputs.push(ProposedOrchardSpend{ fvk: fvk.clone(), note, witness_merkle_path: merkle_path });


                        total_spend   += note_val;
                    }
                }
            }
        }

        let min_spend = target_send + calc_fee::<P>(&txb, &prep).ok_or_else(|| "Could not calculate transaction fee.".to_string())?;
        let change = match total_spend.cmp(&min_spend) {
            std::cmp::Ordering::Less => {
                if prep.o_inputs.len() >= MAX_IRONWOOD_SPENDS || txb.transparent_inputs().len() >= MAX_TRANSPARENT_SPENDS {
                    println!("tx build error: can't afford {min_spend} within {MAX_IRONWOOD_SPENDS} Ironwood and {MAX_TRANSPARENT_SPENDS} transparent inputs; only {total_spend} available from the largest; send a smaller amount to yourself first to merge notes");
                } else {
                    println!("tx build error: can't afford {min_spend}; only {total_spend} available from given sources");
                }
                return Err(self.funding(target_send, opts.staking_action.is_some()).err().map(|why| why.to_string()).unwrap_or_else(|| format!("Insufficient funds: need {min_spend} zats including fee; only {total_spend} available.")))
            }, // can't afford
            std::cmp::Ordering::Equal => Zatoshis::const_from_u64(0),
            std::cmp::Ordering::Greater => {
                // TODO: prefer shielded output
                let change = to_zats_or_dump_err("tx build change", total_spend - min_spend).ok_or_else(|| "Amount is outside the monetary range.".to_string())?;
                if let Some(ovk) = keys.orchard_ovk {
                    s.sent(change, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                    s.recv(change, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                    if let Err(err) = txb.add_ironwood_output::<zip317::FeeError>(Some(ovk.clone()), orchard_addr.clone(), change, MemoBytes::empty()) {
                        return Err(format!("tx build: failed to add change: {err:?}"));
                    };
                    prep.o_outputs.push(ProposedOrchardOutput{ ovk: Some(ovk), dst: orchard_addr.clone(), zats: change, memo: MemoBytes::empty() });
                    if DUMP_TX_BUILD { println!("  added orchard change: {}", change.into_u64()); }
                } else {
                    t.sent(change, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                    t.recv(change, true).ok_or_else(|| "Transaction value exceeds the monetary range.".to_string())?;
                    if let Err(err) = txb.add_transparent_output(&t_addr, change) {
                        return Err(format!("tx build: failed to add change: {err:?}"));
                    };
                    prep.t_outputs.push(ProposedTransparentOutput{ dst: t_addr, zats: change });
                    if DUMP_TX_BUILD { println!("  added transparent change: {}", change.into_u64()); }
                }
                change
            }
        };

        // A magic memo can need more actions than a block holds; refuse it here, before the slow proof.
        if !prep.o_magic_memos.is_empty() {
            let actions_n = prep.o_inputs.len().max(prep.o_outputs_n()).max(2);
            if actions_n > MAX_TX_ACTIONS {
                return Err(format!("This needs {actions_n} actions; a transaction must fit in a 100 KB block, so it can have at most {MAX_TX_ACTIONS}."));
            }
        }

        tx.tx = WalletTx {
            part_flags: TxParts::FULL_TX,
            parts: [t, s],
            h: BlockHeight::PROPOSED,
            status: TxStatus::OnBc,
            ..tx.tx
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
        let amount = total.checked_sub(fee).filter(|&amount| amount > zip317::MARGINAL_FEE.into_u64())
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

    /// Experimental: proposes a transaction whose only outputs carry `staged.content` as a magic memo: in plaintext,
    /// or encrypted to `staged.to` (which our outgoing viewing key can also recover from the full tx).
    /// It costs only the fee, which grows with the number of actions the memo takes.
    pub fn publish_magic_memo<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, staged: &StagedMagicMemo
    ) -> Result<(), String>
    {
        let tz = Timer::scope("publish_magic_memo");
        let account = &self.accounts[0];
        let memo = match staged.to {
            Some(to) => {
                let ovk = PreparedKeys::from_ufvk_all(&account.ufvk).orchard_ovk
                    .ok_or_else(|| "An encrypted magic memo needs the wallet's outgoing viewing key.".to_string())?;
                MagicMemo::encrypted(&staged.content, to, ovk)
            }
            // The outputs are useless to whoever receives them, so our own address is as good as any.
            None => {
                let (_t_addr, _p2sh, ua) = addrs_from_account(account, 0).ok_or_else(|| "Self address is unavailable.".to_string())?;
                MagicMemo::public(&staged.content, *ua.orchard().ok_or_else(|| "Ironwood self address is unavailable.".to_string())?)
            }
        };
        let memo = memo.ok_or_else(|| format!("A magic memo of {} bytes is too long to publish.", staged.content.to_bytes().len()))?;
        let out = &[TxOutput::IronwoodMagicMemo{ memo }];
        let opts = &TxOptions{ src_pools: &[TxPool::Ironwood(orchard_tree), TxPool::Transparent], ..TxOptions::default() };
        self.send_zats(network, tx, client, out, src_usk, opts)
    }

    /// Experimental: proposes a transaction carrying `memo`, plus a payment of `amount` to `payment_to` if given.
    pub fn send_with_magic_memo<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, payment_to: Option<(orchard::Address, Zatoshis)>, memo: MagicMemo
    ) -> Result<(), String>
    {
        let tz = Timer::scope("send_with_magic_memo");
        let ovk = PreparedKeys::from_ufvk_all(&self.accounts[0].ufvk).orchard_ovk;
        let mut out = Vec::new();
        if let Some((dst, zats)) = payment_to {
            out.push(TxOutput::Ironwood{ ovk: ovk.clone(), dst, zats, memo: MemoBytes::empty() });
        }
        out.push(TxOutput::IronwoodMagicMemo{ memo });
        let opts = &TxOptions{ src_pools: &[TxPool::Ironwood(orchard_tree), TxPool::Transparent], ..TxOptions::default() };
        self.send_zats(network, tx, client, &out, src_usk, opts)
    }

    /// The signing key for one of our bonds, recovered from the action that created it
    /// (Create or Convert) in our history.
    fn bond_signing_key(&self, bond_key: BondKey, bond_sk: &BondSpendingKey) -> Result<SigningKey, String> {
        for wallet_tx in &self.txs {
            let Some(action) = wallet_tx.staking_action else { continue; };
            let Some((target_finalizer, amount_zats, bond_salt)) = action.bond_terms() else { continue; };
            if action.unique_pubkey() != bond_key {
                continue;
            }
            return bond_sk.recover_signing_key(&target_finalizer, amount_zats, &bond_salt, bond_key).ok_or_else(|| format!("Signing key for bond {bond_key} could not be recovered."));
        }
        Err(format!("Could not find the create action for bond {bond_key}; this wallet does not have its signing key."))
    }

    /// Moves `amount_zats` of a finalizer's earned commission into a new bond we own,
    /// targeting that same finalizer. We must hold the finalizer's signing key: the
    /// conversion carries the finalizer's own authorization over (bond key, amount),
    /// minted here. The bond key is derived exactly like a Create's so
    /// `bond_signing_key` recovers it later from the mined action.
    pub fn convert_finalizer_reward_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, amount_zats: u64, finalizer_key: &SigningKey,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("convert_finalizer_reward_using_ironwood");
        use rand::RngCore;
        let finalizer = bft::PubKeyID(<[u8; 32]>::from(zcash_primitives::ed25519_zebra::VerificationKeyBytes::from(finalizer_key)));

        let mut bond_salt = BondSalt([0u8; 32]);
        rand::rngs::OsRng.fill_bytes(&mut bond_salt.0);
        let signing_key = src_usk.bond().derive_signing_key(&finalizer, amount_zats, &bond_salt);
        let unique_pubkey = BondKey(<[u8; 32]>::from(
            zcash_primitives::ed25519_zebra::VerificationKeyBytes::from(&signing_key)));
        let finalizer_signature = bft::sign_finalizer_reward_conversion(finalizer_key, &unique_pubkey, amount_zats);

        let opts = &TxOptions{
            src_pools: &[TxPool::Ironwood(orchard_tree), TxPool::Transparent],
            staking_action: Some(StakingAction::ConvertFinalizerRewardToDelegationBond {
                unique_pubkey,
                signature: bft::BondSignature::NIL,
                bond_salt,
                this_finalizer: finalizer,
                amount_zats,
                finalizer_signature,
            }),
            staking_signing_key: Some(signing_key),
        };
        self.send_zats(network, tx, client, &[], src_usk, opts)
    }

    pub fn stake_ironwood_to_finalizer<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, exact_amount_to_send: u64, orchard_tree: &OrchardShardTree, target_finalizer: bft::FinalizerAddress,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("stake_ironwood_to_finalizer");
        // The target capability must verify or consensus will reject the whole tx;
        // refuse to build rather than burn a fee on a doomed action.
        if !target_finalizer.verify() {
            return Err("Invalid finalizer address capability.".to_string());
        }
        // Consensus takes a small-order key until FeaturenetUpgrade3, but anyone can sign for
        // it: vote with the stake and convert its commission.
        if target_finalizer.pub_key.is_small_order() {
            return Err("The finalizer address uses an unsafe small-order key.".to_string());
        }
        // From FeaturenetUpgrade1 consensus only accepts new bonds of a power of 10 zats.
        if !zcash_primitives::transaction::is_power_of_10(exact_amount_to_send) {
            return Err(format!("Bond amount {exact_amount_to_send} zats must be a power of ten."));
        }
        let account = &self.accounts[0];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        if let Some(ovk) = keys.orchard_ovk {
            use rand::RngCore;
            let mut bond_salt = BondSalt([0u8; 32]);
            rand::rngs::OsRng.fill_bytes(&mut bond_salt.0);

            let signing_key = src_usk.bond().derive_signing_key(
                &target_finalizer.pub_key, exact_amount_to_send, &bond_salt);
            let unique_pubkey = BondKey(<[u8; 32]>::from(
                zcash_primitives::ed25519_zebra::VerificationKeyBytes::from(&signing_key)));

            let opts = &TxOptions{
                src_pools: &[TxPool::Ironwood(orchard_tree)],
                staking_action: Some(StakingAction::CreateNewDelegationBond {
                    amount_zats: exact_amount_to_send,
                    unique_pubkey,
                    bond_salt,
                    target_finalizer,
                    signature: bft::BondSignature::NIL
                }),
                staking_signing_key: Some(signing_key),
            };
            self.send_zats(network, tx, client, &[], src_usk, opts)
        } else {
            Err("Ironwood spending keys or self address are unavailable.".to_string())
        }
    }

    pub fn begin_unbonding_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, bond_key: BondKey,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("begin_unbonding_using_ironwood");
        let signing_key = self.bond_signing_key(bond_key, src_usk.bond())?;
        let account = &self.accounts[0];
        let opts = &TxOptions{
            src_pools: &[TxPool::Ironwood(orchard_tree), TxPool::Transparent],
            staking_action: Some(StakingAction::BeginDelegationUnbonding {
                unique_pubkey: bond_key,
                signature: bft::BondSignature::NIL,
                spends: self.bond_spends(&network, bond_key),
            }),
            staking_signing_key: Some(signing_key),
        };
        self.send_zats(network, tx, client, &[], src_usk, opts)
    }

    /// The bond's current target as a full capability, replayed from this
    /// wallet's own mined transactions (the latest Create/Retarget for the bond
    /// carries the address). Consensus validates a retarget's `from` against the
    /// bond's actual target, so this must reflect the chain, not local intent.
    pub fn current_bond_target_address(&self, bond_key: BondKey) -> Option<bft::FinalizerAddress> {
        let mut target = None;
        for tx in &self.txs {
            if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
            match tx.staking_action.as_ref() {
                Some(&StakingAction::CreateNewDelegationBond { unique_pubkey, target_finalizer, .. })
                    if unique_pubkey == bond_key => target = Some(target_finalizer),
                Some(&StakingAction::RetargetDelegationBond { unique_pubkey, to_finalizer, .. })
                    if unique_pubkey == bond_key => target = Some(to_finalizer),
                _ => {}
            }
        }
        target
    }

    /// The bond txid this wallet's next action on `bond_key` must spend, or `None` before
    /// FeaturenetUpgrade3, when actions carry none. The bond txid starts as the txid of the
    /// transaction that created the bond, and each mined action that spends it moves it to that
    /// action's txid. The search starts from the bond txid the node last reported, which covers
    /// actions other wallets mined, or else from this wallet's own mined create, and follows
    /// this wallet's own mined actions from there, which covers ones the node reported before.
    /// It is `None` too when the wallet knows neither starting point.
    pub fn bond_spends<P: Parameters>(&self, network: &P, bond_key: BondKey) -> Option<TxId> {
        let next_h = LRZBlockHeight::from_u32(self.chain_tip_h.0 + 1);
        if !network.is_nu_active(zcash_protocol::consensus::NetworkUpgrade::FeaturenetUpgrade3, next_h) {
            return None;
        }
        let own_create = || {
            self.txs
                .iter()
                .filter(|tx| tx.is_on_bc() && tx.h.is_in_block())
                .find(|tx| tx.staking_action.as_ref().is_some_and(|action| action.bond_key() == bond_key && !action.acts_on_existing_bond()))
                .map(|tx| tx.txid)
        };
        let mut bond_txid = self.seen_bond_txids.get(&bond_key).copied().or_else(own_create)?;
        'follow: loop {
            for tx in &self.txs {
                if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
                let Some(action) = tx.staking_action.as_ref() else { continue };
                if action.bond_key() == bond_key && action.spends() == Some(bond_txid) {
                    bond_txid = tx.txid;
                    continue 'follow;
                }
            }
            return Some(bond_txid);
        }
    }

    pub fn retarget_bond_using_ironwood<P: Parameters>(
        &mut self, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
        src_usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, bond_key: BondKey, new_target: bft::FinalizerAddress,
    ) -> Result<(), String>
    {
        let tz = Timer::scope("begin_unbonding_using_ironwood");
        if !new_target.verify() {
            return Err("Invalid finalizer address capability.".to_string());
        }
        if new_target.pub_key.is_small_order() {
            return Err("The finalizer address uses an unsafe small-order key.".to_string());
        }
        let signing_key = self.bond_signing_key(bond_key, src_usk.bond())?;
        let Some(from_finalizer) = self.current_bond_target_address(bond_key) else {
            return Err(format!("No mined create/retarget found for bond {bond_key}."));
        };
        let account = &self.accounts[0];
        let opts = &TxOptions{
            src_pools: &[TxPool::Ironwood(orchard_tree), TxPool::Transparent],
            staking_action: Some(StakingAction::RetargetDelegationBond {
                unique_pubkey: bond_key,
                signature: bft::BondSignature::NIL,
                from_finalizer,
                to_finalizer: new_target,
                spends: self.bond_spends(&network, bond_key),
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
        let signing_key = self.bond_signing_key(bond_key, src_usk.bond())?;
        let account = &self.accounts[0];
        let keys = PreparedKeys::from_ufvk_all(&account.ufvk);
        let (_t_addr, _p2sh, ua) = addrs_from_account(account, 0).unwrap(); // @Hack
        // the payout arrives as change, which needs an ovk and our own Ironwood address
        if let (Some(_ovk), Some(&_dst)) = (keys.orchard_ovk, ua.orchard()) {
            let amount_zats = match lightwallet_rpc(client.get_bond_info(zcash_client_backend::proto::service::BondInfoRequest { bond_key: bond_key.0.to_vec(), })).await {
                Ok(response) => {
                    let info = response.into_inner();
                    if let Ok(bond_txid) = <[u8; 32]>::try_from(info.version.as_slice()) {
                        self.seen_bond_txids.insert(bond_key, TxId::from_bytes(bond_txid));
                    }
                    // Refuse a withdrawal the node would reject on the calendar (#248): it must be
                    // in a staking day, at least the action delay after the unbonding (status 1).
                    let s = bft::PROTOTYPE_STAKING;
                    let next_h = self.chain_tip_h.0.saturating_add(1);
                    let from = next_h.max(info.last_action_height.saturating_add(s.action_delay));
                    let from = if from % s.period < s.day_window { from } else { (from / s.period + 1) * s.period };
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
                staking_action: Some(StakingAction::WithdrawDelegationBond {
                    amount_zats,
                    unique_pubkey: bond_key,
                    signature: bft::BondSignature::NIL,
                    spends: self.bond_spends(&network, bond_key),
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
            let tx_parts = [tx.parts[0], tx.parts[1], WalletTxPart::from_staking_action(tx.staking_action)];
            for i in 1..2 { // ignore bonded for now
                let mut ok = true;
                ok &= tx_parts[i].recv_zats == checks[i].recv_zats;
                ok &= tx_parts[i].recv_note_count == checks[i].recv_note_count;
                // ok &= tx_parts[i].spent_zats == checks[i].spent_zats;
                // ok &= tx_parts[i].spent_note_count == checks[i].spent_note_count;
                // ok &= tx_parts[i].sent_zats == checks[i].sent_zats;
                // ok &= tx_parts[i].sent_note_count == checks[i].sent_note_count;
                if !ok {
                    println!("TX SYNC ERROR in {}/{} {} part mismatches check:\n  {:?} vs\n  {:?}", self.name, tx.txid, part_strs[i], tx_parts[i], checks[i]);
                    #[cfg(debug_assertions)]
                    {
                        let mut g_log = NOTE_LOG.lock().unwrap();
                        if let Some((tx_log, seq)) = g_log.get_expected(self.name, &tx.txid, "read") {
                            println!("Note log: {:?}", NL(&tx_log));
                        }
                    }
                }
                ok = true; // breakpoint
            }
        } else {
            println!("TX SYNC ERROR in {}/{}: invalid sum for [{t:?}, {s:?}, {b:?}]", self.name, tx.txid);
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
        if DUMP_CACHE_TIP { println!("wallet cache: pushed tip at {h}: {}", zcash_primitives::block::BlockHash(hash)); }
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
        println!("ERROR: UTXO mismatch: {:?} vs {:?}", notes[i], new_txo);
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
        println!("transparent tx's height can't be represented in 32 bits: {}", height);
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
                    println!("ERROR: spent orchard note has 2 different valid positions: {:?} vs {:?}", saved.position, orchard_note.position);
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
        println!("Couldn't determine account t-addresses");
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
    let mut is_coinbase = false;
    let account = &mut wallet.accounts[account_i];

    if let Some(t_bundle) = tx.transparent_bundle() {
        // TODO: t_bundle.authorization

        // println!("t_bundle: {t_bundle:?}");
        is_coinbase = t_bundle.is_coinbase();
        // HANDLE SPENT TXIDS
        if !is_coinbase {
            for input in &t_bundle.vin {
                if let Some(&prevout_txid_h) = wallet.tx_h_map.get(input.prevout.txid()) {
                    if let Some(utxo_i) = txo_recv_h_position(&account.utxos, prevout_txid_h, &input.prevout) {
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
                    } else if let Some(txo_i) = txo_recv_h_position(&account.recv_txos, prevout_txid_h, &input.prevout) {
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
        for (out_i, txout) in t_bundle.vout.iter().enumerate() {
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
                println!("invalid addition in orchard action");
                // TODO: can we validly continue at all?
                continue;
            };
        }

        // A magic memo we sent: its first action's out_ciphertext is only in the full tx.
        if let Some(ovk) = &keys.orchard_ovk {
            if let Some(read) = magic_memo::recover_with_ovk(ovk, bundle) {
                let mut seen = MAGIC_MEMOS_SEEN.lock().unwrap();
                if !seen.iter().any(|m| m.txid == txid && m.decrypted_by == Some(wallet.name)) {
                    let (plan, first_action_i) = (*read.plan(), read.first_action_i());
                    seen.push(SeenMagicMemo{ h: block_h, txid, content: read.into_content(), decrypted_by: Some(wallet.name), plan, first_action_i, tx_actions_n: bundle.actions().len(), sent: true });
                }
            }
        }
    }

    let new_tx = WalletTx {
        account_id: 0,
        txid,
        expiry_h,
        h: block_h,
        part_flags: TxParts::FULL_TX,
        parts: [t, s],
        memo_count,
        memo,
        magic_memo: false,
        is_coinbase,
        status,
        // Keep the staking action only if this wallet built the tx: it spent our coin or note, or our
        // OVK opens one of its outputs (a claim's change). A tx that only pays us is not ours (#295).
        staking_action: tx.staking_action().filter(|_| t.spent_note_count > 0 || s.spent_note_count > 0 || s.sent_note_count > 0),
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
        ..*tx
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
    let seed = SecretVec::new(seed64[..32].to_vec());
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

/// Builds the GUI's memo send: a normal memo on the payment's note, or a magic memo with an optional payment.
fn send_gui_memo<P: Parameters>(
    wallet: &mut ManualWallet, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>,
    usk: &UnifiedSpendingKey, orchard_tree: &OrchardShardTree, address: Option<&UnifiedAddress>, amount: Zatoshis, text: &str, kind: MemoKind,
    padding: MemoPadding,
) -> Result<(), String> {
    let to = address.and_then(|ua| ua.orchard().copied());
    match kind {
        MemoKind::Normal => {
            let to = to.ok_or("A normal memo needs a recipient address.")?;
            let memo = MemoBytes::from_bytes(text.as_bytes()).map_err(|_| format!("A normal memo holds at most {NORMAL_MEMO_BYTES} bytes."))?;
            wallet.send_ironwood_to_ironwood_zats(network, tx, client, usk, amount.into_u64(), orchard_tree, to, memo)
        }
        MemoKind::MagicPublic | MemoKind::MagicEncrypted => {
            let content = MagicMemoContent::Text(text.to_owned());
            let memo = if kind == MemoKind::MagicEncrypted {
                let to = to.ok_or("An encrypted magic memo needs a recipient address.")?;
                let ovk = PreparedKeys::from_ufvk_all(&wallet.accounts[0].ufvk).orchard_ovk.ok_or("The wallet has no outgoing viewing key.")?;
                MagicMemo::encrypted(&content, to, ovk)
            } else {
                // The outputs are useless to whoever receives them, so our own address is as good as any.
                let (_t_addr, _p2sh, ua) = addrs_from_account(&wallet.accounts[0], 0).ok_or("The wallet has no address.")?;
                MagicMemo::public(&content, *ua.orchard().ok_or("The wallet has no Ironwood address.")?)
            }.ok_or("The memo does not fit in a magic memo.")?;
            let payment = to.filter(|_| amount > Zatoshis::ZERO).map(|to| (to, amount));
            // The plan the Send dialog showed, from the notes the builder will pick.
            let plan = plan_memo_send(&wallet.ironwood_values(), text, kind, padding, payment.map_or(0, |(_, zats)| zats.into_u64()))?;
            if let Some(why) = too_big_for_block(&plan).or(plan.unfunded).or(plan.unplaceable) { return Err(why); }
            let filler_n = plan.actions.iter().filter(|&&role| role == ActionRole::Filler).count();
            let memo = memo.with_filler(filler_n);
            wallet.send_with_magic_memo(network, tx, client, usk, orchard_tree, payment, memo)
        }
    }
}

/// Experimental: records the magic memo carried by a compact tx's Ironwood actions, if they carry a public text one
/// or one encrypted to an address of the scanning wallet `wallet_name`. Everything comes from the compact actions;
/// the full transaction is never fetched.
fn note_magic_memo(block_h: BlockHeight, txid: &TxId, tx: &CompactTx, keys: &PreparedKeys, wallet_name: &'static str) {
    if tx.ironwood_actions.is_empty() { return; }
    let views: Vec<magic_memo::ActionView<'_>> = tx.ironwood_actions.iter()
        .map(|action| magic_memo::ActionView::new(&action.nullifier, &action.cmx, &action.ephemeral_key, &action.ciphertext))
        .collect();

    // Public: every wallet sees it; record it once. MEMO at a fixed place in a random ciphertext has
    // probability 2^-32 per action, and random bytes are almost never text.
    let public = magic_memo::decode_public(&views).filter(|read| matches!(read.content(), MagicMemoContent::Text(_)));
    let (read, decrypted_by) = if let Some(read) = public {
        if MAGIC_MEMOS_SEEN.lock().unwrap().iter().any(|m| m.txid == *txid) { return; }
        (read, None)
    } else {
        if !MAGIC_MEMO_DECRYPT.load(std::sync::atomic::Ordering::Relaxed) { return; }
        // Encrypted: about one key agreement per action, as the note trial decryption that follows costs. Memos to
        // any address in the table are found; this wallet hands out only its default one (diversifier index 0).
        let (Some(ivk), Some(fvk)) = (&keys.orchard_ivk, &keys.orchard_fvk) else { return; };
        if MAGIC_MEMOS_SEEN.lock().unwrap().iter().any(|m| m.txid == *txid && m.decrypted_by == Some(wallet_name)) { return; }
        let recipients = MagicMemoRecipients::new([fvk.address_at(0u32, orchard::keys::Scope::External)]);
        let Some((read, _address)) = magic_memo::decrypt_with_ivk(ivk, &recipients, &views) else { return; };
        (read, Some(wallet_name))
    };
    let (plan, first_action_i) = (*read.plan(), read.first_action_i());
    let content = read.into_content();

    let how = decrypted_by.map_or("public".to_owned(), |name| format!("decrypted by {name} wallet"));
    match &content {
        MagicMemoContent::Text(text) => println!("************** MAGIC MEMO at {block_h:?} in {txid} ({how}, {} bytes): \"{text}\"", text.len()),
        other => println!("************** MAGIC MEMO at {block_h:?} in {txid} ({how}, {} bytes, not text): {other:?}", other.to_bytes().len()),
    }
    MAGIC_MEMOS_SEEN.lock().unwrap().push(SeenMagicMemo{ h: block_h, txid: *txid, content, decrypted_by, plan, first_action_i, tx_actions_n: views.len(), sent: false });
}

/// NOTE: this *must* only be called in sequential order without gaps (including after reorg/truncate)
fn read_compact_tx(wallet: &mut ManualWallet, account_i: usize, keys: &PreparedKeys, block_h: BlockHeight, tx: &CompactTx, next_orchard_pos: &mut u64, insert_i: &mut usize, orchard_tree: &mut OrchardShardTree) -> (TxId, bool/*ours*/, bool/*ok*/) {
    let txid = TxId::from_bytes(<[u8;32]>::try_from(&tx.txid[..]).expect("successfully converted above"));

    let mut shielded_part = WalletTxPart::ZERO;

    // Ironwood-native: our notes live in the Ironwood bundle (see the build config).
    note_magic_memo(block_h, &txid, tx, keys, wallet.name);

    for orchard_action in &tx.ironwood_actions {
        let action = match OrchardCompactAction::try_from(orchard_action) {
            Ok(v) => v,
            Err(err) => {
                // TODO: we can't keep position updated if we fail here
                // TODO: should we fail validation for the entire block above if we can't do this?
                println!("couldn't convert CompactOrchardAction to orchard::CompactAction: {err:?}");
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
            if DUMP_TREES {
                println!("new orchard root at {:?} tree size={:02} {:?}", block_h, shard_tree_size(orchard_tree), shard_tree_root(orchard_tree));
            }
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
            println!("invalid addition in orchard action");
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
            magic_memo: false,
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


/// Bonded positions (bond, target finalizer, zats) and unbonding positions (bond, zats), from
/// the staking actions recorded on `txs`.
fn stake_positions(txs: &[WalletTx]) -> (Vec<(ScanBond, PubKeyID, u64)>, Vec<(ScanBond, u64, u32)>) {
    let mut stake_positions_bonded: Vec<(ScanBond, PubKeyID, u64)> = Vec::new();
    let mut stake_positions_unbonded: Vec<(ScanBond, u64, u32)> = Vec::new();
    // Two passes, creates first: txs are sorted by (height, discovery), so an
    // unbond can be iterated before its same-height create; a single pass then
    // mints a value-unknown placeholder that coexists with (and double-counts)
    // the real bond once the create is reached.
    for tx in txs {
        if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
        // Create and Convert both mint a bond we own
        let Some(action) = tx.staking_action.as_ref() else { continue; };
        if let Some((target_finalizer, amount_zats, _salt)) = action.bond_terms() {
            stake_positions_bonded.push((ScanBond {
                pk: action.unique_pubkey(),
                initial_val: amount_zats,
                create_height: tx.h.0,
                create_txid: tx.txid,
            }, target_finalizer, amount_zats));
        }
    }
    for tx in txs {
        if !(tx.is_on_bc() && tx.h.is_in_block()) { continue; }
        match tx.staking_action.as_ref() {
            Some(&StakingAction::RetargetDelegationBond { unique_pubkey, to_finalizer, .. }) => {
                if let Some((_bond, finalizer, _latest_zats)) = stake_positions_bonded.iter_mut().find(|(bond, _, _)| bond.pk == unique_pubkey) {
                    *finalizer = to_finalizer.pub_key;
                }
            }
            Some(&StakingAction::BeginDelegationUnbonding { unique_pubkey, .. }) => {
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
            Some(&StakingAction::WithdrawDelegationBond { unique_pubkey, .. }) => {
                if let Some(existing_i) = stake_positions_unbonded.iter().position(|(bond, _, _)| bond.pk == unique_pubkey) {
                    stake_positions_unbonded.remove(existing_i);
                }
            }
            _ => {}
        }
    }
    (stake_positions_bonded, stake_positions_unbonded)
}

pub async fn wallet_main(wallet_state: Arc<Mutex<WalletState>>) {
    fn wallet_from_usk<P: Parameters + 'static>(params: P, name: &'static str, usk: &UnifiedSpendingKey) -> (ManualWallet, ManualAccount) {
        // TODO: skip this by changing API slightly
        let account_id = zip32::AccountId::try_from(0).unwrap();

        let account = ManualAccount {
            ufvk: usk.to_unified_full_viewing_key(),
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

    let global_seed = loop {
        if let Some(global_seed) = *GLOBAL_SEED.lock().unwrap() {
            break global_seed;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    };

    let network = &TEST_NETWORK;

    *FAUCET_REQUEST.lock().unwrap() = Some(FaucetRequestClosure(Arc::new(|ua_str: String| -> Result<u64, String> {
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
                println!("Faucet Q error: got None result where there should be valid data");
            }
        }

        let i = q.write_o as usize % q.data.len();
        q.write_o += 1;
        q.data[i] = Some(orchard_addr.clone());

        Ok(FAUCET_VALUE)
    })));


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
        miner_wallet.strms.push(ManualStream{ account_id: 0, sync_h: BlockHeight(0), t_addr: miner_t_addr });
        if TEST_P2SH {
            miner_wallet.strms.push(ManualStream{ account_id: 0, sync_h: BlockHeight(0), t_addr: miner_p2sh });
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
    println!("*************************");
    println!("MINER WALLET T-ADDRESS: {}", miner_t_address.encode(network));
    println!("MINER WALLET P2SH:      {}", p2sh_from_p2pkh(&miner_t_address).0.encode(network));
    println!("MINER WALLET ADDRESS:   {}", miner_ua_str);
    println!("USER WALLET T-ADDRESS:  {}", user_t_address.encode(network));
    println!("USER WALLET P2SH:       {}", p2sh_from_p2pkh(&user_t_address).0.encode(network));
    println!("USER WALLET ADDRESS:    {}", user_ua_str);
    println!("*************************");

    {
        let mut state = wallet_state.lock().unwrap();
        state.user_recv_ua = user_ua_str.clone();
        state.user_seed_mnemonic = user_mnemonic.to_string();
        state.user_ufvk = user_account.ufvk.encode(network);
        *USER_UFVK_STRING.lock().unwrap() = Some(state.user_ufvk.clone());
    }


    println!("waiting for lightwallet_server to be ready...");
    wait_for_lightwalletd().await;
    //////////////////////////////////////////////////////////////////////////////////

    // TODO: use tenderlink types & printing routines
    let mut lightwalletd_port = 0;
    loop {
        lightwalletd_port = *wallet_main_lightwalletd_port.lock().unwrap();
        if lightwalletd_port != 0 { break; }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // @todo(judah): investigate why requests get randomly dropped in a strange way:
    // transport error, service not ready, etc.
    let endpoint = Channel::from_shared(format!("http://localhost:{}", lightwalletd_port)).unwrap()
        .connect_timeout(LIGHTWALLET_RPC_TIMEOUT);
    let mut client = loop {
        // Include the whole connection attempt, not just opening its TCP socket.
        if let Ok(Ok(channel)) = tokio::time::timeout(LIGHTWALLET_RPC_TIMEOUT, endpoint.connect()).await {
            break CompactTxStreamerClient::new(channel);
        }

        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    };

    if TEST_FAUCET {
        println!("faucet: {:?}", lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await);
        println!("faucet: {:?}", lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: "arosienarsoienaroisetn".to_owned() })).await);
        println!("faucet: {:?}", lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await);
        FAUCET_Q.lock().unwrap().read_o += 1; // fake read
        println!("faucet: {:?}", lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await);
    }

    const MAX_BLOCKS_TO_DOWNLOAD_AT_TIME: u64 = 1024;

    // NOTE: current model is to reorg this many blocks back
    // @Todo: checkpoint batching and rounded reorg rewinds. The meeting notes proposed
    // checkpoints every 8 or 16 blocks and rounding a reorg target down to the nearest
    // checkpoint; a later alternative considered 16/32 blocks and always syncing from the
    // start of one. Choose and document the interval before replacing per-block checkpoints.
    const REWIND_DISTANCE: u64 = (MAX_BLOCK_REORG_HEIGHT as u64 + 1); // must exceed max reorg height

    const T_ADDR_RECHECK_WINDOW: u64 = REWIND_DISTANCE;

    let mut stupid_thing_because_judah_is_tired_and_wants_this_to_work_properly = Vec::<TxId>::new();

    let genesis_hash = loop {
        match lightwallet_rpc(client.get_block(BlockId { height: 0, hash: Vec::new() })).await {
            Ok(block) => { break <[u8;32]>::try_from(&block.into_inner().hash[..]).unwrap() },
            Err(err) => { print!("failed to get genesis block") },
        }
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
    };

    let mut roster: Vec<RosterMember> = Vec::new();
    let mut pow_cache = PoWCache::new(0, genesis_hash);
    // NOTE: checkpoints allow us to reset the tree after a reorg & also create spend anchors.
    // Retention must exceed the deepest reorg rewind.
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
                                    println!("MEMPOOL ERROR: can't send message to channel: {err:?}");
                                    break;
                                }
                            }
                            Ok(None) => {
                                // println!("MEMPOOL: no more messages (will reconnect shortly)");
                                break;
                            }
                            Err(err) => {
                                println!("MEMPOOL: failed to get message tx: {err:?} (will reconnect shortly)");
                                break; // we can still update with the blocks we got, we don't need to fully reset
                            }
                        }
                    }
                }

                Err(err) => {
                    println!("MEMPOOL stream connection error: {err:?}");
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
            println!("faucet: {:?}", lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: user_ua_str.clone() })).await);
            println!("faucet: {:?}", lightwallet_rpc(client.request_faucet_donation(FaucetRequest{ address: miner_ua_str.clone() })).await);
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
                println!("****** FORCING {REWIND_DISTANCE}-block rewind at scan front {} (debug)", pow_cache.next_tip_h - 1);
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
                Err(err) => println!("Get roster error: {err:?}"),
                Ok(res) => {
                    let roster_bytes = res.into_inner().data;
                    match decode_roster_bytes(&roster_bytes) {
                        Ok(new_roster) => {
                            for member in &new_roster {
                                let voting_power_check: u64 = member.txids.iter().map(|txid| txid.zats).sum();
                                if member.voting_power != voting_power_check && DUMP_ROSTER {
                                    println!("******* RECEIVED ROSTER VOTING POWER INACCURATE: {} vs {}", member.voting_power, voting_power_check);
                                }
                            }
                            roster = new_roster;
                        }
                        Err(err) => println!("******* ROSTER DESERIALIZE ERROR: {err:?}"),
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
                    if DUMP_ROSTER { println!("*********** WALLET ROSTER: {wallet_roster:?}"); }
                    wallet_state.lock().unwrap().roster = wallet_roster;
                }
            }
            if DUMP_ROSTER { println!("*********** ROSTER: {roster:?}"); }


            // NETWORK TIP HEIGHT
            // NOTE: I think this is only needed for telling the user how sync'd we are?
            match lightd_res {
                Ok(info) => {
                    let info = info.into_inner();
                    let h = info.block_height;
                    let Ok(network_tip_h) = <u32>::try_from(h) else {
                        println!("lightd network tip height not representable in 32 bits: {h}");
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
                            Some((node_branch, wallet_branch)) => println!("CONSENSUS BRANCH MISMATCH at height {network_tip_h}: node {node_branch:08x}, wallet {wallet_branch:08x}; refusing to build transactions"),
                            None => println!("consensus branch IDs of node and wallet agree again at height {network_tip_h}"),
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
                    println!("Failed to get lightd info: {err:?}");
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
                        println!("Failed to get tree state: {err:?}");
                        continue 'outer_sync;
                    }
                };

                match tree_state.to_chain_state() {
                    Ok(chain_state) => chain_state,
                    Err(err) => {
                        println!("Failed to convert tree state to chain state at {req_start_h:?}: {err:?}");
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
                                        println!("get transaction: {err:?}");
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
            let mut new_blocks: Vec<CompactBlock> = Vec::new();
            match block_range_res {
                Ok(blocks) => {
                    let mut block_stream = blocks.into_inner();
                    loop {
                        match next_stream_message(&mut block_stream).await { // TODO: bulk await these?
                            Ok(Some(block)) => {
                                new_blocks.push(block)
                            }
                            Ok(None) => break,
                            Err(err) => {
                                if err.code() != tonic::Code::OutOfRange {
                                    println!("Failed to get block: {err:?}");
                                }
                                break; // we can still update with the blocks we got, we don't need to fully reset
                            }
                        }
                    }
                }
                Err(err) => {
                    println!("Failed to get block range: {err:?}");
                    continue 'outer_sync;
                }
            };

            // COMPACT BLOCKS - VALIDATE & CACHE
            let mut sync_from_i = None;
            if new_blocks.len() > 0 {
                // TODO: max of this & finalised height
                let mut first_new_block_i = 0;
                {
                    let i = 0;
                    // NOTE: here we always truncate back to the first block in a range that overlaps ours
                    // ALT: loop over the range to find the discontiguity. The downside of this is that
                    // we'd need to be serially dependent on requesting the tree state at that point,
                    // and that also provides another race condition for out-of-sync data.
                    // TODO: determine whether we actually need tree/chain state (commitment trees etc) for syncing
                    // for i in 0..new_blocks.len()
                    let Ok(prev_hash) = <[u8;32]>::try_from(&new_blocks[i].prev_hash[..]) else {
                        println!("invalid prev_hash for compact block at height {}: {} bytes, {:02x?}", new_blocks[i].height, new_blocks[i].prev_hash.len(), new_blocks[i].prev_hash);
                        continue 'outer_sync;
                    };

                    let expected_prev_hash = pow_cache.hash_at_h(new_blocks[i].height-1);
                    if i == 0 {
                        let mut needs_resync = false;
                        if prev_hash != prev_tip_chain_state.block_hash().0 {
                            println!("non-atomic API meant block range & chain-state are torn reads: {} vs {}", zcash_primitives::block::BlockHash(prev_hash), prev_tip_chain_state.block_hash());
                            needs_resync = true;
                        }
                        if Some(prev_hash) != expected_prev_hash {
                            if DUMP_SYNC { println!("reorg occurred before height {}; hash mismatch {prev_hash:?} vs {expected_prev_hash:?}", new_blocks[0].height); }
                            needs_resync = true;
                        }
                        if needs_resync {
                            if DUMP_SYNC { println!("hit discontinuity; handling reorg!"); }
                            req_start_h = req_start_h.saturating_sub(REWIND_DISTANCE);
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


                for block_i in first_new_block_i..new_blocks.len() {
                    // TODO: more data validation?
                    let mut data_is_invalid = false;
                    let hash = if let Ok(hash) = <[u8;32]>::try_from(&new_blocks[block_i].hash[..]) {
                        hash
                    } else {
                        println!("invalid hash for compact block at height {}: {} bytes, {:02x?}", new_blocks[block_i].height, new_blocks[block_i].hash.len(), new_blocks[block_i].hash);
                        data_is_invalid = true;
                        [0;32]
                    };
                    if <u32>::try_from(new_blocks[block_i].height).is_err() {
                        println!("block height cannot be stored in 32 bits: {}", new_blocks[block_i].height);
                        data_is_invalid = true;
                    }
                    for tx in &new_blocks[block_i].vtx {
                        if <[u8;32]>::try_from(&new_blocks[block_i].hash[..]).is_err() {
                            // TODO: are TxIds LE or BE?
                            println!("invalid hash for compact tx at height {}: {:?}", new_blocks[block_i].height, tx.txid);
                            data_is_invalid = true;
                            break;
                        }
                    }
                    let new_tip_h = new_blocks[block_i].height;
                    let cached_prev_hash = pow_cache.hash_at_h(new_tip_h-1);
                    let pre_new_tip_hash = <[u8;32]>::try_from(&new_blocks[block_i].prev_hash[..]).unwrap();
                    // println!("pushing {} at {new_tip_h}, prev hash {pre_new_tip_hash:?} vs cached prev {cached_prev_hash:?}", zcash_primitives::block::BlockHash(hash));
                    if let Some(cached_prev_hash) = cached_prev_hash {
                        if (cached_prev_hash != pre_new_tip_hash) {
                            // NOTE: there appears to be no guarantee of atomicity within range, e.g.:
                            // request       v--------v
                            // original #######################
                            // reorg    ###--------------------------
                            // switch at       |
                            // invalid res   ##--------
                            // valid 1       ##########
                            // valid 2       ----------
                            if DUMP_SYNC { println!("reorg occurred in the middle of the returned blocks, caching up to the reorg, then we'll update to the other chain on the next iteration"); }
                            data_is_invalid = true;
                        }
                    }

                    if data_is_invalid {
                        new_blocks.truncate(block_i);
                        break;
                    }

                    pow_cache.push_new_tip(new_tip_h, hash);
                    // TODO: if this changes we need to skip to the equivalent on the transparent txs
                    sync_from_i = Some(first_new_block_i);
                }
            }

            if sync_from_i.is_none() {
                // println!("nothing to sync");
                break (Vec::new(), Vec::new(), None, req_rng, ChainState::empty(LRZBlockHeight::from_u32(0), zcash_primitives::block::BlockHash([0; 32])));
            }
            if DUMP_SYNC { println!("downloaded compact blocks {}-{}", new_blocks.first().unwrap().height, new_blocks.last().unwrap().height); }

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
                            println!("Downloading t txs in {}-{} for {wallet_i}.{strm_i}/{t_addr_str}", t_req_rng.0, t_req_rng.1);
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
                                            println!("failed to get transparent tx: {err:?}");
                                            // NOTE: this is overly conservative
                                            t_failed_at_h = Some(new_raw_t_txs.last().map_or(0, |tx| tx.height+1));
                                        }
                                        break; // we can still update with the txs we got, we don't need to fully reset
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            println!("Failed to get block range: {err:?}");
                            continue 'strms_t_sync;
                        }
                    };
                    if new_raw_t_txs.len() > 0 {
                        if DUMP_SYNC { println!("downloaded transparent txs for {} at heights {}-{} (fail: {:?})", t_addr_str, min_t_h, max_t_h, t_failed_at_h); }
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
                                if DUMP_SYNC { println!("found sidechain transparent tx that we don't have height for, skipping..."); }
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
                                println!("failed to read transparent tx at height {h}");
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
            //     if DUMP_SYNC { println!("truncating compact blocks to match transparent at {h}"); }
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
        if let Some(start_block_i) = sync_from_i {
            // the regime is basically "always reorg", but that's often a no-op
            // truncate wallet for everything below height
            let sync_start_h = <u32>::try_from(new_blocks[start_block_i].height).expect("successfully converted above");
            let block_h = BlockHeight(sync_start_h);
            let last_block_h = block_h.sat_sub(1);

            match orchard_tree.truncate_to_checkpoint(&last_block_h) { // N.B. checkpoints are at the *end* of their block
                Ok(true) => (),
                res => println!("****** WALLET TREE DESYNC: truncate_to_checkpoint({last_block_h}) = {res:?} with tree size {}; the rewind passed checkpoint retention, so spends will be invalid until restart", shard_tree_size(&orchard_tree)),
            }

            for (wallet_i, wallet) in [&mut miner_wallet, &mut user_wallet].into_iter().enumerate() {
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
                    tx.status = TxStatus::SoftFail(tx.h);
                    tx.h = last_block_h;
                    wallet.tx_h_map.insert(tx.txid, tx.h);
                }
                // skipped entries keep heights >= block_h while the rest dropped to
                // last_block_h; restore the h order the position lookups depend on
                wallet.txs[invalidate_from_i..].sort_by_key(|tx| tx.h);
            }
        }

        // Cross-check our commitment tree against the node's own, at the height just
        // before the downloaded range. Silent while healthy; prints every iteration once
        // the tree has diverged (e.g. after a rewind deeper than checkpoint retention).
        if sync_from_i.is_some() {
            let check_h = req_rng.0.saturating_sub(1);
            if (u32::from(prev_tip_chain_state.block_height()) as u64) == check_h {
                if let Ok(Some(wallet_root)) = orchard_tree.root_at_checkpoint_id_caching(&BlockHeight(check_h as u32)) {
                    let node_root = prev_tip_chain_state.final_orchard_tree().root();
                    if wallet_root.to_bytes() != node_root.to_bytes() {
                        println!("****** WALLET TREE ROOT MISMATCH at {check_h}: wallet {wallet_root:?} vs node {node_root:?} (tree size {})",
                            shard_tree_size(&orchard_tree));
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
                if DUMP_SYNC {
                    println!("got mempool tx with tip height: {} vs chain tip {}", raw_tx.height, wallets[0].chain_tip_h.0);
                }
                // NOTE: expected LRZ height different from abstract mempool height
                match Transaction::read(&raw_tx.data[..], BranchId::for_height(network, LRZBlockHeight::from_u32(network_tip_h.0 + 1))) {
                    Err(err) => {
                        println!("invalid mempool tx: {err:?}");
                        // NOTE: as mempool txs are not sequenced, it seems reasonable to just ignore
                        // invalid ones without skipping the rest
                    }
                    Ok(tx) => {
                        for i in 0..2 {
                            read_full_tx(wallets[i], 0, &keys[i], BlockHeight::MEMPOOL, &tx, insert_idxs[i], TxStatus::OnBc);
                        }
                    }
                }
            }
        }


        //-- ADD/REVALIDATE SHIELDED TXS FROM NEW BLOCKS -- CANONICAL "SPINE"
        if let Some(start_block_i) = sync_from_i {
            let sync_start_h = <u32>::try_from(new_blocks[start_block_i].height).expect("successfully converted above");
            if DUMP_SYNC {
                println!("cache at {}, new blocks: {}-{}; updating wallets...",
                    pow_cache.next_tip_h-1, new_blocks.first().unwrap().height, new_blocks.last().unwrap().height);
            }

            let rng_start_orchard_tree_size = shard_tree_size(&orchard_tree);

            for (wallet_i, wallet) in [&mut miner_wallet, &mut user_wallet].into_iter().enumerate() {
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
                    } else if wallet_i == 0 {
                        // Only the first wallet scanned appends leaves. By the time the later ones
                        // walk the same blocks the tree already holds the whole range, so being
                        // unequal here is normal for them and means nothing. On the appending pass
                        // the scan position and the tree size advance in step, so being unequal
                        // means the tree holds leaves this scan did not put there. That block then
                        // gets no checkpoint, checkpoint ids stop being consecutive, and a reorg
                        // rewind can no longer find the exact id it truncates to.
                        println!("****** WALLET TREE DESYNC: no checkpoint at {block_h}; scan is at position {next_orchard_pos} but tree size is {}; the rewind target may not exist, so spends will be invalid until restart", shard_tree_size(&orchard_tree));
                    }
                }
            }
        }


        //-- READ ANY DOWNLOADED FULL TXS
        if in_flight_tx_requests.len() > 0 {
            if DUMP_SYNC { println!("before reading, there are {} in flight tx downloads", in_flight_tx_requests.len()); }
            let wallets = [&mut miner_wallet, &mut user_wallet];
            while let Some(tx_completion) = in_flight_tx_join_set.try_join_next() {
                let (txid, wallet_i, dl_result): (TxId, usize, Option<RawTransaction>) = match tx_completion {
                    Ok(v) => v,
                    Err(err) => {
                        println!("tx completion join error: {err:?}");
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
                if DUMP_SYNC { println!("download finished for {txid:?}"); }
                in_flight_tx_requests.remove(&txid);
                if let (Some(raw_tx), Some(existing_tx_i)) = (dl_result, tx_position(&wallets[wallet_i], &txid)) {
                    let existing_tx = &wallets[wallet_i].txs[existing_tx_i];

                    let found_h = match bc_h_from_raw_tx_h(raw_tx.height) {
                        Some(None) => existing_tx.h, // on sidechain: use previously-spec'd height
                        Some(Some(h)) => {
                            if h != existing_tx.h {
                                println!("requested tx {txid:?} has moved from {:?} to {h:?}", existing_tx.h);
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
                            println!("failed to read tx at height {:?}/{found_h:?}/{lrz_h:?}", existing_tx.h);
                            continue;
                        }
                    };

                    if DUMP_SYNC { println!("reading downloaded full tx for {txid:?}"); }
                    let keys = PreparedKeys::from_ufvk_all(&wallets[wallet_i].accounts[0].ufvk);

                    // read at the height the node reports, not the stale one we requested at:
                    // a mempool-requested tx that has since been mined must land at its block
                    read_full_tx(wallets[wallet_i], 0, &keys, found_h, &tx, &mut 0, existing_tx.status);
                }
            }
            if DUMP_SYNC { println!("after  reading, there are {} in flight tx downloads", in_flight_tx_requests.len()); }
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
                println!("{} wallet: tx {txid} expired unmined at {expiry_h}", wallet.name);
                let mut tx = wallet.txs[tx_i];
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
                Ok(resp) if resp.get_ref().error_code == 0 => println!("{name} wallet: resent tx {txid}, which a reorg dropped"),
                Ok(resp) => println!("{name} wallet: the node refused tx {txid}, which a reorg dropped: {}", resp.get_ref().error_message),
                Err(status) => println!("{name} wallet: failed to resend tx {txid}, which a reorg dropped: {status}"),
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
            if DUMP_NOTES {
                // println!("miner unspent UTXOs {:#?}", NL(&*miner_wallet.accounts[0].utxos));
                // println!("miner spent   UTXOs {:#?}", NL(&*miner_wallet.accounts[0].stxos));
                println!("miner unspent notes {:#?}", NL(&*miner_wallet.accounts[0].unspent_orchard_notes));
                println!("miner spent   notes {:#?}", NL(&*miner_wallet.accounts[0].spent_orchard_notes));
                println!("user  unspent notes {:#?}", NL(&*user_wallet.accounts[0].unspent_orchard_notes));
                println!("user  spent   notes {:#?}", NL(&*user_wallet.accounts[0].spent_orchard_notes));
            }

            let mut miner_unshielded_funds = 0;
            let mut miner_shielded_pending_funds = 0;
            let mut miner_shielded_spendable_funds = 0;
            for txo in &miner_wallet.accounts[0].utxos {
                miner_unshielded_funds += txo.value.into_u64();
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
            for txo in &user_wallet.accounts[0].utxos {
                user_unshielded_funds += txo.value.into_u64();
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

            let mut user_txs = user_wallet.txs.clone();
            let mut miner_txs = miner_wallet.txs.clone();
            attach_magic_memos(&mut user_txs, user_wallet.name);
            attach_magic_memos(&mut miner_txs, miner_wallet.name);

            let (mut stake_positions_bonded, mut stake_positions_unbonded) = stake_positions(&user_wallet.txs);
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
            user_wallet.care_about_bonds = stake_positions_bonded.iter().map(|(bond, _, _)| bond.pk).chain(stake_positions_unbonded.iter().map(|(bond, _, _)| bond.pk)).collect();

            // Publish the latest positions snapshot for the wallet_staking_positions RPC:
            // active bonds grouped by target finalizer, withdrawable bonds as a flat list.
            {
                let mut active: BTreeMap<PubKeyID, Vec<(ScanBond, u64)>> = BTreeMap::new();
                for (bond, finalizer, latest) in &stake_positions_bonded {
                    active.entry(*finalizer).or_default().push((bond.clone(), *latest));
                }
                let withdrawable = stake_positions_unbonded.iter()
                    // don't serialize placeholders: latest still unknown, or initial never
                    // learned (seen_bond_values can correct latest but not initial)
                    .filter(|(bond, latest_zats, _)| *latest_zats != u64::MAX && bond.initial_val != u64::MAX)
                    .map(|(bond, latest_zats, _)| (bond.clone(), *latest_zats))
                    .collect();
                *STAKING_POSITIONS.lock().unwrap() = (active, withdrawable);
            }

            // is_in_progress() covers the whole SENT..=PROPOSED range (the stage constants
            // *descend* with progress, so a `>= PROPOSED` bound would admit only PROPOSED)
            fn push_if_proposed_tx(arr: &mut[WalletTx], n: &mut usize, proposed: &ProposedTx) -> bool {
                if proposed.is_in_progress() {
                    // TODO: ordering by sequence number?
                    arr[*n] = proposed.tx;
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
            *SPENDABLE_FUNDS.lock().unwrap() = Some(zcash_primitives::bft::WalletSpendableFunds {
                address: user_ua.encode(network),
                spendable_zats: eligible_balance,
                max_send_zats: max_ironwood_amount(&funding_values, false),
                max_stake_zats: max_ironwood_amount(&funding_values, true),
                eligible_note_count: spend_order(&funding_values).len(),
                max_notes_per_tx: MAX_IRONWOOD_SPENDS,
                pending_zats: user_shielded_pending_funds,
                committed_zats: user_shielded_committed_funds,
                unshielded_zats: user_unshielded_funds,
                tip_height: user_wallet.chain_tip_h.0,
            });

            let magic_memos = seen_memo_views();

            // DO NOT DO ANY WORK AFTER THIS LOCK IS TAKEN
            let mut lock = wallet_state.lock().unwrap();
            lock.funding_values = funding_values;
            if let Some((waiting, status)) = merge_update {
                lock.waiting_for_merge = waiting;
                lock.merge_status = status;
            }
            lock.magic_memos = magic_memos;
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
            lock.miner_shielded_pending_funds = miner_shielded_pending_funds;
            lock.miner_shielded_spendable_funds = miner_shielded_spendable_funds;
            lock.miner_seen_h = miner_wallet.chain_tip_h.0;

            lock.user_unshielded_funds = user_unshielded_funds;
            lock.user_shielded_pending_funds = user_shielded_pending_funds;
            lock.user_shielded_spendable_funds = user_shielded_spendable_funds;

            lock.stake_positions_bonded = stake_positions_bonded;
            lock.stake_positions_unbonded = stake_positions_unbonded;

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
            if failed_shield_utxos != Some(utxo_state) {
                let memo = MemoBytes::from_bytes("shielding notes".as_bytes()).unwrap();
                let ok = miner_wallet.shield_transparent_zats(network, &mut proposed_miner_shield, &mut client, &miner_usk, 1000000000, &orchard_tree, memo).is_ok();
                if DUMP_TX_BUILD { println!("Try miner shield {ok:?}"); }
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
                        if DUMP_TX_BUILD { println!("Try user shield {ok:?}"); }
                        failed_user_shield_utxos = if ok { None } else { Some(utxo_state) };
                    }
                }
            }
            faucet_shield_cooldown_instant = Instant::now();

            // also inspect bonds
            for bond_key in &user_wallet.care_about_bonds {
                match lightwallet_rpc(client.get_bond_info(zcash_client_backend::proto::service::BondInfoRequest { bond_key: bond_key.0.to_vec(), })).await {
                    Ok(response) => {
                        let info = response.into_inner();
                        user_wallet.seen_bond_values.insert(*bond_key, info.amount);
                        if let Ok(bond_txid) = <[u8; 32]>::try_from(info.version.as_slice()) {
                            user_wallet.seen_bond_txids.insert(*bond_key, TxId::from_bytes(bond_txid));
                        }
                    }
                    Err(e) => {
                        println!("Failed to get bond info: {:?}", e);
                    }
                };
            }
        }

        if AUTO_SPEND {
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

        if let Some(sender) = take_ready_staged_merge_notes(proposed_merge.is_in_progress(), merge_txid.is_some(), proposed_user_shield.is_in_progress()) {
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

        if rpc_stake.is_none() && !proposed_user_shield.is_in_progress() {
            let staged_action = take_staged_staking_action();
            if let Some((request, sender)) = staged_action {
                let mut tx = ProposedTx::EMPTY;
                let res = match request {
                    StakingActionRequest::CreateNewDelegationBond{ amount_zats, target_finalizer } =>
                        user_wallet.stake_ironwood_to_finalizer(network, &mut tx, &mut client, &user_usk, amount_zats, &orchard_tree, target_finalizer),
                    StakingActionRequest::RetargetDelegationBond{ bond_key, target_finalizer } =>
                        user_wallet.retarget_bond_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, bond_key, target_finalizer),
                    StakingActionRequest::BeginDelegationUnbonding{ bond_key } =>
                        user_wallet.begin_unbonding_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, bond_key),
                    StakingActionRequest::WithdrawDelegationBond{ bond_key  } =>
                        user_wallet.claim_bond_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, bond_key).await,
                    StakingActionRequest::ConvertFinalizerRewardToDelegationBond{ amount_zats, finalizer_key_seed } => {
                        let (finalizer_key, _) = bft::finalizer_key_from_seed(finalizer_key_seed.as_bytes());
                        user_wallet.convert_finalizer_reward_using_ironwood(network, &mut tx, &mut client, &user_usk, &orchard_tree, amount_zats, &finalizer_key)
                    }
                };

                match res {
                    Err(reason) => {
                        let _ = sender.send(Err(reason));
                    }
                    Ok(()) => {
                        println!("prepared notes for RPC-requested staking action");
                        just_init_new_tx = true;
                        rpc_stake = Some((tx, sender));
                    }
                }
            }
        }

        if rpc_send.is_none() && !proposed_user_shield.is_in_progress() {
            let staged_send = take_staged_basic_send();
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
                            println!("prepared notes for RPC-requested send of {value_zats} zats");
                            just_init_new_tx = true;
                            rpc_send = Some((tx, sender));
                        } else {
                            let _ = sender.send(Err(result.unwrap_err()));
                        }
                    }
                }
            }
        }

        // Experimental: an RPC-requested magic memo shares the RPC send slot, its double-spend tracking and its reply.
        if rpc_send.is_none() && !proposed_user_shield.is_in_progress() {
            let staged = take_staged_magic_memo();
            if let Some((text, address, sender)) = staged {
                let to = match &address {
                    None => Ok(None),
                    Some(address) => decode_send_address(address)
                        .map(|ua| Some(*ua.orchard().expect("decode_send_address only accepts addresses with an Orchard receiver")))
                        .map_err(|reason| format!("{reason}: {address}")),
                };
                let kind = if address.is_some() { MagicMemoKind::Encrypted } else { MagicMemoKind::Public };
                let text_len = text.len();
                let content = MagicMemoContent::Text(text);
                match to {
                    Err(reason) => { let _ = sender.send(Err(reason)); }
                    Ok(_) if !magic_memo::fits(&content, kind) => {
                        let _ = sender.send(Err(format!("{text_len} bytes of text do not fit in a magic memo (it stores at most {} bytes)", kind.max_stored_len())));
                    }
                    Ok(to) => {
                        let staged = StagedMagicMemo{ content, to };
                        let mut tx = ProposedTx::EMPTY;
                        match user_wallet.publish_magic_memo(network, &mut tx, &mut client, &user_usk, &orchard_tree, &staged) {
                            Ok(()) => {
                                let how = if staged.to.is_some() { "encrypted" } else { "public" };
                                println!("prepared RPC-requested {how} magic memo of {text_len} bytes of text");
                                just_init_new_tx = true;
                                rpc_send = Some((tx, sender));
                            }
                            Err(reason) => { let _ = sender.send(Err(reason)); }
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
                    println!("wallet lock retry ({retries_this_round} attempts remaining)");
                    tokio::time::sleep(tokio::time::Duration::from_millis(9)).await;
                    continue;
                } else {
                    break;
                }
            }

            let action: WalletAction = {
                let mut wallet_state = wallet_state.lock().unwrap();

                if DUMP_ACTIONS { println!("*** wallet has {:?} actions in flight", wallet_state.actions_in_flight.len()); }
                let Some(action) = wallet_state.actions_in_flight.front() else {
                    // if we're not doing anything else, process a faucet RPC request
                    if ! proposed_faucet.is_in_progress() {
                        let mut q = FAUCET_Q.lock().unwrap();
                        if DUMP_FAUCET { println!("faucet Q read_o: {}, write_o: {}", q.read_o, q.write_o); }
                        if q.len() > 0 {
                            let i = q.read_o as usize % q.data.len();
                            if DUMP_FAUCET { println!("faucet Q new element at {i}: {:?}", q.data[i]); }
                            if let Some(orchard_addr) = q.data[i] {
                                let memo = MemoBytes::from_bytes("With love from your favourite faucet... Don't spend it all at once!".as_bytes()).unwrap();
                                let ok = miner_wallet.send_ironwood_to_ironwood_zats(network, &mut proposed_faucet, &mut client, &miner_usk, FAUCET_VALUE, &orchard_tree, orchard_addr, memo).is_ok();
                                proposed_faucet.is_user_faucet = false;
                                if DUMP_ACTIONS { println!("Try RPC faucet send: {ok:?}"); }
                                just_init_new_tx |= ok;
                                q.read_o += 1;
                            } else {
                                println!("Faucet Q error: got None result where there should be valid data");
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
                    let ok = miner_wallet.send_ironwood_to_ironwood_zats(network, &mut proposed_faucet, &mut client, &miner_usk, FAUCET_VALUE, &orchard_tree, *user_ua.orchard().unwrap(), memo).is_ok();
                    proposed_faucet.is_user_faucet = true;
                    just_init_new_tx |= ok;
                    if DUMP_ACTIONS { println!("Try miner send: {ok:?}"); }
                    true // ALT ok
                }

                &WalletAction::StakeToFinalizer(amount, target_finalizer) => {
                    let ok = gui_build_result(user_wallet.stake_ironwood_to_finalizer(network, &mut proposed_stake, &mut client, &user_usk, amount.into_u64(), &orchard_tree, target_finalizer), &wallet_state, true);
                    println!("Try stake: {ok:?}");
                    just_init_new_tx |= ok;
                    ok
                }

                WalletAction::SendToAddress(address, amount) => {
                    if let Some(orchard_address) = address.orchard() {
                        let memo = MemoBytes::from_bytes("send from user wallet".as_bytes()).unwrap();
                        let ok = gui_build_result(user_wallet.send_ironwood_to_ironwood_zats(network, &mut proposed_send, &mut client, &user_usk, amount.into_u64(), &orchard_tree, *orchard_address, memo), &wallet_state, false);
                        just_init_new_tx |= ok;
                        if DUMP_ACTIONS { println!("Try user send: {ok:?}"); }
                        true // ALT ok
                    } else {
                        false
                    }
                }

                WalletAction::SendWithMemo(address, amount, text, kind, padding) => {
                    let ok = gui_build_result(send_gui_memo(&mut user_wallet, network, &mut proposed_send, &mut client, &user_usk, &orchard_tree, address.as_ref(), *amount, text, *kind, *padding), &wallet_state, false);
                    just_init_new_tx |= ok;
                    if DUMP_ACTIONS { println!("Try user memo send: {ok:?}"); }
                    true // ALT ok
                }

                &WalletAction::UnstakeFromFinalizer(bond_key) => {
                    let ok = gui_build_result(user_wallet.begin_unbonding_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, bond_key), &wallet_state, true);
                    just_init_new_tx |= ok;
                    if DUMP_ACTIONS { println!("Try unstake: {ok:?}"); }
                    ok
                }

                &WalletAction::RetargetBond(bond_key, new_target) => {
                    let ok = gui_build_result(user_wallet.retarget_bond_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, bond_key, new_target), &wallet_state, true);
                    just_init_new_tx |= ok;
                    if DUMP_ACTIONS { println!("Try retarget: {ok:?}"); }
                    ok
                }

                &WalletAction::ConvertFinalizerReward(amount) => {
                    let finalizer_key = *TENDERLINK_SIGNING_KEY.lock().unwrap();
                    let ok = match finalizer_key {
                        Some(key) => gui_build_result(user_wallet.convert_finalizer_reward_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, amount.into_u64(), &key), &wallet_state, true),
                        None => gui_build_result(Err("This node's finalizer key is unavailable.".to_string()), &wallet_state, true)
                    };
                    just_init_new_tx |= ok;
                    println!("Try convert finalizer reward: {ok:?}");
                    ok
                }

                &WalletAction::ClaimBond(bond_key) => {
                    let ok = gui_build_result(user_wallet.claim_bond_using_ironwood(network, &mut proposed_stake, &mut client, &user_usk, &orchard_tree, bond_key).await, &wallet_state, true);
                    just_init_new_tx |= ok;
                    if DUMP_ACTIONS { println!("Try withdraw stake: {ok:?}"); }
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
                println!("** Failed to process action: {:?}", &action);
            }

            wallet_state.lock().unwrap().actions_in_flight.pop_front();
        }


        //-- INCREMENTALLY SEND TXS
        // (we want to skip this slow work to send tx data to UI while this is still single-threaded to show the started tx immediately)
        if ! just_init_new_tx {
            async fn continue_proposed_tx<P: Parameters + Send + 'static>(wallet: &mut ManualWallet, network: P, tx: &mut ProposedTx, client: &mut CompactTxStreamerClient<Channel>, desc: &str, loud: bool) -> WalletTx {
                let pre_mined_h = tx.tx.h;
                match tx.tx.h {
                    BlockHeight::PROPOSED => {
                        let mut ok = false;
                        let mut build_error = "Transaction values exceed the monetary range.".to_string();
                        if let None = tx.tx.parts[0]
                            .checked_add(&tx.tx.parts[1])
                            .and_then(|a| a.checked_add(&WalletTxPart::from_staking_action(tx.tx.staking_action)))
                        {
                            println!("tx build error: total values are too large to be represented by Zatoshis");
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
                                    ..tx.tx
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
                            update_with_tx(wallet, tx.tx, &mut insert_i);
                        }
                        let result = tx.tx;

                        if loud {
                            println!("tried to build {desc}: ({ok}) was {pre_mined_h}, now {} ({:?})", tx.tx.h, tx.tx.status);
                        }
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
                            if loud {
                                println!("tried to send {desc}: ({ok}) was {pre_mined_h}, now {} ({:?})", tx.tx.h, tx.tx.status);
                            }
                        } else {
                            *tx = ProposedTx::EMPTY; // not enough info to retry; bail
                            println!("unexpectedly no tx_res ready for send");
                        }

                        let mut insert_i = 0;
                        update_insert_i(&wallet.txs, &mut insert_i, tx.tx.h);
                        update_with_tx(wallet, tx.tx, &mut insert_i);
                        let result = tx.tx;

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
            let faucet_tx = continue_proposed_tx(&mut miner_wallet, network, &mut proposed_faucet, &mut client, "faucet send",  DUMP_TX_SEND).await;
            if is_user_faucet && faucet_tx.txid != TxId::from_bytes([0;32]) {
                let user_faucet_tx = user_view_of_faucet_tx(&faucet_tx);
                let mut insert_i = 0;
                update_insert_i(&user_wallet.txs, &mut insert_i, user_faucet_tx.h);
                update_with_tx(&mut user_wallet, user_faucet_tx, &mut insert_i);
            }

            continue_proposed_tx(&mut miner_wallet, network, &mut proposed_miner_shield, &mut client, "miner shield", DUMP_TX_SEND && false).await;
            continue_proposed_tx(&mut user_wallet,  network, &mut proposed_user_shield, &mut client, "user shield",  DUMP_TX_SEND && false).await;
            let stake_was_in_progress = proposed_stake.is_in_progress();
            let send_was_in_progress = proposed_send.is_in_progress();
            let stake_progress = continue_proposed_tx(&mut user_wallet, network, &mut proposed_stake, &mut client, "stake", DUMP_TX_SEND).await;
            let send_progress = continue_proposed_tx(&mut user_wallet, network, &mut proposed_send, &mut client, "send", DUMP_TX_SEND).await;
            {
                let mut state = wallet_state.lock().unwrap();
                state.record_proposal_progress(stake_was_in_progress, true, stake_progress);
                state.record_proposal_progress(send_was_in_progress, false, send_progress);
            }

            if proposed_merge.is_in_progress() {
                let progress = continue_proposed_tx(&mut user_wallet, network, &mut proposed_merge, &mut client, "merge notes", DUMP_TX_SEND).await;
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
                let tx_progress = continue_proposed_tx(&mut user_wallet, network, &mut tx, &mut client, "rpc stake", DUMP_TX_SEND || true).await;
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
                        println!("RPC staking progress: {}, {:?}", tx_progress.h, tx.tx_res);
                        rpc_stake = Some((tx, sender))
                    }
                }
            }

            if let Some((mut tx, sender)) = rpc_send.take() {
                let tx_progress = continue_proposed_tx(&mut user_wallet, network, &mut tx, &mut client, "rpc send", DUMP_TX_SEND).await;
                match tx_progress.h {
                    _ if !tx.is_in_progress() && tx_progress.h != BlockHeight::SENT => {
                        let _ = sender.send(Err(format!("Send transaction failed: {:?}", tx_progress.status)));
                    }
                    BlockHeight::SENT => {
                        let _ = sender.send(Ok(WalletSendReply { txid: tx_progress.txid }));
                    }

                    _ => {
                        println!("RPC send progress: {}, {:?}", tx_progress.h, tx.tx_res);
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

    /// Every byte of every action of a memo's transaction is in one run, in the order the transaction or a compact
    /// block holds it, and the memo's text is all there.
    #[test]
    fn memo_layout_accounts_for_every_byte() {
        let values = vec![500_000_000; 4];
        for kind in [MemoKind::Normal, MemoKind::MagicPublic, MemoKind::MagicEncrypted] {
            for len in [1, 34, 35, 77, 78, 300, 512] {
                let text = "m".repeat(len);
                let plan = plan_memo_send(&values, &text, kind, MemoPadding::None, 10_000_000).unwrap();
                assert!(plan.unfunded.is_none());
                let mut text_bytes = 0;
                for i in 0..plan.actions.len() {
                    let full = plan.runs(i, false);
                    let compact = plan.runs(i, true);
                    assert_eq!(full.iter().map(|run| run.len).sum::<usize>(), IRONWOOD_ACTION_BYTES, "{kind:?} {len} action {i}");
                    assert_eq!(compact.iter().map(|run| run.len).sum::<usize>(), COMPACT_ACTION_BYTES, "{kind:?} {len} action {i}");
                    text_bytes += full.iter().filter(|run| run.role == ByteRole::MemoText).map(|run| run.len).sum::<usize>();
                    // Compact blocks carry a magic memo's text, and none of a normal memo's.
                    let compact_text: usize = compact.iter().filter(|run| run.role == ByteRole::MemoText).map(|run| run.len).sum();
                    if kind == MemoKind::Normal { assert_eq!(compact_text, 0); }
                }
                assert_eq!(text_bytes, len, "{kind:?} {len}");
                let first_len = if kind == MemoKind::MagicPublic { magic_memo::MAGIC_MEMO_PUBLIC_FIRST_LEN } else { magic_memo::MAGIC_MEMO_ENCRYPTED_FIRST_LEN };
                assert_eq!(plan.memo_actions_n(), if kind == MemoKind::Normal { 0 } else { plan.memo_len.saturating_sub(first_len).div_ceil(magic_memo::MAGIC_MEMO_NEXT_LEN) + 1 });
            }
        }
    }

    /// A magic memo action's data is its compact ciphertext then `epk`, so in the order the action holds them, `epk`
    /// comes first: a public memo's first action opens with the payload's tail and the tweak, then the header.
    #[test]
    fn memo_layout_holds_epk_before_the_ciphertext() {
        let layout = TxLayout::of_magic_text(&"m".repeat(200), false, 0, 3).unwrap();
        let runs = layout.runs(0, true);
        assert_eq!(runs[0], ByteRun { role: ByteRole::Ids, len: COMPACT_IDS_BYTES, encrypted: false });
        assert_eq!(runs[1], ByteRun { role: ByteRole::MemoText, len: EPK_BYTES - 1, encrypted: false });
        assert_eq!(runs[2], ByteRun { role: ByteRole::Tweak, len: 1, encrypted: false });
        assert_eq!(runs[3], ByteRun { role: ByteRole::Header, len: 2, encrypted: false });
        // Encrypted, the genuine key agreement is the first action's `epk`, and all else is random to others.
        let layout = TxLayout::of_magic_text("short", true, 1, 2).unwrap();
        assert_eq!(layout.actions, vec![ActionRole::Other, ActionRole::Memo(0)]);
        let runs = layout.runs(1, true);
        assert_eq!(runs[1], ByteRun { role: ByteRole::KeyAgreement, len: EPK_BYTES, encrypted: false });
        assert!(runs[2..].iter().all(|run| run.encrypted));
    }

    /// Padding brings the action count to a power of two, the fee is ZIP 317's for the actions the builder makes,
    /// and a memo too big for a block is marked so.
    #[test]
    fn memo_send_plan_pads_prices_and_bounds_the_transaction() {
        let values = vec![500_000_000; 4];
        for len in [10, 120, 400, 900] {
            let text = "m".repeat(len);
            let plan = plan_memo_send(&values, &text, MemoKind::MagicEncrypted, MemoPadding::PowerOfTwo, 10_000_000).unwrap();
            assert!(plan.actions.len().is_power_of_two(), "{len}: {} actions", plan.actions.len());
            let outputs = plan.actions.iter().filter(|role| **role != ActionRole::SpendOnly).count();
            assert_eq!(plan.fee_zats, Some(zip317_fee(std::iter::empty(), &[], 1, outputs, false).unwrap().into_u64()));
        }
        // Two memo actions, change and payment: four, with no filler.
        let plan = plan_memo_send(&values, &"m".repeat(100), MemoKind::MagicEncrypted, MemoPadding::PowerOfTwo, 10_000_000).unwrap();
        assert_eq!(plan.actions, vec![ActionRole::Payment, ActionRole::Change, ActionRole::Memo(0), ActionRole::Memo(1)]);
        // No notes: laid out anyway, with the reason it cannot be sent.
        let plan = plan_memo_send(&[], "m", MemoKind::MagicPublic, MemoPadding::None, 0).unwrap();
        assert!(plan.unfunded.is_some() && plan.fee_zats.is_none());
        // The largest that fits in a block, and one action more.
        assert_eq!(MAX_TX_ACTIONS, 27);
        let fits = magic_memo::MAGIC_MEMO_PUBLIC_FIRST_LEN + magic_memo::MAGIC_MEMO_NEXT_LEN * (MAX_TX_ACTIONS - 2);
        assert!(plan_memo_send(&values, &"m".repeat(fits), MemoKind::MagicPublic, MemoPadding::None, 0).unwrap().fits_block());
        let too_big = plan_memo_send(&values, &"m".repeat(fits + 1), MemoKind::MagicPublic, MemoPadding::None, 0).unwrap();
        assert!(!too_big.fits_block() && too_big_for_block(&too_big).is_some());
    }

    /// Padding the notes cannot pay for ends the plan, reported, where it once went round between two filler counts
    /// for ever: five notes pay a one-action memo and its payment, but not three more filler actions.
    #[test]
    fn memo_send_plan_stops_at_padding_it_cannot_pay_for() {
        let plan = plan_memo_send(&[1_000_000; 5], "m", MemoKind::MagicEncrypted, MemoPadding::PowerOfTwo, 4_975_000).unwrap();
        assert!(plan.unfunded.is_some());
        let plan = plan_memo_send(&[1_000_000; 5], "m", MemoKind::MagicEncrypted, MemoPadding::None, 4_975_000).unwrap();
        assert!(plan.unfunded.is_none() && plan.unplaceable.is_none());
    }

    /// Spending many notes makes many actions besides the memo's, and the builder then seldom shuffles the memo's
    /// actions together: the plan says so rather than let the build fail after a thousand tries.
    #[test]
    fn memo_send_plan_refuses_a_memo_the_builder_could_not_keep_together() {
        let small = vec![10_000_000; 20];
        let text = "m".repeat(magic_memo::MAGIC_MEMO_ENCRYPTED_FIRST_LEN + 7 * magic_memo::MAGIC_MEMO_NEXT_LEN);
        let plan = plan_memo_send(&small, &text, MemoKind::MagicEncrypted, MemoPadding::None, 190_000_000).unwrap();
        assert_eq!((plan.memo_actions_n(), plan.actions.len()), (8, 20));
        assert!(plan.unfunded.is_none() && plan.unplaceable.is_some());
        // One note pays it: the memo's eight actions and two others shuffle together easily.
        let plan = plan_memo_send(&[500_000_000], &text, MemoKind::MagicEncrypted, MemoPadding::None, 190_000_000).unwrap();
        assert!(plan.unplaceable.is_none());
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
        let (key, pk) = bft::finalizer_key_from_seed(b"wallet-roster-codec");
        let address = bft::FinalizerAddress::create(&key);
        let member = RosterMember { pub_key: pk, voting_power: 42, txids: vec![StakeTxId { txid: TxId::from_bytes([7; 32]), zats: 42 }], finalizer_address: Some(address) };
        let mut bytes = Vec::new();
        member.write_to_vec(&mut bytes);
        member.write_to_vec(&mut bytes);
        assert_eq!(decode_roster_bytes(&bytes).unwrap(), vec![member.clone(), member.clone()]);

        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let roster = decode_roster_bytes(&bytes).unwrap();
        assert_eq!(roster[0].finalizer_address, Some(address));
        assert_eq!(roster[1].finalizer_address, None);
        bytes.truncate(last);
        assert!(decode_roster_bytes(&bytes).is_err());
        bytes[last - 64] = 2;
        assert!(decode_roster_bytes(&bytes).is_err());
    }

    /// Random user wallets: P2PKH and P2SH coins worth dust, a few fees, a won block and random
    /// amounts, some spent by transactions already sent, sometimes more than one transaction can
    /// spend. Selection runs the way `send_zats_no_insert` spends transparent coins, under the real
    /// ZIP-317 fee rule. The shield must be affordable, skip every coin a sent transaction spends,
    /// and leave behind no more than the fee allowance's spare.
    #[test]
    fn user_shield_spends_every_free_coin() {
        use rand_chacha::ChaCha20Rng;
        use zcash_primitives::transaction::fees::transparent::InputSize;
        let fee_unit = zip317::MARGINAL_FEE.into_u64();
        let flags = orchard::bundle::BundleVersion::ironwood_v3().default_flags();
        let fee = |inputs: usize, ironwood_outputs: usize| {
            let actions = orchard::builder::BundleType::DEFAULT.num_actions(flags, 0, ironwood_outputs).unwrap();
            zip317::FeeRule::standard().fee_required(
                &TEST_NETWORK, LRZBlockHeight::from_u32(1_000_000),
                std::iter::repeat(InputSize::STANDARD_P2PKH).take(inputs), std::iter::empty::<usize>(),
                0, 0, 0, actions, 0,
            ).unwrap().into_u64()
        };
        // The builder prices the shield before adding its change output, so both must cost the same.
        let fee_table: Vec<u64> = (0..=MAX_TRANSPARENT_SPENDS).map(|k| {
            assert_eq!(fee(k, 1), fee(k, 2));
            assert!(fee(k, 1) <= fee_unit * (k as u64 + 4), "the allowance is short at {k} inputs");
            fee(k, 1)
        }).collect();

        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| thread_rng().gen());
        println!("user_shield_spends_every_free_coin seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let (mut shielded, mut too_little, mut hit_cap, mut immature, mut came_of_age) = (0, 0, 0, 0, 0);
        for _ in 0..5_000 {
            let n = if rng.gen_ratio(1, 4) { rng.gen_range(0..6) } else { rng.gen_range(0..250) };
            let tip = BlockHeight(rng.gen_range(0..2_000_000));
            let spend_h = BlockHeight(tip.0 + 1);
            let utxos: Vec<Txo> = (0..n).map(|i| {
                let value = match rng.gen_range(0..6) {
                    0 => rng.gen_range(1..=fee_unit),
                    1 => rng.gen_range(fee_unit + 1..10 * fee_unit),
                    2 => 250_000_000,
                    3 => 250_000_000 + rng.gen_range(0..100_000),
                    4 => rng.gen_range(1..USER_SHIELD_MIN_ZATS),
                    _ => rng.gen_range(1..1_000_000_000),
                };
                let t_addr = if rng.gen_ratio(1, 8) { TransparentAddress::ScriptHash([1; 20]) } else { TransparentAddress::PublicKeyHash([2; 20]) };
                let age = match rng.gen_range(0..4) {
                    0 => 0,
                    1 => 1,
                    2 => rng.gen_range(0..4),
                    _ => rng.gen_range(0..1_000),
                }.min(tip.0);
                let recv_h = if rng.gen_ratio(1, 20) { BlockHeight::MEMPOOL } else { BlockHeight(tip.0 - age) };
                // Coinbase never reaches the mempool.
                let is_coinbase = recv_h.is_in_block() && rng.gen_ratio(1, 2);
                Txo { recv_h, spent_h: BlockHeight(0), id: OutPoint::new(rng.gen(), i as u32), value: Zatoshis::const_from_u64(value), t_addr, is_coinbase }
            }).collect();
            let mut in_flight: Vec<OutPoint> = utxos.iter().filter(|_| rng.gen_ratio(1, 5)).map(|utxo| utxo.id.clone()).collect();
            in_flight.push(OutPoint::new(rng.gen(), 0));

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
            ufvk, birthday: BlockHeight(0), balance_changes: vec![],
            fully_decoded_h: BlockHeight(0), fully_detected_h: BlockHeight(0),
            recv_txos: vec![], utxos: vec![], stxos: vec![],
            recv_orchard_notes: vec![], unspent_orchard_notes: vec![], spent_orchard_notes: vec![],
        };
        let wallet = ManualWallet {
            name: "note-position-test", accounts: vec![account], strms: vec![],
            chain_tip_h: BlockHeight(100), sync_h: BlockHeight(100), branch_mismatch: None,
            txs: vec![], tx_h_map: HashMap::new(), seen_bond_values: HashMap::new(), seen_bond_txids: HashMap::new(), care_about_bonds: vec![],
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
        let (_, sapling) = sapling_crypto::zip32::ExtendedSpendingKey::master(&[7u8; 32]).default_address();
        let transparent = TransparentAddress::PublicKeyHash([1; 20]);

        let orchard_ua = full_ua.encode(&TEST_NETWORK);
        let ok = decode_send_address(&orchard_ua).unwrap();
        assert_eq!(ok, full_ua);

        let reason = |s: &str| decode_send_address(s).unwrap_err();
        let mut reasons = vec![
            reason(&Address::Transparent(transparent).encode(&TEST_NETWORK)),
            reason(&Address::Sapling(sapling).encode(&TEST_NETWORK)),
            reason(&Address::Tex([3; 20]).encode(&TEST_NETWORK)),
            reason(&full_ua.encode(&MAIN_NETWORK)),
            reason(&full_ua.to_zcash_address(NetworkType::Regtest).to_string()),
            reason(&bft::FinalizerAddress::create(&bft::finalizer_key_from_seed(b"send-address").0).encode()),
            reason(&orchard_ua[..orchard_ua.len() - 1]),
            reason("send it to my friend please"),
            reason(&UnifiedAddress::from_receivers(None, Some(sapling), Some(transparent)).unwrap().encode(&TEST_NETWORK)),
        ];
        println!("{reasons:#?}");
        assert!(reasons[0].starts_with("Transparent"));
        assert!(reasons[1].starts_with("Sapling"));
        assert!(reasons[2].starts_with("TEX"));
        assert!(reasons[3].contains("mainnet"));
        assert!(reasons[4].contains("regtest"));
        assert!(reasons[5].contains("finalizer identity"));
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
        let fee_unit = zip317::MARGINAL_FEE.into_u64();
        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| thread_rng().gen());
        println!("spend_order_resists_dust seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        for _ in 0..20_000 {
            let n = rng.gen_range(0..400);
            let values: Vec<u64> = (0..n).map(|_| match rng.gen_range(0..6) {
                0 => 1,
                1 => fee_unit,
                2 => rng.gen_range(0..=fee_unit),
                3 => fee_unit + rng.gen_range(1..100),
                4 => rng.gen_range(fee_unit + 1..10 * fee_unit),
                _ => rng.gen_range(1..1_000_000_000),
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
        assert!(MAX_IRONWOOD_SPENDS * IRONWOOD_ACTION_BYTES < TX_BYTES_BUDGET);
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
        let fee_unit = zip317::MARGINAL_FEE.into_u64();
        let seed: u64 = std::env::var("WALLET_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| thread_rng().gen());
        println!("ironwood_send_spends_the_fewest_largest_eligible_notes seed {seed} (rerun with WALLET_FUZZ_SEED={seed})");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let mut client = CompactTxStreamerClient::new(Endpoint::from_static("http://127.0.0.1:1").connect_lazy());
        let (mut paid, mut refused, mut hit_cap, mut beyond_cap, mut passed_over, mut exact) = (0, 0, 0, 0, 0, 0);
        for case in 0..100 {
            let n = match case % 4 { 0 => rng.gen_range(0..4), 1 => rng.gen_range(60..80), _ => rng.gen_range(0..45) };
            let values: Vec<u64> = (0..n).map(|_| match rng.gen_range(0..6) {
                0 => 1,
                1 => fee_unit,
                2 => fee_unit + rng.gen_range(1..100),
                3 => rng.gen_range(fee_unit + 1..10 * fee_unit),
                _ => rng.gen_range(1..1_000_000_000),
            }).collect();
            let (mut wallet, usk, tree, addr) = funding_fixture(&values);
            // receive_note keeps one note per nullifier, in the order received.
            assert_eq!(wallet.accounts[0].unspent_orchard_notes.len(), n);
            for i in 0..n {
                let note = &mut wallet.accounts[0].unspent_orchard_notes[i];
                match rng.gen_range(0..12) {
                    0 => note.recv_h = BlockHeight(rng.gen_range(99..=100)),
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
                _ => rng.gen_range(0..4),
            };
            let amount = match mode {
                0 if max_k > 0 => {
                    let k = rng.gen_range(1..=max_k);
                    (best(k).saturating_sub(fee(k)) as i64 + rng.gen_range(-2..=2)).max(1) as u64
                }
                1 => best(max_k).saturating_sub(fee(max_k)).max(1),
                2 => rng.gen_range(1..=fee_unit * 3),
                4 => {
                    // Every note past the cap is worth more than its marginal fee, so this needs all k.
                    let k = rng.gen_range(MAX_IRONWOOD_SPENDS + 1..=order.len());
                    best(k) - fee(k)
                }
                _ => rng.gen_range(1..4_000_000_000),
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
            let actual_fee = prepared_ironwood_builder_fee(prep);
            assert_eq!(actual_fee, prep.fee_required(PendingChange::Added).unwrap().into_u64(), "{what}");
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

    fn funding_fixture(values: &[u64]) -> (ManualWallet, UnifiedSpendingKey, OrchardShardTree, orchard::Address) {
        let (mut wallet, keys, _, addr) = note_fixture();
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
            receive_note(&mut wallet, &keys, note, addr, BlockHeight(98), (i as u64).into());
        }
        tree.checkpoint(BlockHeight(98)).unwrap();
        (wallet, usk, tree, addr)
    }

    /// Replays preparation into the real transaction builder, without proving or networking.
    fn prepared_ironwood_builder_fee(prep: &BuildPrep) -> u64 {
        assert!(prep.t_inputs.is_empty() && prep.t_outputs.is_empty());
        let mut txb = TxBuilder::new(TEST_NETWORK, LRZBlockHeight::from_u32(prep.block_h), prep.build_config.clone());
        for spend in &prep.o_inputs {
            txb.add_ironwood_spend::<zip317::FeeError>(spend.fvk.clone(), spend.note.note, spend.witness_merkle_path.clone()).unwrap();
        }
        for output in &prep.o_outputs {
            txb.add_ironwood_output::<zip317::FeeError>(output.ovk.clone(), output.dst, output.zats, output.memo.clone()).unwrap();
        }
        if let Some(action) = prep.staking_action {
            txb.put_staking_action(action).unwrap();
        }
        txb.get_fee(&zip317::FeeRule::standard()).unwrap().into_u64()
    }

    #[tokio::test]
    async fn funding_real_builder_prices_send_and_stake_at_exact_boundary_and_cap() {
        let (key, _) = bft::finalizer_key_from_seed(b"funding-fee-boundary");
        let target = bft::FinalizerAddress::create(&key);
        for staking in [false, true] {
            for count in [1, 3, MAX_IRONWOOD_SPENDS] {
                // Keep the bond amount a valid power of ten; vary the input balance instead.
                let amount = 1_000_000_000;
                // Ironwood pairs spends/outputs; staking adds one ZIP-317 action.
                let expected_fee = zip317::MARGINAL_FEE.into_u64() * (count.max(2) + usize::from(staking)) as u64;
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
                    let actual_fee = prepared_ironwood_builder_fee(prep);
                    assert_eq!(actual_fee, expected_fee);
                    assert_eq!(prep.fee_required(PendingChange::Added).unwrap().into_u64(), actual_fee);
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
        let (key, _) = bft::finalizer_key_from_seed(b"funding-builder");
        let target = bft::FinalizerAddress::create(&key);
        let mut stake = ProposedTx::EMPTY;
        let error = wallet.stake_ironwood_to_finalizer(TEST_NETWORK, &mut stake, &mut client, &usk, 1_000_000_000, &tree, target).unwrap_err();
        assert!(error.contains("Merge notes explicitly"));
        assert!(wallet.reserved_orchard_nfs.is_empty());
        let fee = wallet.funding(100_000_000, false).unwrap();
        let mut send = ProposedTx::EMPTY;
        assert!(wallet.send_ironwood_to_ironwood_zats(TEST_NETWORK, &mut send, &mut client, &usk, 100_000_000, &tree, addr, MemoBytes::empty()).is_ok());
        let prep = send.prep.as_ref().unwrap();
        assert_eq!(prep.o_inputs.len(), 3);
        assert_eq!(prep.fee_required(PendingChange::Added).unwrap().into_u64(), fee);
        assert_eq!(prepared_ironwood_builder_fee(prep), fee);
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
        let fee_unit = zip317::MARGINAL_FEE.into_u64();
        // A P2PKH input and the two Ironwood actions each cost a marginal fee.
        let fee = |k: usize| fee_unit * (k as u64 + 2);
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
            assert_eq!(prep.fee_required(PendingChange::Added).unwrap().into_u64(), fee(k));
            let output_total: u64 = prep.o_outputs.iter().map(|output| output.zats.into_u64()).sum();
            assert_eq!(best(k), output_total + fee(k));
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
        let actual_fee = prepared_ironwood_builder_fee(prep);
        assert_eq!(actual_fee, 100_000);
        assert_eq!(prep.fee_required(PendingChange::Added).unwrap().into_u64(), actual_fee);
        assert_eq!(prep.o_outputs[0].zats.into_u64(), 1_000_000_000 - actual_fee);
        assert!(prep.t_inputs.is_empty() && prep.t_outputs.is_empty() && prep.staking_action.is_none());
        assert_eq!(eligible(&wallet).0, 1);
        // A second explicit merge cannot consume notes reserved by the first preparation.
        assert!(wallet.merge_ironwood_notes(TEST_NETWORK, &mut ProposedTx::EMPTY, &mut client, &usk, &tree).unwrap_err().contains("at least two"));
    }

    #[test]
    fn funding_eligibility_excludes_dust_unknown_positions_pending_and_sent_notes() {
        let fee = zip317::MARGINAL_FEE.into_u64();
        let (mut wallet, _, _, _) = funding_fixture(&[1, fee, fee + 1, 50_000_000, 50_000_000, 50_000_000, 50_000_000]);
        wallet.accounts[0].unspent_orchard_notes[3].position = unknown_tree_position();
        wallet.accounts[0].unspent_orchard_notes[4].recv_h = BlockHeight(99); // two confirmations
        let nf = wallet.accounts[0].unspent_orchard_notes[5].nf;
        wallet.reserved_orchard_nfs.push(nf);
        let (notes, balance) = eligible(&wallet);
        assert_eq!((notes, balance), (2, fee + 1 + 50_000_000));
        wallet.reserved_orchard_nfs.clear();
        wallet.sent_txs.insert(TxId::from_bytes([3; 32]), SentTx { data: vec![], expiry_h: None,
            resent_h: BlockHeight::INVALID, t_spends: vec![], o_spends: vec![nf] });
        assert_eq!(eligible(&wallet).1, balance);
        // Scan lag is authoritative; a network tip alone cannot create confirmations.
        wallet.sync_h = BlockHeight(99);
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
        state.record_proposal_progress(true, false, failed);
        state.record_proposal_progress(true, true, failed);
        assert_eq!(state.send_error, "Proof failed.");
        assert_eq!(state.stake_error, "Proof failed.");
        assert!(!state.waiting_for_send && !state.waiting_for_stake_to_finalizer);
    }

    #[test]
    fn busy_staged_merge_is_rejected_without_a_deferred_action() {
        // Accept the first request, as the wallet does before preparing its merge.
        let (first_sender, _first_receiver) = tokio::sync::oneshot::channel();
        *MERGE_NOTES_STAGE.lock().unwrap() = Some(first_sender);
        let first = take_ready_staged_merge_notes(false, false, false).unwrap();
        for (merging, confirming, shielding, expected_reason) in [
            (true, false, false, "A merge is already in progress"),
            (false, true, false, "A merge is already in progress"),
            (false, false, true, "Wallet shielding is in progress"),
        ] {
            let (sender, mut receiver) = tokio::sync::oneshot::channel();
            *MERGE_NOTES_STAGE.lock().unwrap() = Some(sender);
            assert!(take_ready_staged_merge_notes(merging, confirming, shielding).is_none());
            let reason = receiver.try_recv().unwrap().unwrap_err();
            assert!(reason.starts_with(expected_reason), "{reason}");
            assert!(MERGE_NOTES_STAGE.lock().unwrap().is_none());
            // Finishing the first operation must not start the rejected second request.
            assert!(take_ready_staged_merge_notes(false, false, false).is_none());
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
        let (key, _) = bft::finalizer_key_from_seed(b"missing-bond");
        let target = bft::FinalizerAddress::create(&key);
        let mut tx = ProposedTx::EMPTY;
        let key = BondKey([9; 32]);
        assert!(wallet.begin_unbonding_using_ironwood(TEST_NETWORK, &mut tx, &mut client, &usk, &tree, key).unwrap_err().contains("create action for bond"));
        assert!(wallet.retarget_bond_using_ironwood(TEST_NETWORK, &mut tx, &mut client, &usk, &tree, key, target).unwrap_err().contains("create action for bond"));
        assert!(wallet.claim_bond_using_ironwood(TEST_NETWORK, &mut tx, &mut client, &usk, &tree, key).await.unwrap_err().contains("create action for bond"));
        let withdrawal = TxOptions {
            staking_action: Some(StakingAction::WithdrawDelegationBond {
                amount_zats: 50_000_000, unique_pubkey: key, signature: bft::BondSignature([0; 64]), spends: None,
            }),
            ..TxOptions::default()
        };
        assert_eq!(wallet.send_zats_no_insert(TEST_NETWORK, &mut tx, &mut client, &[], &usk, &withdrawal).unwrap_err(),
            "Could not find the unbonding action for this bond; it is not ready to claim.");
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
        let (key, _) = bft::finalizer_key_from_seed(b"foreign-bond");
        let target = bft::FinalizerAddress::create(&key);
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
            ufvk: victim_usk.to_unified_full_viewing_key(), birthday: BlockHeight(0), balance_changes: vec![],
            fully_decoded_h: BlockHeight(0), fully_detected_h: BlockHeight(0),
            recv_txos: vec![], utxos: vec![], stxos: vec![],
            recv_orchard_notes: vec![], unspent_orchard_notes: vec![], spent_orchard_notes: vec![],
        };
        let mut victim = ManualWallet {
            name: "victim", accounts: vec![account], strms: vec![],
            chain_tip_h: BlockHeight(100), sync_h: BlockHeight(100), branch_mismatch: None,
            txs: vec![], tx_h_map: HashMap::new(), seen_bond_values: HashMap::new(), seen_bond_txids: HashMap::new(), care_about_bonds: vec![],
            sent_txs: HashMap::new(), reserved_orchard_nfs: Vec::new(),
        };
        read_full_tx(&mut victim, 0, &victim_keys, BlockHeight(101), bond_tx, &mut 0, TxStatus::OnBc).unwrap();
        let seen = victim.txs.iter().find(|tx| tx.txid == bond_tx.txid()).unwrap();
        assert_eq!(seen.parts[WalletTxPart::SHIELDED].recv_zats, one);
        assert_eq!(seen.staking_action, None);
        let (bonded, unbonding) = stake_positions(&victim.txs);
        assert!(bonded.is_empty() && unbonding.is_empty());

        // The attacker paid for it, so it is the attacker's bond.
        let attacker_keys = PreparedKeys::from_ufvk_all(&attacker.accounts[0].ufvk);
        read_full_tx(&mut attacker, 0, &attacker_keys, BlockHeight(101), bond_tx, &mut 0, TxStatus::OnBc).unwrap();
        let (bonded, _) = stake_positions(&attacker.txs);
        assert_eq!(bonded.iter().map(|(b, _, zats)| (b.pk, *zats)).collect::<Vec<_>>(), vec![(bond.unique_pubkey(), 1_000_000_000)]);

        // A claim spends none of our notes: its only proof of ownership is change we can open.
        let (fin, amount, salt) = bond.bond_terms().unwrap();
        let withdraw = StakingAction::WithdrawDelegationBond {
            amount_zats: amount, unique_pubkey: bond.unique_pubkey(), signature: bft::BondSignature::NIL, spends: None,
        };
        let mut claim = BuildPrep {
            block_h: 102, build_config, t_keys: TransparentSigningSet::new(), s_keys: vec![], o_keys: vec![],
            t_inputs: vec![], t_outputs: vec![], o_inputs: vec![],
            o_outputs: vec![ProposedOrchardOutput { ovk, dst: attacker_addr, zats: Zatoshis::ZERO, memo: MemoBytes::empty() }], o_magic_memos: vec![],
            staking_action: Some(withdraw),
            staking_signing_key: attacker_usk.bond().recover_signing_key(&fin, amount, &salt, bond.unique_pubkey()),
        };
        claim.o_outputs[0].zats = Zatoshis::from_u64(amount - claim.fee_required(PendingChange::Added).unwrap().into_u64()).unwrap();
        let claim_tx = ManualWallet::build_tx_from_prep(TEST_NETWORK, claim).unwrap();
        read_full_tx(&mut attacker, 0, &attacker_keys, BlockHeight(102), claim_tx.transaction(), &mut 0, TxStatus::OnBc).unwrap();
        let claimed = attacker.txs.iter().find(|tx| tx.txid == claim_tx.transaction().txid()).unwrap();
        assert_eq!(claimed.staking_action, claim_tx.transaction().staking_action());
        assert!(claimed.staking_action.is_some());
    }

}
