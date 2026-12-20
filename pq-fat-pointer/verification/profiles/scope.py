"""From verification/, run python3 -B -m profiles.scope REPLAY."""
import csv
from pathlib import Path
import sys

from dashboard.render import snapshot
from register.core import closure


def main(replay: Path) -> None:
    report, index, _, _ = snapshot(replay)
    markers = {
        "member": {"FlatSpec.Member", "FlatSpec.Vote.message"},
        "signature": {"FlatSpec.Signature", "SignatureSpec.Node",
                      "SignatureSpec.Signature", "SignatureSpec.Selection"},
        "admission": {"RosterSpec.input", "RosterSpec.Admits"},
        "extracted": {n for n, d in index.items() if d["module"] == "RustRoster"},
    }
    for names in markers.values():
        if not names or names - index.keys():
            raise ValueError(f"Missing markers {names - index.keys()}")
    output = csv.writer(sys.stdout, lineterminator="\n")
    output.writerow(["id", "title", *markers, "trust_signature", "trust_identity"])
    for code, packet in sorted(report["packets"].items()):
        meaning = closure(index, packet["roots"])
        evidence = closure(index, packet["roots"], proofs=True)
        hits = ["meaning" if names & meaning else "proof" if names & evidence else ""
                for names in markers.values()]
        trust = [int(tag in packet["trust"]) for tag in ("signature", "identity")]
        output.writerow([code, packet["title"], *hits, *trust])


if __name__ == "__main__":
    main(Path(sys.argv[1]))
