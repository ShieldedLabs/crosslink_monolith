use isa::Program;
use std::collections::BTreeMap;
use zkdsl_compiler::{compile, parse_with_replacements};

// Keep the quorum, WOTS and signature checks identical to the batch guest.
// Only the row stride and the source of the I/O table change.
pub fn compile_leaf(log: usize) -> Program {
    let mut replacements = BTreeMap::new();
    for (name, tag) in [
        ("LEAF_KEY_PLACEHOLDER", "leaf"),
        ("NODE_KEY_PLACEHOLDER", "node"),
    ] {
        replacements.insert(
            name.to_owned(),
            format!("{:?}", crosslink_lean::roster_key(tag)),
        );
    }
    let window = 1usize << (log + 4);
    let prelude = format!(
        "from snark_lib import *\nY_TOWER = 18446744073709551616\nINV_GEN = 9223372036854775821\nWINDOW = {window}\nSTRIDE = WINDOW // 16\nWIDTH = {}\nLOG_WIDTH = {}",
        1 << (log - 10),
        log - 10
    );
    replacements.insert("RESERVE_PLACEHOLDER".into(), (window * 2).to_string());
    let seat = include_str!("../../lean/guest/seat.py");
    let (_, seat) = seat.split_once("@inline\ndef pack_words").unwrap();
    let (seat, _) = seat.split_once("def seat(").unwrap();
    let certify = format!("@inline\ndef pack_words{seat}")
        .replace("weight(", "roster_weight(lut, ")
        .replace("certify(", "certify(lut, ");
    let (tree, _) = include_str!("../../lean/guest/batch_tree.py")
        .split_once("def batch_node(")
        .unwrap();
    for (needle, count) in [
        ("** 5049", 2),
        ("pos ** 9", 1),
        ("(9*pos)", 1),
        ("row[GEN]", 1),
    ] {
        assert_eq!(
            tree.matches(needle).count(),
            count,
            "guest stride adapter changed"
        );
    }
    let tree = tree
        .replace(
            "k: Const):\n    rows = HeapBuf(40536)\n    batch_verify(rows, k)",
            "k: Const, rows):",
        )
        .replace("** 5049", "** 561")
        .replace("pos ** 9", "pos")
        .replace("(9*pos)", "pos");
    let tree = tree.replace("row[GEN]", "row[GEN ** STRIDE]");
    let tree = (2..=8).fold(tree, |src, i| {
        assert_eq!(src.matches(&format!("row[GEN ** {i}]")).count(), 1);
        src.replace(
            &format!("row[GEN ** {i}]"),
            &format!("row[GEN ** ({i}*STRIDE)]"),
        )
    });
    assert!(!tree.contains("batch_verify"));
    let source = [
        &prelude[..],
        include_str!("../guest/leaf.py"),
        include_str!("../../lean/guest/roster.py"),
        &certify,
        include_str!("../../lean/guest/cell_tables.py"),
        include_str!("../../lean/guest/cell_ranks.py"),
        include_str!("../../lean/guest/batch_blincs.py"),
        &tree,
    ]
    .join("\n");
    Program::from(compile(
        &parse_with_replacements(&source, &replacements).unwrap(),
    ))
}
