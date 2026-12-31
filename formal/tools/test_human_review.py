"""Regression checks for scoped human judgements and independent reviewer accounting."""

from copy import deepcopy
import io
import json
import subprocess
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
        path.write_text(path.read_text(encoding='utf-8').replace('x \\in xs', 'x \\notin xs'))
        self.assertNotEqual(good['digest'], self.fp('specification', 'Good')['digest'])
        self.assertEqual(other['digest'], self.fp('specification', 'Other')['digest'])
        self.assertFalse(good['uncertain'])

    def test_unrelated_operator_change_preserves_review(self):
        before = self.fp('specification', 'Good')
        path = self.root / 'formal/spec/Main.tla'
        path.write_text(path.read_text(encoding='utf-8').replace('Other(x) == x = 0', 'Other(x) == x = 1'))
        self.assertEqual(before, self.fp('specification', 'Good'))

    def test_unresolved_import_is_recheck(self):
        path = self.root / 'formal/spec/Main.tla'
        path.write_text(path.read_text(encoding='utf-8').replace('EXTENDS Helper', 'EXTENDS Helper, Missing'))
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
        path.write_text(path.read_text(encoding='utf-8').replace('Rule F2. Other rule.', 'Rule F2. Updated rule.'))
        self.assertEqual(before, self.fp('zip', 'F1'))

    def test_dependency_contract_changes_invalidate_derived_intent(self):
        self.entry['prerequisites'] = ['OTHER']
        before = self.fp('intent')['digest']
        path = self.root / 'formal/properties.toml'
        path.write_text(path.read_text(encoding='utf-8').replace('requirement = "Retry."', 'requirement = "Never retry."'))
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
        path.write_text(path.read_text(encoding='utf-8').replace('EXTENDS Helper', 'EXTENDS Helper,\n Naturals'))
        self.assertTrue(any('Multiline imports' in u for u in self.fp('specification', 'Good')['uncertain']))

    def test_finalize_requires_confirmation_and_records_are_immutable(self):
        entries = review.load_catalogue(self.root)
        units = review.select_units(entries, 'deep', 1, topic='TEST', aspects=['intent'], root=self.root)
        unit = units[0]
        unit['fingerprint'] = self.fp('intent')['digest']
        unit['question'] = review.question_for(unit, entries, self.root)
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

    def test_deep_exact_property_rule_and_alias_expand_prerequisites_root_first(self):
        entries = review.load_catalogue(self.root)
        entries['TEST']['aliases'] = ['P-OLD']
        entries['TEST']['rule']['depends_on'] = ['OTHER']
        entries['OTHER']['prerequisites'] = ['THIRD', 'TEST']
        entries['THIRD'] = dict(id='THIRD', title='Lower contract', category='Safety',
                                requirement='Maintain the bound.', depends_on=['OTHER'])
        for topic in ('TEST', 'f1', 'p-old'):
            with self.subTest(topic=topic):
                units = review.select_units(entries, 'deep', 100, topic=topic, root=self.root)
                ids = [u['property'] for u in units]
                self.assertEqual(list(dict.fromkeys(ids)), ['TEST', 'OTHER', 'THIRD'])
                self.assertEqual(len(units), len({(u['property'], u['aspect'], u['target']) for u in units}))
                self.assertEqual(units[0]['aspect'], 'intent')
                selected = review.select_units(entries, 'deep', 100, topic=topic, aspects=['intent'], root=self.root)
                self.assertEqual([u['property'] for u in selected], ['TEST', 'OTHER', 'THIRD'])

    def test_cli_omitted_seed_generates_and_saves_new_reproducible_seeds(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        entries = review.load_catalogue(self.root)
        def fake_git(root, *args):
            return 'b' * 40 if args[-1] == 'HEAD:crosslink_book' else 'a' * 40
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder), \
                patch.object(review, 'git', side_effect=fake_git), \
                patch.object(review, 'require_committed_inputs'), \
                patch.object(review.random, 'SystemRandom') as entropy:
            entropy.return_value.randrange.side_effect = [114, 115]
            first = review.main(['start', '--aspect', 'intent', '--reviewer', 'alice', '--mode', 'scatter', '--count', '2'])
            second = review.main(['start', '--aspect', 'intent', '--reviewer', 'alice', '--mode', 'scatter', '--count', '2'])
            for response, seed in ((first, 114), (second, 115)):
                draft = json.loads(review.draft_path(self.root, response['session']).read_text(encoding='utf-8'))
                self.assertEqual(draft['seed'], seed)
                expected = review.select_units(entries, 'scatter', 2, seed=seed, root=self.root)
                self.assertEqual([(u['property'], u['aspect'], u['target']) for u in draft['units']],
                                 [(u['property'], u['aspect'], u['target']) for u in expected])
            self.assertEqual(entropy.return_value.randrange.call_count, 2)
            selected = review.main(['select', '--seed', '99', '--mode', 'scatter'])
            self.assertEqual(selected, review.select_units(entries, 'scatter', seed=99, root=self.root))
            self.assertEqual(entropy.return_value.randrange.call_count, 2)

    def test_scenario_bank_always_offers_custom_unsure_skip_without_duplicates(self):
        bank = self.root / 'formal/questions.toml'
        bank.write_text('''[[question]]
id = "question-one"
property = "TEST"
aspect = "intent"
prompt = "Which outcome should be allowed?"
options = ["Keep the prefix.", "Change the prefix.", "Skip"]
''')
        unit = review.review_units(self.entry)[0]
        result = review.question_for(unit, {'TEST': self.entry}, self.root)
        self.assertEqual(result['id'], 'question-one')
        self.assertEqual(result['options'][:2], ['Keep the prefix.', 'Change the prefix.'])
        self.assertIn('Other — enter an answer', result['options'])
        self.assertIn("I'm unsure", result['options'])
        self.assertEqual(result['options'].count('Skip'), 1)
        self.assertFalse(any(key in result for key in ('answer', 'correct', 'verdict')))

    def test_question_is_pinned_across_edits_and_override_is_rejected(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        bank = self.root / 'formal/questions.toml'
        bank.write_text('''[[question]]
id = "original"
property = "TEST"
aspect = "intent"
prompt = "Keep the original prefix?"
options = ["Keep it.", "Change it."]
''')
        def fake_git(root, *args):
            return 'a' * 40
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder), \
                patch.object(review, 'git', side_effect=fake_git), patch.object(review, 'require_committed_inputs'):
            first = review.main(['start', '--aspect', 'intent', '--reviewer', 'alice', '--topic', 'TEST', '--count', '1'])
            session_id = first['session']
            original = deepcopy(first['question'])
            bank.write_text(bank.read_text(encoding='utf-8').replace('original', 'changed'))
            resumed = review.main(['resume', session_id])
            self.assertEqual(resumed['question'], original)
            with self.assertRaisesRegex(ValueError, 'Question ID differs'):
                review.main(['answer', session_id, '--verdict', 'agree', '--question-id', 'changed'])
            draft = json.loads(review.draft_path(self.root, session_id).read_text(encoding='utf-8'))
            self.assertEqual(draft['review'], [])
            review.main(['answer', session_id, '--verdict', 'agree', '--question-id', 'original', '--answer', 'Keep it.'])
            done = review.main(['finalize', session_id, '--confirm'])
            record = tomllib.loads((self.root / done['file']).read_text(encoding='utf-8'))['review'][0]
            self.assertEqual(record['question_id'], original['id'])
            self.assertEqual(record['question_prompt'], original['prompt'])
            self.assertEqual(record['question_options'], original['options'])
            self.assertEqual(record['question_digest'], review.digest(original))
            record['question_prompt'] = 'A different question'
            data = self.session()
            data['review'] = [record]
            with self.assertRaisesRegex(ValueError, 'snapshot digest'):
                review.validate_session(data, {})

    def batch_draft(self, units=None):
        entries = review.load_catalogue(self.root)
        units = units or review.review_units(self.entry)
        for unit in units:
            unit['fingerprint'] = self.fp(unit['aspect'], unit['target'])['digest']
            unit['question'] = review.question_for(unit, entries, self.root)
        data = self.session()
        data.update(session='b' * 12, units=units, review=[])
        review.save_draft(self.root, data)
        return data['session']

    def test_checkpoints_confirm_only_new_answers_and_keep_session_resumable(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            session_id = self.batch_draft()
            for _ in range(2):
                review.main(['answer', session_id, '--verdict', 'agree'])
            pending = review.main(['checkpoint', session_id])
            self.assertTrue(pending['confirmation_required'])
            self.assertEqual(len(pending['summary']), 2)
            self.assertFalse((self.root / 'reviews').exists())
            first = review.main(['checkpoint', session_id, '--confirm'])
            original = (self.root / first['file']).read_bytes()
            self.assertFalse(first['finalized'])
            self.assertEqual(first['recorded'], 2)
            resumed = review.main(['resume', session_id])
            self.assertEqual(resumed['answered'], 2)
            self.assertEqual(resumed['recorded'], 2)
            self.assertEqual(resumed['unrecorded'], 0)
            again = review.main(['checkpoint', session_id, '--confirm'])
            self.assertIsNone(again['file'])
            self.assertEqual(again['review'], [])
            self.assertEqual(len(list((self.root / 'reviews/human').glob('*/*.toml'))), 1)
            review.main(['answer', session_id, '--verdict', 'unsure'])
            final_pending = review.main(['finalize', session_id])
            self.assertEqual(len(final_pending['summary']), 1)
            final = review.main(['finalize', session_id, '--confirm'])
            self.assertTrue(final['finalized'])
            self.assertEqual(len(final['review']), 1)
            self.assertEqual(final['recorded'], 3)
            self.assertEqual(len(final['files']), 2)
            self.assertEqual(original, (self.root / first['file']).read_bytes())
            sessions = review.load_reviews(self.root)
            self.assertEqual(sum(len(s['review']) for s in sessions), 3)
            targets = [(r['property'], r['aspect'], r['target']) for s in sessions for r in s['review']]
            self.assertEqual(len(set(targets)), 3)
            for command in ('answer', 'checkpoint', 'finalize'):
                argv = [command, session_id]
                argv += ['--verdict', 'agree'] if command == 'answer' else ['--confirm']
                with self.subTest(command=command), self.assertRaisesRegex(ValueError, 'finalized'):
                    review.main(argv)

    def test_finalizing_after_checkpoint_does_not_write_empty_batch(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            session_id = self.batch_draft()
            review.main(['answer', session_id, '--verdict', 'agree'])
            checkpoint = review.main(['checkpoint', session_id, '--confirm'])
            final = review.main(['finalize', session_id, '--confirm'])
            self.assertIsNone(final['file'])
            self.assertEqual(final['files'], [checkpoint['file']])
            self.assertEqual(len(list((self.root / 'reviews/human').glob('*/*.toml'))), 1)
            self.assertTrue(final['finalized'])

    def test_checkpoint_retry_after_interrupted_draft_save_reuses_identical_batch(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            session_id = self.batch_draft()
            review.main(['answer', session_id, '--verdict', 'agree'])
            with patch.object(review, 'save_draft', side_effect=OSError('Interrupted after file write')):
                with self.assertRaises(OSError):
                    review.main(['checkpoint', session_id, '--confirm'])
            files = list((self.root / 'reviews/human').glob('*/*.toml'))
            self.assertEqual(len(files), 1)
            original = files[0].read_bytes()
            with self.assertRaisesRegex(ValueError, 'Interrupted checkpoint'):
                review.main(['answer', session_id, '--verdict', 'agree'])
            retry = review.main(['checkpoint', session_id, '--confirm'])
            self.assertEqual(retry['recorded'], 1)
            self.assertEqual(len(list((self.root / 'reviews/human').glob('*/*.toml'))), 1)
            self.assertEqual(original, files[0].read_bytes())

    def test_checkpoint_preserves_original_source_scope_after_sources_change(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        unit = [u for u in review.review_units(self.entry) if u['target'] == 'Good']
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            session_id = self.batch_draft(unit)
            review.main(['answer', session_id, '--verdict', 'agree'])
            original_fp = self.fp('specification', 'Good')['digest']
            path = self.root / 'formal/spec/Helper.tla'
            path.write_text(path.read_text(encoding='utf-8').replace('x \\in xs', 'x \\notin xs'))
            checkpoint = review.main(['checkpoint', session_id, '--confirm'])
            record = tomllib.loads((self.root / checkpoint['file']).read_text(encoding='utf-8'))
            self.assertEqual(record['revision'], 'a' * 40)
            self.assertEqual(record['review'][0]['fingerprint'], original_fp)
            self.assertEqual(record['review'][0]['question_digest'], review.digest(unit[0]['question']))
            self.assertEqual(review.load_reviews(self.root)[0]['review'][0]['freshness'], 'stale')

    def test_checkpoint_recommendation_after_five_answers(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            session_id = self.batch_draft()
            for _ in range(5):
                progress = review.main(['answer', session_id, '--verdict', 'agree'])
            self.assertTrue(progress['checkpoint_recommended'])
            self.assertEqual(progress['unrecorded'], 5)
            review.main(['checkpoint', session_id, '--confirm'])
            progress = review.main(['resume', session_id])
            self.assertFalse(progress['checkpoint_recommended'])
            self.assertEqual(progress['unrecorded'], 0)

    def test_checkpoint_without_answers_is_a_noop(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            session_id = self.batch_draft()
            result = review.main(['checkpoint', session_id, '--confirm'])
            self.assertIsNone(result['file'])
            self.assertEqual(result['files'], [])
            self.assertEqual(result['recorded'], 0)
            self.assertFalse((self.root / 'reviews').exists())
            self.assertFalse(review.main(['resume', session_id])['complete'])

    def test_incomplete_checkpoint_file_is_preserved_and_retry_fails_closed(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            session_id = self.batch_draft()
            review.main(['answer', session_id, '--verdict', 'agree'])
            with patch.object(review, 'save_draft', side_effect=OSError('Interrupted')):
                with self.assertRaises(OSError):
                    review.main(['checkpoint', session_id, '--confirm'])
            path = next((self.root / 'reviews/human').glob('*/*.toml'))
            path.write_text('version = [')
            with self.assertRaises(tomllib.TOMLDecodeError):
                review.main(['checkpoint', session_id, '--confirm'])
            self.assertEqual(path.read_text(encoding='utf-8'), 'version = [')
            draft = json.loads(review.draft_path(self.root, session_id).read_text(encoding='utf-8'))
            self.assertEqual(draft.get('published_count', 0), 0)

    def test_start_requires_explicit_aspects_before_creating_a_draft(self):
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir') as drafts, \
                patch('sys.stderr', new_callable=io.StringIO):
            with self.assertRaises(SystemExit) as exc:
                review.main(['start', '--reviewer', 'alice'])
            self.assertEqual(exc.exception.code, 2)
            drafts.assert_not_called()

    def test_mixed_selection_balances_all_available_aspects(self):
        entries = review.load_catalogue(self.root)
        for mode in ('overview', 'deep', 'scatter', 'gaps'):
            with self.subTest(mode=mode):
                units = review.select_units(entries, mode, 4, topic='TEST', aspects=['mixed'], root=self.root)
                self.assertEqual([u['aspect'] for u in units], list(review.ASPECTS))
                self.assertEqual(len({review.unit_key(u) for u in units}), 4)
        # A scarce aspect never gets silently replaced with an unrelated kind of review.
        self.assertEqual(review.select_units(entries, 'overview', 4, topic='OTHER', aspects=['zip'], root=self.root), [])
        mixed_candidate = review.select_units(entries, 'overview', 4, topic='OTHER', aspects=['mixed'], root=self.root)
        self.assertEqual([u['aspect'] for u in mixed_candidate], ['intent'])

    def test_mixed_start_reports_actual_plan_counts_and_requested_aspects(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder), \
                patch.object(review, 'git', return_value='a' * 40), patch.object(review, 'require_committed_inputs'):
            result = review.main(['start', '--reviewer', 'alice', '--aspect', 'mixed', '--topic', 'TEST', '--count', '4'])
            self.assertEqual(result['requested_aspects'], list(review.ASPECTS))
            self.assertEqual(result['aspect_counts'], dict.fromkeys(review.ASPECTS, 1))
            self.assertEqual(result['completed_aspect_counts'], dict.fromkeys(review.ASPECTS, 0))
            scarce = review.main(['start', '--reviewer', 'alice', '--aspect', 'mixed', '--topic', 'OTHER', '--count', '4'])
            self.assertEqual(scarce['aspect_counts'], dict(intent=1, zip=0, specification=0, correspondence=0))
            before = sorted(folder.iterdir())
            with self.assertRaisesRegex(ValueError, 'No review units'):
                review.main(['start', '--reviewer', 'alice', '--aspect', 'zip', '--topic', 'OTHER'])
            self.assertEqual(before, sorted(folder.iterdir()))

    def test_two_intent_answers_leave_three_other_aspects(self):
        entries = review.load_catalogue(self.root)
        entries['THIRD'] = dict(entries['OTHER'], id='THIRD')
        remaining = review.select_units(entries, 'scatter', 3, aspects=['mixed'], root=self.root,
                                        exclude={('OTHER', 'intent', ''), ('THIRD', 'intent', '')})
        self.assertEqual([u['aspect'] for u in remaining], ['zip', 'specification', 'correspondence'])

    def test_correspondence_checks_spec_inputs_even_for_manual_claims(self):
        del self.entry['correspondence']['writer']['model']
        refs = review.input_paths(self.root, [review.review_units(self.entry)[-1]], {'TEST': self.entry})
        self.assertIn('formal/spec/Main.tla', refs)
        self.assertIn('formal/spec/Helper.tla', refs)

    def test_latest_review_uses_absolute_time(self):
        self.write(self.session(completed='2026-12-23T04:00:00+02:00'))
        self.write(self.session(completed='2026-12-23T03:00:00+00:00', verdict='unsure'), 'later')
        self.assertEqual(review.review_summary(root=self.root)['TEST']['aspects']['intent']['unsure'], 1)

    def test_present_preserves_scenario_and_blocks_changed_next_unit(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder):
            sid = self.batch_draft()
            with self.assertRaisesRegex(ValueError, 'ambiguous'):
                review.main(['answer', sid, '--verdict', 'agree', '--answer', 'A'])
            args = ['present', sid, '--prompt', 'Which path?', '--option', 'Left', '--option', 'Right']
            shown = review.main(args)['question']
            with self.assertRaisesRegex(ValueError, 'already pinned'):
                review.main(args)
            self.assertEqual(review.main(['resume', sid])['question'], shown)
            (self.root / 'zip.md').write_text('Rule F1. Different requirement.')
            progress = review.main(['answer', sid, '--verdict', 'agree', '--answer', 'Left'])
            self.assertIn('blocked', progress)
            self.assertNotIn('content', review.main(['resume', sid]))
            with self.assertRaisesRegex(ValueError, 'changed'):
                review.main(['answer', sid, '--verdict', 'agree'])
            result = review.main(['checkpoint', sid, '--confirm'])
            self.assertEqual(len(result['review']), 1)
            self.assertEqual(result['review'][0]['question_options'], shown['options'])
            self.assertEqual(result['review'][0]['question_prompt'], 'Which path?')

    def test_replan_preserves_answers_checkpoints_and_pinned_revision(self):
        folder = self.root / 'drafts'
        folder.mkdir()
        with patch.object(review, 'ROOT', self.root), patch.object(review, 'draft_dir', return_value=folder), \
                patch.object(review, 'require_pinned_inputs') as pinned:
            session_id = self.batch_draft()
            review.main(['answer', session_id, '--verdict', 'agree'])
            review.main(['checkpoint', session_id, '--confirm'])
            path = review.draft_path(self.root, session_id)
            before = json.loads(path.read_text(encoding='utf-8'))
            raw = path.read_bytes()
            preview = review.main(['replan', session_id, '--aspect', 'mixed', '--topic', 'TEST', '--count', '3'])
            self.assertTrue(preview['confirmation_required'])
            self.assertEqual(preview['remaining_aspect_counts'], dict(intent=0, zip=1, specification=1, correspondence=1))
            self.assertEqual(path.read_bytes(), raw)
            confirmed = review.main(['replan', session_id, '--aspect', 'mixed', '--topic', 'TEST', '--count', '3', '--confirm'])
            after = json.loads(path.read_text(encoding='utf-8'))
            for key in ('review', 'published_count', 'checkpoint_files', 'revision'):
                self.assertEqual(before[key], after[key])
            self.assertEqual(len(after['units']), 4)
            self.assertEqual(len({review.unit_key(u) for u in after['units']}), 4)
            self.assertEqual(confirmed['aspect_counts'], dict.fromkeys(review.ASPECTS, 1))
            self.assertEqual(confirmed['completed_aspect_counts'], dict(intent=1, zip=0, specification=0, correspondence=0))
            pinned.assert_called_with(self.root, after['units'][1:], review.load_catalogue(self.root), 'a' * 40)
            preserved = path.read_bytes()
            pinned.side_effect = ValueError('Selected inputs changed from the pinned revision')
            with self.assertRaisesRegex(ValueError, 'pinned revision'):
                review.main(['replan', session_id, '--aspect', 'specification', '--count', '2', '--confirm'])
            self.assertEqual(path.read_bytes(), preserved)

    def test_replan_rejects_changed_pinned_files_but_allows_unrelated_changes(self):
        def run(*args):
            return subprocess.check_output(['git', *args], cwd=self.root, text=True).strip()
        run('init', '-b', 'dev')
        run('add', '.')
        run('-c', 'user.name=Review Test', '-c', 'user.email=review@example.invalid', 'commit', '-m', 'Initial inputs')
        revision = run('rev-parse', 'HEAD')
        units = review.review_units(self.entry)
        (self.root / 'unrelated.txt').write_text('Outside the declared review scope')
        run('add', 'unrelated.txt')
        run('-c', 'user.name=Review Test', '-c', 'user.email=review@example.invalid', 'commit', '-m', 'Unrelated change')
        review.require_pinned_inputs(self.root, units, review.load_catalogue(self.root), revision)
        path = self.root / 'impl.rs'
        path.write_text(path.read_text(encoding='utf-8') + 'fn changed() {}')
        run('add', 'impl.rs')
        run('-c', 'user.name=Review Test', '-c', 'user.email=review@example.invalid', 'commit', '-m', 'Changed inspected source')
        with self.assertRaisesRegex(ValueError, 'pinned revision'):
            review.require_pinned_inputs(self.root, units, review.load_catalogue(self.root), revision)

    def test_draft_paths_reject_traversal(self):
        with self.assertRaises(ValueError):
            review.draft_path(self.root, '../escape')


if __name__ == '__main__':
    unittest.main()
