"""Prepare a temporary source tree with a single different Lean proof body."""
from hashlib import sha256
from pathlib import Path
import shutil
import sys

from register.capture import FORMAL, ROOT

FILE = "ApplicationTrace.lean"
ORIGINAL = "bd3f4208944c696bade34b874dbdf9b3f78b9d85af69e0f20b6f0f2551d998fd"
ALTERNATE = "910e99eadc7fc74c0a94d954182f31c72026359cc3d1df8ddf81b95208f64fc3"
TEMPLATE = Path(__file__).with_name("identity.lean.in")


def replace(source: bytes, replacement: bytes) -> bytes:
    if sha256(source).hexdigest() != ORIGINAL:
        raise ValueError("Expected the M2 version of " + FILE)
    start = source.index(b"theorem identity_eval ")
    end = source.index(b"theorem identity_cost ", start)
    if replacement.splitlines()[:1] != source[start:end].splitlines()[:1]:
        raise ValueError("The declaration header changed")
    result = source[:start] + replacement + b"\n" + source[end:]
    if sha256(result).hexdigest() != ALTERNATE:
        raise ValueError("The alternative source changed")
    return result


def prepare(dest: Path) -> None:
    changed = replace((FORMAL / FILE).read_bytes(), TEMPLATE.read_bytes())
    dest.mkdir(parents=True, exist_ok=False)
    copy = dest / "dev"
    copy.mkdir()
    for pattern in ("*.lean", "*.tsv", "lean-toolchain", "lakefile.toml",
                    "lake-manifest.json", "check-registry.py", "check-agreement.sh"):
        for src in FORMAL.glob(pattern):
            if src.name != FILE:
                shutil.copy2(src, copy / src.name)
    (copy / FILE).write_bytes(changed)
    (copy / ".lake").mkdir()
    (copy / ".lake/packages").symlink_to((FORMAL / ".lake/packages").resolve(strict=True))
    for folder in ("blincs", "engine", "lean", "native-blake3", "statement"):
        (dest / folder).symlink_to((ROOT / folder).resolve(strict=True))


if __name__ == "__main__":
    prepare(Path(sys.argv[1]).absolute())
