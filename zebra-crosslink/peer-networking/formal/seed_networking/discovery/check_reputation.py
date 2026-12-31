"""Compare the exact transaction relay counter methods with an event history."""
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[3] / "zebra-state/src/new_network/tx_relay_state.rs"


def excerpt(source, start, end):
    if source.count(start) != 1 or source.count(end) != 1:
        raise ValueError("review transaction relay counter boundaries")
    return source[source.index(start):source.index(end)]


def check():
    source = SOURCE.read_text()
    constants = excerpt(source, "pub const STRIKE_BACKOFF_MIN:", "/// What the sync loop does")
    methods = excerpt(source, "#[derive(Debug, Default)]\nstruct Strikes {",
                      "#[derive(Debug)]\nstruct PeerTx {")
    with TemporaryDirectory() as tmp:
        projected = Path(tmp) / "relay.rs"
        binary = Path(tmp) / "check"
        projected.write_text("mod relay {\nuse std::time::{Duration, Instant};\n"
                             + constants + methods + (HERE / "reputation.rs").read_text()
                             + "\n}\nfn main() { relay::compare(); }\n")
        run(["rustc", "--edition=2021", projected, "-o", binary], check=True)
        run([binary], check=True, timeout=30)


if __name__ == "__main__":
    check()
