"""Join the three branch fixtures. This grammar is intentionally scenario-specific."""
from hashlib import blake2b
import json
import re

from participation import history
from replay import decision_capture, transitions


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(value):
    require(isinstance(value, str) and re.fullmatch('[0-9a-f]{64}', value), "expected a hash")
    return value


def manifest(path):
    lines = path.read_text().splitlines()
    labels = ["common"] + [f"{side} {i}" for side in ("left", "right") for i in range(4)]
    require([line.rsplit(" ", 1)[0] for line in lines] == labels, "branch manifest")
    hashes = [digest(line.split()[-1]) for line in lines]
    require(len(set(hashes)) == len(labels), "branches must differ")
    return hashes[0], hashes[1:5], hashes[5:]


def mining(take, pointer, parent):
    def record(name):
        return json.loads(" ".join(take(name)))

    template = record("Template")
    built = record("TemplateBlock")
    mined = record("Mine")
    export = record("MineExport")
    block = digest(mined["hash"])
    poll = template["longpollid"]
    require(poll and built == dict(hash=block, parent=parent, height=1016, longpollid=poll),
            "template instance")
    for obj in (template, mined):
        require(obj["parent"] == parent and obj["height"] == built["height"], "template parent")
        identity = f'{obj["citation"]}:{obj["citation_height"]}:{obj["citation_round"]}:{obj["fat_pointer_digest"]}'
        require(identity == pointer, "template citation")
    roots = template["defaultroots"]
    for key in ("chainhistoryroot", "authdataroot", "fatpointerdigest", "fatpointerhistoryroot"):
        digest(roots[key])
    # The RPC history commitment and the local certificate ID are different hashes.
    def raw(key):
        return bytes.fromhex(digest(roots[key]))[::-1]

    history_digest = blake2b(raw("fatpointerhistoryroot") + bytes(32),
                             digest_size=32, person=b"ZcashCLHistoryV1").digest()
    require(history_digest == raw("fatpointerdigest"), "history commitment")
    commitment = blake2b(raw("chainhistoryroot") + raw("authdataroot") + history_digest,
                         digest_size=32, person=b"ZcashBlockCommit").digest()
    require(commitment == raw("blockcommitmentshash"), "block commitment")
    for root, field in (("merkleroot", "merkle_serialized"),
                        ("blockcommitmentshash", "commitment_serialized")):
        require(raw(root).hex() == mined[field], root)
    require(roots["merkleroot"] == mined["coinbase_hash"], "fixture has only coinbase")
    require(export["hash"] == block and export["bytes"] > 0 and export["file"] == "mined.bin",
            "missing mined block")
    return block


def scene(path, role, branches, emit):
    observer = role == "observer"
    common, left, right = branches
    first, second = (left, right) if role == "left" else (right, left)
    winner = right if role == "right" else left
    arrivals = first[:2] + second[:2] + winner[2:]
    stream = (path / "feedback").read_text()
    require(stream.endswith("\n"), "truncated feedback")
    lines = stream.splitlines()
    require(lines[0] == f"Feedback 1 {role}", "wrong node")
    events = []
    for n, line in enumerate(lines[1:], 1):
        ordinal, kind, *args = line.split()
        require(ordinal == str(n), f"{role} ordinal {n}")
        events.append((kind, args))
    finality = (path / "finality").read_text()
    require(finality.splitlines()[0] == "BftFinality 4 1000 3", "fixture settings")
    require([a for k, a in events if k == "Writer"] ==
            [s.split() for s in finality.splitlines()[1:] if not s.startswith("Output ")],
            "writer sequence")
    require([k[6:] for k, _ in events if k.startswith("Signed")] ==
            [s[7:] for s in finality.splitlines() if s in
             ("Output Proposal", "Output Prevote", "Output Precommit")], "signer output sequence")
    writers = iter(history(finality))
    fork, decisions = decision_capture((path / "fork").read_text())
    commits = iter(transitions(fork, "F2"))
    admissions = iter(fork.splitlines()[2:])
    cursor = 0

    def take(kind):
        nonlocal cursor
        label, fields = events[cursor]
        cursor += 1
        require(label == kind, f"{role} {cursor} expected {kind}, got {label}")
        return fields

    def writer(name):
        require(take("Writer")[0] == name, f"expected writer {name}")
        return next(writers)

    require(take("Begin") == ["1000", "3"], "capture settings")
    state = writer("Boot")
    accepted = []
    published = []
    signed = set()
    configurations = {}
    mined = None

    def commit():
        nonlocal state
        height, block, parent, pointer = take("Accepted")
        change = next(commits)
        record, inputs = next(admissions).split(" | ")
        fields = record.split()
        old = state["best"]
        state = writer("Commit")
        best = state["best"]
        incoming = change["incoming"]
        marker = ["-"]
        if state["fin"] != "-":
            marker = [str(best.index(state["fin"])), state["fin"]]
        require(fields[2] == height and int(fields[5]) == len(best)-1
                and fields[7:7+len(marker)] == marker
                and inputs.split() == ["17", "1000", "3", state["args"][2]], "fork parameters")
        require(change["limit"] == 1000 and change["old"] == old and change["before"] == state["before"]
                and change["selected"] == best[-1] and state["args"][:2] == [block, parent]
                and incoming[-2:] == [parent, block] and len(incoming) == int(height) + 1,
                f"{role} fork/writer disagreement at {height}")
        accepted.append(block)
        if len(accepted) <= 1011:
            require(int(height) == len(accepted) and best == incoming and pointer == "-", "prefix")
            return
        if len(accepted) <= 1017:
            require(block == arrivals[len(accepted)-1012] and pointer == "-", "competing arrival")
            branch = left if block in left else right
            i = branch.index(block)
            require(parent == (branch[i-1] if i else common), "branch parent")
        else:
            require(parent == winner[-1] and pointer == published[-1][2]
                    and state["cited"] == winner[0] and state["fin"] == winner[0]
                    and best[-1] == block and (observer or block == mined), "cited extension")
        emit(1, old=old, incoming=incoming, prefer=change["newWork"] > change["oldWork"],
             selected=change["selected"], chain=best, snapshot=state["cited"],
             **{k: state[k] for k in ("before", "limit", "fin", "prior", "path", "confirmed", "sigma")})

    for _ in range(1011):
        commit()
    require(accepted[-1] == common, "wrong fork root")

    def view():
        return [state["best"][-1], state["fin"]]

    def sign(phase, value, round_number):
        config, height, rnd, signer, subject = take("Signed" + phase)
        require(not observer and int(height) == len(published) and signer == "0"
                and subject == value and rnd == round_number and rnd.isdecimal()
                and configurations.setdefault(height, digest(config)) == config,
                "wrong signed subject or context")
        key = (height, rnd, phase)
        require(key not in signed, "duplicate signing")
        signed.add(key)

    def objective():
        value, snapshot, *result = take("Objective")
        require(result == view() * 2 + ["Pass", "None"], "objective view/result")
        return digest(value), digest(snapshot)

    def decide(proposal=None, rnd=None):
        nonlocal state
        n = len(published)
        value, snapshot = objective()
        origin, height, tfc, snap, pointer = take("Decided")
        h, number, round_id, checksum = pointer.split(":")
        digest(checksum)
        require(origin == ("Import" if observer and n else "Engine")
                and height == number == str(n) and value == tfc == h and snap == snapshot
                and (not n or observer or (proposal == (value, snapshot) and rnd == round_id)),
                "decision origin, height or subject")
        decision = decisions[n]
        require(decision["sequence"] == len(accepted) + n + 2, "decision order")
        require([decision[k] for k in ("tfc", "snapshot", "bestBefore", "finBefore")] ==
                [value, snapshot] + view(), "decision input")
        state = writer("Decision")
        require([decision["bestAfter"], decision["finAfter"]] == view()
                and state["snapshot"] == snapshot, "decision publication")
        emit(4, **{k: decision[k] for k in ("bestBefore", "finBefore", "bestAfter", "finAfter")})
        published.append((value, snapshot, pointer))

    decide()
    while events[cursor][0] not in ("Template", "End"):
        event = events[cursor][0]
        if event == "Accepted":
            commit()
        elif observer:
            decide()
        elif event == "SignedPrevote":
            rnd = events[cursor][1][2]
            sign("Prevote", "-", rnd)
            sign("Precommit", "-", rnd)
        else:
            value, number, snap, parent, *result = take("Construct")
            before = view()
            state = writer("Proposal")
            require(result[:-1] == before + view() and state["args"] == [snap, snap],
                    "construction observation")
            if result[-1] == "None":
                require([value, number, snap, parent] == ["-"] * 4, "empty proposal")
                continue
            require(result[-1] == "Some" and parent == published[-1][0]
                    and number == str(len(published))
                    and take("Submit") == [value, number, snap, parent]
                    and objective() == (value, snap), "proposal provenance")
            rnd = events[cursor][1][2]
            sign("Proposal", value, rnd)
            chain = state["best"]
            emit(2, builtOn=before[0], signedOn=view()[0], tip=chain[-1],
                 previous=chain.index(published[-1][1]), position=chain.index(snap),
                 height=len(chain)-1, sigma=state["sigma"])
            for phase in ("Prevote", "Precommit"):
                require(take("Subjective") == [value, snap] + view() * 2 + ["true"],
                        f"missing fresh {phase} check")
                sign(phase, value, rnd)
                emit(3, snapshot=snap, chain=chain[chain.index(snap):], sigma=state["sigma"])
            decide((value, snap), rnd)
    if not observer:
        mined = mining(take, published[-1][2], view()[0])
        commit()
        require(json.loads(" ".join(take("MineVerdict"))) ==
                dict(hash=mined, outcome=f'Ok(Committed(block::Hash("{mined}")))'), "commit verdict")
    require(not take("End") and cursor == len(events) and next(commits, None) is None
            and next(writers, None) is None and len(decisions) == len(published) == 27
            and len(accepted) == 1018 and published[-1][1] == winner[0], "incomplete scenario")
    return accepted, published, configurations


def feedback_rows(root):
    rows = []

    def emit(kind, **facts):
        rows.append(dict(sequence=len(rows)+1, kind=kind, **facts))

    try:
        branches = manifest(root / "left/branches.txt")
        require(branches == manifest(root / "right/branches.txt"), "different fixtures")
        (a, x, first), (b, y, second), (c, z, observer) = [scene(root / role, role, branches, emit)
                                  for role in ("left", "right", "observer")]
        require(a[:1011] == b[:1011] == c[:1011] and a[-1] == c[-1] != b[-1]
                and first == second and len(set(first.values())) == 1 and not observer
                and x == z and x[-1][0] != y[-1][0], "cross-node identity")
    except (IndexError, KeyError, StopIteration, TypeError, OSError) as error:
        raise ValueError(f"incomplete feedback trace: {error}") from error
    return rows
