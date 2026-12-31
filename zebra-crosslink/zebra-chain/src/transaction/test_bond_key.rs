//! The bond signing keys of tests. Outside `test` and `proptest-impl`, as the test format of
//! zebrad, which a plain build compiles, makes its bond keys here.

use zcash_primitives::bft::BondSigningKey;

/// The bond signing key whose BLINCS seed is `seed`, made once a process: making one takes
/// far longer than signing with it, and tests sign with a few keys many times.
pub fn test_bond_signing_key(seed: [u8; 32]) -> BondSigningKey {
    static KEYS: std::sync::Mutex<Vec<([u8; 32], BondSigningKey)>> =
        std::sync::Mutex::new(Vec::new());
    let mut keys = KEYS.lock().expect("no test panics while holding the key cache");
    if let Some((_, key)) = keys.iter().find(|(known, _)| *known == seed) {
        return key.clone();
    }
    let key = BondSigningKey::from_seed(seed);
    keys.push((seed, key.clone()));
    key
}
