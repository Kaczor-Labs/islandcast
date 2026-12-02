import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("rollback-rehearsal.py")


class RollbackRehearsalTest(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.paths = {
            "old-app": self.root / "old app.app",
            "new-app": self.root / "new app.app",
            "shipping-app": self.root / "shipping app.app",
            "data-dir": self.root / "synthetic data",
            "work-dir": self.root / "evidence",
        }
        self.args = [value for key, path in self.paths.items() for value in (f"--{key}", str(path))]
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("ISLANDCAST_REHEARSAL_")}

    def invoke(self, *args, env=None):
        return subprocess.run(
            [sys.executable, SCRIPT, *args],
            cwd=self.root,
            env=self.env if env is None else env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=5,
        )

    def test_default_dry_run_lists_both_swaps_without_writing(self):
        plan = self.invoke(*self.args)
        self.assertEqual(plan.returncode, 0, plan.stderr)
        self.assertEqual(plan.stdout, self.invoke("--dry-run", *self.args).stdout)
        for path in self.paths.values():
            self.assertIn(str(path), plan.stdout)
        phases = ["Seed GPUI reference", "Upgrade to native", "Roll back to GPUI", "Roll forward to native"]
        positions = [plan.stdout.index(phase) for phase in phases]
        self.assertEqual(positions, sorted(positions))
        self.assertEqual(list(self.root.iterdir()), [])

    def test_env_paths_and_cli_override(self):
        env = self.env | {
            f"ISLANDCAST_REHEARSAL_{key.upper().replace('-', '_')}": str(path)
            for key, path in self.paths.items()
        }
        override = self.root / "other shipping app.app"
        plan = self.invoke("--shipping-app", str(override), env=env)
        self.assertEqual(plan.returncode, 0, plan.stderr)
        self.assertIn(str(override), plan.stdout)
        self.assertNotIn(str(self.paths["shipping-app"]), plan.stdout)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_invalid_arguments_stop_before_printing_a_plan(self):
        cases = [
            (self.args[:-2], "--work-dir is required"),
            ([*self.args, "--real", "--dry-run"], "not allowed with argument"),
            ([*self.args, "--shipping-app", str(self.paths["old-app"])], "paths must be separate"),
        ]
        for args, error in cases:
            with self.subTest(args=args):
                plan = self.invoke(*args)
                self.assertEqual(plan.returncode, 2, plan.stderr)
                self.assertEqual(plan.stdout, "")
                self.assertIn(error, plan.stderr)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_real_path_validation_rejects_a_shared_directory_alias(self):
        source = self.paths["old-app"]
        source.mkdir()
        alias = self.root / "alias"
        alias.symlink_to(source, target_is_directory=True)
        check_separate = runpy.run_path(str(SCRIPT))["check_separate"]
        with self.assertRaisesRegex(ValueError, "paths must be separate"):
            check_separate([source, alias / "new-work"], check_filesystem=True)


if __name__ == "__main__":
    unittest.main()
