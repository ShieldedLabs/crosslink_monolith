"""Run the bounded WL1/2 response model and its split-read control."""

from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec"
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc


def run(config):
    return tlc(HERE / "WalletResponse.tla", HERE / f"{config}.cfg",
               SPEC / "Wallet.tla", SPEC / "Finality.tla")


if __name__ == "__main__":
    expect(run("Atomic"), "Atomic wallet response", states=14)
    expect(run("Split"), "Split response control", violation="CoherentResponse")
