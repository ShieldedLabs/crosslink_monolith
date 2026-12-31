"""Exercise seed loss and retry in two real zebrad processes on isolated loopback."""

import argparse
import base64
from contextlib import contextmanager
import ipaddress
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

from check_trace import check

ZEBRA = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ZEBRA / "dilated_regtest"))
import bft_network as regtest


@contextmanager
def seed_probe_environment(mode, path):
    """Isolate recorder settings to the child launched in this scope."""
    keys = ("SEED_TRACE", "SEED_TRACE_INDEX")
    saved = {key: os.environ.pop(key) for key in keys if key in os.environ}
    try:
        if mode in {"on", "open-failure"}:
            os.environ.update(SEED_TRACE=str(path), SEED_TRACE_INDEX="0")
        yield
    finally:
        for key in keys:
            os.environ.pop(key, None)
        os.environ.update(saved)


def verified_config(template, root, node, peer, args):
    # Render through the existing loopback-only helper, then substitute ONLY the
    # known isolated namespace endpoints, never arbitrary operator addresses.
    text = regtest.render(template, root, node.index, args, [peer.peer])
    for index, ip in enumerate(("45.1.1.1", "45.2.1.1")):
        port = regtest.ports(args.port_base, index)["stp"]
        text = text.replace(f"[::ffff:127.0.0.1]:{port}:", f"[::ffff:{ip}]:{port}:")
    ip = ("45.1.1.1", "45.2.1.1")[node.index]
    text = regtest.set_key(text, "state", "network_bind_ip", ip)
    if not getattr(args, "default_policy", False):
        text = regtest.set_key(text, "state.network_public_peer_policy", "local_peer_diagnostics", True)
    else:
        regtest.require("network_public_peer_policy" not in regtest.tomllib.loads(text)["state"], "default fixture must omit the policy table")
    return text


def aggregate_contribution(text):
    if "Private peer snapshots enabled" in text:
        raise ValueError("default policy enabled private diagnostics")
    rows = [line for line in text.splitlines() if "network.public_peer_policy" in line]
    if not rows:
        raise ValueError("no current-boot controller observation")
    match = re.search(r"\buseful_verified_links:\s*([0-9]+)\b", rows[-1])
    if match is None or int(match[1]) < 1:
        raise ValueError("no aggregate useful verified link")
    return int(match[1])


def contribution(text, expected_identity, now=None, expected_group=None):
    lines = text.splitlines()
    if len(lines) < 2 or lines[1] != "identity group outbound known_source selected trial commits request_timeouts last_committed_request_age_ms":
        raise ValueError("incomplete controller snapshot")
    stamp = re.fullmatch(r"unix_seconds=([0-9]+)", lines[0])
    wall = int(time.time()) if now is None else now
    if stamp is None or not 0 <= wall - int(stamp[1]) < 20:
        raise ValueError("malformed, future or stale controller snapshot timestamp")
    matches = [line.split() for line in lines[2:] if line.split() and line.split()[0] == expected_identity]
    if len(matches) != 1 or len(matches[0]) != 9:
        raise ValueError("missing or ambiguous current peer")
    row = matches[0]
    if row[1] == "-" or (expected_group is not None and int(row[1]) != expected_group) or int(row[6]) < 1 or row[8] == "-" or not 0 <= int(row[8]) < 20000:
        raise ValueError("no fresh verified current-session contribution")
    # The stored request age and time since the snapshot share one freshness
    # budget. Add one second for the header's truncated wall-clock precision.
    if int(row[8]) + (wall - int(stamp[1]) + 1) * 1000 >= 20000:
        raise ValueError("controller contribution aged beyond the observation window")
    return row


def cache_namespace(config, owned_root):
    cache = Path(regtest.tomllib.loads(config)["state"]["cache_dir"])
    regtest.require(cache.resolve().is_relative_to(owned_root.resolve()), "cache outside owned fixture")
    matches = [path for path in cache.glob("*/public-peers/regtest") if path.is_dir()]
    regtest.require(len(matches) == 1, "missing or ambiguous runtime cache namespace")
    regtest.require(matches[0].resolve().is_relative_to(cache.resolve()), "cache namespace outside owned fixture")
    return matches[0].parent.parent.name


def install_cache_fault(config, owned_root, fault, namespace):
    cache = Path(regtest.tomllib.loads(config)["state"]["cache_dir"])
    regtest.require(cache.resolve().is_relative_to(owned_root.resolve()), "fault cache outside owned fixture")
    regtest.require(namespace not in ("", ".", "..") and Path(namespace).name == namespace, "invalid cache namespace")
    parent = cache / namespace / "public-peers"
    if fault == "corrupt":
        path = parent / "regtest" / "peers-v1"
        sentinel = b"peer-records-v1 1\nCORRUPT-OWNED-FIXTURE\n"
        path.parent.mkdir(parents=True, exist_ok=True)
    elif fault == "unwritable":
        path = parent
        sentinel = b"OWNED-FIXTURE-REGULAR-FILE-BLOCKS-PEER-CACHE\n"
        path.parent.mkdir(parents=True, exist_ok=True)
    else:
        raise ValueError("unknown cache fault")
    with path.open("xb") as out:
        out.write(sentinel)
    return path, sentinel


def preserved_cache_fault(path, sentinel, boot_log):
    regtest.require(path.read_bytes() == sentinel, "derived cache fault sentinel overwritten")
    regtest.require("Derived peer cache unavailable; preserving checkpoint and rebuilding peer hints in memory" in boot_log,
                    "missing current-boot derived cache fallback warning")
    regtest.require("Private peer snapshots enabled" not in boot_log, "unexpected private diagnostics")


def capture_verified(root, binary, default_policy=False, peer_cache_fault=None,
                     seed_probe_mode=None, supplied_blocks=None):
    regtest.require(peer_cache_fault is None or default_policy, "cache faults require default policy")
    pinned, binary_hash = regtest.pin_binary(binary, root)
    args = SimpleNamespace(port_base=31980, binary=pinned, start_unix=int(time.time()),
                           seed="verified controller fixture", dilation=1,
                           shutdown_grace=30, startup_timeout=60, default_policy=default_policy)
    template = (regtest.HERE / "node0.toml.in").read_text()
    a, b = (regtest.Node(i, root, args, time.monotonic() + 360) for i in range(2))
    configs = [verified_config(template, root, a, b, args), verified_config(template, root, b, a, args)]
    fault = None
    namespace = None
    identity = base64.urlsafe_b64decode(regtest.TRANSPORT_KEYS[0] + "=").hex()
    # Mirrors address_prefix for IPv4-mapped IPv6, truncated to the local
    # diagnostic's u64 group representation.
    expected_group = (int(ipaddress.IPv6Address("::ffff:45.1.1.1")) >> 16) & ((1 << 64) - 1)
    evidence = []
    receiver_traces = []
    source_blocks = []

    def add_trace_source_blocks(count):
        if seed_probe_mode is None:
            mined = a.rpc("generate", [count])
            regtest.require(isinstance(mined, list) and len(mined) == count, "mining was vacuous")
            return
        before = a.rpc("getblockcount")
        if supplied_blocks is None:
            mined = a.rpc("generate", [count])
            regtest.require(isinstance(mined, list) and len(mined) == count, "mining was vacuous")
        else:
            for block in supplied_blocks[before:before + count]:
                a.rpc("submitblock", [block])
        regtest.require(a.rpc("getblockcount") == before + count, "source did not accept the full block batch")
        for height in range(before + 1, before + count + 1):
            block_hash = a.rpc("getblockhash", [height])
            actual = a.rpc("getblock", [block_hash, 0])
            if supplied_blocks is not None:
                regtest.require(actual == supplied_blocks[height - 1], "source differs from replay input")
            source_blocks.append(actual)

    def start_verified(node):
        config = configs[node.index]
        if seed_probe_mode is None:
            node.start(config)
            return
        active_mode = seed_probe_mode if node is b else "off"
        path = root / f"receiver-boot{node.boot + 1}.trace"
        with seed_probe_environment(active_mode, root if active_mode == "open-failure" else path):
            node.start(config)
        if active_mode == "on":
            receiver_traces.append(path)

    def await_delivery(label, old_report=None):
        target = a.rpc("getblockcount")
        expected = a.rpc("getblockhash", [target])
        end = time.monotonic() + 90
        while time.monotonic() < end:
            regtest.require(a.alive() and b.alive(), "node exited during verified delivery")
            if b.rpc("getblockcount") == target and b.rpc("getblockhash", [target]) == expected:
                # Exact serialized block equality supplements height/hash; no
                # submission/import instruction exists on the receiving node.
                regtest.require(b.rpc("getblock", [expected, 0]) == a.rpc("getblock", [expected, 0]), "downloaded block differs")
                if default_policy:
                    try:
                        links = aggregate_contribution(b.text())
                    except ValueError:
                        time.sleep(0.1)
                        continue
                    evidence.append(dict(phase=label, height=target, hash=expected, useful_verified_links=links,
                                         interpretation="current-boot aggregate co-observation; no per-hash or per-peer credit attribution"))
                    return None
                paths = re.findall(r'directory="?([^\s"]+)"? Private peer snapshots enabled', b.text())
                if not paths:
                    paths = re.findall(r'Private peer snapshots enabled[^\n]*directory="?([^\s"]+)', b.text())
                for directory in paths:
                    report = Path(directory) / "sessions.txt"
                    if report == old_report or not report.exists():
                        continue
                    try:
                        snapshot = report.read_text()
                        row = contribution(snapshot, identity, expected_group=expected_group)
                    except (OSError, ValueError):
                        continue
                    (root / f"{label}-sessions.txt").write_text(snapshot)
                    evidence.append(dict(phase=label, height=target, hash=expected, peer=row[0], commits=int(row[6]), age_ms=int(row[8])))
                    return report
            time.sleep(0.1)
        raise RuntimeError(f"missing ledger delivery and fresh controller credit ({label}); see {root}")

    try:
        start_verified(a); a.ready()
        if default_policy:
            namespace = cache_namespace(configs[0], root)
            if peer_cache_fault:
                fault = install_cache_fault(configs[1], root, peer_cache_fault, namespace)
        add_trace_source_blocks(3)
        start_verified(b); b.ready()
        first_report = await_delivery("initial")
        b.stop()
        if fault:
            preserved_cache_fault(*fault, b.text())
        before = a.rpc("getblockcount")
        add_trace_source_blocks(2)
        regtest.require(a.rpc("getblockcount") == before + 2, "no offline backlog")
        start_verified(b); b.ready()
        await_delivery("restarted", first_report)
    finally:
        a.stop(strict=False)
        b.stop(strict=False)
    regtest.require(not any(boot["code"] or boot["forced"] for n in (a, b) for boot in n.exits), "unclean shutdown")
    regtest.require(len(evidence) == 2, "incomplete verified phases")
    if seed_probe_mode == "on":
        regtest.require(len(receiver_traces) == 2, "missing receiver trace destination")
        for path in receiver_traces:
            text = path.read_text()
            regtest.require(" Authenticated\n" in text, "receiver trace has no authenticated session")
            result = check(text)
            path.with_suffix(".replay.log").write_text(result.stdout)
            regtest.require(result.returncode == 0, "receiver trace replay failed")
    elif seed_probe_mode == "open-failure":
        regtest.require(b.text(all_boots=True).count("Could not start seed trace") == 2,
                        "both receiver boots must observe the seed recorder open failure")
    elif seed_probe_mode == "off":
        regtest.require("Recording seed trace" not in b.text(all_boots=True),
                        "receiver unexpectedly enabled seed tracing")
    if seed_probe_mode:
        regtest.require(len(source_blocks) == 5, "missing source workload")
        regtest.dump(root / "seed-probe-blocks.json", source_blocks)
    if fault:
        preserved_cache_fault(*fault, b.text())
    if default_policy:
        for node in (a, b):
            regtest.require("Private peer snapshots enabled" not in node.text(all_boots=True), "unexpected private diagnostics")
            if node is b and fault:
                continue
            cache = Path(regtest.tomllib.loads(configs[node.index])["state"]["cache_dir"])
            regtest.require(cache_namespace(configs[node.index], root) == namespace, "runtime cache namespace changed")
            path = cache / namespace / "public-peers" / "regtest" / "peers-v1"
            # Both fixture peers are configured seeds, deliberately excluded
            # from ordinary persisted records. No seed success is fabricated.
            regtest.require(path.read_bytes() == b"peer-records-v1 0\n", "configured-only fixture must persist valid empty ordinary history")
    regtest.dump(root / "verified-blocks.json", {
        "scope": "two isolated public-classified aliases; not WAN, independent providers, diversity recovery or full class floors",
        "binary_sha256": binary_hash, "network_namespace": regtest.netns_id(), "default_policy": default_policy,
        "peer_cache_fault": peer_cache_fault, "fault_preserved": bool(fault),
        "seed_probe_mode": seed_probe_mode,
        "cache_namespace": namespace,
        "boots": {"source": a.exits, "receiver": b.exits}, "phases": evidence,
    })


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
        with seed_probe_environment("on", path):
            start(a, b)
        wait_for("HandedOff")
        with seed_probe_environment("off", path):
            start(b, a)
        wait_for("Authenticated")
        wait_for("Selection 1 0")
        b.stop()
        # The established-session timeout belongs to STP. Keep B down until
        # A observes the loss AND hands a new command to STP.
        wait_for("Disconnected", timeout=165)
        wait_for("HandedOff", timeout=92, after="Disconnected")
        with seed_probe_environment("off", path):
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
    parser.add_argument("--verified-blocks", action="store_true", help="real ledger download and controller contribution on isolated public-classified aliases")
    parser.add_argument("--default-policy", action="store_true", help="omit policy table and private diagnostics; requires --verified-blocks")
    parser.add_argument("--peer-cache-fault", choices=("corrupt", "unwritable"), help="receiver-only derived cache failure; requires --default-policy")
    parser.add_argument("--seed-probe-mode", choices=("on", "off", "open-failure"),
                        help="audit receiver tracing through two boots of the default-policy fixture")
    parser.add_argument("--seed-probe-blocks", type=Path,
                        help="replay the five source blocks saved by an earlier seed recorder audit")
    args = parser.parse_args()
    if args.default_policy and not args.verified_blocks:
        parser.error("--default-policy requires --verified-blocks")
    if args.peer_cache_fault and not args.default_policy:
        parser.error("--peer-cache-fault requires --default-policy")
    if args.seed_probe_mode and not args.default_policy:
        parser.error("--seed-probe-mode requires --default-policy")
    if args.seed_probe_blocks and not args.seed_probe_mode:
        parser.error("--seed-probe-blocks requires --seed-probe-mode")
    # STP binds wildcard UDP, so these test identities stay off the host network wherever a
    # namespace can keep them off it. Windows has none: there the two nodes run on the host.
    if not regtest.WINDOWS:
        if args.parent_netns is None:
            return subprocess.call([
                "unshare", "--user", "--map-root-user", "--net", "--", sys.executable, "-B",
                str(Path(__file__).resolve()), "--binary", str(args.binary.resolve()),
                "--parent-netns", regtest.netns_id(),
                *(["--output", str(args.output.resolve())] if args.output else []),
                *(["--verified-blocks"] if args.verified_blocks else []),
                *(["--default-policy"] if args.default_policy else []),
                *(["--peer-cache-fault", args.peer_cache_fault] if args.peer_cache_fault else []),
                *(["--seed-probe-mode", args.seed_probe_mode] if args.seed_probe_mode else []),
                *(["--seed-probe-blocks", str(args.seed_probe_blocks.resolve())] if args.seed_probe_blocks else []),
            ])
        regtest.enter_namespace(args)
    if args.verified_blocks:
        regtest.require(not regtest.WINDOWS and args.parent_netns is not None, "verified aliases require isolated Linux netns")
        for ip in ("45.1.1.1", "45.2.1.1"):
            subprocess.run(["ip", "address", "add", ip + "/32", "dev", "lo"], check=True)
    if args.output:
        root = regtest.new_output(args.output)
    else:
        root = Path(tempfile.mkdtemp(prefix="seed-node-", dir=ZEBRA / "target"))
    print(f"Preserving node logs and trace in {root}", flush=True)
    if args.verified_blocks:
        supplied = None
        if args.seed_probe_blocks:
            supplied = json.loads(args.seed_probe_blocks.read_text())
            if not isinstance(supplied, list) or len(supplied) != 5 or any(
                    not isinstance(raw, str) or not re.fullmatch(r"(?:[0-9a-f]{2})+", raw)
                    for raw in supplied):
                raise ValueError("expected five serialized source blocks")
        capture_verified(root, args.binary, args.default_policy, args.peer_cache_fault,
                         args.seed_probe_mode, supplied)
        print("Verified ledger download and fresh controller contribution in both boots; isolated fixture only.")
        return 0
    path = capture(root, args.binary)
    result = check(path.read_text())
    print(result.stdout, end="")
    return result.returncode


if __name__ == "__main__":
    raise SystemExit(main())
