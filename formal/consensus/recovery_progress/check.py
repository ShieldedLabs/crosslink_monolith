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


# Each pair differs only in which readiness guard Vote ignores. The safe
# fixture checks eventual PUBLIC verification and a verified-but-unready state
# on every fair run, so NoUnsafeVote cannot pass simply because recovery stalls.
for gate, safe, mutant, expected_private in (
    ("roster", "MissingRoster.cfg", "OmitRoster.cfg", True),
    ("locks", "MissingLocks.cfg", "OmitLocks.cfg", True),
    ("private", "MissingPrivate.cfg", "OmitPrivate.cfg", False),
    ("halt", "ApplicableHalt.cfg", "OmitHalt.cfg", True),
):
    safe_cfg, mutant_cfg = HERE / safe, HERE / mutant
    safe_text = safe_cfg.read_text(encoding="utf-8")
    mutant_text = mutant_cfg.read_text(encoding="utf-8")
    safe_lines = safe_text.split("SPECIFICATION")[0].splitlines()[1:]
    mutant_lines = mutant_text.split("SPECIFICATION")[0].splitlines()[1:]
    if (safe_text.count('OmitReadyGate = "none"') != 1
            or mutant_text.count(f'OmitReadyGate = "{gate}"') != 1
            or "PROPERTIES EventuallyVerified EventuallyVerifiedButNotReady" not in safe_text):
        raise SystemExit(f"{safe}: missing readiness reachability check or control")
    if safe_lines != [line.replace(f'OmitReadyGate = "{gate}"',
                                   'OmitReadyGate = "none"') for line in mutant_lines]:
        raise SystemExit(f"{mutant}: changes more than the {gate} readiness guard")
    expect(tlc(module, safe_cfg), f"verified but not ready: {gate}",
           states=106 if gate == "private" else 204)
    result = tlc(module, mutant_cfg)
    expect(result, f"omitted {gate} readiness guard", violation="NoUnsafeVote")
    states = re.split(r"(?m)^State \d+:", result.stdout)
    if len(states) < 3:
        raise SystemExit(f"{mutant}: no complete TLC counterexample")
    last = {line.strip() for line in states[-1].splitlines()}
    required = {r'/\ mode = "active"', r'/\ verified = 1',
                r'/\ body = <<"valid">>', r'/\ cert = <<"exact">>',
                r'/\ voted = TRUE', r'/\ unsafeVote = TRUE',
                f'/\\ privateRestored = {str(expected_private).upper()}'}
    if not required <= last or "<Vote " not in states[-1]:
        raise SystemExit(f"{mutant}: counterexample is not a checked-public-prefix vote")
