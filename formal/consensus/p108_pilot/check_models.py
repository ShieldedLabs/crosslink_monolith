"""Check the standalone executable rules and nine intentional rule mutations.

No node, Cargo dependencies, keys, network or TLA+ installation is needed.
A mutant must compile and then fail the named semantic assertion.
"""
import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
SAFETY = "canonical_two_value_reference_safety"
REPLIES = "ordered_replies_are_inputs_and_round_entry_preserves_history"
LATE = "late_polka_retains_nil_vote_and_earlier_lock"
HEADER = "completed_validity_belongs_to_the_exact_signed_header"
GENERATION = "reacquiring_the_same_header_requires_a_new_validity_answer"
MUTANTS = (
    ("non-strict-quorum", "3 * weight > 2 * total", "3 * weight >= 2 * total",
     SAFETY, "certification without quorum"),
    ("second-precommit", "out.push(Effect::Valid(certified));\n                if self.phase == Phase::Prevote {",
     "out.push(Effect::Valid(certified));\n                if matches!(self.phase, Phase::Prevote | Phase::Precommit) {",
     SAFETY, "lock changed after precommit"),
    ("forgot-lock", "*self = Self::new(round, self.lock, self.valid);",
     "*self = Self::new(round, None, self.valid);", REPLIES, "round entry lost lock/valid"),
    ("ignored-approval", "me.is_none() || replies.ask(p.value, &mut out)?", "true",
     REPLIES, "missing reply must be inconclusive"),
    ("lost-late-polka", "matches!(self.phase, Phase::Prevote | Phase::Precommit)",
     "self.phase == Phase::Prevote", LATE, "late polka was not retained"),
    ("value-instead-of-header", "old.header == p.header && old.generation == p.generation",
     "old.value == p.value && old.prior == p.prior && old.generation == p.generation", HEADER,
     "another signed header reused the old answer"),
    ("stale-validity-answer",
     'if proposal.header != header || proposal.generation != generation {\n                    return Err("validity for stale acquisition");\n                }',
     'let _ = (proposal, header, generation);', HEADER, "validity for stale acquisition"),
    ("ignored-acquisition-generation",
     "old.header == p.header && old.generation == p.generation",
     "old.header == p.header", GENERATION,
     "reacquiring the same header reused a completed answer"),
    ("stale-generation-answer",
     "proposal.header != header || proposal.generation != generation",
     "proposal.header != header", GENERATION,
     "validity for stale acquisition"),
)


def run(output):
    sources = {name: (HERE / name).read_text() for name in
               ("model_tests.rs", "spec.rs", "effects.rs", "validation_effects.rs")}
    result = {}
    for name, mutation, test, marker in [("reference", None, None, None)] + [
            (name, (old, new), test, marker) for name, old, new, test, marker in MUTANTS]:
        folder = output / name
        folder.mkdir()
        for file, source in sources.items():
            if file == "spec.rs" and mutation:
                old, new = mutation
                if old not in source:
                    raise ValueError(f"{name}: mutation no longer matches the specification")
                source = source.replace(old, new)
            (folder / file).write_text(source)
        build = subprocess.run(["rustc", "--edition", "2024", "--test", "-O",
                                "-C", "overflow-checks=yes", "model_tests.rs", "-o", "checks"],
                               cwd=folder, text=True, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, timeout=120)
        (folder / "build.log").write_text(build.stdout)
        if build.returncode:
            raise ValueError(f"{name}: compile failure is inconclusive; see {folder / 'build.log'}")
        args = [str(folder / "checks"), "--nocapture"]
        if test:
            args += ["--exact", test]
        check = subprocess.run(args, cwd=folder, text=True, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, timeout=120)
        (folder / "check.log").write_text(check.stdout)
        if mutation:
            if check.returncode != 101 or marker not in check.stdout or f"{test} ... FAILED" not in check.stdout:
                raise ValueError(f"{name}: expected semantic assertion did not fail; see {folder / 'check.log'}")
            result[name] = "expected semantic fault detected"
        else:
            counts = re.search(r"(\d+) states, (\d+) transitions, (\d+) rejected inputs; closed graph", check.stdout)
            if (check.returncode or "13 passed; 0 failed;" not in check.stdout or not counts
                    or any(int(v) <= 0 for v in counts.groups())):
                raise ValueError(f"reference check failed or lacked coverage; see {folder / 'check.log'}")
            result[name] = dict(states=int(counts[1]), transitions=int(counts[2]), rejected=int(counts[3]))
        print(f"{name}: {result[name]}", flush=True)
    (output / "result.json").write_text(json.dumps(result, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="retain logs in a new or empty directory")
    args = parser.parse_args()
    if not shutil.which("rustc"):
        parser.error("missing dependency: rustc supporting edition 2024")
    try:
        if args.output:
            output = args.output.resolve()
            output.mkdir(parents=True, exist_ok=True)
            if any(output.iterdir()):
                raise ValueError("use an empty output directory to preserve evidence")
            run(output)
        else:
            with tempfile.TemporaryDirectory(prefix="p108-models-") as tmp:
                run(Path(tmp))
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
