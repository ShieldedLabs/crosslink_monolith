"""Decode ROUND_TRACE events from the engine and pair Zebra heights with S2 rosters."""

from collections import defaultdict
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from choices.replay import require, weights
from s2_roster.traces.roster import members
from voting.check import flag, number


def rosters(text):
    """Only an earlier Decision can supply the ordered members for a Live height."""
    require(text.startswith("BftRoster 4\n") and text.endswith("\n"), "partial roster capture")
    decided, live, ids = {}, {}, {}
    for raw in text.splitlines()[1:]:
        parts = raw.split()
        if parts[0] == "Decision":
            require(len(parts) == 13, "short decision")
            h = number(parts[1])
            source = [ids.setdefault(m, len(ids)+1) for m in members(parts[11], ordered=True)]
            require(decided.setdefault(h, source) == source, "changed decision roster")
        elif parts[0] == "Live":
            _, height, _, token = parts
            h = number(height)
            require(h-1 in decided, "height precedes the host decision")
            roster = members(token, ordered=True)
            observation = (dict(height=h-1, roster=decided[h-1]),
                           [ids.setdefault(m, len(ids)+1) for m in roster],
                           [power for _, power in roster])
            require(live.setdefault(h, observation) == observation, "live roster changed")
        else:
            require(parts[0] == "Block", "unexpected roster record")
    return live


def project(text, roster=None):
    require(text.startswith("Round 1\n") and text.endswith("\n"), "missing header or truncated record")
    hosts = rosters(roster) if roster is not None else None
    ids, data = {}, defaultdict(list)

    def ident(raw):
        if raw == "-":
            return 0
        require(re.fullmatch(r"[a-f0-9]{64}", raw), "bad identifier")
        return ids.setdefault(raw, len(ids)+1)

    def votes(raw, h, count):
        result = []
        for item in [] if raw == "-" else raw.split(","):
            height, r, phase, signer, v = item.split(":")
            require(number(height) == h and phase in ("V", "C", "E") and number(signer) < count,
                    "invalid vote coordinates")
            result.append(dict(signer=number(signer)+1, round=number(r), phase=phase, value=ident(v)))
        return result

    def timers(raw, h, r):
        ts = []
        for t in raw.split(","):
            if t == "-":
                ts.append(dict(active=False, left=0))
                continue
            height, rnd, left = map(number, t.split(":"))
            require((height, rnd) == (h, r), "stale timer")
            ts.append(dict(active=True, left=left))
        require(len(ts) == 4, "expected four timers")
        return ts

    def state(fields):
        height, rnd, actor, step, powers, raw, times, table, asking, slot, lock, valid, pending, own = fields
        h, r = number(height), number(rnd)
        w = weights(powers)
        me = 0 if actor == "-" else number(actor)+1
        require(me <= len(w) and step in ("PreRound", "Propose", "Prevote", "Precommit", "Decided"),
                "invalid step or seat")
        params = list(map(number, raw.split(",")))
        require(len(params) == 6, "invalid timer parameters")
        signed = votes(own, h, len(w))
        require(all(v["signer"] == me and v["round"] == r for v in signed), "wrong signing seat")
        visible = votes(table, h, len(w))
        require(all(v["round"] == r and v["phase"] in ("V","C") for v in visible), "stale table")
        s = dict(round=r, step=step, votes=visible, clocks=timers(times,h,r))
        def role(token, digests, *, dated=True):
            if token == ("-:-" if dated else "-"):
                return 0
            fields = token.split(":")
            if dated:
                number(fields.pop(0))
            require(len(fields) == digests and all(map(ident, fields)),
                    "invalid role")
            return ids.setdefault(token, len(ids)+1)

        roles = [role(lock, 1), role(valid, 2), role(pending, 2, dated=False)]
        d = dict(s, roles=roles, proposal=flag(slot), own=signed, me=me)
        return h, w, params, d, number(asking)

    def append(event, fields, tail):
        h, w, params, d, hold = state(fields)
        s = dict(weights=w, **{k:d[k] for k in ("round", "step", "votes", "clocks")})
        if event == "Height":
            requested, config, installed, tau, wait, entry, intent, proposal = tail
            require(number(requested) == h and ident(config) == ident(installed) != 0
                    and number(tau) == number(wait), "wrong height, configuration or delay")
            if hosts is not None:
                require(h in hosts, "missing live roster")
                source, live, powers = hosts[h]
                require(powers == list(map(number, fields[4].split(","))), "wrong engine weights")
                locked, valid, pending = map(bool, d["roles"])
                start = dict(d, height=h, roster=live, locked=locked, valid=valid, pending=pending,
                             entry=flag(entry), intent=flag(intent) or flag(proposal))
                data[0].append(dict(source=source, s=start))
        elif event == "Enter":
            ph, pw, pp, before, _ = state(tail[:-1])
            require((ph, pw, pp, before["me"]) == (h, w, params, d["me"]), "scope changed at entry")
            data[1].append(dict(event=event, s=d, before=before, params=params))
            if tail[-1] == "-":
                require(before["step"] == "PreRound", "round entry lacks evidence")
            else:
                descriptor, proof = tail[-1].split("/")
                reason, rnd = descriptor.split(":")
                group = votes(proof,h,len(w))
                if reason == "Timeout":
                    require(number(rnd) == before["round"], "wrong round-skip certificate")
                    data[10].append(dict(event=event, s=dict(before,weights=w),
                                         target=d["round"], proof=group))
                else:
                    require(reason == "Jump" and number(rnd) == d["round"] and group,
                            "invalid round-jump reference")
        elif event in ("Tick", "Arm"):
            prior, arg = tail
            old = timers(prior, h, d["round"])
            if event == "Tick":
                data[1].append(dict(event=event, step=s["step"], delta=number(arg),
                                    before=old, after=s["clocks"]))
            else:
                i = number(arg)+1
                require(i in (2,3,4), "bad timer index")
                data[9 if i == 4 else 5].append(dict(event=event, s=s, timer=i,
                                                     before=old, params=params))
        elif event in ("Stable", "Prevote"):
            require(not tail, "trailing data")
            if event == "Stable":
                for rule in (5,9,10):
                    data[rule].append(dict(event=event, s=s))
            if s["step"] == "Propose" and d["me"]:
                cast = event == "Prevote"
                pv = [v for v in d["own"] if v["phase"] == "V"]
                require(len(pv) == int(cast), "missing or extra signed prevote")
                data[6].append(dict(step=s["step"], clocks=s["clocks"], cast=cast,
                                    vote=pv[0]["value"] if pv else 0, hold=hold, h=h, r=s["round"]))
        else:
            raise ValueError("unknown event")

    for line, raw in enumerate(text.splitlines()[1:], 2):
        try:
            event, *parts = raw.split()
            append(event, parts[:14], parts[14:])
        except (IndexError, KeyError, ValueError) as exc:
            raise ValueError(f"Round line {line}: {exc}") from exc
    require(data, "no observations")
    # These are point predicates. Collapse exact duplicates from idle polls.
    return {n:list({repr(r):r for r in rows}.values()) for n,rows in data.items()}
