"""Select the numeric parts of the two Rust chain dispatches.

This is an explicit abstraction boundary. The pure observation below keeps
the original expressions for parameters, offsets, grid size and the two
calls. The Metal API, pointer identity and command execution are omitted.
"""
import json
import os
from pathlib import Path
import sys
import textwrap
import tomllib


HERE = Path(__file__).resolve().parent
RUST = HERE.parent / "rust"
SOURCE = HERE.parents[1] / "engine/metal/src/lib.rs"
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402


def render(lib: Path) -> str:
    lines = lib.read_text().splitlines()

    def take(start: int, end: int) -> str:
        return textwrap.dedent("\n".join(lines[start - 1:end])).strip()

    def part(n: int, before: str, after: str) -> str:
        line = lines[n - 1].strip()
        if not (line.startswith(before) and line.endswith(after)):
            raise ValueError(f"Unexpected Rust at {lib}:{n}")
        return line[len(before):-len(after)]

    input_offset = part(244, "encoder.set_buffer(0, Some(input), ", ");")
    output_offset = part(245, "encoder.set_buffer(1, Some(output), ", ");")
    threads = part(250, "MTLSize::new(", ", 1, 1),")
    params = textwrap.indent(take(226, 230), " " * 8)
    leaves = part(342, "let command = ", "(")
    args = textwrap.indent(take(343, 350), " " * 12)
    parent = " ".join(take(392, 393).removeprefix("let command = ").removesuffix("?;").split())
    return f"""// Generated numeric observation of crosslink-metal's chain dispatches.
#![allow(dead_code)]
{take(24, 32)}

{take(155, 160)}

type Buffer = u64;
struct Context;
pub struct Tree {{
    ctx: Context,
    leaf: Leaf,
    buffers: [Buffer; 2],
}}

// Here a command is only a record of its numerical arguments.
pub struct CommandBuffer {{
    input: Buffer,
    input_offset: u64,
    output: Buffer,
    output_offset: u64,
    cv: [u32; 8],
    params: Params,
    threads: u64,
}}

impl Context {{
{textwrap.indent(take(215, 225).replace("Option<CommandBuffer>", "CommandBuffer"), " " * 4)}
{params}
        CommandBuffer {{
            input: *input,
            input_offset: {input_offset},
            output: *output,
            output_offset: {output_offset},
            cv,
            params,
            threads: {threads},
        }}
    }}
}}

impl Tree {{
    pub fn leaves(&self, input: &Buffer, offset: usize, first: usize, n: usize) -> CommandBuffer {{
        {leaves}(
{args}
        )
    }}

    pub fn parents(&self, node_cv: [u32; 8], nodes: usize) -> CommandBuffer {{
        {parent}
    }}
}}
"""


def check(work: Path) -> None:
    """Regenerate the selected Rust expressions and the full translation."""
    if not work.is_absolute():
        raise SystemExit("Use a new absolute work directory")
    work.mkdir()
    os.chdir(RUST)
    profile = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(profile, work, False)
    check_backend(profile["pins"])
    os.chdir(work)
    Path("launch.rs").write_text(render(SOURCE))
    require(Path("launch.rs").read_bytes() == (HERE / "launch.rs").read_bytes(),
            "The dispatch projection changed")
    flags = profile["flags"]
    args = ["--crate-type", "lib", "--crate-name", "launch", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "launch.rs"]
    require(output("rustc", *args, "--emit=dep-info=-") == "launch.rs:",
            "Unexpected Rust source or build-time environment dependency")
    run("charon", "rustc", *flags["charon"], "--dest-file", "launch.llbc", "--", *args)
    lean = [a if a != "RustRoster" else "Launch" for a in flags["aeneas"]]
    run("aeneas", *lean, "-dest", ".", "launch.llbc")
    run("diff", "-u", HERE / "Launch.lean", "Launch.lean")
    evidence = {
        "scope": "Numeric projection only, no Metal execution",
        "rust": args,
        "charon": flags["charon"],
        "aeneas": lean,
        "profile_sha256": digest(RUST / "extraction.toml"),
        "lib_rs": digest(SOURCE),
        "launch_rs": digest("launch.rs"),
        "model": digest("Launch.lean"),
    }
    Path("projection.json").write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    print("Projection evidence SHA-256", digest("projection.json"))


if __name__ == "__main__":
    check(Path(sys.argv[1]))
