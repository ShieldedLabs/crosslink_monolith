"""Check a controlled signer-error capture against the existing SignOnce spec.

Supply the independently counted completed signatures. Missing records are
inconclusive. A complete signed prefix can establish a safety violation even
when the test subsequently fails: later events cannot repair equivocation.
This checker does not claim the other SigningReplay image/authorization rules.
"""
import argparse
from pathlib import Path
import re
import shutil
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tla, tlc

HEX = re.compile(r"[a-f0-9]{64}\Z")
KNOWN = {"Call", "Signed", "Publish", "Restore", "Persist", "Applied", "WriteError"}


def parse(text, expected):
    if expected <= 0:
        raise ValueError("a positive independent signature count is required")
    if not text.startswith("Signing 3\n") or not text.endswith("\n"):
        raise ValueError("missing header or truncated signing record")
    events, pending, domain = [], None, None
    for line in text.splitlines()[1:]:
        fields = line.split()
        if not fields or fields[0] not in KNOWN:
            raise ValueError("unknown or empty signing record")
        if pending is not None and fields[0] != "Signed":
            raise ValueError("missing completed signature after call")
        if fields[0] == "Call":
            if pending is not None or len(fields) != 6:
                raise ValueError("missing signature or malformed call")
            config, height, round_, lock, token = fields[1:]
            if not HEX.fullmatch(config) or domain not in (None, config):
                raise ValueError("mixed or malformed signing domain")
            if (height, round_) != ("4", "0"):
                raise ValueError("call position differs from controlled signer scope")
            if lock != "-:-":
                lock_round, lock_value = lock.split(":")
                if lock_round != "0" or not HEX.fullmatch(lock_value):
                    raise ValueError("malformed controlled lock")
            domain, pending = config, token
        elif fields[0] == "Signed":
            if len(fields) != 2:
                raise ValueError("malformed signed record")
            token, digest = fields[1].rsplit(":", 1)
            if pending != token or not HEX.fullmatch(digest):
                raise ValueError("missing call or malformed signature digest")
            height, round_, phase, signer, value = token.split(":")
            if ((height, round_, signer) != ("4", "0", "3") or phase not in ("V", "C")
                    or (value != "-" and not HEX.fullmatch(value))):
                raise ValueError("unexpected controlled signer scope")
            events.append(dict(kind="Signed", digest=digest, vote=dict(
                height=int(height), round=int(round_), phase=phase, signer=signer, value=value)))
            pending = None
        # Known persistence/publication records belong to separate checks. A
        # pending Call cannot skip over one, and every Signed is counted here.
    if pending is not None or len(events) != expected:
        raise ValueError("incomplete evidence: completed signature count differs")
    return events


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--expected-signatures", type=int, required=True)
    parser.add_argument("--expect-violation", action="store_true")
    args = parser.parse_args()
    if not shutil.which("tlc"):
        parser.error("missing dependency: tlc (TLA+ tools and Java)")
    try:
        events = parse(args.trace.read_text(), args.expected_signatures)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    with tempfile.TemporaryDirectory() as tmp:
        config = Path(tmp) / "SignOnce.cfg"
        config.write_text("CONSTANT Cases <- Observations\nINIT Init\nNEXT Next\n"
                          "INVARIANT ConsistentSignatures\n")
        result = tlc(HERE.parent / "signing/SigningReplay.tla", config,
                     HERE.parent / "spec/Signing.tla", records=[tla(events)])
        expect(result, "signer-error actual signatures", states=1,
               violation="ConsistentSignatures" if args.expect_violation else None)
    print(f"Checked {len(events)} completed signatures from one controlled signer.")


if __name__ == "__main__":
    main()
