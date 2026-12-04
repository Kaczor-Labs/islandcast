#!/usr/bin/env python3
"""Exercise the build's UI token, contrast, motion, focus, and anti-slop linter."""

from __future__ import annotations

from pathlib import Path
import json
import shutil
import subprocess
import sys
import tempfile
import unittest

DESIGN = Path(__file__).resolve().parent
FIXTURES = DESIGN / "tests"
CHECKER = DESIGN / "check-tokens.py"


class UIStyleLintTest(unittest.TestCase):
    def make_workspace(self, root: Path, *, baseline: dict | None = None) -> tuple[Path, Path]:
        design = root / "Design"
        design.mkdir(parents=True, exist_ok=True)
        for name in ("check-tokens.py", "tokens.json", "tokens.sha256", "RoleTokens.swift"):
            shutil.copyfile(DESIGN / name, design / name)
        if baseline is not None:
            (design / "tokens-baseline.json").write_text(json.dumps(baseline, indent=2) + "\n", encoding="utf-8")
        return design, root

    def run_checker(self, design: Path, *extra_args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(design / "check-tokens.py"), *extra_args],
            capture_output=True,
            text=True,
        )

    def test_tokens_include_grow_shrink_and_exclude_surface_timing_duplicates(self):
        tokens = json.loads((DESIGN / "tokens.json").read_text(encoding="utf-8"))
        self.assertEqual(tokens["islandGrow"], 0.14)
        self.assertEqual(tokens["islandShrink"], 0.10)
        self.assertLess(tokens["islandGrow"], 0.18)
        role_tokens = (DESIGN / "RoleTokens.swift").read_text(encoding="utf-8")
        self.assertIn("static let islandGrow: TimeInterval = 0.14", role_tokens)
        self.assertIn("static let islandShrink: TimeInterval = 0.1", role_tokens)
        surface = (DESIGN / "Surface.swift").read_text(encoding="utf-8")
        self.assertNotIn("static let grow", surface)
        self.assertNotIn("static let shrink", surface)

    def test_literal_probes_are_rejected_with_cie76_hint(self):
        probes = (
            "let animation = Animation.spring(response: 0.4)",
            "let color = Color(.sRGB, red: 0.1, green: 0, blue: 0)",
            "let color = Color(.displayP3, red: 0.1, green: 0, blue: 0)",
            "let color = Color(nsColor: .black)",
            "let color = NSColor(calibratedWhite: 0.1, alpha: 1)",
            "let color = NSColor(displayP3Red: 0.1, green: 0, blue: 0, alpha: 1)",
            "let shape = RoundedRectangle(cornerRadius: 3)",
            "let animation = Animation.easeOut(duration: 1)",
        )
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            source = root / "Probe.swift"
            for probe in probes:
                with self.subTest(probe=probe):
                    source.write_text(probe, encoding="utf-8")
                    run = self.run_checker(design, "--no-baseline")
                    self.assertEqual(run.returncode, 1, run.stderr)
                    self.assertIn("Probe.swift:1: [floor:design-role-token] use a design role token", run.stderr)

            source.write_text("let fill = Color(red: 14/255.0, green: 15/255.0, blue: 18/255.0)", encoding="utf-8")
            hint_run = self.run_checker(design, "--no-baseline")
            self.assertEqual(hint_run.returncode, 1, hint_run.stderr)
            self.assertIn("RoleTokens.islandSurface", hint_run.stderr)
            self.assertIn("dE=", hint_run.stderr)

            source.write_text(
                "let color = Color(nsColor: .labelColor)\n"
                "let animation = Animation.spring(response: Token.response)\n",
                encoding="utf-8",
            )
            clean_run = self.run_checker(design, "--no-baseline")
            self.assertEqual(clean_run.returncode, 0, clean_run.stderr)

    def test_comments_and_strings_do_not_trigger_and_preserve_line_numbers(self):
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            source = root / "Comments.swift"
            source.write_text(
                "/*\n"
                " outer /* inner Color.red .scaleEffect(1.2) */\n"
                " */\n"
                "// Image(systemName: \"sparkles\")\n"
                "let txt = #\"\"\"\n"
                "Color.blue\n"
                "\"\"\"#\n"
                "let real = Color.red\n",
                encoding="utf-8",
            )
            run = self.run_checker(design, "--no-baseline")
            self.assertEqual(run.returncode, 1)
            self.assertIn("Comments.swift:8: [floor:design-role-token]", run.stderr)
            self.assertNotIn(":2:", run.stderr)
            self.assertNotIn(":4:", run.stderr)
            self.assertNotIn(":6:", run.stderr)

    def test_slop_fixture_flags_every_gate_and_clean_fixtures_pass(self):
        expected_rules = {
            "floor:design-role-token",
            "floor:icon-accessibility",
            "floor:tap-gesture-traits",
            "floor:reduce-motion-guard",
            "floor:idle-wakeup",
            "floor:no-async-after-choreography",
            "floor:guarded-glass-effect",
            "floor:no-become-first-responder",
            "floor:no-focusable-on-button-or-representable",
            "floor:focus-effect-disabled-needs-ring",
            "floor:panel-key-without-nonactivating",
            "floor:no-mixed-key-view-loop",
            "reflex:no-ease-in",
            "reflex:no-bouncy-scale-outside-design",
            "reflex:no-animated-blur",
            "reflex:max-glass-surfaces",
            "reflex:no-colored-glow-shadow",
            "reflex:no-decorative-status-dot",
            "reflex:no-sparkle-wand-icons",
            "reflex:no-unvirtualized-scroll",
            "reflex:no-non-background-ignores-safe-area",
            "reflex:no-decorative-icon-tile",
            "reflex:no-stock-control-restyling",
            "reflex:dynamic-type-swiftui",
        }
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            shutil.copyfile(FIXTURES / "slop.swift", root / "Slop.swift")
            run = self.run_checker(design, "--no-baseline", "--json")
            self.assertEqual(run.returncode, 1, run.stderr)
            payload = json.loads(run.stdout)
            found = {f"{item['tier']}:{item['rule']}" for item in payload["findings"]}
            self.assertTrue(expected_rules <= found, f"missing rules: {sorted(expected_rules - found)}")

        for clean_name in ("clean.swift", "appkit_clean.swift"):
            with tempfile.TemporaryDirectory() as tmp, self.subTest(fixture=clean_name):
                design, root = self.make_workspace(Path(tmp))
                shutil.copyfile(FIXTURES / clean_name, root / "Clean.swift")
                run = self.run_checker(design, "--no-baseline")
                self.assertEqual(run.returncode, 0, run.stderr)

    def test_appkit_waiver_allows_font_system_size_without_swiftui(self):
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            (root / "AppKitOnly.swift").write_text(
                "import AppKit\nfinal class F { let f = NSFont.systemFont(ofSize: 13) }\n",
                encoding="utf-8",
            )
            run = self.run_checker(design, "--no-baseline")
            self.assertEqual(run.returncode, 0, run.stderr)

    def test_suppressions_require_reason_valid_rule_and_actual_match(self):
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            source = root / "Suppress.swift"

            source.write_text(
                "import SwiftUI\n"
                "struct S: View { var body: some View {\n"
                "    // disable-next-line icon-accessibility -- decorative glyph inside titled button\n"
                "    Image(systemName: \"bolt\")\n"
                "} }\n",
                encoding="utf-8",
            )
            ok = self.run_checker(design, "--no-baseline")
            self.assertEqual(ok.returncode, 0, ok.stderr)

            source.write_text(
                "import SwiftUI\n"
                "struct S: View { var body: some View {\n"
                "    // disable-next-line icon-accessibility\n"
                "    Image(systemName: \"bolt\")\n"
                "} }\n",
                encoding="utf-8",
            )
            missing_reason = self.run_checker(design, "--no-baseline")
            self.assertEqual(missing_reason.returncode, 1)
            self.assertIn("suppression-reason", missing_reason.stderr)

            source.write_text(
                "import SwiftUI\n"
                "struct S: View { var body: some View {\n"
                "    // disable-next-line made-up-rule -- cannot suppress unknown rule\n"
                "    Text(\"Hi\")\n"
                "} }\n",
                encoding="utf-8",
            )
            bad_rule = self.run_checker(design, "--no-baseline")
            self.assertEqual(bad_rule.returncode, 1)
            self.assertIn("suppression-unknown-rule", bad_rule.stderr)

            source.write_text(
                "import SwiftUI\n"
                "struct S: View { var body: some View {\n"
                "    // disable-next-line icon-accessibility -- stale suppression\n"
                "    Text(\"Hi\")\n"
                "} }\n",
                encoding="utf-8",
            )
            unused = self.run_checker(design, "--no-baseline")
            self.assertEqual(unused.returncode, 1)
            self.assertIn("suppression-unused", unused.stderr)

    def test_ratchet_baseline_and_no_baseline_flag(self):
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            source = root / "Legacy.swift"
            source.write_text(
                "import SwiftUI\n"
                "struct L: View { var body: some View { Image(systemName: \"bolt\") } }\n",
                encoding="utf-8",
            )
            self.assertEqual(self.run_checker(design, "--write-baseline").returncode, 0)
            self.assertEqual(self.run_checker(design).returncode, 0)
            self.assertEqual(self.run_checker(design, "--no-baseline").returncode, 1)

            source.write_text(
                "import SwiftUI\n"
                "struct L: View { var body: some View {\n"
                "    Image(systemName: \"bolt\")\n"
                "    Image(systemName: \"gear\")\n"
                "} }\n",
                encoding="utf-8",
            )
            grew = self.run_checker(design)
            self.assertEqual(grew.returncode, 1, grew.stderr)

            source.write_text("import SwiftUI\nstruct L: View { var body: some View { Text(\"Clean\") } }\n", encoding="utf-8")
            stale = self.run_checker(design)
            self.assertEqual(stale.returncode, 1)
            self.assertIn("tighten", stale.stderr)

    def test_wcag_aa_contrast_rejects_low_contrast_surface_token(self):
        import hashlib

        with tempfile.TemporaryDirectory() as tmp:
            design, _ = self.make_workspace(Path(tmp))
            tokens_file = design / "tokens.json"
            tokens = json.loads(tokens_file.read_text(encoding="utf-8"))
            tokens["islandSurface"] = "#888888"
            raw = (json.dumps(tokens, indent=2) + "\n").encode("utf-8")
            tokens_file.write_bytes(raw)
            (design / "tokens.sha256").write_text(f"{hashlib.sha256(raw).hexdigest()}  tokens.json\n", encoding="utf-8")
            run = self.run_checker(design, "--write-mapping")
            self.assertEqual(run.returncode, 1)
            self.assertIn("wcag-contrast", run.stderr)

    def test_reduce_motion_environment_declaration_does_not_guard_later_animation(self):
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            (root / "Unguarded.swift").write_text(
                "import SwiftUI\n"
                "struct A: View {\n"
                "    @Environment(\\.accessibilityReduceMotion) private var reduceMotion\n"
                "    @State private var on = false\n"
                "    var body: some View {\n"
                "        Text(\"Hi\").onAppear { withAnimation { on.toggle() } }\n"
                "    }\n"
                "}\n",
                encoding="utf-8",
            )
            run = self.run_checker(design, "--no-baseline")
            self.assertEqual(run.returncode, 1, run.stderr)
            self.assertIn("reduce-motion-guard", run.stderr)

    def test_nested_quotes_in_interpolation_and_scoped_idle_and_stock_modifiers(self):
        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            (root / "Interp.swift").write_text(
                "import SwiftUI\n"
                "struct V: View {\n"
                "    var a = true\n"
                "    var body: some View {\n"
                "        Text(\"\\(a ? \")\" : \"(\") x\")\n"
                "            .foregroundStyle(.red)\n"
                "    }\n"
                "}\n",
                encoding="utf-8",
            )
            run = self.run_checker(design, "--no-baseline")
            self.assertEqual(run.returncode, 1)
            self.assertIn("Interp.swift:6: [floor:design-role-token]", run.stderr)

        with tempfile.TemporaryDirectory() as tmp:
            design, root = self.make_workspace(Path(tmp))
            (root / "ModelTimer.swift").write_text(
                "import Combine\n"
                "final class Model { let t = Timer.publish(every: 1, on: .main, in: .common) }\n",
                encoding="utf-8",
            )
            run = self.run_checker(design, "--no-baseline")
            self.assertEqual(run.returncode, 0, run.stderr)


if __name__ == "__main__":
    unittest.main()
