use std::path::Path;

use zcash_primitives::bft::{FinalizerAddress, PubKeyID};
use zcash_protocol::consensus::NetworkType;
use zebra_chain::parameters::SlashForkConfig;
use zebrad::config::ZebradConfig;

// The existing fixture's staking-aligned activation and certificate heights.
const ACTIVATION_HEIGHT: u64 = 20_736;
const CERTIFICATE_HEIGHT: u64 = 10;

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

/// A terminated finalizer is its identity in 64 hex characters, byte-reversed as every RPC prints
/// one, and the rule serializes the identity's bytes.
#[test]
fn slashfork_identities_keep_their_byte_order() {
    // Non-palindromic bytes catch accidental reversal changes.
    let text = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let mut expected_key = [0u8; 32];
    let last_index = expected_key.len() - 1;
    for (i, byte) in expected_key.iter_mut().enumerate() {
        *byte = (last_index - i) as u8;
    }
    let parsed = parse_rule(&[text]).unwrap();
    assert_eq!(parsed.terminated_finalizers, vec![PubKeyID(expected_key)]);
    assert_eq!(parse_rule(&[&text.to_uppercase()]).unwrap(), parsed);
    assert_eq!(PubKeyID(expected_key).to_string(), text);

    // Independent expected layout: heights, count, then the identity's bytes.
    let mut expected = ACTIVATION_HEIGHT.to_le_bytes().to_vec();
    expected.extend_from_slice(&CERTIFICATE_HEIGHT.to_le_bytes());
    expected.extend_from_slice(&1u32.to_le_bytes());
    expected.extend_from_slice(&expected_key);
    let mut bytes = Vec::new();
    parsed.zcash_serialize(&mut bytes).unwrap();
    assert_eq!(bytes, expected);
    assert_eq!(SlashForkConfig::zcash_deserialize(bytes.as_slice()).unwrap(), parsed);

    let serialized = toml::to_string(&parsed).unwrap();
    assert_eq!(toml::from_str::<SlashForkConfig>(&serialized).unwrap(), parsed);
}

#[test]
fn slashfork_duplicate_identities_rejected() {
    let identity = PubKeyID([0x5d; 32]).to_string();
    for entries in [[identity.clone(), identity.clone()], [identity.clone(), identity.to_uppercase()]] {
        assert!(parse_rule(&entries.each_ref().map(String::as_str))
            .unwrap_err()
            .to_string()
            .contains("duplicate finalizer"));
    }
}

/// Only an identity is taken: a finalizer address names an identity only on a chain (its stamp
/// and the identity hash the chain id), which a slashfork rule does not know, so an address's text
/// form is refused as any other length is.
#[test]
fn slashfork_addresses_and_unsupported_lengths_rejected() {
    let address = FinalizerAddress { cold_key_hash: [7; 32], intent_secret: [8; 16] };
    for entry in [
        String::new(),
        "a".repeat(63),
        "a".repeat(65),
        "a".repeat(192),
        address.encode(NetworkType::Regtest),
        address.encode(NetworkType::Main),
    ] {
        assert!(
            parse_rule(&[&entry]).unwrap_err().to_string().contains("64 hex characters"),
            "{entry}"
        );
    }
    for entry in ["g".repeat(64), "é".repeat(32)] {
        assert!(parse_rule(&[&entry]).is_err());
    }
    assert!(toml::from_str::<SlashForkConfig>(&format!(
        "pow_activation_height = {ACTIVATION_HEIGHT}\nbft_certificate_height = {CERTIFICATE_HEIGHT}\nterminated_finalizers = [1]\n",
    )).is_err());
}

#[test]
fn slashfork_config_loads_identities() {
    let identity = PubKeyID([0x3c; 32]);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("zebrad.toml");
    std::fs::write(&path, format!(
        "[[state.slashforks]]\npow_activation_height = {ACTIVATION_HEIGHT}\nbft_certificate_height = {CERTIFICATE_HEIGHT}\nterminated_finalizers = [\"{identity}\"]\n",
    )).unwrap();
    let loaded = ZebradConfig::load(Some(path)).unwrap();
    assert!(loaded.state.slashforks.iter().any(|rule| rule.terminated_finalizers == vec![identity]));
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
