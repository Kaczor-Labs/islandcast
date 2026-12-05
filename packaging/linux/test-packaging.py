import configparser
import json
import os
from pathlib import Path
import re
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
if [[ "${0##*/} $*" == "omarchy-shell shell listShellConfig" ]]; then
  cat "$STUB_SNAPSHOT"
  [[ ${STUB_FAIL:-} == omarchy-shell-list ]] && exit 1
fi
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

    def undo_from(self, snapshot):
        self.state.parent.mkdir(parents=True, exist_ok=True)
        self.state.write_text(snapshot if isinstance(snapshot, str) else json.dumps(snapshot))
        return self.run_setup("--undo")

    def test_undo_leaves_off_what_was_off_before(self):
        # omarchy.agents is a bar widget: it is on only while a bar.layout section lists it.
        result, calls = self.undo_from({**SNAPSHOT, "bar": {"layout": {"right": [{"id": "omarchy.tray"}]}},
                                        "disabledPlugins": ["omarchy.emojis"]})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ["omarchy-shell shell ping", "omarchy plugin enable omarchy.clipboard"])
        self.assertFalse(self.state.exists())

    def test_undo_finds_the_widget_as_a_string_entry(self):
        result, calls = self.undo_from({"bar": {"layout": {"center": ["omarchy.clock"],
                                                           "right": ["omarchy.tray", 7, {"other": 1}, "omarchy.agents"]}}})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[-2:], ["omarchy plugin enable omarchy.agents",
                                      "omarchy bar move omarchy.agents --section right --index 3"])

    def test_undo_without_a_saved_layout_enables_the_widget_where_omarchy_puts_it(self):
        result, calls = self.undo_from({"disabledPlugins": []})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[-1], "omarchy plugin enable omarchy.agents")

    def test_a_broken_snapshot_changes_nothing(self):
        for snapshot in ("not json", "[]", json.dumps({"bar": "top"})):
            with self.subTest(snapshot=snapshot):
                result, calls = self.undo_from(snapshot)
                self.assertEqual((result.returncode, calls), (1, ["omarchy-shell shell ping"]), result.stderr)
                self.assertTrue(self.state.exists())
        self.state.unlink()
        self.snapshot.write_text("not json")
        result, calls = self.run_setup()
        self.assertEqual((result.returncode, calls),
                         (1, ["omarchy-shell shell ping", "omarchy-shell shell listShellConfig"]), result.stderr)
        self.assertEqual(list(self.state.parent.iterdir()), [])

    def test_refuses_without_a_running_shell_or_with_a_bad_argument(self):
        result, calls = self.run_setup(STUB_FAIL="omarchy-shell")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, ["omarchy-shell shell ping"])
        self.assertFalse(self.state.exists())
        for args in (["--undo-all"], ["--undo", "--extra"], ["", "--undo"]):
            with self.subTest(args=args):
                result, calls = self.run_setup(*args)
                self.assertEqual((result.returncode, calls), (2, []))
        result, calls = self.run_setup(STUB_FAIL="omarchy-shell-list")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(list(self.state.parent.iterdir()), [], "no snapshot and no partial file")


class HyprlandTest(unittest.TestCase):
    def test_rules_load_every_time_and_only_the_start_handler_once(self):
        lua = (HERE / "hypr" / "islandcast.lua").read_text()
        guard = lua.index("if not _G.islandcast_started then")
        block = lua[guard:lua.index("\nend\n", guard)]
        self.assertIn('hl.on("hyprland.start"', block)
        self.assertNotIn("_rule(", block)
        self.assertIn('hl.layer_rule({ match = { namespace = "^islandcast$" }, no_anim = true, animation = "none" })',
                      lua[:guard])
        self.assertIn("hl.window_rule(", lua[:guard])
        self.assertIn('"dbus-update-activation-environment --systemd WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE"\n'
                      '      .. " XDG_CURRENT_DESKTOP && systemctl --user start islandcast.service"', block)
        blur = lua[lua.index("blur = {") + len("blur = {"):lua.index("} } })")]
        self.assertEqual(re.findall(r"(\w+) = ", blur), [
            "enabled", "size", "passes", "new_optimizations", "xray", "contrast", "brightness", "noise", "vibrancy",
            "vibrancy_darkness", "popups"])
        self.assertIn('hl.layer_rule({ match = { namespace = "^islandcast$" }, blur = true, ignore_alpha = 0.3 })', lua)

    def test_bindings_follow_the_owner_decisions(self):
        lines = (HERE / "hypr" / "bindings.example.lua").read_text().splitlines()
        for line in (
            'dofile("/usr/share/islandcast/hypr/islandcast.lua")',
            'o.rebind("SUPER + SPACE", "Islandcast launcher", "islandcast toggle launcher")',
            'o.bind("SUPER + ALT + M", "Omarchy menu", { menu = "root" })',
            'o.bind("SUPER + ALT + I", "Islandcast overview", "islandcast toggle overview")',
            'o.rebind("SUPER + CTRL + V", "Clipboard history", "islandcast toggle clipboard")',
            'o.rebind("SUPER + CTRL + E", "Emoji picker", "islandcast toggle emoji")',
            'o.rebind("SUPER + CTRL + X", "AI usage", "islandcast toggle ai-usage")',
        ):
            self.assertIn(line, lines)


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
