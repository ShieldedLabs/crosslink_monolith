#!/usr/bin/env python3
"""Recompute the two full-parent medians and both v5 flat results from retained trials."""
from collections import defaultdict
from csv import DictReader, writer
from io import StringIO
from math import isfinite
from pathlib import Path
import argparse
import re
from statistics import median

HERE = Path(__file__).resolve().parent
V = HERE.parents[1] / 'verification'
METRICS = 'prove_s prove_wall_s verify_s verify_wall_s prove_peak_kib verify_peak_kib'.split()
STAGES = {
    'flat': 'commit hash links open'.split(),
    'parent': 'witness commit hash arithmetic linear opening'.split(),
}
HARDWARE = {'intel': 'Intel Core i7-13700HX', 'apple': 'M4 Pro (Virtual)'}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def pin(file, name):
    pins = {line.split()[1]: line.split()[0] for line in (V / file).read_text().splitlines()}
    return pins[name]


def load():
    expected = {
        'flat': (448380, 238, pin('compact/v5/cases/certificates.sha256', 'h10.v5')),
        'parent': (309580, 476, pin('recursion/full/parents.sha256', 'h10-h11.full')),
    }
    groups = defaultdict(dict)
    with (HERE / 'trials.csv').open(newline='') as source:
        for row in DictReader(source):
            device, workload, build = key = tuple(row[k] for k in ('device', 'workload', 'build'))
            require(device in HARDWARE and workload in STAGES and build, key)
            i = int(row['trial'])
            require(i > 0 and i not in groups[key], (key, i))
            require(re.fullmatch('[0-9a-f]{64}', row['binary_sha256']), (key, 'binary digest'))
            require((int(row['proof_bytes']), int(row['public_bytes']), row['proof_sha256']) ==
                    expected[workload], (key, 'proof identity'))
            for column in METRICS + [stage + '_s' for stage in STAGES[workload]]:
                value = float(row[column])
                require(isfinite(value) and value > 0, (key, column))
            for part in ['prove', 'verify']:
                require(int(row[part + '_peak_kib']) <= 8 * 1024**2, (key, 'memory cap'))
                require(float(row[part + '_wall_s']) >= float(row[part + '_s']), (key, part))
            require((build in ('base', 'base_one')) == (row['control_verify_s'] == ''), key)
            if row['control_verify_s']:
                require(0 < float(row['control_verify_s']) <= float(row['control_wall_s']), key)
            groups[key][i] = row
    for device in HARDWARE:
        for work in STAGES:
            arms = [group for (hw, kind, _), group in groups.items() if (hw, kind) == (device, work)]
            first = groups[device, work, 'base']
            require(len(arms) >= 2 and len(first) >= 5, (device, work))
            for arm in arms:
                require(set(arm) == set(range(1, len(first) + 1)), 'missing trial')
                require(len({row['binary_sha256'] for row in arm.values()}) == 1, 'build changed')
            for i in first:
                order = {int(arm[i]['order']) for arm in arms}
                require(order == set(range(1, len(arms) + 1)), 'incomplete round')
                for arm in arms:
                    expected_order = int(arm[1]['order'])
                    if i % 2 == 0:
                        expected_order = len(arms) + 1 - expected_order
                    require(int(arm[i]['order']) == expected_order, 'order mismatch')
    return groups


def number(x):
    return f'{x:.10f}'.rstrip('0').rstrip('.')


def values(arm, field):
    return [float(arm[i][field]) for i in sorted(arm)]


def summaries(groups, selected, write):
    def render(name, columns, rows):
        buf = StringIO()
        csv = writer(buf, lineterminator='\n')
        csv.writerow(columns)
        csv.writerows(rows)
        path = HERE / (name + '.csv')
        if write:
            path.write_text(buf.getvalue())
        else:
            require(buf.getvalue() == path.read_text(), 'stale medians in ' + name)

    metrics = ['median_' + k for k in METRICS]
    names = ['hardware', 'runs'] + metrics
    def summary(device, arm):
        return [HARDWARE[device], len(arm), *(number(median(values(arm, k))) for k in METRICS)]

    flat, comparisons = [], []
    for device in HARDWARE:
        for work in STAGES:
            opt = selected[device, work]
            arm = groups[device, work, opt]
            require(arm and opt != 'base', (device, work, opt))
            sizes = [arm[1]['proof_bytes'], arm[1]['public_bytes']]
            if work == 'parent':
                render(device, names + ['parent_bytes', 'public_bytes'], [summary(device, arm) + sizes])
                stages = []
                for label in ['base', opt]:
                    run = groups[device, work, label]
                    stages.append([label, len(run), *(number(1000 * median(values(run, k + '_s')))
                                                    for k in STAGES[work])])
                render(device + '-stages', ['build', 'pairs'] + [s + '_median_ms' for s in STAGES[work]], stages)
            else:
                residuals = [float(r['prove_s']) - sum(float(r[k + '_s']) for k in STAGES[work])
                             for r in arm.values()]
                require(min(residuals) >= 0, 'flat stage timer mismatch')
                flat.append(summary(device, arm) + sizes + [number(median(residuals))] +
                            [number(median(values(arm, k + '_s'))) for k in STAGES[work]])
            print(device, work, opt, len(arm), 'trials', number(median(values(arm, 'prove_s'))),
                  'seconds,', sum(x < (1 if work == 'parent' else 5) for x in values(arm, 'prove_s')),
                  'below 1 s' if work == 'parent' else 'below 5 s')
    render('flat', names + ['proof_bytes', 'public_bytes', 'other_s'] + [s + '_s' for s in STAGES['flat']], flat)
    for (device, work, label), arm in sorted(groups.items()):
        if label == 'base':
            continue
        reference = ('base_one' if label in ('combined_one', 'learned_one') and
                     (device, work, 'base_one') in groups else 'base')
        for field in METRICS:
            a = values(groups[device, work, reference], field)
            b = values(arm, field)
            changes = [100 * (x / y - 1) for x, y in zip(b, a, strict=True)]
            comparisons.append([device, work, reference, label, len(arm), field,
                                number(median(a)), number(median(b)), round(median(changes), 4),
                                sum(x < 0 for x in changes), sum(x == 0 for x in changes)])
    render('paired', 'device workload reference candidate pairs metric reference_median candidate_median '
           'median_paired_change_pct pairs_lower pairs_equal'.split(), comparisons)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write', action='store_true', help='regenerate the summary CSVs')
    args = parser.parse_args()
    groups = load()
    selected = {('intel', 'parent'): 'learned', ('intel', 'flat'): 'release',
               ('apple', 'parent'): 'learned', ('apple', 'flat'): 'combined'}
    summaries(groups, selected, args.write)
    print('Checked', sum(map(len, groups.values())), 'records')
