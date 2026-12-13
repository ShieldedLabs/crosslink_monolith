#!/usr/bin/env python3
"""Generate exact direct-scalar initializers; no operational action is changed.

Every finite function column from the historical generator is replaced by one
independent scalar choice per key. Redundant typing/domain assumptions are
omitted from the filter, not from the proof candidate: construction guarantees
them. The semantic filter is the remaining invAt conjuncts verbatim.
"""
from pathlib import Path
import argparse
import hashlib
import re

ROOT = Path(__file__).resolve().parent
PINNED = {
    'retention.qnt': 'ee3a5f1340e8833a28662fc1596150cef2f2c892411554fe1a8add4d9106018c',
    'retention_combined_leaf.qnt': 'fb8136024243e6ba70cb60730488340deab2230bab8e580b7ac22fcc1cda152a',
    'retention_combined_small.qnt': '9105ebbf03a562c35674027db0e74faff5a4aa909a5d9ef152295f6c555a2eee',
}

def require(ok, message):
    if not ok:
        raise ValueError(message)

def replace_once(text, old, new):
    require(text.count(old) == 1, 'expected exactly one occurrence: ' + old)
    return text.replace(old, new)

def generate(kind):
    require(kind in ['full', 'small'], 'unknown instance')
    small = kind == 'small'
    source = ROOT / ('retention_combined_small.qnt' if small else 'retention_combined_leaf.qnt')
    for filename in ['retention.qnt', source.name]:
        require(hashlib.sha256((ROOT / filename).read_bytes()).hexdigest() == PINNED[filename],
                'pinned input hash mismatch: ' + filename)
    text = source.read_bytes().decode('utf-8')
    old = 'retention_combined_small' if small else 'retention_combined_leaf'
    name = 'retention_combined_direct_' + kind
    marker = '  // A compact symbolic Cartesian generator.'
    require(text.count(marker) == 1 and text.count('  action arbitraryInit = {') == 1,
            'unexpected generator boundary count')
    require(text.count('\n}\n') == 2 and text.count('module ') == 2, 'unexpected module delimiters')
    prefix = text[:text.index(marker)]
    prefix = replace_once(prefix, 'module ' + old + ' {', 'module ' + name + ' {')
    tagtypes = f'''  // Exact field-factorization of the correlated tag/output Cartesian domains.
  pure def typedTag(t: Tag): bool = all {{
    t.h.in(0.to({0 if small else 1})), t.hdr.h == t.h,
    t.hdr.r.in(0.to(1)), t.hdr.v.in(values), t.hdr.salt.in(Set(0, 1)),
    t.gen.in(1.to({3 if small else 4})), t.birth.in(1.to({3 if small else 6})),
  }}
  pure def typedOutput(o: Output): bool = all {{
    o.h.in(0.to({0 if small else 1})), o.r.in(0.to(1)), o.v.in(values), o.kind.in(Set(0, 1)),
  }}
'''
    prefix = replace_once(prefix, '  pure def weakInvAt(', tagtypes + '  pure def weakInvAt(')
    prefix = replace_once(prefix, 'ts.subseteq(tagDomain), os.subseteq(outputDomain)',
                          'ts.forall(t => typedTag(t)), os.forall(o => typedOutput(o))')
    generator = text[text.index('  action arbitraryInit = {'):text.index('\n}\n', text.index('  action arbitraryInit = {'))]
    require(generator.count('    nondet ') == 44 and generator.count('.setOfMaps(') == 40,
            'unexpected input column/choice count')
    require(generator.count('    val imgs = imageKeys.mapBy(j => {') == 1 and generator.count('\n    all {') == 1,
            'unexpected record/filter delimiters')
    choices, substitutions = [], {}
    matched_columns = 0
    for line in generator.splitlines()[1:]:
        match = re.fullmatch(r'    nondet (\w+) = (imageKeys|tuples\(imageKeys, (slots|regions|roles)\))\.setOfMaps\((.*)\)\.oneOf\(\)', line)
        if not match:
            if '.setOfMaps(' in line:
                raise ValueError('unrecognized column choice: ' + line)
            continue
        matched_columns += 1
        var, keys, subkeys, domain = match.groups()
        count = {'slots': 3, 'regions': 4, 'roles': 3}.get(subkeys, 0)
        for j in range(2):
            for i in range(count) if count else [None]:
                suffix = str(j) if i is None else f'{j}_{i}'
                scalar = f'{var}_{suffix}'
                choices.append(f'    nondet {scalar} = {domain}.oneOf()')
                key = str(j) if i is None else f'({j}, {i})'
                substitutions[f'{var}.get({key})'] = scalar
    require(matched_columns == 40 and len(choices) == 190 and len(substitutions) == 190,
            'unexpected expanded scalar count')
    clockmax = 3 if small else 6
    # Substitute statically known image/position keys into each record expression.
    body = generator[generator.index('    val imgs = imageKeys.mapBy(j => {'):generator.index('\n    all {')]
    expression = body[len('    val imgs = imageKeys.mapBy(j => '):-1]
    images = []
    for j in range(2):
        image = re.sub(r'\bj\b', str(j), expression)
        for field, keys, count in [('bodies', 'slots', 3), ('certs', 'regions', 4), ('refs', 'roles', 3), ('crefs', 'roles', 3)]:
            pattern = re.compile(r'\b(' + field + r': )' + keys + r'\.mapBy\(([ik]) => (.*?)(?=,\n      (?:certs|refs|crefs|intent):)', re.S)
            require(len(list(pattern.finditer(image))) == 1, 'expected one generated field ' + field)
            match = pattern.search(image)
            element = match.group(3)
            if not element.endswith(')'):
                raise ValueError('unbalanced field ' + field)
            element = element[:-1]
            entries = [f'{i} -> ' + re.sub(r'\b' + match.group(2) + r'\b', str(i), element) for i in range(count)]
            image = image[:match.start()] + match.group(1) + 'Map(' + ', '.join(entries) + ')' + image[match.end():]
        for old_get, scalar in sorted(substitutions.items(), key=lambda pair: -len(pair[0])):
            image = image.replace(old_get, scalar)
        if '.get(' in image:
            raise ValueError('unsubstituted column: ' + image)
        images.append(f'    val x{j} = {image}')
    semantic = '''  pure def semanticInvAt(x: Image, y: Image, clock: int, ts: Set[Tag], os: Set[Output], ok: bool): bool = all {
    ok, wf(x, clock), wf(y, clock),
    ts.forall(t => t.birth <= clock and tagImage(x, t) and tagImage(y, t)),
    os.forall(o => valid.contains(o.v)),
    os.forall(a => os.forall(b =>
      a.h != b.h or a.kind != b.kind or (a.kind == 0 and a.r != b.r) or a.v == b.v)),
    imageStrength(x, clock, os), imageStrength(y, clock, os),
    x.h >= y.h, x.h == y.h implies x.r >= y.r,
  }
'''
    direct = '\n'.join(choices + [f'    nondet clock = 0.to({clockmax}).oneOf()',
        '    nondet ts = tagDomain.powerset().oneOf()', '    nondet os = outputDomain.powerset().oneOf()',
        '    nondet ok = Set(false, true).oneOf()'] + images)
    result = prefix + semantic + '  action arbitraryInit = {\n' + direct + '''
    all {
      semanticInvAt(x0, x1, clock, ts, os, ok),
      vol' = x0, dur' = x1, birth' = clock,
      tags' = ts, outputs' = os, callbackOK' = ok,
    }
  }
}
''' + f'''module {name}_monitor {{
  import {name}(MAX_H = {0 if small else 1}, MAX_R = 1, MAX_GEN = {3 if small else 4}, MAX_BIRTH = {clockmax},
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).*
  var didStep: bool
  action monitorInit = all {{ arbitraryInit, didStep' = false }}''' + '''
  action monitorRealInit = all { init, didStep' = false }
  action monitorStep = all { step, didStep' = true }
  action monitorStutter = all { stutter, didStep' = didStep }
  val monitorProof = (not(didStep) or proofAtom) == true
}
'''
    # Verify no map column choice survived and every scalar is referenced.
    require('.setOfMaps(' not in result[result.index('  action arbitraryInit = {'):], 'unexpanded map column')
    for line in choices:
        var = line.split()[1]
        require(len(re.findall(r'\b' + var + r'\b', result)) == 2, 'expected one reconstruction use: ' + var)
    return result

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    for kind in ['full', 'small']:
        path = ROOT / f'retention_combined_direct_{kind}.qnt'
        generated = generate(kind)
        if args.check:
            require(path.read_text() == generated, f'stale generated file {path}')
        else:
            path.write_text(generated)
        print(f'{path.name}: {len(generated.splitlines())} lines; ' + ('matches' if args.check else 'generated'))

if __name__ == '__main__':
    main()
