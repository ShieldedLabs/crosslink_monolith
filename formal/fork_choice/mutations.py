"""Run the real recorder contract against isolated single-edit Rust source copies."""

from pathlib import Path
import subprocess
import sys


TEST = "fork::tests::fork_trace_keeps_raw_edges_and_distinguishes_losing_commits"
# The recorder is std-only. Build its modules directly to avoid copying or editing the node.
EDITS = {
    "baseline": None,
    "replace_work_with_height": (
        "input.work, input.limit, input.sigma",
        "input.child.0, input.limit, input.sigma",
    ),
    "replace_snapshot_with_tip": (
        'Snapshot::Hash(hash) => write!(line, "{hash}")?',
        'Snapshot::Hash(_) => write!(line, "{}", best.1)?',
    ),
    "report_admitted_as_best": (
        'write!(line, " {} {}", best.0, best.1)?;',
        'let reported = admitted.map_or(best, |input| input.child);\n'
        'write!(line, " {} {}", reported.0, reported.1)?;',
    ),
    "replace_fin_with_best": (
        'write!(line, " {height} {hash}")?;',
        'write!(line, " {height} {}", best.1)?;',
    ),
}


def run(source, directory):
    directory.mkdir()
    original = source.read_text()
    (directory / "trace_writer.rs").write_text(source.with_name("trace_writer.rs").read_text())
    for name, edit in EDITS.items():
        text = original
        if edit:
            before, after = edit
            if original.count(before) != 1:
                raise ValueError(f"stale or ambiguous edit: {name}")
            text = original.replace(before, after)
        path = directory / f"{name}.rs"
        path.write_text(text)
        binary = directory / name
        wrapper = directory / f"test_{name}.rs"
        wrapper.write_text(f'mod trace_writer;\n#[path = "{path.name}"]\nmod fork;\n')
        subprocess.run(["rustc", "--edition=2021", "--test", wrapper, "-o", binary],
                       check=True, timeout=120)
        result = subprocess.run([binary, "--exact", TEST], text=True, timeout=30,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        print(name, result.stdout)
        if not edit:
            if result.returncode or "1 passed" not in result.stdout:
                raise RuntimeError("unchanged recorder failed")
        elif not (result.returncode == 101 and f"test {TEST} ... FAILED" in result.stdout
                  and "assertion `left == right` failed" in result.stdout):
            raise RuntimeError(f"{name}: expected the recorded rows to differ")


if __name__ == "__main__":
    run(Path(sys.argv[1]), Path(sys.argv[2]))
