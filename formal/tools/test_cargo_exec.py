"""Target selection checks use private, dependency-free Cargo workspaces."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import cargo_exec
import verify


class PlannerTests(unittest.TestCase):
    def test_default_command_is_unchanged(self):
        with patch.dict(os.environ, {}, clear=True), patch.object(verify, "PROFILE", None), \
                patch.object(subprocess, "run") as run:
            self.assertEqual(verify.cargo("test", "--lib"),
                             ["cargo", "test", "--locked", "--lib"])
            run.assert_not_called()

    def test_opt_in_planning_does_not_require_cargo(self):
        with patch.dict(os.environ, {"FORMAL_CANONICAL_TARGETS": "1", "PATH": ""}, clear=True), \
                patch.object(verify, "PROFILE", None), patch.object(subprocess, "run") as run:
            self.assertEqual(verify.cargo("test", "--lib"),
                             [*verify.PYTHON, str(verify.ROOT / "formal/tools/cargo_exec.py"),
                              "test", "--locked", "--lib"])
            run.assert_not_called()


class CommandTests(unittest.TestCase):
    def test_unhandled_commands_and_help_pass_through_without_cargo(self):
        for args in ([], ["metadata"], ["+stable", "test"], ["--config", "x", "test"],
                     ["test", "--help"], ["test", "-Zunstable-options"],
                     ["test", "--lockfile-path=elsewhere"], ["test", "-C", "/elsewhere"]):
            with self.subTest(args=args), patch.object(subprocess, "run") as run:
                self.assertEqual(cargo_exec.canonical_command(args), ["cargo", *args])
                run.assert_not_called()

    def test_invalid_selection_syntax_is_not_repaired(self):
        for args in (["test", "--target-dir"], ["test", "--target-dir="],
                     ["test", "--target-dir", "--bad"],
                     ["test", "--target-dir", "a", "--target-dir=b"],
                     ["test", "--manifest-path=a", "--manifest-path=b"]):
            with self.subTest(args=args), patch.object(subprocess, "run") as run:
                self.assertEqual(cargo_exec.canonical_command(args), ["cargo", *args])
                run.assert_not_called()

    def test_metadata_failure_leaves_original_diagnostics_to_cargo(self):
        for error in (OSError("no cargo"), subprocess.CalledProcessError(101, ["cargo"]),
                      ValueError("bad metadata")):
            with self.subTest(error=error), patch.object(subprocess, "run", side_effect=error):
                self.assertEqual(cargo_exec.canonical_command(["test"]), ["cargo", "test"])

    def test_explicit_target_does_not_need_cargo(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(subprocess, "run") as run:
            command = cargo_exec.canonical_command(["test", "--target-dir=" + directory, "--", "--help"])
            self.assertEqual(command, ["cargo", "test", "--target-dir", str(Path(directory).resolve()), "--", "--help"])
            run.assert_not_called()

    def test_explicit_target_keeps_its_position(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(subprocess, "run") as run:
            command = cargo_exec.canonical_command(["test", "--features", "--target-dir", directory])
            self.assertEqual(command, ["cargo", "test", "--features", "--target-dir", str(Path(directory).resolve())])
            run.assert_not_called()


@unittest.skipUnless(shutil.which("cargo"), "Cargo is unavailable")
class CargoTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="formal-cargo-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.workspace = self.root / "workspace"
        self.other = self.root / "other"
        self.env = dict(os.environ)
        for key in tuple(self.env):
            if key.startswith(("CARGO_", "RUSTC_")) or key in {"RUSTFLAGS", "RUSTDOCFLAGS", "RUSTUP_TOOLCHAIN"}:
                self.env.pop(key)
        self.env["CARGO_HOME"] = str(self.root / "cargo-home")
        self.env["CARGO_BUILD_JOBS"] = "1"
        for name, directory in (("first", self.workspace), ("second", self.other)):
            (directory / "src").mkdir(parents=True)
            (directory / "Cargo.toml").write_text(f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n')
            (directory / "src/main.rs").write_text('fn main() {}\n')
            subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=directory, env=self.env,
                           check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.physical = self.root / "physical"
        self.physical.mkdir()
        self.alias = self.root / "alias"
        try:
            self.alias.symlink_to(self.physical, target_is_directory=True)
        except OSError as error:
            self.skipTest(f"symlinks unavailable: {error}")

    def plan(self, *args, env=None):
        return cargo_exec.canonical_command(["check", "--locked", *args], cwd=self.workspace,
                                            env=self.env | (env or {}))

    def selected(self, command):
        return Path(command[command.index("--target-dir") + 1])

    def invoke(self, args, adapted=False, env=None):
        command = cargo_exec.canonical_command(args, cwd=self.workspace, env=self.env | (env or {})) if adapted else ["cargo", *args]
        return subprocess.run(command, cwd=self.workspace, env=self.env | (env or {}), text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def test_default_targets_stay_separate(self):
        (self.workspace / "target").mkdir()
        (self.other / "target").mkdir()
        self.assertEqual(self.selected(self.plan()), self.workspace / "target")
        other = cargo_exec.canonical_command(["check", "--locked"], cwd=self.other, env=self.env)
        self.assertEqual(self.selected(other), self.other / "target")

    def test_config_and_environment_precedence(self):
        (self.root / "env").mkdir()
        (self.root / "config").mkdir()
        (self.workspace / ".cargo").mkdir()
        (self.workspace / ".cargo/config.toml").write_text('[build]\ntarget-dir="../alias"\n')
        self.assertEqual(self.selected(self.plan()), self.physical)
        env = {"CARGO_TARGET_DIR": str(self.root / "env")}
        self.assertEqual(self.selected(self.plan(env=env)), self.root / "env")
        self.assertEqual(self.selected(self.plan("--config", 'build.target-dir="../config"')), self.root / "config")
        self.assertEqual(self.selected(self.plan("--config", 'build.target-dir="../config"', env=env)), self.root / "env")
        self.assertEqual(self.selected(self.plan("--target-dir", "../alias", env=env)), self.physical)
        self.assertEqual(self.selected(self.plan(env={"CARGO_TARGET_DIR": "../alias"})), self.physical)

    def test_config_file_and_manifest(self):
        (self.other / "target").mkdir()
        config = self.root / "settings.toml"
        config.write_text(f'[build]\ntarget-dir="{self.alias}"\n')
        self.assertEqual(self.selected(self.plan("--config=" + str(config))), self.physical)
        self.assertEqual(self.selected(self.plan("--manifest-path", str(self.other / "Cargo.toml"))), self.other / "target")

    def test_test_arguments_are_opaque(self):
        command = cargo_exec.canonical_command(["test", "--target-dir=" + str(self.alias), "--", "--target-dir", "unchanged"],
                                                cwd=self.workspace, env=self.env)
        self.assertEqual(command[-3:], ["--", "--target-dir", "unchanged"])
        self.assertEqual(self.selected(command), self.physical)

    def test_actual_cargo_rejects_duplicate_targets_and_manifests(self):
        for args in (["check", "--target-dir", str(self.alias), "--target-dir", str(self.physical)],
                     ["check", "--manifest-path=Cargo.toml", "--manifest-path=Cargo.toml"],
                     ["check", "--features", "--target-dir", str(self.alias)]):
            with self.subTest(args=args):
                direct = self.invoke(args)
                adapted = self.invoke(args, adapted=True)
                self.assertNotEqual(direct.returncode, 0)
                self.assertEqual(adapted.returncode, direct.returncode)
                # Canonicalizing a valid path can change only its spelling in a diagnostic.
                self.assertEqual(adapted.stderr.replace(str(self.physical), str(self.alias)), direct.stderr)

    def test_invalid_path_traversal_is_not_repaired(self):
        regular = self.root / "file"
        regular.write_text("not a directory")
        target = str(regular / ".." / "target")
        args = ["check", "--locked", "--offline", "--target-dir", target]
        self.assertEqual(cargo_exec.canonical_command(args, cwd=self.workspace, env=self.env),
                         ["cargo", *args])
        direct = self.invoke(args)
        adapted = self.invoke(args, adapted=True)
        self.assertNotEqual(direct.returncode, 0)
        self.assertEqual(adapted.returncode, direct.returncode)
        self.assertEqual(adapted.stderr, direct.stderr)
        self.assertFalse((self.root / "target").exists())

    def test_missing_parent_traversal_passes_through(self):
        args = ["check", "--target-dir", str(self.root / "missing" / ".." / "target")]
        self.assertEqual(cargo_exec.canonical_command(args, cwd=self.workspace, env=self.env),
                         ["cargo", *args])

    def test_missing_target_passes_through(self):
        self.assertEqual(self.plan(), ["cargo", "check", "--locked"])
        args = ["check", "--target-dir", str(self.root / "new-target")]
        self.assertEqual(cargo_exec.canonical_command(args, cwd=self.workspace, env=self.env),
                         ["cargo", *args])

    def test_existing_symlink_parent_traversal_keeps_physical_target(self):
        parent = self.root / "physical-parent"
        (parent / "child").mkdir(parents=True)
        target = parent / "target"
        target.mkdir()
        alias = self.root / "aliased-child"
        alias.symlink_to(parent / "child", target_is_directory=True)
        args = ["check", "--locked", "--offline", "--target-dir", str(alias / ".." / "target")]
        self.assertEqual(self.selected(cargo_exec.canonical_command(args, cwd=self.workspace, env=self.env)), target)
        direct = self.invoke(args)
        self.assertEqual(direct.returncode, 0, direct.stderr)
        adapted = self.invoke([*args, "--verbose"], adapted=True)
        self.assertEqual(adapted.returncode, 0, adapted.stderr)
        self.assertIn("Fresh first", adapted.stderr)
        self.assertTrue((target / "debug").is_dir())
        self.assertFalse((self.root / "target").exists())

    def test_actual_cargo_builds_and_reuses_the_same_physical_target(self):
        args = ["check", "--locked", "--offline", "--target-dir=" + str(self.alias)]
        direct = self.invoke(args)
        self.assertEqual(direct.returncode, 0, direct.stderr)
        adapted = self.invoke([*args, "--verbose"], adapted=True)
        self.assertEqual(adapted.returncode, 0, adapted.stderr)
        self.assertIn("Fresh first", adapted.stderr)
        self.assertTrue((self.physical / "debug").is_dir())
        self.assertFalse((self.workspace / "target").exists())

    def test_script_executes_the_real_cargo(self):
        command = [sys.executable, "-B", str(Path(cargo_exec.__file__).resolve()), "check", "--locked", "--offline", "--target-dir", str(self.alias)]
        result = subprocess.run(command, cwd=self.workspace, env=self.env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.physical / "debug").is_dir())


if __name__ == "__main__":
    unittest.main()
