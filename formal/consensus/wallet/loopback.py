"""Match ordinary HTTP wallet queries to the state rows of an isolated Regtest node."""

import base64
from http.client import HTTPConnection
import json
import os
import re
import socket
import subprocess
import time

from traces.wallet import identity, number

MODES = ("on", "off", "open-failure")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def configure(directory, grpc, ready):
    path = directory / "zebrad.toml"
    path.write_text(f"""[network]
network = "Regtest"
listen_addr = "127.0.0.1:0"
initial_mainnet_peers = []
initial_testnet_peers = []
cache_dir = false
legacy_network = false
[state]
cache_dir = {json.dumps(str(directory / "state"))}
seed_file = {json.dumps(str(directory / "identity/secret.seed"))}
ephemeral = true
[rpc]
listen_addr = "127.0.0.1:0"
cookie_dir = {json.dumps(str(directory))}
enable_cookie_auth = true
[stp]
listen_addr = "127.0.0.1:0"
[lightwalletd]
listen_addr = "127.0.0.1:{grpc}"
ready_port = {ready}
""", encoding="utf-8")
    return path


def ready_rpc_port(process, log):
    deadline = time.monotonic() + 20
    while process.poll() is None and time.monotonic() < deadline:
        text = log.read_text(encoding="utf-8")
        match = re.search(r"Opened RPC endpoint at 127\.0\.0\.1:(\d+)", text)
        if match and "NewNet: committed genesis " in text:
            return int(match[1])
        time.sleep(0.05)
    raise ValueError(f"isolated node did not open loopback RPC and commit genesis. See {log}")


def requests(port, cookie):
    authorization = "Basic " + base64.b64encode(cookie).decode("ascii")
    exchanges = []

    def call(method, params):
        seq = len(exchanges) + 1
        request = dict(jsonrpc="2.0", id=seq, method=method, params=params)
        client = HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            client.request("POST", "/", json.dumps(request),
                           {"Content-Type": "application/json", "Authorization": authorization})
            response = client.getresponse()
            reply = json.loads(response.read())
        finally:
            client.close()
        require(response.status == 200 and reply.get("jsonrpc") == "2.0"
                and reply.get("id") == seq and "result" in reply and "error" not in reply,
                f"missing successful HTTP JSON-RPC reply to {method}")
        exchanges.append(dict(request=request, reply=reply))
        return reply["result"]

    best = identity(call("getbestblockhash", []))
    block = call("getblock", [best, 1])
    header = call("getblockheader", [best, True])
    tx = identity(block["tx"][0])
    require(block["hash"] == header["hash"] == best
            and number(block["height"]) == number(header["height"]) == 0
            and number(header["confirmations"]) == 1
            and call("get_tfl_final_block_hash", []) is None
            and call("get_tfl_final_block_height_and_hash", []) is None,
            "expected one genesis block and no local finality marker")
    missing = "ab" * 32
    require(missing not in (best, tx), "unknown query collides with genesis")
    block_method = "get_tfl_block_finality_from_hash"
    tx_method = "get_tfl_tx_finality_from_hash"
    block_status = call(block_method, [best])
    missing_block = call(block_method, [missing])
    mined = call(tx_method, [tx])
    missing_tx = call(tx_method, [missing])
    require([block_status, missing_block, mined, missing_tx]
            == ["NotYetFinalized", "CantBeFinalized", "NotYetFinalized", None],
            "unexpected ordinary wallet replies at the genesis view")
    state = [
        f"Block {best} 0:{best} - 0 {block_status}",
        f"Block {missing} 0:{best} - - {missing_block}",
        f"Tx {tx} {best} - 0 1 {mined}",
        f"Tx {missing} {best} unread - - None",
    ]
    return exchanges, state


def collect(binary, directory, mode):
    directory.mkdir()
    trace = directory / "wallet.trace"
    log = directory / "node.log"
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("ZEBRA_", "CROSSLINK_"))
           and not k.endswith(("_TRACE", "_TRACE_DECISIONS"))}
    if mode != "off":
        if mode == "open-failure":
            trace.mkdir()
        env["WALLET_TRACE"] = str(trace)
    with socket.socket() as grpc, socket.socket() as ready:
        grpc.bind(("127.0.0.1", 0))
        ready.bind(("127.0.0.1", 0))
        config = configure(directory, grpc.getsockname()[1], ready.getsockname()[1])
    with log.open("w", encoding="utf-8") as output:
        process = subprocess.Popen([binary, "-c", config, "start"], cwd=directory, env=env,
                                   stdout=output, stderr=subprocess.STDOUT)
        try:
            port = ready_rpc_port(process, log)
            exchanges, state = requests(port, (directory / ".cookie").read_bytes().strip())
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
    (directory / "http.json").write_text(json.dumps(exchanges, indent=2) + "\n", encoding="utf-8")
    if mode == "open-failure":
        diagnostic = log.read_text(encoding="utf-8")
        require("cannot open trace" in diagnostic and "WALLET_TRACE" in diagnostic,
                "missing wallet recorder-open failure")
    elif mode == "off":
        require(not trace.exists(), "disabled recorder created a capture")
    return exchanges, state


def match_state(text, state):
    require(text == "Wallet 1\n" + "\n".join(state) + "\n",
            "state probes differ from the ordinary HTTP queries or their replies")


def audit_loopback(binary, directory):
    binary, directory = binary.resolve(strict=True), directory.resolve(strict=True)
    captures = [collect(binary, directory / mode, mode) for mode in MODES]
    require(captures[0] == captures[1] == captures[2],
            "ordinary HTTP results differ across wallet recorder modes")
    state = captures[0][1]
    text = (directory / "on/wallet.trace").read_text(encoding="utf-8")
    match_state(text, state)
    rows = text.splitlines(keepends=True)
    for damaged in (rows[:1] + rows[2:], rows[:2] + rows[1:],
                    [*rows[:-2], rows[-2].replace("NotYetFinalized", "Finalized"), rows[-1]]):
        try:
            match_state("".join(damaged), state)
        except ValueError:
            continue
        raise ValueError("accepted a missing, duplicate or incorrect ordinary HTTP state probe")
    print(f"Matched {len(state)} recorded state rows to ordinary HTTP replies.")
    print(f"All {len(captures[0][0])} HTTP replies agreed across the three recorder modes.")
