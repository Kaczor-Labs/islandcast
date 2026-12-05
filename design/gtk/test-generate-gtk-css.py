#!/usr/bin/env python3
"""Exercise design/gtk/generate-gtk-css.py and the committed obsidian-gtk.css."""

from __future__ import annotations

import importlib.util
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "generate-gtk-css.py"
CSS = HERE / "obsidian-gtk.css"
OBSIDIAN = HERE.parent / "obsidian"
FINISHES = ("graphite", "liquid", "noir")
PUBLIC_INPUTS = ("swift/ObsidianTokens.swift", "tokens/palette.css", "tokens/theme.css", "tokens/spacing.css")
SURFACES = ("bar-tint", "pane-tint", "bar-solid", "pane-solid")
# Properties GTK4's CSS parser accepts that this file may use.
GTK_PROPERTIES = {"background-color", "border", "border-radius", "border-spacing", "box-shadow", "color",
                  "min-height", "min-width", "opacity", "outline", "outline-offset", "padding"}
DEFINE = re.compile(r"^@define-color (\w+) (.+);$", re.M)
COLOR = re.compile(r"^(?:#[0-9a-f]{6}|rgba\((\d{1,3}), (\d{1,3}), (\d{1,3}), (0?\.\d+|1|0)\))$")

spec = importlib.util.spec_from_file_location("generate_gtk_css", SCRIPT)
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)


def run(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, "-B", str(SCRIPT), *args], capture_output=True, text=True, timeout=10)


def parse(value: str) -> tuple[float, float, float, float]:
    if value.startswith("#"):
        return int(value[1:3], 16), int(value[3:5], 16), int(value[5:7], 16), 1.0
    r, g, b, a = COLOR.match(value).groups()
    return int(r), int(g), int(b), float(a)


def lum(c: tuple) -> float:
    ch = [v / 255 for v in c[:3]]
    ch = [v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in ch]
    return 0.2126 * ch[0] + 0.7152 * ch[1] + 0.0722 * ch[2]


def flat(top: tuple, bottom: tuple) -> tuple:
    return tuple(t * top[3] + b * (1 - top[3]) for t, b in zip(top[:3], bottom[:3])) + (1.0,)


def ratio(ink: tuple, *layers: tuple) -> float:
    bg = layers[0]
    for layer in layers[1:]:
        bg = flat(layer, bg)
    a, b = lum(bg), lum(flat(ink, bg))
    return (max(a, b) + 0.05) / (min(a, b) + 0.05)


class GenerateGtkCssTest(unittest.TestCase):
    css = CSS.read_text(encoding="utf-8")
    colors = {name: value for name, value in DEFINE.findall(css)}

    def export(self, tmp: str, edit: str, old: str, new: str) -> Path:
        """A copy of the public export with one replacement in one file."""
        root = Path(tmp) / "obsidian"
        shutil.copytree(OBSIDIAN, root)
        path = root / edit
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8")
        return root

    def test_committed_css_matches_generator(self) -> None:
        result = run("--check")
        self.assertEqual(result.returncode, 0, result.stderr)
        swift = (OBSIDIAN / gen.SWIFT).read_text(encoding="utf-8")
        css = [(OBSIDIAN / name).read_text(encoding="utf-8") for name in gen.CSS_FILES]
        self.assertEqual(gen.generate(swift, css), self.css)

    def test_reads_only_the_public_export(self) -> None:
        self.assertFalse((OBSIDIAN / "tokens" / "tokens.json").exists())
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "obsidian"
            for name in PUBLIC_INPUTS:
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(OBSIDIAN / name, root / name)
            result = run("--check", "--obsidian", str(root), "--out", str(CSS))
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_ci_runs_the_tests_and_the_drift_check(self) -> None:
        ci = (HERE.parent.parent / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        self.assertIn("python3 -B -m unittest design/gtk/test-generate-gtk-css.py", ci)
        self.assertIn("python3 -B design/gtk/generate-gtk-css.py --check", ci)

    def test_generation_is_deterministic(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            outs = [Path(tmp) / name for name in ("a.css", "b.css")]
            for out in outs:
                self.assertEqual(run("--out", str(out)).returncode, 0)
            self.assertEqual(outs[0].read_bytes(), outs[1].read_bytes())
            self.assertEqual(outs[0].read_text(encoding="utf-8"), self.css)

    def test_check_catches_drift_and_writes_nothing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "obsidian-gtk.css"
            self.assertEqual(run("--check", "--out", str(out)).returncode, 1)
            self.assertFalse(out.exists())
            out.write_text(self.css.replace("0.88", "0.82", 1), encoding="utf-8")
            result = run("--check", "--out", str(out))
            self.assertEqual(result.returncode, 1)
            self.assertIn("drifts", result.stderr)
            self.assertIn("0.82", out.read_text(encoding="utf-8"))

    def test_check_catches_token_change(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self.export(tmp, "tokens/spacing.css", "--meter-h: 6px;", "--meter-h: 8px;")
            self.assertEqual(run("--check", "--obsidian", str(root), "--out", str(CSS)).returncode, 1)

    def test_every_finish_scopes_every_surface(self) -> None:
        for finish in FINISHES:
            for surface in SURFACES:
                self.assertIn(".obsidian-%s .%s" % (finish, surface), self.css)
                kind, look = surface.split("-")
                color = "obsidian_%s_glass_%s%s" % (finish, kind, "_solid" if look == "solid" else "")
                self.assertIn(color, self.colors)
                self.assertIn("@" + color, self.css)
        self.assertEqual(self.colors["obsidian_liquid_glass_bar"], "rgba(0, 0, 0, 0.76)")
        self.assertEqual(self.colors["obsidian_noir_glass_pane"], "rgba(8, 8, 10, 0.82)")
        self.assertEqual(self.colors["obsidian_graphite_glass_bar_solid"], "#17191e")

    def test_desktop_takes_mac_values(self) -> None:
        self.assertEqual(self.colors["obsidian_graphite_glass_bar"], "rgba(24, 25, 28, 0.88)")
        self.assertEqual(self.colors["obsidian_graphite_glass_pane"], "rgba(32, 33, 37, 0.88)")
        self.assertEqual(self.colors["obsidian_glass_muted_foreground_secondary"], "rgba(255, 255, 255, 0.72)")
        self.assertIn(".launcher {\n  border-radius: 26px;", self.css)
        self.assertIn(".launcher-row {\n  border-radius: 18px;", self.css)
        self.assertIn(".pill {\n  border-radius: 9999px;", self.css)
        self.assertIn("opacity: 0.45;", self.css)
        self.assertIn("progressbar.usage-bar.horizontal > trough > progress", self.css)

    def test_css_uses_only_gtk4_syntax(self) -> None:
        for banned in ("var(", "oklch(", "color-mix(", "calc(", "--", "grid", "rem;", "@media", "!important", "rgb("):
            self.assertNotIn(banned, self.css.replace("rgba(", ""), banned)
        for name, value in self.colors.items():
            self.assertRegex(value, COLOR, name)
            self.assertLessEqual(max(parse(value)[:3]), 255, name)
        used = set(re.findall(r"@(\w+)", re.sub(DEFINE, "", self.css))) - {"define"}
        self.assertEqual(used - set(self.colors), set())
        body = re.sub(r"/\*.*?\*/", "", self.css, flags=re.S)
        self.assertEqual(body.count("{"), body.count("}"))
        props = set(re.findall(r"^\s+([a-z-]+):", body, re.M))
        self.assertEqual(props - GTK_PROPERTIES, set())

    def test_text_pairs_meet_aa_on_every_finish(self) -> None:
        c = {name: parse(value) for name, value in self.colors.items()}
        white = (255, 255, 255, 1.0)
        for finish in FINISHES:
            f = lambda n: c["obsidian_%s_%s" % (finish, n)]
            ground = f("background")
            for tint in ("glass_bar", "glass_pane", "glass_sheet"):
                for ink in ("foreground_strong", "glass_muted_foreground_secondary",
                            "glass_muted_foreground_tertiary", "glass_destructive"):
                    self.assertGreaterEqual(ratio(c["obsidian_" + ink], ground, white, f(tint)), 4.5, (finish, tint, ink))
                self.assertGreaterEqual(ratio(c["obsidian_foreground_strong"], ground, white, f(tint),
                                              c["obsidian_glass_cursor"]), 4.5, (finish, tint, "cursor"))
            for solid in ("background", "glass_bar_solid", "glass_pane_solid", "surface_1"):
                for ink in ("foreground_strong", "foreground", "muted_foreground"):
                    self.assertGreaterEqual(ratio(c["obsidian_" + ink], ground, f(solid)), 4.5, (finish, solid, ink))
            self.assertGreaterEqual(ratio(c["obsidian_primary_foreground"], ground, c["obsidian_primary"]), 4.5)

    def rule_color(self, selector: str) -> str:
        for selectors, body in re.findall(r"([^{}]+)\{([^}]*)\}", self.css):
            if selector in [s.strip() for s in selectors.split(",")]:
                found = re.search(r"background-color: @(\w+);", body)
                if found:
                    return found.group(1)
        self.fail("no background-color for %s" % selector)

    def test_usage_fill_meets_3_to_1_over_its_trough(self) -> None:
        c = {name: parse(value) for name, value in self.colors.items()}
        white = (255, 255, 255, 1.0)
        fills = [self.rule_color("progressbar.usage-bar%s.horizontal > trough > progress" % state)
                 for state in ("", ".ok", ".warning", ".critical")]
        for finish in FINISHES:
            f = lambda n: c["obsidian_%s_%s" % (finish, n)]
            trough = c[self.rule_color(".obsidian-%s progressbar.usage-bar.horizontal > trough" % finish)]
            grounds = [(f(s),) for s in ("background", "surface_1", "glass_bar_solid", "glass_pane_solid")]
            grounds += [(white, f(t)) for t in ("glass_bar", "glass_pane", "glass_sheet")]
            for fill in fills:
                for layers in grounds:
                    self.assertGreaterEqual(ratio(c[fill], f("background"), *layers, trough), 3.0, (finish, fill, layers))

    def test_generator_stops_on_a_dim_usage_fill(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self.export(tmp, gen.SWIFT, "elevated: Color(.sRGB, red: 41 / 255.0, green: 41 / 255.0, blue: 41 / 255.0)",
                               "elevated: Color(.sRGB, red: 200 / 255.0, green: 200 / 255.0, blue: 200 / 255.0)")
            result = run("--obsidian", str(root), "--out", str(Path(tmp) / "out.css"))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("liquid", result.stderr)

    def test_focus_ring_only_on_the_focused_widget(self) -> None:
        self.assertIn("\n*:focus:focus-visible {", self.css)
        self.assertNotIn("\n*:focus-visible", self.css)

    def test_numbers_have_no_trailing_dot(self) -> None:
        self.assertEqual(gen.gtk_color((0, 0, 0, 0.0)), "rgba(0, 0, 0, 0)")
        self.assertEqual(gen.gtk_color((1, 2, 3, 1.0)), "#010203")
        swift = (OBSIDIAN / gen.SWIFT).read_text(encoding="utf-8")
        css = [(OBSIDIAN / name).read_text(encoding="utf-8") for name in gen.CSS_FILES]
        for value, shown in (("0.0", "0"), ("1.0", "1")):
            edited = swift.replace("opacityDisabled = Double(0.45)", "opacityDisabled = Double(%s)" % value)
            self.assertNotEqual(edited, swift)
            self.assertIn("opacity: %s;" % shown, gen.generate(edited, css))

    def test_generator_stops_on_a_failing_pair(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self.export(tmp, gen.SWIFT, "barTint: Color(.sRGB, red: 0 / 255.0, green: 0 / 255.0, blue: 0 / 255.0, opacity: 0.76)",
                               "barTint: Color(.sRGB, red: 0 / 255.0, green: 0 / 255.0, blue: 0 / 255.0, opacity: 0.2)")
            out = Path(tmp) / "out.css"
            result = run("--obsidian", str(root), "--out", str(out))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("liquid", result.stderr)
            self.assertFalse(out.exists())

    def test_rejects_unsupported_color_and_missing_role(self) -> None:
        swift = (OBSIDIAN / gen.SWIFT).read_text(encoding="utf-8")
        css = [(OBSIDIAN / name).read_text(encoding="utf-8") for name in gen.CSS_FILES]
        bad_css = [text.replace("--ring: rgb(244 245 247 / 0.55);", "--ring: oklch(0.8 0 0);") for text in css]
        self.assertNotEqual(bad_css, css)
        for swift_text, css_texts in ((swift, bad_css), (swift.replace("glassCursor", "glassCaret"), css),
                                      (re.sub(r"\s+sheetSolid: Color\(.*\),", "", swift), css)):
            with self.assertRaises(SystemExit):
                gen.generate(swift_text, css_texts)


if __name__ == "__main__":
    unittest.main()
