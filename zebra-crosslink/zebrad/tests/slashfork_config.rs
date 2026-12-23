use rand::{seq::{IndexedMutRandom, IndexedRandom, SliceRandom}, Rng, RngExt, SeedableRng};
use rand_chacha::ChaCha20Rng;
use zcash_primitives::bft::{BftHeight64, BlockHeight64, FinalizerAddress, PubKeyID};
use zcash_primitives::transaction::STAKING_PERIOD;
use zcash_protocol::consensus::NetworkType;
use zebra_chain::parameters::SlashForkConfig;
use zebrad::config::ZebradConfig;

/// One rule as the config file writes it.
struct Rule {
    pow_height: u64,
    bft_height: u64,
    finalizers: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    MisalignedHeight,
    ZeroHeight,
    NoFinalizers,
    DuplicateFinalizer,
    FinalizerAddress,
    WrongLength,
    NotHex,
}

const FAULTS: [Fault; 7] = [
    Fault::MisalignedHeight,
    Fault::ZeroHeight,
    Fault::NoFinalizers,
    Fault::DuplicateFinalizer,
    Fault::FinalizerAddress,
    Fault::WrongLength,
    Fault::NotHex,
];

/// An identity as an operator copies it from an RPC: its bytes reversed, in hex of either case.
fn text(identity: &PubKeyID, rng: &mut ChaCha20Rng) -> String {
    let reversed: Vec<u8> = identity.0.iter().rev().copied().collect();
    if rng.random_bool(0.8) { hex::encode(reversed) } else { hex::encode_upper(reversed) }
}

/// Puts `fault` in `rule` and returns what the config's error must say.
fn break_rule(rule: &mut Rule, fault: Fault, rng: &mut ChaCha20Rng) -> &'static str {
    let period = u64::from(STAKING_PERIOD);
    let at = rng.random_range(0..rule.finalizers.len());
    match fault {
        Fault::MisalignedHeight => {
            rule.pow_height += rng.random_range(1..period);
            "must be a multiple of the staking period"
        }
        Fault::ZeroHeight => {
            rule.pow_height = 0;
            "must be greater than zero"
        }
        Fault::NoFinalizers => {
            rule.finalizers.clear();
            "must list at least one finalizer"
        }
        Fault::DuplicateFinalizer => {
            let copy = rule.finalizers[at].clone();
            rule.finalizers.insert(rng.random_range(0..=rule.finalizers.len()), copy);
            "duplicate finalizer"
        }
        Fault::FinalizerAddress => {
            // An address names an identity only on a chain, which a rule does not know.
            let address = FinalizerAddress { cold_key_hash: rng.random(), intent_secret: rng.random() };
            let network = *[NetworkType::Main, NetworkType::Test, NetworkType::Regtest].choose(rng).unwrap();
            rule.finalizers[at] = address.encode(network);
            "64 hex characters"
        }
        Fault::WrongLength => {
            let entry = &mut rule.finalizers[at];
            if rng.random_bool(0.5) {
                entry.truncate(rng.random_range(0..entry.len()));
            } else {
                for _ in 0..rng.random_range(1..100) {
                    entry.push(char::from(*b"0123456789abcdef".choose(rng).unwrap()));
                }
            }
            "64 hex characters"
        }
        Fault::NotHex => {
            let mut entry = rule.finalizers[at].clone().into_bytes();
            let i = rng.random_range(0..entry.len());
            entry[i] = *b"ghijklmnopqrstuvwxyzGHIJKLMNOPQRSTUVWXYZ-_+=".choose(rng).unwrap();
            rule.finalizers[at] = String::from_utf8(entry).unwrap();
            "Invalid character"
        }
    }
}

/// Random slashfork schedules through the real config loader: any number of rules, listed in any
/// order, each ending any finalizers. A sound file gives exactly its rules in canonical order, with
/// the identities in their consensus bytes. A file with one fault in one rule is refused,
/// and the error says which kind.
#[test]
fn slashfork_configs_load_exactly_or_name_their_fault() {
    let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or_else(|| rand::rng().next_u64());
    eprintln!("CROSSLINK_FUZZ_SEED={seed}");
    let mut rng = ChaCha20Rng::seed_from_u64(seed);

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("zebrad.toml");
    let period = u64::from(STAKING_PERIOD);
    let (mut loaded, mut several_rules) = (0, 0);
    let mut refused = [0; FAULTS.len()];

    for case in 0..600 {
        let pool: Vec<PubKeyID> = (0..rng.random_range(1..10)).map(|_| PubKeyID(rng.random())).collect();
        let fault = rng.random_bool(0.7).then(|| rng.random_range(0..FAULTS.len()));

        let (mut pow_height, mut bft_height) = (0u64, 0u64);
        let (mut rules, mut expected) = (Vec::new(), Vec::new());
        for _ in 0..rng.random_range(usize::from(fault.is_some())..6) {
            pow_height += period * rng.random_range(1..1_000u64);
            bft_height += rng.random_range(0..3u64) * rng.random_range(0..100_000u64);
            let count = rng.random_range(1..=pool.len());
            let mut keys: Vec<PubKeyID> = pool.sample(&mut rng, count).copied().collect();
            rules.push(Rule { pow_height, bft_height, finalizers: keys.iter().map(|key| text(key, &mut rng)).collect() });

            keys.sort();
            expected.push((pow_height, bft_height, keys));
        }
        rules.shuffle(&mut rng);
        let message = fault.map(|fault| {
            let rule = rules.choose_mut(&mut rng).unwrap();
            break_rule(rule, FAULTS[fault], &mut rng)
        });

        let file: String = rules
            .iter()
            .map(|rule| {
                format!(
                    "[[state.slashforks]]\npow_activation_height = {}\nbft_certificate_height = {}\nterminated_finalizers = {:?}\n",
                    rule.pow_height, rule.bft_height, rule.finalizers,
                )
            })
            .collect();
        std::fs::write(&path, &file).unwrap();
        let what = format!("seed {seed}, case {case}, fault {:?}:\n{file}", fault.map(|fault| FAULTS[fault]));

        match (ZebradConfig::load(Some(path.clone())), message) {
            (Ok(config), None) => {
                assert_eq!(config.state.slashfork_schedule.rules(), &config.state.slashforks[..], "{what}");
                assert_eq!(config.state.slashforks.len(), expected.len(), "{what}");
                for (rule, (pow_height, bft_height, keys)) in config.state.slashforks.iter().zip(&expected) {
                    assert_eq!(rule.pow_activation_height, BlockHeight64(*pow_height), "{what}");
                    assert_eq!(rule.bft_certificate_height, BftHeight64(*bft_height), "{what}");
                    assert_eq!(&rule.terminated_finalizers, keys, "{what}");

                    let mut layout = pow_height.to_le_bytes().to_vec();
                    layout.extend_from_slice(&bft_height.to_le_bytes());
                    layout.extend_from_slice(&(keys.len() as u32).to_le_bytes());
                    keys.iter().for_each(|key| layout.extend_from_slice(&key.0));
                    let mut bytes = Vec::new();
                    rule.zcash_serialize(&mut bytes).unwrap();
                    assert_eq!(bytes, layout, "{what}");
                    assert_eq!(&SlashForkConfig::zcash_deserialize(&bytes[..]).unwrap(), rule, "{what}");
                }
                loaded += 1;
                several_rules += usize::from(expected.len() > 1);
            }
            (Err(error), Some(message)) => {
                let mut rendered = format!("{error}\n{error:?}");
                let mut source = std::error::Error::source(&error);
                while let Some(inner) = source {
                    rendered.push_str(&format!("\n{inner}"));
                    source = inner.source();
                }
                assert!(rendered.contains(message), "expected {message:?}, got {rendered}\n{what}");
                refused[fault.unwrap()] += 1;
            }
            (Ok(_), Some(message)) => panic!("loaded, expected {message:?}\n{what}"),
            (Err(error), None) => panic!("refused a sound file: {error}\n{what}"),
        }
    }

    eprintln!("{loaded} loaded, {several_rules} with several rules; refused {:?}", FAULTS.iter().zip(refused).collect::<Vec<_>>());
    assert!(loaded >= 100 && several_rules >= 50, "seed {seed}");
    assert!(refused.iter().all(|&count| count >= 15), "seed {seed}");
}
