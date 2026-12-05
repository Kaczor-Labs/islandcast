import configparser
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
SETUP = HERE / "omarchy" / "islandcast-omarchy-setup"
SNAPSHOT = {
    "version": 1,
    "bar": {"position": "top", "layout": {
        "center": [{"id": "omarchy.clock"}],
        "right": [{"id": "omarchy.tray"}, {"id": "omarchy.camera"}, {"id": "omarchy.agents"}, {"id": "omarchy.audio"}],
    }},
    "disabledPlugins": [],
    "plugins": [],
}
STUB = """#!/usr/bin/env bash
echo "${0##*/} $*" >>"$STUB_LOG"
[[ ${STUB_FAIL:-} == "${0##*/}" ]] && exit 1
[[ "${0##*/} $*" == "omarchy-shell shell listShellConfig" ]] && cat "$STUB_SNAPSHOT"
exit 0
"""


class OmarchySetupTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        (self.root / "bin").mkdir()
        for name in ("omarchy", "omarchy-shell"):
            stub = self.root / "bin" / name
            stub.write_text(STUB)
            stub.chmod(0o755)
        self.log = self.root / "calls.log"
        self.snapshot = self.root / "shell.json"
        self.snapshot.write_text(json.dumps(SNAPSHOT))
        self.state = self.root / "state" / "islandcast" / "omarchy-shell-before.json"

    def run_setup(self, *args, **env):
        self.log.write_text("")
        result = subprocess.run(
            ["bash", SETUP, *args], capture_output=True, text=True, timeout=10,
            env={"PATH": f"{self.root / 'bin'}:{os.environ['PATH']}", "HOME": str(self.root / "home"),
                 "XDG_STATE_HOME": str(self.root / "state"), "STUB_LOG": str(self.log),
                 "STUB_SNAPSHOT": str(self.snapshot), **env},
        )
        return result, self.log.read_text().splitlines()

    def test_setup_hands_three_plugins_over_once_and_undo_restores_them(self):
        disable = [f"omarchy plugin disable omarchy.{name}" for name in ("clipboard", "emojis", "agents")]
        result, calls = self.run_setup()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ["omarchy-shell shell ping", "omarchy-shell shell listShellConfig", *disable])
        self.assertEqual(json.loads(self.state.read_text()), SNAPSHOT)

        # A second run keeps the first snapshot: it is the layout before Islandcast.
        self.snapshot.write_text(json.dumps({**SNAPSHOT, "bar": {"layout": {}}}))
        result, calls = self.run_setup()
        self.assertEqual((result.returncode, calls), (0, ["omarchy-shell shell ping", *disable]))
        self.assertEqual(json.loads(self.state.read_text()), SNAPSHOT)
        self.assertFalse(any("osd" in call or "media" in call for call in calls))

        result, calls = self.run_setup("--undo")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, [
            "omarchy-shell shell ping",
            *[f"omarchy plugin enable omarchy.{name}" for name in ("clipboard", "emojis", "agents")],
            "omarchy bar move omarchy.agents --section right --index 2",
        ])
        self.assertFalse(self.state.exists())

        result, calls = self.run_setup("--undo")
        self.assertEqual((result.returncode, calls), (0, ["omarchy-shell shell ping"]))
        self.assertIn("nothing to undo", result.stderr)

    def test_undo_leaves_off_what_was_off_before(self):
        self.snapshot.write_text(json.dumps({**SNAPSHOT, "bar": {"layout": {"right": []}},
                                             "disabledPlugins": ["omarchy.emojis", "omarchy.agents"]}))
        self.assertEqual(self.run_setup()[0].returncode, 0)
        result, calls = self.run_setup("--undo")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ["omarchy-shell shell ping", "omarchy plugin enable omarchy.clipboard"])

    def test_refuses_without_a_running_shell_or_with_a_bad_argument(self):
        result, calls = self.run_setup(STUB_FAIL="omarchy-shell")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, ["omarchy-shell shell ping"])
        self.assertFalse(self.state.exists())
        result, calls = self.run_setup("--undo-all")
        self.assertEqual((result.returncode, calls), (2, []))


class ServiceTest(unittest.TestCase):
    def test_unit_starts_the_ui_in_the_session_and_retries_a_bounded_number_of_times(self):
        unit = configparser.ConfigParser(strict=True, interpolation=None)
        unit.optionxform = str
        unit.read(HERE / "islandcast.service")
        self.assertEqual(dict(unit["Unit"]) | dict(unit["Service"]), dict(unit["Unit"]) | {
            "Type": "simple", "ExecStart": "/usr/lib/islandcast/islandcast-ui", "Restart": "on-failure",
            "RestartSec": "2", "Slice": "app.slice", "MemoryHigh": "150M",
        })
        for key, value in {"PartOf": "graphical-session.target", "After": "graphical-session.target",
                           "StartLimitIntervalSec": "30", "StartLimitBurst": "5"}.items():
            self.assertEqual(unit["Unit"][key], value)
        # A failed condition is a clean skip that Restart= never retries; the renderer is GTK's choice.
        text = (HERE / "islandcast.service").read_text()
        self.assertNotIn("ConditionEnvironment", text)
        self.assertNotIn("GSK_RENDERER", text)


if __name__ == "__main__":
    unittest.main()
