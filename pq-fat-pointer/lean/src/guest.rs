//! Compiling the guest to a fixed point on its own size, and what every prover and verifier derives from it once.

use super::placeholders::placeholder_map;
use fiat_shamir_prover::merkle::hash_to_scalars;
use isa::{CompiledProgram, Program};
use primitives::field::F192;
use std::sync::OnceLock;
use zkdsl_compiler::{compile, parse_with_replacements};

/// The aggregation bytecode, compiled to a fixed point on its own size: the one fixed program every node proves, and
/// whose stacked bytecode every node's bytecode claims are about.
///
/// The recursion placeholders are a function of the inner bytecode's log size,
/// and here the inner bytecode is this one, so the size has to agree with
/// itself. The guess converges in one or two rounds because the map's only
/// size-dependent part is a handful of unrolled sumcheck rounds.
pub fn unified_guest() -> &'static Program {
    static GUEST: OnceLock<Program> = OnceLock::new();
    GUEST.get_or_init(|| {
        let _ = BENCH_MODE.get_or_init(|| Mode::Standard);
        // A guess at the guest's own size: right, it compiles once; wrong, one more round.
        let mut guess = 18;
        for _ in 0..8 {
            let guest = compile_guest(guess);
            let actual = guest.prog.len().trailing_zeros() as usize;
            if actual == guess {
                return Program::from(guest);
            }
            guess = actual;
        }
        panic!("the aggregation bytecode's self-referential compile did not converge");
    })
}

/// The guest's Fiat-Shamir IV as the two words a statement carries it in.
pub(super) fn fiat_shamir_iv_scalars() -> [F192; 2] {
    hash_to_scalars(&unified_guest().bytecode().fiat_shamir_iv())
}

pub(super) fn compile_guest(kbc: usize) -> CompiledProgram {
    let mut replacements = placeholder_map(kbc);
    replacements.insert(
        "PACKED_IV_PLACEHOLDER".into(),
        "[1779033703, 3144134277, 1013904242, 2773480762]".into(),
    );
    replacements.insert(
        "PACKED_PERM_PLACEHOLDER".into(),
        "[2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]".into(),
    );
    for (slot, tag) in [
        ("LEAF_KEY_PLACEHOLDER", "leaf"),
        ("NODE_KEY_PLACEHOLDER", "node"),
    ] {
        let context = format!("crosslink_zkp_epoch 2026-12-18 roster {tag} v1");
        replacements.insert(
            slot.into(),
            format!("{:?}", crate::tree::context_key(&context)),
        );
    }
    replacements.insert("GROUP_PLACEHOLDER".into(), crate::GROUP.to_string());
    replacements.insert("GROUPS_PLACEHOLDER".into(), crate::GROUPS.to_string());
    let mode = *BENCH_MODE.get_or_init(|| Mode::Standard);

    let source = if mode == Mode::Keccak {
        [
            include_str!("../guest/recursion.py"),
            &keccak_source(),
            include_str!("../guest/keccak_tree.py"),
        ]
        .join("\n")
    } else {
        [
            include_str!("../guest/recursion.py"),
            &compress_source(mode),
            &calls_source(mode),
            &blincs_source(mode),
            &seat_source(mode),
            &tree_source(mode),
        ]
        .join("\n")
    };
    // `DBG_PLACEHOLDERS=path`: dump the baked guest constants, to read alongside
    // a `DBG_PROF_DUMP` profile (the guest's shape is entirely in these).
    if let Ok(path) = std::env::var("DBG_PLACEHOLDERS") {
        let dump: String = replacements
            .iter()
            .map(|(k, v)| format!("{k} = {v}\n"))
            .collect();
        std::fs::write(&path, dump).expect("write DBG_PLACEHOLDERS");
    }
    let guest = compile(
        &parse_with_replacements(&source, &replacements)
            .expect("the repository aggregation guest must parse"),
    );
    // `DBG_DISASM=path`: dump the guest's disassembly, to read alongside a
    // `DBG_PROF_DUMP` per-pc profile. Function boundaries lead the dump, so the
    // pc a failed guest check reports can be resolved to a source function
    // without re-deriving the layout by hand.
    if let Ok(path) = std::env::var("DBG_DISASM") {
        let mut ranges: Vec<_> = guest.fn_ranges.iter().collect();
        ranges.sort_by_key(|(_, entry, _)| *entry);
        let mut dump = String::new();
        for (name, entry, len) in ranges {
            dump += &format!("# fn {entry:>7}..{:<7} {name}\n", entry + len);
        }
        dump += &zkdsl_compiler::disassemble(&guest.prog);
        std::fs::write(&path, dump).expect("write DBG_DISASM");
    }
    guest
}

// One program per process, fixed before the first proof or verification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Standard,
    Keccak,
    Native,
    Packed,
    Batch,
}
pub(crate) static BENCH_MODE: OnceLock<Mode> = OnceLock::new();

pub(crate) fn keccak_source() -> String {
    include_str!("../guest/keccak_blincs.py")
        .replace("# CELL_TABLES", include_str!("../guest/cell_tables.py"))
        .replace("# CELL_RANKS", include_str!("../guest/cell_ranks.py"))
}

fn blincs_source(mode: Mode) -> String {
    if mode == Mode::Batch {
        [
            include_str!("../guest/cell_tables.py"),
            include_str!("../guest/cell_ranks.py"),
            include_str!("../guest/batch_blincs.py"),
        ]
        .join("\n")
    } else {
        [
            include_str!("../guest/wots.py"),
            include_str!("../guest/blincs.py"),
        ]
        .join("\n")
    }
}

fn calls_source(mode: Mode) -> String {
    let source = match mode {
        Mode::Packed => include_str!("../guest/packed.py"),
        Mode::Batch => include_str!("../guest/batch.py"),
        _ => return include_str!("../guest/calls.py").into(),
    };
    source
        .replace("# PACKED_GATES", include_str!("../guest/packed_gates.py"))
        .replace("# PACKED_SLICES", include_str!("../guest/packed_slices.py"))
}

fn compress_source(mode: Mode) -> String {
    let original = include_str!("../guest/compress.py");
    if !matches!(mode, Mode::Packed | Mode::Batch) {
        return original.into();
    }
    let (_, rounds) = original.split_once("@inline\ndef b3_g(").unwrap();
    format!(
        "{}\n@inline\ndef b3_g({rounds}",
        include_str!("../guest/roster.py")
    )
}

fn seat_source(mode: Mode) -> String {
    let seat = include_str!("../guest/seat.py");
    if !matches!(mode, Mode::Packed | Mode::Batch) {
        return seat.into();
    }
    let (_, body) = seat.split_once("@inline\ndef pack_words").unwrap();
    // Keep a single implementation of stake, padding and vote rules.
    // Fail at compile time of the guest if an edit changes an adapter site.
    let mut source = format!("@inline\ndef pack_words{body}");
    for (count, from, to) in [
        (6, "weight(", "roster_weight(lut, "),
        (3, "certify(", "certify(lut, "),
        (2, "b3(0,", "b3(lut,"),
        (1, "def merge(child,", "def merge(lut, child,"),
        (1, "def seat(child,", "def seat(lut, child,"),
        (1, "check_word(words[j])", "encode(lut, words[j], 1)"),
        (1, "2 * GROUPS * GROUP", "36 * GROUPS * GROUP"),
        (1, "assert n == GEN ** GROUPS", "assert n == 1"),
        (1, "bind_groups(tabs, child)", "packed_verify(tabs * GEN)"),
    ] {
        assert_eq!(
            source.matches(from).count(),
            count,
            "unexpected guest adapter sites for {from}"
        );
        source = source.replace(from, to);
    }
    if mode == Mode::Batch {
        let (head, tail) = source.split_once("def seat(").unwrap();
        let (_, merge) = tail.split_once("def merge(").unwrap();
        return format!("{head}def merge({merge}");
    }
    source
}

fn tree_source(mode: Mode) -> String {
    let tree = include_str!("../guest/tree.py");
    if mode == Mode::Standard {
        return tree.to_owned();
    }
    let (header, tail) = tree.split_once("    # BEGIN NODE BODY").unwrap();
    let (_, recursive) = tail.split_once("    # END NODE BODY").unwrap();
    let (nodes, kind, entry) = match mode {
        Mode::Native => (include_str!("../guest/native.py"), 4, "native_node"),
        Mode::Batch => (include_str!("../guest/batch_tree.py"), 2, "batch_node"),
        Mode::Packed => (include_str!("../guest/packed_tree.py"), 2, "packed_node"),
        _ => unreachable!(),
    };
    let nodes = if matches!(mode, Mode::Packed | Mode::Batch) {
        format!("{}\n{nodes}", include_str!("../guest/packed_branch.py"))
    } else {
        nodes.to_owned()
    };
    let header = if matches!(mode, Mode::Packed | Mode::Batch) {
        header.replace("GROUPS", "8")
    } else {
        header.to_owned()
    };
    format!(
        "{nodes}\n{header}    assert kind == {kind}
    sub[0] = {kind}
    a, b = {entry}(child, n, end, ident[0], ident[1])
    own[0] = a
    own[1] = b
{recursive}"
    )
}
