"""Generate reproducible environmental inputs from TLC 2.19 graphs and witnesses."""

import argparse
from collections import defaultdict, deque
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time


HERE = Path(__file__).resolve().parent
SEED = HERE.parent


def model(out, name):
    """Run one model. A negative example must violate the intended invariant."""
    module = "Directed" if name == "Directed" else "SeedReconnect"
    folder = HERE if module == "Directed" else SEED / "models"
    with tempfile.TemporaryDirectory() as tmp:
        for path in [folder / f"{module}.tla", folder / f"{name}.cfg",
                     SEED / "spec/SeedDeadline.tla", SEED / "models/DeadlineClock.tla"]:
            shutil.copy(path, tmp)
        cmd = [shutil.which("tlc") or "tlc", "-workers", "1", "-fp", "0", "-seed", "1"]
        if name == "SeedReconnect":
            cmd += ["-dump", "dot,actionlabels", "graph"]
        result = subprocess.run(
            cmd + ["-config", f"{name}.cfg", f"{module}.tla"], cwd=tmp,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120,
        )
        log = result.stdout
        (out / f"{name}.log").write_text(log)
        if name in {"HungDial", "SlowQueue"}:
            if result.returncode != 12 or "Invariant RetryDeadline is violated" not in log:
                raise ValueError(f"expected RetryDeadline violation in {name}.log")
        elif result.returncode or "No error has been found" not in log:
            raise ValueError(f"check {name}.log")
        if name == "SeedReconnect":
            shutil.copy(Path(tmp) / "graph.dot", out)
    return log


def project(path):
    """Each step is (source phase, action). Never prescribe Rust's outgoing commands."""
    now = 0
    inputs = []
    for phase, action in path:
        if action == "Tick":
            # Charge the seconds that the example policy spends in the local queue.
            if phase == "queued":
                inputs.extend([(now, "Full"), (now + 1, "Free")])
            now += 1
        elif action == "SendFresh":
            # A service opportunity before a possible same-time outcome.
            inputs.append((now, "Poll"))
        elif action in {"DialFailed", "InboundAuthenticated", "OutboundAuthenticated"}:
            inputs.append((now, {"DialFailed": "Failed", "InboundAuthenticated": "Callback",
                                 "OutboundAuthenticated": "Success"}[action]))
        elif action not in {"LosePacket", "DeliverPacket", "BecomeReachable", "Done"}:
            raise ValueError(f"unmapped action: {action}")
    return tuple(inputs + [(now, "End")])


def witness(log):
    states = re.findall(r"^State \d+: <(\w+).*?\n.*?phase = \"(\w+)\"", log, re.M | re.S)
    if not states or states[0][0] != "Initial" or len(states) < 2:
        raise ValueError("unsupported TLC counterexample")
    return project([(a[1], b[0]) for a, b in zip(states, states[1:])])


def graph_cases(dot, expected_states):
    """One shortest prefix to the source of every labelled edge, then take that edge."""
    phases, initial, edges = {}, [], defaultdict(list)
    for line in dot.splitlines():
        if match := re.match(r'(-?\d+) \[label=', line):
            node = match[1]
            phases[node] = re.search(r'phase = \\"(\w+)\\"', line)[1]
            if "style = filled" in line:
                initial.append(node)
        elif " -> " in line and 'style="dashed"' not in line:
            match = re.match(r'(-?\d+) -> (-?\d+) \[label="(\w+)"', line)
            if not match:
                raise ValueError(f"unsupported DOT edge: {line}")
            edges[match[1]].append((match[3], match[2]))
    paths = {node: () for node in initial}
    queue = deque(initial)
    schedules = defaultdict(list)
    while queue:
        node = queue.popleft()
        for action, target in sorted(edges[node]):
            path = paths[node] + ((phases[node], action),)
            schedules[project(path)].append((node, action, target))
            if target not in paths:
                paths[target] = path
                queue.append(target)
    if len(paths) != expected_states or len(paths) != len(phases) or not schedules:
        raise ValueError("incomplete graph export")
    return schedules


def directed(log):
    # TLC prints the tuples across multiple lines. Decode only its integer/string subset.
    cases = []
    for block in re.findall(r"^<<.*?>>(?:\s*)$", log, re.M | re.S):
        gap, (name, mode, expected, steps) = json.loads(block.replace("<<", "[").replace(">>", "]"))
        cases.append((gap, name, mode, expected, steps))
    if not cases or len(cases) != state_count(log) or len({c[0] for c in cases}) != 1:
        raise ValueError("incomplete directed scenario export")
    return cases


def state_count(log):
    return int(re.findall(r"(\d+) distinct states found", log)[-1])


def generate(out):
    out.mkdir(parents=True, exist_ok=True)
    logs, elapsed = {}, {}
    for name in ("SeedReconnect", "HungDial", "SlowQueue", "Directed"):
        start = time.monotonic()
        logs[name] = model(out, name)
        elapsed[name] = round(time.monotonic() - start, 3)

    manual = directed(logs["Directed"])
    gap = manual[0][0]
    cases = {}

    def add(name, mode, expected, steps):
        if name in cases or not re.fullmatch(r"\w+", name):
            raise ValueError(name)
        cases[name] = dict(shared=mode == "shared", late=expected == "late", steps=steps)

    for _, name, mode, expected, steps in manual:
        if mode not in {"shared", "base"} or expected not in {"ok", "late"}:
            raise ValueError(name)
        add(name, mode, expected, steps)
    for name in ("HungDial", "SlowQueue"):
        steps = witness(logs[name])
        blocked = any(event == "Full" for _, event in steps)
        if steps[-1][0] <= gap or blocked != (name == "SlowQueue"):
            raise ValueError(f"unexpected {name} witness")
        add(name, "base", "ok", steps)

    count = state_count(logs["SeedReconnect"])
    schedules = graph_cases((out / "graph.dot").read_text(), count)
    origins = {}
    for i, (steps, edges) in enumerate(sorted(schedules.items())):
        for mode in ("base", "shared"):
            name = f"graph_{i:04}_{mode}"
            add(name, mode, "ok", steps)
            origins[name] = edges
    stats = dict(states=count, edges=sum(map(len, schedules.values())), schedules=len(schedules),
                 directed=len(manual), witnesses=2, total=len(cases), seconds=elapsed)
    for name, data in [("coverage", stats), ("origins", origins),
                       ("cases", dict(gap=gap, cases=cases))]:
        (out / f"{name}.json").write_text(json.dumps(data, indent=2) + "\n")
    print(json.dumps(stats))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    generate(parser.parse_args().output.resolve())
