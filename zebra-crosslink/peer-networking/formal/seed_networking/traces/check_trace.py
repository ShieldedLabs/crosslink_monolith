"""Replay an STP command trace or a loopback packet trace using its own TLC checks."""

import argparse
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
COMMON = {"Disconnected", "DialFailed", "End"}
WIRE = COMMON | {
    "DialRequested", "SendFresh", "Retransmitted", "InboundAuthenticated",
    "OutboundAuthenticated",
}
NODE = COMMON | {
    "Start", "Selection", "BaseRequested", "BftRequested", "Queued", "HandedOff",
    "Authenticated",
}


def observations(text):
    """Accept ordered, complete observations and emit only typed TLA+ literals."""
    rows = []
    previous = (0, 0)
    ended = False
    node = text.startswith("0.000000000 Start\n")
    events = NODE if node else WIRE
    for line_no, line in enumerate(text.splitlines(), 1):
        match = re.fullmatch(r"([0-9]{1,10})\.([0-9]{9}) ([A-Za-z]+)(?: ([01]) ([01]))?", line)
        if not match or match[3] not in events:
            raise ValueError(f"line {line_no}: invalid timestamp or event")
        at = (int(match[1]), int(match[2]))
        event = match[3]
        if line_no == 1 and (at != (0, 0) or event != ("Start" if node else "Disconnected")):
            raise ValueError("expected Start or Disconnected at time zero")
        if line_no > 1 and event == "Start":
            raise ValueError(f"line {line_no}: duplicate Start")
        if at < previous or at[0] > 2**31 - 1:
            raise ValueError(f"line {line_no}: unordered or out-of-range timestamp")
        if ended:
            raise ValueError(f"line {line_no}: unexpected event after End")
        if (event == "Selection") != (match[4] is not None):
            raise ValueError(f"line {line_no}: only Selection takes live and requested bits")
        fields = f'at |-> <<{at[0]}, {at[1]}>>, event |-> "{event}"'
        if event == "Selection":
            live, requested = ("TRUE" if bit == "1" else "FALSE" for bit in match.group(4, 5))
            fields += f", live |-> {live}, requested |-> {requested}"
        rows.append(f"[{fields}]")
        ended = event == "End"
        previous = at
    if not ended:
        raise ValueError("missing final End timestamp")
    if not text.endswith("\n"):
        raise ValueError("unterminated End row")
    return ("NodeTrace" if node else "TraceValidation"), ",\n".join(rows)


def check(text):
    module, data = observations(text)
    with tempfile.TemporaryDirectory() as directory:
        dependency = "spec/NodeObservations.tla" if module == "NodeTrace" else "models/DeadlineClock.tla"
        for path in (HERE.parent / "spec/SeedDeadline.tla", HERE.parent / dependency,
                     HERE / f"{module}.tla", HERE / f"{module}.cfg"):
            shutil.copy(path, directory)
        (Path(directory) / "Replay.tla").write_text(
            f"---- MODULE Replay ----\nEXTENDS {module}\n"
            f"Observations == <<\n{data}\n>>\n====\n"
        )
        return subprocess.run(
            [shutil.which("tlc") or "tlc", "-config", f"{module}.cfg", "Replay.tla"],
            cwd=directory, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    args = parser.parse_args()
    try:
        text = args.trace.read_text()
        if text.startswith("0.000000000 Start\n"):
            print("Node trace: selection, submission, queue and STP handoff. NET-S001 unverified.")
            if " Disconnected\n" not in text:
                print("No disconnect observed. The handoff deadline was never active.")
        else:
            print("Loopback trace: NET-S001 using observed client hellos.")
        result = check(text)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(result.stdout, end="")
    raise SystemExit(result.returncode)
