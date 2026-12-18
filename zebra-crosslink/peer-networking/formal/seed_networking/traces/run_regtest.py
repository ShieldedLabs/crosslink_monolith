"""Exercise seed loss and retry in two real zebrad processes on isolated loopback."""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

from check_trace import check

ZEBRA = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ZEBRA / "dilated_regtest"))
import d28_network as regtest


def capture(root, binary):
    args = SimpleNamespace(
        port_base=31980, binary=binary, start_unix=int(time.time()), seed="local seed trace",
        dilation=1, shutdown_grace=30,
    )
    template = (regtest.HERE / "node0.toml.in").read_text()
    a, b = (regtest.Node(i, root, args, time.monotonic() + 420) for i in range(2))
    path = root / "node.trace"

    def start(node, peer):
        node.start(regtest.render(template, root, node.index, args, [peer.peer]))

    def wait_for(event, timeout=45, after=None):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            for node in (a, b):
                if node.proc and not node.alive():
                    raise RuntimeError(f"node exited, see {node.logs[-1]}")
            if path.exists():
                rows = path.read_text()
                if after:
                    rows = rows.partition(f" {after}\n")[2]
                if f" {event}\n" in rows:
                    return
            time.sleep(0.1)
        raise RuntimeError(f"timed out waiting for {event}, see {root}")

    try:
        os.environ["SEED_TRACE"] = str(path)
        os.environ["SEED_TRACE_INDEX"] = "0"
        start(a, b)
        del os.environ["SEED_TRACE"]
        wait_for("HandedOff")
        start(b, a)
        wait_for("Authenticated")
        wait_for("Selection 1 0")
        b.stop()
        # The established-session timeout belongs to STP. Keep B down until
        # A observes the loss AND hands a new command to STP.
        wait_for("Disconnected", timeout=165)
        wait_for("HandedOff", timeout=92, after="Disconnected")
        start(b, a)
        wait_for("Authenticated", after="Disconnected")
    finally:
        a.stop(strict=False)
        b.stop(strict=False)
    if any(boot["code"] or boot["forced"] for node in (a, b) for boot in node.exits):
        raise RuntimeError(f"unclean shutdown, see {root}")
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="new directory for logs and trace")
    parser.add_argument("--binary", type=Path, default=ZEBRA / "target/debug/zebrad")
    parser.add_argument("--parent-netns", help=argparse.SUPPRESS)
    args = parser.parse_args()
    # STP binds wildcard UDP, so these test identities stay off the host network wherever a
    # namespace can keep them off it. Windows has none: there the two nodes run on the host.
    if not regtest.WINDOWS:
        if args.parent_netns is None:
            return subprocess.call([
                "unshare", "--user", "--map-root-user", "--net", "--", sys.executable, "-B",
                str(Path(__file__).resolve()), "--binary", str(args.binary.resolve()),
                "--parent-netns", regtest.netns_id(),
                *(["--output", str(args.output.resolve())] if args.output else []),
            ])
        regtest.enter_namespace(args)
    if args.output:
        root = regtest.new_output(args.output)
    else:
        root = Path(tempfile.mkdtemp(prefix="seed-node-", dir=ZEBRA / "target"))
    print(f"Preserving node logs and trace in {root}", flush=True)
    path = capture(root, args.binary)
    result = check(path.read_text())
    print(result.stdout, end="")
    return result.returncode


if __name__ == "__main__":
    raise SystemExit(main())
