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
DIST = "dist/obsidian-tokens.css"
FINISHES = ("graphite", "liquid", "noir")
PUBLIC_INPUTS = (DIST,)
SURFACES = ("bar-tint", "pane-tint", "bar-solid", "pane-solid")
SHADOW_MAX = 0.28
# Properties GTK4's CSS parser accepts that this file may use.
GTK_PROPERTIES = {"background-color", "background-image", "border", "border-radius", "border-spacing", "box-shadow",
                  "color", "margin", "min-height", "min-width", "opacity", "outline", "outline-offset", "padding",
                  "font-family", "font-size", "font-weight", "letter-spacing", "font-feature-settings", "-gtk-icon-size"}
DEFINE = re.compile(r"^@define-color (\w+) (.+);$", re.M)
COLOR = re.compile(r"^(?:#[0-9a-f]{6}|rgba\((\d{1,3}), (\d{1,3}), (\d{1,3}), (0?\.\d+|1|0)\))$")
RULE = re.compile(r"([^{}]+)\{([^{}]*)\}")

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
    body = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    rules = [([s.strip() for s in sel.split(",")], dict(re.findall(r"^\s+(-?[a-z-]+): (.+);$", decls, re.M)))
             for sel, decls in RULE.findall(re.sub(DEFINE, "", body))]
    c = {name: parse(value) for name, value in colors.items()}

    def decl(self, selector: str, prop: str) -> str:
        for selectors, decls in self.rules:
            if selector in selectors and prop in decls:
                return decls[prop]
        self.fail("no %s for %s" % (prop, selector))

    def export(self, tmp: str, old: str, new: str) -> Path:
        """A copy of the public export with one replacement in the compiled tokens."""
        root = Path(tmp) / "obsidian"
        shutil.copytree(OBSIDIAN, root)
        path = root / DIST
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8")
        return root

    def dist(self) -> str:
        return (OBSIDIAN / DIST).read_text(encoding="utf-8")

    def test_committed_css_matches_generator(self) -> None:
        result = run("--check")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(gen.generate(self.dist()), self.css)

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
            drifted = self.css.replace("@obsidian_graphite_glass_bar;", "@obsidian_graphite_glass_pane;", 1)
            self.assertNotEqual(drifted, self.css)
            out.write_text(drifted, encoding="utf-8")
            result = run("--check", "--out", str(out))
            self.assertEqual(result.returncode, 1)
            self.assertIn("drifts", result.stderr)
            self.assertEqual(out.read_text(encoding="utf-8"), drifted)

    def test_check_catches_token_change(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self.export(tmp, "--meter-h: 6px;", "--meter-h: 8px;")
            self.assertEqual(run("--check", "--obsidian", str(root), "--out", str(CSS)).returncode, 1)

    def test_every_finish_scopes_every_surface(self) -> None:
        for finish in FINISHES:
            for surface in SURFACES:
                kind, look = surface.split("-")
                color = "obsidian_%s_glass_%s%s" % (finish, kind, "_solid" if look == "solid" else "")
                self.assertEqual(self.decl(".obsidian-%s .%s" % (finish, surface), "background-color"), "@" + color)
                self.assertIn(color, self.colors)
            self.assertEqual(self.decl(".obsidian-%s .sheet-solid" % finish, "background-color"),
                             "@obsidian_%s_glass_sheet_solid" % finish)
        self.assertNotIn("sheet-tint", self.css)
        self.assertNotIn("glass_sheet ", self.css)
        self.assertEqual(self.colors["obsidian_liquid_glass_bar"], "rgba(0, 0, 0, 0.76)")
        self.assertEqual(self.colors["obsidian_noir_glass_pane"], "rgba(8, 8, 10, 0.82)")
        self.assertEqual(self.colors["obsidian_liquid_glass_pane_solid"], "#1a1a1a")
        self.assertEqual(self.colors["obsidian_graphite_glass_bar_solid"], "#17191e")

    def test_web_scale_values(self) -> None:
        self.assertEqual(self.colors["obsidian_graphite_glass_bar"], "rgba(24, 25, 28, 0.82)")
        self.assertEqual(self.colors["obsidian_graphite_glass_pane"], "rgba(32, 33, 37, 0.86)")
        self.assertEqual(self.colors["obsidian_primary"], "#f4f5f7")
        for selector, radius in ((".keycap", "5px"), (".glass-row", "8px"), (".launcher-row", "8px"),
                                 ("button.primary", "8px"), (".bento-tile", "12px"), (".launcher", "26px"),
                                 (".island", "26px"), (".pill", "9999px")):
            self.assertEqual(self.decl(selector, "border-radius"), radius, selector)
        for finish in FINISHES:
            self.assertEqual(self.decl(".obsidian-%s .bento-tile" % finish, "background-color"),
                             "@obsidian_%s_surface_2" % finish)
        self.assertEqual(self.decl("button:disabled", "opacity"), "0.45")

    def test_typography_and_icons(self) -> None:
        for finish in FINISHES:
            self.assertEqual(self.decl(".obsidian-%s" % finish, "font-size"), "13px")
            self.assertFalse([d for sels, d in self.rules if ".obsidian-%s" % finish in sels and "font-family" in d],
                             "the finish root must inherit the system UI font")
        for size, px in (("xs", 11), ("sm", 12), ("base", 13), ("md", 14), ("lg", 16), ("xl", 18), ("2xl", 20), ("3xl", 24)):
            self.assertEqual(self.decl(".text-%s" % size, "font-size"), "%dpx" % px)
        for weight, value in (("regular", "400"), ("medium", "500"), ("semibold", "600"), ("bold", "700")):
            self.assertEqual(self.decl(".fw-%s" % weight, "font-weight"), value)
        self.assertEqual(self.decl(".tracking-tight", "letter-spacing"), "-0.018em")
        self.assertEqual(self.decl(".tracking-wide", "letter-spacing"), "0.06em")
        self.assertEqual(self.decl(".mono", "font-family"), "monospace")
        for selector in (".mono", ".numeric"):
            self.assertEqual(self.decl(selector, "font-feature-settings"), '"tnum" 1')
        for name, px in (("icon-size", 14), ("icon-size-lg", 16), ("icon-size-xl", 28)):
            self.assertEqual(self.decl("." + name, "-gtk-icon-size"), "%dpx" % px)

    def test_state_and_chrome_tokens(self) -> None:
        for name in ("selection", "hover_wash", "active_wash", "glass_muted_foreground",
                     *("%s_%s" % (hue, kind) for hue in ("green", "yellow", "red") for kind in ("dim", "border"))):
            self.assertIn("obsidian_" + name, self.colors)
        for finish in FINISHES:
            for name in ("edge_light", "edge_light_strong", "edge_light_modal"):
                self.assertIn("obsidian_%s_%s" % (finish, name), self.colors)
        self.assertEqual(self.colors["obsidian_liquid_edge_light_modal"], "rgba(255, 255, 255, 0.3)")
        self.assertEqual(self.decl("selection", "background-color"), "@obsidian_selection")
        self.assertEqual(self.decl(".solid-row:hover", "background-color"), "@obsidian_hover_wash")
        self.assertEqual(self.decl(".solid-row:active", "background-color"), "@obsidian_active_wash")
        self.assertEqual(self.decl(".solid-row:selected", "background-color"), "@obsidian_row_selected")
        self.assertEqual(self.decl(".glass-row:selected", "background-color"), "@obsidian_glass_cursor")
        self.assertEqual(self.decl(".glass-row", "color"), "@obsidian_glass_muted_foreground")
        for state, hue in (("ok", "green"), ("warning", "yellow"), ("critical", "red")):
            self.assertEqual(self.decl(".badge.%s" % state, "background-color"), "@obsidian_%s_dim" % hue)
            self.assertEqual(self.decl(".badge.%s" % state, "color"), "@obsidian_%s" % hue)

    def test_glass_drop_shadows_are_capped(self) -> None:
        for finish in FINISHES:
            for tint in ("bar-tint", "pane-tint"):
                self.assertIn("rgba(0, 0, 0, ", self.decl(".obsidian-%s .%s" % (finish, tint), "box-shadow"))
        shadows = [d["box-shadow"] for _, d in self.rules if "box-shadow" in d and not d["box-shadow"].startswith("inset")]
        self.assertTrue(shadows)
        for shadow in shadows:
            for alpha in re.findall(r"rgba\(\d+, \d+, \d+, ([0-9.]+)\)", shadow):
                self.assertLessEqual(float(alpha), SHADOW_MAX, shadow)

    def test_css_uses_only_gtk4_syntax(self) -> None:
        for banned in ("var(", "oklch(", "color-mix(", "calc(", "--", "grid", "@media", "!important", "rgb(",
                       "@keyframes", "backdrop-filter", "@obsidian_chart_3", "obsidian_chart_3"):
            self.assertNotIn(banned, self.css.replace("rgba(", ""), banned)
        self.assertNotRegex(self.css, r"\drem\b")
        for name, value in self.colors.items():
            self.assertRegex(value, COLOR, name)
            self.assertLessEqual(max(parse(value)[:3]), 255, name)
        used = set(re.findall(r"@(\w+)", re.sub(DEFINE, "", self.css))) - {"define"}
        self.assertEqual(used - set(self.colors), set())
        self.assertEqual(self.body.count("{"), self.body.count("}"))
        self.assertEqual(self.body.count("{"), len(self.rules), "a nested block")
        props = set(re.findall(r"^\s+(-?[a-z-]+):", self.body, re.M))
        self.assertEqual(props - GTK_PROPERTIES, set())

    def test_text_pairs_meet_aa_on_every_finish(self) -> None:
        c, white = self.c, (255, 255, 255, 1.0)
        for finish in FINISHES:
            f = lambda n: c["obsidian_%s_%s" % (finish, n)]
            ground = f("background")
            for tint in ("glass_bar", "glass_pane"):
                for ink in ("foreground_strong", "glass_muted_foreground", "glass_destructive"):
                    self.assertGreaterEqual(ratio(c["obsidian_" + ink], ground, white, f(tint)), 4.5, (finish, tint, ink))
                for ink, wash in (("glass_muted_foreground", "glass_hover"), ("foreground_strong", "glass_cursor"),
                                  ("foreground_strong", "glass_pressed"), ("glass_destructive", "glass_destructive_wash")):
                    self.assertGreaterEqual(ratio(c["obsidian_" + ink], ground, white, f(tint), c["obsidian_" + wash]),
                                            4.5, (finish, tint, ink, wash))
            for solid in ("background", "surface_1", "surface_2", "glass_bar_solid", "glass_pane_solid"):
                for ink in ("foreground_strong", "foreground", "muted_foreground"):
                    self.assertGreaterEqual(ratio(c["obsidian_" + ink], ground, f(solid)), 4.5, (finish, solid, ink))
            for solid in ("surface_1", "surface_2"):
                self.assertGreaterEqual(ratio(c["obsidian_foreground_strong"], ground, f(solid), c["obsidian_row_selected"]),
                                        4.5, (finish, solid, "row-selected"))
                for hue in ("green", "yellow", "red"):
                    self.assertGreaterEqual(ratio(c["obsidian_" + hue], ground, f(solid), c["obsidian_%s_dim" % hue]),
                                            4.5, (finish, solid, hue))
            self.assertGreaterEqual(ratio(c["obsidian_primary_foreground"], ground, c["obsidian_primary"]), 4.5)

    def test_usage_fill_meets_3_to_1_over_its_trough(self) -> None:
        c, white = self.c, (255, 255, 255, 1.0)
        fills = [self.decl("progressbar.usage-bar%s.horizontal > trough > progress" % state, "background-color")[1:]
                 for state in ("", ".ok", ".warning", ".critical")]
        for finish in FINISHES:
            f = lambda n: c["obsidian_%s_%s" % (finish, n)]
            trough = self.decl(".obsidian-%s progressbar.usage-bar.horizontal > trough" % finish, "background-color")
            self.assertEqual(trough, "@obsidian_%s_surface_4" % finish)
            grounds = [(f(s),) for s in ("background", "surface_1", "glass_bar_solid", "glass_pane_solid")]
            grounds += [(white, f(t)) for t in ("glass_bar", "glass_pane")]
            for fill in fills:
                for layers in grounds:
                    self.assertGreaterEqual(ratio(c[fill], f("background"), *layers, c[trough[1:]]), 3.0, (finish, fill, layers))

    def test_generator_stops_on_a_dim_usage_fill(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self.export(tmp, "--surface-4: #292929;", "--surface-4: #c8c8c8;")
            result = run("--obsidian", str(root), "--out", str(Path(tmp) / "out.css"))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("liquid", result.stderr)

    def test_focus_ring_only_on_the_focused_widget(self) -> None:
        self.assertEqual(self.decl("*:focus:focus-visible", "outline"), "2px solid @obsidian_ring")
        self.assertNotIn("\n*:focus-visible", self.css)

    def test_focus_ring_is_suppressed_on_search_input_and_rows(self) -> None:
        ring = self.body.index("*:focus:focus-visible")
        for selector in ("entry.ic-search > text:focus-visible", "entry.ic-search:focus-within",
                         "entry.ic-search:focus:focus-visible", "entry.ic-input > text:focus-visible",
                         "list.ic-launcher-list > row:focus-visible", "list.ic-launcher-list > row:focus"):
            self.assertEqual(self.decl(selector, "outline"), "none", selector)
            self.assertGreater(self.body.index(selector), ring, selector)
        self.assertEqual(self.decl("entry.ic-search:focus-within", "box-shadow"), "none")
        self.assertEqual(self.decl("entry.ic-search:focus-within", "border"), "none")
        self.assertEqual(self.decl("entry.ic-input:focus-within", "border"), "1px solid @obsidian_ring")

    def test_launcher_hierarchy_and_notch_surfaces(self) -> None:
        for selector in (".solid-row.cursor .text-secondary", ".solid-row.cursor .text-muted"):
            self.assertEqual(self.decl(selector, "color"), "@obsidian_glass_muted_foreground", selector)
        self.assertIn(("glass-muted-foreground", ("glass-pane-solid", "glass-cursor"), 4.5), gen.pairs())
        self.assertEqual(self.decl(".glass-row.cursor .text-secondary", "color"), "@obsidian_foreground_strong")
        self.assertEqual(self.decl(".launcher-icon-tile", "min-width"), "28px")
        self.assertEqual(self.decl(".launcher-icon-tile", "min-height"), "28px")
        self.assertEqual(self.decl(".launcher-icon-tile", "border-radius"), "7px")
        self.assertEqual(self.decl(".launcher-icon-tile", "background-color"), "@obsidian_hover_wash")
        for selector in (".island.top-notch", ".launcher.top-notch"):
            self.assertEqual(self.decl(selector, "border-radius"), "0 0 26px 26px", selector)
            self.assertEqual(self.decl(selector, "padding"), "32px 0 0 0", selector)
        self.assertEqual(self.decl(".pill.top-notch", "border-radius"), "0 0 14px 14px")
        self.assertGreater(self.body.index(".island.top-notch"), self.body.index("\n.island {"))
        self.assertGreater(self.body.index(".pill.top-notch"), self.body.index("\n.pill {"))

    def test_numbers_have_no_trailing_dot(self) -> None:
        self.assertEqual(gen.gtk_color((0, 0, 0, 0.0)), "rgba(0, 0, 0, 0)")
        self.assertEqual(gen.gtk_color((1, 2, 3, 1.0)), "#010203")
        dist = self.dist()
        for value, shown in (("0.0", "0"), ("1.0", "1")):
            edited = dist.replace("--opacity-disabled: 0.45;", "--opacity-disabled: %s;" % value)
            self.assertNotEqual(edited, dist)
            self.assertIn("opacity: %s;" % shown, gen.generate(edited))

    def test_generator_stops_on_a_failing_pair(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self.export(tmp, "--glass-bar: rgb(0 0 0 / 0.76);", "--glass-bar: rgb(0 0 0 / 0.20);")
            out = Path(tmp) / "out.css"
            result = run("--obsidian", str(root), "--out", str(out))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("liquid", result.stderr)
            self.assertFalse(out.exists())

    def test_rejects_unsupported_color_and_missing_role(self) -> None:
        dist = self.dist()
        for old, new in (("--ring: rgb(244 245 247 / 0.55);", "--ring: oklch(0.8 0 0);"),
                         ("--glass-cursor: rgb(255 255 255 / 0.16);", ""),
                         ('[data-obsidian-finish="noir"] {', '[data-obsidian-finish="velvet"] {')):
            self.assertIn(old, dist)
            with self.assertRaises(SystemExit):
                gen.generate(dist.replace(old, new, 1))


    def test_rust_tokens_and_envelope_resets(self) -> None:
        self.assertEqual(self.decl("window.ic-envelope", "background-color"), "transparent")
        self.assertEqual(self.decl("window.ic-envelope", "background-image"), "none")
        self.assertEqual(self.decl(".morphing", "box-shadow"), "none")
        self.assertEqual(self.decl(".cairo-renderer .pane-tint", "box-shadow"),
                         "0 8px 16px -6px rgba(0, 0, 0, 0.28), inset 0 1px 0 @obsidian_graphite_edge_light_strong")
        tokens_path = HERE.parent.parent / "crates" / "linux-ui" / "src" / "style_tokens.rs"
        self.assertTrue(tokens_path.exists())
        self.assertEqual(tokens_path.read_text(encoding="utf-8"), gen.generate_rust_tokens(self.dist()))
        with tempfile.TemporaryDirectory() as tmp:
            out_css = Path(tmp) / "out.css"
            out_rs = Path(tmp) / "tokens.rs"
            self.assertEqual(run("--out", str(out_css), "--tokens-out", str(out_rs)).returncode, 0)
            self.assertEqual(run("--check", "--out", str(out_css), "--tokens-out", str(out_rs)).returncode, 0)
            out_rs.write_text("// drifted\n", encoding="utf-8")
            self.assertEqual(run("--check", "--out", str(out_css), "--tokens-out", str(out_rs)).returncode, 1)

    def test_visual_qa_v1_through_v11_css_contract(self) -> None:
        # V1 + V14: primary CTA strips GTK Default:dark chrome, 28px total height (content-box)
        self.assertEqual(self.decl("button.primary", "background-image"), "none")
        self.assertEqual(self.decl("button.primary", "border"), "none")
        self.assertEqual(self.decl("button.primary", "box-shadow"), "none")
        self.assertEqual(self.decl("button.primary", "padding"), "0 12px")
        self.assertEqual(self.decl("button.primary", "min-height"), "28px")
        self.assertEqual(self.decl("button.primary:hover", "background-color"), "@obsidian_primary_pressed")
        # V2 + V12: solid-row.cursor uses glass-cursor (0.16 white) so secondary text stays >= 4.5:1
        self.assertEqual(self.decl(".solid-row.cursor", "background-color"), "@obsidian_glass_cursor")
        self.assertEqual(self.decl(".solid-row.destructive.cursor", "background-color"), "@obsidian_glass_destructive_wash")
        # V3: progressbar strips Default:dark blue border, gradient, and negative margin
        for sel in ("progressbar.usage-bar.horizontal > trough",
                    "progressbar.usage-bar.horizontal > trough > progress"):
            self.assertEqual(self.decl(sel, "border"), "none", sel)
            self.assertEqual(self.decl(sel, "background-image"), "none", sel)
            self.assertEqual(self.decl(sel, "box-shadow"), "none", sel)
            self.assertEqual(self.decl(sel, "padding"), "0", sel)
            self.assertEqual(self.decl(sel, "margin"), "0", sel)
        # V5: keycap chrome has surface fill, border, and min-height
        self.assertEqual(self.decl(".keycap", "background-color"), "@obsidian_active_wash")
        self.assertEqual(self.decl(".keycap", "min-height"), "20px")
        self.assertEqual(self.decl(".keycap", "min-width"), "22px")
        self.assertEqual(self.decl(".keycap", "padding"), "0 6px")
        for finish in FINISHES:
            self.assertEqual(self.decl(".obsidian-%s .keycap" % finish, "border"),
                             "1px solid @obsidian_%s_border" % finish)
        # V6: tint surfaces layer inset top-edge light with drop shadow
        for finish in FINISHES:
            self.assertIn("inset 0 1px 0 @obsidian_%s_edge_light" % finish,
                          self.decl(".obsidian-%s .bar-tint" % finish, "box-shadow"))
            self.assertIn("inset 0 1px 0 @obsidian_%s_edge_light_strong" % finish,
                          self.decl(".obsidian-%s .pane-tint" % finish, "box-shadow"))
        # V7 + V13 + V14: launcher list resets, 36px dense rows (28 + 4 + 4), placeholder opacity 1
        self.assertEqual(self.decl(".launcher-row", "padding"), "6px 10px")
        self.assertEqual(self.decl(".launcher-row", "min-height"), "36px")
        self.assertEqual(self.decl("list.ic-launcher-list > row", "padding"), "0")
        self.assertEqual(self.decl("list.ic-launcher-list > row", "margin"), "0")
        self.assertEqual(self.decl("entry.ic-search placeholder", "color"), "@obsidian_muted_foreground")
        self.assertEqual(self.decl("entry.ic-search placeholder", "opacity"), "0.78")
        # V8 + V15: elevated translucent bento tiles on both glass and solid panes + status dots
        for finish in FINISHES:
            self.assertEqual(self.decl(".obsidian-%s .pane-tint .bento-tile" % finish, "background-color"),
                             "@obsidian_hover_wash")
            self.assertEqual(self.decl(".obsidian-%s .pane-solid .bento-tile" % finish, "background-color"),
                             "@obsidian_hover_wash")
        self.assertEqual(self.decl(".status-dot", "min-width"), "7px")
        self.assertEqual(self.decl(".status-dot.warning", "background-color"), "@obsidian_yellow")
        # V10: bare pill min-height 24px vs active pill symmetric padding
        self.assertEqual(self.decl(".pill", "min-height"), "24px")
        self.assertEqual(self.decl(".pill.active", "min-height"), "32px")
        self.assertEqual(self.decl(".pill.active", "padding"), "4px 12px")
        # V11: overlay scrollbar, overshoot/undershoot, and search focus outline suppression
        self.assertEqual(self.decl("scrollbar > range > trough > slider", "min-width"), "4px")
        self.assertEqual(self.decl("overshoot", "background-image"), "none")
        self.assertEqual(self.decl("entry.ic-search:focus:focus-visible", "outline"), "none")

    def test_v12_solid_cursor_secondary_text_contrast_is_gated(self) -> None:
        # Must gate glass-muted-foreground over glass-pane-solid + glass-cursor at >= 4.5:1
        checked_pairs = gen.pairs()
        self.assertIn(("glass-muted-foreground", ("glass-pane-solid", "glass-cursor"), 4.5), checked_pairs)
        self.assertIn(("foreground-strong", ("glass-pane-solid", "glass-cursor"), 4.5), checked_pairs)
        with tempfile.TemporaryDirectory() as tmp:
            root = self.export(tmp, "--glass-cursor: rgb(255 255 255 / 0.16);", "--glass-cursor: rgb(255 255 255 / 0.37);")
            result = run("--obsidian", str(root), "--out", str(Path(tmp) / "out.css"))
            self.assertNotEqual(result.returncode, 0, "0.37 white cursor must fail AA for secondary text on solid pane")

    def test_l5b_round2_visual_tokens(self) -> None:
        for finish in FINISHES:
            self.assertEqual(
                self.decl(".obsidian-%s .pane-solid .bento-tile progressbar.usage-bar.horizontal > trough" % finish,
                          "background-color"),
                "@obsidian_%s_surface_1" % finish,
            )
            self.assertEqual(
                self.decl(".obsidian-%s .pane-tint .bento-tile progressbar.usage-bar.horizontal > trough" % finish,
                          "background-color"),
                "@obsidian_%s_surface_1" % finish,
            )
            self.assertEqual(
                self.decl(".obsidian-%s .pane-tint .bento-tile progressbar.usage-bar.horizontal > trough" % finish,
                          "border"),
                "1px solid @obsidian_%s_border_strong" % finish,
            )
            self.assertEqual(
                self.decl(".obsidian-%s .cursor .badge.ok" % finish, "background-color"),
                "@obsidian_%s_surface_1" % finish,
            )
            self.assertEqual(
                self.decl(".obsidian-%s popover > contents" % finish, "background-color"),
                "@obsidian_%s_surface_2" % finish,
            )
            self.assertEqual(
                self.decl(".obsidian-%s button.ic-chip" % finish, "border"),
                "1px solid @obsidian_%s_border_strong" % finish,
            )
        self.assertEqual(self.decl(".pane-tint .text-muted", "color"), "@obsidian_glass_muted_foreground")
        self.assertEqual(self.decl("entry.ic-input", "min-height"), "22px")
        self.assertEqual(self.decl("switch", "min-width"), "40px")
        self.assertEqual(self.decl("switch > slider", "margin"), "2px")
        self.assertEqual(self.decl(".badge", "background-color"), "@obsidian_active_wash")
        self.assertEqual(self.decl(".badge", "color"), "@obsidian_foreground_strong")
        self.assertNotIn(".pane-tint entry.ic-search placeholder", self.css)
        self.assertEqual(self.decl("entry.ic-input placeholder", "color"), "@obsidian_glass_muted_foreground")
        self.assertEqual(self.decl(".pane-tint entry.ic-input placeholder", "color"), "@obsidian_foreground_strong")
        self.assertEqual(self.decl(".obsidian-graphite .settings-flush", "border"), "none")


if __name__ == "__main__":
    unittest.main()
