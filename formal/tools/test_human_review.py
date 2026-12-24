"""Regression checks for scoped human judgements and independent reviewer accounting."""

from copy import deepcopy
import json
from pathlib import Path
import tempfile
import tomllib
import unittest
from unittest.mock import patch

import human_review as review


class HumanReviewTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        (self.root / 'formal/spec').mkdir(parents=True)
        (self.root / 'formal/spec/Helper.tla').write_text('''---- MODULE Helper ----
EXTENDS Naturals
Contains(xs, x) == x \\in xs
Unrelated(x) == x = 0
====
''')
        (self.root / 'formal/spec/Main.tla').write_text('''---- MODULE Main ----
EXTENDS Helper
Good(xs, x) == Contains(xs, x)
Other(x) == x = 0
====
''')
        (self.root / 'formal/spec/Model.tla').write_text('''---- MODULE Model ----
EXTENDS Main
Check == Good({1}, 1)
====
''')
        (self.root / 'formal/spec/Case.cfg').write_text('INVARIANT Check\n')
        (self.root / 'impl.rs').write_text('fn first() {}\nfn second() {}\n')
        (self.root / 'zip.md').write_text('Rule F1. Keep the prefix.\n\nExplanation.\n\nRule F2. Other rule.\n')
        (self.root / 'formal/properties.toml').write_text('''[[property]]
id = "TEST"
title = "Prefix"
category = "Safety"
requirement = "Keep x on the path."
assumptions = ["A valid path."]
directory = "formal/spec"
[property.rule]
id = "F1"
kind = "invariant"
depends_on = []
assumes = []
[property.human_review]
spec = "formal/spec/Main.tla"
statements = ["Good", "Other"]
definitions = []
[property.correspondence.writer]
model = "Model.tla"
configs = ["Case.cfg"]
[[property.correspondence.writer.claims]]
id = "TEST-C01"
claim = "First preserves the prefix."
inspect = ["Implementation#first"]
[property.artifacts]
"Draft ZIP" = "zip.md"
"Implementation" = "impl.rs"
[[candidate]]
id = "OTHER"
title = "Another contract"
category = "Networking"
requirement = "Retry."
''')
        self.entry = review.load_catalogue(self.root)['TEST']

    def fp(self, aspect, target='', entry=None):
        return review.fingerprint(entry or self.entry, aspect, target, self.root)

    def session(self, reviewer='alice', aspect='intent', target='', verdict='agree', completed='2026-12-23T02:00:00+00:00'):
        return dict(version=1, reviewer=reviewer, revision='a' * 40, mode='deep', origin='interactive',
                    started='2026-12-23T01:00:00+00:00', completed=completed,
                    review=[dict(property='TEST', aspect=aspect, target=target, verdict=verdict,
                                 fingerprint=self.fp(aspect, target)['digest'])])

    def write(self, session, name='one'):
        path = self.root / 'reviews/human' / session['reviewer'] / (name + '.toml')
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(review.render_toml(session))
        return path

    def test_transitive_import_change_only_invalidates_dependent_statement(self):
        good = self.fp('specification', 'Good')
        other = self.fp('specification', 'Other')
        path = self.root / 'formal/spec/Helper.tla'
        path.write_text(path.read_text().replace('x \\in xs', 'x \\notin xs'))
        self.assertNotEqual(good['digest'], self.fp('specification', 'Good')['digest'])
        self.assertEqual(other['digest'], self.fp('specification', 'Other')['digest'])
        self.assertFalse(good['uncertain'])

    def test_unrelated_operator_change_preserves_review(self):
        before = self.fp('specification', 'Good')
        path = self.root / 'formal/spec/Main.tla'
        path.write_text(path.read_text().replace('Other(x) == x = 0', 'Other(x) == x = 1'))
        self.assertEqual(before, self.fp('specification', 'Good'))

    def test_unresolved_import_is_recheck(self):
        path = self.root / 'formal/spec/Main.tla'
        path.write_text(path.read_text().replace('EXTENDS Helper', 'EXTENDS Helper, Missing'))
        self.assertIn('Unresolved imported module', self.fp('specification', 'Good')['uncertain'][0])

    def test_rust_change_keeps_intent_zip_spec_current(self):
        cases = [('intent', ''), ('zip', 'F1'), ('specification', 'Good'), ('correspondence', 'TEST-C01')]
        before = [self.fp(*case)['digest'] for case in cases]
        (self.root / 'impl.rs').write_text('fn first() { panic!() }')
        after = [self.fp(*case)['digest'] for case in cases]
        self.assertEqual(before[:3], after[:3])
        self.assertNotEqual(before[3], after[3])

    def test_zip_clause_is_scoped(self):
        before = self.fp('zip', 'F1')
        path = self.root / 'zip.md'
        path.write_text(path.read_text().replace('Rule F2. Other rule.', 'Rule F2. Updated rule.'))
        self.assertEqual(before, self.fp('zip', 'F1'))

    def test_dependency_contract_changes_invalidate_derived_intent(self):
        self.entry['prerequisites'] = ['OTHER']
        before = self.fp('intent')['digest']
        path = self.root / 'formal/properties.toml'
        path.write_text(path.read_text().replace('requirement = "Retry."', 'requirement = "Never retry."'))
        self.assertNotEqual(before, self.fp('intent')['digest'])

    def test_latest_review_per_person_and_target_and_skip_does_not_erase(self):
        self.write(self.session(), 'first')
        self.write(self.session(completed='2026-12-23T03:00:00+00:00'), 'second')
        self.write(self.session(verdict='skip', completed='2026-12-23T04:00:00+00:00'), 'skip')
        self.write(self.session(reviewer='bob'), 'bob')
        bucket = review.review_summary(root=self.root)['TEST']['aspects']['intent']
        self.assertEqual(bucket['count'], 2)
        self.assertEqual(len(bucket['rows']), 2)

    def test_disagreement_coexists_with_agreement(self):
        alice, bob = self.session(), self.session('bob', verdict='disagree')
        bob['review'][0]['note'] = 'I expect another outcome.'
        self.write(alice)
        self.write(bob)
        bucket = review.review_summary(root=self.root)['TEST']['aspects']['intent']
        self.assertEqual((bucket['count'], bucket['agree'], bucket['disagree']), (2, 1, 1))

    def test_partial_stale_retains_other_dimension(self):
        self.write(self.session(), 'intent')
        self.write(self.session(aspect='correspondence', target='TEST-C01'), 'rust')
        (self.root / 'impl.rs').write_text('fn first() { return; }')
        summary = review.review_summary(root=self.root)['TEST']['aspects']
        self.assertEqual(summary['intent']['count'], 1)
        self.assertEqual(summary['correspondence']['count'], 0)
        self.assertEqual(summary['correspondence']['stale'], 1)

    def test_malformed_and_duplicate_rows_rejected(self):
        for field, value in [('reviewer', '../other'), ('revision', 'bad'), ('version', 2), ('review', {})]:
            data = self.session()
            data[field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                review.validate_session(data, {'TEST': self.entry})
        data = self.session()
        data['review'].append(dict(data['review'][0]))
        with self.assertRaises(ValueError):
            review.validate_session(data, {})

    def test_historical_records_require_source_and_only_intent(self):
        data = self.session()
        data['origin'] = 'historical'
        with self.assertRaises(ValueError):
            review.validate_session(data, {})
        data['review'][0]['source'] = 'Explicit decision in transcript at pinned reference'
        review.validate_session(data, {})
        data['review'][0]['aspect'] = 'specification'
        with self.assertRaises(ValueError):
            review.validate_session(data, {})

    def test_custom_text_round_trip_and_question_notes(self):
        data = self.session(verdict='custom')
        data['review'][0]['answer'] = 'Maybe "x"\nshould be bounded. \\n is literal.'
        raw = review.render_toml(data)
        self.assertEqual(tomllib.loads(raw)['review'], data['review'])
        data['review'][0]['answer'] = ''
        with self.assertRaises(ValueError):
            review.validate_session(data, {})

    def test_selection_is_reproducible_and_scopes_topic(self):
        entries = review.load_catalogue(self.root)
        a = review.select_units(entries, 'scatter', 5, seed=3, root=self.root)
        self.assertEqual(a, review.select_units(entries, 'scatter', 5, seed=3, root=self.root))
        selection = review.select_units(entries, 'deep', 5, topic='networking', root=self.root)
        self.assertEqual([u['property'] for u in selection], ['OTHER'])

    def test_revision_guard_checks_code_probes_and_question_bank(self):
        units = [u for u in review.review_units(self.entry) if u['aspect'] == 'correspondence']
        calls = []
        def fake_git(root, *args):
            calls.append(args)
            if args[:2] == ('branch', '--show-current'):
                return 'dev'
            if 'impl.rs' in args:
                return ' M impl.rs'
            return ''
        with patch.object(review, 'git', side_effect=fake_git):
            with self.assertRaisesRegex(ValueError, 'selected review inputs'):
                review.require_committed_inputs(self.root, units, {'TEST': self.entry})
        self.assertIn('formal/questions.toml', calls[-1])
        self.assertIn('formal/spec/Helper.tla', calls[-1])

    def test_review_requires_dev(self):
        with patch.object(review, 'git', return_value='main'):
            with self.assertRaisesRegex(ValueError, 'dev'):
                review.require_committed_inputs(self.root, [], {})

    def test_multiline_import_requires_recheck(self):
        path = self.root / 'formal/spec/Main.tla'
        path.write_text(path.read_text().replace('EXTENDS Helper', 'EXTENDS Helper,\n Naturals'))
        self.assertTrue(any('Multiline imports' in u for u in self.fp('specification', 'Good')['uncertain']))

    def test_finalize_requires_confirmation_and_records_are_immutable(self):
        entries = review.load_catalogue(self.root)
        units = review.select_units(entries, 'deep', 1, topic='TEST', aspects=['intent'], root=self.root)
        unit = units[0]
        unit['fingerprint'] = self.fp('intent')['digest']
        session = self.session()
        session.update(session='a' * 12, units=units, review=[])
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            review.save_draft(self.root, session)
            review.main(['answer', session['session'], '--verdict', 'agree'])
            pending = review.main(['finalize', session['session']])
            self.assertTrue(pending['confirmation_required'])
            self.assertFalse((self.root / 'reviews').exists())
            done = review.main(['finalize', session['session'], '--confirm'])
            path = self.root / done['file']
            original = path.read_bytes()
            self.assertEqual(review.load_reviews(self.root)[0]['review'][0]['verdict'], 'agree')
            with self.assertRaisesRegex(ValueError, 'finalized'):
                review.main(['finalize', session['session'], '--confirm'])
            self.assertEqual(original, path.read_bytes())

    def test_draft_paths_reject_traversal(self):
        with self.assertRaises(ValueError):
            review.draft_path(self.root, '../escape')


if __name__ == '__main__':
    unittest.main()
