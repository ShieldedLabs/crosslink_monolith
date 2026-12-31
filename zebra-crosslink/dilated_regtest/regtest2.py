"""Two finalizers on a time-dilated regtest, from genesis to BFT finality, in under two minutes.

  python -I regtest2.py prep <crosslink-wallet>
  python -I regtest2.py run <new output folder> <zebrad> <crosslink-wallet>

It runs at Nightly's own heights. Each node has a wallet, which gets a faucet payment, bonds to
its node's finalizer and publishes that finalizer's hot key.

prep makes the two wallets' transport identities once, under out/regtest2_ids (the wallet waits
20 s for an absent node). Only processes started here are stopped, by their own handles. Exit 0 is
a pass.
"""
import json, os, re, shutil, subprocess, sys, threading, time, urllib.error, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

TREE = Path(__file__).resolve().parent
IDS = TREE / "out" / "regtest2_ids"
LIMIT = float(os.environ.get("LIMIT", 112))   # Seconds from the first node's start to the last one's end.
TEARDOWN = 6
NODES = (0, 1)
SEEDS = ("This is node one.", "This is node two.")
KEYS = ("a_X7fW19cD-SRcKvYO6032rXALdcLx7LHvdp0CByW7I", "n3wA8tTe6ZQ0DUDUR1l6pfNCo3Qhl0HtpuuS4v3Ct_I")
BASE = 28000
BOND = 10_000_000
CROSSLINK = 150   # Nightly's activation height. Regtest has no Crosslink unless its config names one.
HTTP = urllib.request.build_opener(urllib.request.ProxyHandler({}))
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)   # Only Windows has it.

procs, T0, END = {}, 0.0, 0.0


class Failure(Exception):
    pass


def say(message):
    print(f"[{time.monotonic() - T0:6.1f} s] {message}", flush=True)


def port(n, k):
    return BASE + 10 * n + k


def call(p, method, params=(), timeout=60):
    left = END - time.monotonic()
    if left <= 0:
        raise Failure(f"out of time (in {method})")
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": list(params)}).encode()
    request = urllib.request.Request(f"http://127.0.0.1:{p}", body, {"content-type": "application/json"})
    try:
        with HTTP.open(request, timeout=min(timeout, left)) as response:
            reply = json.load(response)
    except urllib.error.HTTPError as error:
        reply = json.loads(error.read())
    if reply.get("error") is not None:
        raise ValueError(f"{method}: {reply['error']}")
    return reply["result"]


def node(n, method, *params):
    return call(port(n, 0), method, params)


def wallet(n, method, *params):
    return call(port(n, 6), method, params)


def alive():
    for name, proc in procs.items():
        if proc.poll() is not None:
            raise Failure(f"{name} exited with {proc.returncode}")


def wait(what, predicate, mine=False, pause=0.2):
    last = None
    while True:
        if time.monotonic() >= END:
            raise Failure(f"out of time: {what} (last error: {last})")
        alive()
        try:
            result = predicate()
            if result:
                return result
        except (OSError, ValueError, KeyError, TypeError) as error:
            last = error
        if mine:
            node(0, "generate", 1)
        time.sleep(pause)


def tip(n):
    return node(n, "getblockcount")


def mine_to(height):
    while (h := tip(0)) < height:
        node(0, "generate", min(height - h, 100))


def set_key(text, section, key, value):
    lines, header, entry = text.splitlines(), f"[{section}]", f"{key} = {json.dumps(value)}"
    if header not in [line.strip() for line in lines]:
        return text.rstrip() + f"\n\n{header}\n{entry}\n"
    start = [line.strip() for line in lines].index(header)
    end = next((i for i in range(start + 1, len(lines)) if lines[i].lstrip().startswith("[")), len(lines))
    found = [i for i in range(start + 1, end) if re.match(rf"\s*{re.escape(key)}\s*=", lines[i])]
    if found:
        lines[found[0]] = entry
    else:
        lines.insert(end, entry)
    return "\n".join(lines) + "\n"


def config(root, n, started):
    home = root / f"node{n}"
    text = (TREE / "node0.toml.in").read_text().replace("@ROOT@", root.as_posix()).replace("@START@", str(started))
    text, cut = re.subn(r"(?m)^\[network\.testnet_parameters\.crosslink\]\n(?:(?!\[).*\n)*", "", text)
    if cut != 1 or "bootstrap" in text:
        raise Failure("the template's crosslink table was not removed")
    other = 1 - n
    for section, fields in {
        "stp": {"listen_addr": f"127.0.0.1:{port(n, 5)}", "seed": f"regtest2:{n}",
                "control_keys": [(IDS / f"w{n}" / "stp_key.txt").read_text().strip()]},
        "lightwalletd": {"public": False, "listen_addr": f"127.0.0.1:{port(n, 3)}", "ready_port": port(n, 4)},
        "network": {"cache_dir": False, "listen_addr": f"127.0.0.1:{port(n, 1)}"},
        "rpc": {"listen_addr": f"127.0.0.1:{port(n, 0)}", "cookie_dir": (home / "state").as_posix()},
        "state": {"cache_dir": (home / "state").as_posix(), "seed_file": (home / "node.seed").as_posix(),
                  "bft_public_address": f"127.0.0.1:{port(n, 2)}", "network_identity_seed_string": SEEDS[n],
                  "network_local_port": port(n, 2), "network_connect_only": True,
                  "network_initial_peers": [f"[::ffff:127.0.0.1]:{port(other, 2)}:ibsdmsFQ:{KEYS[other]}"]},
        "mining": {"internal_miner": False},
        "network.testnet_parameters.activation_heights": {"Crosslink": CROSSLINK},
    }.items():
        for key, value in fields.items():
            text = set_key(text, section, key, value)
    return text


def spawn(name, argv, cwd, log):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ZEBRA_", "CROSSLINK_"))}
    env["RUST_BACKTRACE"] = "1"
    with log.open("wb") as out:
        procs[name] = subprocess.Popen([str(a) for a in argv], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                       stdout=out, stderr=subprocess.STDOUT, creationflags=NO_WINDOW)
    say(f"{name} pid={procs[name].pid}")


def text_of(root, name):
    return (root / name / "log.txt").read_text(errors="replace")


def stop_all():
    for name, proc in sorted(procs.items(), reverse=True):   # Wallets before nodes.
        if proc.poll() is None:
            proc.kill()
    for proc in procs.values():
        proc.wait(timeout=10)


def certificate_signers(raw):
    """How many signatures the certificate after a raw block's header names, and its BFT height."""
    version = int.from_bytes(raw[:4], "little")
    if version & 0xFFFF0000:
        version = int(f"{version:032b}"[::-1], 2)
    at = 140
    length = raw[at]
    at += 1
    if length == 253:
        length = int.from_bytes(raw[at:at + 2], "little")
        at += 2
    at += length
    if version < 5:
        return 0, 0
    return sum(b.bit_count() for b in raw[at + 44:at + 60]), int.from_bytes(raw[at + 32:at + 40], "little")


def prep(wallet_exe):
    IDS.mkdir(parents=True, exist_ok=True)
    jobs = []
    for n in NODES:
        d = IDS / f"w{n}"
        d.mkdir(exist_ok=True)
        (d / "wallet.toml").write_text("")
        jobs.append((d, subprocess.Popen(
            [wallet_exe, "--config", str(d / "wallet.toml"), "--stp",
             "[::ffff:127.0.0.1]:9:ibsdmsFQ:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
             "--seed-file", str(d / "wallet.seed"), "control", "finalizer-pubkey"],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, creationflags=NO_WINDOW)))
    for d, proc in jobs:
        out = proc.communicate(timeout=90)[0]
        key = re.search(r"wallet STP client key: (\S+)", out)
        if not key:
            raise Failure(f"no client key: {out[-400:]}")
        (d / "stp_key.txt").write_text(key[1])
        print(d.name, "ready")


def run(root, zebrad, wallet_exe):
    staking, roster, finality = CROSSLINK, 300, 401   # Nightly's own, which a config without the table gets.
    started = int(time.time())
    for n in NODES:
        home = root / f"node{n}"
        home.mkdir()
        (home / "node.seed").write_bytes(bytes([n + 1]) * 32)
        (home / "node.toml").write_text(config(root, n, started))
        spawn(f"node{n}", [zebrad, "-c", home / "node.toml", "start"], home, home / "log.txt")

    def found(n, pattern):
        match = re.search(pattern, text_of(root, f"node{n}"))
        return match and match[1]
    finalizers = [wait(f"node{n}'s finalizer address", lambda: found(n, r" event=finalizer\.address [^\n]*?\baddress=(zfin[a-z0-9]*1[02-9ac-hj-np-z]+)")) for n in NODES]
    stp = [wait(f"node{n}'s STP address", lambda: found(n, r'Crosslink STP address: ([^\s"]+)')) for n in NODES]
    for n in NODES:
        wait(f"node{n}'s RPC", lambda: tip(n) >= 0)
    say("both nodes answer")

    # The faucet's first shield needs ripe coinbase; a try without it waits 15 s for the next.
    node(0, "generate", 110)
    for n in NODES:
        home = root / f"wallet{n}"
        home.mkdir()
        shutil.copy(IDS / f"w{n}" / "stp_identity.key", home)
        (home / "wallet.toml").write_text("")
        spawn(f"wallet{n}", [wallet_exe, "--headless", "--config", home / "wallet.toml", "--stp", stp[n],
                             *(["--faucet"] if n == 0 else []), "--rpc-listen", f"127.0.0.1:{port(n, 6)}",
                             "--seed-file", home / "wallet.seed"], home, home / "log.txt")
    funds = lambda n: wallet(n, "wallet_spendable_funds")
    address = [wait(f"wallet{n}'s first sync", lambda: funds(n)["address"]) for n in NODES]
    say(f"both wallets synced; tip {tip(0)}")
    pool = lambda: len(node(0, "getrawmempool"))
    wait("the faucet's shield in the mempool", pool)
    node(0, "generate", 3)
    wait("the faucet to scan its shield", lambda: funds(0)["tip_height"] >= tip(0))
    time.sleep(1)
    for n in NODES:
        wallet(0, "requestfaucetdonation", {"address": address[n]})
    need = BOND + 1_000_000
    asked = time.monotonic()

    def funded():
        nonlocal asked
        if pool():
            node(0, "generate", 2)
        if all(funds(n)["spendable_zats"] >= need for n in NODES):
            return True
        if time.monotonic() - asked > 10:
            asked = time.monotonic()
            for n in NODES:
                if funds(n)["spendable_zats"] < need:
                    try:
                        wallet(0, "requestfaucetdonation", {"address": address[n]})
                    except ValueError:
                        pass
            node(0, "generate", 1)
        return False
    wait("both wallets funded", funded)
    say(f"both wallets funded; tip {tip(0)}")
    if tip(0) >= staking:
        raise Failure("funding ran past the staking height")

    mine_to(staking)
    say(f"reached the staking height {staking}; node1 at {tip(1)}")

    def act(what, commands):
        for n in NODES:
            wait(f"wallet{n} to reach the tip", lambda: funds(n)["tip_height"] >= tip(0) and tip(n) >= tip(0))
        with ThreadPoolExecutor(2) as threads:
            replies = list(threads.map(lambda n: wallet(n, "wallet_staking_action", commands[n]), NODES))
        ids = [reply["txid"] for reply in replies]
        say(f"{what} sent: " + ", ".join(i[:12] for i in ids))
        wait(f"{what} in node 0's mempool", lambda: all(i in node(0, "getrawmempool") for i in ids))
        node(0, "generate", 1)
        heights = [wait(f"{what} mined", lambda: node(0, "getrawtransaction", i, 1).get("height"), mine=True) for i in ids]
        say(f"{what} mined at {heights}")
        if max(heights) > roster:
            raise Failure(f"{what} mined after the roster height {roster}")
    act("bonds", [{"Create": {"amount_zats": BOND, "target_finalizer": f}} for f in finalizers])
    wait("the bonds' change spendable", lambda: all(funds(n)["spendable_zats"] >= 500_000 for n in NODES), mine=True)
    act("hot keys", [{"PublishHotKey": {"key_version": 0}}] * 2)

    mine_to(finality)
    say(f"reached the finality height {finality}; node1 at {tip(1)}")
    decided = lambda n: text_of(root, f"node{n}").count("event=bft.certificate_committed ")
    final = lambda n: (node(n, "get_tfl_final_block_height_and_hash") or {"height": 0})["height"]
    first = None

    def settled():
        nonlocal first
        counts, finals = [decided(n) for n in NODES], [final(n) for n in NODES]
        if first is None and min(counts) >= 1:
            first = True
            say(f"first TFC on both nodes; decisions {counts}, final heights {finals}, tip {tip(0)}")
        return min(counts) >= 6 and min(finals) > finality and tip(0) >= finality + 12
    wait("finality past the bootstrap on both nodes", settled, mine=True, pause=0.4)
    say(f"tips {[tip(n) for n in NODES]}, final heights {[final(n) for n in NODES]}, decisions {[decided(n) for n in NODES]}")

    # A block both nodes hold, below both final heights, and a mined block that carries a certificate.
    low = min(final(n) for n in NODES)
    hashes = [node(n, "getblockhash", low) for n in NODES]
    if len(set(hashes)) != 1:
        raise Failure(f"the nodes differ at final height {low}: {hashes}")
    say(f"both hold {hashes[0][:16]}... at height {low}")
    carried = []
    for h in range(finality, tip(1) + 1):
        signers, height = certificate_signers(bytes.fromhex(node(1, "getblock", str(h), 0)))
        if signers:
            carried.append((h, height, signers))
    say(f"PoW blocks carrying a certificate, as (PoW height, BFT height, signers): {carried[:8]}")
    if not carried:
        raise Failure("no PoW block carries a certificate")
    return low


def main():
    global T0, END
    T0 = time.monotonic()
    if sys.argv[1] == "prep":
        END = T0 + 100
        prep(sys.argv[2])
        return 0
    root, zebrad, wallet_exe = Path(sys.argv[2]), sys.argv[3], sys.argv[4]
    root.mkdir()
    END = T0 + LIMIT - TEARDOWN
    # Whatever the main thread is stuck in, the children end inside the limit.
    guard = threading.Timer(LIMIT - 2, lambda: [p.kill() for p in procs.values() if p.poll() is None])
    guard.daemon = True
    guard.start()
    status = "FAIL"
    try:
        run(root, zebrad, wallet_exe)
        status = "PASS"
    except Exception as error:   # Report any fault, then still stop every child below.
        say(f"{type(error).__name__}: {error}")
    finally:
        stop_all()
        guard.cancel()
    for name in procs:
        text = text_of(root, name)
        errors = [line for line in text.splitlines() if " level=ERROR " in line or "panicked" in line]
        if name.startswith("node") and errors:
            status = "FAIL"
        for line in errors[:4]:
            print(f"  {name}: {line[:260]}")
        print(f"  {name}: {len(errors)} ERROR or panic lines")
    say(f"{status}; logs in {root}")
    return 0 if status == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
