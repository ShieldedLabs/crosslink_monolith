//! Prints the zfinv2 address and identity a node would have with a given finalizer key secret,
//! without running one: for staking to a throwaway finalizer, or naming it in a slashfork rule.
//!
//! cargo run --profile release-iter -p zebrad --example finalizer_address -- <secret> <network> <genesis hash>
//!
//! `<secret>` is 64 hex characters, as `state.explicit_bft_key_secret` takes it; `<network>` is
//! main, test or regtest; `<genesis hash>` is the chain's block 0 hash as RPCs show it
//! (`getblockhash 0`), the chain id the address names an identity on. The identity is printed
//! byte-reversed, as RPCs, logs and `state.slashforks.terminated_finalizers` show identities.
//! It is derived as zebrad's start derives its own (`NodeFinalizerKeys::from_secret`).

use std::str::FromStr;

use zcash_protocol::consensus::NetworkType;

fn main() {
    let usage = "usage: finalizer_address <secret: 64 hex> <main|test|regtest> <genesis hash>";
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [secret, network, genesis] = &args[..] else { panic!("{usage}") };
    let secret: [u8; 32] = hex::decode(secret).ok().and_then(|s| s.try_into().ok()).expect(usage);
    let network = match network.as_str() {
        "main" => NetworkType::Main,
        "test" => NetworkType::Test,
        "regtest" => NetworkType::Regtest,
        _ => panic!("{usage}"),
    };
    let chain_id = zebra_chain::block::Hash::from_str(genesis).expect(usage).0;

    // The salt path is where a running node keeps its cold key's signing state; nothing is
    // signed here, so nothing is written there.
    let keys = zebra_state::new_network::bft::NodeFinalizerKeys::from_secret(
        &secret,
        chain_id,
        std::env::temp_dir().join("finalizer_address_example.salt"),
    );
    let address = zcash_primitives::bft::FinalizerAddress::of(&keys.cold_identity);
    println!("address  {}", address.encode(network));
    println!("identity {}", keys.identity());
}
