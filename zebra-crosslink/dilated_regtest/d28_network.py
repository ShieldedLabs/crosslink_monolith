#!/usr/bin/env python3
"""Isolated real-zebrad D28 acceptance network (Python 3.11+, standard library).

  python3 d28_network.py selftest
  python3 d28_network.py check --binary /absolute/path/to/zebrad --wallet /absolute/path/to/crosslink-wallet
  python3 d28_network.py run --binary /absolute/path/to/zebrad --wallet /absolute/path/to/crosslink-wallet \
      --out /NEW/path --late-finalizer --offline-finalizer --crash-restart

run enters a NEW rootless Linux user+network namespace, enables only its loopback,
and runs all nodes and RPC clients there. No host-network fallback or root is used.
STP binds wildcard UDP internally, so loopback peer strings alone are NOT isolation.
Windows has no such namespace: there run uses the host network, and says so.
check and selftest never start nodes, enter namespaces, or bind sockets.

Every run owns a new private directory, preserved on success AND failure. No existing
chain, config, process, or output directory is removed. Each node has fresh state,
identity, ports and boot logs. Only node 0 mines (generate RPC). A headless
crosslink-wallet with the built-in faucet, linked to node 0 over STP, funds four equal
finalizers through its own wallet_* JSON-RPC (requestfaucetdonation,
wallet_staking_action). Peers form a static
full mesh. The short calendar and 90x clock come from node0.toml.in. Existing
FeaturenetUpgrade2 rules activate at the roster snapshot (300), after wallet
funding/bonding, so the first D28 height already uses the strict certificate gate.

Default: all nodes make progress, then one finalizer restarts on the same state.
--late-finalizer withholds the last node until the other three decide; its only
previous boot discovered its identity at genesis. --offline-finalizer also requires
progress while that node is stopped. Three of four equal stakes exceed two thirds.
No simulated votes, mocked ledger, modified consensus rules, or external peers.

Samples compare certified BFT hashes at equal heights (not signature subsets),
finalized PoW hashes, and the full accepted common PoW prefix. An actual accepted
header must carry a retained post-restart decision, giving a shared BFT checkpoint
(not an exhaustive BFT-prefix comparison). A survivor must also observe a NEW
certificate signed by the restarted finalizer. Full pointers/headers are retained;
Ed25519 verification is by the real nodes, not independently repeated in Python.
Startup logs must contain --require-log (default D28), and the restarted boot must
restore its decided chain. This finite run is not a liveness or memory proof.

A native debug build can need tens of minutes, including cold shielded-key/prover
initialization. Default wall budget is one hour; --timeout sets a shorter hard limit.
Native build: cargo build --manifest-path zebra-crosslink/Cargo.toml --locked -p zebrad
--bin zebrad [--profile release-iter], and cargo build --bin crosslink-wallet in
crosslink-wallet/. No build is performed here.
"""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import _thread
import time
import tomllib
import unittest
from unittest import mock
import urllib.error
import urllib.request

HERE = Path(__file__).resolve().parent
STAKING, ROSTER, ACTIVATION = 150, 300, 450
BOND = 10_000_000
FINALIZER = re.compile(r" event=finalizer\.address [^\n]*?\baddress=(zfin[a-z]*1[02-9ac-hj-np-z]+)")
# The log carries the address twice, bare and as the end of a quoted field, in either order.
WALLET_STP = re.compile(r'Crosslink STP address: ([^\s"]+)')
# A node's transport key follows from its identity seed string alone (blake3, which the
# standard library lacks), so these are the keys of the seeds dilated_regtest/net4.sh uses.
TRANSPORT_MAGIC = "-fCmrBqp"
TRANSPORT_SEEDS = ("This is node one.", "This is node two.", "This is node three.", "This is node four.")
TRANSPORT_KEYS = ("t8f7oazO_pKnFzFX6kb-CcibEpND6vj2uYyEIcYKjxg", "kadD12IIrFqeXeftIyVA3mgLY4WovpjYK7dgWlVjR0g",
                  "xdHapxyvT1llfqVcHJwsB6PFa1CZphmDWxG9Y5IDkxQ", "MlClWrJGdEkgBxEfO85JNLG2YcX4fSK3wQQZ9WaS410")
PEER = re.compile(r"\[::ffff:127\.0\.0\.1\]:[0-9]+:[A-Za-z0-9_-]+:[A-Za-z0-9_-]+")
# Do not inherit HTTP proxies for loopback RPC, even inside the isolated namespace.
HTTP = urllib.request.build_opener(urllib.request.ProxyHandler({}))
WINDOWS = os.name == "nt"
# Windows delivers Ctrl-C to a console, never to one process. Run with a node's pid, this
# leaves its own console, joins the node's, and raises Ctrl-C there without taking it itself.
CTRL_C = """
import ctypes, sys, time
kernel = ctypes.windll.kernel32
kernel.FreeConsole()
if not kernel.AttachConsole(int(sys.argv[1])):
    sys.exit(f"AttachConsole failed: {kernel.GetLastError()}")
kernel.SetConsoleCtrlHandler(None, 1)
if not kernel.GenerateConsoleCtrlEvent(0, 0):
    sys.exit(f"GenerateConsoleCtrlEvent failed: {kernel.GetLastError()}")
time.sleep(1)
"""


class Failure(Exception):
    pass


class RpcError(Failure):
    pass


def require(condition, message):
    if not condition:
        raise Failure(message)


def say(message):
    print(f"[{time.strftime('%H:%M:%S')}] {message}", flush=True)


def dump(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


def new_output(path):
    if path is None:
        return Path(tempfile.mkdtemp(prefix="d28-network-")).resolve()
    # lexists also refuses a dangling symlink. mkdir(exist_ok=False) closes the race.
    require(not os.path.lexists(path), f"output already exists: {path}")
    require(path.parent.is_dir(), f"output parent must exist: {path.parent}")
    path.mkdir(mode=0o700, exist_ok=False)
    return path.resolve()


def pin_binary(source, root, name="zebrad"):
    """Run every boot from one owned copy, even if a build replaces the source."""
    # Windows runs a file only under its executable suffix.
    pinned = root / (name + source.suffix if WINDOWS else name)
    with source.open("rb") as src, pinned.open("xb") as dst:
        shutil.copyfileobj(src, dst)
    pinned.chmod(0o500)
    with pinned.open("rb") as executable:
        digest = hashlib.file_digest(executable, "sha256").hexdigest()
    return pinned, digest


def clean_env(home):
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("ZEBRA_", "NEXTEST_", "CROSSLINK_"))
           and k not in ("SENTRY_DSN", "DISPLAY", "WAYLAND_DISPLAY")}
    env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / "config"),
               XDG_CACHE_HOME=str(home / "cache"), XDG_DATA_HOME=str(home / "data"),
               RUST_BACKTRACE="1")
    return env


def own_group():
    """Popen arguments that let one node be signalled alone: its own process group, or on
    Windows its own hidden console."""
    if not WINDOWS:
        return {"start_new_session": True}
    # A child inherits whether Ctrl-C is ignored, and a harness started in the background
    # ignores it. Stop ignoring it here, or the node would never see its shutdown request.
    ctypes.windll.kernel32.SetConsoleCtrlHandler(None, 0)
    hidden =subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW,
                                    wShowWindow=subprocess.SW_HIDE)
    return {"creationflags": subprocess.CREATE_NEW_CONSOLE, "startupinfo": hidden}


def signal_node(proc, crash=False):
    """Ask a node to shut down, or kill it outright."""
    if not WINDOWS:
        os.killpg(proc.pid, signal.SIGKILL if crash else signal.SIGINT)
    elif crash:
        proc.kill()
    else:
        subprocess.run([sys.executable, "-c", CTRL_C, str(proc.pid)], check=True,
                       creationflags=subprocess.CREATE_NO_WINDOW)


def set_key(text, section, key, value):
    """Change only a named TOML section; JSON literals are valid for these TOML values."""
    lines = text.splitlines()
    header = f"[{section}]"
    starts = [i for i, line in enumerate(lines) if line.strip() == header]
    require(len(starts) <= 1, f"duplicate TOML section: {section}")
    entry = f"{key} = {json.dumps(value)}"
    if not starts:
        return text.rstrip() + f"\n\n{header}\n{entry}\n"
    start = starts[0]
    end = next((i for i in range(start + 1, len(lines))
                if lines[i].lstrip().startswith("[")), len(lines))
    found = [i for i in range(start + 1, end)
             if re.match(rf"^\s*{re.escape(key)}\s*=", lines[i])]
    require(len(found) <= 1, f"duplicate TOML key: {section}.{key}")
    if found:
        lines[found[0]] = entry
    else:
        lines.insert(end, entry)
    return "\n".join(lines) + "\n"


def ports(base, index):
    # Namespace is fresh, so deterministic distinct ports need no bind-and-release race.
    return dict(zip(("rpc", "p2p", "stp", "grpc", "ready", "wallet_stp", "wallet_rpc"),
                    range(base + 10 * index, base + 10 * index + 7)))


def render(template, root, index, args, peers):
    node = root / f"node{index}"
    p = ports(args.port_base, index)
    text = template.replace("@ROOT@", str(root)).replace("@START@", str(args.start_unix))
    settings = {
        "debug_time_dilation": {"multiplier": args.dilation},
        "lightwalletd": {"public": False, "listen_addr": f"127.0.0.1:{p['grpc']}",
                         "ready_port": p["ready"]},
        "stp": {"listen_addr": f"127.0.0.1:{p['wallet_stp']}",
                "seed": f"{args.seed}:wallet-stp:{index}"},
        "network": {
            "network": "Regtest", "cache_dir": False,
            "initial_mainnet_peers": [], "initial_testnet_peers": [],
            "listen_addr": f"127.0.0.1:{p['p2p']}",
        },
        # Keep wallet funding on its default transaction branch, then activate
        # strict certificates at the first roster snapshot, before BFT starts.
        "network.testnet_parameters.activation_heights": {"FeaturenetUpgrade2": ROSTER},
        "rpc": {"listen_addr": f"127.0.0.1:{p['rpc']}", "enable_cookie_auth": False,
                "cookie_dir": str(node / "state")},
        "state": {"cache_dir": str(node / "state"), "ephemeral": False,
                  "delete_old_database": False,
                  "seed_file": str(node / "node.seed"),
                  "bft_public_address": f"127.0.0.1:{p['stp']}",
                  "disable_shipped_slashforks": True,
                  "explicit_bft_key_secret": hashlib.sha256(
                      f"{args.seed}:finalizer:{index}".encode()).hexdigest(),
                  "network_identity_seed_string": TRANSPORT_SEEDS[index],
                  "network_local_port": p["stp"], "network_initial_peers": peers,
                  "network_connect_only": True},
        "state.network_checkpoint": {"height": 0, "hash": ""},
        "mining": {"internal_miner": False},
        "tracing": {"use_color": False},
    }
    for section, fields in settings.items():
        for key, value in fields.items():
            text = set_key(text, section, key, value)
    cfg = tomllib.loads(text)
    require(cfg["network"]["testnet_parameters"]["crosslink"] == {
        "bootstrap_staking_height": STAKING, "bootstrap_roster_height": ROSTER,
        "bootstrap_activation_height": ACTIVATION, "staking_period": 150,
        "staking_day_window": 70, "staking_action_delay": 75,
    }, "template short staking calendar changed; review the harness before running")
    require("@ROOT@" not in text and "@START@" not in text, "unrendered template")
    require("dilated_regtest/out/" not in text, "shared output path survived rendering")
    for peer in peers:
        require(PEER.fullmatch(peer), f"not a loopback STP peer: {peer}")
    return text


def pow_hash_display(raw):
    # GetBlockHeightAndHashResponse embeds block::Hash's raw serde byte array;
    # getblockhash wraps the same Hash in hex's reversed display-byte encoding.
    require(isinstance(raw, list) and len(raw) == 32
            and all(type(b) is int and 0 <= b <= 255 for b in raw), "malformed finalized PoW hash")
    return bytes(raw)[::-1].hex()


def certificate(pointer):
    if pointer is None:
        return {"height": 0, "hash": None, "round": 0, "signers": 0}
    raw = pointer.get("vote_for_block_without_finalizer_public_key")
    require(isinstance(raw, list) and len(raw) == 44
            and all(type(b) is int and 0 <= b <= 255 for b in raw), "malformed certificate vote")
    raw = bytes(raw)
    height = int.from_bytes(raw[32:40], "little")
    round_bits = int.from_bytes(raw[40:44], "little")
    signatures = pointer.get("signatures")
    require(isinstance(signatures, list), "missing certificate signatures")
    if height:
        require(round_bits & 0x80000000 and signatures, "non-genesis certificate has no commit quorum")
    signers = set()
    for sig in signatures:
        key = json.dumps(sig["pub_key"], sort_keys=True)
        require(key not in signers, "duplicate certificate signer")
        signers.add(key)
        value = sig["vote_signature"]
        require(isinstance(value, list) and len(value) == 64
                and all(type(b) is int and 0 <= b <= 255 for b in value), "malformed signature")
    return {"height": height, "hash": raw[:32].hex(),
            "round": round_bits & 0x7fffffff, "signers": len(signers)}


def header_pointer(header_hex):
    """Decode the existing chain header, not a proposed D28-only wire format."""
    require(isinstance(header_hex, str), "raw header is not hex text")
    try:
        raw = bytes.fromhex(header_hex)
    except ValueError as error:
        raise Failure("malformed raw header hex") from error
    require(len(raw) >= 141, "truncated fixed header or Equihash length")
    version = int.from_bytes(raw[:4], "little")
    logical_version = int(f"{version:032b}"[::-1], 2) if version & 0xffff0000 else version
    marker = raw[140]
    width = {253: 2, 254: 4, 255: 8}.get(marker, 0)
    solution_at = 141 + width
    require(len(raw) >= solution_at, "truncated Equihash CompactSize")
    length = int.from_bytes(raw[141:solution_at], "little") if width else marker
    require(not width or length >= {2: 253, 4: 65536, 8: 4294967296}[width],
            "noncanonical Equihash CompactSize")
    require(length in (36, 1344), "unexpected Equihash solution size")
    pointer_at = solution_at + length
    require(len(raw) >= pointer_at, "truncated Equihash solution")
    if logical_version < 5:
        require(len(raw) == pointer_at, "legacy header has trailing bytes")
        return None
    require(len(raw) >= pointer_at + 46, "truncated chain fat pointer")
    count = int.from_bytes(raw[pointer_at + 44:pointer_at + 46], "little")
    require(count <= 256, "chain fat pointer exceeds signature limit")
    require(len(raw) == pointer_at + 46 + 96 * count,
            "truncated chain signatures or trailing header bytes")
    signatures = []
    for offset in range(pointer_at + 46, len(raw), 96):
        signatures.append({"pub_key": raw[offset:offset + 32][::-1].hex(),
                           "vote_signature": list(raw[offset + 32:offset + 96])})
    pointer = {"vote_for_block_without_finalizer_public_key": list(raw[pointer_at:pointer_at + 44]),
               "signatures": signatures}
    certificate(pointer)
    return pointer


def remember_decision(seen, cert):
    if cert["height"]:
        old = seen.setdefault(cert["height"], cert["hash"])
        require(old == cert["hash"], f"conflicting certified hashes at BFT {cert['height']}")


def rpc_call(port, who, method, params, timeout, deadline):
    left = deadline - time.monotonic()
    require(left > 0, "overall wall-clock timeout")
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method,
                       "params": params or []}).encode()
    request = urllib.request.Request(f"http://127.0.0.1:{port}", body,
                                     {"content-type": "application/json"})
    try:
        with HTTP.open(request, timeout=min(timeout, left)) as response:
            reply = json.load(response)
    except urllib.error.HTTPError as error:
        reply = json.loads(error.read())
    if reply.get("error") is not None:
        raise RpcError(f"{who} {method}: {reply['error']}")
    require("result" in reply, f"{who} {method}: no RPC result")
    return reply["result"]


class Wallet:
    """The headless crosslink-wallet linked to node 0; it serves wallet_* and the faucet."""

    def __init__(self, root, args, deadline):
        self.args, self.deadline = args, deadline
        self.path = root / "wallet"
        self.path.mkdir()
        (self.path / "home").mkdir()
        self.log = self.path / "wallet.log"
        self.proc = None
        self.rpc_port = ports(args.port_base, 0)["wallet_rpc"]

    def start(self, stp):
        require(self.proc is None, "wallet is already running")
        # An explicit seed file is created fresh; the wallet never imports a node's seed for it.
        own, config = {"start_new_session": True}, []
        if WINDOWS:
            # Windows finds the wallet's data directory without consulting the environment, so
            # HOME cannot keep this wallet away from the user's own config: name an empty one.
            (self.path / "wallet.toml").write_text("")
            own, config = {"creationflags": subprocess.CREATE_NO_WINDOW}, ["--config", str(self.path / "wallet.toml")]
        with self.log.open("xb") as output:
            self.proc = subprocess.Popen(
                [str(self.args.wallet), "--headless", *config, "--stp", stp, "--faucet",
                 "--rpc-listen", f"127.0.0.1:{self.rpc_port}",
                 "--seed-file", str(self.path / "wallet.seed")],
                cwd=self.path, env=clean_env(self.path / "home"), stdin=subprocess.DEVNULL,
                stdout=output, stderr=subprocess.STDOUT, **own)
        say(f"wallet pid={self.proc.pid} rpc={self.rpc_port} stp={stp}")

    def alive(self):
        return self.proc is not None and self.proc.poll() is None

    def rpc(self, method, params=None, timeout=30):
        require(self.alive(), f"wallet exited; see {self.log}")
        return rpc_call(self.rpc_port, "wallet", method, params, timeout, self.deadline)

    def stop(self):
        proc, self.proc = self.proc, None
        if proc is None or proc.poll() is not None:
            return
        if WINDOWS:
            # The wallet answers no console event on Windows, so there is nothing gentler to send.
            proc.kill()
            proc.wait(timeout=10)
            return
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait(timeout=10)


class Node:
    def __init__(self, index, root, args, deadline):
        self.index, self.args, self.deadline = index, args, deadline
        self.path = root / f"node{index}"
        self.path.mkdir()
        (self.path / "home").mkdir()
        self.config = self.path / "node.toml"
        self.proc = None
        self.boot = 0
        self.logs = []
        self.exits = []
        self.rpc_port = ports(args.port_base, index)["rpc"]
        self.finalizer = self.wallet_stp = None
        self.peer = (f"[::ffff:127.0.0.1]:{ports(args.port_base, index)['stp']}:"
                     f"{TRANSPORT_MAGIC}:{TRANSPORT_KEYS[index]}") if index < len(TRANSPORT_KEYS) else None

    def start(self, config):
        require(self.proc is None or self.proc.poll() is not None, "node is already running")
        self.config.write_text(config)
        self.boot += 1
        log = self.path / f"boot{self.boot}.log"
        self.logs.append(log)
        # Config snapshots and separate boot logs survive every restart.
        (self.path / f"boot{self.boot}.toml").write_text(config)
        with log.open("xb") as output:
            self.proc = subprocess.Popen(
                [str(self.args.binary), "-c", str(self.config), "start"],
                cwd=self.path, env=clean_env(self.path / "home"), stdin=subprocess.DEVNULL,
                stdout=output, stderr=subprocess.STDOUT, **own_group())
        say(f"node{self.index} boot{self.boot} pid={self.proc.pid} rpc={self.rpc_port}")

    def alive(self):
        return self.proc is not None and self.proc.poll() is None

    def text(self, all_boots=False):
        return "\n".join(p.read_text(errors="replace") for p in (self.logs if all_boots else self.logs[-1:]))

    def rpc(self, method, params=None, timeout=30):
        require(self.alive(), f"node{self.index} exited; see {self.logs[-1]}")
        return rpc_call(self.rpc_port, f"node{self.index}", method, params, timeout, self.deadline)

    def ready(self):
        end = min(self.deadline, time.monotonic() + self.args.startup_timeout)
        last = None
        while time.monotonic() < end:
            require(self.alive(), f"node{self.index} startup failed: {self.logs[-1]}")
            text = self.text()
            fin, stp = FINALIZER.search(text), WALLET_STP.search(text)
            try:
                height = self.rpc("getblockcount", timeout=2)
            except (OSError, ValueError, RpcError) as error:
                last = str(error)
            else:
                if fin and stp:
                    require(self.finalizer in (None, fin[1]), "finalizer identity changed on restart")
                    require(self.wallet_stp in (None, stp[1]), "wallet STP identity changed on restart")
                    self.finalizer, self.wallet_stp = fin[1], stp[1]
                    return height
            time.sleep(0.2)
        raise Failure(f"node{self.index} startup timed out ({last}); see {self.logs[-1]}")

    def stop(self, crash=False, strict=True):
        proc = self.proc
        if proc is None:
            return
        # poll() reaps; never signal a reaped PID (which may since have been reused).
        running = proc.poll() is None
        forced = False
        if running:
            try:
                signal_node(proc, crash)
            except ProcessLookupError:
                pass
            try:
                proc.wait(timeout=self.args.shutdown_grace)
            except subprocess.TimeoutExpired:
                forced = True
                signal_node(proc, crash=True)
                proc.wait(timeout=10)
        self.proc = None
        self.exits.append({"boot": self.boot, "code": proc.returncode,
                           "intentional_crash": crash, "forced": forced})
        if strict:
            require(running, f"node{self.index} had already exited ({proc.returncode})")
            require(not forced and (crash or proc.returncode == 0),
                    f"node{self.index} shutdown failed: {self.exits[-1]}")


class Network:
    def __init__(self, args, root, template):
        self.args, self.root, self.template = args, root, template
        self.deadline = time.monotonic() + args.timeout
        self.nodes = [Node(i, root, args, self.deadline) for i in range(args.nodes)]
        self.source = self.nodes[0]
        self.wallet = Wallet(root, args, self.deadline)
        self.seen = {}
        self.samples = 0
        self.last = []
        self.certified_template = None

    def config(self, node, discovery=False):
        peers = [] if discovery else [n.peer for n in self.nodes if n is not node]
        return render(self.template, self.root, node.index, self.args, peers)

    def active(self):
        return [n for n in self.nodes if n.proc is not None]

    def wait(self, what, predicate, mine=False, max_height=None):
        end = min(self.deadline, time.monotonic() + self.args.phase_timeout)
        last = None
        while time.monotonic() < end:
            for node in self.active():
                require(node.alive(), f"node{node.index} exited: {node.logs[-1]}")
            if self.wallet.proc is not None:
                require(self.wallet.alive(), f"wallet exited: {self.wallet.log}")
            try:
                result = predicate()
            except (OSError, ValueError, RpcError) as error:
                last = str(error)
            else:
                if result:
                    return result
            if mine:
                if max_height is not None:
                    require(self.source.rpc("getblockcount") < max_height,
                            f"{what} did not finish before height {max_height}")
                self.mine()
            time.sleep(0.3)
        raise Failure(f"timed out: {what}; last RPC error: {last}")

    def mine(self):
        hashes = self.source.rpc("generate", [1], timeout=self.args.phase_timeout)
        require(isinstance(hashes, list) and len(hashes) == 1, "generate did not return one block")

    def mine_to(self, height):
        while self.source.rpc("getblockcount") < height:
            self.mine()
            if self.source.rpc("getblockcount") % self.args.sample_every == 0:
                self.sample("mining")

    def sample(self, phase):
        rows = []
        for node in self.active():
            pointer = node.rpc("get_tfl_fat_pointer_to_bft_chain_tip")
            cert = certificate(pointer)
            remember_decision(self.seen, cert)
            final = node.rpc("get_tfl_final_block_height_and_hash")
            # A catching-up node can advance between RPCs. Read its tip AFTER finality so
            # a newly imported decision is not compared to a stale, lower tip sample.
            height = node.rpc("getblockcount")
            if final:
                require(final["height"] <= height, "finalized height exceeds PoW tip")
                expected = self.source.rpc("getblockhash", [final["height"]])
                actual = pow_hash_display(final["hash"])
                require(actual == expected,
                        f"node{node.index} finalized a different PoW chain at {final['height']}: {actual} != {expected}")
            runtime = node.rpc("get_tfl_recency_status") or {}
            rows.append({"node": node.index, "pow_height": height, "final": final,
                         "certificate": cert, "pointer": pointer, "runtime": runtime})
        if rows:
            common = min(r["pow_height"] for r in rows)
            hashes = [n.rpc("getblockhash", [common]) for n in self.active()]
            require(len(set(hashes)) == 1, f"nodes disagree at PoW height {common}")
        self.samples += 1
        self.last = rows
        with (self.root / "samples.jsonl").open("a") as output:
            output.write(json.dumps({"time": time.time(), "phase": phase, "nodes": rows}) + "\n")
        say(phase + " " + " ".join(
            f"n{r['node']}:pow={r['pow_height']} bft={r['certificate']['height']} "
            f"fin={r['final']['height'] if r['final'] else '-'} "
            f"round={r['runtime'].get('my_round', '-')} step={r['runtime'].get('my_step', '-')} "
            f"held={r['runtime'].get('tenderlink_held', '-')}" for r in rows))
        return rows

    def progress(self, phase, min_pow, min_bft):
        # Keep mining during BFT/catch-up waits; an idle tip can force endless nil rounds.
        self.mine_to(min_pow)
        def reached():
            rows = self.sample(phase)
            return all(r["certificate"]["height"] >= min_bft and r["final"]
                       and r["pow_height"] - r["final"]["height"] <= self.args.max_finality_lag
                       for r in rows)
        self.wait(phase, reached, mine=True)
        return max(r["certificate"]["height"] for r in self.last)

    def progress_with_one_offline(self):
        survivors = self.active()
        require(len(survivors) == self.args.nodes - 1, "offline phase needs exactly one stopped finalizer")
        # Snapshot AFTER stop, not an earlier phase's height. Every survivor must
        # observe new decisions made while the finalizer is actually absent.
        baseline = max(certificate(node.rpc("get_tfl_fat_pointer_to_bft_chain_tip"))["height"]
                       for node in survivors)
        return self.progress("quorum progresses with one offline",
                             self.source.rpc("getblockcount") + 20, baseline + 2)

    def restarted_signer_witness(self, victim, before_signing):
        roster = self.source.rpc("get_tfl_roster_with_addresses")
        members = [m for m in roster if m["finalizer_address"] == victim.finalizer]
        require(len(members) == 1, "restarted finalizer is not uniquely present in roster")
        # The roster and the pointer print a key the same way, byte-reversed.
        signer = members[0]["pub_key"]
        require(len(bytes.fromhex(signer)) == 32, "malformed restarted finalizer key")
        floor = max([before_signing] + [certificate(n.rpc("get_tfl_fat_pointer_to_bft_chain_tip"))["height"]
                                       for n in self.active()])
        def signed():
            rows = self.sample("restarted finalizer signs a new height")
            row = next(r for r in rows if r["node"] == self.source.index)
            pointer, cert = row["pointer"], row["certificate"]
            if cert["height"] > floor and any(s["pub_key"] == signer for s in pointer["signatures"]):
                return {"node": victim.index, "observed_by": self.source.index,
                        "before_signing_height": before_signing, "post_restart_floor": floor,
                        "signer": signer, "certificate": cert, "pointer": pointer}
            return None
        witness = self.wait("restarted finalizer contributes a new certificate", signed, mine=True)
        dump(self.root / "restart-signer.json", witness)
        return witness

    def accepted_checkpoint(self, height, min_bft):
        # A template alone is not evidence of what was mined. Inspect a recent
        # accepted header and require a decision independently retained from RPC.
        for h in range(height, max(ACTIVATION - 1, height - 100), -1):
            block_hash = self.source.rpc("getblockhash", [h])
            raw = self.source.rpc("getblockheader", [block_hash, False])
            pointer = header_pointer(raw)
            cert = certificate(pointer)
            if cert["height"] < min_bft or cert["height"] not in self.seen:
                continue
            require(self.seen[cert["height"]] == cert["hash"],
                    "accepted PoW carrier conflicts with an observed BFT decision")
            for node in self.active():
                require(node.rpc("getblockhash", [h]) == block_hash
                        and node.rpc("getblockheader", [block_hash, False]) == raw,
                        f"node{node.index} does not share the accepted certified header")
            checkpoint = {"pow_height": h, "pow_hash": block_hash, "header": raw,
                          "certificate": cert, "pointer": pointer}
            dump(self.root / "accepted-carrier.json", checkpoint)
            return checkpoint
        raise Failure("no recent accepted PoW carrier matches a retained post-restart BFT decision")

    def fund_and_bond(self):
        wallet_rpc = self.wallet.rpc
        self.wallet.start(self.source.wallet_stp)
        wallet = self.wait("wallet's first sync", lambda: wallet_rpc("wallet_spendable_funds"))
        # The faucet spends shielded notes, not freshly mined coinbase. Follow
        # wallet_notes.py: mature one automatic 10 cTAZ shield before queuing a
        # donation, since an unfunded request can otherwise be consumed once.
        self.mine_to(40)
        self.wait("miner shield in mempool", lambda: self.source.rpc("getrawmempool"))
        self.mine_to(self.source.rpc("getblockcount") + 3)
        self.wait("wallet scans mature miner shield", lambda:
                  wallet_rpc("wallet_spendable_funds")["tip_height"] >= self.source.rpc("getblockcount"))
        time.sleep(2)
        # One faucet payment is 0.5 cTAZ; four bonds of 0.1 cTAZ plus fees need two.
        for _ in range((self.args.nodes + 3) // 4):
            before = wallet_rpc("wallet_spendable_funds")["spendable_zats"]
            wallet_rpc("requestfaucetdonation", [{"address": wallet["address"]}],
                       timeout=self.args.phase_timeout)
            self.wait("faucet transaction in mempool", lambda:
                      wallet_rpc("wallet_spendable_funds")["pending_zats"] >= 50_000_000
                      and self.source.rpc("getrawmempool"))
            self.wait("faucet funds mature", lambda: wallet_rpc("wallet_spendable_funds")["spendable_zats"] > before,
                      mine=True, max_height=STAKING - 1)
        self.wait("funds for all bonds and fees", lambda: wallet_rpc("wallet_spendable_funds")["spendable_zats"] >= self.args.nodes * BOND + 1_000_000)
        self.mine_to(STAKING)
        for node in self.nodes:
            before = wallet_rpc("wallet_staking_positions")["active"]
            count = sum(len(v) for v in before.values())
            command = {"CreateNewDelegationBond": {"amount_zats": BOND,
                                                    "target_finalizer": node.finalizer}}
            wallet_rpc("wallet_staking_action", [command], timeout=self.args.phase_timeout)
            self.wait(f"node{node.index} bond enters mempool", lambda: self.source.rpc("getrawmempool"))
            self.wait(f"node{node.index} bond confirmed", lambda: sum(len(v) for v in wallet_rpc("wallet_staking_positions")["active"].values()) > count,
                      mine=True, max_height=STAKING + 65)
            # Wait for the change note to mature before the next bond, not just any mempool tx.
            left = self.args.nodes - node.index - 1
            if left:
                self.wait("bond change spendable", lambda: wallet_rpc("wallet_spendable_funds")["spendable_zats"] >= left * BOND + 1_000_000,
                          mine=True, max_height=STAKING + 65)
        require(self.source.rpc("getblockcount") < ROSTER, "bonds missed bootstrap roster snapshot")
        dump(self.root / "bonds.json", wallet_rpc("wallet_staking_positions"))

    def run(self):
        # No blocks are mined in discovery; the late finalizer's state stays at genesis.
        for node in self.nodes:
            node.start(self.config(node, discovery=True))
            require(node.ready() == 0, "discovery unexpectedly mined blocks")
            node.stop()
        dump(self.root / "identities.json", [{"node": n.index, "finalizer": n.finalizer,
                                               "peer": n.peer} for n in self.nodes])
        for node in self.nodes:
            if not (self.args.late_finalizer and node is self.nodes[-1]):
                node.start(self.config(node))
                node.ready()
        self.fund_and_bond()
        first = self.progress("initial progress", ACTIVATION + 30, 3)
        for node in self.active():
            require(re.search(self.args.require_log, node.text()),
                    f"node{node.index} did not start the required D28 runtime")
            info = node.rpc("getblockchaininfo")
            gate = info.get("upgrades", {}).get("46545532", {})
            require(gate.get("status") == "active" and gate.get("activationheight") == ROSTER,
                    f"node{node.index} has no active FeaturenetUpgrade2 certificate gate")
            dump(node.path / "blockchain-info.json", info)
            roster = node.rpc("get_tfl_roster_with_addresses")
            require(isinstance(roster, list) and len(roster) == self.args.nodes,
                    f"node{node.index} roster does not contain every bonded finalizer")
            weights = [member["voting_power"] for member in roster]
            require(all(weight > 0 for weight in weights)
                    and 3 * (sum(weights) - max(weights)) > 2 * sum(weights),
                    "removing one finalizer would leave no strict quorum")
            dump(node.path / "roster.json", roster)
        if self.args.late_finalizer:
            node = self.nodes[-1]
            node.start(self.config(node))
            node.ready()
            first = self.progress("late finalizer catches up", self.source.rpc("getblockcount") + 20, first + 2)
        victim = self.nodes[-1]
        before = certificate(victim.rpc("get_tfl_fat_pointer_to_bft_chain_tip"))["height"]
        before_signing = max(before, victim.rpc("get_tfl_recency_status")["my_height"])
        victim.stop(crash=self.args.crash_restart)
        if self.args.offline_finalizer:
            first = self.progress_with_one_offline()
        victim.start(self.config(victim))
        restart_log = victim.logs[-1]
        victim.ready()
        self.progress("restarted finalizer recovers", self.source.rpc("getblockcount") + 20,
                      max(before, first) + 2)
        restart_witness = self.restarted_signer_witness(victim, before_signing)
        self.progress("final progress", max(self.args.target, self.source.rpc("getblockcount") + 10),
                      max(r["certificate"]["height"] for r in self.last) + 2)
        template = self.source.rpc("getblocktemplate", [{}], timeout=self.args.phase_timeout)
        self.certified_template = certificate(template["fat_pointer_to_bft_block"])
        require(self.certified_template["height"] > 0, "mining template has no BFT certificate")
        remember_decision(self.seen, self.certified_template)
        dump(self.root / "certified-template.json", template)
        height = self.source.rpc("getblockcount") + 2
        self.mine_to(height)
        self.wait("all peers accept certified PoW", lambda: all(n.rpc("getblockcount") >= height for n in self.active()))
        self.sample("accepted certified PoW")
        checkpoint = self.accepted_checkpoint(height, restart_witness["certificate"]["height"])
        # Compare EVERY accepted PoW hash, not just reported tip heights.
        reference = [self.source.rpc("getblockhash", [h]) for h in range(height + 1)]
        for node in self.nodes[1:]:
            require([node.rpc("getblockhash", [h]) for h in range(height + 1)] == reference,
                    f"node{node.index} differs on the accepted PoW prefix")
        dump(self.root / "pow-prefix.json", reference)
        for node in self.nodes:
            require(re.search(self.args.require_log, node.text()),
                    f"node{node.index} current boot never logged runtime marker {self.args.require_log!r}")
        for node in self.nodes:
            node.stop()
            text = node.text(all_boots=True)
            require("panicked" not in text and "empty roster" not in text,
                    f"node{node.index} panic or empty roster")
            require(not re.search(r"\bERROR\b", text), f"node{node.index} logged ERROR; inspect preserved logs")
        # ready() can precede BFT initialization, so inspect the complete restarted boot.
        restarted = restart_log.read_text(errors="replace")
        require("crosslink bootstrap: PoW reached height" not in restarted,
                "restarted finalizer bootstrapped again instead of restoring")
        require(re.search(r"crosslink restore: resuming BFT at height [1-9][0-9]*", restarted),
                "restarted finalizer did not restore its decided chain")
        require(not any(self.root.rglob("pos.chain")), "obsolete pos.chain store appeared")
        return {"status": "PASS", "samples": self.samples, "pow_height": height,
                "certified_template": self.certified_template, "accepted_carrier": checkpoint,
                "restart_signer": restart_witness,
                "observed_bft_heights": len(self.seen), "final": self.last}


def netns_id():
    return "host" if WINDOWS else os.readlink("/proc/self/ns/net")


def enter_namespace(args):
    if WINDOWS:
        say("Windows has no network namespace: the nodes run on the host network")
        return
    if args.parent_netns is None:
        argv = [shutil.which("unshare"), "--user", "--map-root-user", "--net", "--",
                sys.executable, str(Path(__file__).resolve()), *sys.argv[1:],
                "--_parent-netns", netns_id()]
        say("entering a fresh rootless network namespace (failure is fatal; no host fallback)")
        os.execv(argv[0], argv)
    require(netns_id() != args.parent_netns, "refusing the host network namespace")
    # sysfs can remain mounted for the parent's network namespace; query this namespace's
    # netlink inventory instead. This does not create sockets that listen or contact peers.
    interfaces = json.loads(subprocess.check_output([shutil.which("ip"), "-json", "link", "show"]))
    require({link["ifname"] for link in interfaces} == {"lo"},
            "namespace has an interface other than loopback")
    subprocess.run([shutil.which("ip"), "link", "set", "lo", "up"], check=True)


def preflight(args):
    if not WINDOWS:
        require(sys.platform == "linux", "this harness requires Linux rootless network namespaces")
        for tool in ("unshare", "ip"):
            require(shutil.which(tool), f"missing prerequisite: {tool}")
    require(args.binary is not None, "--binary is required for check/run")
    require(args.wallet is not None, "--wallet is required for check/run")
    args.binary = args.binary.expanduser().resolve(strict=True)
    require(args.binary.is_file() and os.access(args.binary, os.X_OK), "binary is not executable")
    args.wallet = args.wallet.expanduser().resolve(strict=True)
    require(args.wallet.is_file() and os.access(args.wallet, os.X_OK), "wallet is not executable")
    require(args.nodes == len(TRANSPORT_KEYS), f"--nodes must be {len(TRANSPORT_KEYS)}: only that many transport keys are known")
    require(1024 <= args.port_base and args.port_base + args.nodes * 10 <= 65535, "port range invalid")
    require(args.target >= ACTIVATION + 80, f"--target must be >= {ACTIVATION + 80}")
    require(args.dilation >= 1, "--dilation must be positive")
    require(all(x > 0 for x in (args.timeout, args.phase_timeout, args.startup_timeout,
                               args.shutdown_grace, args.sample_every, args.max_finality_lag)), "budgets must be positive")
    require(bool(args.require_log), "--require-log must identify the D28 runtime")
    re.compile(args.require_log)
    if args.out is not None:
        args.out = args.out.expanduser().absolute()
        require(not os.path.lexists(args.out), f"output already exists: {args.out}")
        require(args.out.parent.is_dir(), "--out parent must exist")
    args.start_unix = int(time.time())
    template = (HERE / "node0.toml.in").read_text()
    render(template, args.out or Path("/NEW/d28-check"), 0, args, [])
    return template


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("check", "run", "selftest"))
    parser.add_argument("--binary", type=Path, help="freshly built native zebrad; never builds or installs")
    parser.add_argument("--wallet", type=Path, help="freshly built crosslink-wallet; never builds or installs")
    parser.add_argument("--out", type=Path, help="NEW directory (parent must exist); default new system-temp directory")
    parser.add_argument("--nodes", type=int, default=4, help="equal-stake finalizers (only 4 is supported)")
    parser.add_argument("--port-base", type=int, default=28000, help="five ports/node, stride 10, inside NEW namespace")
    parser.add_argument("--seed", default="d28-local", help="reproducible transport/finalizer identity seed prefix")
    parser.add_argument("--target", type=int, default=650, help="minimum final PoW height; may mine beyond it for catch-up")
    parser.add_argument("--dilation", type=int, default=90)
    parser.add_argument("--timeout", type=int, default=3600, help="whole network wall-clock budget (seconds)")
    parser.add_argument("--phase-timeout", type=int, default=600, help="individual readiness/progress/funding budget")
    parser.add_argument("--startup-timeout", type=int, default=180)
    parser.add_argument("--shutdown-grace", type=int, default=30)
    parser.add_argument("--sample-every", type=int, default=10, help="PoW blocks between mining samples")
    parser.add_argument("--max-finality-lag", type=int, default=40)
    parser.add_argument("--require-log", default="D28", help="required D28 startup log regex, on EVERY node")
    parser.add_argument("--late-finalizer", action="store_true")
    parser.add_argument("--offline-finalizer", action="store_true")
    parser.add_argument("--crash-restart", action="store_true", help="SIGKILL only the owned finalizer at the restart checkpoint")
    parser.add_argument("--_parent-netns", dest="parent_netns", help=argparse.SUPPRESS)
    return parser.parse_args(argv)


def selftest():
    class Tests(unittest.TestCase):
        def test_render(self):
            args = parse_args(["run", "--binary", "/not/executed"])
            args.start_unix = 123456
            template = (HERE / "node0.toml.in").read_text()
            all_ports = set()
            for i in range(args.nodes):
                p = ports(args.port_base, i)
                self.assertFalse(all_ports.intersection(p.values()))
                all_ports.update(p.values())
                cfg = tomllib.loads(render(template, Path('/NEW/space and "quote'), i, args,
                                          ["[::ffff:127.0.0.1]:28002:magic:key"]))
                self.assertEqual(cfg["state"]["cache_dir"], str(Path('/NEW/space and "quote') / f"node{i}" / "state"))
                self.assertFalse(cfg["network"]["cache_dir"])
                self.assertFalse(cfg["network"]["initial_testnet_peers"])
                self.assertTrue(cfg["state"]["network_connect_only"])
                self.assertFalse(cfg["mining"]["internal_miner"])
                self.assertEqual(cfg["state"]["network_identity_seed_string"], TRANSPORT_SEEDS[i])
                self.assertEqual(len(bytes.fromhex(cfg["state"]["explicit_bft_key_secret"])), 32)
                self.assertTrue(cfg["state"]["disable_shipped_slashforks"])
                self.assertEqual(cfg["stp"]["listen_addr"], f"127.0.0.1:{p['wallet_stp']}")
                self.assertEqual(cfg["lightwalletd"]["ready_port"], p["ready"])
                self.assertNotIn("crosslink", cfg)
                self.assertEqual(cfg["network"]["testnet_parameters"]["activation_heights"]["FeaturenetUpgrade2"], ROSTER)
                self.assertGreater(ROSTER, STAKING + 65)
            with self.assertRaises(Failure):
                render(template, Path("/NEW"), 0, args, ["[::1]:1:magic:key"])

        def test_sections(self):
            text = '[a]\nport = 1\n[b]\nport = 2\n'
            cfg = tomllib.loads(set_key(text, "a", "port", 3))
            self.assertEqual(cfg, {"a": {"port": 3}, "b": {"port": 2}})
            with self.assertRaises(Failure):
                set_key('[a]\nx=1\nx=2\n', "a", "x", 3)

        def test_binary_is_pinned_across_source_replacement(self):
            with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                root = Path(temp)
                source = root / "build-output"
                source.write_bytes(b"first executable")
                out = new_output(root / "run")
                pinned, digest = pin_binary(source, out)
                source.write_bytes(b"next build")
                self.assertEqual(pinned.read_bytes(), b"first executable")
                self.assertEqual(digest, hashlib.sha256(b"first executable").hexdigest())
                self.assertTrue(os.access(pinned, os.X_OK))
                self.assertEqual(pinned.stat().st_mode & 0o222, 0)
                with self.assertRaises(FileExistsError):
                    pin_binary(source, out)
                self.assertEqual(pinned.read_bytes(), b"first executable")

        def test_final_hash_uses_existing_rpc_byte_order(self):
            raw = list(range(32))
            self.assertEqual(pow_hash_display(raw), bytes(raw)[::-1].hex())
            self.assertNotEqual(pow_hash_display(raw), bytes(raw).hex())
            for invalid in (raw[:-1], raw + [0], [True] * 32, [256] * 32, "not a byte array"):
                with self.assertRaises(Failure):
                    pow_hash_display(invalid)

        def test_output_refusal(self):
            with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                root = Path(temp)
                out = new_output(root / "new")
                sentinel = out / "keep"
                sentinel.write_text("unchanged")
                with self.assertRaises(Failure):
                    new_output(out)
                self.assertEqual(sentinel.read_text(), "unchanged")
                link = root / "dangling"
                try:
                    link.symlink_to(root / "missing")
                except OSError:
                    # Windows grants symbolic links only to a privileged account.
                    if not WINDOWS:
                        raise
                    return
                with self.assertRaises(Failure):
                    new_output(link)

        def test_certificate(self):
            raw = list(bytes([7]) * 32 + (9).to_bytes(8, "little") + (0x80000003).to_bytes(4, "little"))
            sig = {"pub_key": [1] * 32, "vote_signature": [2] * 64}
            pointer = {"vote_for_block_without_finalizer_public_key": raw, "signatures": [sig]}
            cert = certificate(pointer)
            self.assertEqual((cert["height"], cert["round"], cert["signers"]), (9, 3, 1))
            seen = {}
            remember_decision(seen, cert)
            remember_decision(seen, dict(cert, signers=2))  # different valid signer subsets are allowed
            with self.assertRaises(Failure):
                remember_decision(seen, dict(cert, hash="different"))
            with self.assertRaises(Failure):
                certificate(dict(pointer, signatures=[sig, sig]))
            with self.assertRaises(Failure):
                certificate(dict(pointer, signatures=[]))
            with self.assertRaises(Failure):
                certificate(dict(pointer, vote_for_block_without_finalizer_public_key=raw[:43]))

        def test_accepted_header_pointer_uses_unchanged_chain_encoding(self):
            key = bytes(range(32))
            vote = bytes([7]) * 32 + (9).to_bytes(8, "little") + (0x80000003).to_bytes(4, "little")
            pointer = vote + (1).to_bytes(2, "little") + key + bytes([2]) * 64
            for version in (5, 0xa0000000):  # direct and bit-reversed version encodings
                prefix = version.to_bytes(4, "little") + bytes(136)
                for size in (36, 1344):
                    length = bytes([size]) if size < 253 else b"\xfd" + size.to_bytes(2, "little")
                    raw = prefix + length + bytes(size) + pointer
                    decoded = header_pointer(raw.hex())
                    self.assertEqual(decoded["vote_for_block_without_finalizer_public_key"], list(vote))
                    self.assertEqual(decoded["signatures"][0]["pub_key"], key[::-1].hex())
                    self.assertEqual(certificate(decoded), {"height": 9, "hash": "07" * 32,
                                     "round": 3, "signers": 1})
                    for damaged in (raw[:-1], raw + b"\x00", raw[:140], raw[:141]):
                        with self.assertRaises(Failure):
                            header_pointer(damaged.hex())
            prefix = (5).to_bytes(4, "little") + bytes(136)
            for damaged in (prefix + b"\xfd\x24\x00" + bytes(36) + pointer,
                            prefix + b"\x24" + bytes(36) + vote + (257).to_bytes(2, "little"),
                            prefix + b"\x24" + bytes(35), prefix + b"\xff"):
                with self.assertRaises(Failure):
                    header_pointer(damaged.hex())
            legacy = (4).to_bytes(4, "little") + bytes(136) + b"\x24" + bytes(36)
            self.assertIsNone(header_pointer(legacy.hex()))
            with self.assertRaises(Failure):
                header_pointer((legacy + pointer).hex())
            with self.assertRaises(Failure):
                header_pointer("not hex")

        def test_environment(self):
            with mock.patch.dict(os.environ, {"ZEBRA_STATE__CACHE_DIR": "/existing", "NEXTEST_TEST_GLOBAL_SLOT": "2",
                                             "SENTRY_DSN": "secret", "DISPLAY": ":0"}):
                env = clean_env(Path("/NEW/home"))
            self.assertNotIn("ZEBRA_STATE__CACHE_DIR", env)
            self.assertNotIn("NEXTEST_TEST_GLOBAL_SLOT", env)
            self.assertNotIn("SENTRY_DSN", env)
            self.assertNotIn("DISPLAY", env)
            self.assertEqual(env["HOME"], str(Path("/NEW/home")))

        def test_reaped_pid_never_signalled(self):
            with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                args = parse_args(["run"])
                node = Node(0, Path(temp), args, time.monotonic() + 2)
                node.proc = mock.Mock(returncode=0)
                node.proc.poll.return_value = 0
                with mock.patch(__name__ + ".signal_node") as kill:
                    node.stop(strict=False)
                    node.stop(strict=False)
                    kill.assert_not_called()

        @unittest.skipIf(WINDOWS, "Windows signals a node through its console")
        def test_signals_go_to_the_process_group(self):
            proc = mock.Mock(pid=123456)
            with mock.patch("os.killpg") as kill:
                signal_node(proc)
                signal_node(proc, crash=True)
            self.assertEqual(kill.call_args_list, [mock.call(proc.pid, signal.SIGINT),
                                                  mock.call(proc.pid, signal.SIGKILL)])

        @unittest.skipIf(WINDOWS, "Windows has no network namespace")
        def test_namespace_host_refused(self):
            args = parse_args(["run"])
            args.parent_netns = "same"
            with mock.patch(__name__ + ".netns_id", return_value="same"), mock.patch("subprocess.run") as launch:
                with self.assertRaises(Failure):
                    enter_namespace(args)
                launch.assert_not_called()

        @unittest.skipIf(WINDOWS, "Windows has no network namespace")
        def test_namespace_only_loopback(self):
            args = parse_args(["run"])
            args.parent_netns = "parent"
            with mock.patch(__name__ + ".netns_id", return_value="child"), \
                    mock.patch("shutil.which", return_value="/usr/bin/ip"), \
                    mock.patch("subprocess.check_output") as links, mock.patch("subprocess.run") as launch:
                links.return_value = b'[{"ifname":"lo"},{"ifname":"eth0"}]'
                with self.assertRaises(Failure):
                    enter_namespace(args)
                launch.assert_not_called()
                links.return_value = b'[{"ifname":"lo"}]'
                enter_namespace(args)
                launch.assert_called_once_with(["/usr/bin/ip", "link", "set", "lo", "up"], check=True)

        def test_launch_owns_process_and_preserves_boots(self):
            with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                args = parse_args(["run", "--binary", "/never/executed"])
                node = Node(0, Path(temp), args, time.monotonic() + 2)
                proc = mock.Mock(pid=123456, returncode=0)
                proc.poll.return_value = None
                with mock.patch("subprocess.Popen", return_value=proc) as launch, \
                        mock.patch(__name__ + ".signal_node") as kill:
                    node.start("first config")
                    self.assertEqual(launch.call_args.args[0][-1:], ["start"])
                    if WINDOWS:
                        self.assertEqual(launch.call_args.kwargs["creationflags"], subprocess.CREATE_NEW_CONSOLE)
                    else:
                        self.assertTrue(launch.call_args.kwargs["start_new_session"])
                    self.assertEqual(launch.call_args.kwargs["cwd"], node.path)
                    node.stop()
                    node.start("second config")
                    node.stop(crash=True)
                    self.assertEqual(kill.call_args_list, [mock.call(proc, False), mock.call(proc, True)])
                self.assertEqual((node.path / "boot1.toml").read_text(), "first config")
                self.assertEqual((node.path / "boot2.toml").read_text(), "second config")
                self.assertTrue((node.path / "boot1.log").exists())
                self.assertTrue((node.path / "boot2.log").exists())

        def test_offline_progress_uses_current_survivor_maximum(self):
            with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                net = Network(parse_args(["run"]), Path(temp), "unused")
                survivors = [mock.Mock(index=i, proc=object()) for i in range(3)]
                survivors[0].rpc.side_effect = [{"height": 30}, 500]
                survivors[1].rpc.return_value = {"height": 31}
                survivors[2].rpc.return_value = {"height": 29}
                stopped = mock.Mock(index=3, proc=None)
                net.nodes, net.source = survivors + [stopped], survivors[0]
                with mock.patch(__name__ + ".certificate", side_effect=lambda value: value), \
                        mock.patch.object(net, "progress", return_value=33) as progress:
                    self.assertEqual(net.progress_with_one_offline(), 33)
                progress.assert_called_once_with("quorum progresses with one offline", 520, 33)
                stopped.rpc.assert_not_called()
                for node in survivors[1:]:
                    node.rpc.assert_called_once_with("get_tfl_fat_pointer_to_bft_chain_tip")

        def test_restart_witness_requires_new_height_and_correct_signer(self):
            for before, peer_height in ((20, 12), (12, 20)):
                with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                    net = Network(parse_args(["run"]), Path(temp), "unused")
                    key = bytes(range(32))
                    source = mock.Mock(index=0, proc=object())
                    victim = mock.Mock(index=3, proc=object(), finalizer="fixture-finalizer")
                    def rpc(method, params=None):
                        if method == "get_tfl_roster_with_addresses":
                            return [{"finalizer_address": victim.finalizer, "pub_key": key.hex()}]
                        return {"height": peer_height}
                    source.rpc.side_effect = rpc
                    victim.rpc.return_value = {"height": peer_height - 1}
                    net.nodes, net.source = [source, victim], source
                    floor = max(before, peer_height)
                    def sample(height, signer):
                        return [{"node": 0, "certificate": {"height": height},
                                 "pointer": {"signatures": [{"pub_key": signer}]}}]
                    attempts = [sample(floor, key.hex()),
                                sample(floor + 1, key[::-1].hex()),  # wrong serde byte order
                                sample(floor + 2, key.hex())]
                    def wait(what, predicate, mine=False):
                        self.assertTrue(mine)
                        self.assertIsNone(predicate())
                        self.assertIsNone(predicate())
                        return predicate()
                    with mock.patch(__name__ + ".certificate", side_effect=lambda value: value), \
                            mock.patch.object(net, "sample", side_effect=attempts), \
                            mock.patch.object(net, "wait", side_effect=wait):
                        witness = net.restarted_signer_witness(victim, before)
                    self.assertEqual(witness["post_restart_floor"], floor)
                    self.assertEqual(witness["certificate"]["height"], floor + 2)
                    self.assertEqual(witness["observed_by"], 0)
                    self.assertTrue((Path(temp) / "restart-signer.json").is_file())

        def test_checkpoint_requires_actual_shared_nonnull_accepted_pointer(self):
            with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                net = Network(parse_args(["run"]), Path(temp), "unused")
                prefix = (5).to_bytes(4, "little") + bytes(136) + b"\x24" + bytes(36)
                vote = bytes([7]) * 32 + (9).to_bytes(8, "little") + (0x80000003).to_bytes(4, "little")
                raw = (prefix + vote + b"\x01\x00" + bytes([1]) * 32 + bytes([2]) * 64).hex()
                source = mock.Mock(index=0, proc=object())
                peer = mock.Mock(index=1, proc=object())
                source.rpc.side_effect = lambda method, params: "accepted-hash" if method == "getblockhash" else raw
                peer.rpc.side_effect = source.rpc.side_effect
                net.nodes, net.source, net.seen = [source, peer], source, {9: "07" * 32}
                checkpoint = net.accepted_checkpoint(ACTIVATION, 9)
                self.assertEqual(checkpoint["certificate"]["height"], 9)
                self.assertTrue((Path(temp) / "accepted-carrier.json").is_file())
                net.seen[9] = "08" * 32
                with self.assertRaises(Failure):
                    net.accepted_checkpoint(ACTIVATION, 9)
                net.seen[9] = "07" * 32
                peer.rpc.side_effect = lambda method, params: "accepted-hash" if method == "getblockhash" else raw + "00"
                with self.assertRaises(Failure):
                    net.accepted_checkpoint(ACTIVATION, 9)
                raw = (prefix + bytes(46)).hex()
                with self.assertRaises(Failure):
                    net.accepted_checkpoint(ACTIVATION, 9)

        def test_sample_late_catchup_orders_finality_before_tip(self):
            with tempfile.TemporaryDirectory(prefix="d28-selftest-") as temp:
                args = parse_args(["run"])
                net = Network(args, Path(temp), "unused")
                seen_finality = []
                def rpc(method, params=None):
                    if method == "get_tfl_fat_pointer_to_bft_chain_tip":
                        return None
                    if method == "get_tfl_final_block_height_and_hash":
                        seen_finality.append(True)
                        return {"height": 20, "hash": list(range(32))}
                    if method == "getblockcount":
                        return 30 if seen_finality else 10
                    if method == "getblockhash":
                        return bytes(range(32))[::-1].hex()
                    if method == "get_tfl_recency_status":
                        return {"my_height": 1, "my_round": 2, "my_step": 1}
                    self.fail(f"unexpected RPC {method}")
                fake = mock.Mock(index=0, proc=object())
                fake.rpc.side_effect = rpc
                net.nodes, net.source = [fake], fake
                with mock.patch(__name__ + ".say"):
                    rows = net.sample("catchup-fixture")
                self.assertEqual(rows[0]["pow_height"], 30)
                self.assertEqual(rows[0]["runtime"], {"my_height": 1, "my_round": 2, "my_step": 1})
                self.assertTrue((Path(temp) / "samples.jsonl").is_file())

    result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Tests))
    return 0 if result.wasSuccessful() else 1


def main():
    args = parse_args()
    if args.command == "selftest":
        return selftest()
    template = preflight(args)
    if args.command == "check":
        say(f"CHECK: executable={args.binary}; template/config/ports valid; unshare and ip found")
        say("No node, namespace, socket or output created. Namespace permission and binary compatibility are NOT tested.")
        return 0
    enter_namespace(args)
    root = new_output(args.out)
    say(f"evidence directory: {root} (always preserved)")
    source_binary = args.binary
    args.binary, binary_hash = pin_binary(source_binary, root)
    source_wallet = args.wallet
    args.wallet, wallet_hash = pin_binary(source_wallet, root, "crosslink-wallet")
    manifest = {"arguments": {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()},
                "source_binary": str(source_binary), "binary_sha256": binary_hash,
                "source_wallet": str(source_wallet), "wallet_sha256": wallet_hash,
                "network_namespace": netns_id(), "template_sha256": hashlib.sha256(template.encode()).hexdigest(),
                "started": time.time()}
    dump(root / "manifest.json", manifest)
    network = Network(args, root, template)
    def interrupted(signum, _frame):
        raise Failure(f"interrupted by signal {signum}")
    signals = (signal.SIGINT, signal.SIGTERM) if WINDOWS else (signal.SIGINT, signal.SIGTERM, signal.SIGALRM)
    for sig in signals:
        signal.signal(sig, interrupted)
    # Blocking waits are bounded by the deadline, but this stops a stuck one; cleanup then runs.
    if WINDOWS:
        # Windows has no alarm signal: a timer interrupts the main thread as Ctrl-C would.
        alarm = threading.Timer(args.timeout + 5, _thread.interrupt_main)
        alarm.daemon = True
        alarm.start()
    else:
        signal.alarm(args.timeout + 5)
    result = {"status": "FAIL"}
    try:
        result = network.run()
    except (Failure, OSError, ValueError, KeyError) as error:
        result["error"] = f"{type(error).__name__}: {error}"
        say(result["error"])
    finally:
        # Ignore repeated interrupts during bounded child cleanup; never abandon live children.
        for sig in signals:
            signal.signal(sig, signal.SIG_IGN)
        try:
            network.wallet.stop()
        except (OSError, subprocess.TimeoutExpired) as error:
            result["status"] = "FAIL"
            result.setdefault("cleanup_errors", []).append(str(error))
        for node in network.nodes:
            try:
                node.stop(strict=False)
            except (OSError, subprocess.TimeoutExpired) as error:
                result["status"] = "FAIL"
                result.setdefault("cleanup_errors", []).append(str(error))
        result["exits"] = {f"node{n.index}": n.exits for n in network.nodes}
        result["elapsed_seconds"] = time.time() - manifest["started"]
        dump(root / "result.json", result)
        say(f"{result['status']}: evidence preserved at {root}")
    return 0 if result["status"] == "PASS" else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (Failure, OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"SETUP FAILED: {error}", file=sys.stderr)
        raise SystemExit(2)
