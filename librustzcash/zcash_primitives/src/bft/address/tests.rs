use bech32::{primitives::iter::Fe32IterExt, Bech32m, Hrp};

use super::*;
use crate::bft::identity::{cold_key_hash, grind_intent_secret};
use crate::bft::scheme::{ColdPublicKey, BLINCS_PUBLIC_KEY_BYTES};

/// BLINCS's published known-answer key (`test_vectors/blincs_v2_kat.json`, `pk`).
const BLINCS_KAT_PUBLIC_KEY: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf6f0a0da6f408a013220ab7bbba9c00bb";
const CHAIN: [u8; 32] = [0x11; 32];
/// The first passing intent secret of the cold seed 0x33 x 32 for the KAT key on [CHAIN]
/// (`identity::tests`, computed independently there).
const KAT_R: &str = "f19dcdc3923a90100fb96021b737c547";
const NETWORKS: [NetworkType; 3] = [NetworkType::Main, NetworkType::Test, NetworkType::Regtest];

fn kat_address() -> FinalizerAddress {
    let bytes: [u8; BLINCS_PUBLIC_KEY_BYTES] = hex::decode(BLINCS_KAT_PUBLIC_KEY).unwrap().try_into().unwrap();
    FinalizerAddress {
        cold_key_hash: cold_key_hash(&ColdPublicKey::Blincs(bytes)),
        intent_secret: hex::decode(KAT_R).unwrap().try_into().unwrap(),
    }
}

/// `payload` in bech32m under `prefix`, with no checks on what it holds.
fn text_of(prefix: &str, payload: &[u8]) -> std::string::String {
    bech32::encode::<Bech32mZip316>(Hrp::parse(prefix).unwrap(), payload).unwrap()
}

fn payload_of(address: &FinalizerAddress) -> std::vec::Vec<u8> {
    let mut payload = std::vec![FinalizerAddress::VERSION];
    payload.extend_from_slice(&address.to_bytes());
    payload
}

/// Known answers for the text form, computed independently: Python, with the BIP 350 reference
/// bech32m (`segwit_addr.py`'s `bech32_encode` and `convertbits`, constant 0x2bc830a3, no
/// 90-character limit) and `blake3` 1.0.12 for `K`, the stamp and the identity. Command, in
/// `zcash_primitives/src/bft/testdata`:
/// `python3 -m pip install blake3==1.0.12 && python3 zfin_address_kat.py`.
#[test]
fn text_form_matches_the_bip_350_reference() {
    let address = kat_address();
    assert_eq!(hex::encode(address.cold_key_hash), "16a7385b16a7a10804d79dbbf258126e2f541545319275d60678ec5d58236eb4");
    assert_eq!(hex::encode(address.identity(&CHAIN).0), "352950c0f6f2b7b91627a7a3344ecb988771a5630c142a479ef979d301fd03a7");
    let expected = [
        (NetworkType::Main, "zfin1qgt2wwzmz6n6zzqy67wmhujczfhz74q4g5ceyawkqeuwch2cydhtfuvaehpeyw5szq8mjcppkumu23cw45vnl"),
        (NetworkType::Test, "zfintest1qgt2wwzmz6n6zzqy67wmhujczfhz74q4g5ceyawkqeuwch2cydhtfuvaehpeyw5szq8mjcppkumu23culn3sq"),
        (NetworkType::Regtest, "zfinregtest1qgt2wwzmz6n6zzqy67wmhujczfhz74q4g5ceyawkqeuwch2cydhtfuvaehpeyw5szq8mjcppkumu23cfjhd2a"),
    ];
    for (network, text) in expected {
        assert_eq!(address.encode(network), text);
        assert_eq!(FinalizerAddress::decode(text, network, &CHAIN), Ok(address));
    }
    assert_eq!(expected.map(|(_, text)| text.len()), [90, 94, 97]);
}

/// An address ground from a cold seed survives its text form on every network, and the bytes a
/// staking action carries.
#[test]
fn addresses_round_trip_on_every_network() {
    for seed in 0u8..3 {
        let cold_key_hash = [seed; 32];
        let (_, intent_secret) = grind_intent_secret(&[seed ^ 0x40; 32], &CHAIN, &cold_key_hash);
        let address = FinalizerAddress { cold_key_hash, intent_secret };
        assert!(address.stamp_passes(&CHAIN));
        assert_eq!(address.checked_identity(&CHAIN), Some(address.identity(&CHAIN)));
        for network in NETWORKS {
            let text = address.encode(network);
            assert!(text.starts_with(&std::format!("{}1", finalizer_address_prefix(network))), "{text}");
            assert_eq!(FinalizerAddress::decode(&text, network, &CHAIN), Ok(address));
            // Upper case is the same address (bech32 allows it whole, never mixed).
            assert_eq!(FinalizerAddress::decode(&text.to_ascii_uppercase(), network, &CHAIN), Ok(address));
        }
        let mut wire = std::vec::Vec::new();
        address.write(&mut wire).unwrap();
        assert_eq!(wire.len(), FinalizerAddress::BYTES);
        assert_eq!(FinalizerAddress::read(&wire[..]).unwrap(), address);
        let json = serde_json::to_string(&address).unwrap();
        assert_eq!(json, std::format!("\"{}\"", hex::encode(wire)));
        assert_eq!(serde_json::from_str::<FinalizerAddress>(&json).unwrap(), address);
    }
}

#[test]
fn decoding_refuses_what_is_not_an_address_of_the_network_and_chain() {
    let address = kat_address();
    let text = address.encode(NetworkType::Test);
    let decode = |text: &str| FinalizerAddress::decode(text, NetworkType::Test, &CHAIN);

    // A typo anywhere in the data, or in the checksum, fails the checksum.
    let swap = |text: &str, at: usize| {
        let mut chars: std::vec::Vec<char> = text.chars().collect();
        chars[at] = if chars[at] == 'q' { 'p' } else { 'q' };
        chars.into_iter().collect::<std::string::String>()
    };
    for at in [9, 40, text.len() - 7, text.len() - 1] {
        assert_eq!(decode(&swap(&text, at)), Err(AddressError::Encoding), "a typo at {at}");
    }
    // Two neighbouring characters swapped.
    let mut transposed: std::vec::Vec<char> = text.chars().collect();
    transposed.swap(20, 21);
    assert_ne!(transposed[20], transposed[21]);
    assert_eq!(decode(&transposed.into_iter().collect::<std::string::String>()), Err(AddressError::Encoding));
    // Mixed case, a character outside the alphabet, cut short, padded, no separator.
    let letter = text.char_indices().skip(10).find(|(_, c)| c.is_ascii_lowercase()).unwrap().0;
    let mut mixed = text.clone();
    mixed.replace_range(letter..letter + 1, &text[letter..letter + 1].to_ascii_uppercase());
    assert_eq!(decode(&mixed), Err(AddressError::Encoding));
    assert_eq!(decode(&text.replacen('q', "b", 1)), Err(AddressError::Encoding));
    assert_eq!(decode(&text[..text.len() - 1]), Err(AddressError::Encoding));
    assert_eq!(decode(&std::format!("{text}q")), Err(AddressError::Encoding));
    assert_eq!(decode(&text.replace('1', "")), Err(AddressError::Encoding));
    assert_eq!(decode(""), Err(AddressError::Encoding));

    // Another network's address, and a prefix no network's finalizer addresses use.
    assert_eq!(
        decode(&address.encode(NetworkType::Main)),
        Err(AddressError::WrongNetwork { expected: NetworkType::Test, found: NetworkType::Main })
    );
    assert_eq!(
        FinalizerAddress::decode(&text, NetworkType::Regtest, &CHAIN),
        Err(AddressError::WrongNetwork { expected: NetworkType::Regtest, found: NetworkType::Test })
    );
    assert_eq!(decode(&text_of("utest", &payload_of(&address))), Err(AddressError::UnknownPrefix("utest".into())));
    assert_eq!(decode(&text_of("zfinv", &payload_of(&address))), Err(AddressError::UnknownPrefix("zfinv".into())));

    // Another version, and payloads of another length.
    let mut v3 = payload_of(&address);
    v3[0] = 3;
    assert_eq!(decode(&text_of("zfintest", &v3)), Err(AddressError::Version(3)));
    assert_eq!(decode(&text_of("zfintest", &address.to_bytes())), Err(AddressError::Version(address.cold_key_hash[0])));
    let mut long = payload_of(&address);
    long.push(0);
    assert_eq!(decode(&text_of("zfintest", &long)), Err(AddressError::Length(50)));
    let short = &payload_of(&address)[..48];
    assert_eq!(decode(&text_of("zfintest", short)), Err(AddressError::Length(48)));
    assert_eq!(decode(&text_of("zfintest", &[])), Err(AddressError::Length(0)));

    // Well-formed text whose stamp fails: a corrupted `r` (re-encoded, so the checksum is good),
    // and the right address on another chain.
    let mut corrupted = address;
    corrupted.intent_secret[0] ^= 1;
    assert_eq!(decode(&corrupted.encode(NetworkType::Test)), Err(AddressError::Stamp));
    assert_eq!(FinalizerAddress::decode(&text, NetworkType::Test, &[0x12; 32]), Err(AddressError::Stamp));
    assert_eq!(corrupted.checked_identity(&CHAIN), None);
}

/// One address has one text form: padding bits past the last byte must be zero.
#[test]
fn decoding_refuses_non_zero_padding() {
    let text = kat_address().encode(NetworkType::Main);
    let data = &text["zfin1".len()..text.len() - 6];
    let charset = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    // 49 bytes are 392 bits in 79 characters of 5 bits: the last character carries 2 data bits
    // and 3 of padding.
    let last = charset.find(data.chars().last().unwrap()).unwrap();
    assert_eq!(last & 0b111, 0);
    let mut fes: std::vec::Vec<bech32::Fe32> = data.chars().map(|c| bech32::Fe32::from_char(c).unwrap()).collect();
    *fes.last_mut().unwrap() = bech32::Fe32::try_from((last | 1) as u8).unwrap();
    let hrp = Hrp::parse("zfin").unwrap();
    let padded: std::string::String = fes.iter().copied().with_checksum::<Bech32mZip316>(&hrp).chars().collect();
    assert_eq!(FinalizerAddress::decode(&padded, NetworkType::Main, &CHAIN), Err(AddressError::Encoding));
    // The same characters with zero padding are the address itself.
    *fes.last_mut().unwrap() = bech32::Fe32::try_from(last as u8).unwrap();
    let canonical: std::string::String = fes.iter().copied().with_checksum::<Bech32mZip316>(&hrp).chars().collect();
    assert_eq!(canonical, text);
}

/// Each network's prefix differs from the others' and from every other kind of Zcash address or
/// key, so a finalizer address is never taken for one, nor one for it.
#[test]
fn prefixes_are_distinct_from_every_other_kind() {
    use zcash_address::constants::{mainnet, regtest, testnet};
    // The Sapling extended keys' prefixes, from `zcash_keys`, which depends on this crate.
    let mut others = std::vec![
        "secret-extended-key-main", "secret-extended-key-test", "secret-extended-key-regtest",
        "zxviews", "zxviewtestsapling", "zxviewregtestsapling",
    ];
    macro_rules! hrps {
        ($($net:ident),*) => {$(
            others.extend([
                $net::HRP_SAPLING_PAYMENT_ADDRESS, $net::HRP_TEX_ADDRESS, $net::HRP_UNIFIED_ADDRESS,
                $net::HRP_UNIFIED_FVK, $net::HRP_UNIFIED_IVK,
            ]);
        )*};
    }
    hrps!(mainnet, testnet, regtest);
    let ours = NETWORKS.map(finalizer_address_prefix);
    assert_eq!(ours, ["zfin", "zfintest", "zfinregtest"]);
    for (i, prefix) in ours.iter().enumerate() {
        assert!(!others.contains(prefix), "{prefix}");
        assert!(!ours[i + 1..].contains(prefix), "{prefix}");
        // Another kind's text never decodes as a finalizer address, even with our payload.
        for other in &others {
            if Hrp::parse(other).is_ok() {
                let text = text_of(other, &payload_of(&kat_address()));
                assert!(FinalizerAddress::decode(&text, NETWORKS[i], &CHAIN).is_err(), "{other}");
            }
        }
    }
    // The checksum is plain bech32m's: a generic bech32m decoder takes the text.
    let mainnet_text = kat_address().encode(NetworkType::Main);
    assert!(bech32::primitives::decode::CheckedHrpstring::new::<Bech32m>(&mainnet_text).is_ok());
}
