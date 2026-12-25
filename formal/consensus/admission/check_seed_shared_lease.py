"""Abstract shared-seed leases and bounded checks of copied production sources."""
from pathlib import Path
import argparse
import hashlib
import os
import shutil
import subprocess
from tempfile import TemporaryDirectory
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc


def run(rule, lease, seeds, completion, *, temporal=None, violation=None):
    with TemporaryDirectory(prefix="seed-shared-review-") as tmp:
        cfg = Path(tmp) / "Shared.cfg"
        invariants = ["TypeOK", "ClassFloors"]
        if rule == "Current":
            invariants.append("ProductionFixedPoint")
        if rule == "Rotate" and completion < lease:
            invariants.extend(["ServiceWindowFits", "CheckedWaitBound"])
        properties = temporal or ["EveryExtraRecurring", "OrdinarySharedRecurring",
                                  "EveryExtraUsefulRecurring", "OrdinarySharedUsefulRecurring"]
        cfg.write_text(f'CONSTANT Rule = "{rule}" Lease = {lease} ExtraCount = {seeds} CompletionSteps = {completion}\n'
                       "SPECIFICATION Spec\n" + "".join(f"INVARIANT {v}\n" for v in invariants)
                       + "".join(f"PROPERTY {p}\n" for p in properties))
        result = tlc(HERE / "SeedSharedLease.tla", cfg, timeout=90)
        label = f"shared {rule} L={lease} excess={seeds} D={completion}"
        if violation == "temporal":
            if result.returncode != 13 or "Temporal properties were violated" not in result.stdout or "Back to state" not in result.stdout:
                raise SystemExit(f"{result.stdout}\nMissing temporal negative control: {label}")
            print(f"{label}: recurring-service counterexample detected")
        else:
            expect(result, label)


def models():
    # More excess identities than the three shared places, and perpetual
    # ordinary demand. No bounded wall-clock or STP completion is inferred.
    for lease, seeds, completion in [(3, 5, 1), (4, 5, 2), (5, 7, 3)]:
        run("Rotate", lease, seeds, completion)
    run("Current", 3, 5, 1, temporal=["EveryExtraRecurring"], violation="temporal")
    run("NoRelease", 3, 5, 1, temporal=["EveryExtraRecurring"], violation="temporal")
    run("SeedFirst", 3, 5, 1, temporal=["OrdinarySharedRecurring"], violation="temporal")
    run("FixedSeed", 3, 5, 1, temporal=["EveryExtraRecurring"], violation="temporal")
    # Allocation still rotates, but verified useful completion never fits.
    run("Rotate", 2, 5, 4, temporal=["EveryExtraUsefulRecurring"], violation="temporal")


def runtime():
    root = HERE.parents[2]
    crate = root / "tenderlink"
    sources = [crate / "src/transport.rs", crate / "src/transport/joint_dials.rs",
               crate / "src/transport/seed_rotation.rs",
               crate / "src/transport/capacity_plan.rs",
               crate / "src/transport/shared_leases.rs",
               crate / "src/transport/seed_recovery.rs",
               HERE / "seed_shared_runtime.rs"]
    before = {p: hashlib.sha256(p.read_bytes()).hexdigest() for p in sources}
    with TemporaryDirectory(prefix="seed-shared-production-") as tmp:
        temp_root = Path(tmp)
        mirror = temp_root / "tenderlink"
        shutil.copytree(crate / "src", mirror / "src")
        shutil.copyfile(crate / "Cargo.lock", mirror / "Cargo.lock")
        manifest = (crate / "Cargo.toml").read_text()
        if "[lib]" in manifest:
            raise ValueError("review temporary library-target isolation after Cargo manifest change")
        # A distinct library target cannot replace the frozen WAN test binary.
        (mirror / "Cargo.toml").write_text(manifest + '\n[lib]\nname = "seed_shared_review"\npath = "src/lib.rs"\n')
        for name in ("librustzcash", "zebra-crosslink", "formal"):
            (temp_root / name).symlink_to(root / name, target_is_directory=True)
        transport = mirror / "src/transport.rs"
        transport.write_text(transport.read_text() + '\n#[cfg(test)]\n#[path = "'
            + str(HERE / "seed_shared_runtime.rs") + '"]\nmod seed_shared_runtime_review;\n')
        env = dict(os.environ, CARGO_PROFILE_TEST_DEBUG="0", CARGO_BUILD_JOBS="2",
                   CARGO_TARGET_DIR=str(crate / "target"))
        result = subprocess.run(["cargo", "test", "--offline", "--locked", "--lib",
            "seed_shared_runtime_review", "--", "--test-threads=1"], cwd=mirror, env=env,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=180)
        expected = (
            "established_reserved_seeds_and_ordinary_loans_can_exclude_an_excess_seed_forever",
            "configured_seed_finalizer_hint_uses_reserved_seed_place_after_confirmed_release",
        )
        if (result.returncode
            or "test result: ok. 2 passed; 0 failed; 0 ignored" not in result.stdout
            or any(f"seed_shared_runtime_review::{name} ... ok" not in result.stdout
                   for name in expected)):
            raise SystemExit(result.stdout)
    after = {p: hashlib.sha256(p.read_bytes()).hexdigest() for p in sources}
    if before != after:
        raise ValueError("production sources changed during counterexample capture")
    for path, digest in before.items():
        print(f"actual source {path.relative_to(root)} sha256 {digest}")
    print("actual Hub/joint_grant:121 legacy refusals over7200 synthetic seconds; released-place control starts the same key")
    print("actual dual-role seed:hinted and ordinary classifications wait for confirmed release then use one reserved place")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--models-only", action="store_true")
    choice.add_argument("--runtime-only", action="store_true")
    args = parser.parse_args()
    if not args.runtime_only:
        models()
    if not args.models_only:
        runtime()


if __name__ == "__main__":
    main()
