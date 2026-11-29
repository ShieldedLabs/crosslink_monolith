#!/usr/bin/env python3
"""Structural/finite-domain tests for the generator, not an induction proof."""
from pathlib import Path
import re
import runpy
import unittest

ROOT = Path(__file__).resolve().parent
GENERATE = runpy.run_path(str(ROOT / 'retention_combined_direct_prepare.py'))['generate']


def normalize(text):
    return re.sub(r'\s+', '', re.sub(r'//[^\n]*', '', text))


def definition(text, name, following):
    return text[text.index(name):text.index(following, text.index(name))]


class DirectEncoding(unittest.TestCase):
    def test_regeneration_and_independent_scalar_coverage(self):
        for kind, old in [('full', 'leaf'), ('small', 'small')]:
            with self.subTest(kind=kind):
                oldtext = (ROOT / f'retention_combined_{old}.qnt').read_text()
                newtext = GENERATE(kind)
                self.assertEqual(newtext, (ROOT / f'retention_combined_direct_{kind}.qnt').read_text())
                action = newtext[newtext.index('  action arbitraryInit = {'):newtext.index('\n}\n', newtext.index('  action arbitraryInit = {'))]
                expected = {}
                pattern = r'nondet (\w+) = (imageKeys|tuples\(imageKeys, (slots|regions|roles)\))\.setOfMaps\((.*)\)\.oneOf\(\)'
                for var, keys, subkeys, domain in re.findall(pattern, oldtext):
                    count = {'slots': 3, 'regions': 4, 'roles': 3}.get(subkeys, 0)
                    for image in range(2):
                        for position in range(count) if count else [None]:
                            name = f'{var}_{image}' + (f'_{position}' if position is not None else '')
                            expected[name] = domain
                actual = dict(re.findall(r'nondet (\w+) = (.*?)\.oneOf\(\)', action))
                for name, domain in expected.items():
                    self.assertEqual(actual.pop(name), domain)
                    self.assertEqual(len(re.findall(r'\b' + name + r'\b', action)), 2, name)
                self.assertEqual(set(actual), {'clock', 'ts', 'os', 'ok'})
                self.assertNotIn('.setOfMaps(', action)
                self.assertNotIn('.get(', action)
                # These are the ONLY imported-operational assignments: no normalization.
                self.assertIn("vol' = x0, dur' = x1, birth' = clock", action)
                self.assertIn("tags' = ts, outputs' = os, callbackOK' = ok", action)
                self.assertNotIn('step', action)
                print(f'{kind}: {len(expected)} independent scalar fields; exact domains/one reconstruction use each')

    def test_wf_is_frozen_wellformed(self):
        original = (ROOT / 'retention.qnt').read_text()
        wf = definition(original, '  def wellFormed(', '  // Strengthening required')
        wf = wf[wf.index('=') + 1:]
        wf = re.sub(r'\bbirth\b', 'clock', wf)
        # Only the free clock identifier, not record field labels, is substituted.
        wf = wf.replace('.clock', '.birth')
        for kind in ['full', 'small']:
            candidate = GENERATE(kind)
            part = definition(candidate, '  pure def wf(', '  // Exact field-factorization')
            # The prior weakInvAt boundary follows immediately in the historical source.
            self.assertEqual(normalize(wf), normalize(part[part.index('=') + 1:]))

    def test_candidate_unchanged_except_exact_membership_factorization(self):
        for kind, old in [('full', 'leaf'), ('small', 'small')]:
            source = (ROOT / f'retention_combined_{old}.qnt').read_text()
            generated = GENERATE(kind)
            start = '  pure def weakInvAt('
            end = '  // A compact symbolic Cartesian generator.'
            before = definition(source, start, end)
            after = definition(generated, start, '  pure def semanticInvAt(')
            before = before.replace('ts.subseteq(tagDomain), os.subseteq(outputDomain)',
                                    'ts.forall(t => typedTag(t)), os.forall(o => typedOutput(o))')
            self.assertEqual(normalize(before), normalize(after))
            actions = re.findall(r'  action (\w+)', generated)
            self.assertEqual(actions, ['arbitraryInit', 'monitorInit', 'monitorRealInit', 'monitorStep', 'monitorStutter'])

    def test_semantic_filter_is_exact_remaining_conjunction(self):
        for kind, old in [('full', 'leaf'), ('small', 'small')]:
            source = (ROOT / f'retention_combined_{old}.qnt').read_text()
            weak = definition(source, '  pure def weakInvAt(', '  // These are state invariants')
            weakbody = weak[weak.index('= all {') + len('= all {'):weak.rindex('}')]
            clockmax = 3 if kind == 'small' else 6
            typing = f'''\n    typedImage(x), typedImage(y), clock.in(0.to({clockmax})),
    ts.subseteq(tagDomain), os.subseteq(outputDomain), ok,\n'''
            self.assertTrue(weakbody.startswith(typing))
            non_typing = weakbody[len(typing):]
            pair = definition(source, '  pure def invAt(', '  val weakProof')
            pairbody = pair[pair.index('= all {') + len('= all {'):pair.rindex('}')]
            call = '\n    weakInvAt(x, y, clock, ts, os, ok),'
            self.assertTrue(pairbody.startswith(call))
            expected = 'all { ok, ' + non_typing + pairbody[len(call):] + '}'
            actual = definition(GENERATE(kind), '  pure def semanticInvAt(', '  action arbitraryInit = {')
            actual = actual[actual.index('=') + 1:]
            self.assertEqual(normalize(expected), normalize(actual))

    def test_hash_pins_fail_closed(self):
        from unittest.mock import patch
        real_read = Path.read_bytes
        for filename in ['retention.qnt', 'retention_combined_leaf.qnt', 'retention_combined_small.qnt']:
            def changed(path):
                data = real_read(path)
                return data + b' ' if path.name == filename else data
            kind = 'small' if filename.endswith('small.qnt') else 'full'
            with self.subTest(filename=filename), patch.object(Path, 'read_bytes', changed):
                with self.assertRaisesRegex(ValueError, 'pinned input hash mismatch'):
                    GENERATE(kind)
        with self.assertRaisesRegex(ValueError, 'unknown instance'):
            GENERATE('typo')

    def test_six_part_decomposition_has_exact_candidate_conjuncts(self):
        from collections import Counter
        def split_top(expression, separator):
            expression = expression.strip()
            if expression.startswith('all {'):
                expression = expression[len('all {'):expression.rindex('}')]
            chunks, start, depth, index = [], 0, 0, 0
            while index < len(expression):
                char = expression[index]
                if char in '({[':
                    depth += 1
                elif char in ')}]':
                    depth -= 1
                if depth == 0 and expression.startswith(separator, index):
                    chunks.append(expression[start:index].strip())
                    start = index + len(separator)
                    index = start
                else:
                    index += 1
            chunks.append(expression[start:].strip())
            return [chunk for chunk in chunks if chunk]
        def canonical(expression):
            expression = expression.strip()
            while expression.startswith('(') and expression.endswith(')'):
                expression = expression[1:-1].strip()
            return normalize(expression)
        generated = GENERATE('full')
        weak = definition(generated, '  pure def weakInvAt(', '  // These are state invariants')
        weak = weak[weak.index('=') + 1:]
        pair = definition(generated, '  pure def invAt(', '  val weakProof')
        pair = pair[pair.index('=') + 1:]
        expected = split_top(weak, ',') + split_top(pair, ',')[1:]
        substitutions = {'x': 'vol', 'y': 'dur', 'clock': 'birth', 'ts': 'tags', 'os': 'outputs', 'ok': 'callbackOK'}
        expected = [re.sub(r'\b(x|y|clock|ts|os|ok)\b', lambda m: substitutions[m.group()], part) for part in expected]
        source = (ROOT / 'retention.qnt').read_text()
        aliases = {
            'validOutputs': definition(source, '  val validOutputs = ', '  // One correct')[len('  val validOutputs = '):],
            'localNonEquivocation': definition(source, '  val localNonEquivocation = ', '  val safety')[len('  val localNonEquivocation = '):],
        }
        conjunct = (ROOT / 'retention_combined_direct_conjunct.qnt').read_text()
        actual = []
        names = ['shapePart', 'referencePart', 'tagPart', 'callbackPart', 'outputPart', 'orderPart']
        for name in names:
            expression = conjunct.split('  val ' + name + ' = ', 1)[1].split('\n  val ', 1)[0]
            parts = split_top(expression, ',' if expression.strip().startswith('all {') else ' and ')
            actual.extend(aliases.get(part, part) for part in parts)
        self.assertEqual(len(actual), 15)
        self.assertEqual(Counter(map(canonical, expected)), Counter(map(canonical, actual)))

    def test_conjunct_phase_is_unconditional_and_exact(self):
        source = (ROOT / 'retention_combined_direct_conjunct.qnt').read_text()
        for name, expected in {
            'monitorInit': "all { arbitraryInit, didStep' = false }",
            'monitorStep': "all { step, didStep' = true }",
            'monitorStutter': "all { stutter, didStep' = didStep }",
        }.items():
            self.assertEqual(source.count('  action ' + name + ' = '), 1)
            actual = source.split('  action ' + name + ' = ', 1)[1].split('\n', 1)[0]
            self.assertEqual(normalize(actual), normalize(expected))
        for component in ['Callback', 'Output']:
            expected = f'  val monitored{component}Atom = (not(didStep) or {component.lower()}Atom) == true'
            self.assertEqual(source.count(expected), 1)


if __name__ == '__main__':
    unittest.main(verbosity=2)
