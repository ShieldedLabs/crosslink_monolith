"""Two finalizers on a time-dilated regtest, from genesis to BFT finality, in under two minutes.

  python -I regtest2.py prep <crosslink-wallet>
  python -I regtest2.py run <new output folder> <zebrad> <crosslink-wallet>
  python -I regtest2.py base <new base folder> <zebrad> <crosslink-wallet>
  python -I regtest2.py prove <new base folder> <zebrad> <base folder>
  python -I regtest2.py join <new output folder> <zebrad> <base folder> [seed]
  python -I regtest2.py keep <new output folder> <zebrad> <base folder> [seed]

It runs at Nightly's own heights. Each node has a wallet, which gets a faucet payment, bonds to
its node's finalizer and publishes that finalizer's hot key.

prep makes the two wallets' transport identities once, under out/regtest2_ids (the wallet waits
20 s for an absent node). Only processes started here are stopped, with their own children. Exit 0
is a pass.

base starts as run does, decides TFCs for the rest of its time and keeps both nodes' folders. join
goes on from a copy of them, so that both fit in two minutes; one base, made by the same zebrad,
serves any number of joins. prove makes a base from a base by proving what the provers left, for a
machine on which they are too slow for join to do so. In a join a third node with an empty database starts at a moment the
seed draws, once both nodes are more than 16 TFCs ahead of it and their proofs of both chains reach
nearly as far. It has to verify a proof of each chain and take it as its own, receive few
signatures, and reach the others' tip and final height. keep is a join whose third node has
state.keep_all_signatures: it has to receive every signature and hold every block whole.
"""
import functools, json, os, random, re, shutil, signal, subprocess, sys, threading, time, urllib.error, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

TREE = Path(__file__).resolve().parent
IDS = TREE / "out" / "regtest2_ids"
LIMIT = float(os.environ.get("LIMIT", 112))   # Seconds from the first node's start to the last one's end.
TEARDOWN = 6
NODES = (0, 1)
JOINER = 2
SEEDS = ("This is node one.", "This is node two.", "This is node three.")
KEYS = ("a_X7fW19cD-SRcKvYO6032rXALdcLx7LHvdp0CByW7I", "n3wA8tTe6ZQ0DUDUR1l6pfNCo3Qhl0HtpuuS4v3Ct_I")
BASE = 28000
BOND = 10_000_000
CROSSLINK = 150   # Nightly's activation height. Regtest has no Crosslink unless its config names one.
ROSTER, FINALITY = 300, 401   # Nightly's own, which a config without the table gets.
DILATION = 90   # The template's multiplier.
JOIN_NEEDS = 30   # Seconds kept for the third node to start and catch up.
JOIN_SPREAD = 25   # Seconds over which its start is drawn, if the time left allows.
WITH_SIGNATURES = 16   # Before its first proof a node takes this many of the newest TFCs and final blocks whole.
JOIN_BEHIND = WITH_SIGNATURES + 4   # TFCs, by which a third node starts behind. One closer takes everything whole.
PROVEN_WITHIN = 6   # TFCs or final blocks. A proof more than WITH_SIGNATURES short makes an honest joiner fetch twice.
CHAINS = ("Tfc", "Pow")
# A warning or an error of any proofs.* event fails a join too.
BAD_PROOF_EVENTS = {"proofs." + e for e in (
    "prover_failed", "verifier_failed", "unprovable", "not_saved", "false_proof", "other_certificate", "other_lines",
    "fetching_in_full", "fetching_blocks_in_full")}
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


def final(n):
    return (node(n, "get_tfl_final_block_height_and_hash") or {"height": 0})["height"]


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
    keys = [(IDS / f"w{n}" / "stp_key.txt").read_text().strip()] if n in NODES else []
    for section, fields in {
        "stp": {"listen_addr": f"127.0.0.1:{port(n, 5)}", "seed": f"regtest2:{n}",
                "control_keys": keys},
        "lightwalletd": {"public": False, "listen_addr": f"127.0.0.1:{port(n, 3)}", "ready_port": port(n, 4)},
        "network": {"cache_dir": False, "listen_addr": f"127.0.0.1:{port(n, 1)}"},
        "rpc": {"listen_addr": f"127.0.0.1:{port(n, 0)}", "cookie_dir": (home / "state").as_posix()},
        "state": {"cache_dir": (home / "state").as_posix(), "seed_file": (home / "node.seed").as_posix(),
                  "bft_public_address": f"127.0.0.1:{port(n, 2)}", "network_identity_seed_string": SEEDS[n],
                  "network_local_port": port(n, 2), "network_connect_only": True,
                  "network_initial_peers": [f"[::ffff:127.0.0.1]:{port(m, 2)}:ibsdmsFQ:{KEYS[m]}" for m in NODES if m != n]},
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
                                       stdout=out, stderr=subprocess.STDOUT, creationflags=NO_WINDOW,
                                       start_new_session=os.name != "nt")
    say(f"{name} pid={procs[name].pid}")


def text_of(root, name):
    return (root / name / "log.txt").read_text(errors="replace")


def history(root, n):
    """A node's log, after the one it wrote in the base run, if it came from one."""
    old = root / f"node{n}" / "base.txt"
    return (old.read_text(errors="replace") if old.exists() else "") + text_of(root, f"node{n}")


def start_node(root, n, zebrad, started, keep=False):
    home = root / f"node{n}"
    home.mkdir(exist_ok=True)
    (home / "node.seed").write_bytes(bytes([n + 1]) * 32)
    text = config(root, n, started)
    (home / "node.toml").write_text(set_key(text, "state", "keep_all_signatures", True) if keep else text)
    spawn(f"node{n}", [zebrad, "-c", home / "node.toml", "start"], home, home / "log.txt")


def kill_trees(running):
    """A killed node's proof program would go on until its proof is done, so it is stopped too."""
    running = [proc for proc in running if proc.poll() is None]
    if os.name != "nt":
        for proc in running:
            os.killpg(proc.pid, signal.SIGKILL)
    elif running:
        subprocess.run(["taskkill", "/T", "/F", *(a for proc in running for a in ("/PID", str(proc.pid)))],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=NO_WINDOW)
        for proc in running:
            if proc.poll() is None:
                proc.kill()


def stop_all():
    kill_trees(procs.values())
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


def bootstrap(root, zebrad, wallet_exe):
    """Two funded, bonded finalizers with their hot keys out, at the finality height."""
    started = int(time.time())
    for n in NODES:
        start_node(root, n, zebrad, started)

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
    if tip(0) >= CROSSLINK:
        raise Failure("funding ran past the staking height")

    mine_to(CROSSLINK)
    say(f"reached the staking height {CROSSLINK}; node1 at {tip(1)}")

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
        if max(heights) > ROSTER:
            raise Failure(f"{what} mined after the roster height {ROSTER}")
    act("bonds", [{"Create": {"amount_zats": BOND, "target_finalizer": f}} for f in finalizers])
    wait("the bonds' change spendable", lambda: all(funds(n)["spendable_zats"] >= 500_000 for n in NODES), mine=True)
    act("hot keys", [{"PublishHotKey": {"key_version": 0}}] * 2)

    mine_to(FINALITY)
    say(f"reached the finality height {FINALITY}; node1 at {tip(1)}")
    return started


def decided(root, n):
    heights = re.findall(r" event=bft\.certificate_committed [^\n]*?\bheight=(\d+)", history(root, n))
    return int(heights[-1]) + 1 if heights else 0


def settle(root):
    first = None

    def settled():
        nonlocal first
        counts, finals = [decided(root, n) for n in NODES], [final(n) for n in NODES]
        if first is None and min(counts) >= 1:
            first = True
            say(f"first TFC on both nodes; decisions {counts}, final heights {finals}, tip {tip(0)}")
        return min(counts) >= 6 and min(finals) > FINALITY and tip(0) >= FINALITY + 12
    wait("finality past the bootstrap on both nodes", settled, mine=True, pause=0.4)
    say(f"tips {[tip(n) for n in NODES]}, final heights {[final(n) for n in NODES]}, decisions {[decided(root, n) for n in NODES]}")

    # A block both nodes hold, below both final heights, and a mined block that carries a certificate.
    low = min(final(n) for n in NODES)
    hashes = [node(n, "getblockhash", low) for n in NODES]
    if len(set(hashes)) != 1:
        raise Failure(f"the nodes differ at final height {low}: {hashes}")
    say(f"both hold {hashes[0][:16]}... at height {low}")
    carried = certificates_in_blocks(FINALITY, tip(1))
    say(f"PoW blocks carrying a certificate, as (PoW height, BFT height, signers): {carried[:8]}")
    if not carried:
        raise Failure("no PoW block carries a certificate")


@functools.lru_cache(None)
def certificate_at(h):
    return certificate_signers(bytes.fromhex(node(1, "getblock", str(h), 0)))


def certificates_in_blocks(first, last):
    """(PoW height, BFT height, signers) of each block that carries a certificate."""
    return [(h, *reversed(certificate_at(h))) for h in range(first, last + 1) if certificate_at(h)[0]]


def proof_events(text):
    """Every proofs.* event of a log, as its name, level and fields."""
    events = []
    for line in text.splitlines():
        name = re.search(r" event=(proofs\.\w+)", line)
        if name:
            fields = {k: v.strip('"') for k, v in re.findall(r'(?:^| )(\w+)=("[^"]*"|\S+)', line)}
            events.append((name[1], fields.get("level", ""), fields))
    return events


def proven(root, chain):
    """How many entries of `chain` both nodes have a proof of, their own or one they took from the other."""
    lengths = []
    for n in NODES:
        lengths.append(0)
        for name, _, fields in proof_events(text_of(root, f"node{n}")):
            if fields.get("chain") == chain and name in ("proofs.extended", "proofs.loaded"):
                lengths[-1] = int(fields["entries"])
            elif fields.get("chain") == chain and name == "proofs.covered":
                lengths[-1] = int(fields["entry"]) + 1
    return min(lengths)


def bad_proof_lines(text):
    bad = [name for name, level, _ in proof_events(text) if name in BAD_PROOF_EVENTS or level in ("WARN", "ERROR")]
    return [f"{bad.count(name)} times {name}" for name in sorted(set(bad))]


def check_joiner(text, at_join, without, tfcs, carried):
    """What is wrong with the joiner's proof lines.

    `at_join` is what both nodes had proven when it started, and `without` the BFT and the PoW height
    up to which it has to do without signatures. At the end the newest TFC was at BFT height `tfcs`,
    and the PoW blocks at the heights `carried` carry a certificate.
    """
    events, wrong = proof_events(text), []
    for chain in CHAINS:
        of_chain = [(name, f) for name, _, f in events if f.get("chain") == chain]
        verified = [int(f["entries"]) for name, f in of_chain if name == "proofs.verified"]
        taken = [int(f["entry"]) + 1 for name, f in of_chain if name == "proofs.covered"]
        say(f"node{JOINER} verified {chain} proofs of {verified} entries, and took as its own those of {taken}")
        if max(verified, default=0) < at_join[chain]:
            wrong.append(f"no verified {chain} proof of at least {at_join[chain]} entries")
        if not taken:
            wrong.append(f"no {chain} proof became its own")
    received = [f for name, _, f in events if name == "proofs.signatures_received"]
    if not received:
        return wrong + ["no proofs.signatures_received line, which a node logs at its start"]
    count, size = (int(received[-1][k]) for k in ("certificates", "bytes"))
    # Every copy counts: a PoW block repeats its parent's certificate until a newer TFC is decided.
    needed, whole = tfcs - without["Tfc"] + sum(h > without["Pow"] for h in carried), tfcs + len(carried)
    # The node also counts the parent of each message's first TFC, and what it asks for twice.
    most = (needed + whole) // 2
    say(f"node{JOINER} received signatures of {count} certificates in {size} bytes: {needed} lie past "
        f"BFT height {without['Tfc']} and PoW height {without['Pow']}, {whole} are all, at most {most} pass")
    if count > most:
        wrong.append(f"signatures of {count} certificates arrived, more than {most}")
    return wrong


def naming_blocks(first, last):
    """(PoW height, BFT height) of each entry of the PoW chain: a block that names a higher TFC than all before it."""
    named = []
    for h, height, _ in certificates_in_blocks(first, last):
        if not named or height > named[-1][1]:
            named.append((h, height))
    return named


def behind(root):
    """How many TFCs, and how many final blocks, lie past the proofs that both nodes have."""
    top, entries = min(final(n) for n in NODES), proven(root, "Pow")
    ends = [0] + [h for h, _ in naming_blocks(FINALITY, top)]
    # Final blocks past the last entry name a TFC that its proof covers.
    blocks = top - ends[entries] if entries < len(ends) - 1 else 0
    return max(decided(root, n) for n in NODES) - 1 - proven(root, "Tfc"), blocks


def grow(root):
    """Mines a block if the proofs are near the end of both chains."""
    if max(behind(root)) <= PROVEN_WITHIN:
        node(0, "generate", 1)


def report(root, what):
    say(f"{what} at tip {tip(0)}, final heights {[final(n) for n in NODES]}, TFCs {[decided(root, n) for n in NODES]}, "
        f"proven entries { {chain: proven(root, chain) for chain in CHAINS} }, behind by {behind(root)}")


def base(root):
    """Decides TFCs until a join could start, or until the time is up."""
    kill_trees([procs.pop(f"wallet{n}") for n in NODES])
    ahead = lambda: min(decided(root, n) for n in NODES)
    wait("the first TFCs", lambda: ahead() >= 2, mine=True)
    wait("the base to grow", lambda: time.monotonic() > END - 4 or (
        ahead() >= JOIN_BEHIND and len(naming_blocks(FINALITY, min(final(n) for n in NODES))) >= 2), mine=True)
    report(root, "base")


def prove(root, zebrad, base_root):
    """Gives the provers the whole run, and mines nothing."""
    started = restore(root, zebrad, base_root)
    wait("the proofs to come near the end", lambda: time.monotonic() > END - 4 or max(behind(root)) <= 2, pause=1)
    report(root, "base")
    return started


def restore(root, zebrad, base_root):
    """Starts both nodes from a copy of a base, its dilated clock going on from where it stopped."""
    stopped = json.loads((base_root / "base.json").read_text())["apparent_time"]
    for n in NODES:
        shutil.copytree(base_root / f"node{n}", root / f"node{n}")
        with (root / f"node{n}" / "base.txt").open("ab") as old:
            old.write((base_root / f"node{n}" / "log.txt").read_bytes())
    now = time.time()
    started = int(min(now, (DILATION * now - stopped) / (DILATION - 1)))
    for n in NODES:
        start_node(root, n, zebrad, started)
    for n in NODES:
        wait(f"node{n}'s RPC", lambda: tip(n) >= 0)
    tips = [tip(n) for n in NODES]
    say(f"both nodes answer, at tips {tips}")
    if min(tips) < FINALITY:
        raise Failure(f"the base's chain was not taken up (tips {tips}): this zebrad keeps its chain in a folder of another name")
    return started


def took_both(text):
    return {f["chain"] for name, _, f in proof_events(text) if name == "proofs.covered"} == set(CHAINS)


def check_keeper(root, tfcs, carried):
    """What is wrong with a joiner that keeps all signatures, of `tfcs` TFCs and the blocks at `carried`."""
    text = lambda: text_of(root, f"node{JOINER}")
    received = lambda: max((int(f["certificates"]) for name, _, f in proof_events(text()) if name == "proofs.signatures_received"), default=0)
    whole, wrong = tfcs + len(carried), []
    if not any(name == "proofs.keeping_all_signatures" for name, _, _ in proof_events(text())):
        wrong.append("no proofs.keeping_all_signatures line")
    # The count is logged once a second at most.
    until = time.monotonic() + 3
    while received() < whole and time.monotonic() < until:
        time.sleep(0.2)
    same = sum(node(JOINER, "getblock", str(h), 0) == node(1, "getblock", str(h), 0) for h in carried)
    say(f"node{JOINER} received signatures of {received()} certificates, where {whole} are all, and holds "
        f"{same} of the {len(carried)} blocks with a certificate byte for byte as node1 does")
    if received() < whole:
        wrong.append(f"signatures of only {received()} certificates arrived, of {whole}")
    if same != len(carried):
        wrong.append(f"{len(carried) - same} blocks differ from node1's")
    return wrong


def join(root, zebrad, base_root, seed, keep=False):
    say(f"join seed {seed}")
    started = restore(root, zebrad, base_root)
    before = [decided(root, n) for n in NODES]
    wait("node0 to read back its TFCs and mine", lambda: node(0, "generate", 1))

    def ready():
        grow(root)
        counts = [decided(root, n) for n in NODES]
        return min(counts) >= JOIN_BEHIND and all(counts[n] > before[n] for n in NODES) \
            and max(behind(root)) <= PROVEN_WITHIN and proven(root, "Pow") >= 2
    wait("enough TFCs, nearly all of them proven, on both nodes", ready)
    report(root, "ready")
    now, latest = time.monotonic(), END - JOIN_NEEDS
    if now > latest:
        raise Failure(f"the network was ready {now - latest:.1f} s too late for a join to fit")
    spread = min(JOIN_SPREAD, latest - now)
    moment = now + random.Random(seed).random() * spread
    say(f"the third node starts in {moment - now:.1f} s of at most {spread:.1f}")
    wait("the join moment, with the proofs near the end",
         lambda: grow(root) or time.monotonic() >= moment and max(behind(root)) <= PROVEN_WITHIN)

    at_join = {chain: proven(root, chain) for chain in CHAINS}
    target_tip, target_final = tip(0), min(final(n) for n in NODES)
    pow_end = naming_blocks(FINALITY, target_final)[at_join["Pow"] - 1][0]
    tfcs = [decided(root, n) for n in NODES]
    without = {"Tfc": min(at_join["Tfc"], min(tfcs) - 1 - WITH_SIGNATURES), "Pow": min(pow_end, target_final - WITH_SIGNATURES)}
    say(f"join at tip {target_tip}, final height {target_final}, TFCs {tfcs}; "
        f"proven entries {at_join}, the PoW ones to block {pow_end}")
    start_node(root, JOINER, zebrad, started, keep)
    wait(f"node{JOINER}'s RPC", lambda: grow(root) or tip(JOINER) >= 0)
    say(f"node{JOINER} answers")
    wait(f"node{JOINER} at tip {target_tip}", lambda: grow(root) or tip(JOINER) >= target_tip)
    say(f"node{JOINER} at tip {tip(JOINER)}, final height {final(JOINER)}")
    wait(f"node{JOINER} final at {target_final}", lambda: grow(root) or final(JOINER) >= target_final)
    say(f"node{JOINER} final at {final(JOINER)}")
    # From here no block is mined, so it has to come level with the others.
    everyone = (*NODES, JOINER)
    level = lambda: len({(tip(n), final(n)) for n in everyone}) == 1
    wait(f"node{JOINER} level with the others", level)
    say(f"all three at tip {tip(JOINER)}, final height {final(JOINER)}")
    for h in (final(JOINER), tip(JOINER)):
        hashes = [node(n, "getblockhash", h) for n in everyone]
        if len(set(hashes)) != 1:
            raise Failure(f"the nodes differ at height {h}: {hashes}")
    if not keep:
        # A proof is its own only once it has walked its own chain to the proof's end.
        wait(f"node{JOINER} to take both proofs as its own", lambda: took_both(text_of(root, f"node{JOINER}")))
    carried = [h for h, _, _ in certificates_in_blocks(FINALITY, tip(1))]
    tfcs = max(decided(root, n) for n in NODES) - 1
    wrong = check_keeper(root, tfcs, carried) if keep else \
        check_joiner(text_of(root, f"node{JOINER}"), at_join, without, tfcs, carried)
    if wrong:
        raise Failure("; ".join(wrong))


def main():
    global T0, END
    T0 = time.monotonic()
    if sys.argv[1] == "prep":
        END = T0 + 100
        prep(sys.argv[2])
        return 0
    command = sys.argv[1]
    root, zebrad = Path(sys.argv[2]), sys.argv[3]
    seed = int(sys.argv[5]) if len(sys.argv) > 5 else random.SystemRandom().getrandbits(64)
    root.mkdir()
    END = T0 + LIMIT - TEARDOWN
    # Whatever the main thread is stuck in, the children end inside the limit.
    guard = threading.Timer(LIMIT - 2, lambda: kill_trees(list(procs.values())))
    guard.daemon = True
    guard.start()
    status = "FAIL"
    try:
        if command in ("join", "keep"):
            join(root, zebrad, Path(sys.argv[4]), seed, command == "keep")
        elif command == "prove":
            started = prove(root, zebrad, Path(sys.argv[4]))
        else:
            started = bootstrap(root, zebrad, sys.argv[4])
            (base if command == "base" else settle)(root)
        status = "PASS"
    except Exception as error:   # Report any fault, then still stop every child below.
        say(f"{type(error).__name__}: {error}")
    finally:
        # Read first, since a node may log the end of its proof program, which is stopped before it.
        logs = {name: text_of(root, name) for name in procs}
        stop_all()
        guard.cancel()
    for name, text in logs.items():
        errors = [line for line in text.splitlines() if " level=ERROR " in line or "panicked" in line]
        if name.startswith("node") and errors:
            status = "FAIL"
        for line in errors[:4]:
            print(f"  {name}: {line[:260]}")
        print(f"  {name}: {len(errors)} ERROR or panic lines")
        for bad in bad_proof_lines(text) if command != "run" and name.startswith("node") else []:
            status = "FAIL"
            print(f"  {name}: {bad}")
    if command in ("base", "prove") and status == "PASS":
        (root / "base.json").write_text(json.dumps({"apparent_time": started + DILATION * (time.time() - started)}))
    say(f"{status}; logs in {root}")
    return 0 if status == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
