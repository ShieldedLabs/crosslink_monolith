"""Check the bounded S2 roster source model and five faulty policies."""

from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]
MODEL = Path(__file__).resolve().parent / "models"
SPEC = ROOT / "formal/consensus/spec/Roster.tla"
CASES = ("Baseline", "Best", "Fin", "NoCarry", "MissingFallback", "ZeroOnly")


def main():
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp)
        for path in (SPEC, MODEL / "RosterSource.tla"):
            shutil.copy(path, target)
        for case in CASES:
            config = MODEL / f"S2Roster{case}.cfg"
            shutil.copy(config, target)
            result = subprocess.run(
                [shutil.which("tlc") or "tlc", "-workers", "1",
                 "-metadir", str(target / (case + ".states")),
                 "-config", config.name, "RosterSource.tla"],
                cwd=target, text=True, stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT, timeout=120,
            )
            if case == "Baseline":
                counts = re.search(r"(\d+) states generated, (\d+) distinct states found", result.stdout)
                good = (result.returncode == 0
                        and "Model checking completed. No error has been found." in result.stdout
                        and counts and int(counts[2]) == 40)
            else:
                good = result.returncode == 12 and "Invariant S2Roster is violated" in result.stdout
            if not good:
                print(result.stdout)
                raise SystemExit(f"S2 roster model {case} failed its expected outcome")
            print(f"{case}: {'40 states' if case == 'Baseline' else 'fault detected'}")


if __name__ == "__main__":
    main()
