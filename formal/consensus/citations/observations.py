"""Join independent PoW commitment, staking, finality and TFC observations."""

import re

from roots import split_pointer, transitions
from replay import snapshot_rows


def readings(data):
    """Check the requested block against its own checked header, including on re-admission."""
    settings = re.findall(r" P +SET_PARAMS \((\d+) (Supplied|FromChain \{[^}]*finality_offset: \d+ \})",
                          data["log"])
    if not settings or len(set(settings)) != 1:
        raise ValueError("missing or inconsistent bootstrap parameters")
    depth, bootstrap = settings[0]
    upgrade, _, offset = [0, 0, 0] if bootstrap == "Supplied" else map(int, re.findall(r"\d+", bootstrap))
    activation = upgrade + offset
    snapshots = iter(snapshot_rows(data["BFT_SNAPSHOT_TRACE"]))
    events = transitions(data["CITATION_TRACE"], data["BFT_FINALITY_TRACE"])
    inputs, paths, observations = {}, {}, []
    pending, voters, stakes = [], {}, []
    checked = set()
    boots = 0
    sigma = int(depth)

    def observe(kind, block, owner, pointer, raw=None, result=None):
        bound = inputs[block]
        target, _, _ = split_pointer(bound)
        snapshot = "-" if bound == "-" else voters.get(target, "?")
        lookup = raw is not None
        observations.append(dict(kind=kind, block=block, owner=owner, pointer=pointer,
                                 available=True, bound=bound, lookup=lookup,
                                 chain=paths[block] if lookup else [], sigma=sigma,
                                 snapshot=snapshot, raw=raw or "-", result=result or "-"))

    for run, kind, fields, writer, roots in events:
        height, block, *args = fields
        h = int(height)
        if kind == "TFC":
            s = next(snapshots, None)
            if not s or (run, h, block, args[0]) != (s["run"], s["height"], s["tfc"], s["firstParent"]):
                raise ValueError("TFC and snapshot channels disagree")
            if s["publishedTFC"] != block or s["publishedSnapshot"] != args[0]:
                raise ValueError("wrong TFC publication")
            voters[block] = args[0]
            continue
        if kind == "Boot":
            boots += 1
            if writer["sigma"] != sigma:
                raise ValueError("confirmation depth differs from node parameters")
            if not paths:
                paths[block], inputs[block] = [block], "-"
            if len(paths[block]) != h + 1 or paths[block] != writer["best"]:
                raise ValueError("different branch at boot")
            observe(kind, block, *args)
            continue
        if kind in ("Stake", "Bound", "Commit"):
            parent, pointer = args[:2]
            if parent not in paths or len(paths[parent]) != h:
                raise ValueError("wrong parent or height")
            path = paths[parent] + [block]
            if paths.setdefault(block, path) != path:
                raise ValueError("changed block path")
            # Regtest height 1 precedes hashBlockCommitments and must be null.
            if h == 1:
                inputs[block] = "-"
            if kind == "Bound":
                split_pointer(pointer)
                if inputs.setdefault(block, pointer) != pointer:
                    raise ValueError("two checked pointers for the same block")
                continue
            if block not in inputs:
                raise ValueError("missing independent commitment check")
            observe(kind, block, block, pointer)
            if kind == "Stake":
                checked.add((run, block))
                stakes.append((block, parent, h, split_pointer(pointer)[0]))
                continue
            if (run, block) not in checked:
                raise ValueError("commit without a contextual staking check")
            child_snapshot = observations[-1]["snapshot"]
            if writer["args"][2] != child_snapshot or paths[args[2]] != writer["best"]:
                raise ValueError("writer used a different citation or selected branch")
            # Only a changed tip can trigger L1. Recovery and B4 freeze fin.
            changed = writer["oldTip"] != args[2]
            held = writer["stopped"] or writer["suspended"]
            expected = changed and not held and len(writer["best"]) > activation
            if pending != ([args[2]] if expected else []):
                raise ValueError("missing, extra or wrong candidate read on tip change")
            pending.clear()
        else:
            owner, pointer, raw, depth, result = args
            if int(depth) != sigma or len(paths[block]) != h + 1:
                raise ValueError("wrong confirmation depth or tip height")
            if result not in ("-", "?"):
                position, result = result.split(":")
                if paths[block][int(position)] != result:
                    raise ValueError("candidate height does not name that block")
            if kind == "Finality":
                pending.append(block)
            observe(kind, block, owner, pointer, raw, result)
    if not observations or pending or boots != run or next(snapshots, None):
        raise ValueError("incomplete citation trace")
    return observations, stakes, roots
