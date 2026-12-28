"""Local, serial property checks. Always report failures, optionally propagate a failing exit."""

import argparse
from datetime import datetime, timezone
from graphlib import TopologicalSorter
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

try:
    import tomllib
except ModuleNotFoundError:
    sys.exit("Verification requires Python 3.11 or newer (tomllib).")


ROOT = Path(__file__).resolve().parents[2]
ZEBRA = ROOT / "zebra-crosslink"
REPORTS = ROOT / "formal/reports"
FINALITY_RULES = {
    "FC-S019": "S2",
    "FC-S008": "B1", "FC-S009": "B2", "FC-S010": "B3", "FC-S011": "B4", "FC-S012": "R1",
    "FC-S013": "L4", "FC-S014": "C1", "FC-S015": "C4", "FC-S016": "C3", "FC-S017": "C2", "FC-S018": "S1",
    "FC-S001": "F1", "FC-S002": "F2", "FC-S003": "L1", "FC-S004": "L2", "FC-S005": "L3",
}
FORK_RULES = {**FINALITY_RULES, "FC-S006": "Decision"}
CHOICE_RULES = {f"TL-S{n:03}": n for n in (2, 3, 4, 7, 8, 12)}
TIMING_RULES = {f"TL-S{n:03}": n for n in (0, 1, 5, 6, 9, 10)}
NUMBERED_RUNNERS = CHOICE_RULES | TIMING_RULES
ZIP_RULES = {**FINALITY_RULES, "TL-S011": "TL11", "TL-V001": "Votes",
             **{key: f"TL{n}" for key, n in NUMBERED_RUNNERS.items()}}
SIGNING = {
    "P-026": (
        ("fast", "Vote pairs and checkpoint boundaries", "--model-only"),
        ("medium", "105 signing and recovery histories", "--engine-only"),
        ("extensive", "Ten signing faults and missing probes", "--controls-only"),
    ),
    "P-068": (
        ("fast", "Four-event histories against a stop and restore monitor", "--model-only"),
        ("medium", "60 failed writes with both storage outcomes", "--engine-only"),
        ("extensive", "Signing or sending after failure and missing probes", "--controls-only"),
    ),
}
TENDERLINK = {
    **SIGNING,
    "P-121": (
        ("fast", "Typed header validity and snapshot context", "--model-only"),
        ("medium", "Node verdicts around one snapshot delivery", "--node-only"),
        ("medium", "Carried header work for ten historical mainnet blocks", "--mainnet-pow-vectors"),
        ("medium", "Raw host refusal and snapshot request boundary", "--host-only"),
        ("medium", "Intrinsic refusal before unresolved parent certificate", "--parent-node-only"),
        ("medium", "Unsupported version before parent context", "--version-node-only"),
        ("medium", "Unscheduled slash fork before parent context", "--slashfork-node-only"),
        ("medium", "Scheduled activation before parent context", "--activation-node-only"),
        ("medium", "Scheduled activation compared with resident parent", "--parent-bound-host-only"),
        ("medium", "PoW citation before and after the decided activation bound", "--citation-bound-host-only"),
        ("medium", "Greatest scheduled activation before parent context", "--scheduled-maximum-node-only"),
        ("medium", "Inherited inclusion bound after parent certificate resolution", "--inclusion-node-only"),
        ("medium", "Exact header count before parent context on both boundaries", "--header-count-node-only"),
        ("medium", "Broken header linkage before parent context", "--linkage-node-only"),
        ("extensive", "Monotone inclusion bounds on finite canonical schedules", "--lean-only"),
        ("extensive", "Incomplete and misleading evidence controls", "--controls-only"),
    ),
    "FC-S021": (
        ("fast", "Bounded PoW and BFT history rules", "--model-only"),
        ("medium", "Active node histories, forks, restart and templates", "--node-only"),
        ("extensive", "Root, signature digest and header mutations", "--controls-only"),
    ),
    "FC-S020": (
        ("fast", "Citation lookup on sibling blocks and a repeated run", "--model-only"),
        ("medium", "Exact citations across reorgs, restart, staking and wallet reads", "--node-only"),
        ("extensive", "Unavailable inputs, substitutions and two independent root calculations", "--controls-only"),
    ),
    "SYNC-S001": (
        ("fast", "Partial and complete replay with and without a B4 stop", "--model-only"),
        ("medium", "Decision repair, reuse and rejection on disk", "--storage-only"),
        ("medium", "Native fixed-target archive transfer and receiver reconstruction", "--native-only"),
        ("extensive", "Four node restart scenarios and six faults", "--node-only"),
        ("extensive", "Native feedback recorder on, off and open-failure", "--native-recording-only"),
        ("extensive", "Finite archive and live recovery under retained offers and recurring service", "--lean-only"),
        ("extensive", "Native archive to live engine handover over authenticated STP", "--native-handover-only"),
        ("extensive", "Native continuation after receiver reopen and archive append", "--native-continuation-only"),
    ),
    "P-072": (
        ("fast", "Slot assignments and delayed decisions", "--model-only"),
        ("medium", "Four Zebra allocation and reference replays", "--node-only"),
        ("extensive", "Tenderlink allocations, recovery and corruptions", "--engine-only"),
    ),
    "P-067": (
        ("fast", "Image, journal and payload combinations", "--model-only"),
        ("medium", "14 checkpoint file fixtures", "--storage-only"),
        ("extensive", "Four incorrect outcomes and missing observations", "--controls-only"),
    ),
    "P-066": (
        ("fast", "Crashes during two-region journal replacement", "--model-only"),
        ("medium", "Zebra checkpoint recoveries after simulated crashes", "--storage-only"),
        ("extensive", "Lost or mixed checkpoints and missing observations", "--controls-only"),
    ),
    **{key: (
        ("fast", "Bounded height, round and timer cases", "--model-only"),
        ("medium", "Zebra round and clock observations", "--node-only"),
        (("extensive", "Imported decisions and roster changes", "--imports-only") if n == 0 else
         ("extensive", "Engine clocks, signatures and counterexamples", "--engine-only")),
    ) for key, n in TIMING_RULES.items()},
    **dict.fromkeys(CHOICE_RULES, (
        ("fast", "Bounded choices and counterfactual outcomes", "--model-only"),
        ("medium", "Zebra voting and decision traces", "--node-only"),
        ("extensive", "Engine choices, missing outputs and trace mutations", "--engine-only"),
    )),
    "TL-S011": (
        ("fast", "Weighted jumps and witnesses", "--model-only"),
        ("medium", "Four Zebra round-jump replays", "--node-only"),
        ("extensive", "Tenderlink round jumps and corruptions", "--engine-only"),
    ),
    "TL-V001": (
        ("fast", "P-071 table bound, vote replacement and quorum boundaries", "--model-only"),
        ("medium", "Four Zebra tally replays", "--node-only"),
        ("extensive", "Tenderlink engine replays and corruptions", "--engine-only"),
    ),
    "TL-A001": (
        ("fast", "Three-round agreement and fault boundaries", "--model-only"),
        ("medium", "Three-engine signing histories and five counterexamples", "--engine-only"),
        ("extensive", "Lean replay of signed choices and seven invalid histories", "--lean-only"),
    ),
    "TL-L001": (
        ("fast", "Catch-up under fair service", "--model-only"),
        ("medium", "Two guided endpoints under loss and delay", "--engine-only"),
        ("extensive", "Service, evidence and clock counterexamples", "--controls-only"),
    ),
}
HISTORY_SCENES = (
    "pointer_histories_across_reorg_and_restart",
    "pointer_histories_genesis_proposal_and_skip",
    "pointer_histories_repeat_the_parents_certificate",
)
CITATION_SCENES = (
    "pointer_histories_across_reorg_and_restart",
    "wallet_views_across_reorg",
    "withdrawal_uses_its_own_parent",
    "bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back",
)
PYTHON = [sys.executable, "-B"]
# Match other builds' Cargo profile to reuse their artifacts.
PROFILE = os.environ.get("FORMAL_CARGO_PROFILE")


def cargo(command, *arguments, cwd=ZEBRA):
    """A Cargo command line. A workspace that lacks the chosen profile builds with release."""
    flags = []
    if PROFILE:
        named = f"[profile.{PROFILE}]" in (cwd / "Cargo.toml").read_text(encoding="utf-8")
        flags = ["--profile", PROFILE] if named else ["--release"]
    arguments = [command, "--locked", *flags, *arguments]
    if os.environ.get("FORMAL_CANONICAL_TARGETS") == "1":
        return [*PYTHON, str(ROOT / "formal/tools/cargo_exec.py"), *arguments]
    return ["cargo", *arguments]


def java_env(directory, source=None):
    """Keep TLC's extracted standard modules out of other JVMs' cleanup paths."""
    env = dict(os.environ if source is None else source)
    path = str(Path(directory).resolve())
    quote = '"' if '"' not in path else "'"
    if quote in path:
        raise ValueError("Java temporary directory cannot contain both quote characters")
    option = f"-Djava.io.tmpdir={quote}{path}{quote}"
    for key in ("JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS"):
        if key == "JAVA_TOOL_OPTIONS" or key in env:
            env[key] = f"{env.get(key, '')} {option}".strip()
    return env


def tlc_version(log):
    return next((line for line in log.splitlines() if line.startswith("TLC2 Version ")), "unknown")


def node_binary():
    name = "zebrad.exe" if sys.platform == "win32" else "zebrad"
    return ZEBRA / "target" / (PROFILE or "debug") / name


def needs_cargo(tier, property_id):
    if property_id in SIGNING or property_id in ("P-066", "P-067", "SYNC-S001"):
        return tier != "fast"
    if property_id in TENDERLINK:
        return any(tier in ("all", t) and flag in ("--engine-only", "--node-only", "--lean-only", "--imports-only")
                   for t, _, flag in TENDERLINK[property_id])
    if property_id == "FC-S006":
        return tier != "fast"
    if FORK_RULES.get(property_id) in ("S1", "S2", "C1", "C2", "C3", "C4", "L2", "L3", "L4", "Decision", "B1", "B2", "B3", "B4", "R1"):
        return tier in ("medium", "all")
    return property_id == "NET-S001" or tier != "fast"


def needs_lean(tier, property_id):
    return any(tier in ("all", t) and flag == "--lean-only"
               for t, _, flag in TENDERLINK.get(property_id, ()))


def prerequisites(tier, property_id="NET-S001"):
    """Collect setup failures before creating a run directory or invoking any tests."""
    errors = []
    seed = property_id == "NET-S001"
    regtest = seed and tier in ("medium", "all")
    required = {
        "git": "Git",
        "tlc": "TLA+ model checker (tested with TLC 2.19, Nix package tlaplus)",
    }
    needs_rust = needs_cargo(tier, property_id)
    if needs_rust:
        required.update(cargo="Rust toolchain", rustc="Rust compiler")
    if needs_lean(tier, property_id):
        required["lean"] = "Lean 4, tested with 4.35.0"
    # Windows has no network namespace: there the two nodes run on the host network.
    if regtest and sys.platform != "win32":
        if sys.platform != "linux":
            errors.append("The two-node regtest requires Linux user and network namespaces.")
        required.update(unshare="util-linux", ip="iproute2")
    missing = {tool for tool in required if not shutil.which(tool)}
    for tool, package in required.items():
        if tool in missing:
            errors.append(f"Missing {tool} on PATH ({package}).")

    def probe(command, cwd=ROOT):
        if command[0] in missing:
            return
        try:
            # Windows starts a script such as tlc.cmd only by its full path.
            located = [shutil.which(command[0]), *command[1:]]
            result = subprocess.run(located, cwd=cwd, stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, text=True, errors="replace",
                                    timeout=10)
        except (OSError, subprocess.TimeoutExpired) as exc:
            errors.append(f"{command[0]} could not run ({exc}).")
            return
        if command[0] == "tlc":
            # TLC 2.19 returns 1 for help. Check its output, including Java startup.
            if "TLC" in result.stdout and "-config" in result.stdout:
                return
        elif result.returncode == 0:
            return
        detail = result.stdout.strip() or f"exit status {result.returncode}"
        errors.append(f"{' '.join(command)} failed in {cwd} ({detail[:400]}).")

    probe(["git", "rev-parse", "--verify", "HEAD"])
    probe(["tlc", "-help"])
    if "lean" in required:
        probe(["lean", "--version"], ROOT / "tenderlink/formal")
    if not needs_rust:
        return errors
    probe(["cargo", "--version"])
    if property_id in SIGNING or (property_id == "P-072" and tier == "extensive"):
        probe(["cargo", "--version"], ROOT / "tenderlink")
        probe(["rustc", "--version"], ROOT / "tenderlink")
        return errors
    # rustup can select a different toolchain in the Zebra workspace.
    probe(["cargo", "--version"], ZEBRA)
    probe(["rustc", "--version"], ZEBRA)
    if property_id in ("P-066", "P-067"):
        return errors
    if property_id in TENDERLINK:
        probe(["cargo", "--version"], ROOT / "tenderlink")
        probe(["rustc", "--version"], ROOT / "tenderlink")
    if property_id == "TL-A001" or (not seed and tier == "extensive" and property_id not in TENDERLINK):
        return errors
    try:
        with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as sock:
            sock.bind(("::1", 0))
    except OSError as exc:
        errors.append(f"IPv6 UDP loopback is unavailable ({exc}).")
    if regtest and sys.platform == "linux" and not missing.intersection({"ip", "unshare"}):
        probe(["unshare", "--user", "--map-root-user", "--net", "--", "ip", "-json", "link", "show"])
    return errors


def property_file(entry, name):
    directory = (ROOT / entry["directory"]).resolve()
    target = (directory / name).resolve()
    if Path(name).is_absolute() or not target.is_relative_to(directory):
        raise ValueError(f"{entry['id']} path must be inside the property directory: {name}")
    if not target.is_file():
        raise FileNotFoundError(f"{entry['id']} missing file: {name}")
    return target


def uncomment(source):
    """Keep line numbers when ignoring TLA+ line and block comments."""
    return re.sub(r"\\\*[^\n]*|\(\*.*?\*\)", lambda m: "\n" * m[0].count("\n"), source, flags=re.S)


def declarations(source):
    """Locate top-level TLA+ operators by name. TLC checks the language itself."""
    lines = {}
    for number, line in enumerate(uncomment(source).splitlines(), 1):
        match = re.match(r"^(\w+)\s*(?:\([^)]*\))?\s*==", line)
        if match:
            lines[match[1]] = number
    return lines


def review_spec(entry):
    """Resolve the named pass conditions to source lines in the review file."""
    key = entry["id"]
    review = entry.get("human_review")
    if not isinstance(review, dict) or not isinstance(review.get("spec"), str):
        raise ValueError(f"{key} requires [property.human_review] with a spec path")
    target = (ROOT / review["spec"]).resolve()
    if Path(review["spec"]).is_absolute() or not target.is_relative_to(ROOT):
        raise ValueError(f"{key} review spec must be repository-relative")
    if target.suffix != ".tla":
        raise ValueError(f"{key} unsupported specification language: {target.suffix}")
    source = target.read_text(encoding="utf-8")
    lines = declarations(source)
    names = set()
    for group in ("statements", "definitions"):
        items = review.get(group)
        if not isinstance(items, list) or (group == "statements" and not items):
            raise ValueError(f"{key} invalid human_review.{group}")
        for name in items:
            if not isinstance(name, str) or name not in lines or name in names:
                raise ValueError(f"{key} missing or duplicate review reference: {name}")
            names.add(name)
    review["lines"] = {name: lines[name] for name in sorted(names)}
    review["sha256"] = hashlib.sha256(source.encode()).hexdigest()
    return target, lines


def definition(source, name):
    """Extract one top-level operator from the registry's TLA+ modules."""
    start = declarations(source)[name]
    lines = source.splitlines()
    end = start
    for line in lines[start:]:
        if line and not line[0].isspace():
            break
        end += 1
    code = "\n".join(lines[start-1:end]).rstrip()
    return start, start + code.count("\n"), code


def operator_body(source, name):
    return uncomment(definition(source, name)[2]).split("==", 1)[1]


def draft_line(name, draft):
    """Tenderlink numbers its algorithm steps separately from the Trailing Finality rules."""
    prefix = "**" + name[2:] + "." if name.startswith("TL") else "Rule " + name + "."
    if name == "Votes":
        prefix = "## Equivocation"
    lines = [i for i, line in enumerate(draft.splitlines(), 1) if line.startswith(prefix)]
    if len(lines) != 1:
        raise ValueError(f"expected one Rule {name} in the draft ZIP")
    return lines[0]


def review_rule(entry, assumptions):
    """Check the link from a ZIP rule to both independent TLC observations."""
    rule = entry["rule"]
    key = entry["id"]
    name = rule["id"]
    if name != ZIP_RULES.get(key):
        raise ValueError(f"{key} wrong rule ID: {name}")
    if rule["kind"] not in {"invariant", "transition", "implementation_requirement",
                           "derived_invariant", "definition", "validity_condition", "liveness"}:
        raise ValueError(f"{name} unknown rule kind")
    for field in ("depends_on", "assumes"):
        refs = rule[field]
        if (not isinstance(refs, list) or not all(isinstance(x, str) for x in refs)
                or len(set(refs)) != len(refs)):
            raise ValueError(f"{name} invalid or duplicate {field}")
    for ref in rule["assumes"]:
        if not isinstance(assumptions.get(ref), str) or not assumptions[ref].strip():
            raise ValueError(f"{name} unknown assumption: {ref}")
    entry["assumptions"] = [assumptions[ref] for ref in rule["assumes"]] + entry["assumptions"]

    draft = (ROOT / entry["artifacts"]["Draft ZIP"]).read_text(encoding="utf-8")
    draft_line(name, draft)

    review = entry["human_review"]
    spec = ROOT / review["spec"]
    source = spec.read_text(encoding="utf-8")
    # Verify that the reviewer sees the full closure of supporting definitions.
    operators = set(declarations(source))
    used = set()
    pending = set(review["statements"])
    while pending:
        op = pending.pop()
        used.add(op)
        referenced = operators.intersection(re.findall(r"\b\w+\b", operator_body(source, op)))
        pending.update(referenced - used)
    used.difference_update(review["statements"])
    if used != set(review["definitions"]):
        raise ValueError(f"{name} expected review definitions {sorted(used)}")

    for group, observation in (("model", name), ("writer", "Observed" + name)):
        evidence = entry["correspondence"][group]
        path = property_file(entry, evidence["model"])
        model = uncomment(path.read_text(encoding="utf-8"))
        if not re.search(r"^EXTENDS[ \t]+[^\n]*\b" + re.escape(spec.stem) + r"\b", model, re.M):
            raise ValueError(f"{name} {path.name} must extend {spec.stem}")
        body = "\n".join(operator_body(model, c["invariant"]) for c in evidence["claims"]
                         if "invariant" in c)
        for statement in review["statements"]:
            if not re.search(r"\b" + re.escape(statement) + r"\s*\(", body):
                raise ValueError(f"{name} {observation} must call {statement}")


def rule_order(properties):
    """Review prerequisites first. Dependencies are not proof certificates."""
    rules = {p["rule"]["id"]: p for p in properties.values() if "rule" in p}
    graph = {name: p["rule"]["depends_on"] for name, p in rules.items()}
    for name, refs in graph.items():
        missing = set(refs) - rules.keys()
        if missing:
            raise ValueError(f"{name} unknown rule dependencies: {sorted(missing)}")
    return [rules[name] for name in TopologicalSorter(graph).static_order()]


def configured_checks(config):
    """Read the project's single-line and multiline TLC safety and temporal checks."""
    text = uncomment(config.read_text(encoding="utf-8"))
    names = set()
    active = None
    for line in text.splitlines():
        tokens = line.split()
        if not tokens:
            continue
        if tokens[0] in ("INVARIANT", "INVARIANTS"):
            active = "invariant"
            tokens = tokens[1:]
        elif tokens[0] in ("PROPERTY", "PROPERTIES"):
            active = "temporal"
            tokens = tokens[1:]
        elif tokens[0] in ("INIT", "NEXT", "SPECIFICATION", "CONSTANT", "CONSTANTS",
                            "CONSTRAINT", "CONSTRAINTS",
                            "CHECK_DEADLOCK", "SYMMETRY", "VIEW", "ALIAS"):
            active = None
        if active:
            names.update((active, name) for name in tokens)
    return names


def references(text, symbol):
    return list(re.finditer(r"\b(?:fn|def|theorem)\s+" + re.escape(symbol) + r"\b", text))


def review_evidence(entry, claim):
    cid = claim["id"]
    for ref in claim.get("inspect", []):
        artifact, _, symbol = ref.partition("#")
        if artifact not in entry["artifacts"]:
            raise ValueError(f"{cid} unknown artifact: {artifact}")
        path = ROOT / entry["artifacts"][artifact]
        if symbol:
            matches = references(path.read_text(encoding="utf-8"), symbol)
            if len(matches) != 1:
                raise ValueError(f"{cid} missing function or ambiguous definition: {ref}")


def review_correspondence(entry, shared_configs=None):
    key = entry["id"]
    groups = entry.get("correspondence")
    if not isinstance(groups, dict) or not groups:
        raise ValueError(f"{key} needs correspondence claims")
    ids, covered = set(), set()
    for name, group in groups.items():
        label = f"{key}.{name}"
        claims = group.get("claims")
        if not isinstance(claims, list) or not claims:
            raise ValueError(f"{label} needs claims")
        expected = set()
        for claim in claims:
            cid = claim.get("id", "")
            if not re.fullmatch(re.escape(key) + r"-C[0-9]+", cid) or cid in ids:
                raise ValueError(f"{label} invalid or duplicate claim ID: {cid}")
            ids.add(cid)
            if claim.get("kind") not in {"behaviour", "consistency", "coverage", "manual"}:
                raise ValueError(f"{cid} unknown claim kind")
            if not claim.get("claim", "").strip():
                raise ValueError(f"{cid} needs a claim")
            review_evidence(entry, claim)
            checks = [(field, claim[field]) for field in ("invariant", "temporal") if field in claim]
            if claim.get("kind") == "manual":
                if checks or not claim.get("inspect"):
                    raise ValueError(f"{cid} manual review needs evidence and no TLC check")
                continue
            if (len(checks) != 1 or not isinstance(checks[0][1], str) or not checks[0][1]
                    or checks[0] in expected):
                raise ValueError(f"{cid} missing or duplicate TLC check: {checks}")
            expected.add(checks[0])
        if expected:
            model = property_file(entry, group["model"])
            spec = property_file(entry, group.get("spec", group["model"]))
            if spec != model and not re.search(r"^EXTENDS\s+.*\b" + re.escape(spec.stem) + r"\b",
                                               uncomment(model.read_text(encoding="utf-8")), re.M):
                raise ValueError(f"{label} {model.name} must extend {spec.stem}")
            missing = {n for _, n in expected} - declarations(spec.read_text(encoding="utf-8")).keys()
            if missing:
                raise ValueError(f"{label} missing statements in {spec.name}: {sorted(missing)}")
            if not group.get("configs"):
                raise ValueError(f"{label} needs a TLC configuration")
        for config in group.get("configs", []):
            path = property_file(entry, config)
            actual = configured_checks(path)
            if expected != actual:
                raise ValueError(f"{label} {config} disabled {sorted(expected - actual)}, "
                                 f"unlisted {sorted(actual - expected)}")
            covered.add(path)
    if shared_configs is not None:
        shared_configs.update(covered)
    else:
        check_config_coverage(entry, covered)


def check_config_coverage(entry, covered):
    key = entry["id"]
    for config in (ROOT / entry["directory"]).rglob("*.cfg"):
        if config.resolve() not in covered and configured_checks(config):
            raise ValueError(f"{key} unlisted TLC configuration: {config}")


def registry():
    db = tomllib.loads((ROOT / "formal/properties.toml").read_text(encoding="utf-8"))
    properties = {}
    configs = {}
    unlisted = {}
    for entry in db["property"]:
        key = entry["id"]
        if key in properties:
            raise ValueError(f"duplicate property {key}")
        for path in [entry["directory"], *entry["artifacts"].values()]:
            if Path(path).is_absolute() or not (ROOT / path).resolve().is_relative_to(ROOT):
                raise ValueError(f"path must be repository-relative: {path}")
            if not (ROOT / path).exists():
                raise FileNotFoundError(path)
        spec, lines = review_spec(entry)
        for obligation in entry.get("obligations", []):
            if "predicate" in obligation and obligation["predicate"] not in entry["human_review"]["statements"]:
                raise ValueError(f"{key} unreviewed obligation predicate: {obligation['predicate']}")
        unlisted.setdefault(spec, set(lines)).difference_update(entry["human_review"]["lines"])
        review_correspondence(entry, configs.setdefault(entry["directory"], set()))
        if key in FORK_RULES:
            rule = FORK_RULES[key]
            for group, expected in (("model", rule), ("writer", "Observed" + rule)):
                claims = entry["correspondence"][group]["claims"]
                if {c["invariant"] for c in claims if "invariant" in c} != {expected}:
                    raise ValueError(f"{key} must check {expected}")
        if "rule" in entry:
            review_rule(entry, db["assumption"])
        elif key in ZIP_RULES:
            raise ValueError(f"{key} missing [property.rule]")
        properties[key] = entry
    for spec, missing in unlisted.items():
        if missing:
            raise ValueError(f"{spec} unlisted spec definitions: {sorted(missing)}")
    missing = (ZIP_RULES.keys() | TENDERLINK.keys()) - properties.keys()
    if missing:
        raise ValueError(f"missing properties: {sorted(missing)}")
    rule_order(properties)
    for entry in properties.values():
        if "depends_on" in entry:
            refs = entry["depends_on"]
            if ("rule" in entry or not isinstance(refs, list) or not refs
                    or not all(ref in ZIP_RULES.values() for ref in refs)
                    or len(refs) != len(set(refs))):
                raise ValueError(f"{entry['id']} invalid dependencies on ZIP rules")
    # Properties sharing a model directory own distinct TLC configurations.
    for entry in properties.values():
        check_config_coverage(entry, configs[entry["directory"]])
    return properties


def version(*cmd, cwd=None, timeout=None):
    return subprocess.check_output(cmd, cwd=ROOT if cwd is None else cwd,
                                   text=True, timeout=timeout, stderr=subprocess.STDOUT).strip()


def rust_tool_contexts():
    """Snapshot tool resolution by directory, not the compiler of cached artifacts."""
    contexts = []
    for directory in (ROOT, ZEBRA, ROOT / "tenderlink"):
        context = dict(cwd=str(directory.relative_to(ROOT)))
        for tool in ("cargo", "rustc"):
            try:
                context[tool] = dict(version=version(tool, "--version", cwd=directory, timeout=10))
            except (OSError, subprocess.SubprocessError) as error:
                # An unused workspace's missing toolchain must not fail this run.
                detail = getattr(error, "output", None) or str(error)
                context[tool] = dict(unavailable=str(detail)[:400])
        contexts.append(context)
    return dict(requested_toolchain=os.environ.get("RUSTUP_TOOLCHAIN"), contexts=contexts)


def rust_tests_passed(log, required=(), *, allow_selection=False):
    """Require executed libtest successes and a complete, consistent summary."""
    required = set(required)
    starts = re.findall(r"^running (\d+) tests?\r?$", log, re.MULTILINE)
    summaries = re.findall(
        r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; "
        r"(\d+) measured; (\d+) filtered out; finished in [^\r\n]+\r?$",
        log, re.MULTILINE)
    results = re.findall(r"^test (\S+)(?: - should panic)? \.\.\. ([^\r\n]+)\r?$", log, re.MULTILINE)
    if (not required and not allow_selection) or len(starts) != 1 or len(summaries) != 1:
        return False
    status, passed, failed, ignored, measured, filtered = summaries[0]
    passed, failed, ignored, measured, filtered = map(int, (passed, failed, ignored, measured, filtered))
    names = [name for name, outcome in results if outcome == "ok"]
    skipped = [name for name, outcome in results if outcome == "ignored" or outcome.startswith("ignored, ")]
    return (status == "ok" and passed > 0 and failed == measured == 0
            and (allow_selection or ignored == filtered == 0)
            and int(starts[0]) == passed + ignored == len(results)
            and passed == len(names) and ignored == len(skipped)
            and len(results) == len(set(name for name, _ in results))
            and required <= set(names))


def python_tests_passed(log):
    """Require a successful summary with evidence of an unskipped unittest method.

    Skipped subtests can make summary counts ambiguous; reject those conservatively.
    """
    runs = re.findall(r"^Ran (\d+) tests? in [^\r\n]+\r?$", log, re.MULTILINE)
    successes = re.findall(r"^OK(?: \(([^\r\n()]+)\))?\r?$", log, re.MULTILINE)
    if len(runs) != 1 or len(successes) != 1:
        return False
    counts = {}
    for option in successes[0].split(", ") if successes[0] else ():
        match = re.fullmatch(r"(skipped|expected failures)=(\d+)", option)
        if not match or match[1] in counts:
            return False
        counts[match[1]] = int(match[2])
    executed = int(runs[0]) - counts.get("skipped", 0)
    return (executed > 0 and counts.get("expected failures", 0) <= executed
            and not re.search(r"^FAILED(?: \([^\r\n]*\))?\r?$", log, re.MULTILINE))


def fingerprint():
    # HEAD alone does not identify an uncommitted worktree.
    targets = ["formal", "tenderlink/src", "tenderlink/tests", "tenderlink/formal/*.lean",
               "tenderlink/formal/check_lean.py",
               "tenderlink/Cargo.toml", "tenderlink/Cargo.lock",
               "tenderlink/rust-toolchain.toml",
               "librustzcash/zcash_primitives/src/bft.rs",
               "librustzcash/components/zcash_protocol/src/consensus.rs",
               "zebra-crosslink/zebra-chain/src/block",
               "zebra-crosslink/zebra-chain/src/parameters",
               "zebra-crosslink/network-trace", "zebra-crosslink/peer-networking",
               "zebra-crosslink/zebra-state", "zebra-crosslink/zebra-rpc", "zebra-crosslink/zebrad",
               "zebra-crosslink/Cargo.*", "zebra-crosslink/rust-toolchain.toml"]
    drafts = "crosslink_book/src/zips/draft-shieldedlabs-crosslink-"
    paths = version("git", "ls-files", "-co", "--exclude-standard", "--", *targets, drafts + "*.md")
    digest = hashlib.sha256()
    for path in sorted(paths.splitlines()):
        if (path.startswith(("formal/evidence/runs/", "formal/evidence/archive/", "formal/reports/"))
                or "__pycache__" in Path(path).parts or Path(path).suffix == ".pyc"):
            continue
        if (ROOT / path).is_file() and (path.startswith(drafts) or Path(path).suffix != ".md"):
            digest.update(path.encode() + b"\0")
            digest.update(hashlib.sha256((ROOT / path).read_bytes()).digest())
    return digest.hexdigest()


# These are private TLC inputs. Everything else, including unexpected paths
# and shared models, participates in both fingerprints.
SUITE_MODEL_EXCLUSIONS = {
    "P-121": frozenset(f"formal/consensus/wallet/traces/WalletReplay.{ext}"
                       for ext in ("tla", "cfg")),
    "FC-S018": frozenset(f"formal/consensus/tfc_validation/{module}.{ext}"
                         for module in ("Validation", "ValidationOrder",
                                        "ValidationOrderReplay", "ValidationReplay")
                         for ext in ("tla", "cfg")),
}


def suite_fingerprints(head):
    tree = subprocess.check_output(["git", "ls-tree", "-rz", head], cwd=ROOT)
    rows = [(record, record.split(b"\t", 1)[1].decode("utf-8", "surrogateescape"))
            for record in tree.split(b"\0") if record]
    return {key: hashlib.sha256(b"\0".join(record for record, path in rows
                                            if path not in excluded)).hexdigest()
            for key, excluded in SUITE_MODEL_EXCLUSIONS.items()}


def write_report(path, content):
    # Publish a complete latest report even with other invocations reading it.
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                     prefix=".", suffix=".tmp", delete=False) as handle:
        temporary = Path(handle.name)
        try:
            handle.write(content)
            handle.close()
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def new_evidence_run(root, name):
    evidence = root / "formal/evidence/runs"
    evidence.mkdir(parents=True, exist_ok=True, mode=0o700)
    return Path(tempfile.mkdtemp(prefix=f"{name}-", dir=evidence))


def execute(tier, property_id="NET-S001"):
    prop = registry()[property_id]
    out = new_evidence_run(ROOT, property_id)
    print(f"Advisory run • {out}", flush=True)
    rows = []
    report = dict(property=prop, tier=tier, checks=rows, output=str(out.relative_to(ROOT)),
                  started=datetime.now(timezone.utc).isoformat(timespec="seconds"),
                  head=version("git", "rev-parse", "HEAD"),
                  rust_tools=rust_tool_contexts() if needs_cargo(tier, property_id) else None,
                  dirty=bool(version("git", "status", "--porcelain")), digest=fingerprint(),
                  python=sys.version.split()[0], rocksdb=bool(os.getenv("ROCKSDB_LIB_DIR")))
    if property_id in SUITE_MODEL_EXCLUSIONS and not report["dirty"]:
        report["suite_digest"] = suite_fingerprints(report["head"])[property_id]
    if needs_lean(tier, property_id):
        report["lean"] = version("lean", "--version", cwd=ROOT / "tenderlink/formal")
    # The checks read and write UTF-8, whatever the system's own text encoding is.
    env = dict(os.environ, RUST_BACKTRACE="0", PYTHONUTF8="1", FORMAL_EVIDENCE_DIR=str(out))
    for key in ("FORK_TRACE", "FORK_TRACE_DECISIONS", "FIN_TRACE", "BFT_SNAPSHOT_TRACE",
                "CROSSLINK_TEST_SNAPSHOT_EVIDENCE", "CROSSLINK_TEST_LEDGER_EVIDENCE",
                "CROSSLINK_TEST_HOT_KEY_EVIDENCE",
                "BFT_FEEDBACK_TRACE", "BFT_FEEDBACK_NODE", "BFT_FEEDBACK_EXPORT", "BFT_FEEDBACK_IMPORT",
                "ANCESTRY_TRACE", "BFT_FINALITY_TRACE", "BFT_ROSTER_TRACE",
                "BLOCK_STATUS_TRACE", "CITATION_TRACE", "FP_HISTORY_TRACE", "STAKING_TRACE",
                "WALLET_TRACE", "TALLY_TRACE", "CHOICE_TRACE", "ROUND_TRACE", "SEED_TRACE", "SEED_TRACE_INDEX", "SIGNING_TRACE",
                "CHECKPOINT_TRACE", "IMAGE_VALIDATION_TRACE", "RETENTION_TRACE", "SEED_CASES", "SEED_CASE"):
        env.pop(key, None)

    def run(group, label, cmd, cwd=ZEBRA, extra=None, require=None):
        logfile = out / f"{len(rows) + 1:02}.log"
        start = time.monotonic()
        print(f"{group}  {label}", flush=True)
        with tempfile.TemporaryDirectory(prefix="java-", dir=out) as java_tmp, logfile.open("w") as log:
            try:
                process = subprocess.run(cmd, cwd=cwd, env=java_env(java_tmp, env | (extra or {})), stdout=log,
                                         stderr=subprocess.STDOUT, timeout=1800)
                ok = process.returncode == 0
            except (OSError, subprocess.TimeoutExpired) as error:
                log.write(str(error))
                ok = False
        if require:
            text = logfile.read_text(errors="replace")
            ok = ok and (require(text) if callable(require) else require in text)
        elapsed = round(time.monotonic() - start, 3)
        print(f"  {'PASS' if ok else 'FAIL'}  {elapsed:.3f}s  {logfile.name}", flush=True)
        rows.append(dict(group=group, name=label, seconds=elapsed, ok=ok, log=logfile.name))
        return ok

    start = time.monotonic()
    run_checks(prop, tier, run, out, rows, report)

    report["seconds"] = round(time.monotonic() - start, 3)
    observed = [(row["group"], row["name"]) for row in rows]
    report["passed"] = all(row["ok"] for row in rows) and observed == planned_checks(prop, tier)
    report["stable"] = (report["digest"] == fingerprint()
                        and report["head"] == version("git", "rev-parse", "HEAD")
                        and report["dirty"] == bool(version("git", "status", "--porcelain")))
    content = json.dumps(report, indent=2) + "\n"
    (out / "results.json").write_text(content)
    write_report(REPORTS / "results.json", content)
    write_report(REPORTS / f"{property_id}.json", content)
    print(f"{'PASS' if report['passed'] else 'FAIL'}  {report['seconds']:.3f}s  "
          f"{REPORTS / 'results.json'}")
    return report["passed"] and report["stable"]


def planned_checks(prop, tier):
    """Return the check rows a fully successful run must contain, in order."""
    rows = []

    def record(group, name, *_args, **_kwargs):
        rows.append({"group": group, "name": name, "log": f"{len(rows) + 1:02}.log"})
        return True

    run_checks(prop, tier, record, Path("formal-plan"), rows, {}, planning=True)
    return [(row["group"], row["name"]) for row in rows]


def run_checks(prop, tier, run, out, rows, report, planning=False):
    """Schedule a property run; planning records the successful path without I/O."""
    property_id = prop["id"]
    if property_id in TENDERLINK:
        select = ["--rule", str(NUMBERED_RUNNERS[property_id])] if property_id in NUMBERED_RUNNERS else []
        if property_id in SIGNING:
            select = ["--property", property_id]
        if property_id in ("TL-S011", "TL-V001"):
            select = ["--rule", ZIP_RULES[property_id]]
        for level, label, flag in TENDERLINK[property_id]:
            if tier in (level, "all"):
                script = ROOT / prop["directory"] / (
                    "history_verify.py" if property_id == "FC-S021" else "check.py")
                if property_id in ("FC-S020", "FC-S021") and flag == "--node-only":
                    scenes = HISTORY_SCENES if property_id == "FC-S021" else CITATION_SCENES
                    label_prefix = "Node history · " if property_id == "FC-S021" else "Node citations · "
                    for scene in scenes:
                        audit = ["--audit"] if property_id == "FC-S021" or scene == CITATION_SCENES[0] else []
                        run(level.capitalize(), label_prefix + scene,
                            PYTHON + [script, flag, "--scene", scene, *audit])
                elif property_id == "P-121" and flag == "--mainnet-pow-vectors":
                    case = "new_network::bft::tests::tail_pow::mainnet_carried_headers_match_historical_work"
                    run(level.capitalize(), label,
                        cargo("test", "-p", "zebra-state", "--lib", case, "--", "--exact"),
                        require=lambda log: rust_tests_passed(log, {case}, allow_selection=True))
                elif property_id == "P-121" and flag == "--citation-bound-host-only":
                    run(level.capitalize(), label,
                        PYTHON + [script, flag, "--output", out / "citation-bound"],
                        require="Six TF4 citation admissions matched the model around one decided bound")
                elif property_id == "P-121" and flag == "--parent-bound-host-only":
                    run(level.capitalize(), label,
                        PYTHON + [script, flag, "--output", out / "parent-bound"],
                        require="Three host activation bounds matched the decided parent and model")
                elif property_id == "P-121" and flag.endswith("-node-only") and flag != "--node-only":
                    family = flag.removeprefix("--").removesuffix("-node-only")
                    destination = out / ("header-linkage" if family == "linkage" else family)
                    run(level.capitalize(), label,
                        PYTHON + [script, flag, "--output", destination],
                        require="Four runtime parent-certificate verdicts match independent harness outcomes")
                elif property_id == "SYNC-S001" and flag == "--lean-only":
                    run(level.capitalize(), label, PYTHON + [script.with_name("handover.py"), flag],
                        require="Lean checked finite handover completion and both missing-premise results")
                elif property_id == "SYNC-S001" and flag in (
                        "--native-only", "--native-recording-only", "--native-continuation-only", "--native-handover-only"):
                    completion = {
                        "--native-only": "Matched",
                        "--native-handover-only": "Native live delivery verified",
                        "--native-recording-only": "Native recorder controls:",
                        "--native-continuation-only": "Native continuation recorder controls:",
                    }[flag]
                    destination = out / flag.removeprefix("--").removesuffix("-only")
                    run(level.capitalize(), label,
                        PYTHON + [script, flag, "--output", destination], require=completion)
                else:
                    run(level.capitalize(), label, PYTHON + [script, *select, flag])
    elif property_id in FORK_RULES:
        rule = FORK_RULES[property_id]
        directory = ROOT / prop["directory"]
        if tier in ("fast", "all"):
            run_fork_choice(prop, run, out, planning=planning)
        if rule == "L2":
            run_storage_checks(directory, run, out, rows, tier)
        elif rule == "L3":
            run_activation_checks(directory, run, out, rows, tier)
        elif rule == "S1":
            run_status_checks(directory, run, out, rows, tier)
        elif rule == "S2":
            run_objective_checks(directory, run, out, rows, tier, planning)
        elif rule in ("C2", "C3"):
            run_agreement_checks(directory, run, out, rows, tier, rule)
        elif rule in ("C1", "C4"):
            run_ancestry_checks(directory, run, out, rows, tier, rule)
        elif rule == "L4":
            if tier in ("extensive", "all"):
                run("Extensive", "Batch boundaries, inconsistent histories and marker mutations",
                    PYTHON + ["-m", "unittest", "-v", "test_batch"], directory / "traces", require=python_tests_passed)
        elif rule == "Decision":
            run_decision_checks(directory, run, out, rows, tier)
        elif rule in ("B2", "B3", "B4", "R1"):
            run_participation_checks(directory, run, out, rows, tier, rule)
        elif rule == "B1":
            run_snapshot_checks(directory, run, out, rows, tier, planning)
        elif tier in ("extensive", "all"):
            run("Extensive", "Detect Rust recorder faults",
                PYTHON + [directory / "mutations.py", ROOT / prop["artifacts"]["Fork recorder"],
                          out / "recorder-mutations"])
        if rule == "L1":
            run_participation_checks(directory, run, out, rows, tier, rule)
        if rule == "F2":
            boundary = directory / "traces/depth.py"
            if tier in ("fast", "all"):
                run("Fast", "Separate rollback depth from B4 evidence", PYTHON + [boundary, "--model"])
            if tier in ("medium", "all"):
                run("Medium", "Check 99 and 100 replacements with shared fin", PYTHON + [boundary, "--node"])
        if rule in ("F1", "F2", "L1", "L4") and tier in ("medium", "all"):
            captures = run_writer_checks(directory, run, out, rows, paired=rule == "L4")
            traces = directory / "traces"
            run("Medium", "Writer replay regressions",
                PYTHON + ["-m", "unittest", "-v", "test_replay"], traces, require=python_tests_passed)
            for path in captures:
                extra = ["--bft", path.with_suffix(".bft")] if rule == "L4" else []
                run("Medium", f"TLC {rule} writer replay · " + path.stem,
                    PYTHON + [traces / "replay.py", path, "--rule", rule, *extra],
                    require="Model checking completed. No error has been found.")
    else:
        run_seed(prop, run, out, report, tier, planning=planning)


def run_fork_choice(prop, run, out, planning=False):
    directory = ROOT / prop["directory"]
    group = prop["correspondence"]["model"]
    rule = FORK_RULES[prop["id"]]
    spec = ROOT / prop["human_review"]["spec"]
    if not planning:
        shutil.copyfile(spec, out / spec.name)
        for file in [group["model"], *group["configs"]]:
            shutil.copyfile(directory / file, out / Path(file).name)
    labels = {
        "Baseline": {"L2": "Check L2 across crash boundaries",
                     "S2": "Compare consensus results with different local markers",
                     "S1": "Check status on both PoW branches at every marker height",
                     "C1": "Check TFC citations along one PoW chain",
                     "C2": "Compare L1 updates with different held TFCs",
                     "C3": "Check finality across all pairs of node steps",
                     "C4": "Check PoW snapshots along one BFT chain",
                     "L4": "Compare all contiguous batches with sequential L1",
                     "R1": "Check proposal and prefix bounds across both branch switches",
                     "B2": "Check preservation over all bounded prefix steps",
                     "B3": "Check retention and missing-block requests on competing chains",
                     "B4": "Check both stop paths, write failures, restart and continued PoW",
                     "B1": "Check the newest snapshot through decisions and restarts",
                     "Decision": "Check decision independence on both branches",
                     "L3": "Check L3 through activation and reorganization"}.get(
                         rule, f"Check {rule} across all arrival orders"),
        "Roster": "Detect a roster drawn from fin",
        "Actions": "Detect action validation against fin",
        "Withdrawal": "Detect a withdrawal using the local marker",
        "Rewards": "Detect withholding rewards before local finality",
        "Early": "Detect finality before activation" if rule == "L3" else "Detect publication before storage",
        "WaitForTFC": "Detect waiting for a cited TFC at activation",
        "WrongBranch": "Detect a roster block from another chain",
        "Reset": "Detect resetting fin when the activation block changes",
        "Switch": "Detect switching to the decided branch",
        "Finalize": "Detect copying the BFT snapshot into fin",
        "Clear": "Detect losing the local marker on a decision",
        "Latest": "Detect using the newest TFC instead of the cited TFC",
        "Strict": "Detect excluding the marker itself",
        "Mixed": "Detect mixing an old branch with a newer marker",
        "Shallow": "Detect a confirmation depth one block too short",
        "CopyDecision": "Detect immediate finalization of conflicting snapshots",
        "Rank": "Detect a switch to a sibling at equal height",
        "Taller": "Detect a switch to a higher block on the other branch",
        "ClearPointer": "Detect a null pointer after a citation",
        "Repeat": "Detect a repeated snapshot after the genesis exception",
        "Regress": "Expose divergence when a citation moves backward",
        "Null": "Expose divergence when a non-null citation disappears",
        "Offer": "Detect proposing by height alone",
        "Citation": "Detect a citation beyond the fork",
        "Marker": "Detect fin advancing beyond the fork",
        "Sibling": "Detect a marker on a sibling branch",
        "Beyond": "Detect a marker beyond the decided snapshot",
        "Evict": "Detect early eviction at the reorganization limit",
        "Bond": "Detect a missing bond on the decided branch",
        "Aggregate": "Detect a missing stake aggregate",
        "SkipFetch": "Detect a missing decided-block request",
        "LateSign": "Detect a signature after the stop within one writer interval",
        "LateSend": "Detect handing off a queued vote after restart",
        "StopWaiting": "Detect treating a missing block as an irreversible conflict",
        "Premature": "Detect stopping at exactly the reorganization limit",
        "Continue": "Detect continuing after an irreversible conflict",
        "Task": "Detect a surviving Tenderlink task",
        "LostRecord": "Detect a forgotten stop at restart",
        "LosePending": "Detect losing the pending-decision warning at restart",
        "IgnoreEdge": "Detect signing at the last reversible fork after a failed stop",
        "Reopen": "Detect restarting BFT after a failed stop write",
        "Resume": "Detect accepting another decision after restart",
        "Thaw": "Detect advancing fin after the stop",
        "OldSnapshot": "Detect carrying forward an older snapshot after BFT stops",
        "BestSibling": "Detect replacing the snapshot with a sibling on the best chain",
        "Header": "Detect choosing the first carried header instead of its parent",
        "StaleTip": "Detect a stale TFC even if its snapshot repeats",
        "StaleWatch": "Detect a stale snapshot on the published tip",
        "Async": "Detect an acknowledged but unsynced write",
        "Forget": "Detect losing the stored marker on restart",
        "IgnoreError": "Detect publishing a failed write",
        "WrongHash": "Detect a notification for a sibling block",
        "ShortLimit": f"Check {rule} with a two-block reorg limit",
        "HeightOnly": "Detect selection by height without ancestry",
        "TieSwitch": "Detect replacing the incumbent on equal work",
        "FreezeBest": "Detect ignoring a winning arrival",
        "FreezeFin": "Detect ignoring a new finality candidate",
        "SideChain": "Detect finality from a losing branch",
    }
    for file in group["configs"]:
        name = Path(file).stem
        run("Fast", labels[name.removeprefix(rule)], PYTHON + [directory / "check.py", name], cwd=out)


def run_objective_checks(directory, run, out, rows, tier, planning):
    if tier in ("extensive", "all"):
        run("Extensive", "S2 comparison premises and individual output fields",
            PYTHON + ["-m", "unittest", "-v", "test_objective"], directory / "traces", require=python_tests_passed)
        run("Extensive", "S2 probe and harness correspondence controls",
            PYTHON + ["-m", "unittest", "-v", "test_consensus_probe_audit"],
            directory / "traces", require=python_tests_passed)
    for suite, label in (("s2_roster", "Roster"), ("s2_ledger", "Ledger")):
        folder = ROOT / "formal/consensus" / suite
        if tier in ("fast", "all"):
            run("Fast", f"{label} models", PYTHON + [folder / "check.py"])
        if tier in ("extensive", "all"):
            run("Extensive", f"{label} trace contracts and controls",
                PYTHON + ["-m", "unittest", "discover", "-v", "-s", "traces"], folder, require=python_tests_passed)
        if tier in ("medium", "all"):
            run("Medium", f"{label} node replay and mutations",
                PYTHON + [folder / "check.py", "--node-only"])
    hot_keys = ROOT / "formal/consensus/s2_ledger/hot_keys.py"
    for group, label, flag in (
        ("Fast", "Contextual hot-key publication rules", "--model-only"),
        ("Medium", "Hot-key admission and installed versions after earlier actions", "--node-only"),
        ("Extensive", "Contextual hot-key evidence controls", "--controls-only"),
    ):
        if tier in (group.lower(), "all"):
            run(group, label, PYTHON + [hot_keys, flag])
    if tier in ("medium", "all"):
        run("Medium", "TLC S2 paired node replay and four output mutations",
            PYTHON + [directory / "traces/objective.py", "--capture", out / "pairs"],
            require="S2 paired TFC and PoW inputs:")
        run_s2_probe_audits(directory, run, out, rows, planning)
        run_s2_hot_key_audit(directory, run, out, rows, planning)


def run_s2_probe_audits(directory, run, out, rows, planning):
    channels = ("BFT_FINALITY_TRACE", "BFT_ROSTER_TRACE", "STAKING_TRACE")
    for family, scene, probe in (
        ("roster", "crosslink_voting_roster_frozen_while_pow_advances", "BFT_ROSTER_TRACE"),
        ("staking", "crosslink_staking_actions_follow_their_branch", "STAKING_TRACE"),
        ("withdrawal", "crosslink_withdrawal_waits_for_finality", "STAKING_TRACE"),
    ):
        command = cargo("test", "-p", "zebrad", "--test", "crosslink", scene,
                        "--", "--exact", "--nocapture")
        witnesses = []
        for mode in ("on", "off", "open-failure"):
            path = out / f"{family}-audit-{mode}"
            if not planning:
                path.mkdir()
            env = {channel: str(path / channel) for channel in channels}
            env.update(CROSSLINK_TEST_TIMINGS=str(path / "timings.jsonl"),
                       CROSSLINK_TEST_RUN_ID=f"s2-{family}-trace-{mode}",
                       CROSSLINK_TEST_LEDGER_EVIDENCE="1")
            if family in ("roster", "withdrawal"):
                env["BFT_SNAPSHOT_TRACE"] = str(path / "BFT_SNAPSHOT_TRACE")
            if family == "withdrawal":
                env["CITATION_TRACE"] = str(path / "CITATION_TRACE")
            if mode == "off":
                del env[probe]
            elif mode == "open-failure":
                env[probe] = str(path / "absent-directory" / probe)
            if run("Medium", f"S2 {family} with recorder {mode}", command, extra=env, require="SET_PARAMS"):
                witnesses.extend([path, out / rows[-1]["log"]])
        if len(witnesses) == 6:
            run("Medium", f"S2 {family} probe and recorder-mode correspondence",
                PYTHON + [directory / "traces/consensus_probe_audit.py", family, *witnesses])


def run_s2_hot_key_audit(directory, run, out, rows, planning):
    case = "crosslink_hot_key_takes_effect_at_the_next_roster_snapshot"
    witnesses = []
    for mode, name in (("rejected", case), ("control", case + "_control")):
        path = out / f"hot-key-{mode}"
        if not planning:
            path.mkdir()
        env = {key: str(path / key) for key in ("BFT_ROSTER_TRACE", "BFT_FINALITY_TRACE", "BFT_SNAPSHOT_TRACE")}
        env.update(CROSSLINK_TEST_TIMINGS=str(path / "timings.jsonl"),
                   CROSSLINK_TEST_RUN_ID=f"s2-hot-key-{mode}", CROSSLINK_TEST_LEDGER_EVIDENCE="1",
                   CROSSLINK_TEST_HOT_KEY_EVIDENCE="1")
        command = cargo("test", "-p", "zebrad", "--test", "crosslink", name,
                        "--", "--exact", "--nocapture")
        if run("Medium", f"S2 installed key rotation · {mode}", command,
               extra=env, require="EXPECT_BFT_STEP"):
            witnesses.extend([path, out / rows[-1]["log"]])
    if len(witnesses) == 4:
        run("Medium", "S2 match installed roster identities around the hot-key change",
            PYTHON + [directory / "traces/hot_key_roster_audit.py", *witnesses])


def run_status_checks(directory, run, out, rows, tier):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        run("Extensive", "Malformed captures and mutated answers",
            PYTHON + ["-m", "unittest", "-v", "test_status"], traces, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    regression = ("service::finalized_state::zebra_db::block::tests::"
                  "transaction_read_ignores_blocks_above_its_chain_snapshot")
    run("Medium", "Block depth and transaction lookups while storage passes the sampled tip",
        cargo("test", "-p", "zebra-state", "--lib", regression, "--", "--exact"),
        require=f"test {regression} ... ok")
    overlap = "service::tests::block_status_read_retries_across_a_finality_advance"
    run("Medium", "Block status while the finality marker advances",
        cargo("test", "-p", "zebra-state", "--lib", overlap, "--", "--exact", "--show-output"),
        require=lambda log: rust_tests_passed(log, {overlap}, allow_selection=True))
    for transaction in (False, True):
        for updates in (1, 2):
            name = "transaction" if transaction else "block"
            run("Medium", f"Authenticated HTTP {name} notification across {updates} finality publications",
                PYTHON + [ROOT / "formal/consensus/wallet/notification.py", "--family", f"{name}-{updates}",
                          "--output", out / f"wallet-http-{name}-{updates}"],
                ROOT, require=f"Matched {2 + 2 * updates} HTTP observations")
    run("Medium", "Transaction notification recorder on, off and open-failure",
        PYTHON + [ROOT / "formal/consensus/wallet/notification.py", "--transaction",
                  "--recording-controls", "--output", out / "wallet-http-transaction-modes"],
        ROOT, require="Wallet recorder modes preserve identical actual pending/final HTTP outcomes")
    run("Medium", "Transaction notification after its mined height changes across a reorganization",
        PYTHON + [ROOT / "formal/consensus/wallet/notification.py", "--family", "transaction-reorg",
                  "--output", out / "wallet-http-transaction-reorg"],
        ROOT, require="Matched 6 HTTP observations")
    run("Medium", "Same-response transaction fields across a mined-height reorganization",
        PYTHON + [ROOT / "formal/consensus/wallet/verbose_transaction.py",
                  "--capture", out / "wallet-http-transaction-reorg"], ROOT,
        require="Matched three verbose transaction responses and rejected three mixed-branch controls")
    run("Medium", "Verbose RPC while the selected transaction branch changes",
        PYTHON + [ROOT / "formal/consensus/wallet/verbose_transaction.py",
                  "--switch-output", out / "wallet-rpc-switch"], ROOT,
        require="Matched both RPC responses across one in-flight view switch and rejected the mixed result")
    trace, status, timings = out / "status.trace", out / "status.reads", out / "status.jsonl"
    name = "crosslink_test_basic_finality"
    command = cargo("test", "-p", "zebrad", "--test", "crosslink", name,
                    "--", "--exact", "--nocapture")
    if run("Medium", name, command,
           extra={"FORK_TRACE": str(trace), "BLOCK_STATUS_TRACE": str(status),
                  "CROSSLINK_TEST_TIMINGS": str(timings), "CROSSLINK_TEST_RUN_ID": "s1-status-trace-on"},
           require="EXPECT_POW_BLOCK_FINALITY"):
        log = out / rows[-1]["log"]
        contract = PYTHON + [traces / "status.py", trace, status, log, "--timings", timings]
        bad_trace = out / "absent-block-status-directory" / "status.reads"
        controls = []
        for mode, env in (("off", {}), ("open-failure", {"BLOCK_STATUS_TRACE": str(bad_trace)})):
            writer, witness = out / f"status-{mode}.trace", out / f"status-{mode}.jsonl"
            if run("Medium", f"S1 with block status trace {mode}", command,
                   extra={"FORK_TRACE": str(writer), "CROSSLINK_TEST_TIMINGS": str(witness),
                          "CROSSLINK_TEST_RUN_ID": f"s1-status-trace-{mode}", **env},
                   require="EXPECT_POW_BLOCK_FINALITY"):
                controls.extend([f"--{mode}", writer, out / rows[-1]["log"], witness])
        if len(controls) == 8:
            contract.extend(controls)
        run("Medium", "Match ordered queries and status responses",
            contract)
        run("Medium", "TLC S1 status replay",
            PYTHON + [traces / "replay.py", trace, "--rule", "S1", "--status", status],
            require="Model checking completed. No error has been found.")


def run_agreement_checks(directory, run, out, rows, tier, rule):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        label, suite = (("Unmatched inputs, identical holdings and changed fin", "HoldingsTests")
                        if rule == "C2" else
                        ("Cross-time conflicts, failed PoW premise and capture pairing", "AgreementTests"))
        run("Extensive", label, PYTHON + ["-m", "unittest", "-v", "test_agreement." + suite],
            traces, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    captures = []
    for side in ("left", "right"):
        path, ancestry = out / f"{side}.trace", out / f"{side}.ancestry"
        scenario = "same_citation" if rule == "C2" else "conflicting_decision"
        name = f"crosslink_{scenario}_{side}"
        command = cargo("test", "-p", "zebrad", "--test", "crosslink", name, "--", "--exact", "--nocapture")
        if not run("Medium", name, command, require="EXPECT_FINALIZED_TIP",
                   extra={"BFT_FINALITY_TRACE": str(path), "ANCESTRY_TRACE": str(ancestry),
                          "CROSSLINK_TEST_TIMINGS": "off"}):
            return
        captures.extend([path, ancestry, out / rows[-1]["log"]])
    run("Medium", "Match sibling decisions and a shared citation" if rule == "C2" else
        "Match both nodes to sibling decisions and shallow citations",
        PYTHON + [traces / "agreement.py", rule, *captures])
    run("Medium", f"TLC {rule} paired replay",
        PYTHON + [traces / "replay.py", out / "left.trace", "--rule", rule, "--peer", out / "right.trace"],
        require="Model checking completed. No error has been found.")


def run_ancestry_checks(directory, run, out, rows, tier, rule):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        run("Extensive", "Forked histories and malformed captures",
            PYTHON + ["-m", "unittest", "-v", "test_ancestry.AncestryTests.test_incomplete",
                      "test_ancestry.AncestryTests.test_" + rule.lower(),
                      "test_ancestry.ContractTests"], traces, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    path = out / "ancestry.trace"
    name = "crosslink_bidirectional_ancestry"
    scene = cargo("test", "-p", "zebrad", "--test", "crosslink", name, "--", "--exact", "--nocapture")
    timing = out / "ancestry-on.jsonl"
    if run("Medium", name, scene,
           extra={"ANCESTRY_TRACE": str(path), "CROSSLINK_TEST_TIMINGS": str(timing),
                  "CROSSLINK_POINTER_HISTORY_AUDIT": "1",
                  "CROSSLINK_TEST_RUN_ID": "ancestry-trace-on"},
           require="EXPECT_POS_CHAIN_LENGTH"):
        log = out / rows[-1]["log"]
        run("Medium", "Match gate verdicts and publications to the harness",
            PYTHON + [traces / "ancestry.py", path, log, timing])
        run("Medium", f"TLC {rule} ancestry replay",
            PYTHON + [traces / "replay.py", path, "--rule", rule],
            require="Model checking completed. No error has been found.")
        witnesses = [log, timing]
        for mode, recorder in (("off", {}), ("open-failure", {"ANCESTRY_TRACE": str(out)})):
            timing = out / f"ancestry-{mode}.jsonl"
            if not run("Medium", f"Check ancestry with recorder {mode}", scene,
                       extra={"CROSSLINK_TEST_TIMINGS": str(timing),
                              "CROSSLINK_POINTER_HISTORY_AUDIT": "1",
                              "CROSSLINK_TEST_RUN_ID": f"ancestry-trace-{mode}", **recorder},
                       require="EXPECT_POS_CHAIN_LENGTH"):
                return
            witnesses.extend((out / rows[-1]["log"], timing))
        run("Medium", "Compare ancestry outcomes across recorder modes",
            PYTHON + [traces / "ancestry.py", "--compare-modes", *witnesses])


def run_storage_checks(directory, run, out, rows, tier):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        run("Extensive", "L2 replay controls and trace contract regressions",
            PYTHON + ["-m", "unittest", "-v", "test_storage"], traces, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    path = out / "fin.trace"
    binary = cargo("test", "-p", "zebrad", "--test", "crosslink")
    scene = binary + ["crosslink_fin_survives_restarts", "--", "--exact", "--nocapture"]
    timing = out / "fin-on.jsonl"
    if not run("Medium", "Restore fin after abort and exit",
               scene, extra={"FIN_TRACE": str(path), "CROSSLINK_TEST_TIMINGS": str(timing),
                             "CROSSLINK_TEST_RUN_ID": "l2-restart-trace-on"},
               require="EXPECT_FINALIZED_TIP"):
        return
    log = out / rows[-1]["log"]
    run("Medium", "Match L2 probes to restart scenario",
        PYTHON + [traces / "storage_contract.py", path, log, timing])
    replay = PYTHON + [traces / "replay.py", path, "--rule", "L2"]
    success = "Model checking completed. No error has been found."
    run("Medium", "Process restart diagnostic", replay + ["--process-only"], require=success)
    run("Medium", "Require durable storage before publication", replay, require=success)
    witnesses = [log, timing]
    for mode, recorder in (("off", {}), ("open-failure", {"FIN_TRACE": str(out)})):
        timing = out / f"fin-{mode}.jsonl"
        if not run("Medium", f"Restore fin with recorder {mode}", scene,
                   extra={"CROSSLINK_TEST_TIMINGS": str(timing),
                          "CROSSLINK_TEST_RUN_ID": f"l2-restart-trace-{mode}", **recorder},
                   require="EXPECT_FINALIZED_TIP"):
            return
        witnesses.extend((out / rows[-1]["log"], timing))
    run("Medium", "Compare L2 finality reads across recorder modes",
        PYTHON + [traces / "storage_contract.py", "--compare-modes", *witnesses])
    run_storage_watch_checks(traces, run, out, rows, binary)
    run_storage_watch_checks(traces, run, out, rows, binary, delayed=True)


def run_storage_watch_checks(traces, run, out, rows, binary, delayed=False):
    case = ("crosslink_delayed_fin_watch_reports_latest_marker_across_restart" if delayed else
            "crosslink_fin_stays_on_the_decided_prefix_while_best_is_on_the_other_branch")
    scene = binary + [case, "--", "--exact", "--nocapture"]
    label = "delayed FIN watch" if delayed else "live FIN watch"
    stem = "fin-delayed-watch" if delayed else "fin-watch"
    flag = "--delayed-watch" if delayed else "--watch"
    path = out / (stem + ".trace")
    witnesses = []
    for mode, recorder in (("on", {"FIN_TRACE": str(path)}), ("off", {}),
                           ("open-failure", {"FIN_TRACE": str(out)})):
        timing = out / f"{stem}-{mode}.jsonl"
        if not run("Medium", f"Observe the {label} with recorder {mode}", scene,
                   extra={"CROSSLINK_TEST_TIMINGS": str(timing),
                          "CROSSLINK_TEST_RUN_ID": f"l2-{'delayed-' if delayed else ''}watch-trace-{mode}", **recorder},
                   require="FIN_WATCH"):
            return
        log = out / rows[-1]["log"]
        witnesses.extend((log, timing))
        if mode == "on":
            contract_label = ("Match delayed FIN consumption and restored cache to the trace" if delayed else
                              "Match live FIN notifications and cache reads to the trace")
            replay_label = ("Replay delayed FIN advances across restart" if delayed else
                            "Replay two durable live FIN advances")
            run("Medium", contract_label,
                PYTHON + [traces / "storage_contract.py", flag, path, log, timing])
            run("Medium", replay_label,
                PYTHON + [traces / "replay.py", path, "--rule", "L2"],
                require="Model checking completed. No error has been found.")
    run("Medium", f"Compare {label} effects across recorder modes",
        PYTHON + [traces / "storage_contract.py", flag, "--compare-modes", *witnesses])


def run_activation_checks(directory, run, out, rows, tier):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        run("Extensive", "L3 replay controls and bootstrap contract",
            PYTHON + ["-m", "unittest", "-v", "test_activation"], traces, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    path = out / "activation.trace"
    binary = cargo("test", "-p", "zebrad", "--test", "crosslink")
    if not run("Medium", "Reach activation with a null fat pointer",
               binary + ["crosslink_bft_round_decides_the_nodes_proposal", "--", "--exact", "--nocapture"],
               extra={"FORK_TRACE": str(path), "FIN_TRACE": str(out / "fin.trace"),
                      "CROSSLINK_TEST_TIMINGS": "off"},
               require="EXPECT_BFT_STEP"):
        return
    log = out / rows[-1]["log"]
    run("Medium", "Match the bootstrap log and replay L3",
        PYTHON + [traces / "replay.py", path, "--rule", "L3", "--activation-log", log],
        require="Model checking completed. No error has been found.")


def run_decision_checks(directory, run, out, rows, tier):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        run("Extensive", "Decision replay and trace contract regressions",
            PYTHON + ["-m", "unittest", "-v", "test_decision"], traces, require=python_tests_passed)
    if tier in ("medium", "extensive", "all"):
        group = "Extensive" if tier == "extensive" else "Medium"
        capture = out / "feedback"
        if run(group, "Build the branch feedback integration harness",
               cargo("test", "-p", "zebrad", "--test", "crosslink", "--no-run", "--message-format=json")):
            build = out / rows[-1]["log"]
            if run(group, "Replay branch feedback and compare recorder modes",
                   PYTHON + [traces / "capture_feedback.py", "--build-log", build, "--out", capture, "--audit"],
                   require="Feedback transparency and standalone writer checks passed.") and tier != "medium":
                run("Extensive", "Branch feedback completeness and TLC counterexamples",
                    PYTHON + ["-m", "unittest", "-v", "test_feedback"], traces,
                    extra={"BRANCH_FEEDBACK_CAPTURE": str(capture)}, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    run("Medium", "Record distinct inputs and outputs in writer order",
        cargo("test", "-p", "network-trace", "--lib", "decision_rows_keep_distinct"),
        require="1 passed")
    binary = cargo("test", "-p", "zebrad", "--test", "crosslink")
    for scene, name in (
        ("fork", "crosslink_pow_follows_the_heaviest_chain_until_fin_moves_to_the_decided_branch"),
        ("extension", "crosslink_finality_diagram_1_candidate"),
    ):
        path = out / (scene + ".trace")
        if run("Medium", name, binary + [name, "--", "--exact", "--nocapture"],
               extra={"FORK_TRACE": str(path), "FORK_TRACE_DECISIONS": "1",
                      "CROSSLINK_TEST_TIMINGS": "off"}, require="LOAD_POS"):
            log = out / rows[-1]["log"]
            run("Medium", f"Match decisions and admissions · {scene}",
                PYTHON + [traces / "decision_contract.py", path, log, scene])
            run("Medium", f"TLC decision replay · {scene}",
                PYTHON + [traces / "replay.py", path, "--rule", "Decision"],
                require="Model checking completed. No error has been found.")


def run_participation_checks(directory, run, out, rows, tier, rule):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        run("Extensive", f"{rule} replay mutations and trace validation",
            PYTHON + ["-m", "unittest", "-v", "test_participation.Common",
                      f"test_participation.{rule}"], traces, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    if rule == "B4":
        run("Medium", "Tenderlink signing, recovery and queued handoff at B4",
            cargo("test", "--lib", "engine::runtime::tests::b4_stop", cwd=ROOT / "tenderlink"),
            ROOT / "tenderlink", require="4 passed")
        for test in ("pending_decision_warning_survives_reopen_until_decision_is_stored",
                     "host_pending_recovery_pauses_until_the_exact_decision_is_stored",
                     "host_integration_sources_wait_for_aggregate_and_retry"):
            run("Medium", test, cargo("test", "-p", "zebra-state", "--lib",
                "new_network::bft::tests::" + test, "--", "--exact"), require="1 passed")
    binary = cargo("test", "-p", "zebrad", "--test", "crosslink")
    for scene, name in (
        ("reorg", "crosslink_reorg_below_decided_snapshot"),
        ("signing", "crosslink_bft_round_decides_the_nodes_proposal"),
        ("fork", "crosslink_pow_follows_the_heaviest_chain_until_fin_moves_to_the_decided_branch"),
        ("prefix", "crosslink_fin_stays_on_the_decided_prefix_while_best_is_on_the_other_branch"),
        ("drop", "crosslink_dropping_bft_at_the_reorg_depth_records_it_and_keeps_pow_running"),
        ("parked", "crosslink_bft_decision_whose_snapshot_was_dropped_is_parked_not_aborted"),
        ("restore", "crosslink_bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back"),
    ):
        if (scene == "reorg") != (rule == "R1"):
            continue
        if scene == "signing" and rule != "B4":
            continue
        if (scene == "prefix" and rule != "B2") or (scene == "fork" and rule == "B2"):
            continue
        if scene == "restore" and rule != "B3":
            continue
        if rule == "L1" and scene == "fork":
            # The first marker appears on the last admission. No L1 step follows.
            continue
        path = out / (scene + ".trace")
        audit = {
            ("B4", "drop"): "depth stop",
            ("B4", "parked"): "parked decision",
            ("B4", "signing"): "live signing",
            ("R1", "reorg"): "proposal gating",
            ("B2", "prefix"): "decided prefix",
            ("B3", "restore"): "lost snapshot",
        }.get((rule, scene))
        timings = out / f"{scene}-trace-on.jsonl"
        command = binary + [name, "--", "--exact", "--nocapture"]
        witness_env = ({"CROSSLINK_TEST_SNAPSHOT_EVIDENCE": "1", "CROSSLINK_TEST_PAYLOAD_MODE": "inline"}
                       if audit and scene == "signing" else {})
        harness_env = ({"CROSSLINK_TEST_TIMINGS": str(timings),
                        "CROSSLINK_TEST_RUN_ID": f"{rule.lower()}-{audit.replace(' ', '-')}-trace-on"}
                       if audit else {"CROSSLINK_TEST_TIMINGS": "off"})
        if run("Medium", name, command,
               extra={"BFT_FINALITY_TRACE": str(path), **harness_env, **witness_env},
               require="SET_PARAMS"):
            log = out / rows[-1]["log"]
            harness = ["--harness", timings] if audit else []
            run("Medium", f"Match admissions, decisions and restarts · {scene}",
                PYTHON + [traces / "participation.py", path, log, scene, *harness])
            run("Medium", f"TLC {rule} replay · {scene}",
                PYTHON + [traces / "replay.py", path, "--rule", rule],
                require="Model checking completed. No error has been found.")
            if audit:
                run_participation_recorder_modes(
                    run, out, rows, traces, command, timings, log, rule, scene, audit, witness_env,
                )


def run_participation_recorder_modes(run, out, rows, traces, command, timings, log, rule, scene, label, witness_env):
    bad_trace = out / "absent-trace-directory" / f"{scene}.trace"
    witnesses = [timings, log]
    all_passed = True
    for mode, trace_env in (("off", {}), ("open-failure", {"BFT_FINALITY_TRACE": str(bad_trace)})):
        witness = out / f"{scene}-trace-{mode}.jsonl"
        passed = run("Medium", f"{rule} {label} with trace {mode}", command,
                     extra={"CROSSLINK_TEST_TIMINGS": str(witness),
                            "CROSSLINK_TEST_RUN_ID": f"{rule.lower()}-{label.replace(' ', '-')}-trace-{mode}",
                            **trace_env, **witness_env},
                     require="SET_PARAMS")
        witnesses.extend((witness, out / rows[-1]["log"]))
        all_passed &= passed
    if all_passed:
        run("Medium", f"{rule} {label} recorder-mode equivalence",
            PYTHON + [traces / "compare_participation_modes.py", "--scene", scene, *witnesses])


def run_snapshot_checks(directory, run, out, rows, tier, planning):
    traces = directory / "traces"
    if tier in ("extensive", "all"):
        run("Extensive", "Snapshot replay and trace contract regressions",
            PYTHON + ["-m", "unittest", "-v", "test_snapshot"], traces, require=python_tests_passed)
    if tier not in ("medium", "all"):
        return
    run("Medium", "Preserve separate reader values across restarts",
        cargo("test", "-p", "network-trace", "--lib", "snapshot_trace_preserves"),
        require="1 passed")
    binary = cargo("test", "-p", "zebrad", "--test", "crosslink")
    for scene, name in (
        ("bootstrap", "crosslink_bft_round_decides_the_nodes_proposal"),
        ("fork", "crosslink_pow_follows_the_heaviest_chain_until_fin_moves_to_the_decided_branch"),
        ("restart", "crosslink_fin_survives_restarts"),
        ("drop", "crosslink_dropping_bft_at_the_reorg_depth_records_it_and_keeps_pow_running"),
    ):
        path = out / (scene + ".trace")
        command = binary + [name, "--", "--exact", "--nocapture"]
        timing = {"CROSSLINK_TEST_TIMINGS": "off"}
        evidence = {}
        if scene == "bootstrap":
            evidence = {"CROSSLINK_TEST_SNAPSHOT_EVIDENCE": "1", "CROSSLINK_TEST_PAYLOAD_MODE": "inline"}
        if run("Medium", name, command,
               extra={**timing, **evidence, "BFT_SNAPSHOT_TRACE": str(path)},
               require="SET_PARAMS"):
            log = out / rows[-1]["log"]
            contract = PYTHON + [traces / "snapshot_contract.py", path, log, scene]
            if scene == "fork":
                bad_trace = out / "absent-snapshot-directory" / "fork.trace"
                recorder_controls = []
                for mode, env in (("disabled", {}), ("open failure", {"BFT_SNAPSHOT_TRACE": str(bad_trace)})):
                    if run("Medium", f"B1 competing fork with snapshot trace {mode}", command,
                           extra={**timing, **env}, require="SET_PARAMS"):
                        recorder_controls.append(out / rows[-1]["log"])
                if len(recorder_controls) == 2:
                    contract.extend(["--recorder-controls", *recorder_controls])
            run("Medium", f"Match snapshot inputs to the harness · {scene}", contract)
            run("Medium", f"TLC B1 snapshot replay · {scene}",
                PYTHON + [traces / "replay.py", path, "--rule", "B1"],
                require="Model checking completed. No error has been found.")
    run_snapshot_recovery(traces, run, out, rows, binary, planning)


def run_snapshot_recovery(traces, run, out, rows, binary, planning):
    case = "crosslink_bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back"
    witnesses = []
    for mode, name in (("missing", case), ("control", case + "_control")):
        path = out / f"late-snapshot-{mode}"
        if not planning:
            path.mkdir()
        channels = ("BFT_SNAPSHOT_TRACE", "BFT_FINALITY_TRACE", "BFT_ROSTER_TRACE")
        env = {key: str(path / key) for key in channels}
        env.update(CROSSLINK_TEST_TIMINGS=str(path / "timings.jsonl"), CROSSLINK_TEST_RUN_ID=f"b1-late-{mode}")
        if run("Medium", f"B1 stored decision recovery · {mode}",
               binary + [name, "--", "--exact", "--nocapture"], extra=env, require="EXPECT_BFT_RESTORES"):
            witnesses.extend([path, out / rows[-1]["log"]])
            run("Medium", f"TLC B1 restored snapshot replay · {mode}",
                PYTHON + [traces / "replay.py", path / "BFT_SNAPSHOT_TRACE", "--rule", "B1"],
                require="Model checking completed. No error has been found.")
    if len(witnesses) == 4:
        run("Medium", "Match missing snapshot admission and the exact late publication",
            PYTHON + [traces / "snapshot_recovery.py", *witnesses])


def run_writer_checks(directory, run, out, rows, paired=False):
    traces = directory / "traces"
    run("Medium", "Recorder contract",
        cargo("test", "-p", "network-trace", "--lib", "fork_trace"), require="1 passed")
    binary = cargo("test", "-p", "zebrad", "--test", "crosslink")
    if not run("Medium", "Build Crosslink tests", binary + ["--no-run"]):
        return []
    captures = []
    cases = ["1_candidate", "2_benign_reorg", "3_conflicting_fork_is_refused"]
    if paired:
        cases.append("basic_finality")
    for case in cases:
        path = out / (case + ".trace")
        series = case == "basic_finality"
        name = "crosslink_test_basic_finality" if series else "crosslink_finality_diagram_" + case
        audit = case == "2_benign_reorg"
        timing = out / "writer-on.jsonl"
        env = {"FORK_TRACE": str(path), "CROSSLINK_TEST_TIMINGS": "off"}
        if audit:
            env.update(CROSSLINK_TEST_TIMINGS=str(timing), CROSSLINK_TEST_RUN_ID="fork-writer-trace-on")
        if paired:
            env["BFT_FINALITY_TRACE"] = str(path.with_suffix(".bft"))
        if run("Medium", name, binary + [name, "--", "--exact", "--nocapture"],
               extra=env, require="EXPECT_POW_BLOCK_FINALITY" if series else "EXPECT_FINALIZED_TIP"):
            log = out / rows[-1]["log"]
            run("Medium", "Trace contract · " + case,
                PYTHON + [traces / "contract.py", path, log]
                + (["--series"] if series else []) + (["--harness", timing] if audit else []))
            captures.append(path)
            if audit:
                witnesses = [log, timing]
                for mode, recorder in (("off", {}), ("open-failure", {"FORK_TRACE": str(out)})):
                    timing = out / f"writer-{mode}.jsonl"
                    if not run("Medium", f"Benign reorg with writer recorder {mode}",
                               binary + [name, "--", "--exact", "--nocapture"],
                               extra={"CROSSLINK_TEST_TIMINGS": str(timing),
                                      "CROSSLINK_TEST_RUN_ID": f"fork-writer-trace-{mode}", **recorder},
                               require="EXPECT_FINALIZED_TIP"):
                        break
                    witnesses.extend((out / rows[-1]["log"], timing))
                else:
                    run("Medium", "Compare writer outcomes across recorder modes",
                        PYTHON + [traces / "contract.py", "--compare-modes", *witnesses])
    return captures


SEED_LOOPBACK_TESTS = (
    "silent_seed_receives_fresh_handshakes_within_deadline",
    "production_observers_follow_seed_selection_and_shared_transport",
    "traced_seed_matches_its_own_first_wire_hello",
    "single_place_reaches_second_seed_after_silent_first",
    "joint_dials_reach_second_seed_while_first_is_still_pending",
    "four_protected_places_rotate_fifth_silent_seed_on_wire",
    "default_32_places_hold_class_floors_and_rotate_fifth_seed_on_wire",
)


def run_seed(prop, run, out, report, tier, planning=False):
    seed = ROOT / prop["directory"]
    tools = seed / "scenarios"
    traces = seed / "traces"
    cases = str(out / "cases.json")
    peer = cargo("test", "-p", "peer-networking")
    generated = False
    if tier in ("all", "fast", "extensive"):
        generated = run("Fast", "Model checking and case generation",
                        PYTHON + [tools / "generate.py", out])
        if generated and not planning:
            report["tlc"] = tlc_version((out / "SeedReconnect.log").read_text(encoding="utf-8"))
            report["coverage"] = json.loads((out / "coverage.json").read_text(encoding="utf-8"))
    if tier in ("all", "fast"):
        run("Fast", "Registry regression tests",
            PYTHON + ["-m", "unittest", "-v", "test_verify", "test_seed_mutations"],
            ROOT / "formal/tools", require=python_tests_passed)
        run("Fast", "Peer selection and trace contracts",
            peer + ["--lib"], require=lambda text: rust_tests_passed(text, allow_selection=True))
        run("Fast", "Transport and Tenderlink runtime",
            cargo("test", "--lib", "--",
                  "transport::", "engine::runtime::tests::", cwd=ROOT / "tenderlink"),
            ROOT / "tenderlink", require=lambda text: rust_tests_passed(text, allow_selection=True))
        run("Fast", "Trace validator regression tests",
            PYTHON + ["-m", "unittest", "-v", "test_trace"], traces, require=python_tests_passed)
        if generated:
            rust = run("Fast", "Rust virtual clock scenarios",
                       peer + ["--features", "seed-simulation", "--test", "seed_scenarios",
                               "--", "--ignored"], extra={"SEED_CASES": cases}, require="1 passed")
            if rust:
                run("Fast", "TLC replay of named scenarios", PYTHON + [tools / "replay.py", out])
    if tier in ("all", "medium"):
        built = run("Medium", "Node build",
                    cargo("build", "-p", "zebrad"))
        wire = out / "loopback.trace"
        observed = run("Medium", "Loopback packets and production observers",
                       peer + ["--test", "seed_reconnect",
                               "--", "--ignored", "--exact", *SEED_LOOPBACK_TESTS],
                       extra={"SEED_TRACE": str(wire)},
                       require=lambda text: rust_tests_passed(text, SEED_LOOPBACK_TESTS, allow_selection=True))
        if observed:
            run("Medium", "TLC replay of loopback packets",
                PYTHON + [traces / "check_trace.py", wire])
        if built:
            run("Medium", "Two-node restart and TLC replay",
                PYTHON + [traces / "run_regtest.py", "--binary", node_binary(),
                          "--output", out / "regtest"])
    if tier in ("all", "extensive") and generated:
        run("Extensive", "Disposable Rust mutations",
            PYTHON + [seed / "mutations/run.py", cases, out / "mutations"])
        mutations = out / "mutations/results.json"
        if not planning and mutations.exists():
            report["mutations"] = json.loads(mutations.read_text(encoding="utf-8"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--property", choices=("NET-S001", *FORK_RULES, *TENDERLINK), default="NET-S001",
                        help="select a property (default NET-S001)")
    parser.add_argument("--tier", choices=("all", "fast", "medium", "extensive"), default="all")
    parser.add_argument("--strict", action="store_true", help="exit nonzero for failed checks")
    parser.add_argument("--check-prerequisites", action="store_true",
                        help="check setup for the selected tier and exit without running tests")
    parser.add_argument("--list-rules", action="store_true",
                        help="validate the registry and list consensus rules in review order")
    args = parser.parse_args()
    if args.list_rules:
        for prop in rule_order(registry()):
            rule = prop["rule"]
            print(f"{rule['id']}  {prop['id']}  {rule['kind']}  {prop['title']}")
            print("  Depends on:", ", ".join(rule["depends_on"]) or "none")
            print("  Assumes:", ", ".join(rule["assumes"]) or "none")
            review = prop["human_review"]
            print("  Review:", review["spec"], ", ".join(review["statements"]))
        raise SystemExit(0)
    problems = prerequisites(args.tier, args.property)
    if problems:
        parser.exit(2, f"Prerequisites failed for {args.tier} (no tests run)\n"
                    + "".join(f"  - {problem}\n" for problem in problems))
    if args.check_prerequisites:
        print(f"Prerequisites passed for {args.tier}.")
        raise SystemExit(0)
    passed = execute(args.tier, args.property)
    raise SystemExit(1 if args.strict and not passed else 0)
