//! Compiling the guest to a fixed point on its own size, and what every prover and verifier derives from it once.

use super::placeholders::placeholder_map;
use super::roster_key;
use fiat_shamir_prover::merkle::hash_to_scalars;
use isa::Program;
use primitives::field::F192;
use std::sync::OnceLock;
use zkdsl_compiler::{compile, parse_with_replacements};

/// The one fixed program every node proves, and whose stacked bytecode every node's bytecode claims are about.
pub(crate) fn unified_guest() -> &'static Program {
    static GUEST: OnceLock<Program> = OnceLock::new();
    GUEST.get_or_init(|| compile_guest(&source()))
}

/// The guest's Fiat-Shamir IV as the two words a statement carries it in.
pub(crate) fn fiat_shamir_iv_scalars() -> [F192; 2] {
    hash_to_scalars(&unified_guest().bytecode().fiat_shamir_iv())
}

pub(crate) fn source() -> String {
    [
        // Constants come before every function.
        include_str!("../guest/circuit_layout.py"),
        include_str!("../guest/recursion.py"),
        include_str!("../guest/roster.py"),
        include_str!("../guest/compressions.py"),
        include_str!("../guest/gates.py"),
        include_str!("../guest/cell_tables.py"),
        include_str!("../guest/cell_ranks.py"),
        include_str!("../guest/blincs.py"),
        include_str!("../guest/circuit.py"),
        include_str!("../guest/quorum.py"),
        include_str!("../guest/chain.py"),
        include_str!("../guest/main.py"),
    ]
    .join("\n")
}

/// The recursion placeholders are a function of the inner bytecode's log size,
/// and here the inner bytecode is this one, so the size has to agree with
/// itself. The guess converges in one or two rounds because the map's only
/// size-dependent part is a handful of unrolled sumcheck rounds.
pub(crate) fn compile_guest(source: &str) -> Program {
    let mut guess = 18;
    for _ in 0..8 {
        let mut map = placeholder_map(guess);
        for (slot, words) in [
            (
                "PACKED_IV_PLACEHOLDER",
                &[1779033703u32, 3144134277, 1013904242, 2773480762][..],
            ),
            (
                "PACKED_PERM_PLACEHOLDER",
                &[2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8],
            ),
            ("LEAF_KEY_PLACEHOLDER", &roster_key("leaf")),
            ("NODE_KEY_PLACEHOLDER", &roster_key("node")),
        ] {
            map.insert(slot.into(), format!("{words:?}"));
        }
        let parsed = parse_with_replacements(source, &map).expect("the guest must parse");
        let guest = compile(&parsed);
        let actual = guest.prog.len().trailing_zeros() as usize;
        if actual == guess {
            return Program::from(guest);
        }
        guess = actual;
    }
    panic!("the guest's self-referential compile did not converge");
}
