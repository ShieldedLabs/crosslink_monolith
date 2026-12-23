use std::path::Path;

use proptest::prelude::*;
use zcash_primitives::bft::FinalizerAddress;
use zebrad::crosslink::test_format::test_finalizer_key;
use zebra_chain::parameters::SlashForkConfig;
use zebrad::config::ZebradConfig;

// The existing fixture's staking-aligned activation and certificate heights.
const ACTIVATION_HEIGHT: u64 = 20_736;
const CERTIFICATE_HEIGHT: u64 = 10;

fn address(seed: &[u8]) -> FinalizerAddress {
    FinalizerAddress::create(&test_finalizer_key(seed).0)
}

fn parse_rule(entries: &[&str]) -> Result<SlashForkConfig, toml::de::Error> {
    let entries = entries
        .iter()
        .map(|s| format!("{s:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    toml::from_str(&format!(
        "pow_activation_height = {ACTIVATION_HEIGHT}\nbft_certificate_height = {CERTIFICATE_HEIGHT}\nterminated_finalizers = [{entries}]\n",
    ))
}

#[test]
fn slashfork_rule_keeps_only_the_public_keys() {
    let addresses = [address(b"slashfork-first"), address(b"slashfork-second")];
    let encoded = addresses.each_ref().map(FinalizerAddress::encode);
    let rule = parse_rule(&encoded.each_ref().map(String::as_str)).unwrap();
    assert_eq!(rule.terminated_finalizers, addresses.each_ref().map(|address| address.pub_key));

    // Independent expected layout: heights, count, then raw key bytes (no signature).
    let mut expected = ACTIVATION_HEIGHT.to_le_bytes().to_vec();
    expected.extend_from_slice(&CERTIFICATE_HEIGHT.to_le_bytes());
    expected.extend_from_slice(&2u32.to_le_bytes());
    for address in &addresses {
        expected.extend_from_slice(&address.pub_key.0);
    }
    let mut bytes = Vec::new();
    rule.zcash_serialize(&mut bytes).unwrap();
    assert_eq!(bytes, expected);
    assert_eq!(SlashForkConfig::zcash_deserialize(bytes.as_slice()).unwrap(), rule);
}

#[test]
fn slashfork_duplicate_addresses_rejected() {
    let encoded = address(b"slashfork-duplicate").encode();
    assert!(parse_rule(&[&encoded, &encoded])
        .unwrap_err()
        .to_string()
        .contains("duplicate finalizer"));
}

proptest! {
    /// Any key's address is accepted, its bare key is refused, and so is the address with any one
    /// character replaced.
    #[test]
    fn slashfork_accepts_exactly_the_signed_address(
        seed in any::<[u8; 32]>(),
        position in 0..134usize,
        replacement in "[A-Za-z0-9_-]",
    ) {
        let address = address(&seed);
        let mut encoded = address.encode();
        prop_assert_eq!(parse_rule(&[&encoded]).unwrap().terminated_finalizers, vec![address.pub_key]);
        prop_assert!(parse_rule(&[&address.pub_key.to_string()]).is_err());

        prop_assume!(encoded[position..=position] != replacement);
        encoded.replace_range(position..=position, &replacement);
        prop_assert!(parse_rule(&[&encoded]).is_err());
    }
}

#[test]
fn slashfork_invalid_addresses_and_unsupported_lengths_rejected() {
    let valid = address(b"slashfork-invalid");
    let encoded = valid.encode();
    let mut bad_signature = valid;
    bad_signature.sig.0[0] ^= 1;
    let mut bad_key = valid;
    bad_key.pub_key.0[0] ^= 1;
    for entry in [
        bad_signature.encode(),
        bad_key.encode(),
        encoded.replacen("zfinv1", "zfinv2", 1),
        format!("{}=", &encoded[..encoded.len() - 1]),
        format!("{}+", &encoded[..encoded.len() - 1]),
        format!("zfinv1{}", "é".repeat(64)),
    ] {
        assert!(parse_rule(&[&entry])
            .unwrap_err()
            .to_string()
            .contains("invalid finalizer address"));
    }
    for entry in [
        String::new(),
        "a".repeat(63),
        "a".repeat(64),
        "a".repeat(65),
        encoded[..encoded.len() - 1].to_owned(),
        format!("{encoded}A"),
        "a".repeat(192),
    ] {
        assert!(parse_rule(&[&entry])
            .unwrap_err()
            .to_string()
            .contains("134-character zfinv1 finalizer address"));
    }
    assert!(toml::from_str::<SlashForkConfig>(&format!(
        "pow_activation_height = {ACTIVATION_HEIGHT}\nbft_certificate_height = {CERTIFICATE_HEIGHT}\nterminated_finalizers = [1]\n",
    )).is_err());
}

fn fixtures_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/slashfork_configs")
}

#[test]
fn slashfork_valid_config_loads() {
    ZebradConfig::load(Some(fixtures_dir().join("valid.toml")))
        .expect("valid slashfork config should load");
}

#[test]
fn slashfork_invalid_configs_rejected() {
    let cases = [
        (
            "misaligned-height.toml",
            "must be a multiple of the staking period",
        ),
        ("zero-height.toml", "must be greater than zero"),
        ("duplicate-finalizers.toml", "duplicate finalizer"),
        ("empty-finalizers.toml", "must list at least one finalizer"),
    ];

    for (file, expected_msg) in cases {
        let error = ZebradConfig::load(Some(fixtures_dir().join(file)))
            .err()
            .unwrap_or_else(|| panic!("{file} should have been rejected at config load"));

        let mut rendered = format!("{error}\n{error:?}");
        let mut source = std::error::Error::source(&error);
        while let Some(inner) = source {
            rendered.push('\n');
            rendered.push_str(&inner.to_string());
            source = inner.source();
        }

        assert!(
            rendered.contains(expected_msg),
            "{file}: expected error containing {expected_msg:?}, got:\n{rendered}",
        );
    }
}
