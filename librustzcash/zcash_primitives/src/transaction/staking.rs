//! Crosslink's staking actions, and the types and calendar constants that go with them.

use std::vec::Vec;

use corez::io::{self, Read, Write};
use serde::Serialize;

use zcash_protocol::value::{ZatBalance, Zatoshis};

use super::{TxId, zip248::BundleType};
use crate::bft::{BondKey, BondSalt, BondSignature, BondTag, FinalizerAddress, PubKeyID};
use crate::encoding::{ReadBytesExt, WriteBytesExt};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]//, Serialize, Deserialize)]
/// A (temporary) small fixed-size buffer for communicating crosslink dev/test commands
pub struct CommandBuf {
    /// Data buffer to contain short command
    pub data: [u8; 128],
}
impl CommandBuf {
    /// size of the internal buffer
    pub const SIZE: usize = 128;

    /// Create an empty command buffer
    pub fn empty() -> Self {
        CommandBuf { data: [0; 128] }
    }

    pub fn is_empty(&self) -> bool {
        self.data[0] == 0
    }

    /// get a rust string from the fixed-size buffer
    pub fn from_str(str: &str) -> Self {
        let mut buf = Self::empty();
        let n = std::cmp::min(str.len(), Self::SIZE);
        buf.data[..n].copy_from_slice(&str.as_bytes()[..n]);
        buf
    }

    /// get a rust string from the fixed-size buffer
    pub fn to_str(&self) -> &str {
        let mut c = 0;
        while c < self.data.len() {
            if self.data[c] == 0 {
                break;
            }
            c += 1;
        }
        std::str::from_utf8(&self.data[..c]).expect("init with valid UTF-8")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
pub enum StakingActionKind {
    Null,
    Create,
    Unbond,
    Withdraw,
    Redelegate,

    ConvertFinalizerReward,

    PublishHotKey,
}
impl From<StakingActionKind> for u8 {
    fn from(v: StakingActionKind) -> u8 {
        match v {
            StakingActionKind::Null => 0,
            StakingActionKind::Create => 1,
            StakingActionKind::Unbond => 6,
            StakingActionKind::Withdraw => 7,
            StakingActionKind::Redelegate => 8,
            StakingActionKind::ConvertFinalizerReward => 5,
            StakingActionKind::PublishHotKey => PUBLISH_HOT_KEY_TAG,
        }
    }
}
impl TryFrom<u8> for StakingActionKind {
    type Error = ();
    fn try_from(v: u8) -> Result<StakingActionKind, ()> {
        match v {
            0 => Ok(StakingActionKind::Null),
            1 => Ok(StakingActionKind::Create),
            6 => Ok(StakingActionKind::Unbond),
            7 => Ok(StakingActionKind::Withdraw),
            8 => Ok(StakingActionKind::Redelegate),
            5 => Ok(StakingActionKind::ConvertFinalizerReward),
            PUBLISH_HOT_KEY_TAG => Ok(StakingActionKind::PublishHotKey),
            _ => Err(()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct StakeTxId {
    /// Byte-reversed hex in JSON, as a txid is shown.
    #[serde(with = "crate::bft::serde_as::txid_reversed_hex")]
    pub txid: TxId,
    pub zats: u64, // accumulated, not initial
}
impl StakeTxId {
    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_all(self.txid.as_ref())?;
        w.write_all(&self.zats.to_le_bytes())?;
        Ok(())
    }

    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut txid = [0u8; 32];
        r.read_exact(&mut txid)?;

        let mut zats_bytes = [0u8; 8];
        r.read_exact(&mut zats_bytes)?;
        let zats = u64::from_le_bytes(zats_bytes);

        Ok(Self { txid: TxId::from_bytes(txid), zats })
    }

    pub fn write_to_vec(&self, data: &mut Vec<u8>) {
        data.write_all(self.txid.as_ref()).unwrap();
        data.write_all(&self.zats.to_le_bytes()).unwrap();
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct RosterMember {
    /// Byte-reversed hex in JSON, as every RPC shows a [PubKeyID]. The binary record below keeps
    /// the stored order.
    pub pub_key: PubKeyID,
    pub voting_power: u64,
    pub txids: Vec<StakeTxId>,
    /// The finalizer address a staking action on chain named this member by, if any. The node
    /// fills it only with an address whose identity on its chain is `pub_key`; a reader that
    /// knows the chain checks that again ([FinalizerAddress::identity]).
    pub finalizer_address: Option<FinalizerAddress>,
    /// The hot key the snapshot names for this finalizer, if it has published one. Carried
    /// neither in JSON nor in the record below (PoC): only the node's roster reads it.
    #[serde(skip)]
    pub hot_key: Option<crate::bft::hot_key::PublishedHotKey>,
}
impl RosterMember {
    pub fn write_to_vec(&self, data: &mut Vec<u8>) {
        data.write_all(&self.pub_key.0).unwrap();
        data.write_all(&self.voting_power.to_le_bytes()).unwrap();
        data.write_all(&(self.txids.len() as u64).to_le_bytes()).unwrap();
        for txid in &self.txids {
            txid.write_to_vec(data);
        }
        match self.finalizer_address {
            Some(address) => {
                data.push(1);
                data.extend_from_slice(&address.to_bytes());
            }
            None => data.push(0),
        }
    }

    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut pub_key = [0u8; 32];
        r.read_exact(&mut pub_key)?;
        let pub_key = PubKeyID(pub_key);
        let voting_power = r.read_u64_le()?;
        let txids_len = r.read_u64_le()?;
        let mut txids = Vec::new();
        for _ in 0..txids_len {
            txids.push(StakeTxId::read_from(r)?);
        }
        let mut tag = [0u8; 1];
        r.read_exact(&mut tag)?;
        let finalizer_address = match tag[0] {
            0 => None,
            1 => Some(FinalizerAddress::read(&mut *r)?),
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid roster address tag")),
        };
        Ok(Self { pub_key, voting_power, txids, finalizer_address, hot_key: None })
    }
}

#[cfg(test)]
mod roster_codec_tests {
    use super::*;

    #[test]
    fn tagged_addresses_round_trip() {
        let address = FinalizerAddress { cold_key_hash: [5; 32], intent_secret: [6; 16] };
        let member = RosterMember { pub_key: PubKeyID([1; 32]), voting_power: 7, txids: vec![StakeTxId { txid: TxId::from_bytes([3; 32]), zats: 7 }], finalizer_address: Some(address), hot_key: None };
        let mut bytes = Vec::new();
        member.write_to_vec(&mut bytes);
        assert_eq!(bytes[32 + 8 + 8 + 32 + 8], 1);
        assert_eq!(&bytes[32 + 8 + 8 + 32 + 8 + 1..], &address.to_bytes()[..]);
        assert_eq!(RosterMember::read_from(&mut &bytes[..]).unwrap(), member);

        let mut unknown = member.clone();
        unknown.finalizer_address = None;
        let mut absent = Vec::new();
        unknown.write_to_vec(&mut absent);
        assert_eq!(absent.last(), Some(&0));
        assert_eq!(RosterMember::read_from(&mut &absent[..]).unwrap(), unknown);

        bytes.pop();
        assert!(RosterMember::read_from(&mut &bytes[..]).is_err(), "a cut address");
        absent.pop();
        assert!(RosterMember::read_from(&mut &absent[..]).is_err());
        absent.push(2);
        assert!(RosterMember::read_from(&mut &absent[..]).is_err());
    }
}

// These four are the prototype staking calendar, `crate::bft::PROTOTYPE_STAKING`. Consensus checks
// must read the network's `ZcashCrosslinkParameters::staking` instead, or a test network that
// shrinks the calendar is checked against these values.

/// The number of blocks between the start of one staking day and the start of the next.
/// A new staking day starts every N blocks.
// The design's calendar is a period of 24,192 blocks, seven days at 25 seconds a block, with a
// staking day of 3,456 blocks, one day. The featurenet's period of five days is a test setting.
// Nightly builds shrink both so that staking and BFT start within hours. A build uses either
// every @Nightly line or every @Featurenet line.
pub const STAKING_PERIOD: u32 = 150; // @Nightly
// pub const STAKING_PERIOD: u32 = 17_280; // @Featurenet

/// The window size within each staking day period where staking actions are allowed.
/// Staking actions are only valid when `block_height % STAKING_PERIOD < STAKING_DAY_WINDOW`.
pub const STAKING_DAY_WINDOW: u32 = 70; // @Nightly
// pub const STAKING_DAY_WINDOW: u32 = 3_456; // @Featurenet

/// The number of blocks a bond must wait after its last action before it can be unbonded (counted
/// from its creation) or withdrawn (counted from its unbonding).
/// @Todo: We probably don't really need this or want this. We can just check:
///        (last_action_height / STAKING_PERIOD) > (current_height / STAKING_PERIOD)
///        which is probably more robust.
pub const STAKING_ACTION_DELAY: u32 = STAKING_DAY_WINDOW + 1;

// It takes 2 staking periods to withdraw funds-at-stake into shielded, so currently
// there is not much point to slashing bonds older than that; any smart attacker will
// likely have already withdrawn their stake. That's why the staking period exists: to
// give the community time to notice malicious stake and burn it. If vGloriousFuture
// prevents bond withdrawal until next finalization, and if the stated reason to slash
// is that a BFT stall has occurred, then a much longer window is possible & warranted,
// but it would require chasing BFT fat pointers. For now, this is the simple answer.
// Withdrawal also waits for finality (see `bft::WITHDRAWAL_FINALITY`); every rule there only
// makes it later, so the argument below still holds, and the window has not been lengthened
// to use it.
//
// A slash activating at `A` burns every bond delegated to a slashed finalizer at the end
// of any block in `[A - W, A)`, and burns it before block `A`'s staking actions. Config
// validation puts `A` at the first block of a staking day, so `A - W` is the first
// block after the staking day at `A - 2 * STAKING_PERIOD`. Withdrawal needs
// `STAKING_ACTION_DELAY` (more than one day window) after unbonding, so it always falls
// in a later staking day than the unbond. A bond still delegated at the end of `A - W`
// therefore unbonds no earlier than the day at `A - STAKING_PERIOD` and withdraws no
// earlier than `A`, where it is already burned.
pub const SLASH_ANALYSIS_WINDOW: u32 = 2 * STAKING_PERIOD - STAKING_DAY_WINDOW;

/// What precedes the bond signature in a staking bundle's authorizing data: the length of its
/// ZIP 248 `sighashInfo`, then the one defined sighash variant, 0, which has no associated data.
const BOND_SIGHASH_INFO: [u8; 2] = [1, 0];

/// Writes the authorizing data of a staking bundle whose action a bond key signs.
pub(crate) fn write_bond_authorization<W: Write>(signature: &BondSignature, mut writer: W) -> io::Result<()> {
    writer.write_all(&BOND_SIGHASH_INFO)?;
    writer.write_all(signature.as_bytes())
}

/// Reads what [write_bond_authorization] writes: a whole tagged BLINCS signature. Any other bytes
/// are an error.
pub(crate) fn read_bond_authorization(payload: &[u8]) -> io::Result<BondSignature> {
    payload
        .strip_prefix(&BOND_SIGHASH_INFO)
        .and_then(BondSignature::from_bytes)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a staking bundle's authorizing data"))
}

/// The wire tag of a [StakingAction::PublishHotKey]. Its body is the certificate's bytes.
pub const PUBLISH_HOT_KEY_TAG: u8 = 9;

/// One tagged signature, its length from its scheme's tag.
fn read_tagged_signature<R: Read>(mut reader: R) -> io::Result<crate::bft::scheme::TaggedSignature> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "not a tagged signature");
    let mut tag = [0u8; 1];
    reader.read_exact(&mut tag)?;
    let len = crate::bft::scheme::Scheme::tagged_signature_len(tag[0]).ok_or_else(invalid)?;
    let mut bytes = vec![0u8; len];
    bytes[0] = tag[0];
    reader.read_exact(&mut bytes[1..])?;
    crate::bft::scheme::TaggedSignature::from_bytes(&bytes).ok_or_else(invalid)
}

/// [StakingAction]'s JSON of a hot-key certificate.
mod staking_action_json {
    use serde::Serializer;

    pub(super) fn certificate<S: Serializer>(value: &std::sync::Arc<crate::bft::hot_key::HotKeyCertificate>, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(value.as_ref(), serializer)
    }
}

// TODO(code org): should this be under zcash_protocol?
//
// `target_finalizer` is a [FinalizerAddress], `K` and `r` (48 bytes): consensus refuses the
// action unless its work stamp passes on the chain, and derives the identity the stake belongs to
// from it, so stake names an identity only through the `r` its cold seed alone could give.
//
// In JSON each key, salt, tag and txid is its type's hex string, and each signature a byte array
// (`null` for an action not yet signed).
//
// `signature` is the bond signature, which the staking bundle's authorizing data carries: `None`
// in the effecting data and until a bond key signs the action.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
pub enum StakingAction {
    Create {
        amount_zats: u64,
        unique_pubkey: BondKey,
        /// Distinguishes two bonds this account creates on identical terms, which would
        /// otherwise derive one key and be rejected as a duplicate. Carried here so a wallet
        /// restored from seed can rederive the key from the chain alone.
        bond_salt: BondSalt,
        /// The bond's detection tag under its owner's bond viewing key.
        tag: BondTag,
        target_finalizer: FinalizerAddress,
        signature: Option<BondSignature>,
    },
    Unbond {
        unique_pubkey: BondKey,
        signature: Option<BondSignature>,
        /// See [StakingAction::spends].
        #[serde(with = "crate::bft::serde_as::txid_reversed_hex")]
        spends: TxId,
    },
    Withdraw {
        amount_zats: u64,
        unique_pubkey: BondKey,
        signature: Option<BondSignature>,
        /// See [StakingAction::spends].
        #[serde(with = "crate::bft::serde_as::txid_reversed_hex")]
        spends: TxId,
    },
    // Redelegate names both endpoints, and consensus validates `from_finalizer`
    // against the bond's current target. With both ends in the transaction, the
    // current target of every bond can be derived by replaying transactions
    // forward *or* backward — a revert needs no state lookup.
    Redelegate {
        unique_pubkey: BondKey,
        signature: Option<BondSignature>,
        from_finalizer: FinalizerAddress,
        to_finalizer: FinalizerAddress,
        /// See [StakingAction::spends].
        #[serde(with = "crate::bft::serde_as::txid_reversed_hex")]
        spends: TxId,
    },
    // Moves `amount_zats` out of `this_finalizer`'s reward bank into a brand new
    // bond keyed by `unique_pubkey` and targeting `this_finalizer`. Two parties
    // authorize it: the bond key signs the sighash like every other action, and
    // the finalizer's current hot key signs [bft::finalizer_reward_conversion_msg]
    // over (chain, `this_finalizer`, `unique_pubkey`, `amount_zats`, `last_conversion`),
    // a standalone message, so the finalizer node can mint the authorization offline
    // without seeing the transaction. `finalizer_signature` is tagged with its scheme.
    // Consensus requires `last_conversion` to be the finalizer's last conversion, which
    // mining this one replaces, so the authorization cannot be used twice.
    ConvertFinalizerReward {
        unique_pubkey: BondKey,
        signature: Option<BondSignature>,
        /// Same role as in Create: lets a wallet rederive the bond key from the chain.
        bond_salt: BondSalt,
        /// Same role as in Create.
        tag: BondTag,
        this_finalizer: PubKeyID,
        amount_zats: u64,
        /// The txid of the last conversion of `this_finalizer`'s rewards on this chain, or
        /// [TxId::NULL] for its first.
        #[serde(with = "crate::bft::serde_as::txid_reversed_hex")]
        last_conversion: TxId,
        finalizer_signature: crate::bft::scheme::TaggedSignature,
    },
    // A finalizer's cold key names its hot key from a version on (post-quantum plan). The
    // certificate authorizes itself, so this action names no bond and carries no bond signature,
    // and moves no value.
    PublishHotKey(#[serde(serialize_with = "staking_action_json::certificate")] std::sync::Arc<crate::bft::hot_key::HotKeyCertificate>),
}

/// Whether `n` is 1, 10, 100, and so on. Zero is not.
pub const fn is_power_of_10(mut n: u64) -> bool {
    if n == 0 {
        return false;
    }
    while n % 10 == 0 {
        n /= 10;
    }
    n == 1
}

impl StakingAction {
    pub fn kind(&self) -> StakingActionKind {
        match self {
            StakingAction::Create { .. } => StakingActionKind::Create,
            StakingAction::Unbond { .. } => StakingActionKind::Unbond,
            StakingAction::Withdraw { .. } => StakingActionKind::Withdraw,
            StakingAction::Redelegate { .. } => StakingActionKind::Redelegate,
            StakingAction::ConvertFinalizerReward { .. } => StakingActionKind::ConvertFinalizerReward,
            StakingAction::PublishHotKey(_) => StakingActionKind::PublishHotKey,
        }
    }

    /// The bond this action operates on, whose key must have signed it: `unique_pubkey` in every
    /// variant that has one. A hot-key certificate names no bond
    /// ([StakingAction::hot_key_identity]).
    pub fn bond_key(&self) -> Option<BondKey> {
        match self {
            StakingAction::Create { unique_pubkey, .. }
            | StakingAction::Unbond { unique_pubkey, .. }
            | StakingAction::Withdraw { unique_pubkey, .. }
            | StakingAction::Redelegate { unique_pubkey, .. }
            | StakingAction::ConvertFinalizerReward { unique_pubkey, .. } => Some(*unique_pubkey),
            StakingAction::PublishHotKey(_) => None,
        }
    }

    /// The identity a [StakingAction::PublishHotKey] names a hot key for.
    pub fn hot_key_identity(&self) -> Option<PubKeyID> {
        self.hot_key_certificate().map(|certificate| PubKeyID(certificate.identity()))
    }

    /// The certificate a [StakingAction::PublishHotKey] publishes.
    pub fn hot_key_certificate(&self) -> Option<&crate::bft::hot_key::HotKeyCertificate> {
        match self {
            StakingAction::PublishHotKey(certificate) => Some(certificate),
            _ => None,
        }
    }

    /// Whether a bond key signs this action over the sighash: every kind but a hot-key
    /// certificate, which its cold key signs.
    pub fn is_bond_signed(&self) -> bool {
        !matches!(self, StakingAction::PublishHotKey(_))
    }

    /// The derivation terms of a bond-creating action — (target, amount, salt) — which a
    /// wallet feeds back into its bond spending key to recover the bond signing key. The target
    /// is the 32 bytes the action names its finalizer by without a chain: a Create's `K`
    /// ([FinalizerAddress::cold_key_hash]), a ConvertFinalizerReward's identity. Both mint a
    /// bond; the other kinds operate on one.
    pub fn bond_terms(&self) -> Option<([u8; 32], u64, BondSalt)> {
        match self {
            StakingAction::Create { target_finalizer, amount_zats, bond_salt, .. } =>
                Some((target_finalizer.cold_key_hash, *amount_zats, *bond_salt)),
            StakingAction::ConvertFinalizerReward { this_finalizer, amount_zats, bond_salt, .. } =>
                Some((this_finalizer.0, *amount_zats, *bond_salt)),
            _ => None,
        }
    }

    /// The detection tag a bond-creating action carries ([BondTag]).
    pub fn bond_tag(&self) -> Option<BondTag> {
        match self {
            StakingAction::Create { tag, .. } | StakingAction::ConvertFinalizerReward { tag, .. } => Some(*tag),
            _ => None,
        }
    }

    /// Whether this action's amount is allowed.
    ///
    /// A new bond (Create) must carry a power of 10 zats. Every other action is
    /// exempt: a conversion of a finalizer's reward bank takes whatever the bank holds, and a
    /// withdrawal must equal the bond's balance, which rewards have grown past the amount it was
    /// created with.
    pub fn amount_is_valid(&self) -> bool {
        match self {
            StakingAction::Create { amount_zats, .. } => is_power_of_10(*amount_zats),
            _ => true,
        }
    }

    /// The bond signature, over the transaction's staking sighash, if the action has one.
    pub fn signature(&self) -> Option<&BondSignature> {
        match self {
            StakingAction::Create { signature, .. }
            | StakingAction::Unbond { signature, .. }
            | StakingAction::Withdraw { signature, .. }
            | StakingAction::Redelegate { signature, .. }
            | StakingAction::ConvertFinalizerReward { signature, .. } => signature.as_ref(),
            StakingAction::PublishHotKey(_) => None,
        }
    }

    /// The bond signature's place: `None` for a hot-key certificate, which no bond key signs.
    fn signature_mut(&mut self) -> Option<&mut Option<BondSignature>> {
        match self {
            StakingAction::Create { signature, .. }
            | StakingAction::Unbond { signature, .. }
            | StakingAction::Withdraw { signature, .. }
            | StakingAction::Redelegate { signature, .. }
            | StakingAction::ConvertFinalizerReward { signature, .. } => Some(signature),
            StakingAction::PublishHotKey(_) => None,
        }
    }

    /// Sets the bond signature. A hot-key certificate takes none.
    pub fn set_signature(&mut self, sig: BondSignature) {
        if let Some(signature) = self.signature_mut() {
            *signature = Some(sig);
        }
    }

    /// This action without its bond signature.
    ///
    /// A staking bundle's effecting data is this form, so the signature can sign the sighash
    /// without signing itself; the signature is the bundle's authorizing data, which the block
    /// commits to, so a relayer cannot strip it. Only the bond signature is removed:
    /// `finalizer_signature` signs a standalone message, so the txid can commit to it.
    pub fn unsigned(&self) -> Self {
        let mut unsigned = self.clone();
        if let Some(signature) = unsigned.signature_mut() {
            *signature = None;
        }
        unsigned
    }

    pub fn amount_zats(&self) -> u64 {
        match self {
            StakingAction::Create { amount_zats, .. }
            | StakingAction::Withdraw { amount_zats, .. }
            | StakingAction::ConvertFinalizerReward { amount_zats, .. } => *amount_zats,
            _ => 0,
        }
    }

    /// The identity this action points stake at on the chain whose genesis block hash is
    /// `chain_id`: the one its finalizer address names for Create/Redelegate, `this_finalizer` for
    /// the finalizer-reward actions, nil for actions that target none. The address's stamp is not
    /// checked here; consensus refuses an action whose address fails it.
    pub fn target_finalizer(&self, chain_id: &[u8; 32]) -> PubKeyID {
        match self {
            StakingAction::Create { target_finalizer, .. } => target_finalizer.identity(chain_id),
            StakingAction::Redelegate { to_finalizer, .. } => to_finalizer.identity(chain_id),
            StakingAction::ConvertFinalizerReward { this_finalizer, .. } => *this_finalizer,
            _ => PubKeyID([0; 32]),
        }
    }

    /// The [FinalizerAddress] stake ends up pointed at, for the actions that carry one.
    /// Consensus refuses those actions unless its stamp passes (Redelegate's `from_finalizer` too;
    /// see [StakingAction::from_finalizer_address]).
    pub fn target_finalizer_address(&self) -> Option<FinalizerAddress> {
        match self {
            StakingAction::Create { target_finalizer, .. } => Some(*target_finalizer),
            StakingAction::Redelegate { to_finalizer, .. } => Some(*to_finalizer),
            _ => None,
        }
    }

    /// The finalizer whose reward bank this action draws on: `this_finalizer` for a
    /// conversion, none for every other action.
    pub fn reward_bank_finalizer(&self) -> Option<PubKeyID> {
        match self {
            StakingAction::ConvertFinalizerReward { this_finalizer, .. } => Some(*this_finalizer),
            _ => None,
        }
    }

    /// The bond txid this action spends, for an action on an existing bond.
    ///
    /// A bond is a single unspent output: an unbond, withdraw or redelegate must name the bond's
    /// txid, and its own txid becomes the bond's. The bond's txid is that of the last action that
    /// spent the bond, or of the transaction that created it when no action has. Each bond txid
    /// can be spent once, so an action can never be mined twice, as a Zcash spend can't.
    pub fn spends(&self) -> Option<TxId> {
        match self {
            StakingAction::Unbond { spends, .. }
            | StakingAction::Withdraw { spends, .. }
            | StakingAction::Redelegate { spends, .. } => Some(*spends),
            StakingAction::Create { .. }
            | StakingAction::ConvertFinalizerReward { .. }
            | StakingAction::PublishHotKey(_) => None,
        }
    }

    /// Whether this action operates on an existing bond. Create and ConvertFinalizerReward mint the bond instead.
    pub fn acts_on_existing_bond(&self) -> bool {
        self.spends().is_some()
    }

    /// The wire tag: the kind's.
    pub fn wire_tag(&self) -> u8 {
        u8::from(self.kind())
    }

    /// Redelegate's claimed current target. Consensus validates it two ways: its stamp must
    /// pass, and the identity it names must equal the bond's actual current target in state.
    pub fn from_finalizer_address(&self) -> Option<FinalizerAddress> {
        match self {
            StakingAction::Redelegate { from_finalizer, .. } => Some(*from_finalizer),
            _ => None,
        }
    }

    /// The bundle that carries this action: the one of the staking pool it acts on.
    // @Todo: Decide whether PublishHotKey, which moves no value, belongs in the staked pool's bundle.
    pub fn bundle_type(&self) -> BundleType {
        match self {
            StakingAction::Create { .. }
            | StakingAction::Redelegate { .. }
            | StakingAction::PublishHotKey(_) => BundleType::STAKED_POOL,
            StakingAction::Unbond { .. }
            | StakingAction::Withdraw { .. } => BundleType::UNSTAKED_POOL,
            StakingAction::ConvertFinalizerReward { .. } => BundleType::FINALIZER_REWARDS_POOL,
        }
    }

    /// The staking pools' value pool deltas in a transaction that carries this action, in bundle
    /// type order: positive for what a pool pays into the transaction, negative for what it takes.
    /// `None` if the amount exceeds the monetary range.
    pub fn value_pool_deltas(&self) -> Option<Vec<(BundleType, ZatBalance)>> {
        let amount = Zatoshis::from_u64(self.amount_zats()).ok()?;
        Some(match self {
            StakingAction::Create { .. } => vec![(BundleType::STAKED_POOL, -amount)],
            StakingAction::Withdraw { .. } => vec![(BundleType::UNSTAKED_POOL, amount.into())],
            StakingAction::ConvertFinalizerReward { .. } => vec![
                (BundleType::STAKED_POOL, -amount),
                (BundleType::FINALIZER_REWARDS_POOL, amount.into()),
            ],
            StakingAction::Redelegate { .. }
            | StakingAction::Unbond { .. }
            | StakingAction::PublishHotKey(_) => Vec::new(),
        })
    }

    /// Writes this action as a staking bundle's effecting data: the wire tag byte, then every field
    /// but the bond signature.
    pub fn write_effects<W: Write>(&self, mut writer: W) -> io::Result<()> {
        writer.write_u8(self.wire_tag())?;
        match self {
            StakingAction::Create { amount_zats, unique_pubkey, bond_salt, target_finalizer, tag, signature: _ } => {
                writer.write_all(unique_pubkey.as_bytes())?;
                writer.write_all(&bond_salt.0)?;
                writer.write_all(&tag.0)?;
                target_finalizer.write(&mut writer)?;
                writer.write_u64_le(*amount_zats)
            }
            StakingAction::Unbond { unique_pubkey, spends, signature: _ } => {
                writer.write_all(unique_pubkey.as_bytes())?;
                writer.write_all(spends.as_ref())
            }
            StakingAction::Withdraw { amount_zats, unique_pubkey, spends, signature: _ } => {
                writer.write_all(unique_pubkey.as_bytes())?;
                writer.write_u64_le(*amount_zats)?;
                writer.write_all(spends.as_ref())
            }
            StakingAction::Redelegate { unique_pubkey, from_finalizer, to_finalizer, spends, signature: _ } => {
                writer.write_all(unique_pubkey.as_bytes())?;
                from_finalizer.write(&mut writer)?;
                to_finalizer.write(&mut writer)?;
                writer.write_all(spends.as_ref())
            }
            StakingAction::ConvertFinalizerReward { unique_pubkey, bond_salt, tag, this_finalizer, amount_zats, last_conversion, finalizer_signature, signature: _ } => {
                writer.write_all(unique_pubkey.as_bytes())?;
                writer.write_all(&bond_salt.0)?;
                writer.write_all(&tag.0)?;
                writer.write_all(&this_finalizer.0)?;
                writer.write_u64_le(*amount_zats)?;
                writer.write_all(last_conversion.as_ref())?;
                writer.write_all(finalizer_signature.as_bytes())
            }
            StakingAction::PublishHotKey(certificate) => certificate.write(writer),
        }
    }

    /// Reads what [StakingAction::write_effects] writes, with no bond signature. A bond key
    /// tagged with any scheme but BLINCS is an error.
    pub fn read_effects<R: Read>(mut reader: R) -> io::Result<StakingAction> {
        fn array32<R: Read>(reader: &mut R) -> io::Result<[u8; 32]> {
            let mut bytes = [0u8; 32];
            reader.read_exact(&mut bytes)?;
            Ok(bytes)
        }
        fn bond_key<R: Read>(reader: &mut R) -> io::Result<BondKey> {
            let mut bytes = [0u8; BondKey::BYTES];
            reader.read_exact(&mut bytes)?;
            BondKey::from_bytes(&bytes).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a bond key is a tagged BLINCS key"))
        }

        let tag = reader.read_u8()?;
        let unknown_tag = || io::Error::new(io::ErrorKind::InvalidData, format!("unexpected staking action tag: {tag}"));
        let kind = StakingActionKind::try_from(tag).map_err(|()| unknown_tag())?;
        let signature = None;

        Ok(match kind {
            StakingActionKind::Null => return Err(unknown_tag()),
            StakingActionKind::Create => StakingAction::Create {
                unique_pubkey: bond_key(&mut reader)?,
                bond_salt: BondSalt(array32(&mut reader)?),
                tag: BondTag(array32(&mut reader)?),
                target_finalizer: FinalizerAddress::read(&mut reader)?,
                amount_zats: reader.read_u64_le()?,
                signature,
            },
            StakingActionKind::Unbond => StakingAction::Unbond {
                unique_pubkey: bond_key(&mut reader)?,
                spends: TxId::from_bytes(array32(&mut reader)?),
                signature,
            },
            StakingActionKind::Withdraw => StakingAction::Withdraw {
                unique_pubkey: bond_key(&mut reader)?,
                amount_zats: reader.read_u64_le()?,
                spends: TxId::from_bytes(array32(&mut reader)?),
                signature,
            },
            StakingActionKind::Redelegate => StakingAction::Redelegate {
                unique_pubkey: bond_key(&mut reader)?,
                from_finalizer: FinalizerAddress::read(&mut reader)?,
                to_finalizer: FinalizerAddress::read(&mut reader)?,
                spends: TxId::from_bytes(array32(&mut reader)?),
                signature,
            },
            StakingActionKind::ConvertFinalizerReward => StakingAction::ConvertFinalizerReward {
                unique_pubkey: bond_key(&mut reader)?,
                bond_salt: BondSalt(array32(&mut reader)?),
                tag: BondTag(array32(&mut reader)?),
                this_finalizer: PubKeyID(array32(&mut reader)?),
                amount_zats: reader.read_u64_le()?,
                last_conversion: TxId::from_bytes(array32(&mut reader)?),
                finalizer_signature: read_tagged_signature(&mut reader)?,
                signature,
            },
            StakingActionKind::PublishHotKey => {
                let certificate = crate::bft::hot_key::HotKeyCertificate::read(&mut reader)?;
                StakingAction::PublishHotKey(std::sync::Arc::new(certificate))
            }
        })
    }
}
impl std::fmt::Display for StakingAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        /// A field shown quoted by its type's Display: finalizer keys and txids byte-reversed,
        /// bond keys, salts and tags in stored order.
        struct Shown<'a>(&'a dyn std::fmt::Display);
        impl std::fmt::Debug for Shown<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "\"{}\"", self.0) }
        }
        /// A bond signature by its Debug, which is short; `None` until the action is signed.
        struct Signature<'a>(&'a Option<BondSignature>);
        impl std::fmt::Debug for Signature<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self.0 { Some(signature) => write!(f, "{signature:?}"), None => write!(f, "None") }
            }
        }

        let fmter = &mut f.debug_struct("StakingAction");

        match self {
            StakingAction::Create { amount_zats, unique_pubkey, bond_salt, target_finalizer, tag, signature } => {
                fmter.field("kind", &"Create");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Signature(signature));
                fmter.field("bond_salt", &Shown(bond_salt));
                fmter.field("tag", &Shown(tag));
                fmter.field("target_finalizer", target_finalizer);
                fmter.field("amount_zats", amount_zats);
            }
            StakingAction::Unbond { unique_pubkey, signature, spends } => {
                fmter.field("kind", &"Unbond");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Signature(signature));
                fmter.field("spends", &Shown(spends));
            }
            StakingAction::Withdraw { amount_zats, unique_pubkey, signature, spends } => {
                fmter.field("kind", &"Withdraw");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Signature(signature));
                fmter.field("amount_zats", amount_zats);
                fmter.field("spends", &Shown(spends));
            }
            StakingAction::Redelegate { unique_pubkey, signature, from_finalizer, to_finalizer, spends } => {
                fmter.field("kind", &"Redelegate");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Signature(signature));
                fmter.field("from_finalizer", from_finalizer);
                fmter.field("to_finalizer", to_finalizer);
                fmter.field("spends", &Shown(spends));
            }
            StakingAction::ConvertFinalizerReward { unique_pubkey, signature, bond_salt, tag, this_finalizer, amount_zats, last_conversion, finalizer_signature } => {
                fmter.field("kind", &"ConvertFinalizerReward");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Signature(signature));
                fmter.field("bond_salt", &Shown(bond_salt));
                fmter.field("tag", &Shown(tag));
                fmter.field("this_finalizer", &Shown(this_finalizer));
                fmter.field("amount_zats", amount_zats);
                fmter.field("last_conversion", &Shown(last_conversion));
                fmter.field("finalizer_signature", finalizer_signature);
            }
            StakingAction::PublishHotKey(certificate) => {
                fmter.field("kind", &"PublishHotKey");
                fmter.field("identity", &Shown(&PubKeyID(certificate.identity())));
                fmter.field("key_version", &certificate.key_version);
                fmter.field("hot_key", &certificate.hot_key);
                fmter.field("cold_key", &certificate.cold_key);
            }
        }
        fmter.finish()
    }
}

// `target_finalizer` is a finalizer address's text form, as a person copies it around; the wallet
// decodes it for its own network and chain ([FinalizerAddress::decode]).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum StakingActionRequest {
    Create{ amount_zats: u64, target_finalizer: std::string::String },
    Redelegate{ bond_key: BondKey, target_finalizer: std::string::String },
    Unbond{ bond_key: BondKey },
    Withdraw{ bond_key: BondKey },
    /// Converts the reward bank of the node's own finalizer; the wallet signs the conversion
    /// authorization with the node's finalizer key.
    ConvertFinalizerReward{ amount_zats: u64 },
    /// Converts the rewards of the finalizer at the address `finalizer`, on an authorization its
    /// hot key signed anywhere. `bond_salt` is the one `wallet_prepare_conversion` gave with the
    /// bond key that was signed over, `last_conversion` what `getfinalizerrewardbalance` said, and
    /// `finalizer_signature` the tagged signature as hex.
    ConvertFinalizerRewardSigned{
        amount_zats: u64,
        finalizer: std::string::String,
        bond_salt: BondSalt,
        #[serde(with = "crate::bft::serde_as::txid_reversed_hex")]
        last_conversion: TxId,
        finalizer_signature: std::string::String,
    },
    /// Publishes the certificate the node's cold key signs for its hot key of `key_version`, and
    /// makes that the newest key the node co-signs with.
    PublishHotKey{ key_version: u64 },
    /// Publishes a hot-key certificate already signed, by any custody of the cold key: its bytes
    /// (`bft::hot_key::HotKeyCertificate::to_bytes`) as hex.
    PublishHotKeyCertificate{ certificate: std::string::String },
}
