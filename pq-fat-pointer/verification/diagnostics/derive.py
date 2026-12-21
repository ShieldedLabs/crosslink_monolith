"""Derive a diagnostic evaluator from one reviewed Aeneas translation."""
from hashlib import sha256
from pathlib import Path
import re
import shutil

HERE = Path(__file__).resolve().parent
MODEL = "554533e75f1a2ba4ceac2878bda647a13cb99602a097651f26e0550a893ca908"
ADAPTER = "489a5b9958416b3e3196ca9c31bfc206123cbdc3af3108331e326df1b02d0c00"


def read(file: Path, digest: str) -> str:
    data = file.read_bytes()
    if sha256(data).hexdigest() != digest:
        raise ValueError("Unexpected source for " + file.name)
    return data.decode()


def lift(source: str) -> str:
    """Change input access only. Returned slices still use the Aeneas representation."""
    body = source.split("namespace RustRoster\n", 1)[1].rsplit("end RustRoster", 1)[0]
    body = re.sub(r"\((proof|statement|bytes) : Slice Std\.U8\)", r"(\1 : Input)", body)
    body = body.replace("Slice.index_usize ", "Input.read ")
    body = re.sub(r"Slice.len (statement|proof)\b", r"Slice.len \1.slice", body)
    body = body.replace("core.slice.Slice.split_at proof used",
                        "core.slice.Slice.split_at proof.slice used")
    body = body.replace("@[rust_loop]\n", "")
    lifted = ("-- Begin mechanically lifted operations.\n" + body +
              "\n-- End mechanically lifted operations.")
    template = (HERE / "LookupView.lean.in").read_text()
    return template.replace("-- Lift RustRoster here.", lifted)


def driver(adapter: str) -> str:
    """Use the same failure handling and byte reconstruction as RunAdmission."""
    run = adapter.replace("import Pilot", "import LookupView")
    run = run[:run.index("/-!")] + run[run.index("open Aeneas.Std"):]
    return run.replace("RustPilot.executeParts ", "LookupView.regions ").replace(
        "RustPilot.execute ", "LookupView.offset ")


def derive(work: Path, out: Path) -> None:
    source = read(work / "rust/RustRoster.lean", MODEL)
    adapter = read(work / "joint/RunAdmission.lean", ADAPTER)
    out.mkdir(parents=True, exist_ok=False)
    (out / "LookupView.lean").write_text(lift(source))
    (out / "RunView.lean").write_text(driver(adapter))
    shutil.copyfile(HERE / "ViewAudit.lean", out / "ViewAudit.lean")
