use alloc::vec::Vec;

use subtle::ConstantTimeEq;
use zcash_primitives::bft::{scheme, BondKey, BondSalt, BondSigningKey, BondTag};

/// An account's bond authority: the secret every one of its bond keys descends
/// from.
///
/// Derived from the seed and account index rather than from a `UnifiedSpendingKey`, whose
/// every component is pool-specific and so would be the wrong root once a new pool can fund a
/// bond.
///
/// `Debug` is redacted because staking actions are logged with `{:?}` nearby. Otherwise plain
/// bytes with no wipe on drop: the layer that holds a secret owns destroying it, which is why
/// seeds reach `zcash_keys` and `zcash_client_backend` as `SecretVec` while the derivation
/// functions just borrow `&[u8]`.
#[derive(Clone)]
#[repr(transparent)]
pub struct BondSpendingKey([u8; 32]);

impl core::fmt::Debug for BondSpendingKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("BondSpendingKey(<redacted>)")
    }
}



impl BondSpendingKey {
    /// Which derivation turns a seed into a [`BondSpendingKey`].
    ///
    /// Both are domain-separated KDFs over the same seed and neither is stronger here; the choice
    /// is one of ecosystem convention. They produce different keys, so this has to be settled
    /// before a network carries real bonds: changing it afterwards is fund loss, not a version
    /// bump.
    ///
    /// A constant rather than a Cargo feature deliberately. Features unify additively across the
    /// whole graph, so `--all-features`, or the docs.rs build which sets `all-features = true`,
    /// would silently flip the scheme. A constant also keeps both arms compiled, so the unselected
    /// one cannot rot.
    pub const DEV_KEY_IS_BLAKE3_INSTEAD_OF_ZIP32: bool = true; // TODO(@prod): decide
    pub const BOND_ROOT_BLAKE3_CONTEXT: &str = "Crosslink bond root v1";
    /// The BLAKE3 key-derivation context of a bond key's 32-byte BLINCS seed.
    pub const BOND_KEY_SEED_CONTEXT: &str = "Crosslink bond key v2 BLINCS seed";
    /// The BLAKE3 key-derivation context of the bond viewing key.
    pub const BOND_VIEWING_KEY_CONTEXT: &str = "Crosslink bond viewing key v1";
    /// Applied by both schemes, so an input valid under one is valid under the other.
    /// `ChildIndex::hardened` panics above the account bound.
    const BOND_ROOT_SEED_MIN: usize = 32;
    const BOND_ROOT_SEED_MAX: usize = 252;
    const BOND_ROOT_ACCOUNT_MAX: u32 = 1 << 31;


    /// TODO(@Prod): placeholder, not a real allocation. Must be set before any network carries
    /// real bonds; changing it moves every bond key.
    pub const CROSSLINK_ZIP_NUMBER: u16 = 0;

    const ZIP32_CONTEXT: &'static [u8] = Self::BOND_ROOT_BLAKE3_CONTEXT.as_bytes();

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn inputs_ok(seed: &[u8], account_id: u32) -> bool {
        seed.len() >= Self::BOND_ROOT_SEED_MIN
            && seed.len() <= Self::BOND_ROOT_SEED_MAX
            && account_id < Self::BOND_ROOT_ACCOUNT_MAX
    }

    /// The 32-byte BLINCS seed of a bond's key: [`scheme::derive`] under
    /// [`Self::BOND_KEY_SEED_CONTEXT`] of this key, `target`, `amount_zats` (u64 LE) and
    /// `bond_salt`. `target` is the 32 bytes the bond's creating action names its finalizer by
    /// (`StakingAction::bond_terms`: a Create's cold-key hash `K`, a ConvertFinalizerReward's
    /// identity), not wherever a later redelegate moved the bond.
    ///
    /// `bond_salt` separates two bonds identical in every other input, which would otherwise
    /// collide on one key and be rejected as a duplicate. Carrying it on the wire is what lets
    /// recovery need nothing wallet-local: read the salt, target and amount off the create
    /// action and derive.
    pub fn derive_signing_key_seed(&self, target: &[u8; 32], amount_zats: u64, bond_salt: &BondSalt) -> [u8; 32] {
        let mut seed = [0u8; 32];
        scheme::derive(Self::BOND_KEY_SEED_CONTEXT, &bond_terms(&self.0, &[], target, amount_zats, bond_salt), &mut seed);
        seed
    }

    /// A bond's permanent signing key, derived once at creation from the terms of
    /// [`Self::derive_signing_key_seed`]. Takes seconds: a wallet derives it only for a bond
    /// its viewing key detects ([`Self::recover_signing_key`]).
    pub fn derive_signing_key(&self, target: &[u8; 32], amount_zats: u64, bond_salt: &BondSalt) -> BondSigningKey {
        signing_key_from_seed(self.derive_signing_key_seed(target, amount_zats, bond_salt))
    }

    /// The signing key for a bond this account created, from the creating action's terms, the
    /// `unique_pubkey` it published and its detection `tag`; `None` if the bond is not ours.
    /// This is the recovery test, and it needs nothing wallet-local beyond the account key. The
    /// tag decides at once for a bond of another account; the key, which takes seconds, is
    /// derived only for a bond the tag claims, and must then be the published one.
    pub fn recover_signing_key(
        &self,
        target: &[u8; 32],
        amount_zats: u64,
        bond_salt: &BondSalt,
        unique_pubkey: BondKey,
        tag: &BondTag,
    ) -> Option<BondSigningKey> {
        if !self.viewing_key().detects(tag, &unique_pubkey, target, amount_zats, bond_salt) {
            return None;
        }
        let signing_key = self.derive_signing_key(target, amount_zats, bond_salt);
        (signing_key.public_key() == unique_pubkey).then_some(signing_key)
    }

    /// The bond's `unique_pubkey`. Takes seconds, as [`Self::derive_signing_key`] does.
    pub fn derive_pub_key(&self, target: &[u8; 32], amount_zats: u64, bond_salt: &BondSalt) -> BondKey {
        self.derive_signing_key(target, amount_zats, bond_salt).public_key()
    }

    /// The account's bond viewing key: [`scheme::derive`] of this key under
    /// [`Self::BOND_VIEWING_KEY_CONTEXT`]. It finds the account's bonds and cannot sign for them.
    pub fn viewing_key(&self) -> BondViewingKey {
        let mut key = [0u8; 32];
        scheme::derive(Self::BOND_VIEWING_KEY_CONTEXT, &self.0, &mut key);
        BondViewingKey(key)
    }

    pub fn from_seed(seed: &[u8], account_id: u32) -> Option<Self> {
        match Self::DEV_KEY_IS_BLAKE3_INSTEAD_OF_ZIP32 {
            true => Self::from_seed_blake3(seed, account_id),
            false => Self::from_seed_zip32(seed, account_id),
        }
    }

    pub fn from_seed_blake3(seed: &[u8], account_id: u32) -> Option<Self> {
        if !Self::inputs_ok(seed, account_id) {
            return None;
        }

        let mut hasher = blake3::Hasher::new_derive_key(Self::BOND_ROOT_BLAKE3_CONTEXT);
        hasher.update(seed);
        hasher.update(&account_id.to_le_bytes());
        Some(Self(*hasher.finalize().as_bytes()))
    }

    pub fn from_seed_zip32(seed: &[u8], account_id: u32) -> Option<Self> {
        if !Self::inputs_ok(seed, account_id) {
            return None;
        }

        let subpath = [zip32::registered::PathElement::new(
            zip32::ChildIndex::hardened(account_id),
            b"",
        )];
        let key = zip32::registered::SecretKey::from_subpath(
            Self::ZIP32_CONTEXT,
            seed,
            Self::CROSSLINK_ZIP_NUMBER,
            &subpath,
        );

        match key {
            Ok(key) => Some(Self(*key.data())),
            Err(_) => None,
        }
    }
}

/// What a bond's key seed and its detection tag are derived from: `prefix` (the bond spending
/// key, or the viewing key and the bond key), then the creating action's terms.
fn bond_terms(key: &[u8; 32], bond_key: &[u8], target: &[u8; 32], amount_zats: u64, bond_salt: &BondSalt) -> Vec<u8> {
    let mut material = Vec::with_capacity(32 + bond_key.len() + 32 + 8 + 32);
    material.extend_from_slice(key);
    material.extend_from_slice(bond_key);
    material.extend_from_slice(target);
    material.extend_from_slice(&amount_zats.to_le_bytes());
    material.extend_from_slice(&bond_salt.0);
    material
}

/// The bond signing key of a BLINCS seed. Tests make each key once a run, as one takes seconds,
/// and a wallet's tests sign for one bond many times.
#[cfg(not(all(feature = "std", any(test, feature = "test-dependencies"))))]
fn signing_key_from_seed(seed: [u8; 32]) -> BondSigningKey {
    BondSigningKey::from_seed(seed)
}

#[cfg(all(feature = "std", any(test, feature = "test-dependencies")))]
fn signing_key_from_seed(seed: [u8; 32]) -> BondSigningKey {
    use std::sync::Mutex;
    static KEYS: Mutex<Vec<([u8; 32], BondSigningKey)>> = Mutex::new(Vec::new());
    if let Some((_, key)) = KEYS.lock().unwrap().iter().find(|(known, _)| *known == seed) {
        return key.clone();
    }
    // Made outside the lock, so tests that need different keys make them at once.
    let key = BondSigningKey::from_seed(seed);
    KEYS.lock().unwrap().push((seed, key.clone()));
    key
}

/// An account's bond viewing key, derived from its [`BondSpendingKey`]
/// ([`BondSpendingKey::viewing_key`]). It computes and tests the detection tag every
/// bond-creating action carries, so it finds the account's bonds on chain with one hash each,
/// without the seconds a BLINCS key takes; it cannot sign for them.
///
/// `Debug` is redacted: the key links every bond of the account.
#[derive(Clone)]
pub struct BondViewingKey([u8; 32]);

impl core::fmt::Debug for BondViewingKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("BondViewingKey(<redacted>)")
    }
}

impl BondViewingKey {
    /// The BLAKE3 key-derivation context of a bond's detection tag.
    pub const BOND_TAG_CONTEXT: &str = "Crosslink bond tag v1";

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The detection tag of the bond `bond_key` that a creating action makes on the terms
    /// `target`, `amount_zats` and `bond_salt` (those of
    /// [`BondSpendingKey::derive_signing_key_seed`]): [`scheme::derive`] under
    /// [`Self::BOND_TAG_CONTEXT`] of this key, the tagged bond key, `target`, `amount_zats`
    /// (u64 LE) and `bond_salt`. Since it covers the key and the terms, a tag copied onto any
    /// other bond, or onto this key under other terms, does not match there.
    pub fn tag(&self, bond_key: &BondKey, target: &[u8; 32], amount_zats: u64, bond_salt: &BondSalt) -> BondTag {
        let mut tag = [0u8; 32];
        scheme::derive(Self::BOND_TAG_CONTEXT, &bond_terms(&self.0, bond_key.as_bytes(), target, amount_zats, bond_salt), &mut tag);
        BondTag(tag)
    }

    /// Whether `tag` is this key's tag of the bond `bond_key` on these terms, so the bond is
    /// this account's.
    pub fn detects(&self, tag: &BondTag, bond_key: &BondKey, target: &[u8; 32], amount_zats: u64, bond_salt: &BondSalt) -> bool {
        self.tag(bond_key, target, amount_zats, bond_salt).0.ct_eq(&tag.0).into()
    }
}

#[cfg(test)]
mod tests {
    use super::{BondKey, BondSalt, BondSpendingKey, BondTag};
    use zcash_primitives::bft::verify_bond_signature;

    const ROOT_A: [u8; 32] = [0xa1; 32];
    const ROOT_B: [u8; 32] = [0xb2; 32];
    const FINALIZER: [u8; 32] = [0xf0; 32];
    const AMOUNT: u64 = 100_000;
    const SALT: BondSalt = BondSalt([0x5a; 32]);
    const SEED: [u8; 32] = [0x7c; 32];
    /// A bond key no test derives, for tests of the tag alone, which need no BLINCS key.
    const OTHER_KEY: BondKey = BondKey::from_blincs([0x3d; 24]);

    fn sk(bytes: [u8; 32]) -> BondSpendingKey {
        BondSpendingKey::from_bytes(bytes)
    }

    fn seed(root: &BondSpendingKey, target: &[u8; 32], amount_zats: u64, salt: &BondSalt) -> [u8; 32] {
        root.derive_signing_key_seed(target, amount_zats, salt)
    }

    /// The published bond key is a BLINCS key whose signatures verify as bond signatures.
    #[test]
    fn pub_key_matches_its_signing_key() {
        let root = sk(ROOT_A);
        let signing_key = root.derive_signing_key(&FINALIZER, AMOUNT, &SALT);
        let pk = root.derive_pub_key(&FINALIZER, AMOUNT, &SALT);
        assert_eq!(signing_key.public_key(), pk);

        let sighash = [0x42; 32];
        let sig = signing_key.sign(&sighash).unwrap();
        assert!(verify_bond_signature(&pk, &sighash, &sig));
    }

    /// Varying the salt alone is what lets one account bond the same amount to the same
    /// finalizer twice without colliding on a key consensus rejects as a duplicate.
    #[test]
    fn every_input_separates_keys() {
        let base = seed(&sk(ROOT_A), &FINALIZER, AMOUNT, &SALT);

        assert_ne!(base, seed(&sk(ROOT_B), &FINALIZER, AMOUNT, &SALT));
        assert_ne!(base, seed(&sk(ROOT_A), &[0xf1; 32], AMOUNT, &SALT));
        assert_ne!(base, seed(&sk(ROOT_A), &FINALIZER, AMOUNT + 1, &SALT));
        assert_ne!(base, seed(&sk(ROOT_A), &FINALIZER, AMOUNT, &BondSalt([0x5b; 32])));
    }

    /// Recovery needs nothing but the creating action's terms, key and tag as they appear on
    /// chain.
    #[test]
    fn recovers_own_bond_from_its_terms_alone() {
        let root = sk(ROOT_A);
        let published = root.derive_pub_key(&FINALIZER, AMOUNT, &SALT);
        let tag = root.viewing_key().tag(&published, &FINALIZER, AMOUNT, &SALT);

        let recovered = root
            .recover_signing_key(&FINALIZER, AMOUNT, &SALT, published, &tag)
            .expect("our own bond");
        assert_eq!(recovered.public_key(), published);

        assert!(sk(ROOT_B).recover_signing_key(&FINALIZER, AMOUNT, &SALT, published, &tag).is_none());
        // a scrambled salt no longer derives to the published key, so it must stay in the txid
        assert!(root.recover_signing_key(&FINALIZER, AMOUNT, &BondSalt([0x5b; 32]), published, &tag).is_none());
    }

    /// A tag the viewing key made for a key it did not derive claims the bond, and recovery
    /// still refuses it: the derived key must be the published one.
    #[test]
    fn recovery_refuses_a_tagged_key_that_is_not_ours() {
        let root = sk(ROOT_A);
        let tag = root.viewing_key().tag(&OTHER_KEY, &FINALIZER, AMOUNT, &SALT);
        assert!(root.recover_signing_key(&FINALIZER, AMOUNT, &SALT, OTHER_KEY, &tag).is_none());
    }

    /// The viewing key detects its own account's bonds and no other account's.
    #[test]
    fn viewing_key_detects_only_its_own_bonds() {
        let ours = sk(ROOT_A).viewing_key();
        let theirs = sk(ROOT_B).viewing_key();
        let tag = ours.tag(&OTHER_KEY, &FINALIZER, AMOUNT, &SALT);
        assert!(!theirs.detects(&tag, &OTHER_KEY, &FINALIZER, AMOUNT, &SALT));
        assert!(!ours.detects(&theirs.tag(&OTHER_KEY, &FINALIZER, AMOUNT, &SALT), &OTHER_KEY, &FINALIZER, AMOUNT, &SALT));
        assert!(!ours.detects(&BondTag([0; 32]), &OTHER_KEY, &FINALIZER, AMOUNT, &SALT));
    }

    #[test]
    fn viewing_key_detects_only_its_own_bonds_control() {
        let ours = sk(ROOT_A).viewing_key();
        let tag = ours.tag(&OTHER_KEY, &FINALIZER, AMOUNT, &SALT);
        assert!(ours.detects(&tag, &OTHER_KEY, &FINALIZER, AMOUNT, &SALT));
    }

    /// The tag covers the bond's key and every term of its creation, so a tag copied onto a bond
    /// that differs in any of them is not detected there.
    #[test]
    fn copied_tag_is_not_detected_on_other_terms() {
        let vk = sk(ROOT_A).viewing_key();
        let tag = vk.tag(&OTHER_KEY, &FINALIZER, AMOUNT, &SALT);
        assert!(!vk.detects(&tag, &OTHER_KEY, &[0xf1; 32], AMOUNT, &SALT), "another target");
        assert!(!vk.detects(&tag, &OTHER_KEY, &FINALIZER, AMOUNT * 10, &SALT), "another amount");
        assert!(!vk.detects(&tag, &OTHER_KEY, &FINALIZER, AMOUNT, &BondSalt([0x5b; 32])), "another salt");
        assert!(!vk.detects(&tag, &BondKey::from_blincs([0x3e; 24]), &FINALIZER, AMOUNT, &SALT), "another key");
    }

    #[test]
    fn copied_tag_is_not_detected_on_other_terms_control() {
        let vk = sk(ROOT_A).viewing_key();
        let tag = vk.tag(&OTHER_KEY, &FINALIZER, AMOUNT, &SALT);
        assert!(vk.detects(&tag, &OTHER_KEY, &FINALIZER, AMOUNT, &SALT));
    }

    /// Known answers. Every other test here is relational, so transposing the material
    /// slices, or switching the account index to big-endian, would leave them all green while
    /// silently moving every bond key that has ever been issued. The root's bytes were computed
    /// apart from this code; the rest were recorded from it.
    #[test]
    fn derivation_matches_known_answers() {
        let root = BondSpendingKey::from_seed_blake3(&SEED, 0).expect("in range");
        assert_eq!(*root.as_bytes(), [
            0xff, 0xf7, 0xc1, 0xad, 0x9c, 0x3e, 0x94, 0x2e,
            0xda, 0x89, 0x5f, 0x44, 0x54, 0xf5, 0x0e, 0x72,
            0x51, 0x9a, 0x2e, 0xa7, 0x1c, 0x77, 0xf6, 0x8d,
            0xe6, 0x36, 0x71, 0x8f, 0x17, 0x1e, 0xb5, 0x41,
        ]);

        let a = sk(ROOT_A);
        assert_eq!(hex::encode(seed(&a, &FINALIZER, AMOUNT, &SALT)), "1132163259231e41c022855a93ff6ff6a7e27177f75d042ab4381cdb9e3a58af");
        assert_eq!(hex::encode(a.viewing_key().as_bytes()), "e987d3278528eb30e19f2909bf0a43f034646ebcb9a6d777c3bb60780c4f39fa");
        assert_eq!(hex::encode(a.viewing_key().tag(&OTHER_KEY, &FINALIZER, AMOUNT, &SALT).0), "2d9dc91060446b39bb73d686dafe7236b4e5b989c6c51ea46f943b3cc674f63f");
        assert_eq!(format!("{}", a.derive_pub_key(&FINALIZER, AMOUNT, &SALT)), "04de60690943d4d3301343a66f2b534813fc83e29c49a6802f");
    }

    /// A bond made under one account must not be recoverable under another.
    #[test]
    fn roots_are_account_scoped() {
        assert_ne!(
            *BondSpendingKey::from_seed(&SEED, 0).expect("in range").as_bytes(),
            *BondSpendingKey::from_seed(&SEED, 1).expect("in range").as_bytes(),
        );
    }

    /// Out-of-range inputs return `None` rather than panicking in `ChildIndex::hardened`.
    /// The upper seed bound exists only so both schemes accept the same inputs.
    #[test]
    fn out_of_range_inputs_are_rejected() {
        assert!(BondSpendingKey::from_seed(&[0x7c; 31], 0).is_none());
        assert!(BondSpendingKey::from_seed(&[0x7c; 253], 0).is_none());
        assert!(BondSpendingKey::from_seed(&SEED, 1 << 31).is_none());
        assert!(BondSpendingKey::from_seed(&SEED, (1 << 31) - 1).is_some());
    }

    /// The schemes disagree, which is why the choice has to be settled before launch:
    /// flipping it afterwards orphans every existing bond key.
    #[test]
    fn root_schemes_disagree() {
        assert_ne!(
            *BondSpendingKey::from_seed_blake3(&SEED, 0).expect("in range").as_bytes(),
            *BondSpendingKey::from_seed_zip32(&SEED, 0).expect("in range").as_bytes(),
        );
    }
}
