//! Constants for the Zcash test network.

/// The testnet coin type for ZEC, as defined by [SLIP 44].
///
/// [SLIP 44]: https://github.com/satoshilabs/slips/blob/master/slip-0044.md
pub const COIN_TYPE: u32 = 1;

/// The HRP for a Bech32m-encoded testnet Crosslink finalizer address (zfinv2), the address a bond
/// names its finalizer by. Bech32m as [ZIP 316][zip-0316] extends it, with no 90-character limit.
///
/// [zip-0316]: https://zips.z.cash/zip-0316
pub const HRP_FINALIZER_ADDRESS: &str = "zfintest";
