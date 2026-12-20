"""Exercise extraction drift checks in temporary, untracked copies of the pilot."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest


ROOT = Path(__file__).resolve().parent


class ExtractionChecks(unittest.TestCase):
    def setUp(self):
        project = tempfile.TemporaryDirectory()
        self.addCleanup(project.cleanup)
        self.root = Path(project.name)
        for name in ('Cargo.toml', 'Cargo.lock', 'check.sh', 'extract.sh', 'extract.py', 'extraction.toml'):
            shutil.copy2(ROOT / name, self.root)
        for name in ('src', 'examples', 'tests', 'proofs'):
            shutil.copytree(ROOT / name, self.root / name, ignore=shutil.ignore_patterns('.lake'))
        self.env = dict(os.environ)
        self.env.setdefault('ROSTER_TOOL_HOME', str(ROOT / '.toolchain'))

    def check(self, *args, error=None, **env):
        proc = subprocess.run(['./extract.sh', *args], cwd=self.root, env=self.env | env,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if error is None:
            self.assertEqual(proc.returncode, 0, proc.stdout)
        else:
            self.assertNotEqual(proc.returncode, 0, proc.stdout)
            self.assertIn(error, proc.stdout)

    def test_reproducible_evidence(self):
        self.check('--check', '--evidence', 'first.json')
        self.check('--check', '--evidence', 'second.json')
        first = (self.root / 'first.json').read_text()
        self.assertEqual(first, (self.root / 'second.json').read_text())
        self.assertNotIn(str(self.root), first)
        self.assertEqual(json.loads(first)['profile'], tomllib.loads((ROOT / 'extraction.toml').read_text()))

    def test_cargo_overrides(self):
        for flags in ('--cfg=feature="probe"', '-Ctarget-feature=+avx2'):
            with self.subTest(flags=flags):
                self.check('--check', CARGO_ENCODED_RUSTFLAGS=flags, error='Cargo release cfg')
        self.check('--check', CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS='false', error='Cargo release cfg')
        self.check('--check', CARGO_PROFILE_RELEASE_OPT_LEVEL='1', error='Unexpected Cargo release profile')

    def test_manifest_changes(self):
        manifest = self.root / 'Cargo.toml'
        base = manifest.read_text()
        for section in ('[features]\nalt = []', '[dependencies]\nlocal = { path = "other" }'):
            with self.subTest(section=section):
                manifest.write_text(base + '\n' + section + '\n')
                self.check('--check', error='Review changed crate')

    def test_unlisted_rust_inputs(self):
        source = self.root / 'src/lib.rs'
        base = source.read_text()
        (self.root / 'fixture').write_bytes(b'x')
        for item in ('pub const BYTE: u8 = include_bytes!("../fixture")[0];',
                     'pub const VAR: Option<&str> = option_env!("ROSTER_EXTRA_INPUT");'):
            with self.subTest(item=item):
                source.write_text(base + '\n' + item + '\n')
                self.check('--check', error='Unexpected Rust source')

    def test_profile_changes(self):
        path = self.root / 'extraction.toml'
        base = path.read_text()
        pins = tomllib.loads(base)['pins']
        path.write_text(base.replace('pointer_width = 64', 'pointer_width = 32'))
        self.check('--check', error='Unexpected target pointer_width')
        path.write_text(base.replace(pins['charon'], '0' * 40))
        self.check('--check', error='Wrong Charon revision')
        path.write_text(base.replace(pins['aeneas'], pins['aeneas'][:7] + '0' * 33))
        self.check('--backend', error='Lean backend and Aeneas extraction revisions differ')

    def test_stale_translation(self):
        with (self.root / 'proofs/RustRoster.lean').open('a') as f:
            f.write('-- stale output\n')
        self.check('--check', error='stale output')


if __name__ == '__main__':
    unittest.main()
