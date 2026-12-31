//! Bond serialization formats for finalized data.
//!
//! # Correctness
//!
//! [`crate::constants::state_database_format_version_in_code()`] must be incremented
//! each time the database format (column, serialization, etc) changes.

use zcash_primitives::bft::{hot_key::{HotKeyCertificate, PublishedHotKey}, FinalizerAddress, PubKeyID};
use zcash_primitives::transaction::TxId;
use zebra_chain::amount::{Amount, NonNegative};

use crate::service::finalized_state::disk_format::{
    block::TransactionLocation, FromDisk, IntoDisk,
};

#[cfg(any(test, feature = "proptest-impl"))]
use proptest::prelude::*;
#[cfg(any(test, feature = "proptest-impl"))]
use proptest_derive::Arbitrary;

// Bond types

pub use zcash_primitives::bft::BondKey;

/// A bond stored in the state
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(test, feature = "proptest-impl"), derive(Arbitrary))]
pub struct Bond {
    /// The amount of the bond in zatoshis
    pub amount: Amount<NonNegative>,

    /// The target finalizer (from arg32_2)
    #[cfg_attr(any(test, feature = "proptest-impl"), proptest(strategy = "any::<[u8; 32]>().prop_map(PubKeyID)"))]
    pub target_finalizer: PubKeyID,

    /// The location where this bond was created
    pub created_at: TransactionLocation,

    /// The txid the next action on the bond must spend: that of the last action that spent it, or
    /// of the transaction that created it. See [`zcash_primitives::transaction::StakingAction::spends`].
    #[cfg_attr(any(test, feature = "proptest-impl"), proptest(strategy = "any::<[u8; 32]>().prop_map(TxId::from_bytes)"))]
    pub bond_txid: TxId,
}

impl Bond {
    /// Creates a new bond
    pub fn new(
        amount: Amount<NonNegative>,
        target_finalizer: PubKeyID,
        created_at: TransactionLocation,
        bond_txid: TxId,
    ) -> Self {
        Self {
            amount,
            target_finalizer,
            created_at,
            bond_txid,
        }
    }

    /// Returns the amount of this bond
    pub fn amount(&self) -> Amount<NonNegative> {
        self.amount
    }

    /// Returns the target finalizer for this bond
    pub fn target_finalizer(&self) -> &PubKeyID {
        &self.target_finalizer
    }

    /// Returns the location where this bond was created
    pub fn created_at(&self) -> TransactionLocation {
        self.created_at
    }
}

/// Status of a live bond. The state keeps no record of a withdrawn or burned one.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    any(test, feature = "proptest-impl"),
    derive(Arbitrary, serde::Serialize, serde::Deserialize)
)]
// TODO: visual state transition diagrams
pub enum BondStatus {
    /// Bond is active and can be unbonded
    Active,
    /// Bond is unbonding (Unbond called)
    Unbonding {
        /// The transaction location where unbonding began
        unbonded_at: TransactionLocation,
    },
}

impl BondStatus {
    /// The status as the number the RPC, the lightwalletd protocol and the test format carry it
    /// as: 0 = Active, 1 = Unbonding.
    pub fn code(&self) -> u8 {
        match self {
            BondStatus::Active => 0,
            BondStatus::Unbonding { .. } => 1,
        }
    }

    /// Returns true if this bond is active
    pub fn is_active(&self) -> bool {
        matches!(self, BondStatus::Active)
    }

    /// Returns true if this bond is unbonding
    pub fn is_unbonding(&self) -> bool {
        matches!(self, BondStatus::Unbonding { .. })
    }
}

// Disk serialization

/// A bond key is stored as its 25 tagged bytes: the BLINCS tag, then the key.
const BOND_KEY_DISK_BYTES: usize = BondKey::BYTES;

/// Target finalizer is stored as 32 bytes on disk
const TARGET_FINALIZER_DISK_BYTES: usize = 32;

/// Amount is stored as 8 bytes on disk
const AMOUNT_DISK_BYTES: usize = 8;

/// TransactionLocation is stored as 5 bytes on disk (from block.rs)
const TRANSACTION_LOCATION_DISK_BYTES: usize = 5;

/// A bond's txid is stored as 32 bytes on disk
const BOND_TXID_DISK_BYTES: usize = 32;

/// Bond disk size: 8 (amount) + 32 (target_finalizer) + 5 (created_at) + 32 (bond_txid)
const BOND_DISK_BYTES: usize =
    AMOUNT_DISK_BYTES + TARGET_FINALIZER_DISK_BYTES + TRANSACTION_LOCATION_DISK_BYTES + BOND_TXID_DISK_BYTES;

impl IntoDisk for BondKey {
    type Bytes = [u8; BOND_KEY_DISK_BYTES];

    fn as_bytes(&self) -> Self::Bytes {
        *BondKey::as_bytes(self)
    }
}

/// Bytes that are not a tagged BLINCS key were never written as one: the database is corrupt.
impl FromDisk for BondKey {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        BondKey::from_bytes(bytes.as_ref())
            .expect("a stored bond key is 25 bytes tagged as a BLINCS key: the database is corrupt")
    }
}

/// A finalizer key is stored as its 32 raw bytes.
impl IntoDisk for PubKeyID {
    type Bytes = [u8; TARGET_FINALIZER_DISK_BYTES];

    fn as_bytes(&self) -> Self::Bytes {
        self.0
    }
}

impl FromDisk for PubKeyID {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        PubKeyID(
            bytes
                .as_ref()
                .try_into()
                .expect("a finalizer key should be exactly 32 bytes"),
        )
    }
}

impl IntoDisk for Bond {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = Vec::with_capacity(BOND_DISK_BYTES);

        // Serialize amount (8 bytes, u64 big-endian)
        bytes.extend_from_slice(&self.amount.zatoshis().to_be_bytes());

        // Serialize target_finalizer (32 bytes)
        bytes.extend_from_slice(&self.target_finalizer.0);

        // Serialize created_at location (5 bytes via IntoDisk)
        bytes.extend_from_slice(self.created_at.as_bytes().as_ref());

        // Serialize bond_txid (32 bytes)
        bytes.extend_from_slice(self.bond_txid.as_ref());

        bytes
    }
}

impl FromDisk for Bond {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref();
        assert!(
            bytes.len() == BOND_DISK_BYTES,
            "Bond requires {} bytes, got {}",
            BOND_DISK_BYTES,
            bytes.len()
        );

        let mut offset = 0;

        // Deserialize amount (8 bytes)
        let amount_bytes: [u8; 8] = bytes[offset..offset + AMOUNT_DISK_BYTES]
            .try_into()
            .expect("amount should be 8 bytes");
        let amount_zatoshis = u64::from_be_bytes(amount_bytes);
        let amount = Amount::try_from(amount_zatoshis)
            .expect("amount should be valid");
        offset += AMOUNT_DISK_BYTES;

        // Deserialize target_finalizer (32 bytes)
        let target_finalizer = PubKeyID(
            bytes[offset..offset + TARGET_FINALIZER_DISK_BYTES]
                .try_into()
                .expect("target_finalizer should be 32 bytes"),
        );
        offset += TARGET_FINALIZER_DISK_BYTES;

        // Deserialize created_at location (5 bytes)
        let created_at = TransactionLocation::from_bytes(&bytes[offset..offset + TRANSACTION_LOCATION_DISK_BYTES]);
        offset += TRANSACTION_LOCATION_DISK_BYTES;

        // Deserialize bond_txid (32 bytes)
        let bond_txid = <TxId as FromDisk>::from_bytes(&bytes[offset..]);

        Self {
            amount,
            target_finalizer,
            created_at,
            bond_txid,
        }
    }
}

impl IntoDisk for BondStatus {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = Vec::new();

        match self {
            BondStatus::Active => {
                // Tag: 0
                bytes.push(0);
            }
            BondStatus::Unbonding { unbonded_at } => {
                // Tag: 1
                bytes.push(1);
                // Serialize transaction location (5 bytes)
                bytes.extend_from_slice(unbonded_at.as_bytes().as_ref());
            }
        }

        bytes
    }
}

/// A [`FinalizerAddress`] is stored as the 48 bytes a staking action carries: `K`, then `r`. Only
/// addresses whose stamp passed on the database's chain are ever written.
const FINALIZER_ADDRESS_DISK_BYTES: usize = FinalizerAddress::BYTES;

impl IntoDisk for FinalizerAddress {
    type Bytes = [u8; FINALIZER_ADDRESS_DISK_BYTES];

    fn as_bytes(&self) -> Self::Bytes {
        self.to_bytes()
    }
}

impl FromDisk for FinalizerAddress {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref();
        assert_eq!(
            bytes.len(),
            FINALIZER_ADDRESS_DISK_BYTES,
            "FinalizerAddress byte length mismatch"
        );
        FinalizerAddress::read(bytes).expect("length was checked above")
    }
}

/// Aggregated stakes by finalizer, stored per finalized block hash, and the hot key in force at
/// that block of each staked finalizer that has published one: the key itself for a finalizer whose
/// key the snapshot keeps, its version alone for any other ([`SnapshotHotKey`]).
///
/// This captures the bond aggregation at the moment a block is finalized,
/// preserving information that would otherwise be lost as bond state changes. A roster is built
/// from one of these alone, so the hot keys it names are those of its snapshot block: a new hot
/// key takes effect at the first roster snapshot at or after the block that published it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AggregatedStakes(pub Vec<(PubKeyID, u64)>, pub Vec<(PubKeyID, SnapshotHotKey)>);

/// A staked finalizer's hot key in a snapshot. The snapshot keeps the key of the first
/// `2 * active_roster_max_n` finalizers with a usable hot key (`hot_key::hot_key_is_usable`), by
/// stake and then identity, both descending, as a roster orders them, and the version alone of
/// every other, so a snapshot holds at most `2 * active_roster_max_n` keys however many finalizers
/// are staked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SnapshotHotKey {
    /// A kept finalizer's key and version: what its roster entry names.
    Kept(PublishedHotKey),
    /// The version of the key a finalizer whose key the snapshot does not keep has in force.
    VersionOnly { key_version: u64 },
}

impl SnapshotHotKey {
    pub fn key_version(&self) -> u64 {
        match self {
            SnapshotHotKey::Kept(published) => published.key_version,
            SnapshotHotKey::VersionOnly { key_version } => *key_version,
        }
    }

    /// The key, for a finalizer whose key the snapshot keeps.
    pub fn kept(&self) -> Option<&PublishedHotKey> {
        match self {
            SnapshotHotKey::Kept(published) => Some(published),
            SnapshotHotKey::VersionOnly { .. } => None,
        }
    }

    /// A kept key's [`PublishedHotKey`] bytes; any other's version alone (u64
    /// big-endian), which no key's bytes are as short as.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            SnapshotHotKey::Kept(published) => published.to_bytes(),
            SnapshotHotKey::VersionOnly { key_version } => key_version.to_be_bytes().to_vec(),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<SnapshotHotKey> {
        match <[u8; 8]>::try_from(bytes) {
            Ok(version) => Some(SnapshotHotKey::VersionOnly { key_version: u64::from_be_bytes(version) }),
            Err(_) => PublishedHotKey::from_bytes(bytes).map(SnapshotHotKey::Kept),
        }
    }
}

impl IntoDisk for AggregatedStakes {
    type Bytes = Vec<u8>;

    /// The stakes: a u32 count, then each finalizer and its stake. Then, only when some finalizer
    /// has a hot key, a u32 count and each finalizer with its [`SnapshotHotKey`]'s length (u16)
    /// and bytes.
    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = Vec::with_capacity(4 + self.0.len() * 40);
        bytes.extend_from_slice(&(self.0.len() as u32).to_be_bytes());
        for (finalizer, stake) in &self.0 {
            bytes.extend_from_slice(&finalizer.0);
            bytes.extend_from_slice(&stake.to_be_bytes());
        }
        if !self.1.is_empty() {
            bytes.extend_from_slice(&(self.1.len() as u32).to_be_bytes());
            for (finalizer, hot_key) in &self.1 {
                let hot_key = hot_key.to_bytes();
                bytes.extend_from_slice(&finalizer.0);
                bytes.extend_from_slice(&u16::try_from(hot_key.len()).expect("a tagged key is short").to_be_bytes());
                bytes.extend_from_slice(&hot_key);
            }
        }
        bytes
    }
}

impl FromDisk for AggregatedStakes {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref();
        assert!(
            bytes.len() >= 4,
            "AggregatedStakes needs at least 4 bytes for count"
        );
        let count = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
        assert!(
            bytes.len() >= 4 + count * 40,
            "AggregatedStakes byte length mismatch"
        );
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let offset = 4 + i * 40;
            let finalizer = PubKeyID(bytes[offset..offset + 32].try_into().unwrap());
            let stake = u64::from_be_bytes(bytes[offset + 32..offset + 40].try_into().unwrap());
            entries.push((finalizer, stake));
        }
        let mut rest = &bytes[4 + count * 40..];
        let mut hot_keys = Vec::new();
        if !rest.is_empty() {
            assert!(rest.len() >= 4, "AggregatedStakes hot-key section needs a count");
            let count = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            rest = &rest[4..];
            for _ in 0..count {
                assert!(rest.len() >= 34, "AggregatedStakes hot-key entry is truncated");
                let finalizer = PubKeyID(rest[..32].try_into().unwrap());
                let len = u16::from_be_bytes(rest[32..34].try_into().unwrap()) as usize;
                assert!(rest.len() >= 34 + len, "AggregatedStakes hot key is truncated");
                let hot_key = SnapshotHotKey::from_bytes(&rest[34..34 + len]).expect("a stored hot key is valid");
                hot_keys.push((finalizer, hot_key));
                rest = &rest[34 + len..];
            }
            assert!(rest.is_empty(), "AggregatedStakes byte length mismatch");
        }
        AggregatedStakes(entries, hot_keys)
    }
}

impl IntoDisk for PublishedHotKey {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        self.to_bytes()
    }
}

impl FromDisk for PublishedHotKey {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        PublishedHotKey::from_bytes(bytes.as_ref()).expect("a stored hot key is valid")
    }
}

impl IntoDisk for TxId {
    type Bytes = [u8; 32];

    fn as_bytes(&self) -> Self::Bytes {
        *self.as_ref()
    }
}

impl FromDisk for TxId {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        TxId::from_bytes(bytes.as_ref().try_into().expect("a txid is 32 bytes"))
    }
}

/// An identity and one of its hot-key versions: the key of a stored certificate. On disk, the
/// identity then the version (u64 big-endian), so an identity's certificates sort by version.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct HotKeyVersion(pub PubKeyID, pub u64);

impl IntoDisk for HotKeyVersion {
    type Bytes = [u8; 40];

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = [0; 40];
        bytes[..32].copy_from_slice(&self.0 .0);
        bytes[32..].copy_from_slice(&self.1.to_be_bytes());
        bytes
    }
}

impl FromDisk for HotKeyVersion {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let bytes: [u8; 40] = bytes.as_ref().try_into().expect("a hot-key version key is 40 bytes");
        HotKeyVersion(PubKeyID(bytes[..32].try_into().expect("32 bytes")), u64::from_be_bytes(bytes[32..].try_into().expect("8 bytes")))
    }
}

impl IntoDisk for HotKeyCertificate {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        self.to_bytes()
    }
}

impl FromDisk for HotKeyCertificate {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        HotKeyCertificate::from_bytes(bytes.as_ref()).expect("a stored certificate is valid")
    }
}

impl FromDisk for BondStatus {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref();
        assert!(
            !bytes.is_empty(),
            "BondStatus requires at least 1 byte for the tag"
        );

        let tag = bytes[0];
        match tag {
            0 => BondStatus::Active,
            1 => {
                assert!(
                    bytes.len() >= 1 + TRANSACTION_LOCATION_DISK_BYTES,
                    "BondStatus::Unbonding requires {} bytes, got {}",
                    1 + TRANSACTION_LOCATION_DISK_BYTES,
                    bytes.len()
                );
                let unbonded_at = TransactionLocation::from_bytes(&bytes[1..1 + TRANSACTION_LOCATION_DISK_BYTES]);
                BondStatus::Unbonding { unbonded_at }
            }
            _ => panic!("Invalid BondStatus tag: {}", tag),
        }
    }
}

// Staking pool rows (#172): fixed-width big-endian fields, in declaration order.

/// Reads fixed-width fields off the front of a stored row.
struct RowReader<'a>(&'a [u8]);

impl RowReader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        assert!(self.0.len() >= N, "a stored staking pool row is truncated");
        let (head, rest) = self.0.split_at(N);
        self.0 = rest;
        head.try_into().expect("split at N")
    }
    fn u128(&mut self) -> u128 {
        u128::from_be_bytes(self.take())
    }
    fn u64(&mut self) -> u64 {
        u64::from_be_bytes(self.take())
    }
    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.take())
    }
    fn key(&mut self) -> PubKeyID {
        PubKeyID(self.take())
    }
    fn keys(&mut self) -> Vec<PubKeyID> {
        let n = self.u32() as usize;
        (0..n).map(|_| self.key()).collect()
    }
    fn done(self) {
        assert!(self.0.is_empty(), "a stored staking pool row has trailing bytes");
    }
}

impl IntoDisk for crate::service::staking_pool::StakingPoolBond {
    type Bytes = [u8; 56];

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = [0; 56];
        bytes[..16].copy_from_slice(&self.shares.to_be_bytes());
        bytes[16..24].copy_from_slice(&self.unit.to_be_bytes());
        bytes[24..].copy_from_slice(&self.fin.0);
        bytes
    }
}

impl FromDisk for crate::service::staking_pool::StakingPoolBond {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let mut r = RowReader(bytes.as_ref());
        let bond = Self { shares: r.u128(), unit: r.u64(), fin: r.key() };
        r.done();
        bond
    }
}

impl IntoDisk for crate::service::staking_pool::StakingPoolFin {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = Vec::with_capacity(97);
        bytes.extend_from_slice(&self.bond_shares.to_be_bytes());
        bytes.extend_from_slice(&self.bank_shares.to_be_bytes());
        bytes.extend_from_slice(&self.bank_zats.to_be_bytes());
        bytes.extend_from_slice(&self.bank_frac.to_be_bytes());
        bytes.extend_from_slice(&self.unit.to_be_bytes());
        bytes.extend_from_slice(&self.line0.to_be_bytes());
        bytes.extend_from_slice(&self.i0.to_be_bytes());
        bytes.push(self.in_group as u8);
        bytes
    }
}

impl FromDisk for crate::service::staking_pool::StakingPoolFin {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let mut r = RowReader(bytes.as_ref());
        let fin = Self {
            bond_shares: r.u128(),
            bank_shares: r.u128(),
            bank_zats: r.u64(),
            bank_frac: r.u128(),
            unit: r.u64(),
            line0: r.u128(),
            i0: r.u128(),
            in_group: match r.take::<1>()[0] {
                0 => false,
                1 => true,
                other => panic!("a stored finalizer's roster flag is {other}"),
            },
        };
        r.done();
        fin
    }
}

impl IntoDisk for crate::service::staking_pool::StakingPoolRow {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = Vec::with_capacity(16 * 6 + 8 + 4 + 8 + 32 * (self.roster.len() + self.paid_roster.len()));
        for x in [self.total, self.burned_frac, self.shares, self.group_r, self.group_i, self.burned] {
            bytes.extend_from_slice(&x.to_be_bytes());
        }
        bytes.extend_from_slice(&self.unit.to_be_bytes());
        bytes.extend_from_slice(&self.group_n.to_be_bytes());
        for roster in [&self.roster, &self.paid_roster] {
            bytes.extend_from_slice(&u32::try_from(roster.len()).expect("a roster is small").to_be_bytes());
            for member in roster {
                bytes.extend_from_slice(&member.0);
            }
        }
        bytes
    }
}

impl FromDisk for crate::service::staking_pool::StakingPoolRow {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let mut r = RowReader(bytes.as_ref());
        let (total, burned_frac, shares, group_r, group_i, burned) = (r.u128(), r.u128(), r.u128(), r.u128(), r.u128(), r.u128());
        let (unit, group_n) = (r.u64(), r.u32());
        let (roster, paid_roster) = (r.keys(), r.keys());
        r.done();
        Self { total, burned_frac, shares, unit, group_r, group_i, group_n, burned, roster, paid_roster }
    }
}
