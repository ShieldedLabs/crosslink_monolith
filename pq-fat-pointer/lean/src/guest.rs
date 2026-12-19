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
            include_str!("../guest/keccak_blincs.py"),
            include_str!("../guest/keccak_tree.py"),
        ]
        .join("\n")
    } else {
        [
            include_str!("../guest/recursion.py"),
            include_str!("../guest/compress.py"),
            include_str!("../guest/calls.py"),
            include_str!("../guest/wots.py"),
            include_str!("../guest/blincs.py"),
            include_str!("../guest/seat.py"),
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
}
pub(crate) static BENCH_MODE: OnceLock<Mode> = OnceLock::new();

fn tree_source(mode: Mode) -> String {
    let tree = include_str!("../guest/tree.py");
    if mode != Mode::Native {
        return tree.to_owned();
    }
    let (header, tail) = tree
        .split_once("    # BEGIN NODE BODY")
        .expect("missing node start");
    let (_, recursive) = tail.split_once("    # END NODE BODY").unwrap();
    format!(
        "{}\n{header}    assert kind == 4
    sub[0] = 4
    a, b = native_node(child, n, end, ident[0], ident[1])
    own[0] = a
    own[1] = b
{recursive}",
        include_str!("../guest/native.py")
    )
}
