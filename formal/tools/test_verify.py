"""Exercise the registry checks without building a node or starting TLC."""

from pathlib import Path
from tempfile import TemporaryDirectory
import json
import os
import re
import subprocess
import sys
import unittest
from unittest.mock import patch

import verify


class RustToolContextTests(unittest.TestCase):
    def test_versions_are_resolved_in_each_working_directory(self):
        root = Path("/test-project")
        versions = {root: "root", root / "zebra-crosslink": "zebra", root / "tenderlink": "engine"}

        def output(command, *, cwd, text, timeout, stderr):
            self.assertEqual(command[1:], ("--version",))
            self.assertTrue(text)
            self.assertEqual(timeout, 10)
            self.assertEqual(stderr, subprocess.STDOUT)
            return f"{command[0]} {versions[cwd]}\n"

        with patch.multiple(verify, ROOT=root, ZEBRA=root / "zebra-crosslink"), \
                patch.dict(os.environ, {"RUSTUP_TOOLCHAIN": "chosen-toolchain"}), \
                patch.object(verify.subprocess, "check_output", side_effect=output):
            report = verify.rust_tool_contexts()
        self.assertEqual(report["requested_toolchain"], "chosen-toolchain")
        self.assertEqual(report["contexts"], [
            dict(cwd=directory, cargo=dict(version=f"cargo {name}"),
                 rustc=dict(version=f"rustc {name}"))
            for directory, name in ((".", "root"), ("zebra-crosslink", "zebra"), ("tenderlink", "engine"))
        ])

    def test_unavailable_unused_context_does_not_hide_other_versions(self):
        root = Path("/test-project")
        for failure in (FileNotFoundError("unavailable"),
                        subprocess.CalledProcessError(1, ["cargo", "--version"]),
                        subprocess.TimeoutExpired(["cargo", "--version"], 10)):
            with self.subTest(failure=type(failure).__name__):
                def output(tool, *_args, cwd, timeout):
                    if cwd == root / "zebra-crosslink":
                        raise failure
                    return f"{tool} available"

                with patch.multiple(verify, ROOT=root, ZEBRA=root / "zebra-crosslink"), \
                        patch.dict(os.environ, {}, clear=True), \
                        patch.object(verify, "version", side_effect=output):
                    report = verify.rust_tool_contexts()
                self.assertIsNone(report["requested_toolchain"])
                for context in report["contexts"]:
                    for tool in ("cargo", "rustc"):
                        if context["cwd"] == "zebra-crosslink":
                            self.assertEqual(set(context[tool]), {"unavailable"})
                            self.assertTrue(context[tool]["unavailable"])
                        else:
                            self.assertEqual(context[tool], dict(version=f"{tool} available"))


class FingerprintInputsTests(unittest.TestCase):
    def test_rpc_source_and_both_workspace_toolchain_pins_change_digest(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            inputs = {
                "zebra-crosslink/zebra-rpc/src/methods.rs": "fn rpc_method() {}\n",
                "zebra-crosslink/rust-toolchain.toml": '[toolchain]\nchannel = "1.94.0"\n',
                "tenderlink/rust-toolchain.toml": '[toolchain]\nchannel = "1.94.0"\n',
            }
            for name, content in inputs.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            subprocess.run(["git", "add", "--", "."], cwd=root, check=True)
            with patch.multiple(verify, ROOT=root, ZEBRA=root / "zebra-crosslink"):
                baseline = verify.fingerprint()
                for name, content in inputs.items():
                    with self.subTest(input=name):
                        path = root / name
                        changed = (content.replace("rpc_method", "rpc_method_updated")
                                   if name.endswith(".rs") else content.replace('"1.94.0"', '"1.95.0"'))
                        self.assertNotEqual(changed, content)
                        path.write_text(changed)
                        self.assertNotEqual(verify.fingerprint(), baseline)
                        path.write_text(content)
                        self.assertEqual(verify.fingerprint(), baseline)


class RustTestSuccessTests(unittest.TestCase):
    def log(self, names=None):
        names = list(verify.SEED_LOOPBACK_TESTS if names is None else names)
        return (f"running {len(names)} tests\n"
                + "".join(f"test {name} ... ok\n" for name in names)
                + f"test result: ok. {len(names)} passed; 0 failed; 0 ignored; 0 measured; "
                  "0 filtered out; finished in 60.08s\n")

    def passed(self, log):
        return verify.rust_tests_passed(log, verify.SEED_LOOPBACK_TESTS)

    def test_required_scenarios_and_additional_successes(self):
        log = self.log()
        self.assertTrue(self.passed(log))
        self.assertTrue(self.passed(log.replace("test result:",
            "test four_protected_places_rotate_fifth_silent_seed_on_wire "
            "has been running for over 60 seconds\ntest result:")))
        self.assertTrue(self.passed(log.replace("\n", "\r\n")))
        self.assertTrue(self.passed(self.log([*verify.SEED_LOOPBACK_TESTS, "future_scenario"])))

    def test_required_names_are_selected_ignored_rust_tests(self):
        source = (verify.ROOT / "zebra-crosslink/peer-networking/tests/seed_reconnect.rs").read_text()
        selected = set(re.findall(r"#\[test\]\s*#\[ignore[^\n]*\]\s*fn (\w+)\(", source))
        manual = {"wan_blackhole_seed_retries_with_live_default_class_floors"}
        self.assertEqual(len(verify.SEED_LOOPBACK_TESTS), len(set(verify.SEED_LOOPBACK_TESTS)))
        self.assertTrue(manual <= selected)
        self.assertEqual(set(verify.SEED_LOOPBACK_TESTS), selected - manual)
        self.assertTrue(manual.isdisjoint(verify.SEED_LOOPBACK_TESTS))

    def test_zero_filtered_ignored_and_failed_are_rejected(self):
        log = self.log()
        for bad in (self.log([]), log.replace("0 filtered out", "1 filtered out"),
                    log.replace("0 ignored", "1 ignored"), log.replace("0 measured", "1 measured"),
                    log.replace("0 failed", "1 failed"), log.replace("test result: ok.", "test result: FAILED."),
                    self.log([*verify.SEED_LOOPBACK_TESTS, "extra_failure"]).replace(
                        "test extra_failure ... ok", "test extra_failure ... FAILED")):
            with self.subTest(log=bad):
                self.assertFalse(self.passed(bad))

    def test_missing_required_or_success_records_are_rejected(self):
        names = list(verify.SEED_LOOPBACK_TESTS)
        log = self.log()
        for bad in (self.log(names[:-1]), self.log([*names[:-1], "unrelated"]),
                    log.replace(f"test {names[0]} ... ok\n", ""),
                    log.replace(f"test {names[0]} ... ok", f"test {names[0]} ... ignored"),
                    "\n".join(log.splitlines()[1:]) + "\n",
                    "\n".join(log.splitlines()[:-1]) + "\n", log + log.splitlines()[-1] + "\n",
                    log.splitlines()[0] + "\n" + log):
            with self.subTest(log=bad):
                self.assertFalse(self.passed(bad))

    def test_counts_duplicates_and_empty_requirements_are_rejected(self):
        log = self.log()
        for bad in (log.replace(f"{len(verify.SEED_LOOPBACK_TESTS)} passed", "100 passed"),
                    log.replace(f"running {len(verify.SEED_LOOPBACK_TESTS)} tests", "running 1 test"),
                    self.log([*verify.SEED_LOOPBACK_TESTS, verify.SEED_LOOPBACK_TESTS[0]])):
            with self.subTest(log=bad):
                self.assertFalse(self.passed(bad))
        self.assertFalse(verify.rust_tests_passed(log, ()))

    def test_selection_allows_filtered_and_ignored_tests_with_actual_successes(self):
        log = ("running 3 tests\n"
               "test module::first ... ok\n"
               "test module::second - should panic ... ok\n"
               "test module::slow ... ignored, deliberately slow\n"
               "test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; "
               "211 filtered out; finished in 0.01s\n")
        self.assertTrue(verify.rust_tests_passed(log, allow_selection=True))
        self.assertTrue(verify.rust_tests_passed(log, ["module::first"], allow_selection=True))
        self.assertFalse(verify.rust_tests_passed(log, ["module::slow"], allow_selection=True))
        self.assertFalse(verify.rust_tests_passed(log, ["module::first"]))
        for bad in (log.replace("2 passed", "1 passed"), log.replace("1 ignored", "0 ignored"),
                    log.replace("0 failed", "1 failed"), log.replace("0 measured", "1 measured"),
                    log.replace("module::slow", "module::first"), log.replace(" ... ok", " ... FAILED")):
            with self.subTest(log=bad):
                self.assertFalse(verify.rust_tests_passed(bad, allow_selection=True))

    def test_selection_rejects_all_filtered_or_ignored(self):
        for log in ("running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; "
                    "0 measured; 141 filtered out; finished in 0.00s\n",
                    "running 1 test\ntest module::slow ... ignored\n"
                    "test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; "
                    "211 filtered out; finished in 0.00s\n"):
            with self.subTest(log=log):
                self.assertFalse(verify.rust_tests_passed(log, allow_selection=True))

    def test_seed_library_gates_require_nonempty_successful_selections(self):
        steps = {}
        def record(_group, name, _command, *_args, **kwargs):
            steps[name] = kwargs.get("require")
            return True
        verify.run_seed(verify.registry()["NET-S001"], record, Path("unused-plan"), {}, "fast", planning=True)
        for name in ("Peer selection and trace contracts", "Transport and Tenderlink runtime"):
            with self.subTest(name=name):
                self.assertTrue(steps[name](self.log(["module::actual"]).replace("0 filtered out", "211 filtered out")))
                self.assertFalse(steps[name](self.log([])))

    def test_predicate_requirement_and_exit_status_gate_followup(self):
        for text, returncode, passed in ((self.log(), 0, True), (self.log([]), 0, False),
                                         (self.log(), 1, False)):
            with self.subTest(returncode=returncode, passed=passed), TemporaryDirectory() as directory:
                root = Path(directory)
                reports = root / "reports"
                reports.mkdir()
                (root / "zebra").mkdir()

                def schedule(_prop, _tier, run, *_args, planning=False):
                    command = [sys.executable, "-c",
                               "import sys; print(sys.argv[1], end=''); sys.exit(int(sys.argv[2]))",
                               text, str(returncode)]
                    if run("Medium", "Rust scenarios", command, cwd=root,
                           require=lambda log: self.passed(log)):
                        run("Medium", "Replay", [sys.executable, "-c", "print('replayed')"], cwd=root,
                            require="replayed")

                with patch.multiple(verify, ROOT=root, ZEBRA=root / "zebra", REPORTS=reports), \
                        patch.object(verify, "registry", return_value={"Test": {"id": "Test"}}), \
                        patch.object(verify, "fingerprint", return_value="same-inputs"), \
                        patch.object(verify, "version", return_value=""), \
                        patch.object(verify, "needs_cargo", return_value=True), \
                        patch.object(verify, "rust_tool_contexts", return_value={"contexts": ["test"]}), \
                        patch.object(verify, "needs_lean", return_value=False), \
                        patch.object(verify, "run_checks", side_effect=schedule):
                    self.assertEqual(verify.execute("medium", "Test"), passed)
                result = json.loads((reports / "Test.json").read_text())
                self.assertEqual(result["rust_tools"], {"contexts": ["test"]})
                self.assertNotIn("cargo", result)
                self.assertEqual([row["name"] for row in result["checks"]],
                                 ["Rust scenarios", "Replay"] if passed else ["Rust scenarios"])

    def test_seed_loopback_success_schedules_tlc_without_a_fixed_count(self):
        for text, replayed in ((self.log(), True),
                               (self.log().replace("0 filtered out", "1 filtered out"), True),
                               (self.log([*verify.SEED_LOOPBACK_TESTS, "future_scenario"]), True),
                               (self.log([*verify.SEED_LOOPBACK_TESTS[:-1],
                                          "wan_blackhole_seed_retries_with_live_default_class_floors"]), False),
                               (self.log([]), False), (self.log(verify.SEED_LOOPBACK_TESTS[:-1]), False)):
            calls = []

            def run(_group, label, _command, **kwargs):
                calls.append(label)
                if label == "Loopback packets and production observers":
                    self.assertTrue(callable(kwargs["require"]))
                    return kwargs["require"](text)
                return True

            with self.subTest(replayed=replayed):
                verify.run_seed(dict(directory="zebra-crosslink/peer-networking/formal/seed_networking"),
                                run, Path("formal-plan"), {}, "medium", planning=True)
                self.assertEqual("TLC replay of loopback packets" in calls, replayed)

    def test_seed_loopback_command_selects_exactly_the_registered_cases(self):
        for tier in ("medium", "all"):
            commands = []
            def record(_group, label, command, *_args, **_kwargs):
                if label == "Loopback packets and production observers":
                    commands.append(command)
                return True
            with self.subTest(tier=tier):
                verify.run_seed(dict(directory="zebra-crosslink/peer-networking/formal/seed_networking"),
                                record, Path("formal-plan"), {}, tier, planning=True)
                self.assertEqual(len(commands), 1)
                command, = commands
                self.assertEqual(command[command.index("--test"):command.index("--")],
                                 ["--test", "seed_reconnect"])
                self.assertEqual(command[command.index("--") + 1:],
                                 ["--ignored", "--exact", *verify.SEED_LOOPBACK_TESTS])
                self.assertNotIn("wan_blackhole_seed_retries_with_live_default_class_floors", command)


class PythonTestSuccessTests(unittest.TestCase):
    def test_success_and_partial_skips(self):
        for log in ("Ran 1 test in 0.001s\n\nOK\n",
                    "Ran 3 tests in 0.001s\n\nOK (skipped=1)\n",
                    "Ran 1 test in 0.001s\n\nOK (expected failures=1)\n",
                    "Ran 3 tests in 0.001s\n\nOK (skipped=1, expected failures=1)\n"):
            with self.subTest(log=log):
                self.assertTrue(verify.python_tests_passed(log))
                self.assertTrue(verify.python_tests_passed(log.replace("\n", "\r\n")))

    def test_zero_all_skipped_failed_and_incomplete_summaries(self):
        for log in ("Ran 0 tests in 0.000s\n\nOK\n",
                    "Ran 3 tests in 0.001s\n\nOK (skipped=3)\n",
                    "Ran 3 tests in 0.001s\n\nOK (skipped=4)\n",
                    "Ran 1 test in 0.001s\n\nFAILED (failures=1)\n",
                    "Ran 1 test in 0.001s\n\nFAILED (failures=1)\nOK\n",
                    "Ran 1 test in 0.001s\nOK (expected failures=2)\n",
                    "Ran 3 tests in 0.001s\nOK (skipped=2, expected failures=2)\n",
                    "Ran 3 tests in 0.001s\nOK (skipped=1, skipped=1)\n",
                    "Ran 3 tests in 0.001s\nOK (unknown=1)\n",
                    "Ran 1 test in 0.001s\n", "OK\n",
                    "Ran 1 test in 0.001s\nRan 1 test in 0.001s\nOK\n",
                    "Ran 1 test in 0.001s\nOK\nOK\n"):
            with self.subTest(log=log):
                self.assertFalse(verify.python_tests_passed(log))


class TLCVersionTests(unittest.TestCase):
    def test_ordinary_banner(self):
        banner = "TLC2 Version 2.19 of 08 August 2024 (rev: 5a47802)"
        self.assertEqual(verify.tlc_version(banner + "\nParsing file Example.tla\n"), banner)

    def test_jvm_options_before_banner(self):
        banner = "TLC2 Version 2.19 of 08 August 2024 (rev: 5a47802)"
        log = ('Picked up JAVA_TOOL_OPTIONS: -Djava.io.tmpdir="/private"\n'
               'Picked up _JAVA_OPTIONS: -Xmx128m\n' + banner + "\n")
        self.assertEqual(verify.tlc_version(log), banner)

    def test_missing_banner_is_unknown(self):
        for log in ("", "Picked up JAVA_TOOL_OPTIONS: -Xmx128m\n",
                    "Error mentioning TLC2 Version is not a banner\n"):
            with self.subTest(log=log):
                self.assertEqual(verify.tlc_version(log), "unknown")


class JavaIsolationTests(unittest.TestCase):
    def test_preserves_options_and_overrides_every_temporary_directory_source(self):
        original = {"JAVA_TOOL_OPTIONS": "-Xmx256m -Djava.io.tmpdir=/shared",
                    "_JAVA_OPTIONS": "-Xss2m -Djava.io.tmpdir=/shared",
                    "JDK_JAVA_OPTIONS": "-Djava.io.tmpdir=/shared",
                    "TMPDIR": "/original-database-fixtures", "OTHER": "value"}
        with TemporaryDirectory(prefix="java directory ") as directory:
            env = verify.java_env(directory, original)
            for key in ("JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS"):
                self.assertEqual(env[key], original[key] + f' -Djava.io.tmpdir="{directory}"')
            self.assertEqual(env["TMPDIR"], original["TMPDIR"])
            self.assertEqual(env["OTHER"], "value")
            self.assertEqual(original["JAVA_TOOL_OPTIONS"], "-Xmx256m -Djava.io.tmpdir=/shared")

    def test_does_not_introduce_other_jvm_option_sources(self):
        env = verify.java_env(Path.cwd(), {})
        self.assertEqual(set(env), {"JAVA_TOOL_OPTIONS"})

    def test_quotes_a_directory_containing_double_quotes(self):
        directory = Path.cwd() / 'has"quote'
        self.assertEqual(verify.java_env(directory, {})["JAVA_TOOL_OPTIONS"],
                         f"-Djava.io.tmpdir='{directory}'")
        with self.assertRaisesRegex(ValueError, "both quote characters"):
            verify.java_env(Path.cwd() / 'has"both\'quotes', {})

    def test_registered_checks_receive_distinct_live_java_directories(self):
        code = ("import json,os,pathlib,shlex; "
                "p=[v.split('=',1)[1] for v in shlex.split(os.environ['JAVA_TOOL_OPTIONS']) "
                "if v.startswith('-Djava.io.tmpdir=')][-1]; "
                "print(json.dumps({'directory':p,'exists':pathlib.Path(p).is_dir()}))")
        with TemporaryDirectory() as directory:
            root = Path(directory)
            reports = root / "reports"
            reports.mkdir()
            (root / "zebra").mkdir()

            def schedule(_prop, _tier, run, *_args, planning=False):
                for name in ("first", "second"):
                    run("Fast", name, [sys.executable, "-c", code], cwd=root)

            with patch.multiple(verify, ROOT=root, ZEBRA=root / "zebra", REPORTS=reports), \
                    patch.object(verify, "registry", return_value={"Test": {"id": "Test"}}), \
                    patch.object(verify, "fingerprint", return_value="same-inputs"), \
                    patch.object(verify, "version", return_value=""), \
                    patch.object(verify, "needs_cargo", return_value=False), \
                    patch.object(verify, "needs_lean", return_value=False), \
                    patch.object(verify, "run_checks", side_effect=schedule):
                self.assertTrue(verify.execute("fast", "Test"))
            report = json.loads((reports / "Test.json").read_text())
            output = root / report["output"]
            observations = [json.loads((output / row["log"]).read_text()) for row in report["checks"]]
            paths = [Path(row["directory"]) for row in observations]
            self.assertNotEqual(paths[0], paths[1])
            self.assertTrue(all(row["exists"] for row in observations))
            self.assertTrue(all(not path.exists() for path in paths))


class CorrespondenceTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.spec = root / "Claims.tla"
        self.spec.write_text("First == TRUE\nSecond == FALSE\n")
        (root / "Replay.tla").write_text("EXTENDS Claims\n")
        (root / "input.rs").write_text("fn capture() {}\n")
        self.config = root / "Replay.cfg"
        self.config.write_text("INVARIANTS\n First\n Second\n")
        self.claims = [
            dict(id="P-C01", kind="coverage", invariant="First", claim="First claim"),
            dict(id="P-C02", kind="behaviour", invariant="Second", claim="Second claim"),
            dict(id="P-C03", kind="manual", claim="Inspect the input", inspect=["Input#capture"]),
        ]
        group = dict(model="Replay.tla", spec="Claims.tla", configs=["Replay.cfg"],
                     claims=self.claims)
        self.entry = dict(id="P", directory=root, artifacts={"Input": root / "input.rs"},
                          correspondence={"replay": group})

    def test_integrated_claims(self):
        verify.review_correspondence(self.entry)
        self.config.write_text("INVARIANTS First Second\n")
        verify.review_correspondence(self.entry)

    def test_config_drift(self):
        for body, error in [
            ("INVARIANT First\n\\* INVARIANT Second", "disabled .*Second"),
            ("INVARIANTS First Second Third", "unlisted .*Third"),
        ]:
            with self.subTest(body=body):
                self.config.write_text(body)
                with self.assertRaisesRegex(ValueError, error):
                    verify.review_correspondence(self.entry)

    def test_temporal_properties_are_distinct_from_invariants(self):
        self.config.write_text("INVARIANT First\nPROPERTIES\n Second\n")
        with self.assertRaisesRegex(ValueError, "disabled .*Second.*unlisted .*Second"):
            verify.review_correspondence(self.entry)
        second = self.claims[1]
        second["temporal"] = second.pop("invariant")
        verify.review_correspondence(self.entry)
        self.config.write_text("INVARIANT First\n\\* PROPERTY Second\n")
        with self.assertRaisesRegex(ValueError, "disabled .*Second"):
            verify.review_correspondence(self.entry)

    def test_missing_statement(self):
        self.spec.write_text("First == TRUE\n(*\nSecond == FALSE\n*)\n")
        with self.assertRaisesRegex(ValueError, "missing statements.*Second"):
            verify.review_correspondence(self.entry)

    def test_new_config(self):
        self.config.with_name("Extra.cfg").write_text("INVARIANT First\n")
        with self.assertRaisesRegex(ValueError, "unlisted.*Extra.cfg"):
            verify.review_correspondence(self.entry)

    def test_duplicate_id(self):
        self.claims[-1]["id"] = "P-C01"
        with self.assertRaisesRegex(ValueError, "duplicate claim ID"):
            verify.review_correspondence(self.entry)

    def test_missing_function(self):
        self.claims[-1]["inspect"] = ["Input#missing"]
        with self.assertRaisesRegex(ValueError, "missing function"):
            verify.review_correspondence(self.entry)

    def test_ambiguous_function_link(self):
        self.entry["artifacts"]["Input"].write_text("fn capture() {}\nfn capture() {}\n")
        with self.assertRaisesRegex(ValueError, "ambiguous definition"):
            verify.review_correspondence(self.entry)

    def test_manual_claim_needs_evidence(self):
        self.claims[-1]["inspect"] = []
        with self.assertRaisesRegex(ValueError, "manual review"):
            verify.review_correspondence(self.entry)


class FinalityTests(unittest.TestCase):
    def setUp(self):
        db = verify.tomllib.loads((verify.ROOT / "formal/properties.toml").read_text())
        self.assumptions = db["assumption"]
        self.entries = {p["rule"]["id"]: p for p in db["property"] if "rule" in p}

    def test_review_order(self):
        properties = verify.registry()
        ordered = [p["rule"]["id"] for p in verify.rule_order(properties)]
        self.assertEqual(set(ordered), {"F1", "F2", "L1", "L2", "L3", "B1", "B2", "B3", "B4",
                                       "R1", "L4", "C1", "C2", "C3", "C4", "S1", "S2",
                                       "Votes", *(f"TL{i}" for i in range(13))})
        self.assertEqual(properties["TL-L001"]["depends_on"], ["TL11", "TL10"])
        for rule, entry in self.entries.items():
            for dep in entry["rule"]["depends_on"]:
                self.assertLess(ordered.index(dep), ordered.index(rule))
        f2 = properties["FC-S002"]
        self.assertIn(self.assumptions["IncumbentOnTie"], f2["assumptions"])
        self.assertEqual(set(f2["human_review"]["lines"]), {"Contains", "BestChain"})

    def test_generated_reports_are_ignored(self):
        reports = {f"formal/reports/{key}.json" for key in verify.registry()}
        ignored = verify.version("git", "check-ignore", "--", *sorted(reports))
        self.assertEqual(reports, set(ignored.splitlines()))

    def test_storage_suites(self):
        props = verify.registry()
        for key, names in [
            ("P-026", {"AuthorizedCalls", "ConsistentSignatures", "RecoveredImage",
                       "DurablePublications", "RetiredVotes"}),
            ("P-066", {"RestoredCheckpoint"}),
            ("P-067", {"ValidatedImages"}),
            ("P-068", {"TerminalErrors"}),
            ("P-072", {"AllocationResults", "LiveAllocations", "RetainedReferences"}),
            ("SYNC-S001", {"ObservedRecovery"}),
        ]:
            writer = props[key]["correspondence"]["writer"]
            self.assertEqual(
                {c["invariant"] for c in writer["claims"] if c["kind"] != "manual"},
                names,
            )
            expected_tiers = (["fast", "medium", "medium", "extensive", "extensive", "extensive", "extensive", "extensive"]
                              if key == "SYNC-S001" else ["fast", "medium", "extensive"])
            self.assertEqual([t for t, _, _ in verify.TENDERLINK[key]], expected_tiers)
            for tier in ("fast", "medium", "extensive", "all"):
                self.assertEqual(verify.needs_cargo(tier, key), tier != "fast")
                self.assertEqual(verify.needs_lean(tier, key), key == "SYNC-S001" and tier in ("all", "extensive"))

    def test_proof_tools_by_tier(self):
        for tier in ("fast", "medium", "extensive", "all"):
            self.assertEqual(verify.needs_lean(tier, "TL-A001"), tier in ("extensive", "all"))
            self.assertEqual(verify.needs_cargo(tier, "TL-A001"), tier != "fast")
            self.assertFalse(verify.needs_lean(tier, "TL-S004"))
        self.assertEqual(len(verify.references("theorem x : P := by\n  decide\n", "x")), 1)

    def test_bft_dependencies(self):
        derived = self.entries["B2"]["rule"]
        self.assertEqual(derived["kind"], "derived_invariant")
        self.assertEqual(set(derived["depends_on"]), {"B1", "L3", "L1", "B4", "C4"})
        self.assertIn("LinearDecisions", derived["assumes"])
        self.assertEqual(set(self.entries["L4"]["rule"]["depends_on"]), {"C1", "C4", "L1"})
        self.assertEqual(self.entries["C2"]["rule"]["depends_on"], ["L1"])
        self.assertEqual(set(self.entries["C3"]["rule"]["depends_on"]), {"L1", "L3"})
        for name in ("C1", "C2", "C3", "C4"):
            self.assertNotIn("LinearDecisions", self.entries[name]["rule"]["assumes"])
        for name in ("B3", "L1"):
            self.assertIn("B4", self.entries[name]["rule"]["depends_on"])
        for name in ("B3", "B4", "L1"):
            review = self.entries[name]["human_review"]
            self.assertIn("CanFollowBFT", review["definitions"])
            self.assertEqual(review["spec"], self.entries["B1"]["human_review"]["spec"])

    def test_missing_and_circular_dependencies(self):
        deps = self.entries["F2"]["rule"]["depends_on"]
        deps.append("Missing")
        with self.assertRaisesRegex(ValueError, "unknown rule dependencies"):
            verify.rule_order(self.entries)
        deps[0] = "F1"
        with self.assertRaisesRegex(ValueError, "cycle"):
            verify.rule_order(self.entries)

    def test_unknown_premise(self):
        self.assumptions.pop("DurableSync")
        with self.assertRaisesRegex(ValueError, "unknown assumption: DurableSync"):
            verify.review_rule(self.entries["L2"], self.assumptions)

    def test_hidden_shared_definition(self):
        for name, operator in (("L1", "Contains"), ("TL4", "Certificate")):
            with self.subTest(rule=name):
                entry = self.entries[name]
                entry["human_review"]["definitions"].remove(operator)
                with self.assertRaisesRegex(ValueError, f"expected review definitions.*{operator}"):
                    verify.review_rule(entry, self.assumptions)

    def test_adapters_must_call_both_storage_predicates(self):
        for group, name in [("model", "L2"), ("writer", "ObservedL2")]:
            with self.subTest(group=group), TemporaryDirectory() as tmp:
                adapter = Path(tmp) / "Adapter.tla"
                adapter.write_text(
                    f"EXTENDS Finality\n{name} == StoredBeforeReport(a,b)\n"
                    "\\* KeptAcrossRestart(a,b)\nOther == KeptAcrossRestart(a,b)\n"
                )
                entry = self.entries["L2"]
                real = verify.property_file

                def resolve(prop, file):
                    if file == prop["correspondence"][group]["model"]:
                        return adapter
                    return real(prop, file)

                with patch.object(verify, "property_file", resolve):
                    with self.assertRaisesRegex(ValueError, f"{name} must call KeptAcrossRestart"):
                        verify.review_rule(entry, self.assumptions)


class HistorySchedulingTests(unittest.TestCase):
    def schedule(self, tier):
        calls = []
        def record(group, label, command, **kwargs):
            calls.append((group, label, command))
            return False
        verify.run_checks(dict(id="FC-S021", directory="formal/consensus/citations"),
                          tier, record, Path("formal-plan"), [], {}, planning=True)
        return calls

    def test_each_declared_scene_gets_its_own_check(self):
        import ast
        tree = ast.parse((verify.ROOT / "formal/consensus/citations/history_verify.py").read_text())
        scenes = next(ast.literal_eval(n.value) for n in tree.body if isinstance(n, ast.Assign)
                      and any(isinstance(t, ast.Name) and t.id == "SCENES" for t in n.targets))
        calls = self.schedule("medium")
        self.assertEqual(len(calls), len(scenes))
        self.assertEqual([c[2][c[2].index("--scene") + 1] for c in calls], list(scenes))
        self.assertTrue(all(c[0] == "Medium" and "--node-only" in c[2] for c in calls))

    def test_all_tiers_cover_model_three_scenes_and_controls(self):
        calls = self.schedule("all")
        self.assertEqual([c[0] for c in calls], ["Fast", "Medium", "Medium", "Medium", "Extensive"])
        self.assertEqual(len(self.schedule("fast")), 1)
        self.assertEqual(len(self.schedule("extensive")), 1)


class CitationSchedulingTests(unittest.TestCase):
    def schedule(self, tier):
        calls = []
        def record(group, label, command, **kwargs):
            calls.append((group, label, command))
            return False
        verify.run_checks(dict(id="FC-S020", directory="formal/consensus/citations"),
                          tier, record, Path("formal-plan"), [], {}, planning=True)
        return calls

    def test_all_declared_citation_scenes_get_independent_checks(self):
        import ast
        tree = ast.parse((verify.ROOT / "formal/consensus/citations/check.py").read_text())
        scenes = next(ast.literal_eval(n.value) for n in tree.body if isinstance(n, ast.Assign)
                      and any(isinstance(t, ast.Name) and t.id == "SCENES" for t in n.targets))
        calls = self.schedule("medium")
        self.assertEqual(len(calls), 4)
        self.assertEqual([c[2][c[2].index("--scene") + 1] for c in calls], list(scenes))
        self.assertTrue(all(c[0] == "Medium" and "--node-only" in c[2] for c in calls))

    def test_other_tiers_and_default_scenario_coverage_are_retained(self):
        self.assertEqual([c[0] for c in self.schedule("all")],
                         ["Fast", "Medium", "Medium", "Medium", "Medium", "Extensive"])
        self.assertEqual(len(self.schedule("fast")), 1)
        self.assertEqual(len(self.schedule("extensive")), 1)
