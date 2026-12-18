//! Offline scan of a node's stored BFT history against the FeaturenetUpgrade2 rules (#305).
//!
//! Replays every stored decision the way `restore` does, with the roster, quorum rule and
//! namespace of its own height, and checks what `restore` takes on trust:
//! - each decision's certificate (`certificate_is_valid`);
//! - from the first strict-quorum height, the previous-block pointer as a certificate for the
//!   parent, as `validate` does;
//! - the #238 rule: carried slashforks match the schedule, and `do_not_include_until_bc_height`
//!   equals the parent's unless the block carries a slashfork;
//! - every PoW block from FeaturenetUpgrade2's activation, whose pointer admission checks.
//!
//! Point it at a copy of a state cache directory (the directory holding `state/`), never at a
//! running node's:
//!
//! ```text
//! CROSSLINK_SCAN_CACHE_DIR=/path/to/copy cargo test -p zebrad --test bft_history_scan -- --ignored --nocapture
//! ```

use std::collections::HashMap;

use zebra_chain::{
    block::{FatPointerToTFC, Hash, Height},
    parameters::NetworkUpgrade,
};
use zebra_state::new_network::bft::{certificate_is_valid, namespace_for_bft_height, roster_for_bft_height, VotingRoster};
use zcash_primitives::bft::{BftHeight, BftHeight64, BlockHeight64, VoteNamespace};
use zebrad::config::ZebradConfig;

/// Why `certificate_is_valid` refused a pointer, by the same steps it takes.
fn certificate_defect(fat_pointer: &FatPointerToTFC, bft_height: u64, voting: &VotingRoster) -> String {
    let vote = fat_pointer.get_vote_template();
    if vote.height != BftHeight64(bft_height) {
        return format!("template height {} is not {bft_height}", vote.height);
    }
    if !vote.typ {
        return "template is a prevote".to_owned();
    }
    let total_stake: u64 = voting.roster.iter().map(|member| member.stake).sum();
    if total_stake == 0 {
        return format!("empty roster, but {} signatures at round {}", fat_pointer.signatures.len(), vote.round);
    }
    let mut signed_stake: u64 = 0;
    let mut next = 0;
    for (i, signature) in fat_pointer.signatures.iter().enumerate() {
        match voting.roster[next..].iter().position(|member| member.pub_key == signature.pub_key) {
            Some(offset) => {
                signed_stake = signed_stake.saturating_add(voting.roster[next + offset].stake);
                next += offset + 1;
            }
            None => {
                let anywhere = voting.roster.iter().any(|member| member.pub_key == signature.pub_key);
                return format!(
                    "signature {i} of {} is {} (roster of {})",
                    fat_pointer.signatures.len(),
                    if anywhere { "out of roster order or repeated" } else { "from a key outside the active roster" },
                    voting.roster.len(),
                );
            }
        }
    }
    // tenderlink::decision_threshold, which zebrad does not depend on.
    let f = (total_stake.max(1) - 1) / 3;
    let threshold = if f == 0 {
        total_stake
    } else if voting.strict_quorum {
        total_stake / 3 * 2 + total_stake % 3 * 2 / 3 + 1
    } else {
        2 * f + 1
    };
    if signed_stake < threshold {
        return format!("signed stake {signed_stake} of {total_stake} is below the threshold {threshold} (strict: {})", voting.strict_quorum);
    }
    if !voting.signatures_are_valid(fat_pointer) {
        return format!("a signature does not verify under the height's namespace (strict: {})", voting.strict_quorum);
    }
    "accepted on re-check".to_owned()
}

/// Up to this many failures of each kind are printed in full; all are counted.
const PRINT_LIMIT: usize = 20;

#[derive(Default)]
struct Failures(Vec<String>);

impl Failures {
    fn push(&mut self, kind: &str, line: String) {
        if self.0.iter().filter(|l| l.starts_with(kind)).count() < PRINT_LIMIT {
            println!("FAIL {kind}: {line}");
        }
        self.0.push(format!("{kind}: {line}"));
    }
    fn count(&self, kind: &str) -> usize {
        self.0.iter().filter(|l| l.starts_with(kind)).count()
    }
}

#[test]
#[ignore = "needs CROSSLINK_SCAN_CACHE_DIR, a copy of a featurenet state cache"]
fn scan_bft_history_against_featurenet_upgrade_2_rules() {
    let cache_dir = std::env::var("CROSSLINK_SCAN_CACHE_DIR").expect("set CROSSLINK_SCAN_CACHE_DIR");
    // The schedule the state service, BFT and export-chain all run with (#420): the shipped
    // slashforks merged with the configured ones, here none.
    let mut config = ZebradConfig::crosslink_default();
    config.resolve_slashforks();
    let network = config.network.network.clone();
    let mut state_config = config.state.clone();
    state_config.cache_dir = cache_dir.into();
    let schedule = std::sync::Arc::clone(&state_config.slashfork_schedule);
    let rules = schedule.rules();
    println!("network: {network}, slashfork rules: {rules:?}");

    let (_read, db, _sender) = zebra_state::init_read_only(state_config, &network).expect("open the state read-only");
    let (pow_tip_height, pow_tip_hash) = db.tip().expect("the state has a tip");
    let fu2 = NetworkUpgrade::FeaturenetUpgrade2.activation_height(&network);
    println!("PoW tip: {} {pow_tip_hash}; FeaturenetUpgrade2 activates at {fu2:?}", pow_tip_height.0);
    if let Some(dropped) = db.crosslink_bft_dropped() {
        println!("NOTE: this database records BFT as dropped at {dropped:?}");
    }

    let mut failures = Failures::default();
    let serialize = |rule: &zebra_chain::parameters::SlashForkConfig| {
        let mut bytes = Vec::new();
        rule.zcash_serialize(&mut bytes).expect("serializing to a Vec is infallible");
        bytes
    };

    // Replay state, as in `restore`.
    let mut unsorted_roster: Vec<zcash_primitives::transaction::RosterMember> = Vec::new();
    let mut prev_finalized_bc_height: Option<Height> = None;
    let mut voting_rosters: Vec<VotingRoster> = Vec::new();
    let mut hash_to_height: HashMap<_, u64> = HashMap::new();
    let mut fat_pointer_to_tip = FatPointerToTFC::null();
    let mut parent_do_not_include = BlockHeight64(0);
    let mut parent_version: u32 = 0;
    let mut first_strict: Option<u64> = None;
    let mut placeholders = 0u64;
    let mut stopped_at_missing_snapshot: Option<(u64, Hash)> = None;
    let mut height: u64 = 0;

    // Stops the replay early, for a quick look at one stretch; the PoW check then sees only it.
    let max_bft: Option<u64> = std::env::var("CROSSLINK_SCAN_MAX_BFT").ok().map(|s| s.parse().expect("a BFT height"));
    while let Some(decision) =
        u32::try_from(height).ok().filter(|_| max_bft.map_or(true, |max| height <= max)).and_then(|h| db.bft_decision(BftHeight(h)))
    {
        let block = &decision.block;
        let fat_pointer = &decision.fat_pointer;
        if block.previous_block_fat_ptr.points_at_block_hash() != fat_pointer_to_tip.points_at_block_hash() {
            println!("stored chain breaks linkage at BFT height {height}; restore stops here too");
            break;
        }
        let block_hash = block.blake3_hash();
        if fat_pointer.points_at_block_hash() != block_hash {
            failures.push("pointer-hash", format!("BFT {height}: the stored certificate names another block"));
        }

        let (_roster, voting) = roster_for_bft_height(&network, rules, &unsorted_roster, BftHeight64(height), prev_finalized_bc_height);
        if voting.strict_quorum && first_strict.is_none() {
            first_strict = Some(height);
        }

        if !certificate_is_valid(fat_pointer, BftHeight64(height), &voting) {
            failures.push("certificate", format!("BFT {height}: {}", certificate_defect(fat_pointer, height, &voting)));
            let first_strict_failures = voting.strict_quorum && first_strict.is_some_and(|first| height < first + 3);
            if failures.count("certificate") <= 3 || first_strict_failures || height % 10_000 == 0 {
                // Which namespace the signers did use, among the plausible ones.
                let candidates = [
                    ("nil", VoteNamespace::NIL),
                    ("no slashforks, this quorum", namespace_for_bft_height(&[], BftHeight64(height), voting.strict_quorum)),
                    ("schedule, other quorum", namespace_for_bft_height(rules, BftHeight64(height), !voting.strict_quorum)),
                    ("no slashforks, other quorum", namespace_for_bft_height(&[], BftHeight64(height), !voting.strict_quorum)),
                ];
                for (name, namespace) in candidates {
                    println!("  BFT {height} signatures verify under {name}: {}", fat_pointer.validate_signatures_with(&namespace, |identity| {
                        voting.roster.iter().find(|member| member.pub_key == identity).map(|member| member.hot_key.clone())
                    }));
                }
            }
        }

        // `validate`: from the first strict-quorum height, the previous-block pointer is a
        // certificate for the parent.
        if let Some(parent_height) = height.checked_sub(1) {
            if voting.strict_quorum {
                let parent_voting = &voting_rosters[parent_height as usize];
                if !certificate_is_valid(&block.previous_block_fat_ptr, BftHeight64(parent_height), parent_voting) {
                    failures.push(
                        "previous-pointer",
                        format!("BFT {height}: {}", certificate_defect(&block.previous_block_fat_ptr, parent_height, parent_voting)),
                    );
                }
            }
        }

        if block.version < parent_version {
            failures.push("version", format!("BFT {height}: version {} below parent's {parent_version}", block.version));
        }

        // #238, as `validate` applies it now: the carried slashforks are exactly the ones
        // scheduled at this height, and `do_not_include_until_bc_height` follows them.
        let scheduled: Vec<_> = rules.iter().filter(|rule| rule.bft_certificate_height == BftHeight64(height)).collect();
        let carried_match = block.slashforks.len() == scheduled.len()
            && block.slashforks.iter().zip(&scheduled).all(|(carried, scheduled)| serialize(carried) == serialize(scheduled));
        if !carried_match {
            failures.push(
                "slashforks",
                format!("BFT {height}: carries {} slashfork(s), {} scheduled here", block.slashforks.len(), scheduled.len()),
            );
        }
        let dnic = block.do_not_include_until_bc_height;
        // The issue's form of the rule: equal to the parent's unless the block carries one.
        match block.slashforks.iter().map(|rule| rule.pow_activation_height).max() {
            None if dnic != parent_do_not_include => failures.push(
                "do-not-include",
                format!("BFT {height}: {dnic} differs from the parent's {parent_do_not_include} with no slashfork carried"),
            ),
            Some(greatest) if dnic != greatest || greatest < parent_do_not_include => failures.push(
                "do-not-include",
                format!("BFT {height}: {dnic} with carried activation {greatest}, parent's {parent_do_not_include}"),
            ),
            _ => {}
        }

        // The next height's roster, from this block's snapshot.
        if block.headers.is_empty() {
            placeholders += 1;
        } else {
            let snapshot = Hash(block.snapshot_block_hash().0);
            match db.height(snapshot) {
                Some(snapshot_height) => prev_finalized_bc_height = Some(snapshot_height),
                None => {
                    stopped_at_missing_snapshot = Some((height, snapshot));
                    voting_rosters.push(voting);
                    hash_to_height.insert(block_hash, height);
                    height += 1;
                    break;
                }
            }
            let stakes = db.aggregated_stakes(&snapshot).unwrap_or_default();
            if !stakes.is_empty() {
                unsorted_roster = stakes
                    .into_iter()
                    .map(|s| zcash_primitives::transaction::RosterMember { pub_key: s.0, voting_power: s.1, txids: Vec::new(), finalizer_address: None, hot_key: None })
                    .collect();
            }
        }

        voting_rosters.push(voting);
        hash_to_height.insert(block_hash, height);
        parent_do_not_include = dnic;
        parent_version = block.version;
        fat_pointer_to_tip = fat_pointer.clone();
        height += 1;
    }
    let decided = height;
    println!(
        "BFT decisions scanned: {decided} (0..={}), placeholders without headers: {placeholders}, first strict-quorum height: {first_strict:?}",
        decided.saturating_sub(1),
    );
    if let Some((h, snapshot)) = stopped_at_missing_snapshot {
        println!("NOTE: stopped after BFT {h}: its snapshot {snapshot} is not in the finalized state (rosters above it are unknown offline)");
    }

    // Admission from FeaturenetUpgrade2: every PoW block's pointer is a certificate.
    let mut pow_checked = 0u64;
    let mut pow_unresolved = 0u64;
    if let Some(fu2) = fu2 {
        let start = fu2.0.saturating_sub(1);
        for pow_height in start..=pow_tip_height.0 {
            let Some(pow_block) = db.block(Height(pow_height).into()) else {
                failures.push("pow-missing", format!("PoW {pow_height}: no block in the finalized state"));
                continue;
            };
            let pointer = &pow_block.header.fat_pointer_to_tfc;
            if *pointer == FatPointerToTFC::null() {
                failures.push("pow-null", format!("PoW {pow_height}: null pointer"));
                continue;
            }
            let Some(&bft_height) = hash_to_height.get(&pointer.points_at_block_hash()) else {
                pow_unresolved += 1;
                if pow_unresolved <= 5 {
                    println!("PoW {pow_height}: cites a TFC not in the scanned chain");
                }
                continue;
            };
            if pow_height == start || pow_height == fu2.0 {
                println!("PoW {pow_height} cites BFT {bft_height}");
            }
            if pow_height < fu2.0 {
                continue;
            }
            pow_checked += 1;
            let voting = &voting_rosters[bft_height as usize];
            if !certificate_is_valid(pointer, BftHeight64(bft_height), voting) {
                failures.push("pow-certificate", format!("PoW {pow_height} -> BFT {bft_height}: {}", certificate_defect(pointer, bft_height, voting)));
            }
        }
    }
    println!("PoW blocks from FeaturenetUpgrade2 checked: {pow_checked}, citing TFCs beyond the scan: {pow_unresolved}");

    println!("\nSUMMARY");
    for kind in ["pointer-hash", "certificate", "previous-pointer", "version", "slashforks", "do-not-include", "pow-missing", "pow-null", "pow-certificate"] {
        println!("  {kind}: {}", failures.count(kind));
    }
    assert!(failures.0.is_empty(), "{} failures; see above", failures.0.len());
}
