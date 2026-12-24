"""Finite fixed-target recovery and source-handover checks."""

from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc

def parameter(config, name):
    values = re.findall(rf"\b{re.escape(name)}\s*=\s*(\d+)\b",
                        config.read_text(encoding="utf-8"))
    if len(values) != 1:
        raise SystemExit(f"expected one numeric {name} in {config}")
    return int(values[0])


# Keep the recovery fixture's synthetic units aligned with the separately
# checked moving-target rate and the roster bound in the rotation lemma.
positive = HERE / "RecoveryProgress.cfg"
moving = HERE.parent / "moving_target" / "MovingTarget.cfg"
rotation = HERE.parent / "rotation" / "Rotation.cfg"
for name in ("Service", "MaxArrival"):
    if parameter(positive, name) != parameter(moving, name):
        raise SystemExit(f"recovery and moving-target fixtures disagree on {name}")
if parameter(positive, "SeatCount") > parameter(rotation, "MaxRoster"):
    raise SystemExit("recovery roster is outside the checked rotation bound")

module = HERE / "RecoveryProgress.tla"
expect(tlc(module, HERE / "RecoveryProgress.cfg"), "fixed target and checked handover")
expect(tlc(HERE / "LaterRecovery.tla", HERE / "LaterRecovery.cfg", module),
       "post-retirement independent receiver")
expect(tlc(module, HERE / "FixedEqual.cfg"), "fixed target at equal arrival rate")
expect(tlc(module, HERE / "Diverged.cfg"), "diverged restart safety")
expect(tlc(module, HERE / "HandoverGap.cfg"),
       "unguarded handover control", violation="Gapless")
prefix = tlc(module, HERE / "PrefixGap.cfg")
expect(prefix, "previously consumed prefix handover control",
       violation="HistoricalHandover")
# TLC can print the fields in different orders. Match a single state, not
# unrelated observations from different steps in the counterexample.
retired = {r"/\ liveOn = FALSE", r"/\ verified = 1", r"/\ historicalChecked = {2}"}
if not any(retired <= {line.strip() for line in state.splitlines()}
           for state in re.split(r"(?m)^State \d+:", prefix.stdout)[1:]):
    raise SystemExit("prefix control failed to consume the first live body before retiring")
expect(tlc(module, HERE / "SyncShortcut.cfg"),
       "sync-flag shortcut control", violation="NoUnsafeVote")
expect(tlc(module, HERE / "CertShortcut.cfg"),
       "certificate-identity shortcut control", violation="CoherentPrefix")


def expect_stalled(config, label, *, verified):
    """Check a fair liveness counterexample, never accept a TLC deadlock/error."""
    result = tlc(module, HERE / config)
    levels = set(re.findall(r"/\\ verified = (\d+)", result.stdout))
    votes = set(re.findall(r"/\\ voted = (\w+)", result.stdout))
    if not (result.returncode == 13
            and "Error: Temporal properties were violated." in result.stdout
            and ("Back to state" in result.stdout or "Stuttering" in result.stdout)
            and levels == verified and votes == {"FALSE"}):
        raise SystemExit(f"{result.stdout}\nUnexpected TLC result for {label}")
    print(f"{label}: fair progress failure detected", flush=True)


expect_stalled("NoService.cfg", "zero verified service control", verified={"0"})
expect_stalled("NoOverlap.cfg", "no overlapping honest turn control",
               verified={"0", "1", "2"})
expect_stalled("NoProposer.cfg", "complete rotation without available honest proposer",
               verified={"0", "1", "2"})
