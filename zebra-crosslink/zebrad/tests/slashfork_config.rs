use rand::{seq::SliceRandom, Rng, RngCore, SeedableRng};
use rand_chacha::ChaCha20Rng;
use zcash_primitives::bft::{BftHeight64, BlockHeight64, FinalizerAddress};
use zcash_primitives::transaction::STAKING_PERIOD;
use zebra_chain::parameters::SlashForkConfig;
use zebrad::config::ZebradConfig;
use zebrad::crosslink::test_format::test_finalizer_key;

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
    BareHexKey,
    WrongLength,
    ReplacedCharacter,
    OtherKeysSignature,
}

const FAULTS: [Fault; 8] = [
    Fault::MisalignedHeight,
    Fault::ZeroHeight,
    Fault::NoFinalizers,
    Fault::DuplicateFinalizer,
    Fault::BareHexKey,
    Fault::WrongLength,
    Fault::ReplacedCharacter,
    Fault::OtherKeysSignature,
];

const ADDRESS_CHARACTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Puts `fault` in `rule` and returns what the config's error must say.
fn break_rule(rule: &mut Rule, fault: Fault, pool: &[FinalizerAddress], rng: &mut ChaCha20Rng) -> &'static str {
    let period = u64::from(STAKING_PERIOD);
    let at = rng.gen_range(0..rule.finalizers.len());
    match fault {
        Fault::MisalignedHeight => {
            rule.pow_height += rng.gen_range(1..period);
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
            rule.finalizers.insert(rng.gen_range(0..=rule.finalizers.len()), copy);
            "duplicate finalizer"
        }
        Fault::BareHexKey => {
            rule.finalizers[at] = pool.choose(rng).unwrap().pub_key.to_string();
            "134-character zfinv1 finalizer address"
        }
        Fault::WrongLength => {
            let entry = &mut rule.finalizers[at];
            if rng.gen_bool(0.5) {
                entry.truncate(rng.gen_range(0..entry.len()));
            } else {
                for _ in 0..rng.gen_range(1..100) {
                    entry.push(char::from(*ADDRESS_CHARACTERS.choose(rng).unwrap()));
                }
            }
            "134-character zfinv1 finalizer address"
        }
        Fault::ReplacedCharacter => {
            let mut entry = rule.finalizers[at].clone().into_bytes();
            let i = rng.gen_range(0..entry.len());
            let old = entry[i];
            while entry[i] == old {
                entry[i] = *ADDRESS_CHARACTERS.choose(rng).unwrap();
            }
            rule.finalizers[at] = String::from_utf8(entry).unwrap();
            "invalid finalizer address"
        }
        Fault::OtherKeysSignature => {
            let two: Vec<_> = pool.choose_multiple(rng, 2).collect();
            let mut forged = *two[0];
            forged.sig = two[1].sig;
            rule.finalizers[at] = forged.encode();
            "invalid finalizer address"
        }
    }
}

/// Random slashfork schedules through the real config loader: any number of rules, listed in any
/// order, each ending any finalizers. A sound file gives exactly its rules in canonical order, with
/// only the public keys in their consensus bytes. A file with one fault in one rule is refused,
/// and the error says which kind.
#[test]
fn slashfork_configs_load_exactly_or_name_their_fault() {
    let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or_else(|| rand::thread_rng().next_u64());
    eprintln!("CROSSLINK_FUZZ_SEED={seed}");
    let mut rng = ChaCha20Rng::seed_from_u64(seed);

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("zebrad.toml");
    let period = u64::from(STAKING_PERIOD);
    let (mut loaded, mut several_rules) = (0, 0);
    let mut refused = [0; FAULTS.len()];

    for case in 0..600 {
        let pool: Vec<FinalizerAddress> = (0..rng.gen_range(2..10))
            .map(|_| FinalizerAddress::create(&test_finalizer_key(&rng.gen::<[u8; 32]>()).0))
            .collect();
        let fault = rng.gen_bool(0.7).then(|| rng.gen_range(0..FAULTS.len()));

        let (mut pow_height, mut bft_height) = (0u64, 0u64);
        let (mut rules, mut expected) = (Vec::new(), Vec::new());
        for _ in 0..rng.gen_range(usize::from(fault.is_some())..6) {
            pow_height += period * rng.gen_range(1..1_000u64);
            bft_height += rng.gen_range(0..3u64) * rng.gen_range(0..100_000u64);
            let count = rng.gen_range(1..=pool.len());
            let chosen: Vec<FinalizerAddress> = pool.choose_multiple(&mut rng, count).copied().collect();
            rules.push(Rule { pow_height, bft_height, finalizers: chosen.iter().map(|address| address.encode()).collect() });

            let mut keys: Vec<_> = chosen.iter().map(|address| address.pub_key).collect();
            keys.sort();
            expected.push((pow_height, bft_height, keys));
        }
        rules.shuffle(&mut rng);
        let message = fault.map(|fault| {
            let rule = rules.choose_mut(&mut rng).unwrap();
            break_rule(rule, FAULTS[fault], &pool, &mut rng)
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
