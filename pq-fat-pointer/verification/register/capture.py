"""Cross-check the evidence of one isolated verification/check.sh build.

The receipt is a reproducible report from a trusted checkout. It is not a
signature, a proof of the verifier binary, or a substitute for rerunning Lean.
"""
from __future__ import annotations

from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib

from .core import Index, STANDARD, digest
from . import examples, performance, rosters

ROOT = Path(__file__).resolve().parents[2]
V = ROOT / "verification"
REGISTER = V / "register"
FORMAL = ROOT / "formal"
RUST = V / "rust"
PILOT = RUST / "proofs"
# Source of the proof build, test inputs, adapters and legacy Rust comparisons.
# Exclude downstream review, manual and publication outputs to avoid a cycle.
INPUTS = ("formal", "verification/rust", "verification/Admission.lean",
          "verification/Replay.lean", "verification/RunAdmission.lean", "verification/baseline.toml",
          "verification/check.sh", "verification/check_admission.py",
          "verification/check_application.py", "verification/inventory",
          "verification/register/*.py",
          "blincs", "native-blake3", "statement", "lean", "engine")
KERNEL = re.compile(r"Lean \(version (\S+), ([^,]+), commit ([a-f0-9]{40}), Release\)")
REVISION = re.compile("[0-9a-f]{40}")
AGREEMENT = (
    "circuit::tests::clean_adder_agreement",
    "batch::tests::flat_calls_match_guest_lookups",
    "tests::wots_schedule_agrees_with_lean",
    "agrees_with_lean",
    "flat::recursion::tests::unranking_agrees_with_lean",
    "flat::recursion::tree::tests::authentication_agrees_with_lean",
    "flat::roster_agreement::flat_roster_agrees_with_lean",
    "flat::tests::active_selector_matches_dense_evaluation",
    "gkr::tests::both_layers_match_direct_wires_and_slices",
    "flat::packing::packing_matches_virtual_and_physical_bit_slices",
    "flat::packing::ring_switch_matches_direct_packed_words",
)


def git(where: Path, *args: str) -> str:
    return subprocess.run(["git", *args], check=True, cwd=where, text=True,
                          stdout=subprocess.PIPE).stdout.rstrip("\n")


def read(path: Path) -> dict:
    with path.open("rb") as stream:
        return tomllib.load(stream)


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def reference(root: Path, base: dict) -> tuple[str, str]:
    """Account for the host comparison library outside pq-fat-pointer."""
    path = base["blincs_reference"]
    if path != "crosslink_zkp_epoch/src/blincs.rs":
        raise ValueError("Unexpected external BLINCS reference path")
    manifest = root / "blincs/reference/Cargo.toml"
    library = manifest.parent / read(manifest)["lib"]["path"]
    target = root.parent / path
    if not target.is_file() or not library.is_file():
        raise ValueError(f"Check out {path} alongside pq-fat-pointer for the Rust comparisons")
    if target.is_symlink() or library.resolve() != target.resolve():
        raise ValueError("Cargo uses a different BLINCS reference source")
    checksum = sha(target)
    if checksum != base["blincs_reference_sha256"]:
        raise ValueError("BLINCS reference source differs from the baseline")
    return "../" + path, checksum


def sources() -> dict[str, str]:
    """Fingerprint tracked and new sources, omitting prose and generated data."""
    paths = git(ROOT, "ls-files", "--cached", "--others", "--exclude-standard",
                "-z", "--", *INPUTS).split("\0")
    def relevant(file: str) -> bool:
        return (file in performance.files() or file.endswith((".lean", ".toml", ".lock", ".rs", ".py", ".sh", ".tsv",
                               ".sig", ".proof", ".public", ".batch", ".patch", "lake-manifest.json",
                               "lean-toolchain", "rust-toolchain", "full.sha256"))
                or "/.cargo/" in file)
    inputs = {f: sha(ROOT / f) for f in sorted(set(paths)) if f and relevant(f)}
    name, fingerprint = reference(ROOT, read(V / "baseline.toml"))
    inputs[name] = fingerprint
    return inputs


def pinned_checkout(revision: str, files: dict[str, str]) -> None:
    if not REVISION.fullmatch(revision):
        raise ValueError("A full, immutable source commit is required")
    if git(ROOT, "rev-parse", "--verify", revision + "^{commit}") != revision:
        raise ValueError("Unresolved source revision")
    base = read(V / "baseline.toml")
    name, fingerprint = reference(ROOT, base)
    # Git's --relative omits siblings of this project. Check this input
    # explicitly in both the snapshot and the historical commit.
    content = subprocess.check_output(["git", "show", revision + ":" + base["blincs_reference"]], cwd=ROOT)
    if files.get(name) != fingerprint or hashlib.sha256(content).hexdigest() != fingerprint:
        raise ValueError("External reference file differs from the checked revision")
    changed = git(ROOT, "diff", "--name-only", "--relative", revision, "--", *INPUTS)
    new = git(ROOT, "ls-files", "--others", "--exclude-standard", "--", *INPUTS)
    # A deleted source might be missing from the working set of inputs.
    for f in changed.splitlines() + new.splitlines():
        if f in files or (f and not (ROOT / f).exists()):
            raise ValueError(f"Source differs from checked revision {revision[:10]} in {f}")


def packages(project: Path, *, verify: bool = True) -> dict[str, str]:
    """Both Lake projects must use their locked, clean upstream source trees."""
    pins = {}
    for package in json.loads((project / "lake-manifest.json").read_text())["packages"]:
        name, revision = package["name"], package["rev"]
        if name in pins or not REVISION.fullmatch(revision):
            raise ValueError(f"Missing or duplicate dependency pin {name}")
        repo = project / ".lake/packages" / name
        if verify and (git(repo, "rev-parse", "HEAD") != revision or git(repo, "status", "--porcelain")):
            raise ValueError(f"Package {name} differs from pinned revision {revision}")
        pins[name] = revision
    return pins


def patched_tree(upstream: Path, base: dict) -> str:
    """Recreate the leanVM patch stack in an isolated index and object store.

    The comparison uses the working tree seen by Cargo. The developer's
    own index, objects and unstaged changes are left untouched.
    """
    rev = base["leanvm"]
    patches = base["leanvm_patches"]
    if not (upstream / ".git").is_dir() or git(upstream, "rev-parse", "HEAD") != rev:
        raise ValueError("Expected pinned leanVM checkout. Run engine/setup.sh first")
    if not patches or not all(re.fullmatch("[a-z0-9-]+", name) for name in patches):
        raise ValueError("Invalid leanVM patch sequence")
    objects = git(upstream, "rev-parse", "--path-format=absolute", "--git-path", "objects")
    with tempfile.TemporaryDirectory(prefix="blincs-check-patches-") as temp:
        d = Path(temp)
        (d / "objects").mkdir()
        env = dict(os.environ, GIT_INDEX_FILE=str(d / "index"),
                   GIT_OBJECT_DIRECTORY=str(d / "objects"),
                   GIT_ALTERNATE_OBJECT_DIRECTORIES=objects)

        def run(*args: str) -> str:
            return subprocess.check_output(["git", *args], cwd=upstream,
                                           env=env, text=True).rstrip()

        run("read-tree", rev)
        for name in patches:
            run("apply", "--cached", "../" + name + ".patch")
        tree = run("write-tree")
        if tree != base["leanvm_patched_tree"]:
            raise ValueError("Regenerated leanVM patches differ from the baseline")
        if run("diff", "--name-only") or run("ls-files", "--others", "--exclude-standard"):
            raise ValueError("Local leanVM checkout differs from the exact patched sources")
        return tree


def locks(*, verify: bool = True) -> dict:
    f, r = packages(FORMAL, verify=verify), packages(PILOT, verify=verify)
    for name in f.keys() & r.keys():
        if f[name] != r[name]:
            raise ValueError(f"Conflicting Lean library revisions for {name}")
    base, profile = read(V / "baseline.toml"), read(RUST / "extraction.toml")
    lean = (FORMAL / "lean-toolchain").read_text().strip()
    if (lean != (PILOT / "lean-toolchain").read_text().strip()
            or lean != base["lean"] or lean != profile["pins"]["lean"]
            or f["Clean"] != base["clean"] or f["mathlib"] != base["mathlib"]
            or r["aeneas"] != profile["pins"]["aeneas"]):
        raise ValueError("Inconsistent target or upstream pin")
    engine = ROOT / "engine"
    return {"lean": lean, "formal": f, "pilot": r,
            "leanvm": base["leanvm"], "patchedTree": patched_tree(engine / "upstream", base),
            "rustc": subprocess.check_output(["rustc", "--version"], cwd=engine, text=True).strip(),
            "cargo": subprocess.check_output(["cargo", "--version"], cwd=engine, text=True).strip(),
            "formalManifest": sha(FORMAL / "lake-manifest.json"),
            "pilotManifest": sha(PILOT / "lake-manifest.json")}


def snapshot(*, verify: bool = True) -> dict:
    return {"inputs": sources(), "pins": locks(verify=verify)}


def exact(log: str, pattern: str) -> tuple:
    matches = [m.groups() for line in log.splitlines() if (m := re.fullmatch(pattern, line))]
    if len(matches) != 1:
        raise ValueError(f"Expected one record matching {pattern}, found {len(matches)}")
    return matches[0]


def check_copy(source: Path, path: Path) -> None:
    if source.read_bytes() != path.read_bytes():
        raise ValueError(f"Build snapshot differs from source for {source.name}")


def check_audit(source: Path, build: Path, rows: Counter, log: str) -> dict:
    audit = (build / "audit.log").read_text()
    modules = exact(audit, r"Audited modules (.+)")[0].split()
    count, n = map(int, exact(audit, r"Checked axiom dependencies of (\d+) declarations across (\d+) modules"))
    if len(set(modules)) != len(modules) or n != len(modules) or sum(rows[m] for m in modules) != count:
        raise ValueError("Inventory counts differ from axiom audit")
    script = "Audit" if source == FORMAL else "RustAudit"
    for name in [*modules, script]:
        path = Path(*name.split(".")).with_suffix(".lean")
        check_copy(source / path, build / path)
        if name != "Audit":
            exact(log, "replaying " + re.escape(name))
    for name in ("lakefile.toml", "lean-toolchain", "lake-manifest.json"):
        check_copy(source / name, build / name)
    return {"modules": sorted(modules), "audited": count}


def completed_inputs(work: Path, state: dict) -> None:
    """Require both snapshots, including the one taken after the export."""
    before, after = work / "inputs.json", work / "complete.json"
    if not before.is_file() or json.loads(before.read_text()) != state:
        raise ValueError("The pinned inputs changed since the beginning of the replay")
    if not after.is_file() or before.read_bytes() != after.read_bytes():
        raise ValueError("The final input check is missing or differs from the initial snapshot")


def receipt(work: Path, index: Index, revision: str, *, full: bool = True) -> dict:
    """Require all outputs from the checked source revision, including imports."""
    state = snapshot()
    pinned_checkout(revision, state["inputs"])
    completed_inputs(work, state)
    logs = {name: (work / (name + ".log")).read_text()
            for name in ("formal", "rust", "joint", "replay", "application", "cases")}
    counts = Counter()
    for row in index.values():
        if row["kind"] in ("theorem", "def", "opaque"):
            counts.update([row["module"], *row.get("alsoIn", [])])
    formal = check_audit(FORMAL, work / "formal", counts, logs["formal"])
    pilot = check_audit(PILOT, work / "rust", counts, logs["rust"])
    for script in FORMAL.glob("*.lean"):
        check_copy(script, work / "formal" / script.name)
    for name in ("Admission.lean", "Replay.lean", "RunAdmission.lean"):
        check_copy(V / name, work / "joint" / name)
    joint = int(exact(logs["joint"], r"Checked axiom dependencies of (\d+) declarations in Admission")[0])
    if joint != counts["Admission"] or set(counts) - {"Admission"} != set(formal["modules"] + pilot["modules"]):
        raise ValueError("Missing audit of a local module")
    exact(logs["replay"], "replaying Replay with --fresh")
    kernel = exact(logs["formal"], KERNEL)
    if kernel != exact(logs["rust"], KERNEL) or "leanprover/lean4:v" + kernel[0] != state["pins"]["lean"]:
        raise ValueError("Unexpected Lean version in the replay")
    for test in AGREEMENT:
        exact(logs["formal"], "test " + re.escape(test) + r" \.\.\. ok")
    exact(logs["formal"], r"Checked 1,122 signature compressions and 16 corrupted rows against Lean")
    exact(logs["formal"], r"Matched 1,122 ordered requests and responses from two signed Lean plans")
    exact(logs["formal"], r"Checked all 11,905 columns of the Rust BLAKE3 wire matrix against Lean")
    placements = list(map(int, exact(logs["formal"],
                                     r"WOTS-MT placement matched (\d+) rows and rejected (\d+) variants")))
    if placements != [43, 301]:
        raise ValueError("Missing or changed WOTS-MT comparison cases")
    exact(logs["formal"], r"BLINCS-128 verification domains, WOTS-MT, transcripts .+ passed")
    exact(logs["formal"], r"BLINCS-128 signing domains, leaves, vote disclosures and sampled paths matched")
    exact(logs["rust"], r"Passed the Rust roster extraction, official Lean build, axiom audit and replay\.")
    exact(logs["rust"], r"test result: ok\. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; .+")
    exact(logs["cases"], re.escape("Roster admission only. Lean and Rust agree on 328 decisions "
                                    "(145 exact offsets, 183 rejections)."))
    direct = list(map(int, exact(logs["cases"], r"Extracted Aeneas model returned (\d+) normal results "
                                  r"\((\d+) exact offsets, (\d+) rejections\)\.")))
    if direct != [312, 134, 178]:
        raise ValueError("Missing or changed direct model executions")
    exact(logs["cases"], re.escape("Reconstructed all three regions byte for byte on 145 Rust and Lean "
                                    "inputs, including 134 direct model results."))
    raw = list(map(int, exact(logs["application"], r"Raw witnesses\. Lean and Rust agree on (\d+) decisions "
                                                   r"\((\d+) accepted, (\d+) rejected\)\.")))
    exact(logs["application"], re.escape("Raw decisions include 12 malformed layouts rejected in Lean and Rust."))
    exact(logs["application"], re.escape("The disclosed Lean plan matched direct verification on 28 decoded small witnesses."))
    if full:
        exact(logs["application"], re.escape("Verified both 1,024-signature witnesses h10 and h11 against the pinned digests."))
        exact(logs["application"], re.escape("Checked 14 sparse vote cases (7 accepted, 7 rejected)."))
    if raw != ([61, 14, 47] if full else [45, 5, 40]):
        raise ValueError("Missing or changed raw application cases")
    extraction = json.loads((work / "rust/extraction.json").read_text())
    if extraction["profile"] != read(RUST / "extraction.toml"):
        raise ValueError("Extraction profile mismatch")
    for file, expected in extraction["files"].items():
        if state["inputs"].get("verification/rust/" + file) != expected:
            raise ValueError("Extraction input mismatch for " + file)
    base = read(V / "baseline.toml")
    if full:
        signing = (work / "signing.log").read_text()
        exact(signing, "All 6656 bytes matched and the generated signature verified")
        for script in FORMAL.glob("*.lean"):
            check_copy(script, work / "signing" / script.name)
        for name in ("lakefile.toml", "lean-toolchain", "lake-manifest.json"):
            check_copy(FORMAL / name, work / "signing" / name)
    if base["signature_fixture"] != sha(ROOT / "blincs/tests/vote.sig"):
        raise ValueError("Sourced BLINCS signing vector differs from the baseline")
    if (base["statement_fixture"] != sha(ROOT / "lean/tests/vectors/packed-1024.public")
            or base["proof_fixture"] != sha(ROOT / "engine/tests/vectors/flat-1024.proof")):
        raise ValueError("Baseline proof or public input mismatch")
    records = examples.collect(work, full)
    aligned = rosters.read(work, records, full, ROOT / "engine/tests/vectors/flat-1024.proof")
    matches = sum(row["matched"] for row in aligned)
    exact(logs["application"], re.escape(
        f"Compared the caller, signed batch and proof roster on {len(aligned)} inputs "
        f"({matches} matches, {len(aligned)-matches} rejections)."))
    return {"format": 1, "revision": revision, "kernel": list(kernel),
            "pins": state["pins"], "inputs": digest("inputs", state["inputs"]),
            "baseline": performance.measurement(ROOT, base),
            "signing": {"bytes": 6656, "fixture": base["signature_fixture"]} if full else None,
            "axioms": sorted(STANDARD), "fresh": "Replay", "formal": formal,
            "pilot": pilot, "joint": joint, "extraction": extraction,
            "agreement": list(AGREEMENT), "rosterTests": 8, "compressions": 1122, "orderedCalls": 1122,
            "corrupted": 16, "wires": 11905, "admission": [328, 145, 183], "placements": placements,
            "direct": direct, "regions": [145, 134], "screen": [389, 338, 51] if full else [373, 323, 50],
            "examplesDigest": hashlib.sha256(records).hexdigest(), "rosters": aligned,
            "raw": raw, "sparse": [14, 7, 7] if full else None,
            "layouts": 12, "traced": 28, "full": full, "inventory": digest("inventory", [
                [k, v["module"], v["sha256"], v["proofSha256"], sorted(v["axioms"])]
                for k, v in sorted(index.items())])}


if __name__ == "__main__":
    # A fresh checkout can still be missing its packages before the first build.
    print(json.dumps(snapshot(verify=False), sort_keys=True, ensure_ascii=False))
