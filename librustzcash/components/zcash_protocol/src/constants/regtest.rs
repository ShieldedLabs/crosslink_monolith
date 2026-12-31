//! # Regtest constants
//!
//! `regtest` is a `zcashd`-specific environment used for local testing. They mostly reuse
//! the testnet constants.
//! These constants are defined in [the `zcashd` codebase].
//!
//! [the `zcashd` codebase]: <https://github.com/zcash/zcash/blob/128d863fb8be39ee294fda397c1ce3ba3b889cb2/src/chainparams.cpp#L482-L496>

/// The regtest cointype reuses the testnet cointype
pub const COIN_TYPE: u32 = 1;

/// The HRP for a Bech32m-encoded regtest Crosslink finalizer address (zfinv2), the address a bond
/// names its finalizer by. Bech32m as [ZIP 316][zip-0316] extends it, with no 90-character limit.
///
/// [zip-0316]: https://zips.z.cash/zip-0316
pub const HRP_FINALIZER_ADDRESS: &str = "zfinregtest";
