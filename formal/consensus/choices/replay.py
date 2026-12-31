"""Project complete non-crashing Tenderlink calls onto the ZIP's observable choices.

All IDs in a capture use one equality-preserving dictionary. Zero is reserved for nil.
Roster positions become one-based. An observer has no position and is encoded as zero.
Signatures, application validity and admission of prior-round certificates are trusted inputs.
"""

from collections import defaultdict
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import tla, tlc
from power import reduced
from voting.check import flag, number


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def weights(text):
    return list(reduced(tuple(map(number, text.split(",")))))


def project(text, *, history=None):
    """Optionally retain the ordered changes and their matched outputs across engines."""
    if not text.startswith(("Choice 1\n", "Choice 2\n")) or not text.endswith("\n"):
        raise ValueError("missing Choice header or truncated record")
    records_unrefused = text.startswith("Choice 2\n")
    ids, proofs, rosters = {}, {}, {}
    result = defaultdict(list)

    def value(raw):
        if raw == "-":
            return 0
        require(re.fullmatch("[0-9a-f]{64}", raw), "malformed value ID")
        return ids.setdefault(raw, len(ids) + 1)

    def vote(raw):
        h, r, phase, signer, v = raw.split(":")
        require(number(h) == height and phase in ("E", "V", "C"), "wrong vote height or phase")
        return dict(round=number(r), phase=phase, signer=number(signer)+1, value=value(v))

    def votes(raw):
        return [] if raw == "-" else [vote(v) for v in raw.split(",")]

    def header(raw):
        h, r, i, vr, v = raw.split(":")
        require(number(h) == height, "wrong proposal height")
        return dict(round=number(r), signer=number(i)+1, fresh=vr == "-",
                    prior=0 if vr == "-" else number(vr), value=value(v))

    def proposal(raw):
        content, body, status = raw.rsplit(":", 2)
        require(status in ("Valid", "Invalid"), "unknown validity")
        return dict(header(content), body=value(body), valid=status == "Valid")

    def certificate(raw):
        descriptor, rows = raw.split("/")
        phase, r, v = descriptor.split(":")
        return dict(phase=phase, round=number(r), value=value(v), votes=votes(rows))

    def observed_roster(powers):
        parsed = tuple(map(number, powers.split(",")))
        require(all(parsed) and me <= len(parsed), "invalid weight or signer outside roster")
        return parsed

    def local_proof(cert, powers, subset, claimed):
        """Verify the observed local quorum without consulting Rust's key policy."""
        accepted = votes(subset)
        raw = cert["votes"]
        w = observed_roster(powers)
        require(rosters.setdefault((height, me), w) == w, "proof roster differs from its context")
        require(cert["phase"] == "V" and cert["value"], "proof lacks a prevote subject")
        require(raw and len({v["signer"] for v in raw}) == len(raw)
                and all(1 <= v["signer"] <= len(w) and v["phase"] == "V"
                        and v["round"] == cert["round"] and v["value"] == cert["value"] for v in raw)
                and accepted == [v for v in raw if v in accepted],
                "locally counted votes are not an ordered subset of the verified polka")

        def quorum(ballots):
            return 3 * sum(w[v["signer"] - 1] for v in ballots) > 2 * sum(w)

        holds = quorum(accepted)
        require(quorum(raw) and holds == flag(claimed), "misreported raw or local proof quorum")
        return dict(cert, votes=accepted) if holds else None

    def package(raw):
        p, group = raw.split("/", 1)
        return proposal(p), certificate(group)

    def roles(fields):
        lock, valid, vc, _, _, pc, _ = fields
        r, v = lock.split(":")
        require((r == "-") == (v == "-") and (valid == "-") == (vc == "-"), "partial role")
        locked = dict(round=0 if r == "-" else number(r), value=value(v))
        last = dict(round=0, value=0) if vc == "-" else dict(
            round=number(valid), value=package(vc)[0]["value"])
        return dict(lock=locked, valid=last,
                    pc=dict(present=pc != "-", value=0 if pc == "-" else vote(pc)["value"]))

    def change(fields):
        nonlocal expected, offer
        powers, slot, justified, checking, timers, counted, *rest = fields
        old, new = rest[:7], rest[9:]
        r, next_step = number(rest[7]), rest[8]
        before, after = roles(old), roles(new)
        w = weights(powers)
        if records_unrefused:
            known = rosters.get((height, me))
            raw_weights = observed_roster(powers)
            require(step == "PreRound" or known is None or known == raw_weights,
                    "change roster differs from its context")
            rosters[height, me] = raw_weights
        require(me <= len(w), "signer outside roster")
        require(step != "Decided" and r >= current, "change after decision or regression")
        if history is not None:
            history.append(dict(height=height, weights=list(map(number, powers.split(","))),
                                me=me, table=votes(counted),
                                start=(current, step, before, old[4], old[6]),
                                end=(r, next_step, after, new[4], new[6])))
        if r > current or (step == "PreRound" and next_step == "Propose"):
            proofs.pop((height, me), None)
            require(next_step == "Propose" and old[:4] == new[:4]
                    and new[4:] == ["-"]*3, "round start lost a role or retained an intent")
            if me:
                expected = ["Signed", h, str(r), who, next_step, f"{h}:{r}:E:{who}:-"]
            return

        if next_step == "Decided":
            require(old == new and new[3] != "-", "decision changed its pending package")
            expected = ["Decide", h, rnd, who, next_step, powers, new[3]]
            return

        row = dict(height=height, round=r, weights=w, me=me, step=step, before=before)
        if old[6] != new[6]:
            require(old[6] == "-" and step == "Propose", "replaced proposal intent")
            last = before["valid"]["value"]
            require(not last or offer and offer[:2] == (context, last),
                    "proposed over a valid value without asking the host")
            yes = bool(last) and offer[2]
            offer = None
            result[2].append(dict(row, yes=yes, p=header(new[6])))
            expected = ["Proposed", h, rnd, who, next_step, new[6], new[6].split(":")[-1]]

        times = [None if t == "-" else number(t) for t in timers.split(",")]
        require(len(times) == 4, "incomplete timers")
        issued = [i for i in (4, 5) if old[i] != new[i]]
        require(len(issued) <= 1, "two simultaneous vote intents")
        if issued:
            i = issued[0]
            require(old[i] == "-" and me, "replaced intent or observer vote")
            chosen = vote(new[i])
            require(chosen["signer"] == me and chosen["round"] == current
                    and chosen["phase"] == ("V" if i == 4 else "C"), "wrong vote coordinates")
            expected = ["Signed", h, rnd, who, next_step, new[i]]

        yes = approval == (context, slot)
        adopted = old[:3] != new[:3]
        if issued == [4]:
            require(step == "Propose" and not adopted, "prevote outside proposal step")
            expired = 0 in times[:2]
            if slot == "-":
                require(expired and not chosen["value"], "vote without a proposal or timeout")
            else:
                p = dict(proposal(slot), justified=flag(justified), checking=flag(checking))
                require(p["round"] == r and p["value"] == p["body"], "wrong active proposal")
                pv = dict(row, p=p, yes=yes, expired=expired, vote=chosen["value"])
                if not p["fresh"]:
                    # The local proposer already holds its certificate. For a
                    # received proposal, look up the exact header in this round.
                    key = slot.rsplit(":", 2)[0]
                    if key == old[6] and old[2] != "-":
                        pv["proof"] = package(old[2])[1]
                    else:
                        pv["proof"] = proofs.get((height, me), {}).get(
                            key, dict(phase="V", round=0, value=0, votes=[]))
                    if history is not None and p["justified"]:
                        history[-1].update(prior=p["prior"], proof=pv["proof"]["votes"])
                result[3 if p["fresh"] else 4].append(pv)
        elif issued == [5] and chosen["value"] == 0:
            result[8].append(dict(row, after=after, counted=votes(counted), expired=times[2] == 0))
        elif adopted or issued == [5]:
            p, cert = package(new[2])
            require(p == proposal(slot) and p["round"] == r and next_step == "Precommit",
                    "valid certificate does not belong to the active proposal")
            prior_vote = vote(old[4])["value"] if me else 0
            if history is not None:
                history[-1]["proof"] = cert["votes"]
            result[7].append(dict(row, p=p, cert=cert, counted=votes(counted), after=after,
                                  yes=yes, prevote=prior_vote))
        elif approval is not None:
            raise ValueError("host approval not followed by an adoption or a vote")

    # The engine tests run serially. A positive callback belongs only to the
    # immediately following choice for that exact proposal. Witness each new
    # intent at the signing boundary, and each decision at the host handoff.
    # An offer is the host's answer about proposing the valid value again.
    # Each proposal and decision is followed by the order of proposers the engine drew.
    expected = approval = offer = unordered = None
    for line, raw in enumerate(text.splitlines()[1:], 2):
        try:
            tokens = raw.split()
            action, h, rnd, who, step, *fields = tokens
            height, current = number(h), number(rnd)
            me = 0 if who == "-" else number(who)+1
            context = (height, current, me, step)
            require(step in ("PreRound", "Propose", "Prevote", "Precommit", "Decided"), "bad step")
            if unordered:
                require(action == "Order" and context == unordered[0], "missing proposer order")
                seats, = fields
                unordered[1]["order"] = [number(seat)+1 for seat in seats.split(",")]
                unordered = None
                continue
            if expected:
                require(tokens == expected, "missing or mismatched signature or decision")
                expected = None
            else:
                require(action in ("Change", "Host", "Offer", "Proof"), "unmatched output")
            if approval:
                require(action == "Change" and (context, fields[1]) == approval, "stale host approval")
            if action == "Host":
                slot, allowed = fields
                approval = (context, slot) if flag(allowed) else None
            elif action == "Offer":
                held, allowed = fields
                offer = (context, proposal(held)["value"], flag(allowed))
            elif action == "Proof":
                key, group, *local = fields
                p, cert = header(key), certificate(group)
                require(len(local) == (3 if records_unrefused else 0), "wrong proof observation fields")
                if records_unrefused:
                    require(not p["fresh"], "prior-round proof for a fresh proposal")
                    cert = local_proof(cert, *local)
                if cert is not None and cert["round"] == p["prior"] and cert["value"] == p["value"]:
                    proofs.setdefault((height, me), {})[key] = cert
            elif action == "Change":
                change(fields)
                require(not (offer and offer[2]), "approved offer not followed by its proposal")
                approval = offer = None
            elif action == "Proposed":
                unordered = (context, result[2][-1])
            elif action == "Signed" and history is not None:
                history[-1]["signed"] = vote(fields[0])
            elif action == "Decide":
                powers, pending = fields
                p, cert = package(pending)
                if history is not None:
                    history[-1].update(output=dict(round=p["round"], value=p["value"]),
                                       proof=cert["votes"])
                result[12].append(dict(height=height, weights=weights(powers), p=p, cert=cert))
                unordered = (context, result[12][-1])
        except (IndexError, ValueError) as e:
            raise ValueError(f"Choice line {line}: {e}") from e
    require(not (expected or approval or unordered or offer and offer[2]), "capture ends before a choice or output")
    require(result, "no vote, proposal or decision")
    return dict(result)


def check(rule, data):
    return tlc(HERE / "ChoiceReplay.tla", HERE / f"TL{rule}Replay.cfg",
               HERE.parent / "spec/Choices.tla", HERE.parent / "spec/Voting.tla",
               records=list(map(tla, data)))
