from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import os
from pathlib import Path
import plistlib
import runpy
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

SCRIPT = Path(__file__).with_name("rollback-rehearsal.py")


class RollbackRehearsalTest(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.paths = {
            "old-app": self.root / "old app.app",
            "new-app": self.root / "new app.app",
            "shipping-app": self.root / "shipping app.app",
            "data-dir": self.root / "synthetic data",
            "work-dir": self.root / "evidence",
        }
        self.args = [value for key, path in self.paths.items() for value in (f"--{key}", str(path))]
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("ISLANDCAST_REHEARSAL_")}
        self.script = runpy.run_path(str(SCRIPT))["main"].__globals__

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
            ([*self.args, "--old-app", str(self.root / "old.zip")], "--old-app must name an .app bundle"),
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
        with self.assertRaisesRegex(ValueError, "paths must be separate"):
            self.script["check_separate"]([source, alias / "new-work"], check_filesystem=True)

    def run_real(self, *, paths=None, platform="darwin", tty=True, command=None, confirm=None):
        paths = self.paths if paths is None else paths
        args = SimpleNamespace(real=True, **{key.replace("-", "_"): path for key, path in paths.items()})
        stdout, stderr = StringIO(), StringIO()
        overrides = {
            "arguments": lambda: args,
            "command": Mock(side_effect=AssertionError("unexpected system command")) if command is None else command,
            "confirm": Mock() if confirm is None else confirm,
        }
        with (
            patch.dict(self.script, overrides),
            patch.object(sys, "platform", platform),
            patch.object(sys, "stdin", Mock(isatty=Mock(return_value=tty))),
            patch.object(Path, "home", return_value=self.root),
            redirect_stdout(stdout),
            redirect_stderr(stderr),
        ):
            status = self.script["main"]()
        return status, stderr.getvalue()

    def test_real_requires_darwin_and_tty_without_writing(self):
        for platform, tty in [("linux", True), ("darwin", False)]:
            with self.subTest(platform=platform, tty=tty):
                status, error = self.run_real(platform=platform, tty=tty)
                self.assertEqual(status, 1)
                self.assertIn("--real requires an interactive shell in a disposable macOS guest", error)
                self.assertEqual(list(self.root.iterdir()), [])

    def test_verify_bundle_rejects_untrusted_metadata_before_codesign(self):
        bundle = self.paths["old-app"]
        contents = bundle / "Contents"
        (contents / "MacOS").mkdir(parents=True)
        (contents / "MacOS/islandcast").touch()
        (contents / "outside-macos").touch()
        for bundle_id, executable in [
            ("org.example.other", "islandcast"),
            (self.script["BUNDLE_ID"], "../outside-macos"),
            (self.script["BUNDLE_ID"], "missing"),
        ]:
            with self.subTest(bundle_id=bundle_id, executable=executable):
                with (contents / "Info.plist").open("wb") as file:
                    plistlib.dump({"CFBundleIdentifier": bundle_id, "CFBundleExecutable": executable}, file)
                command = Mock()
                with patch.dict(self.script, {"command": command}):
                    with self.assertRaisesRegex(ValueError, "invalid Islandcast bundle"):
                        self.script["verify_bundle"](bundle)
                command.assert_not_called()

    def test_require_quit_rejects_running_hosts_and_embedded_workers(self):
        shipping = self.paths["shipping-app"]
        for process in ["/external/islandcast", f"{shipping}/Contents/Helpers/worker"]:
            with self.subTest(process=process):
                command = Mock(return_value=f" 42   /usr/bin/unrelated\n 123  {process}\n")
                with patch.dict(self.script, {"command": command}):
                    with self.assertRaisesRegex(ValueError, "Islandcast process is still running: 123"):
                        self.script["require_quit"](shipping, {"islandcast"})

    def test_real_rejects_existing_workspace_or_symlinks(self):
        for kind, key in [
            ("existing workspace", "work-dir"),
            ("workspace symlink", "work-dir"),
            ("shipping symlink", "shipping-app"),
        ]:
            with self.subTest(kind=kind):
                path = self.root / kind / self.paths[key].name
                path.parent.mkdir()
                paths = self.paths | {key: path}
                if kind == "existing workspace":
                    path.mkdir()
                else:
                    path.symlink_to(self.root / "absent")
                before = sorted(self.root.rglob("*"))
                status, error = self.run_real(paths=paths)
                self.assertEqual(status, 1)
                self.assertIn("use a regular shipping path and a new work directory", error)
                self.assertEqual(sorted(self.root.rglob("*")), before)

    def prepare_guest(self, root):
        paths = {key: root / path.name for key, path in self.paths.items()}
        paths["data-dir"] = self.root / "Library/Application Support/Islandcast"
        data = paths["data-dir"]
        (data / "Clipboard").mkdir(parents=True, exist_ok=True)
        for name in ["Clipboard/clipboard.sqlite3", "downloads-extras.sqlite3", "settings.json"]:
            (data / name).touch()
        for key in ["old-app", "new-app"]:
            (paths[key] / "Contents/MacOS").mkdir(parents=True)
            (paths[key] / "Contents/MacOS/islandcast").touch()
            with (paths[key] / "Contents/Info.plist").open("wb") as file:
                plistlib.dump({"CFBundleIdentifier": self.script["BUNDLE_ID"], "CFBundleExecutable": "islandcast"}, file)
        return paths

    def test_real_requires_a_nonempty_backup_before_the_next_swap(self):
        for payload in [None, b""]:
            with self.subTest(payload=payload), tempfile.TemporaryDirectory(dir=self.root) as root:
                paths = self.prepare_guest(Path(root))
                launched = []
                export = paths["work-dir"] / "native.islandcast"

                def command(program, *args, capture=False):
                    if program == "/usr/bin/ditto":
                        shutil.copytree(*args)
                    if program == "/usr/bin/open":
                        launched.append(args[0])
                        if len(launched) == 2 and payload is not None:
                            export.write_bytes(payload)
                    return ""

                status, error = self.run_real(paths=paths, command=command)
                self.assertEqual(status, 1)
                self.assertIn(f"missing backup export: {export}", error)
                self.assertEqual(launched, [paths["shipping-app"]] * 2)

    def test_real_uses_resolved_paths_for_staging_and_exports(self):
        paths = self.prepare_guest(self.root)
        work_parent = self.root / "actual evidence parent"
        work_parent.mkdir()
        parent_alias = self.root / "parent alias"
        parent_alias.symlink_to(work_parent, target_is_directory=True)
        work = work_parent / "evidence"
        aliases = paths | {"work-dir": parent_alias / "evidence"}
        for key in ["old-app", "new-app"]:
            aliases[key] = self.root / f"{key} alias.app"
            aliases[key].symlink_to(paths[key], target_is_directory=True)
        copied = []

        def command(program, *args, capture=False):
            if program == "/usr/bin/ditto":
                copied.append(args)
                shutil.copytree(*args)
                if len(copied) == 3:
                    (work / "native.islandcast").write_bytes(b"native")
                if len(copied) == 4:
                    (work / "gpui.islandcast").write_bytes(b"gpui")
            return ""

        confirm = Mock()
        status, error = self.run_real(paths=aliases, command=command, confirm=confirm)
        self.assertEqual(status, 0, error)
        self.assertEqual(copied[0], (paths["data-dir"], work / "before-rehearsal"))
        self.assertEqual([source for source, _ in copied[1:]], [paths["old-app"], paths["new-app"]] * 2)
        prompts = [call.args[0] for call in confirm.call_args_list]
        self.assertIn(str(work / "native.islandcast"), prompts[2])
        self.assertIn(str(work / "gpui.islandcast"), prompts[3])


if __name__ == "__main__":
    unittest.main()
