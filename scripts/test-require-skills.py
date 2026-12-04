import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
import uuid
from pathlib import Path


HOOK = Path(__file__).resolve().parent.parent / ".agents" / "hooks" / "require-skills.py"
RELATIVE = "native/Islandcast/Island.swift"
ABSOLUTE = "/work/islandcast/native/Tests/ViewSnapshot.swift"


class RequireSkillsTest(unittest.TestCase):
    # The hook keeps its notes in the temporary directory, so each test gives it a folder and a session of its own.
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.environment = {**os.environ, "TMPDIR": directory.name}
        self.session = f"test-{uuid.uuid4()}"

    def hook(self, tool, **tool_input):
        event = {"session_id": self.session, "tool_name": tool, "tool_input": tool_input}
        return subprocess.run(
            [sys.executable, "-B", HOOK], input=json.dumps(event), env=self.environment,
            capture_output=True, text=True,
        )

    def edits(self, *paths):
        patch = "*** Begin Patch\n" + "".join(
            f"*** {verb} File: {path}\n+line\n" for verb in ("Add", "Update") for path in paths
        ) + "*** End Patch\n"
        calls = [("apply_patch", {"command": patch})]
        calls += [(tool, {"file_path": path}) for tool in ("Edit", "Write", "MultiEdit") for path in paths]
        return calls

    def assert_refused(self, result, skills):
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn(f"Load the skill {skills} from .agents/skills", result.stderr)

    def assert_allowed(self, result):
        self.assertEqual((result.returncode, result.stderr), (0, ""))

    def test_native_swift_edit_needs_ui_verification(self):
        for path in (RELATIVE, ABSOLUTE):
            for tool, tool_input in self.edits(path):
                with self.subTest(tool=tool, path=path):
                    self.assert_refused(self.hook(tool, **tool_input), "ui-verification")
        self.assert_allowed(self.hook("Skill", skill="ui-verification"))
        for tool, tool_input in self.edits(RELATIVE, ABSOLUTE):
            with self.subTest(tool=tool, loaded=True):
                self.assert_allowed(self.hook(tool, **tool_input))

    def test_reading_the_skill_file_loads_it(self):
        self.assert_refused(self.hook("Edit", file_path=RELATIVE), "ui-verification")
        self.assert_allowed(self.hook("Read", file_path=".agents/skills/ui-verification/SKILL.md"))
        self.assert_allowed(self.hook("Edit", file_path=RELATIVE))

    def test_other_paths_need_no_skill(self):
        paths = ("alternative/Foo.swift", "/work/alternative/Foo.swift", "Foo.swift", "native.swift",
                 "crates/facade/swift-tests/FacadeTests.swift", "native/check-bundle.py")
        for tool, tool_input in self.edits(*paths):
            with self.subTest(tool=tool):
                self.assert_allowed(self.hook(tool, **tool_input))

    def test_rust_edit_and_pull_request_rules_remain(self):
        for tool, tool_input in self.edits("crates/core/src/lib.rs", "crates/facade/src/lib.rs"):
            with self.subTest(tool=tool):
                self.assert_allowed(self.hook(tool, **tool_input))
        for tool, tool_input in self.edits("crates/ui/src/theme.rs", "crates/app/src/main.rs"):
            with self.subTest(tool=tool):
                self.assert_refused(self.hook(tool, **tool_input), "gpui-kit")
        self.assert_refused(
            self.hook("apply_patch", command=f"*** Update File: crates/core/src/lib.rs\n*** Update File: {RELATIVE}\n"),
            "ui-verification",
        )
        self.assert_refused(
            self.hook("apply_patch", command=f"*** Update File: crates/ui/src/theme.rs\n*** Update File: {RELATIVE}\n"),
            "gpui-kit and ui-verification",
        )
        self.assert_refused(self.hook("Bash", command="gh pr create --draft"), "rust-review")
        self.assert_allowed(self.hook("Bash", command="gh pr view"))
        for skill in ("gpui-kit", "rust-review"):
            self.assert_allowed(self.hook("Skill", skill=skill))
        for tool, tool_input in self.edits("crates/core/src/lib.rs", "crates/ui/src/theme.rs", "crates/app/src/main.rs"):
            with self.subTest(tool=tool, loaded=True):
                self.assert_allowed(self.hook(tool, **tool_input))
        self.assert_allowed(self.hook("Bash", command="gh pr create --draft"))
        self.assert_refused(self.hook("Edit", file_path=RELATIVE), "ui-verification")


ROOT = Path(__file__).resolve().parent.parent


class SkillsDocsContractTest(unittest.TestCase):
    def read(self, rel):
        return (ROOT / rel).read_text(encoding="utf-8")

    def test_macos_notch_ui_removes_delays_literals_and_bottom_placement(self):
        forbidden_patterns = (
            r"\basyncAfter\b",
            r"deadline\s*:\s*\.now\(\)\s*\+",
            r"\.spring\s*\(",
            r"bottom of the screen",
            r"visibleFrame\.minY",
        )
        for rel in (
            ".agents/skills/macos-notch-ui/SKILL.md",
            ".agents/skills/macos-notch-ui/references/NotchWindow.swift",
        ):
            text = self.read(rel)
            with self.subTest(file=rel):
                for pattern in forbidden_patterns:
                    self.assertNotRegex(text, pattern)

        skill = self.read(".agents/skills/macos-notch-ui/SKILL.md")
        self.assertIn("pill_frame_with", skill)
        self.assertIn("docs/features/island.md", skill)
        self.assertIn("showsAnimations", skill)
        self.assertIn("InterfaceDesign.grow", skill)
        self.assertIn("InterfaceDesign.shrink", skill)

        window = self.read(".agents/skills/macos-notch-ui/references/NotchWindow.swift")
        self.assertRegex(window, r"transitionGeneration\s*==\s*generation\s+else\s*\{\s*return\s*\}")
        self.assertIn("menuBarHeight", window)
        self.assertIn(".statusBar", window)
        self.assertNotIn(".floating", window)

    def test_agents_and_ui_verification_motion_and_critic_ledger(self):
        agents = self.read("AGENTS.md")
        self.assertIn("ui-verification", agents)

        motion = self.read(".agents/skills/ui-verification/motion.md")
        non_empty = [line for line in motion.splitlines() if line.strip()]
        self.assertLessEqual(len(non_empty), 50)
        for phrase in ("frequency", "stagger", "exit-before-enter", "macOS 14", "Reduce Motion"):
            self.assertIn(phrase.lower(), motion.lower())

        verif = self.read(".agents/skills/ui-verification/SKILL.md")
        self.assertIn("motion.md", verif)
        self.assertIn("ui-review", verif)
        self.assertIn("GroupBox", verif)
        for token in (
            "Approve",
            "Block",
            "introduced",
            "pre-existing",
            "Coverage",
            "Considered but Rejected",
            "Unknowns",
            "verify",
            "divergence",
        ):
            self.assertIn(token, verif)
        self.assertRegex(verif.lower(), r"numeric scores[^.\n]*forbidden")

    def test_promotion_retires_gpui_kit_skills(self):
        promo = self.read("docs/cutover/promotion.md")
        for expected in (
            ".agents/skills/gpui-kit",
            ".agents/skills/gpui-kit-design-guides",
            ".agents/skills/README.md",
            "AGENTS.md",
            ".claude/rules/ui.md",
            ".agents/hooks/require-skills.py",
            "scripts/test-require-skills.py",
        ):
            self.assertIn(expected, promo)


if __name__ == "__main__":
    unittest.main()
