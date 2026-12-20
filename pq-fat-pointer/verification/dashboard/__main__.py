"""Build the review browser and Verso manual from a verified snapshot."""
from __future__ import annotations

import argparse
from pathlib import Path
import sys

from .render import build
from .checksums import verify


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path, help="Fresh verification/check.sh --full work directory")
    parser.add_argument("--out", required=True, type=Path, help="New destination for the verification directory")
    args = parser.parse_args()
    out = args.out.resolve()
    report = build(args.build.resolve(), out)
    print(f"Built register and manual for {report['source']} at {out}")
    print(f"Static release checksums.txt SHA-256 {verify(out)}")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, TypeError, ValueError) as exc:
        sys.exit(f"Dashboard build failed. {exc}")
