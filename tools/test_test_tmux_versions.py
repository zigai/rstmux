"""Behavioral tests for the exact-version Cargo test runner."""

import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest

RUNNER = Path(__file__).with_name("test_tmux_versions.py").resolve()


class VersionRunnerTests(unittest.TestCase):
    def setUp(self):
        cache = Path.home() / ".cache"
        cache.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(prefix="rstmux-version-runner-", dir=cache)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.log = self.root / "log"
        self.binary = self.executable("tmux-3.8", "printf 'tmux 3.8\\n'\n")
        self.cargo = self.executable("cargo", "printf 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\\n'\n")
        self.env = os.environ.copy()
        self.env["PATH"] = str(self.root) + os.pathsep + self.env.get("PATH", os.defpath)
        self.env["TEST_LOG"] = str(self.log)

    def executable(self, name, body):
        path = self.root / name
        path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
        path.chmod(0o700)
        return path

    def invoke(self, *args):
        return subprocess.run([sys.executable, str(RUNNER), *args], env=self.env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=5)

    def valid(self, *args):
        return self.invoke("--binary", f"3.8={self.binary}", "--", *args)

    def test_selected_binary_path_and_scoped_arguments_reach_cargo_in_order(self):
        self.executable("cargo", "printf '%s\\n' \"$TMUX_TEST_BINARY\" \"$PATH\" \"$@\" > \"$TEST_LOG\"\nprintf 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\\n'\n")
        result = self.valid("--test", "read", "--test", "batch", "example", "--", "--exact", "--nocapture")
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = self.log.read_text().splitlines()
        self.assertEqual(lines[0], str(self.binary))
        self.assertEqual(lines[1].split(os.pathsep)[0], str(self.root))
        self.assertEqual(lines[2:], ["test", "--features", "testing", "--test", "read", "--test", "batch", "example", "--", "--exact", "--nocapture"])
        self.assertIn(b"2 passed", result.stdout)

    def test_releases_are_checked_and_run_sequentially(self):
        second = self.executable("tmux-3.7c", "printf 'tmux 3.7c\\n'\n")
        self.executable("cargo", "printf '%s\\n' \"$TMUX_TEST_BINARY\" >> \"$TEST_LOG\"\nprintf 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\\n'\n")
        result = self.invoke("--binary", f"3.8={self.binary}", "--binary", f"3.7c={second}", "--", "--lib", "wire")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.log.read_text().splitlines(), [str(self.binary), str(second)])

    def test_invalid_selection_never_executes_children(self):
        self.executable("tmux-3.8", "echo started > \"$TEST_LOG\"\nprintf 'tmux 3.8\\n'\n")
        selections = [[], ["--lib"], ["--test"], ["--test", "read", "--all"],
                      ["--test", "read", "--features", "other"], ["--workspace"],
                      ["--test", "read", "one", "two"], ["--lib", "wire", "--test", "read"],
                      ["--test", "read", "--", "--ignored"], ["--test", "read", "--", "--"],
                      ["--test", "--release"], ["--tests"], ["--test", "read", "--", "--format", "json"]]
        for selection in selections:
            with self.subTest(selection=selection):
                result = self.valid(*selection)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertFalse(self.log.exists())

    def test_invalid_binaries_and_missing_separator_are_usage_errors(self):
        nonexecutable = self.root / "not-executable"
        nonexecutable.write_text("file")
        declarations = ["3.8=relative", f"3.8={self.root}/missing", f"3.8={nonexecutable}",
                        f"invalid={self.binary}", f"03.8={self.binary}", f"3.8.1={self.binary}"]
        for declaration in declarations:
            with self.subTest(declaration=declaration):
                self.assertEqual(self.invoke("--binary", declaration, "--", "--test", "read").returncode, 2)
        self.assertEqual(self.invoke("--binary", f"3.8={self.binary}", "--binary", f"3.8={self.binary}", "--", "--test", "read").returncode, 2)
        self.assertEqual(self.invoke("--binary", f"3.8={self.binary}").returncode, 2)

    def test_mismatched_version_never_runs_cargo(self):
        self.executable("tmux-3.8", "printf 'tmux 3.7c\\n'\n")
        self.executable("cargo", "echo started > \"$TEST_LOG\"\n")
        result = self.valid("--test", "read")
        self.assertEqual(result.returncode, 1)
        self.assertFalse(self.log.exists())

    def test_zero_and_only_ignored_collection_are_not_success(self):
        for summary in ["0 passed; 0 failed; 0 ignored", "0 passed; 0 failed; 4 ignored"]:
            with self.subTest(summary=summary):
                self.executable("cargo", f"printf 'test result: ok. {summary}; 0 measured; 0 filtered out; finished in 0.00s\\n'\n")
                self.assertEqual(self.valid("--test", "read").returncode, 1)

    def test_child_failure_and_signal_status_are_preserved(self):
        self.executable("cargo", "exit 23\n")
        self.assertEqual(self.valid("--test", "read").returncode, 23)
        self.executable("cargo", "kill -TERM $$\n")
        self.assertEqual(self.valid("--test", "read").returncode, 128 + signal.SIGTERM)

    def test_timeout_kills_child_and_reports_release(self):
        self.executable("cargo", "echo $$ > \"$TEST_LOG\"\nexec sleep 30\n")
        code = ("import sys; sys.path.insert(0, sys.argv[1]); import test_tmux_versions as r; "
                "sys.exit(r.run([r.Binary('3.8', r.Path(sys.argv[2]))], ['--test', 'read'], 0.2))")
        result = subprocess.run([sys.executable, "-c", code, str(RUNNER.parent), str(self.binary)],
                                env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=5)
        self.assertEqual(result.returncode, 124, result.stderr)
        self.assertIn(b"3.8", result.stderr)
        pid = int(self.log.read_text())
        with self.assertRaises(ProcessLookupError):
            os.kill(pid, 0)


if __name__ == "__main__":
    unittest.main()
