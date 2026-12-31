"""Check one native archived append across two receiver abort/reopen boundaries.

SHA256 bytes connect peer observations; ordinals and session IDs remain local.
Independent clock/peer barriers never substitute for actual packet receipts.
"""
import argparse
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import tempfile
from native_composition import (CHANNELS, collect as collect_native, digest, exact_tip,
    feedback, fingerprint, load as load_native, marker_rows, native, packet_key, require)
from checks import expect, tla, tlc
from harness_observations import ordered_observations
from participation import history
from replay import snapshot_rows
from s2_roster.traces.roster import check_rows, roster_rows
HERE = Path(__file__).resolve().parent
CASE = "crosslink_native_archive_continues_after_receiver_restart"
ROLES = ("sender0", "sender1", "receiver0", "receiver1", "receiver2")


def fixture_packets(manifest):
    require(manifest.get("digest_algorithm") == "sha256", "unsupported packet digest algorithm")
    decisions = manifest["decisions"]
    require(len(decisions) == 5 and [d["height"] for d in decisions] == list(range(5)), "expected five decisions")
    for d in decisions:
        digest(d["tfc"]); digest(d["snapshot"])
    require(len({d["tfc"] for d in decisions}) == 5, "duplicate decision identity")
    for key, length in (("initial", 1), ("phase_target", 4), ("target", 5)):
        require(manifest[key] == dict(length=length, tfc=decisions[length-1]["tfc"]), "wrong phase target")
    require(manifest["roles"] == {role: CASE for role in ROLES}, "wrong continuation roles")
    packets = {}
    for p in manifest["packets"]:
        raw = bytes.fromhex(p["hex"])
        require(p["type"] == 66 and len(raw) == p["bytes"] and len(raw) >= 11 and raw[0] == 66,
                "wrong fixture framing")
        count, first = int.from_bytes(raw[1:3], "little"), int.from_bytes(raw[3:11], "little")
        require(1 <= first <= 4 and 1 <= count <= 4 and first+count <= 5, "wrong fixture range")
        require(hashlib.sha256(raw).hexdigest() == digest(p["digest"]), "fixture SHA256 mismatch")
        key = (66, len(raw), p["digest"])
        require(key not in packets, "duplicate packet fixture")
        packets[key] = set(range(first, first+count))
    ranges = {tuple(range(first, end)) for first in range(1, 5) for end in range(first+1, 6)}
    require(len(packets) == 10 and {tuple(sorted(v)) for v in packets.values()} == ranges, "missing packet ranges")
    return decisions, packets


def harness_outcomes(manifest, captures):
    decisions, _ = fixture_packets(manifest)
    outcomes = {}
    actions = {"sender0": [4], "sender1": [5, 2], "receiver0": [0, 1, 4],
               "receiver1": [6, 1, 4], "receiver2": [3]}
    for role, lives in (("sender", 2), ("receiver", 3)):
        parts = [captures[f"{role}{i}"] for i in range(lives)]
        rows, restarts = ordered_observations("".join(p["timing"] for p in parts),
                                              "".join(p["log"] for p in parts), CASE)
        require(len(restarts) == lives-1 and all(mode == ("exiting" if role == "sender" else "aborting")
                                                for _, mode in restarts), "wrong continuation restarts")
        bounds = [-1, *[i for i, _ in restarts], rows[-1]["index"]+1]
        for life in range(lives):
            part = [r for r in rows if bounds[life] < r["index"] < bounds[life+1]]
            lengths = ([1, 4] if life == 0 else [4, 5]) if role == "sender" else (
                [1, 4] if life == 0 else [4, 5] if life == 1 else [5])
            tips, observed = [r for r in part if r["kind"] == "EXPECT_POS_CHAIN_LENGTH"], []
            require(tips, "missing exact phase tips")
            for row in tips:
                matched = [n for n in lengths if row["message"] ==
                    f"PoS chain length: expected {n}, actually {n}; tip expected {decisions[n-1]['tfc']}, actually {decisions[n-1]['tfc']}"]
                require(len(matched) == 1, "unexpected phase tip")
                n = matched[0]; exact_tip(row, n, decisions[n-1]["tfc"])
                if not observed or observed[-1] != n:
                    observed.append(n)
            require(observed == lengths, "phase tips missing or reversed")
            markers = marker_rows(part)
            require([d["action"] for _, d in markers] == actions[f"{role}{life}"], "wrong phase barriers")
            for _, d in markers:
                n = 1 if d["action"] == 0 else 4 if d["action"] in (5, 6) or life == 0 else 5
                require(d == dict(action=d["action"], role=role, length=n, tfc=decisions[n-1]["tfc"]),
                        "wrong barrier state")
        if role == "receiver":
            require(not any(r["kind"] in ("LOAD_POS", "RECV_STP_PACKET") for r in rows), "independent receiver import")
        outcomes[role] = rows
    return outcomes


def prefixes(captures, role, decisions):
    lives = 2 if role == "sender" else 3
    channels = {k: "".join(captures[f"{role}{i}"][k] for i in range(lives)) for k in CHANNELS[:-1]}
    snapshots = snapshot_rows(channels["BFT_SNAPSHOT_TRACE"])
    voters = roster_rows(channels["BFT_ROSTER_TRACE"], channels["BFT_SNAPSHOT_TRACE"])
    expected = [(1, "Applied", h) for h in range(4)] + [(2, "Restored", h) for h in range(4)] + [(2, "Applied", 4)]
    if role == "receiver":
        expected.extend((3, "Restored", h) for h in range(5))
    require([(s["run"], s["event"], s["height"]) for s in snapshots] == expected and len(voters) == len(expected),
            "wrong applied/restored continuation prefix")
    entries = [[] for _ in range(lives)]
    for s, roster in zip(snapshots, voters):
        d = decisions[s["height"]]
        require(s["tfc"] == s["publishedTFC"] == d["tfc"] and
                s["firstParent"] == s["chainSnapshot"] == s["publishedSnapshot"] == d["snapshot"], "wrong continuation snapshot")
        entries[s["run"]-1].append(dict(tfc=d["tfc"], snapshot=d["snapshot"],
            roster={f: [(k, str(p)) for k, p in roster[f]] for f in ("selected", "active")}))
    require(entries[0] == entries[1][:4] and (lives == 2 or entries[1] == entries[2]), "restart changed voting context")
    states = history(channels["BFT_FINALITY_TRACE"])
    require(sum(r["boot"] for r in states) == lives and not any(r["stopped"] for r in states), "wrong continuation lifetimes")
    return entries, voters, states


def durable_projection(manifest, captures):
    decisions, _ = fixture_packets(manifest)
    outcomes = harness_outcomes(manifest, captures)
    receiver, roster, states = prefixes(captures, "receiver", decisions)
    sender, sender_roster, _ = prefixes(captures, "sender", decisions)
    require(sender == receiver[:2], "sender/receiver durable contexts differ")
    samples, run, extended = {2: [], 3: []}, 0, False
    for row in states:
        run += int(row["boot"])
        if run == 2:
            require(row["snapshot"] in (decisions[3]["snapshot"], decisions[4]["snapshot"]), "wrong continuation state")
            if row["snapshot"] == decisions[4]["snapshot"]:
                extended = True
                continue
            require(not extended, "continuation regressed")
            live, restored = receiver[0], receiver[1][:4]
        elif run == 3:
            require(row["snapshot"] == decisions[4]["snapshot"], "wrong final restored state")
            live, restored = receiver[1], receiver[2]
        else:
            continue
        samples[run].append(dict(live=live, restored=restored, stopped=row["stopped"], suspended=row["suspended"],
                                task=row["task"], output=any(v != "Stop" for v in row["outputs"])))
    require(extended and all(samples[i] and not samples[i][-1]["suspended"] for i in (2, 3)), "restoration did not finish")
    return dict(samples=samples[2]+samples[3], roster=roster, sender_roster=sender_roster,
                prefixes=receiver, outcomes=outcomes, target=manifest["target"])


def request_keys(height):
    """Independent 0x41/u64/u16 framing with the bounded maximum count 64."""
    return {(65, 11, hashlib.sha256(bytes([65])+height.to_bytes(8, 'little')+n.to_bytes(2, 'little')).hexdigest()) for n in range(1, 65)}


def status_key(length):
    return (64, 9, hashlib.sha256(bytes([64])+length.to_bytes(8, 'little')).hexdigest())


def transfer(sender, receiver, fixtures, heights):
    requests, receipts = native(receiver, 'NativeOffer', 65), native(receiver, 'NativeReceive', 66)
    require(requests and receipts, 'missing receiver request or archive receipt')
    require(all(packet_key(e) in request_keys(min(heights)) for e in requests), 'request names wrong archive height')
    require(all(packet_key(e) in fixtures for e in receipts) and set.union(*(fixtures[packet_key(e)] for e in receipts)) == set(heights), 'wrong received phase range')
    requested, replied = {packet_key(e) for e in requests}, {packet_key(e) for e in receipts}
    received = [e for e in native(sender, 'NativeReceive', 65) if packet_key(e) in requested]
    offers = [e for e in native(sender, 'NativeOffer', 66) if packet_key(e) in replied]
    require(received and offers and replied <= {packet_key(e) for e in offers}, 'missing paired donor request/reply')
    ss, rs = {e['data']['session'] for e in received+offers}, {e['data']['session'] for e in requests+receipts}
    require(len(ss) == len(rs) == 1, 'phase transfer switched local sessions')
    require(min(e['ordinal'] for e in received) < min(e['ordinal'] for e in offers) and min(e['ordinal'] for e in requests) < min(e['ordinal'] for e in receipts), 'phase request/reply reversed')
    return dict(sender_session=next(iter(ss)), receiver_session=next(iter(rs)), received=received, offers=offers, requests=requests, receipts=receipts)


def decision_admissions(events, decisions, role):
    """Stored callbacks must exactly reconstruct the prior lifetime's prefix."""
    schedules = {
        'sender0': [('Engine', 0)]+[('Import', h) for h in range(1, 4)],
        'sender1': [('Stored', h) for h in range(4)]+[('Import', 4)],
        'receiver0': [('Engine', 0)]+[('Fetched', h) for h in range(1, 4)],
        'receiver1': [('Stored', h) for h in range(4)]+[('Fetched', 4)],
        'receiver2': [('Stored', h) for h in range(5)],
    }
    observed = [e for e in events if e['kind'] == 'Decided']
    expected = [[source, str(height), decisions[height]['tfc'], decisions[height]['snapshot']]
                for source, height in schedules[role]]
    require([e['fields'][:4] for e in observed] == expected, 'wrong '+role+' stored/new decision callbacks')
    return [e for e in observed if e['fields'][0] != 'Stored' and e['fields'][1] != '0']


def project(manifest, captures):
    require(set(captures) == set(ROLES), 'missing continuation capture')
    decisions, fixtures = fixture_packets(manifest)
    result = durable_projection(manifest, captures)
    events = {role: feedback(captures[role]['BFT_FEEDBACK_TRACE']) for role in ROLES}
    admissions = {role: decision_admissions(rows, decisions, role) for role, rows in events.items()}
    require(not any(e['data'] for e in events['sender0']), 'preparation sender had native traffic')
    phases = [transfer(events['sender1'], events[f'receiver{i}'], fixtures, heights) for i, heights in enumerate(((1, 2, 3), (4,)))]
    require(phases[0]['sender_session'] != phases[1]['sender_session'], 'continuation reused donor session')
    appended = [e for e in events['sender1'] if e['kind'] == 'Decided' and e['fields'][:2] == ['Import', '4']]
    require(len(appended) == 1 and appended[0]['fields'][:4] == ['Import', '4', decisions[4]['tfc'], decisions[4]['snapshot']], 'missing exact donor append')
    cutoff, ss, rs = appended[0]['ordinal'], phases[1]['sender_session'], phases[1]['receiver_session']
    def status(role, kind, session, before=None):
        return [e for e in native(events[role], kind, 64) if e['data']['session'] == session
                and packet_key(e) == status_key(4) and (before is None or e['ordinal'] < before)]
    def paired(offers, receipts):
        return any(packet_key(a) == packet_key(b) for a in offers for b in receipts)
    require(paired(status('receiver1', 'NativeOffer', rs), status('sender1', 'NativeReceive', ss, cutoff)), 'fresh status not received before donor append')
    require(paired(status('sender1', 'NativeOffer', ss, cutoff), status('receiver1', 'NativeReceive', rs, min(e['ordinal'] for e in phases[1]['requests']))), 'receiver lacks pre-append status before request')
    require(cutoff < min(e['ordinal'] for e in phases[1]['received']), 'request4 preceded donor append')
    for i, heights in enumerate(((1, 2, 3), (4,))):
        fetched = admissions[f'receiver{i}']
        require([e['fields'][:4] for e in fetched] == [['Fetched', str(h), decisions[h]['tfc'], decisions[h]['snapshot']] for h in heights], 'receiver did not fetch exact phase prefix')
        for event, height in zip(fetched, heights):
            require(any(r['ordinal'] < event['ordinal'] and height in fixtures[packet_key(r)] for r in phases[i]['receipts']), 'fetched decision preceded archive receipt')
    prior = {phase['sender_session'] for phase in phases}
    offers = [e for e in native(events['sender1'], 'NativeOffer', 64)
              if e['data']['session'] not in prior and packet_key(e) == status_key(5)]
    require(paired(offers, native(events['receiver2'], 'NativeReceive', 64)), 'missing final fresh status delivery')
    result['packets'] = sum(len(p['receipts']) for p in phases)
    return result


def replay(result):
    for label, rows in (('receiver', result['roster']), ('donor', result['sender_roster'])):
        expect(check_rows(rows), 'continuation '+label+' roster', states=len(rows))
    module = HERE.parent/'history/HistoryReplay.tla'
    expect(tlc(module, module.with_suffix('.cfg'), HERE.parent/'spec/DecisionHistory.tla', records=list(map(tla, result['samples']))), 'two continuation restorations')


def mutate_feedback(captures, role, change):
    changed = deepcopy(captures)
    lines = changed[role]['BFT_FEEDBACK_TRACE'].splitlines()
    body = change([line.split(' ', 2)[1:] for line in lines[1:]])
    changed[role]['BFT_FEEDBACK_TRACE'] = lines[0]+'\n'+''.join(f"{i} {' '.join(f)}\n" for i, f in enumerate(body, 1))
    return changed


def controls(manifest, captures, result):
    def reject(label, m=manifest, c=captures):
        try:
            project(m, c)
        except ValueError:
            print(label+': rejected')
        else:
            raise ValueError('accepted '+label)
    changed = deepcopy(manifest); changed['target']['tfc'] = '0'*64
    reject('wrong continuation target', changed)
    changed = deepcopy(manifest)
    raw = bytearray.fromhex(changed['packets'][-1]['hex']); raw[-1] ^= 1
    changed['packets'][-1]['hex'] = raw.hex()
    reject('changed body without digest update', changed)
    for kind, role, typ in (('NativeOffer', 'receiver1', 65), ('NativeReceive', 'sender1', 65), ('NativeOffer', 'sender1', 66), ('NativeReceive', 'receiver1', 66), ('NativeReceive', 'sender1', 64)):
        reject('missing '+role+' '+kind+str(typ), c=mutate_feedback(captures, role, lambda rows, kind=kind, typ=typ: [f for f in rows if not (f[0] == kind and json.loads(f[1])['type'] == typ)]))
    def stale(rows):
        for f in rows:
            if f[0] in ('NativeOffer', 'NativeReceive'):
                packet = json.loads(f[1]); packet['session'] = 1; f[1] = json.dumps(packet)
        return rows
    reject('stale donor transfer session', c=mutate_feedback(captures, 'sender1', stale))
    donor = feedback(captures['sender1']['BFT_FEEDBACK_TRACE'])
    second = next(e['data']['session'] for e in native(donor, 'NativeReceive', 65)
                  if packet_key(e) in request_keys(4))
    def late_status(rows):
        moved = [f for f in rows if f[0] == 'NativeReceive' and json.loads(f[1])['type'] == 64
                 and json.loads(f[1])['session'] == second]
        return [f for f in rows if f not in moved][:-1]+moved+[rows[-1]]
    reject('fresh status received only after append4', c=mutate_feedback(captures, 'sender1', late_status))
    def early_request(rows):
        moved = [f for f in rows if f[0] == 'NativeReceive' and json.loads(f[1])['type'] == 65
                 and json.loads(f[1])['session'] == second]
        return moved+[f for f in rows if f not in moved]
    reject('request4 before donor append4', c=mutate_feedback(captures, 'sender1', early_request))
    def wrong_request(rows):
        for f in rows:
            if f[0] == 'NativeOffer' and json.loads(f[1])['type'] == 65:
                packet = json.loads(f[1]); packet['digest'] = next(iter(request_keys(3)))[2]
                f[1] = json.dumps(packet)
        return rows
    reject('fresh request names old height', c=mutate_feedback(captures, 'receiver1', wrong_request))
    def early_fetched(rows):
        i = next(i for i, f in enumerate(rows) if f[0] == 'Decided' and f[1].startswith('Fetched 4 '))
        rows.insert(0, rows.pop(i)); return rows
    reject('fetched4 before receipt', c=mutate_feedback(captures, 'receiver1', early_fetched))
    def imported(rows):
        for f in rows:
            if f[0] == 'Decided' and f[1].startswith('Fetched 4 '):
                f[1] = f[1].replace('Fetched', 'Import', 1)
        return rows
    reject('import substituted for fetched4', c=mutate_feedback(captures, 'receiver1', imported))
    changed = deepcopy(captures)
    changed['receiver2']['BFT_SNAPSHOT_TRACE'] = changed['receiver2']['BFT_SNAPSHOT_TRACE'].replace(manifest['target']['tfc'], '0'*64)
    reject('wrong second restored prefix', c=changed)
    reject('missing feedback footer', c=mutate_feedback(captures, 'receiver2', lambda rows: rows[:-1]))
    module = HERE.parent/'history/HistoryReplay.tla'
    row = deepcopy(result['samples'][-1]); row['restored'][-1]['tfc'] = 'bad'
    expect(tlc(module, module.with_suffix('.cfg'), HERE.parent/'spec/DecisionHistory.tla', records=[tla(row)]), 'wrong restored continuation identity', violation='ObservedRecovery')
    row = dict(result['samples'][-1], suspended=True, task=True)
    expect(tlc(module, module.with_suffix('.cfg'), HERE.parent/'spec/DecisionHistory.tla', records=[tla(row)]), 'continuation votes while suspended', violation='ObservedRecovery')


def load(root, *, feedback_required=True):
    return load_native(Path(root), feedback_required=feedback_required, roles=ROLES)


def check(root, *, no_tlc=False):
    manifest, captures = load(root)
    result = project(manifest, captures)
    controls(manifest, captures, result)
    if not no_tlc:
        replay(result)
    print(f"Matched {result['packets']} native receipts and both continuation restorations")
    return result


def collect(output, *, recording='on'):
    return collect_native(output, recording=recording, test=CASE)


def run(output=None):
    if output is None:
        with tempfile.TemporaryDirectory(prefix='native-continuation-') as temporary:
            return run(temporary)
    return check(collect(output))


def behavioral_outcomes(root, mode):
    manifest, captures = load(root, feedback_required=mode == 'on')
    result = durable_projection(manifest, captures)
    if mode != 'on':
        for role in ROLES:
            require(not (root/role/'BFT_FEEDBACK_TRACE.txt').exists(), 'unexpected feedback file')
            warning = 'cannot start branch feedback trace' in captures[role]['log']
            require(warning == (mode == 'open-failure'), 'wrong per-life recorder diagnostic')
    inputs = {role: hashlib.sha256((root/f'{role}.zeccltf').read_bytes()).hexdigest() for role in ('sender', 'receiver')}
    verdicts = {role: [{key: row[key] for key in ('index', 'kind', 'accepted', 'should_fail')} for row in rows] for role, rows in result['outcomes'].items()}
    return dict(inputs=inputs, outcomes_sha256=fingerprint(verdicts), prefixes_sha256=fingerprint(result['prefixes']))


def recording_controls(output=None):
    if output is None:
        with tempfile.TemporaryDirectory(prefix='native-continuation-recording-') as temporary:
            return recording_controls(temporary)
    root = Path(output).resolve(); root.mkdir(parents=True, exist_ok=True)
    require(not any(root.iterdir()), 'continuation controls require a fresh directory')
    modes = {}
    for mode in ('on', 'off', 'open-failure'):
        capture = collect(root/mode, recording=mode)
        if mode == 'on':
            check(capture)
        modes[mode] = behavioral_outcomes(capture, mode)
    require(all(value == modes['on'] for value in modes.values()), 'recorder changed continuation inputs or outcomes')
    result = dict(identical_inputs=True, identical_outcomes=True, native_receipt_evidence='on only', modes=modes)
    (root/'result.json').write_text(json.dumps(result, indent=2)+'\n', encoding='utf-8')
    print('Native continuation recorder controls: identical supplied inputs and durable outcomes across three modes')
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('capture', type=Path, nargs='?')
    parser.add_argument('--output', type=Path)
    parser.add_argument('--recording-controls', action='store_true')
    args = parser.parse_args()
    if args.capture and (args.output or args.recording_controls):
        parser.error('existing capture and fresh collection are mutually exclusive')
    if args.capture:
        check(args.capture)
    elif args.recording_controls:
        recording_controls(args.output)
    else:
        run(args.output)


if __name__ == '__main__':
    main()
