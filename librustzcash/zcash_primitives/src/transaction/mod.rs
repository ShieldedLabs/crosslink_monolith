//! Structs and methods for handling Zcash transactions.
pub mod builder;
pub mod components;
pub mod fees;
pub mod sighash;
pub mod sighash_v4;
pub mod sighash_v5;
pub mod sighash_vcrosslink;
pub mod sighash_v6;

pub mod txid;

#[cfg(any(test, feature = "test-dependencies"))]
pub mod tests;

use crate::encoding::{ReadBytesExt, WriteBytesExt};
use crate::bft::{BondKey, BondSalt, BondSignature, FinalizerAddress, PubKeyID};
use blake2b_simd::Hash as Blake2bHash;
use core::convert::TryFrom;
use core::fmt::Debug;
use core::ops::Deref;
use corez::io::{self, Read, Write};

use ::transparent::bundle::{self as transparent, OutPoint, TxIn, TxOut};
use zcash_encoding::{CompactSize, Vector};
use zcash_protocol::{
    consensus::{BlockHeight, BranchId, NetworkUpgrade, Parameters},
    value::{BalanceError, ZatBalance, Zatoshis},
};
// `valid_in_branch` matches on every branch by bare name.
use zcash_protocol::consensus::BranchId::*;

use self::{
    components::{
        orchard as orchard_serialization, sapling as sapling_serialization,
        sprout::{self, JsDescription},
    },
    txid::{BlockTxCommitmentDigester, TxIdDigester, to_txid},
};
use ::transparent::util::sha256d::{HashReader, HashWriter};

#[cfg(feature = "circuits")]
use ::sapling::builder as sapling_builder;

use zcash_protocol::constants::{
    V3_TX_VERSION, V3_VERSION_GROUP_ID, V4_TX_VERSION, V4_VERSION_GROUP_ID, V5_TX_VERSION,
    V5_VERSION_GROUP_ID,
    VCROSSLINK_TX_VERSION,
    VCROSSLINK_VERSION_GROUP_ID,
};

use zcash_protocol::constants::{V6_TX_VERSION, V6_VERSION_GROUP_ID};

pub use zcash_protocol::TxId;
use serde::Serialize;

/// The set of defined transaction format versions.
///
/// This is serialized in the first four or eight bytes of the transaction format, and
/// represents valid combinations of the `(overwintered, version, version_group_id)`
/// transaction fields. Note that this is not dependent on epoch, only on transaction encoding.
/// For example, if a particular epoch defines a new transaction version but also allows the
/// previous version, then only the new version would be added to this enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxVersion {
    /// Transaction versions allowed prior to Overwinter activation. The argument MUST be
    /// in the range `1..=0x7FFFFFFF`. Only versions 1 and 2 are defined; `3..=0x7FFFFFFF`
    /// was allowed by consensus but considered equivalent to 2. This is specified in
    /// [§ 7.1 Transaction Encoding and Consensus](https://zips.z.cash/protocol/protocol.pdf#txnencoding).
    Sprout(u32),
    /// Transaction version 3, which was introduced by the Overwinter network upgrade
    /// and allowed until Sapling activation. It is specified in
    /// [§ 7.1 Transaction Encoding and Consensus](https://zips.z.cash/protocol/protocol.pdf#txnencoding).
    V3,
    /// Transaction version 4, which was introduced by the Sapling network upgrade.
    /// It is specified in [§ 7.1 Transaction Encoding and Consensus](https://zips.z.cash/protocol/protocol.pdf#txnencoding).
    V4,
    /// Transaction version 5, which was introduced by the NU5 network upgrade.
    /// It is specified in [§ 7.1 Transaction Encoding and Consensus](https://zips.z.cash/protocol/protocol.pdf#txnencoding)
    /// and [ZIP 225](https://zips.z.cash/zip-0225).
    V5,
    /// Transaction version 6, specified in [ZIP 229](https://zips.z.cash/zip-0229).
    V6,
    VCrosslink,
    /// This version is used exclusively for in-development transaction
    /// serialization, and will never be active under the consensus rules.
    /// When new consensus transaction versions are added, all call sites
    /// using this constant should be inspected, and uses should be
    /// removed as appropriate in favor of the new transaction version.
    #[cfg(zcash_unstable = "zfuture")]
    ZFuture,
}

impl TxVersion {
    pub fn read<R: Read>(mut reader: R) -> io::Result<Self> {
        let header = reader.read_u32_le()?;
        let overwintered = (header >> 31) == 1;
        let version = header & 0x7FFFFFFF;

        if overwintered {
            match (version, reader.read_u32_le()?) {
                (V3_TX_VERSION, V3_VERSION_GROUP_ID) => Ok(TxVersion::V3),
                (V4_TX_VERSION, V4_VERSION_GROUP_ID) => Ok(TxVersion::V4),
                (V5_TX_VERSION, V5_VERSION_GROUP_ID) => Ok(TxVersion::V5),
                (V6_TX_VERSION, V6_VERSION_GROUP_ID) => Ok(TxVersion::V6),
                (VCROSSLINK_TX_VERSION, VCROSSLINK_VERSION_GROUP_ID) => Ok(TxVersion::VCrosslink),
                #[cfg(zcash_unstable = "zfuture")]
                (ZFUTURE_TX_VERSION, ZFUTURE_VERSION_GROUP_ID) => Ok(TxVersion::ZFuture),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Unknown transaction format",
                )),
            }
        } else if version >= 1 {
            Ok(TxVersion::Sprout(version))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown transaction format",
            ))
        }
    }

    pub fn header(&self) -> u32 {
        // After Sprout, the overwintered bit is always set.
        let overwintered = match self {
            TxVersion::Sprout(_) => 0,
            _ => 1 << 31,
        };

        overwintered
            | match self {
                TxVersion::Sprout(v) => *v,
                TxVersion::V3 => V3_TX_VERSION,
                TxVersion::V4 => V4_TX_VERSION,
                TxVersion::V5 => V5_TX_VERSION,
                TxVersion::V6 => V6_TX_VERSION,
                TxVersion::VCrosslink => VCROSSLINK_TX_VERSION,
                #[cfg(zcash_unstable = "zfuture")]
                TxVersion::ZFuture => ZFUTURE_TX_VERSION,
            }
    }

    pub fn version_group_id(&self) -> u32 {
        match self {
            TxVersion::Sprout(_) => 0,
            TxVersion::V3 => V3_VERSION_GROUP_ID,
            TxVersion::V4 => V4_VERSION_GROUP_ID,
            TxVersion::V5 => V5_VERSION_GROUP_ID,
            TxVersion::VCrosslink => VCROSSLINK_VERSION_GROUP_ID,
            TxVersion::V6 => V6_VERSION_GROUP_ID,
        }
    }

    pub fn write<W: Write>(&self, mut writer: W) -> io::Result<()> {
        writer.write_u32_le(self.header())?;
        match self {
            TxVersion::Sprout(_) => Ok(()),
            _ => writer.write_u32_le(self.version_group_id()),
        }
    }

    /// Returns `true` if this transaction version supports the Sprout protocol.
    pub fn has_sprout(&self) -> bool {
        match self {
            TxVersion::Sprout(v) => *v >= 2u32,
            TxVersion::V3 | TxVersion::V4 => true,
            TxVersion::V5 => false,
            TxVersion::VCrosslink => false,
            TxVersion::V6 => false,
        }
    }

    pub fn has_overwinter(&self) -> bool {
        !matches!(self, TxVersion::Sprout(_))
    }

    /// Returns `true` if this transaction version supports the Sapling protocol.
    pub fn has_sapling(&self) -> bool {
        match self {
            TxVersion::Sprout(_) | TxVersion::V3 => false,
            TxVersion::V4 => true,
            TxVersion::V5 => true,
            TxVersion::VCrosslink => true,
            TxVersion::V6 => true,
        }
    }

    /// Returns `true` if this transaction version supports the Orchard protocol.
    pub fn has_orchard(&self) -> bool {
        match self {
            TxVersion::Sprout(_) | TxVersion::V3 | TxVersion::V4 => false,
            TxVersion::V5 => true,
            TxVersion::VCrosslink => true,
            TxVersion::V6 => true,
        }
    }

    /// Returns `true` if this transaction version supports the Ironwood protocol.
    pub fn has_ironwood(&self) -> bool {
        match self {
            TxVersion::Sprout(_) | TxVersion::V3 | TxVersion::V4 | TxVersion::V5 => false,
            TxVersion::V6 | TxVersion::VCrosslink => true,
        }
    }

    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
    pub fn has_zip233(&self) -> bool {
        match self {
            TxVersion::Sprout(_) | TxVersion::V3 | TxVersion::V4 | TxVersion::V5 => false,
            TxVersion::V6 => true,
        }
    }

    /// Suggests the transaction version that should be used in the given Zcash epoch.
    pub fn suggested_for_branch(consensus_branch_id: BranchId) -> Self {
        match consensus_branch_id {
            BranchId::Sprout => TxVersion::Sprout(2),
            BranchId::Overwinter => TxVersion::V3,
            BranchId::Sapling | BranchId::Blossom | BranchId::Heartwood | BranchId::Canopy => {
                TxVersion::V4
            }
            BranchId::Nu5 => TxVersion::V5,
            BranchId::Nu6 => TxVersion::V5,
            BranchId::Nu6_1 => TxVersion::V5,
            BranchId::Nu6_2 => TxVersion::V5,
            BranchId::Nu6_3
            | BranchId::FeaturenetUpgrade1
            | BranchId::FeaturenetUpgrade2
            | BranchId::FeaturenetUpgrade3
            | BranchId::FeaturenetUpgrade4
            | BranchId::FeaturenetUpgrade5 | BranchId::FeaturenetUpgrade6 => TxVersion::V6,
            #[cfg(zcash_unstable = "nu7")]
            BranchId::Nu7 => TxVersion::V6,
        }
    }

    /// Returns `true` if this transaction version is valid for us in the specified consensus
    /// branch, `false` otherwise.
    pub fn valid_in_branch(&self, consensus_branch_id: BranchId) -> bool {
        // Note: we intentionally use `match` expressions instead of the `matches!`
        // macro below because we want exhaustivity.
        match self {
            TxVersion::Sprout(_) => consensus_branch_id == Sprout,
            TxVersion::V3 => consensus_branch_id == Overwinter,
            TxVersion::VCrosslink => matches!(
                consensus_branch_id,
                Nu6_3
                    | FeaturenetUpgrade1
                    | FeaturenetUpgrade2
                    | FeaturenetUpgrade3
                    | FeaturenetUpgrade4
                    | FeaturenetUpgrade5 | FeaturenetUpgrade6
            ),
            TxVersion::V4 => match consensus_branch_id {
                Sprout | Overwinter => false,
                Sapling | Blossom | Heartwood | Canopy | Nu5 | Nu6 | Nu6_1 | Nu6_2 => true,
                Nu6_3 | FeaturenetUpgrade1 | FeaturenetUpgrade2 | FeaturenetUpgrade3 | FeaturenetUpgrade4 | FeaturenetUpgrade5 | FeaturenetUpgrade6 => true,
                #[cfg(zcash_unstable = "nu7")]
                Nu7 => false, // ZIP 2003
            },
            TxVersion::V5 => match consensus_branch_id {
                Sprout | Overwinter | Sapling | Blossom | Heartwood | Canopy => false,
                Nu5 | Nu6 | Nu6_1 | Nu6_2 => true,
                Nu6_3 | FeaturenetUpgrade1 | FeaturenetUpgrade2 | FeaturenetUpgrade3 | FeaturenetUpgrade4 | FeaturenetUpgrade5 | FeaturenetUpgrade6 => true,
                #[cfg(zcash_unstable = "nu7")]
                Nu7 => true,
            },
            TxVersion::V6 => match consensus_branch_id {
                Sprout | Overwinter | Sapling | Blossom | Heartwood | Canopy | Nu5 | Nu6
                | Nu6_1 | Nu6_2 => false,
                Nu6_3 | FeaturenetUpgrade1 | FeaturenetUpgrade2 | FeaturenetUpgrade3 | FeaturenetUpgrade4 | FeaturenetUpgrade5 | FeaturenetUpgrade6 => true, // Ironwood / NU6.3
                #[cfg(zcash_unstable = "nu7")]
                Nu7 => true, // ZIP 230 or ZIP 248, whichever is chosen for activation
            },
        }
    }
}

/// Authorization state for a bundle of transaction data.
pub trait Authorization {
    type TransparentAuth: transparent::Authorization;
    type SaplingAuth: sapling::bundle::Authorization;
    type OrchardAuth: orchard::bundle::Authorization;
}

/// [`Authorization`] marker type for fully-authorized transactions.
#[derive(Clone, Debug)]
pub struct Authorized;

impl Authorization for Authorized {
    type TransparentAuth = transparent::Authorized;
    type SaplingAuth = sapling::bundle::Authorized;
    type OrchardAuth = orchard::bundle::Authorized;
}

/// [`Authorization`] marker type for non-coinbase transactions without authorization data.
///
/// Currently this includes Sapling proofs because the types in this crate support v4
/// transactions, which commit to the Sapling proofs in the transaction digest.
pub struct Unauthorized;

#[cfg(feature = "circuits")]
impl Authorization for Unauthorized {
    type TransparentAuth = ::transparent::builder::Unauthorized;
    type SaplingAuth =
        sapling_builder::InProgress<sapling_builder::Proven, sapling_builder::Unsigned>;
    type OrchardAuth =
        orchard::builder::InProgress<orchard::builder::Unproven, orchard::builder::Unauthorized>;
}

/// [`Authorization`] marker type for coinbase transactions without authorization data.
#[cfg(feature = "circuits")]
struct Coinbase;

#[cfg(feature = "circuits")]
impl Authorization for Coinbase {
    type TransparentAuth = ::transparent::builder::Coinbase;
    type SaplingAuth =
        sapling_builder::InProgress<sapling_builder::Proven, sapling_builder::Unsigned>;
    type OrchardAuth =
        orchard::builder::InProgress<orchard::builder::Unproven, orchard::builder::Unauthorized>;
}

/// A Zcash transaction.
#[derive(Debug)]
pub struct Transaction {
    txid: TxId,
    data: TransactionData<Authorized>,
}

impl Deref for Transaction {
    type Target = TransactionData<Authorized>;

    fn deref(&self) -> &TransactionData<Authorized> {
        &self.data
    }
}

impl PartialEq for Transaction {
    fn eq(&self, other: &Transaction) -> bool {
        self.txid == other.txid
    }
}

/// The information contained in a Zcash transaction.
#[derive(Debug)]
pub struct TransactionData<A: Authorization> {
    version: TxVersion,
    consensus_branch_id: BranchId,
    lock_time: u32,
    expiry_height: BlockHeight,
    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
    zip233_amount: Zatoshis,
    transparent_bundle: Option<transparent::Bundle<A::TransparentAuth>>,
    sprout_bundle: Option<sprout::Bundle>,
    sapling_bundle: Option<sapling::Bundle<A::SaplingAuth, ZatBalance>>,
    orchard_bundle: Option<orchard::bundle::Bundle<A::OrchardAuth, ZatBalance>>,
    ironwood_bundle: Option<orchard::bundle::Bundle<A::OrchardAuth, ZatBalance>>,
    staking_action: Option<StakingAction>,
    #[cfg(zcash_unstable = "zfuture")]
    tze_bundle: Option<tze::Bundle<A::TzeAuth>>,
}

impl Clone for TransactionData<Authorized> {
    fn clone(&self) -> Self {
        TransactionData {
            version: self.version,
            consensus_branch_id: self.consensus_branch_id,
            lock_time: self.lock_time,
            expiry_height: self.expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount: self.zip233_amount,
            transparent_bundle: self.transparent_bundle.clone(),
            sprout_bundle: self.sprout_bundle.clone(),
            sapling_bundle: self.sapling_bundle.clone(),
            orchard_bundle: self.orchard_bundle.clone(),
            ironwood_bundle: self.ironwood_bundle.clone(),
            staking_action: self.staking_action.clone(),
            #[cfg(zcash_unstable = "zfuture")]
            tze_bundle: self.tze_bundle.clone(),
        }
    }
}

impl Clone for Transaction {
    fn clone(&self) -> Self {
        // SAFETY: We're reconstructing the Transaction from its data.
        // The txid is deterministic from the data, so cloning data and
        // re-computing txid would be equivalent.
        Transaction {
            txid: self.txid,
            data: self.data.clone(),
        }
    }
}

impl<A: Authorization> TransactionData<A> {
    /// Constructs a `TransactionData` from its constituent parts.
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        version: TxVersion,
        consensus_branch_id: BranchId,
        lock_time: u32,
        expiry_height: BlockHeight,
        #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))] zip233_amount: Zatoshis,
        transparent_bundle: Option<transparent::Bundle<A::TransparentAuth>>,
        sprout_bundle: Option<sprout::Bundle>,
        sapling_bundle: Option<sapling::Bundle<A::SaplingAuth, ZatBalance>>,
        orchard_bundle: Option<orchard::Bundle<A::OrchardAuth, ZatBalance>>,
        staking_action: Option<StakingAction>,
    ) -> Self {
        TransactionData {
            version,
            consensus_branch_id,
            lock_time,
            expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount,
            transparent_bundle,
            sprout_bundle,
            sapling_bundle,
            orchard_bundle,
            ironwood_bundle: None,
            staking_action,
            #[cfg(zcash_unstable = "zfuture")]
            tze_bundle: None,
        }
    }

    /// Constructs a V6 [`TransactionData`] from its constituent parts,
    /// including the Ironwood bundle.
    ///
    /// Both the Orchard and Ironwood bundle fields use [`orchard::Bundle`], but
    /// they are distinct V6 transaction fields with distinct bundle versions.
    /// The `orchard_bundle` argument must contain a bundle constructed for
    /// [`orchard::bundle::BundleVersion::orchard_v3`], while `ironwood_bundle`
    /// must contain a bundle constructed for
    /// [`orchard::bundle::BundleVersion::ironwood_v3`]. Supplying a bundle for
    /// the wrong field is invalid and can be rejected by later serialization or
    /// commitment construction because the bundle flags and domains are protocol
    /// specific.
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts_v6(
        consensus_branch_id: BranchId,
        lock_time: u32,
        expiry_height: BlockHeight,
        #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))] zip233_amount: Zatoshis,
        transparent_bundle: Option<transparent::Bundle<A::TransparentAuth>>,
        sapling_bundle: Option<sapling::Bundle<A::SaplingAuth, ZatBalance>>,
        orchard_bundle: Option<orchard::Bundle<A::OrchardAuth, ZatBalance>>,
        ironwood_bundle: Option<orchard::Bundle<A::OrchardAuth, ZatBalance>>,
    ) -> Self {
        TransactionData {
            version: TxVersion::V6,
            consensus_branch_id,
            lock_time,
            expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount,
            staking_action: None,
            transparent_bundle,
            sprout_bundle: None,
            sapling_bundle,
            orchard_bundle,
            ironwood_bundle,
        }
    }

    /// Returns the transaction version.
    pub fn version(&self) -> TxVersion {
        self.version
    }

    /// Returns the Zcash epoch that this transaction can be mined in.
    pub fn consensus_branch_id(&self) -> BranchId {
        self.consensus_branch_id
    }

    pub fn lock_time(&self) -> u32 {
        self.lock_time
    }

    pub fn expiry_height(&self) -> BlockHeight {
        self.expiry_height
    }

    pub fn transparent_bundle(&self) -> Option<&transparent::Bundle<A::TransparentAuth>> {
        self.transparent_bundle.as_ref()
    }

    pub fn sprout_bundle(&self) -> Option<&sprout::Bundle> {
        self.sprout_bundle.as_ref()
    }

    pub fn sapling_bundle(&self) -> Option<&sapling::Bundle<A::SaplingAuth, ZatBalance>> {
        self.sapling_bundle.as_ref()
    }

    pub fn orchard_bundle(&self) -> Option<&orchard::Bundle<A::OrchardAuth, ZatBalance>> {
        self.orchard_bundle.as_ref()
    }

    pub fn ironwood_bundle(&self) -> Option<&orchard::Bundle<A::OrchardAuth, ZatBalance>> {
        self.ironwood_bundle.as_ref()
    }

    pub fn staking_action(&self) -> Option<StakingAction> {
        self.staking_action.clone()
    }

    #[cfg(all(
        any(zcash_unstable = "nu7", zcash_unstable = "zfuture"),
        feature = "zip-233"
    ))]
    pub fn zip233_amount(&self) -> Zatoshis {
        self.zip233_amount
    }

    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
    pub fn zip233_amount(&self) -> Zatoshis {
        self.zip233_amount
    }

    /// Returns the total fees paid by the transaction, given a function that can be used to
    /// retrieve the value of previous transactions' transparent outputs that are being spent in
    /// this transaction.
    pub fn fee_paid<E, F>(&self, get_prevout: F) -> Result<Option<Zatoshis>, E>
    where
        E: From<BalanceError>,
        F: FnMut(&OutPoint) -> Result<Option<Zatoshis>, E>,
    {
        let transparent_balance = self.transparent_bundle.as_ref().map_or_else(
            || Ok(Some(ZatBalance::zero())),
            |b| b.value_balance(get_prevout),
        )?;

        transparent_balance
            .map(|transparent_balance| {
                let value_balances = [
                    transparent_balance,
                    self.sprout_bundle.as_ref().map_or_else(
                        || Ok(ZatBalance::zero()),
                        |b| b.value_balance().ok_or(BalanceError::Overflow),
                    )?,
                    self.sapling_bundle
                        .as_ref()
                        .map_or_else(ZatBalance::zero, |b| *b.value_balance()),
                    self.orchard_bundle
                        .as_ref()
                        .map_or_else(ZatBalance::zero, |b| *b.value_balance()),
                    self.ironwood_bundle
                        .as_ref()
                        .map_or_else(ZatBalance::zero, |b| *b.value_balance()),
                    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
                    -ZatBalance::from(self.zip233_amount),
                ];

                let overall_balance = value_balances
                    .iter()
                    .sum::<Option<_>>()
                    .ok_or(BalanceError::Overflow)?;

                Zatoshis::try_from(overall_balance).map_err(|_| BalanceError::Underflow)
            })
            .transpose()
            .map_err(E::from)
    }

    /// Computes this transaction's digest using the provided digest strategy.
    ///
    /// Version 6 transactions include the Ironwood bundle digest as a separate
    /// Orchard-shaped digest with Ironwood personalization. Earlier transaction
    /// versions do not include Ironwood in their digest.
    pub fn digest<D: TransactionDigest<A>>(&self, digester: D) -> D::Digest {
        digester.combine(
            digester.digest_header(
                self.version,
                self.consensus_branch_id,
                self.lock_time,
                self.expiry_height,
                #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
                &self.zip233_amount,
            ),
            digester.digest_transparent(self.transparent_bundle.as_ref()),
            digester.digest_sapling(self.version, self.sapling_bundle.as_ref()),
            digester.digest_orchard(self.version, self.orchard_bundle.as_ref()),
            digester.digest_ironwood(self.ironwood_bundle.as_ref()),
            digester.digest_crosslink(&self.staking_action),
            #[cfg(zcash_unstable = "zfuture")]
            digester.digest_tze(self.tze_bundle.as_ref()),
        )
    }

    /// Changes the consensus branch ID stored in this transaction for pre-v5 transactions.
    ///
    /// This can be used to fix an incorrect value passed to [`Transaction::read`]. Just
    /// like that method, this method does nothing for v5+ transactions.
    pub(crate) fn fix_consensus_branch_id(mut self, consensus_branch_id: BranchId) -> Self {
        match self.version() {
            TxVersion::Sprout(_) | TxVersion::V3 | TxVersion::V4 => {
                self.consensus_branch_id = consensus_branch_id;
            }
            // All later tx versions directly commit to the consensus branch ID, so what
            // we parse is what we trust.
            _ => (),
        }
        self
    }

    /// Maps the bundles from one type to another.
    ///
    /// This shouldn't be necessary for most use cases; it is provided for handling the
    /// cross-FFI builder logic in `zcashd`.
    ///
    /// `f_orchard` is also applied to the Ironwood bundle because Ironwood is
    /// represented with the Orchard bundle type.
    pub fn map_bundles<B: Authorization>(
        self,
        f_transparent: impl FnOnce(
            Option<transparent::Bundle<A::TransparentAuth>>,
        ) -> Option<transparent::Bundle<B::TransparentAuth>>,
        f_sapling: impl FnOnce(
            Option<sapling::Bundle<A::SaplingAuth, ZatBalance>>,
        ) -> Option<sapling::Bundle<B::SaplingAuth, ZatBalance>>,
        mut f_orchard: impl FnMut(
            Option<orchard::bundle::Bundle<A::OrchardAuth, ZatBalance>>,
        )
            -> Option<orchard::bundle::Bundle<B::OrchardAuth, ZatBalance>>,
    ) -> TransactionData<B> {
        TransactionData {
            version: self.version,
            consensus_branch_id: self.consensus_branch_id,
            lock_time: self.lock_time,
            expiry_height: self.expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount: self.zip233_amount,
            transparent_bundle: f_transparent(self.transparent_bundle),
            sprout_bundle: self.sprout_bundle,
            sapling_bundle: f_sapling(self.sapling_bundle),
            orchard_bundle: f_orchard(self.orchard_bundle),
            ironwood_bundle: f_orchard(self.ironwood_bundle),
            staking_action: self.staking_action,
            #[cfg(zcash_unstable = "zfuture")]
            tze_bundle: f_tze(self.tze_bundle),
        }
    }

    /// Maps the bundles from one type to another with fallible closures.
    ///
    /// This shouldn't be necessary for most use cases; it is provided for handling the
    /// transaction extraction logic in the `pczt` crate.
    ///
    /// `f_orchard` is also applied to the Ironwood bundle because Ironwood is
    /// represented with the Orchard bundle type.
    pub fn try_map_bundles<B: Authorization, E>(
        self,
        f_transparent: impl FnOnce(
            Option<transparent::Bundle<A::TransparentAuth>>,
        )
            -> Result<Option<transparent::Bundle<B::TransparentAuth>>, E>,
        f_sapling: impl FnOnce(
            Option<sapling::Bundle<A::SaplingAuth, ZatBalance>>,
        )
            -> Result<Option<sapling::Bundle<B::SaplingAuth, ZatBalance>>, E>,
        mut f_orchard: impl FnMut(
            Option<orchard::bundle::Bundle<A::OrchardAuth, ZatBalance>>,
        ) -> Result<
            Option<orchard::bundle::Bundle<B::OrchardAuth, ZatBalance>>,
            E,
        >,
    ) -> Result<TransactionData<B>, E> {
        Ok(TransactionData {
            version: self.version,
            consensus_branch_id: self.consensus_branch_id,
            lock_time: self.lock_time,
            expiry_height: self.expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount: self.zip233_amount,
            transparent_bundle: f_transparent(self.transparent_bundle)?,
            sprout_bundle: self.sprout_bundle,
            sapling_bundle: f_sapling(self.sapling_bundle)?,
            orchard_bundle: f_orchard(self.orchard_bundle)?,
            ironwood_bundle: f_orchard(self.ironwood_bundle)?,
            staking_action: self.staking_action,
            #[cfg(zcash_unstable = "zfuture")]
            tze_bundle: f_tze(self.tze_bundle)?,
        })
    }

    pub fn map_authorization<B: Authorization>(
        self,
        f_transparent: impl transparent::MapAuth<A::TransparentAuth, B::TransparentAuth>,
        mut f_sapling: impl sapling_serialization::MapAuth<A::SaplingAuth, B::SaplingAuth>,
        mut f_orchard: impl orchard_serialization::MapAuth<A::OrchardAuth, B::OrchardAuth>,
    ) -> TransactionData<B> {
        TransactionData {
            version: self.version,
            consensus_branch_id: self.consensus_branch_id,
            lock_time: self.lock_time,
            expiry_height: self.expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount: self.zip233_amount,
            transparent_bundle: self
                .transparent_bundle
                .map(|b| b.map_authorization(f_transparent)),
            sprout_bundle: self.sprout_bundle,
            sapling_bundle: self.sapling_bundle.map(|b| {
                b.map_authorization(
                    &mut f_sapling,
                    |f, p| f.map_spend_proof(p),
                    |f, p| f.map_output_proof(p),
                    |f, s| f.map_auth_sig(s),
                    |f, a| f.map_authorization(a),
                )
            }),
            orchard_bundle: self.orchard_bundle.map(|b| {
                b.map_authorization(
                    &mut f_orchard,
                    |f, _, s| f.map_spend_auth(s),
                    |f, a| f.map_authorization(a),
                )
            }),
            ironwood_bundle: self.ironwood_bundle.map(|b| {
                b.map_authorization(
                    &mut f_orchard,
                    |f, _, s| f.map_spend_auth(s),
                    |f, a| f.map_authorization(a),
                )
            }),
            staking_action: self.staking_action,
            #[cfg(zcash_unstable = "zfuture")]
            tze_bundle: self.tze_bundle.map(|b| b.map_authorization(f_tze)),
        }
    }
}

impl<A: Authorization> TransactionData<A> {
    pub fn sapling_value_balance(&self) -> ZatBalance {
        self.sapling_bundle
            .as_ref()
            .map_or(ZatBalance::zero(), |b| *b.value_balance())
    }
}

impl TransactionData<Authorized> {
    pub fn freeze(self) -> io::Result<Transaction> {
        Transaction::from_data(self)
    }
}

struct V6HeaderFragment {
    consensus_branch_id: BranchId,
    lock_time: u32,
    expiry_height: BlockHeight,
    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
    zip233_amount: Zatoshis,
}

impl Transaction {
    fn from_data(data: TransactionData<Authorized>) -> io::Result<Self> {
        match data.version {
            TxVersion::Sprout(_) | TxVersion::V3 | TxVersion::V4 => Self::from_data_v4(data),
            TxVersion::V5 => Ok(Self::from_data_v5(data)),
            TxVersion::VCrosslink => Ok(Self::from_data_vcrosslink(data)),
            TxVersion::V6 => Ok(Self::from_data_v6(data)),
        }
    }

    fn from_data_v4(data: TransactionData<Authorized>) -> io::Result<Self> {
        let mut tx = Transaction {
            txid: TxId::from_bytes([0; 32]),
            data,
        };
        let mut writer = HashWriter::default();
        tx.write(&mut writer)?;
        tx.txid = TxId::from_bytes(writer.into_hash().into());
        Ok(tx)
    }

    fn from_data_v5(data: TransactionData<Authorized>) -> Self {
        let txid = to_txid(
            data.version,
            data.consensus_branch_id,
            &data.digest(TxIdDigester),
        );

        Transaction { txid, data }
    }

    fn from_data_vcrosslink(data: TransactionData<Authorized>) -> Self {
        let txid = to_txid(
            data.version,
            data.consensus_branch_id,
            &data.digest(TxIdDigester),
        );

        Transaction { txid, data }
    }

    fn from_data_v6(data: TransactionData<Authorized>) -> Self {
        let txid = to_txid(
            data.version,
            data.consensus_branch_id,
            &data.digest(TxIdDigester),
        );

        Transaction { txid, data }
    }

    pub fn into_data(self) -> TransactionData<Authorized> {
        self.data
    }

    pub fn txid(&self) -> TxId {
        self.txid
    }

    pub fn read<R: Read>(reader: R, consensus_branch_id: BranchId) -> io::Result<Self> {
        let mut reader = HashReader::new(reader);

        let version = TxVersion::read(&mut reader)?;
        match version {
            TxVersion::Sprout(_) | TxVersion::V3 | TxVersion::V4 => {
                Self::read_v4(reader, version, consensus_branch_id)
            }
            TxVersion::V5 => Self::read_v5(reader.into_base_reader(), version),
            TxVersion::VCrosslink => Self::read_vcrosslink(reader.into_base_reader(), version),
            TxVersion::V6 => Self::read_v6(reader.into_base_reader(), version),
        }
    }

    #[allow(clippy::redundant_closure)]
    fn read_v4<R: Read>(
        mut reader: HashReader<R>,
        version: TxVersion,
        consensus_branch_id: BranchId,
    ) -> io::Result<Self> {
        let transparent_bundle = Self::read_transparent(&mut reader)?;

        let lock_time = reader.read_u32_le()?;
        let expiry_height: BlockHeight = if version.has_overwinter() {
            reader.read_u32_le()?.into()
        } else {
            0u32.into()
        };

        let (value_balance, shielded_spends, shielded_outputs) =
            sapling_serialization::read_v4_components(&mut reader, version.has_sapling())?;

        let sprout_bundle = if version.has_sprout() {
            let joinsplits = Vector::read(&mut reader, |r| {
                JsDescription::read(r, version.has_sapling())
            })?;

            if !joinsplits.is_empty() {
                let mut bundle = sprout::Bundle {
                    joinsplits,
                    joinsplit_pubkey: [0; 32],
                    joinsplit_sig: [0; 64],
                };
                reader.read_exact(&mut bundle.joinsplit_pubkey)?;
                reader.read_exact(&mut bundle.joinsplit_sig)?;
                Some(bundle)
            } else {
                None
            }
        } else {
            None
        };

        let binding_sig = if version.has_sapling()
            && !(shielded_spends.is_empty() && shielded_outputs.is_empty())
        {
            let mut sig = [0; 64];
            reader.read_exact(&mut sig)?;
            Some(redjubjub::Signature::from(sig))
        } else {
            None
        };

        let mut txid = [0; 32];
        let hash_bytes = reader.into_hash();
        txid.copy_from_slice(&hash_bytes);

        Ok(Transaction {
            txid: TxId::from_bytes(txid),
            data: TransactionData {
                version,
                consensus_branch_id,
                lock_time,
                expiry_height,
                #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
                zip233_amount: Zatoshis::ZERO,
                transparent_bundle,
                sprout_bundle,
                sapling_bundle: binding_sig.and_then(|binding_sig| {
                    sapling::Bundle::from_parts(
                        shielded_spends,
                        shielded_outputs,
                        value_balance,
                        sapling::bundle::Authorized { binding_sig },
                    )
                }),
                orchard_bundle: None,
                ironwood_bundle: None,
                staking_action: None,
                #[cfg(zcash_unstable = "zfuture")]
                tze_bundle: None,
            },
        })
    }

    fn read_transparent<R: Read>(
        mut reader: R,
    ) -> io::Result<Option<transparent::Bundle<transparent::Authorized>>> {
        let vin = Vector::read(&mut reader, TxIn::read)?;
        let vout = Vector::read(&mut reader, TxOut::read)?;
        Ok(if vin.is_empty() && vout.is_empty() {
            None
        } else {
            Some(transparent::Bundle {
                vin,
                vout,
                authorization: transparent::Authorized,
            })
        })
    }

    fn read_amount<R: Read>(mut reader: R) -> io::Result<ZatBalance> {
        let mut tmp = [0; 8];
        reader.read_exact(&mut tmp)?;
        ZatBalance::from_i64_le_bytes(tmp)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "valueBalance out of range"))
    }

    fn read_v5<R: Read>(mut reader: R, version: TxVersion) -> io::Result<Self> {
        let (consensus_branch_id, lock_time, expiry_height) =
            Self::read_header_fragment(&mut reader)?;

        #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
        let zip233_amount = Zatoshis::ZERO;

        let transparent_bundle = Self::read_transparent(&mut reader)?;
        let sapling_bundle = sapling_serialization::read_v5_bundle(&mut reader)?;
        let orchard_bundle =
            orchard_serialization::read_v5_bundle(&mut reader, consensus_branch_id)?;

        let data = TransactionData {
            version,
            consensus_branch_id,
            lock_time,
            expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount,
            transparent_bundle,
            sprout_bundle: None,
            sapling_bundle,
            orchard_bundle,
            ironwood_bundle: None,
            staking_action: None,
            #[cfg(zcash_unstable = "zfuture")]
            tze_bundle: None,
        };

        Ok(Self::from_data_v5(data))
    }

    fn read_vcrosslink<R: Read>(mut reader: R, version: TxVersion) -> io::Result<Self> {
        let (consensus_branch_id, lock_time, expiry_height) =
            Self::read_header_fragment(&mut reader)?;

        #[cfg(all(
            any(zcash_unstable = "nu7", zcash_unstable = "zfuture"),
            feature = "zip-233"
        ))]
        let zip233_amount = Zatoshis::ZERO;

        let transparent_bundle = Self::read_transparent(&mut reader)?;
        let sapling_bundle = sapling_serialization::read_v5_bundle(&mut reader)?;
        let orchard_bundle = orchard_serialization::read_vcrosslink_bundle(
            &mut reader,
            consensus_branch_id,
            orchard::ValuePool::Orchard,
        )?;
        let ironwood_bundle = orchard_serialization::read_vcrosslink_bundle(
            &mut reader,
            consensus_branch_id,
            orchard::ValuePool::Ironwood,
        )?;
        let staking_action = StakingAction::read(&mut reader)?;

        let data = TransactionData {
            version,
            ironwood_bundle,
            staking_action,
            consensus_branch_id,
            lock_time,
            expiry_height,
            #[cfg(all(
                any(zcash_unstable = "nu7", zcash_unstable = "zfuture"),
                feature = "zip-233"
            ))]
            zip233_amount,
            transparent_bundle,
            sprout_bundle: None,
            sapling_bundle,
            orchard_bundle,
            #[cfg(zcash_unstable = "zfuture")]
            tze_bundle: None,
        };

        Ok(Self::from_data_vcrosslink(data))
    }

    fn read_v6<R: Read>(mut reader: R, version: TxVersion) -> io::Result<Self> {
        let header_fragment = Self::read_v6_header_fragment(&mut reader)?;

        let transparent_bundle = Self::read_transparent(&mut reader)?;
        let sapling_bundle = sapling_serialization::read_v5_bundle(&mut reader)?;
        let orchard_bundle = orchard_serialization::read_v6_bundle(
            &mut reader,
            header_fragment.consensus_branch_id,
            orchard::ValuePool::Orchard,
        )?;
        let ironwood_bundle = orchard_serialization::read_v6_bundle(
            &mut reader,
            header_fragment.consensus_branch_id,
            orchard::ValuePool::Ironwood,
        )?;

        let data = TransactionData {
            version,
            staking_action: None,
            consensus_branch_id: header_fragment.consensus_branch_id,
            lock_time: header_fragment.lock_time,
            expiry_height: header_fragment.expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount: header_fragment.zip233_amount,
            transparent_bundle,
            sprout_bundle: None,
            sapling_bundle,
            orchard_bundle,
            ironwood_bundle,
        };

        Ok(Self::from_data_v6(data))
    }

    /// Utility function for reading header data common to v5 and v6 transactions.
    fn read_header_fragment<R: Read>(mut reader: R) -> io::Result<(BranchId, u32, BlockHeight)> {
        let consensus_branch_id = reader.read_u32_le().and_then(|value| {
            BranchId::try_from(value).map_err(|_e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    #[cfg(not(feature = "std"))]
                    "invalid consensus branch id",
                    #[cfg(feature = "std")]
                    format!(
                        "invalid consensus branch id 0x{}",
                        hex::encode(value.to_be_bytes())
                    ),
                )
            })
        })?;
        let lock_time = reader.read_u32_le()?;
        let expiry_height: BlockHeight = reader.read_u32_le()?.into();
        Ok((consensus_branch_id, lock_time, expiry_height))
    }

    fn read_v6_header_fragment<R: Read>(mut reader: R) -> io::Result<V6HeaderFragment> {
        let (consensus_branch_id, lock_time, expiry_height) =
            Self::read_header_fragment(&mut reader)?;

        Ok(V6HeaderFragment {
            consensus_branch_id,
            lock_time,
            expiry_height,
            #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
            zip233_amount: Self::read_zip233_amount(&mut reader)?,
        })
    }

    #[cfg(feature = "temporary-zcashd")]
    pub fn temporary_zcashd_read_v5_sapling<R: Read>(
        reader: R,
    ) -> io::Result<Option<sapling::Bundle<sapling::bundle::Authorized, ZatBalance>>> {
        sapling_serialization::read_v5_bundle(reader)
    }

    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
    fn read_zip233_amount<R: Read>(mut reader: R) -> io::Result<Zatoshis> {
        Zatoshis::from_u64(reader.read_u64_le()?)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "zip233Amount out of range"))
    }

    pub fn write<W: Write>(&self, writer: W) -> io::Result<()> {
        match self.version {
            TxVersion::Sprout(_) | TxVersion::V3 | TxVersion::V4 => self.write_v4(writer),
            TxVersion::V5 => self.write_v5(writer),
            TxVersion::VCrosslink => self.write_vcrosslink(writer),
            TxVersion::V6 => self.write_v6(writer),
        }
    }

    pub fn write_v4<W: Write>(&self, mut writer: W) -> io::Result<()> {
        if self.orchard_bundle.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Orchard components cannot be present when serializing to the V4 transaction format.",
            ));
        }

        self.version.write(&mut writer)?;

        self.write_transparent(&mut writer)?;
        writer.write_u32_le(self.lock_time)?;
        if self.version.has_overwinter() {
            writer.write_u32_le(u32::from(self.expiry_height))?;
        }

        sapling_serialization::write_v4_components(
            &mut writer,
            self.sapling_bundle.as_ref(),
            self.version.has_sapling(),
        )?;

        if self.version.has_sprout() {
            if let Some(bundle) = self.sprout_bundle.as_ref() {
                Vector::write(&mut writer, &bundle.joinsplits, |w, e| e.write(w))?;
                writer.write_all(&bundle.joinsplit_pubkey)?;
                writer.write_all(&bundle.joinsplit_sig)?;
            } else {
                CompactSize::write(&mut writer, 0)?;
            }
        }

        if self.version.has_sapling()
            && let Some(bundle) = self.sapling_bundle.as_ref()
        {
            writer.write_all(&<[u8; 64]>::from(bundle.authorization().binding_sig))?;
        }

        Ok(())
    }

    pub fn write_transparent<W: Write>(&self, mut writer: W) -> io::Result<()> {
        if let Some(bundle) = &self.transparent_bundle {
            Vector::write(&mut writer, &bundle.vin, |w, e| e.write(w))?;
            Vector::write(&mut writer, &bundle.vout, |w, e| e.write(w))?;
        } else {
            CompactSize::write(&mut writer, 0)?;
            CompactSize::write(&mut writer, 0)?;
        }

        Ok(())
    }

    pub fn write_v5<W: Write>(&self, mut writer: W) -> io::Result<()> {
        if self.sprout_bundle.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Sprout components cannot be present when serializing to the V5 transaction format.",
            ));
        }
        self.write_v5_header(&mut writer)?;
        self.write_transparent(&mut writer)?;
        self.write_v5_sapling(&mut writer)?;
        orchard_serialization::write_v5_bundle(self.orchard_bundle.as_ref(), &mut writer)?;

        Ok(())
    }

    pub fn write_vcrosslink<W: Write>(&self, mut writer: W) -> io::Result<()> {
        if self.sprout_bundle.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Sprout components cannot be present when serializing to the V5 transaction format.",
            ));
        }
        self.write_vcrosslink_header(&mut writer)?;
        self.write_transparent(&mut writer)?;
        self.write_v5_sapling(&mut writer)?;
        orchard_serialization::write_vcrosslink_bundle(self.orchard_bundle.as_ref(), &mut writer)?;
        // The Ironwood bundle sits between the Orchard bundle and the Crosslink extras, exactly as
        // `read_vcrosslink` expects and as `write_v6` orders them. Omitting it here desynchronised
        // the writer from its own reader.
        orchard_serialization::write_vcrosslink_bundle(self.ironwood_bundle.as_ref(), &mut writer)?;
        StakingAction::write(&self.staking_action, &mut writer)?;

        Ok(())
    }

    pub fn write_v6<W: Write>(&self, mut writer: W) -> io::Result<()> {
        if self.sprout_bundle.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Sprout components cannot be present when serializing to the V6 transaction format.",
            ));
        }
        self.write_v6_header(&mut writer)?;

        self.write_transparent(&mut writer)?;
        self.write_v5_sapling(&mut writer)?;
        orchard_serialization::write_v6_bundle(self.orchard_bundle.as_ref(), &mut writer)?;
        orchard_serialization::write_v6_bundle(self.ironwood_bundle.as_ref(), &mut writer)?;

        Ok(())
    }

    pub fn write_v5_header<W: Write>(&self, mut writer: W) -> io::Result<()> {
        self.version.write(&mut writer)?;
        writer.write_u32_le(u32::from(self.consensus_branch_id))?;
        writer.write_u32_le(self.lock_time)?;
        writer.write_u32_le(u32::from(self.expiry_height))?;
        Ok(())
    }

    pub fn write_vcrosslink_header<W: Write>(&self, mut writer: W) -> io::Result<()> {
        self.version.write(&mut writer)?;
        writer.write_u32_le(u32::from(self.consensus_branch_id))?;
        writer.write_u32_le(self.lock_time)?;
        writer.write_u32_le(u32::from(self.expiry_height))?;
        Ok(())
    }

    pub fn write_v6_header<W: Write>(&self, mut writer: W) -> io::Result<()> {
        self.version.write(&mut writer)?;
        writer.write_u32_le(u32::from(self.consensus_branch_id))?;
        writer.write_u32_le(self.lock_time)?;
        writer.write_u32_le(u32::from(self.expiry_height))?;

        #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
        writer.write_u64_le(self.zip233_amount.into())?;
        Ok(())
    }

    #[cfg(feature = "temporary-zcashd")]
    pub fn temporary_zcashd_write_v5_sapling<W: Write>(
        sapling_bundle: Option<&sapling::Bundle<sapling::bundle::Authorized, ZatBalance>>,
        writer: W,
    ) -> io::Result<()> {
        sapling_serialization::write_v5_bundle(writer, sapling_bundle)
    }

    pub fn write_v5_sapling<W: Write>(&self, writer: W) -> io::Result<()> {
        sapling_serialization::write_v5_bundle(writer, self.sapling_bundle.as_ref())
    }

    // TODO: should this be moved to `from_data` and stored?
    pub fn auth_commitment(&self) -> Blake2bHash {
        self.data.digest(BlockTxCommitmentDigester)
    }
}

#[derive(Clone, Debug)]
pub struct TransparentDigests<A> {
    pub prevouts_digest: A,
    pub sequence_digest: A,
    pub outputs_digest: A,
}

#[derive(Clone, Debug)]
pub struct TxDigests<A> {
    pub header_digest: A,
    pub transparent_digests: Option<TransparentDigests<A>>,
    pub sapling_digest: Option<A>,
    pub orchard_digest: Option<A>,
    /// The digest of the Ironwood bundle used by version 6 transactions.
    ///
    /// This is `None` when the transaction has no Ironwood bundle. When a version 6 transaction
    /// ID is derived from these digests, `None` is combined as the empty Ironwood bundle digest
    /// using the Ironwood bundle personalization.
    pub ironwood_digest: Option<A>,
    pub crosslink_digest: Option<A>,
    #[cfg(zcash_unstable = "zfuture")]
    pub tze_digests: Option<TzeDigests<A>>,
}

pub trait TransactionDigest<A: Authorization> {
    type HeaderDigest;
    type TransparentDigest;
    type SaplingDigest;
    type OrchardDigest;
    /// The digest type produced for the Ironwood bundle in version 6 transactions.
    type IronwoodDigest;

    type CrosslinkDigest;

    #[cfg(zcash_unstable = "zfuture")]
    type TzeDigest;

    type Digest;

    fn digest_header(
        &self,
        version: TxVersion,
        consensus_branch_id: BranchId,
        lock_time: u32,
        expiry_height: BlockHeight,
        #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))] zip233_amount: &Zatoshis,
    ) -> Self::HeaderDigest;

    fn digest_transparent(
        &self,
        transparent_bundle: Option<&transparent::Bundle<A::TransparentAuth>>,
    ) -> Self::TransparentDigest;

    fn digest_sapling(
        &self,
        version: TxVersion,
        sapling_bundle: Option<&sapling::Bundle<A::SaplingAuth, ZatBalance>>,
    ) -> Self::SaplingDigest;

    fn digest_orchard(
        &self,
        version: TxVersion,
        orchard_bundle: Option<&orchard::Bundle<A::OrchardAuth, ZatBalance>>,
    ) -> Self::OrchardDigest;

    /// Computes the digest for the Ironwood bundle.
    ///
    /// Ironwood bundles are Orchard-shaped, but they use a distinct bundle personalization.
    /// Transaction ID digesters should return `None` when no Ironwood bundle is present;
    /// version 6 transaction ID combination substitutes the empty Ironwood bundle digest for
    /// `None`. Transaction commitment digesters may instead return an empty authorizing data
    /// digest when no Ironwood bundle is present, and may use a different anchor commitment
    /// policy than transaction ID digesters.
    fn digest_ironwood(
        &self,
        ironwood_bundle: Option<&orchard::Bundle<A::OrchardAuth, ZatBalance>>,
    ) -> Self::IronwoodDigest;

    fn digest_crosslink(
        &self,
        staking_action: &Option<StakingAction>
    ) -> Self::CrosslinkDigest;

    #[cfg(zcash_unstable = "zfuture")]
    fn digest_tze(&self, tze_bundle: Option<&tze::Bundle<A::TzeAuth>>) -> Self::TzeDigest;

    fn combine(
        &self,
        header_digest: Self::HeaderDigest,
        transparent_digest: Self::TransparentDigest,
        sapling_digest: Self::SaplingDigest,
        orchard_digest: Self::OrchardDigest,
        ironwood_digest: Self::IronwoodDigest,
        crosslink_digest: Self::CrosslinkDigest,
        #[cfg(zcash_unstable = "zfuture")] tze_digest: Self::TzeDigest,
    ) -> Self::Digest;
}

pub enum DigestError {
    NotSigned,
}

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
    CreateNewDelegationBond,
    BeginDelegationUnbonding,
    WithdrawDelegationBond,
    RetargetDelegationBond,

    ConvertFinalizerRewardToDelegationBond,

    PublishHotKey,
}
impl From<StakingActionKind> for u8 {
    fn from(v: StakingActionKind) -> u8 {
        match v {
            StakingActionKind::Null => 0,
            StakingActionKind::CreateNewDelegationBond => 1,
            StakingActionKind::BeginDelegationUnbonding => 2,
            StakingActionKind::WithdrawDelegationBond => 3,
            StakingActionKind::RetargetDelegationBond => 4,
            StakingActionKind::ConvertFinalizerRewardToDelegationBond => 5,
            StakingActionKind::PublishHotKey => PUBLISH_HOT_KEY_TAG,
        }
    }
}
impl TryFrom<u8> for StakingActionKind {
    type Error = ();
    fn try_from(v: u8) -> Result<StakingActionKind, ()> {
        match v {
            0 => Ok(StakingActionKind::Null),
            1 => Ok(StakingActionKind::CreateNewDelegationBond),
            2 => Ok(StakingActionKind::BeginDelegationUnbonding),
            3 => Ok(StakingActionKind::WithdrawDelegationBond),
            4 => Ok(StakingActionKind::RetargetDelegationBond),
            5 => Ok(StakingActionKind::ConvertFinalizerRewardToDelegationBond),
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

    pub fn write_to_vec(&self, data: &mut std::vec::Vec<u8>) {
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
    pub txids: std::vec::Vec<StakeTxId>,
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
    pub fn write_to_vec(&self, data: &mut std::vec::Vec<u8>) {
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
        let mut txids = std::vec::Vec::new();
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
    use std::vec::Vec;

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
/// A new staking day starts every N blocks. At 25 seconds per block, this is three days.
// Nightly builds shrink the staking calendar so that staking and BFT start within hours: a build
// uses either every @Nightly line or every @Featurenet line.
// pub const STAKING_PERIOD: u32 = 150; // @Nightly
pub const STAKING_PERIOD: u32 = 10_368; // @Featurenet

/// The window size within each staking day period where staking actions are allowed.
/// Staking actions are only valid when `block_height % STAKING_PERIOD < STAKING_DAY_WINDOW`.
/// At 25 seconds per block, this is 24 hours.
// pub const STAKING_DAY_WINDOW: u32 = 70; // @Nightly
pub const STAKING_DAY_WINDOW: u32 = 3_456; // @Featurenet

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
// From FeaturenetUpgrade4, once a rule is selected, withdrawal also waits for finality (see
// `bft::WITHDRAWAL_FINALITY`); every rule there only makes it later, so the
// argument below still holds, and the window has not been lengthened to use it.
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

/// Blake2b-256 personalization for the staking-action leaf of the transaction
/// hash tree (also used by the txid/auth digests in `txid.rs`).
pub const ZCASH_CROSSLINK_HASH_PERSONALIZATION: &[u8; 16] = b"ZTxCrosslinkHash"; // ALT: "Stake"

/// The wire tag of a [StakingAction::BeginDelegationUnbonding] that carries
/// [StakingAction::spends]. Its body is the old one followed by the 32-byte spent bond txid.
pub const SPENDING_UNBOND_TAG: u8 = 6;
/// The wire tag of a [StakingAction::WithdrawDelegationBond] that carries
/// [StakingAction::spends]. Its body is the old one followed by the 32-byte spent bond txid.
pub const SPENDING_WITHDRAW_TAG: u8 = 7;
/// The wire tag of a [StakingAction::RetargetDelegationBond] that carries
/// [StakingAction::spends]. Its body is the old one followed by the 32-byte spent bond txid.
pub const SPENDING_RETARGET_TAG: u8 = 8;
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

fn write_spends<W: Write>(mut writer: W, spends: &Option<TxId>) -> io::Result<()> {
    match spends {
        Some(spends) => writer.write_all(spends.as_ref()),
        None => Ok(()),
    }
}

/// [StakingAction]'s JSON carries each 64-byte signature as a plain byte array, as it did before
/// the signatures were typed.
mod staking_action_json {
    use crate::bft::{BondSignature, TMSig};
    use serde::Serializer;

    pub(super) trait Bytes64 { fn bytes64(&self) -> &[u8; 64]; }
    impl Bytes64 for BondSignature { fn bytes64(&self) -> &[u8; 64] { &self.0 } }
    impl Bytes64 for TMSig { fn bytes64(&self) -> &[u8; 64] { &self.0 } }

    pub(super) fn array64<T: Bytes64, S: Serializer>(value: &T, serializer: S) -> Result<S::Ok, S::Error> {
        serde_big_array::BigArray::serialize(value.bytes64(), serializer)
    }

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
// In JSON each key, salt and txid is its type's hex string, and each signature a byte array.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
pub enum StakingAction {
    CreateNewDelegationBond {
        amount_zats: u64,
        unique_pubkey: BondKey,
        /// Distinguishes two bonds this account creates on identical terms, which would
        /// otherwise derive one key and be rejected as a duplicate. Carried here so a wallet
        /// restored from seed can rederive the key from the chain alone.
        bond_salt: BondSalt,
        target_finalizer: FinalizerAddress,
        #[serde(serialize_with = "staking_action_json::array64")]
        signature: BondSignature,
    },
    BeginDelegationUnbonding {
        unique_pubkey: BondKey,
        #[serde(serialize_with = "staking_action_json::array64")]
        signature: BondSignature,
        /// See [StakingAction::spends].
        #[serde(with = "crate::bft::serde_as::opt_txid_reversed_hex")]
        spends: Option<TxId>,
    },
    WithdrawDelegationBond {
        amount_zats: u64,
        unique_pubkey: BondKey,
        #[serde(serialize_with = "staking_action_json::array64")]
        signature: BondSignature,
        /// See [StakingAction::spends].
        #[serde(with = "crate::bft::serde_as::opt_txid_reversed_hex")]
        spends: Option<TxId>,
    },
    // Retarget names both endpoints, and consensus validates `from_finalizer`
    // against the bond's current target. With both ends in the transaction, the
    // current target of every bond can be derived by replaying transactions
    // forward *or* backward — a revert needs no state lookup.
    RetargetDelegationBond {
        unique_pubkey: BondKey,
        #[serde(serialize_with = "staking_action_json::array64")]
        signature: BondSignature,
        from_finalizer: FinalizerAddress,
        to_finalizer: FinalizerAddress,
        /// See [StakingAction::spends].
        #[serde(with = "crate::bft::serde_as::opt_txid_reversed_hex")]
        spends: Option<TxId>,
    },
    // Moves `amount_zats` out of `this_finalizer`'s reward bank into a brand new
    // bond keyed by `unique_pubkey` and targeting `this_finalizer`. Two parties
    // authorize it: the bond key signs the sighash like every other action, and
    // the finalizer's current hot key signs [bft::finalizer_reward_conversion_msg]
    // over (chain, `this_finalizer`, `unique_pubkey`, `amount_zats`), a standalone
    // message, so the finalizer node can mint the authorization offline without
    // seeing the transaction. `finalizer_signature` is tagged with its scheme. The
    // bond key is single-use (a duplicate bond is rejected), so the authorization
    // cannot be replayed into a second bond.
    ConvertFinalizerRewardToDelegationBond {
        unique_pubkey: BondKey,
        #[serde(serialize_with = "staking_action_json::array64")]
        signature: BondSignature,
        /// Same role as in Create: lets a wallet rederive the bond key from the chain.
        bond_salt: BondSalt,
        this_finalizer: PubKeyID,
        amount_zats: u64,
        finalizer_signature: crate::bft::scheme::TaggedSignature,
    },
    // A finalizer's cold key names its hot key from a version on (post-quantum plan). The
    // certificate authorizes itself, so this action names no bond and carries no bond signature,
    // and moves no value. `bond_key` gives its identity, so the mempool holds one certificate
    // per identity at a time.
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
            StakingAction::CreateNewDelegationBond { .. } => StakingActionKind::CreateNewDelegationBond,
            StakingAction::BeginDelegationUnbonding { .. } => StakingActionKind::BeginDelegationUnbonding,
            StakingAction::WithdrawDelegationBond { .. } => StakingActionKind::WithdrawDelegationBond,
            StakingAction::RetargetDelegationBond { .. } => StakingActionKind::RetargetDelegationBond,
            StakingAction::ConvertFinalizerRewardToDelegationBond { .. } => StakingActionKind::ConvertFinalizerRewardToDelegationBond,
            StakingAction::PublishHotKey(_) => StakingActionKind::PublishHotKey,
        }
    }

    /// The bond this action operates on: `unique_pubkey` in every variant that has one. A hot-key
    /// certificate names no bond; its identity stands in, so two certificates for one identity
    /// conflict as two actions on one bond do.
    pub fn bond_key(&self) -> BondKey {
        match self {
            StakingAction::CreateNewDelegationBond { unique_pubkey, .. }
            | StakingAction::BeginDelegationUnbonding { unique_pubkey, .. }
            | StakingAction::WithdrawDelegationBond { unique_pubkey, .. }
            | StakingAction::RetargetDelegationBond { unique_pubkey, .. }
            | StakingAction::ConvertFinalizerRewardToDelegationBond { unique_pubkey, .. } => *unique_pubkey,
            StakingAction::PublishHotKey(certificate) => BondKey(certificate.identity()),
        }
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

    /// Zero for kinds that don't carry an amount.
    /// The bond key this action names, which is the key that must have signed it.
    pub fn unique_pubkey(&self) -> BondKey {
        match self {
            StakingAction::CreateNewDelegationBond { unique_pubkey, .. }
            | StakingAction::BeginDelegationUnbonding { unique_pubkey, .. }
            | StakingAction::WithdrawDelegationBond { unique_pubkey, .. }
            | StakingAction::RetargetDelegationBond { unique_pubkey, .. }
            | StakingAction::ConvertFinalizerRewardToDelegationBond { unique_pubkey, .. } => {
                *unique_pubkey
            }
            StakingAction::PublishHotKey(_) => self.bond_key(),
        }
    }

    /// The derivation terms of a bond-creating action — (target, amount, salt) — which a
    /// wallet feeds back into its bond spending key to recover the bond signing key. The target
    /// is the 32 bytes the action names its finalizer by without a chain: a Create's `K`
    /// ([FinalizerAddress::cold_key_hash]), a Convert's identity. Create and Convert both mint a
    /// bond; the other kinds operate on one.
    pub fn bond_terms(&self) -> Option<([u8; 32], u64, BondSalt)> {
        match self {
            StakingAction::CreateNewDelegationBond { target_finalizer, amount_zats, bond_salt, .. } =>
                Some((target_finalizer.cold_key_hash, *amount_zats, *bond_salt)),
            StakingAction::ConvertFinalizerRewardToDelegationBond { this_finalizer, amount_zats, bond_salt, .. } =>
                Some((this_finalizer.0, *amount_zats, *bond_salt)),
            _ => None,
        }
    }

    /// Whether this action's amount is allowed in a block at `height`.
    ///
    /// From [`NetworkUpgrade::FeaturenetUpgrade1`] on, a new bond (CreateNewDelegationBond) must carry a
    /// power of 10 zats. Every other action is exempt: a conversion of a finalizer's reward
    /// bank takes whatever the bank holds, and a withdrawal must equal the bond's balance,
    /// which rewards have grown past the amount it was created with.
    pub fn amount_is_valid_at<P: Parameters>(&self, params: &P, height: u32) -> bool {
        if !params.is_nu_active(NetworkUpgrade::FeaturenetUpgrade1, BlockHeight::from_u32(height)) {
            return true;
        }
        match self {
            StakingAction::CreateNewDelegationBond { amount_zats, .. } => is_power_of_10(*amount_zats),
            _ => true,
        }
    }

    /// The bond signature, over the transaction's shielded sighash.
    pub fn signature(&self) -> BondSignature {
        match self {
            StakingAction::CreateNewDelegationBond { signature, .. }
            | StakingAction::BeginDelegationUnbonding { signature, .. }
            | StakingAction::WithdrawDelegationBond { signature, .. }
            | StakingAction::RetargetDelegationBond { signature, .. }
            | StakingAction::ConvertFinalizerRewardToDelegationBond { signature, .. } => *signature,
            StakingAction::PublishHotKey(_) => BondSignature::NIL,
        }
    }

    /// Sets the bond signature.
    pub fn set_signature(&mut self, sig: BondSignature) {
        match self {
            StakingAction::CreateNewDelegationBond { signature, .. }
            | StakingAction::BeginDelegationUnbonding { signature, .. }
            | StakingAction::WithdrawDelegationBond { signature, .. }
            | StakingAction::RetargetDelegationBond { signature, .. }
            | StakingAction::ConvertFinalizerRewardToDelegationBond { signature, .. } => {
                *signature = sig
            }
            StakingAction::PublishHotKey(_) => {}
        }
    }

    /// This action with its bond signature cleared.
    ///
    /// The txid hashes this form, so the signature can sign the sighash without signing
    /// itself; the block commitment hashes the signed form, so a relayer cannot strip it.
    /// Only the bond signature is cleared: `finalizer_signature` signs a standalone message,
    /// not the sighash, so it stays inside the txid and remains tamper-evident.
    pub fn unsigned(&self) -> Self {
        let mut unsigned = self.clone();
        unsigned.set_signature(BondSignature::NIL);
        unsigned
    }

    pub fn amount_zats(&self) -> u64 {
        match self {
            StakingAction::CreateNewDelegationBond { amount_zats, .. }
            | StakingAction::WithdrawDelegationBond { amount_zats, .. }
            | StakingAction::ConvertFinalizerRewardToDelegationBond { amount_zats, .. } => *amount_zats,
            _ => 0,
        }
    }

    /// The identity this action points stake at on the chain whose genesis block hash is
    /// `chain_id`: the one its finalizer address names for Create/Retarget, `this_finalizer` for
    /// the finalizer-reward actions, nil for actions that target none. The address's stamp is not
    /// checked here; consensus refuses an action whose address fails it.
    pub fn target_finalizer(&self, chain_id: &[u8; 32]) -> PubKeyID {
        match self {
            StakingAction::CreateNewDelegationBond { target_finalizer, .. } => target_finalizer.identity(chain_id),
            StakingAction::RetargetDelegationBond { to_finalizer, .. } => to_finalizer.identity(chain_id),
            StakingAction::ConvertFinalizerRewardToDelegationBond { this_finalizer, .. } => *this_finalizer,
            _ => PubKeyID([0; 32]),
        }
    }

    /// The [FinalizerAddress] stake ends up pointed at, for the actions that carry one.
    /// Consensus refuses those actions unless its stamp passes (Retarget's `from_finalizer` too;
    /// see [StakingAction::from_finalizer_address]).
    pub fn target_finalizer_address(&self) -> Option<FinalizerAddress> {
        match self {
            StakingAction::CreateNewDelegationBond { target_finalizer, .. } => Some(*target_finalizer),
            StakingAction::RetargetDelegationBond { to_finalizer, .. } => Some(*to_finalizer),
            _ => None,
        }
    }

    /// The finalizer whose reward bank this action draws on: `this_finalizer` for a
    /// conversion, none for every other action.
    pub fn reward_bank_finalizer(&self) -> Option<PubKeyID> {
        match self {
            StakingAction::ConvertFinalizerRewardToDelegationBond { this_finalizer, .. } => Some(*this_finalizer),
            _ => None,
        }
    }

    /// The bond txid this action spends, for an action on an existing bond.
    ///
    /// From [`NetworkUpgrade::FeaturenetUpgrade3`] a bond is a single unspent output: an
    /// unbond, withdraw or retarget must name the bond's txid, and its own txid becomes the
    /// bond's. The bond's txid is that of the last action that spent the bond, or of the
    /// transaction that created it when no action has. Each bond txid can be spent once, so an
    /// action can never be mined twice, as a Zcash spend can't. Before the upgrade the field
    /// must be absent, and the action is carried under its old wire tag.
    pub fn spends(&self) -> Option<TxId> {
        match self {
            StakingAction::BeginDelegationUnbonding { spends, .. }
            | StakingAction::WithdrawDelegationBond { spends, .. }
            | StakingAction::RetargetDelegationBond { spends, .. } => *spends,
            StakingAction::CreateNewDelegationBond { .. }
            | StakingAction::ConvertFinalizerRewardToDelegationBond { .. }
            | StakingAction::PublishHotKey(_) => None,
        }
    }

    /// Whether this action operates on an existing bond, and so must spend its txid from
    /// [`NetworkUpgrade::FeaturenetUpgrade3`]. Create and Convert mint the bond instead.
    pub fn acts_on_existing_bond(&self) -> bool {
        matches!(
            self,
            StakingAction::BeginDelegationUnbonding { .. }
                | StakingAction::WithdrawDelegationBond { .. }
                | StakingAction::RetargetDelegationBond { .. }
        )
    }

    /// The wire tag: the kind's tag, or the spending form's tag when the action carries
    /// [StakingAction::spends].
    pub fn wire_tag(&self) -> u8 {
        match (self.kind(), self.spends()) {
            (kind, None) => u8::from(kind),
            (StakingActionKind::BeginDelegationUnbonding, Some(_)) => SPENDING_UNBOND_TAG,
            (StakingActionKind::WithdrawDelegationBond, Some(_)) => SPENDING_WITHDRAW_TAG,
            (StakingActionKind::RetargetDelegationBond, Some(_)) => SPENDING_RETARGET_TAG,
            (kind, Some(_)) => unreachable!("{kind:?} carries no spent version"),
        }
    }

    /// Retarget's claimed current target. Consensus validates it two ways: its stamp must
    /// pass, and the identity it names must equal the bond's actual current target in state.
    pub fn from_finalizer_address(&self) -> Option<FinalizerAddress> {
        match self {
            StakingAction::RetargetDelegationBond { from_finalizer, .. } => Some(*from_finalizer),
            _ => None,
        }
    }

    /// The wire body: everything after the tag byte. These are also the exact
    /// bytes committed to by [StakingAction::tree_hash], so wire and hash can
    /// never disagree.
    pub fn write_body<W: Write>(&self, mut writer: W) -> io::Result<()> {
        match self {
            StakingAction::CreateNewDelegationBond { amount_zats, unique_pubkey, bond_salt, target_finalizer, signature } => {
                writer.write_all(&unique_pubkey.0)?;
                writer.write_all(&signature.0)?;
                writer.write_all(&bond_salt.0)?;
                target_finalizer.write(&mut writer)?;
                writer.write_u64_le(*amount_zats)
            }
            StakingAction::BeginDelegationUnbonding { unique_pubkey, signature, spends } => {
                writer.write_all(&unique_pubkey.0)?;
                writer.write_all(&signature.0)?;
                write_spends(&mut writer, spends)
            }
            StakingAction::WithdrawDelegationBond { amount_zats, unique_pubkey, signature, spends } => {
                writer.write_all(&unique_pubkey.0)?;
                writer.write_all(&signature.0)?;
                writer.write_u64_le(*amount_zats)?;
                write_spends(&mut writer, spends)
            }
            StakingAction::RetargetDelegationBond { unique_pubkey, signature, from_finalizer, to_finalizer, spends } => {
                writer.write_all(&unique_pubkey.0)?;
                writer.write_all(&signature.0)?;
                from_finalizer.write(&mut writer)?;
                to_finalizer.write(&mut writer)?;
                write_spends(&mut writer, spends)
            }
            StakingAction::ConvertFinalizerRewardToDelegationBond { unique_pubkey, signature, bond_salt, this_finalizer, amount_zats, finalizer_signature } => {
                writer.write_all(&unique_pubkey.0)?;
                writer.write_all(&signature.0)?;
                writer.write_all(&bond_salt.0)?;
                writer.write_all(&this_finalizer.0)?;
                writer.write_u64_le(*amount_zats)?;
                writer.write_all(finalizer_signature.as_bytes())
            }
            StakingAction::PublishHotKey(certificate) => certificate.write(writer),
        }
    }

    /// The transaction hash-tree leaf for this action: a flat blake2b-256
    /// (crosslink personalization) of the tag byte followed by the variant
    /// body. A transaction with no staking action contributes 32 nil bytes to
    /// the tree instead — see `to_hash_v6` in `txid.rs`.
    pub fn tree_hash(&self) -> blake2b_simd::Hash {
        let mut h = blake2b_simd::Params::new()
            .hash_length(32)
            .personal(ZCASH_CROSSLINK_HASH_PERSONALIZATION)
            .to_state();
        h.write_u8(self.wire_tag()).expect("hashing never fails");
        self.write_body(&mut h).expect("hashing never fails");
        h.finalize()
    }

    pub fn read<R: Read>(mut reader: R) -> io::Result<Option<StakingAction>> {
        let tag = reader.read_u8()?;
        if tag == 0 {
            return Ok(None);
        }

        let (kind, is_spending) = match tag {
            SPENDING_UNBOND_TAG => (StakingActionKind::BeginDelegationUnbonding, true),
            SPENDING_WITHDRAW_TAG => (StakingActionKind::WithdrawDelegationBond, true),
            SPENDING_RETARGET_TAG => (StakingActionKind::RetargetDelegationBond, true),
            _ => match StakingActionKind::try_from(tag) {
                Ok(kind) => (kind, false),
                Err(()) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("unexpected staking action tag: {tag}"),
                    ))
                }
            },
        };
        if kind == StakingActionKind::PublishHotKey {
            let certificate = crate::bft::hot_key::HotKeyCertificate::read(&mut reader)?;
            return Ok(Some(StakingAction::PublishHotKey(std::sync::Arc::new(certificate))));
        }
        let read_spends = |reader: &mut R| -> io::Result<Option<TxId>> {
            if !is_spending {
                return Ok(None);
            }
            let mut spends = [0u8; 32];
            reader.read_exact(&mut spends)?;
            Ok(Some(TxId::from_bytes(spends)))
        };

        let mut b32_0 = [0u8; 32];
        let mut b64_0 = [0u8; 64];
        reader.read_exact(&mut b32_0)?; // unique pubkey
        reader.read_exact(&mut b64_0)?; // signature
        let (b32_0, b64_0) = (BondKey(b32_0), BondSignature(b64_0));

        match kind {
            StakingActionKind::CreateNewDelegationBond => {
                let mut bond_salt = [0u8; 32];
                reader.read_exact(&mut bond_salt)?;
                let target_finalizer = FinalizerAddress::read(&mut reader)?;
                let amount_zats = reader.read_u64_le()?;
                Ok(Some(StakingAction::CreateNewDelegationBond {
                    amount_zats, unique_pubkey: b32_0, bond_salt: BondSalt(bond_salt), target_finalizer, signature: b64_0,
                }))
            }
            StakingActionKind::BeginDelegationUnbonding => {
                let spends = read_spends(&mut reader)?;
                Ok(Some(StakingAction::BeginDelegationUnbonding {
                    unique_pubkey: b32_0, signature: b64_0, spends,
                }))
            }
            StakingActionKind::WithdrawDelegationBond => {
                let amount_zats = reader.read_u64_le()?;
                let spends = read_spends(&mut reader)?;
                Ok(Some(StakingAction::WithdrawDelegationBond {
                    amount_zats, unique_pubkey: b32_0, signature: b64_0, spends,
                }))
            }
            StakingActionKind::RetargetDelegationBond => {
                let from_finalizer = FinalizerAddress::read(&mut reader)?;
                let to_finalizer = FinalizerAddress::read(&mut reader)?;
                let spends = read_spends(&mut reader)?;
                Ok(Some(StakingAction::RetargetDelegationBond {
                    unique_pubkey: b32_0, signature: b64_0, from_finalizer, to_finalizer, spends,
                }))
            }
            StakingActionKind::ConvertFinalizerRewardToDelegationBond => {
                let mut bond_salt = [0u8; 32];
                let mut this_finalizer = [0u8; 32];
                reader.read_exact(&mut bond_salt)?;
                reader.read_exact(&mut this_finalizer)?;
                let amount_zats = reader.read_u64_le()?;
                let finalizer_signature = read_tagged_signature(&mut reader)?;
                Ok(Some(StakingAction::ConvertFinalizerRewardToDelegationBond {
                    unique_pubkey: b32_0, signature: b64_0, bond_salt: BondSalt(bond_salt), this_finalizer: PubKeyID(this_finalizer), amount_zats, finalizer_signature,
                }))
            }
            StakingActionKind::Null => unreachable!("tag 0 returned above"),
            StakingActionKind::PublishHotKey => unreachable!("read above"),
        }
    }

    pub fn write<W: Write>(
        staking_action: &Option<StakingAction>,
        mut writer: W,
    ) -> io::Result<()> {
        if let Some(staking_action) = staking_action {
            writer.write_u8(staking_action.wire_tag())?;
            staking_action.write_body(writer)
        } else {
            writer.write_u8(0)
        }
    }
}
impl std::fmt::Display for StakingAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        /// A field shown quoted by its type's Display: keys and txids byte-reversed, salts and
        /// signatures in stored order.
        struct Shown<'a>(&'a dyn std::fmt::Display);
        impl std::fmt::Debug for Shown<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "\"{}\"", self.0) }
        }

        let fmter = &mut f.debug_struct("StakingAction");

        match self {
            StakingAction::CreateNewDelegationBond { amount_zats, unique_pubkey, bond_salt, target_finalizer, signature } => {
                fmter.field("kind", &"CreateNewDelegationBond");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Shown(signature));
                fmter.field("bond_salt", &Shown(bond_salt));
                fmter.field("target_finalizer", target_finalizer);
                fmter.field("amount_zats", amount_zats);
            }
            StakingAction::BeginDelegationUnbonding { unique_pubkey, signature, spends } => {
                fmter.field("kind", &"BeginDelegationUnbonding");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Shown(signature));
                if let Some(spends) = spends { fmter.field("spends", &Shown(spends)); }
            }
            StakingAction::WithdrawDelegationBond { amount_zats, unique_pubkey, signature, spends } => {
                fmter.field("kind", &"WithdrawDelegationBond");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Shown(signature));
                fmter.field("amount_zats", amount_zats);
                if let Some(spends) = spends { fmter.field("spends", &Shown(spends)); }
            }
            StakingAction::RetargetDelegationBond { unique_pubkey, signature, from_finalizer, to_finalizer, spends } => {
                fmter.field("kind", &"RetargetDelegationBond");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Shown(signature));
                fmter.field("from_finalizer", from_finalizer);
                fmter.field("to_finalizer", to_finalizer);
                if let Some(spends) = spends { fmter.field("spends", &Shown(spends)); }
            }
            StakingAction::ConvertFinalizerRewardToDelegationBond { unique_pubkey, signature, bond_salt, this_finalizer, amount_zats, finalizer_signature } => {
                fmter.field("kind", &"ConvertFinalizerRewardToDelegationBond");
                fmter.field("unique_public_key", &Shown(unique_pubkey));
                fmter.field("signature", &Shown(signature));
                fmter.field("bond_salt", &Shown(bond_salt));
                fmter.field("this_finalizer", &Shown(this_finalizer));
                fmter.field("amount_zats", amount_zats);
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
    CreateNewDelegationBond{ amount_zats: u64, target_finalizer: std::string::String },
    RetargetDelegationBond{ bond_key: BondKey, target_finalizer: std::string::String },
    BeginDelegationUnbonding{ bond_key: BondKey },
    WithdrawDelegationBond{ bond_key: BondKey },
    /// Converts the reward bank of the node's own finalizer; the wallet signs the conversion
    /// authorization with the node's finalizer key.
    ConvertFinalizerRewardToDelegationBond{ amount_zats: u64 },
    /// Publishes the certificate the node's cold key signs for its hot key of `key_version`, and
    /// makes that the newest key the node co-signs with.
    PublishHotKey{ key_version: u64 },
    /// Publishes a hot-key certificate already signed, by any custody of the cold key: its bytes
    /// (`bft::hot_key::HotKeyCertificate::to_bytes`) as hex.
    PublishHotKeyCertificate{ certificate: std::string::String },
}

#[cfg(any(test, feature = "test-dependencies"))]
pub mod testing {
    use proptest::prelude::*;

    use ::transparent::bundle::testing::{self as transparent};
    use zcash_protocol::consensus::BranchId;

    use super::{
        Authorized, Transaction, TransactionData, TxId, TxVersion,
        components::{
            orchard::testing::{self as orchard},
            sapling::testing::{self as sapling},
        },
    };

    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
    use zcash_protocol::value::{MAX_MONEY, Zatoshis};

    pub fn arb_txid() -> impl Strategy<Value = TxId> {
        prop::array::uniform32(any::<u8>()).prop_map(TxId::from_bytes)
    }

    pub fn arb_tx_version(branch_id: BranchId) -> impl Strategy<Value = TxVersion> {
        match branch_id {
            BranchId::Sprout => (1..=2u32).prop_map(TxVersion::Sprout).boxed(),
            BranchId::Overwinter => Just(TxVersion::V3).boxed(),
            BranchId::Sapling | BranchId::Blossom | BranchId::Heartwood | BranchId::Canopy => {
                Just(TxVersion::V4).boxed()
            }
            BranchId::Nu5 => Just(TxVersion::V5).boxed(),
            BranchId::Nu6 => Just(TxVersion::V5).boxed(),
            BranchId::Nu6_1 => Just(TxVersion::V5).boxed(),
            BranchId::Nu6_2 => Just(TxVersion::V5).boxed(),
            BranchId::Nu6_3
            | BranchId::FeaturenetUpgrade1
            | BranchId::FeaturenetUpgrade2
            | BranchId::FeaturenetUpgrade3
            | BranchId::FeaturenetUpgrade4
            | BranchId::FeaturenetUpgrade5 | BranchId::FeaturenetUpgrade6 => Just(TxVersion::V6).boxed(),
            #[cfg(zcash_unstable = "nu7")]
            BranchId::Nu7 => Just(TxVersion::V6).boxed(),
            #[cfg(zcash_unstable = "zfuture")]
            BranchId::ZFuture => Just(TxVersion::ZFuture).boxed(),
        }
    }

    #[cfg(all(zcash_unstable = "nu7", not(feature = "zip-233")))]
    prop_compose! {
        pub fn arb_txdata(consensus_branch_id: BranchId)(
            version in arb_tx_version(consensus_branch_id)
        )(
            lock_time in any::<u32>(),
            expiry_height in any::<u32>(),
            transparent_bundle in transparent::arb_bundle(),
            sapling_bundle in sapling::arb_bundle_for_version(version),
            orchard_bundle in orchard::arb_bundle_for_version(version),
            ironwood_bundle in orchard::arb_ironwood_bundle_for_version(version),
            version in Just(version),
        ) -> TransactionData<Authorized> {
            TransactionData {
                version,
                consensus_branch_id,
                lock_time,
                expiry_height: expiry_height.into(),
                transparent_bundle,
                sprout_bundle: None,
                sapling_bundle,
                orchard_bundle,
                ironwood_bundle,
                staking_action: None,
            }
        }
    }

    #[cfg(all(zcash_unstable = "nu7", feature = "zip-233"))]
    prop_compose! {
        pub fn arb_txdata(consensus_branch_id: BranchId)(
            version in arb_tx_version(consensus_branch_id)
        )(
            lock_time in any::<u32>(),
            expiry_height in any::<u32>(),
            zip233_amount in 0..=MAX_MONEY,
            transparent_bundle in transparent::arb_bundle(),
            sapling_bundle in sapling::arb_bundle_for_version(version),
            orchard_bundle in orchard::arb_bundle_for_version(version),
            ironwood_bundle in orchard::arb_ironwood_bundle_for_version(version),
            version in Just(version),
        ) -> TransactionData<Authorized> {
            TransactionData {
                version,
                consensus_branch_id,
                lock_time,
                expiry_height: expiry_height.into(),
                zip233_amount: Zatoshis::from_u64(zip233_amount).unwrap(),
                transparent_bundle,
                sprout_bundle: None,
                sapling_bundle,
                orchard_bundle,
                ironwood_bundle,
                staking_action: None,
            }
        }
    }

    #[cfg(not(zcash_unstable = "nu7"))]
    prop_compose! {
        pub fn arb_txdata(consensus_branch_id: BranchId)(
            version in arb_tx_version(consensus_branch_id)
        )(
            lock_time in any::<u32>(),
            expiry_height in any::<u32>(),
            transparent_bundle in transparent::arb_bundle(),
            sapling_bundle in sapling::arb_bundle_for_version(version),
            orchard_bundle in orchard::arb_bundle_for_version(version),
            ironwood_bundle in orchard::arb_ironwood_bundle_for_version(version),
            version in Just(version),
        ) -> TransactionData<Authorized> {
            TransactionData {
                version,
                consensus_branch_id,
                lock_time,
                expiry_height: expiry_height.into(),
                transparent_bundle,
                sprout_bundle: None,
                sapling_bundle,
                orchard_bundle,
                ironwood_bundle,
                staking_action: None,
            }
        }
    }

    prop_compose! {
        pub fn arb_tx(branch_id: BranchId)(tx_data in arb_txdata(branch_id)) -> Transaction {
            Transaction::from_data(tx_data).unwrap()
        }
    }
}

#[cfg(test)] #[path = "staking_kat_tests.rs"] mod staking_kat_tests;
