#!/usr/bin/env python3
"""Generate design/gtk/obsidian-gtk.css (GTK4 CSS) from the public OBSIDIAN export in design/obsidian/.

    python3 design/gtk/generate-gtk-css.py           # write the CSS
    python3 design/gtk/generate-gtk-css.py --check   # exit 1 when the committed CSS drifts

Reads only dist/obsidian-tokens.css: its :root blocks are the graphite base, and the
[data-obsidian-finish="liquid"] and ["noir"] blocks override it. The values are the web scale.
The build stops when a declared text pair falls below 4.5:1 or a control pair below 3:1.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OBSIDIAN = HERE.parent / "obsidian"
DIST = "dist/obsidian-tokens.css"
OUT = HERE / "obsidian-gtk.css"
TOKENS_OUT = HERE.parent.parent / "crates" / "linux-ui" / "src" / "style_tokens.rs"
FINISHES = ("graphite", "liquid", "noir")
FINISH_COLORS = (
    "background", "surface-1", "surface-2", "surface-3", "surface-4", "border", "border-strong", "border-subtle",
    "edge-light", "edge-light-strong", "edge-light-modal", "glass-bar", "glass-pane",
    "glass-bar-solid", "glass-pane-solid", "glass-sheet-solid", "glass-edge", "glass-rule",
)
SHARED_COLORS = (
    "foreground-strong", "foreground", "muted-foreground", "foreground-disabled",
    "primary", "primary-foreground", "primary-pressed", "ring", "border-control", "row-selected",
    "selection", "hover-wash", "active-wash", "scrollbar-thumb", "glass-muted-foreground", "glass-destructive",
    "glass-hover", "glass-pressed", "glass-cursor", "glass-destructive-wash",
    "green", "green-dim", "green-border", "yellow", "yellow-dim", "yellow-border", "red", "red-dim", "red-border",
)
TEXT_SIZES = ("xs", "sm", "base", "md", "lg", "xl", "2xl", "3xl")
WEIGHTS = ("regular", "medium", "semibold", "bold")
TRACKING = ("tighter", "tight", "snug", "normal", "wide", "wider")
ICONS = ("icon-size", "icon-size-lg", "icon-size-xl")
DIMENSIONS = ("space-half", "space-1", "space-2", "space-3", "space-4", "space-5", "space-6", "space-7", "space-8",
              "radius-sm", "radius", "radius-lg", "radius-xl", "radius-island", "radius-pill",
              "control-h-sm", "control-h", "control-h-lg", "row-min", "row-min-dense", "target-min",
              "meter-h", "dot-size", *("text-" + s for s in TEXT_SIZES), *ICONS)
RUST_TOKENS = (
    "space-half", "space-1", "space-2", "space-3", "space-4", "space-5", "space-6", "space-7", "space-8",
    "radius-sm", "radius", "radius-lg", "radius-xl", "radius-pill", "radius-island",
    "control-h-sm", "control-h", "control-h-lg", "row-min", "row-min-dense", "target-min", "meter-h", "dot-size",
    "icon-size", "icon-size-lg", "icon-size-xl",
)
# Hyprland blurs layers with alpha above its ignore_alpha (0.3); a darker drop shadow halos.
SHADOW_MAX = 0.28
# The top bar strip a docked island keeps clear; crates/linux-ui/src/island/region.rs NOTCH_CLEARANCE.
NOTCH_CLEARANCE = 32
TEXT_MIN, CONTROL_MIN = 4.5, 3.0
HEX = re.compile(r"^#([0-9a-fA-F]{6})$")
RGB = re.compile(r"^rgb\((\d+) (\d+) (\d+)(?: / ([0-9.]+))?\)$")
EDGE = re.compile(r"^inset 0 1px 0 (rgb\(.+\))$")
SHADOW = re.compile(r"^((?:-?\d+(?:px)? ){4})(rgb\(.+\))$")
VAR = re.compile(r"^var\((--[\w-]+)\)$")
PX = re.compile(r"^(\d+)px$")
EM = re.compile(r"^-?\d*\.?\d+(?:em)?$")
NUMBER = re.compile(r"^\d*\.?\d+$")

Color = tuple[int, int, int, float]


class TokenError(SystemExit):
    def __init__(self, message: str) -> None:
        super().__init__("generate-gtk-css: " + message)


def read_dist(text: str) -> dict[str, dict[str, str]]:
    """finish -> `--name` -> raw value. Graphite is the :root blocks; a finish block overrides them."""
    base: dict[str, str] = {}
    presets: dict[str, dict[str, str]] = {}
    for selector, body in re.findall(r"([^{}]+)\{([^{}]*)\}", re.sub(r"/\*.*?\*/", "", text, flags=re.S)):
        decls = re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", body)
        selectors = [s.strip() for s in selector.split(",")]
        if ":root" in selectors:
            for name, raw in decls:
                base.setdefault(name, raw.strip())
        for finish in FINISHES[1:]:
            if '[data-obsidian-finish="%s"]' % finish in selectors:
                presets.setdefault(finish, {}).update((n, v.strip()) for n, v in decls)
    for finish in FINISHES[1:]:
        if finish not in presets:
            raise TokenError("%s has no %s finish block" % (DIST, finish))
    return {finish: {**base, **presets.get(finish, {})} for finish in FINISHES}


def value(table: dict[str, str], name: str, seen: tuple[str, ...] = ()) -> str:
    key = name if name.startswith("--") else "--" + name
    if key in seen or key not in table:
        raise TokenError("the export has no %s" % key)
    ref = VAR.match(table[key])
    return value(table, ref.group(1), seen + (key,)) if ref else table[key]


def checked(r: int, g: int, b: int, a: float, name: str) -> Color:
    if max(r, g, b) > 255 or not 0 <= a <= 1:
        raise TokenError("%s is out of range" % name)
    return r, g, b, a


def color(raw: str, name: str) -> Color:
    if m := EDGE.match(raw):
        raw = m.group(1)
    if m := HEX.match(raw):
        h = m.group(1)
        return int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 1.0
    if m := RGB.match(raw):
        return checked(int(m.group(1)), int(m.group(2)), int(m.group(3)), float(m.group(4) or 1), name)
    raise TokenError("%s is not a supported color: %r" % (name, raw))


def px(raw: str, name: str) -> int:
    if m := PX.match(raw):
        return int(m.group(1))
    raise TokenError("%s is not a px dimension: %r" % (name, raw))


def matching(pattern: re.Pattern, raw: str, name: str) -> str:
    if not pattern.match(raw):
        raise TokenError("%s has an unsupported value: %r" % (name, raw))
    return raw


def capped_shadow(raw: str, name: str) -> str:
    m = SHADOW.match(raw)
    if not m:
        raise TokenError("%s is not a single drop shadow: %r" % (name, raw))
    r, g, b, a = color(m.group(2), name)
    return "%s%s" % (m.group(1), gtk_color((r, g, b, min(a, SHADOW_MAX))))


def decimal(number: float, places: int) -> str:
    return ("%.*f" % (places, number)).rstrip("0").rstrip(".")


def gtk_color(c: Color) -> str:
    r, g, b, a = c
    return "#%02x%02x%02x" % (r, g, b) if a == 1 else "rgba(%d, %d, %d, %s)" % (r, g, b, decimal(a, 3))


def over(top: tuple, bottom: tuple) -> tuple:
    return tuple(t * top[3] + b * (1 - top[3]) for t, b in zip(top[:3], bottom[:3])) + (1.0,)


def luminance(c: tuple) -> float:
    lin = [v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in (x / 255 for x in c[:3])]
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def contrast(ink: tuple, layers: list[tuple], ground: tuple) -> float:
    bg = ground
    for layer in layers:
        bg = over(layer, bg)
    a, b = luminance(bg), luminance(over(ink, bg))
    return (max(a, b) + 0.05) / (min(a, b) + 0.05)


WHITE = (255, 255, 255, 1.0)


def pairs() -> list[tuple[str, tuple[str, ...], float]]:
    """(ink, layers over the finish's background, minimum). Glass sits over a white backdrop, its worst case."""
    solid = [(s,) for s in ("background", "surface-1", "surface-2", "surface-3", "glass-bar-solid", "glass-pane-solid")]
    glass = [("#white", t) for t in ("glass-bar", "glass-pane")]
    out = [(ink, bg, TEXT_MIN) for ink in ("foreground-strong", "foreground", "muted-foreground") for bg in solid]
    out += [(ink, bg, TEXT_MIN) for ink in ("foreground-strong", "glass-muted-foreground", "glass-destructive")
            for bg in glass]
    out += [(ink, (*bg, wash), TEXT_MIN) for bg in glass for ink, wash in (
        ("foreground-strong", "hover-wash"), ("glass-muted-foreground", "hover-wash"),
        ("glass-muted-foreground", "glass-hover"), ("foreground-strong", "glass-cursor"),
        ("foreground-strong", "glass-pressed"), ("glass-destructive", "glass-destructive-wash"))]
    # V12: entry.ic-input placeholder inside .bento-tile and neutral .badge inside .bento-tile on glass & solid.
    out += [("foreground-strong", ("#white", "glass-pane", "hover-wash", "hover-wash"), TEXT_MIN)]
    out += [("glass-muted-foreground", ("glass-pane-solid", "hover-wash", "hover-wash"), TEXT_MIN)]
    out += [("foreground-strong", ("#white", "glass-pane", "hover-wash", "active-wash"), TEXT_MIN)]
    out += [("foreground-strong", ("glass-pane-solid", "hover-wash", "active-wash"), TEXT_MIN)]
    out += [(ink, ("glass-pane-solid", wash), TEXT_MIN) for ink, wash in (
        ("foreground-strong", "glass-cursor"), ("foreground", "glass-cursor"),
        ("glass-muted-foreground", "glass-cursor"), ("glass-destructive", "glass-destructive-wash"),
        ("foreground-strong", "hover-wash"), ("foreground", "hover-wash"),
        ("muted-foreground", "hover-wash"))]
    out += [("foreground-strong", (bg, "row-selected"), TEXT_MIN) for bg in ("surface-1", "surface-2")]
    out += [(hue, (bg, hue + "-dim"), TEXT_MIN) for hue in ("green", "yellow", "red") for bg in ("surface-1", "surface-2")]
    out += [(hue, ("surface-1",), TEXT_MIN) for hue in ("green", "yellow", "red")]
    out += [("primary-foreground", (fill,), TEXT_MIN) for fill in ("primary", "primary-pressed")]
    out += [("ring", bg, CONTROL_MIN) for bg in solid]
    out += [(ink, bg, CONTROL_MIN) for ink in ("foreground-strong", "green", "yellow", "red") for bg in solid + glass]
    # The AI Usage fill against its opaque trough (surface-4) and recessed solid trough (surface-1).
    out += [(ink, (*bg, "surface-4"), CONTROL_MIN) for ink in ("foreground-strong", "green", "yellow", "red")
            for bg in solid + glass]
    out += [(ink, ("surface-1",), CONTROL_MIN) for ink in ("foreground-strong", "green", "yellow", "red")]
    return out


def check_contrast(finish: str, colors: dict[str, tuple]) -> None:
    for ink, layers, minimum in pairs():
        stack = [WHITE if layer == "#white" else colors[layer] for layer in layers]
        ratio = contrast(colors[ink], stack, colors["background"])
        if ratio < minimum:
            raise TokenError("%s: %s over %s is %.2f:1, needs %s:1" % (finish, ink, " and ".join(layers), ratio, minimum))
    # V1: recessed progressbar trough rim (border-strong) must remain visibly distinct over solid & glass tiles.
    for ground_name, stack in (
        ("solid-tile", [colors["glass-pane-solid"], colors["hover-wash"]]),
        ("glass-tile", [colors["glass-pane"], colors["hover-wash"]]),
    ):
        rim_ratio = contrast(colors["border-strong"], stack, colors["background"])
        if rim_ratio < 1.25:
            raise TokenError("%s: trough border-strong over %s is %.2f:1, needs 1.25:1" % (finish, ground_name, rim_ratio))


def scoped(finish: str, selector: str) -> str:
    parts = [".obsidian-%s %s" % (finish, s.strip()) for s in selector.split(",")]
    parts += [".obsidian-%s%s" % (finish, s.strip()) for s in selector.split(",") if s.strip().startswith(".")]
    if finish == FINISHES[0]:
        parts = [s.strip() for s in selector.split(",")] + parts
    return ",\n".join(parts)


def rule(selector: str, *decls: str) -> str:
    return "%s {\n%s\n}\n" % (selector, "\n".join("  %s;" % d for d in decls))


def generate(dist: str) -> str:
    tables = read_dist(dist)
    base = tables[FINISHES[0]]
    version = re.search(r"OBSIDIAN (\d+\.\d+\.\d+)", dist)
    if not version:
        raise TokenError("%s has no OBSIDIAN version stamp" % DIST)
    shared = {n: color(value(base, n), n) for n in SHARED_COLORS}
    dim = {n: px(value(base, n), n) for n in DIMENSIONS}
    disabled = float(matching(NUMBER, value(base, "opacity-disabled"), "opacity-disabled"))
    tnum = matching(re.compile(r'^"tnum" 1$'), value(base, "feature-numeric"), "feature-numeric")
    out = [
        "/* OBSIDIAN %s for GTK4. Generated by design/gtk/generate-gtk-css.py from\n"
        " * the public export in design/obsidian/; do not edit. Put one finish class\n"
        " * (.obsidian-graphite, .obsidian-liquid or .obsidian-noir) on the window;\n"
        " * graphite is the default. */\n" % version.group(1),
        "\n/* Shared inks, washes and state hues */\n",
    ]
    out += ["@define-color obsidian_%s %s;\n" % (n.replace("-", "_"), gtk_color(c)) for n, c in shared.items()]
    lifts = {}
    for finish in FINISHES:
        colors = {n: color(value(tables[finish], n), n) for n in FINISH_COLORS}
        check_contrast(finish, {**shared, **colors})
        lifts[finish] = {n: capped_shadow(value(tables[finish], n), n) for n in ("glass-lift-rest", "glass-lift-open")}
        out.append("\n/* Finish: %s */\n" % finish)
        out += ["@define-color obsidian_%s_%s %s;\n" % (finish, n.replace("-", "_"), gtk_color(c)) for n, c in colors.items()]
    out.append("\n/* Root window resets */\n")
    out.append(rule("window.ic-envelope", "background-color: transparent", "background-image: none",
                    "box-shadow: none", "border: none"))
    out.append(rule("window.ic-settings", "background-image: none", "box-shadow: none"))
    out.append("\n/* Type */\n")
    # No font-family: GTK inherits the desktop's UI font (gtk-font-name) instead of a missing web family.
    out.append(rule(",\n".join(".obsidian-" + f for f in FINISHES), "font-size: %dpx" % dim["text-base"]))
    for finish in FINISHES:
        c = lambda n, f=finish: "@obsidian_%s_%s" % (f, n.replace("-", "_"))
        out.append("\n/* Surfaces: %s */\n" % finish)
        out.append(rule(scoped(finish, ".canvas"), "background-color: %s" % c("background"), "color: @obsidian_foreground"))
        for kind, lift, edge in (("bar", "glass-lift-rest", "edge-light"), ("pane", "glass-lift-open", "edge-light-strong")):
            out.append(rule(scoped(finish, ".%s-tint" % kind), "background-color: %s" % c("glass-" + kind),
                            "border: 1px solid %s" % c("glass-edge"),
                            "box-shadow: %s, inset 0 1px 0 %s" % (lifts[finish][lift], c(edge)),
                            "color: @obsidian_foreground_strong"))
        for kind, edge in (("bar", "edge-light"), ("pane", "edge-light-strong"), ("sheet", "edge-light-modal")):
            out.append(rule(scoped(finish, ".%s-solid" % kind), "background-color: %s" % c("glass-%s-solid" % kind),
                            "border: 1px solid %s" % c("border"), "box-shadow: inset 0 1px 0 %s" % c(edge),
                            "color: @obsidian_foreground_strong"))
        out.append(rule(scoped(finish, ".bento-tile"), "background-color: %s" % c("surface-2"),
                        "border: 1px solid %s" % c("border"), "box-shadow: inset 0 1px 0 %s" % c("edge-light")))
        out.append(rule(
            ".obsidian-%s .pane-tint .bento-tile,\n.obsidian-%s.pane-tint .bento-tile,\n"
            ".obsidian-%s .pane-solid .bento-tile,\n.obsidian-%s.pane-solid .bento-tile"
            % (finish, finish, finish, finish),
            "background-color: @obsidian_hover_wash", "border: 1px solid %s" % c("border"),
            "box-shadow: inset 0 1px 0 %s" % c("edge-light")))
        out.append(rule(scoped(finish, ".keycap"), "border: 1px solid %s" % c("border")))
        out.append(rule(scoped(finish, ".badge"), "border: 1px solid %s" % c("border-strong")))
        out.append(rule(scoped(finish, "separator"), "background-color: %s" % c("glass-rule"), "min-width: 1px", "min-height: 1px"))
        out.append(rule(scoped(finish, "progressbar.usage-bar.horizontal > trough"), "background-color: %s" % c("surface-4")))
        out.append(rule(
            ".obsidian-%s .pane-solid progressbar.usage-bar.horizontal > trough,\n"
            ".obsidian-%s.pane-solid progressbar.usage-bar.horizontal > trough,\n"
            ".obsidian-%s .pane-solid .bento-tile progressbar.usage-bar.horizontal > trough,\n"
            ".obsidian-%s.pane-solid .bento-tile progressbar.usage-bar.horizontal > trough,\n"
            ".obsidian-%s .pane-tint progressbar.usage-bar.horizontal > trough,\n"
            ".obsidian-%s.pane-tint progressbar.usage-bar.horizontal > trough,\n"
            ".obsidian-%s .pane-tint .bento-tile progressbar.usage-bar.horizontal > trough,\n"
            ".obsidian-%s.pane-tint .bento-tile progressbar.usage-bar.horizontal > trough"
            % ((finish,) * 8),
            "background-color: %s" % c("surface-1"),
            "border: 1px solid %s" % c("border-strong")))
        out.append(rule(scoped(finish, "popover > contents"), "background-color: %s" % c("surface-2"),
                        "border: 1px solid %s" % c("border-strong"),
                        "border-radius: %dpx" % dim["radius-lg"],
                        "box-shadow: %s, inset 0 1px 0 %s" % (lifts[finish]["glass-lift-open"], c("edge-light-modal")),
                        "color: @obsidian_foreground_strong", "padding: 4px"))
        out.append(rule(scoped(finish, "button.ic-chip"), "border: 1px solid %s" % c("border-strong")))
        out.append(rule(scoped(finish, "button.ic-tone"), "border: 1px solid %s" % c("border-strong")))
        out.append(rule(scoped(finish, "entry.ic-input"), "border: 1px solid %s" % c("border-strong")))
        out.append(rule(scoped(finish, "dropdown > button"), "border: 1px solid %s" % c("border-strong")))
        out.append(rule(scoped(finish, "switch"), "background-color: %s" % c("surface-4"),
                        "border: 1px solid %s" % c("border-strong")))
        out.append(rule(scoped(finish, "scale > trough"), "background-color: %s" % c("surface-4")))
        out.append(rule(scoped(finish, ".ic-swatch"), "border: 1px solid %s" % c("border-strong")))
    out.append("\n/* Text */\n")
    for cls, ink in (("text-strong", "foreground_strong"), ("text", "foreground"), ("text-muted", "muted_foreground"),
                     ("text-secondary", "glass_muted_foreground"), ("text-destructive", "glass_destructive")):
        out.append(rule(".%s" % cls, "color: @obsidian_%s" % ink))
    out.append(rule(".pane-tint .text-muted,\n.bar-tint .text-muted", "color: @obsidian_glass_muted_foreground"))
    # Muted ink stays subordinate on a solid cursor row (gated by V12); over glass and a white backdrop
    # it drops below 4.5:1, so a glass cursor row lifts it to the strong ink.
    out.append(rule(".glass-row.cursor .text-secondary,\n.glass-row.cursor .text-muted", "color: @obsidian_foreground_strong"))
    out.append(rule(".solid-row.cursor .text-secondary,\n.solid-row.cursor .text-muted",
                    "color: @obsidian_glass_muted_foreground"))
    for size in TEXT_SIZES:
        out.append(rule(".text-%s" % size, "font-size: %dpx" % dim["text-" + size]))
    for weight in WEIGHTS:
        out.append(rule(".fw-%s" % weight, "font-weight: %s" % matching(NUMBER, value(base, "fw-" + weight), weight)))
    for step in TRACKING:
        out.append(rule(".tracking-%s" % step, "letter-spacing: %s" % matching(EM, value(base, "tracking-" + step), step)))
    out.append(rule(".mono", "font-family: monospace", "font-feature-settings: %s" % tnum))
    out.append(rule(".numeric", "font-feature-settings: %s" % tnum))
    out.append(rule("selection", "background-color: @obsidian_selection"))
    out.append("\n/* Icons */\n")
    for name in ICONS:
        out.append(rule("." + name, "-gtk-icon-size: %dpx" % dim[name]))
    out.append("\n/* Rows on glass */\n")
    out.append(rule(".glass-row", "border-radius: %dpx" % dim["radius"], "color: @obsidian_glass_muted_foreground"))
    out.append(rule(".glass-row:hover", "background-color: @obsidian_glass_hover"))
    out.append(rule(".glass-row:active", "background-color: @obsidian_glass_pressed", "color: @obsidian_foreground_strong"))
    out.append(rule(".glass-row:selected,\n.glass-row.cursor", "background-color: @obsidian_glass_cursor",
                    "color: @obsidian_foreground_strong"))
    out.append(rule(".glass-row.destructive:selected,\n.glass-row.destructive.cursor",
                    "background-color: @obsidian_glass_destructive_wash", "color: @obsidian_glass_destructive"))
    out.append("\n/* Rows on solid surfaces */\n")
    out.append(rule(".solid-row", "border-radius: %dpx" % dim["radius"]))
    out.append(rule(".solid-row:hover", "background-color: @obsidian_hover_wash"))
    out.append(rule(".solid-row:active", "background-color: @obsidian_active_wash"))
    out.append(rule(".solid-row:selected", "background-color: @obsidian_row_selected",
                    "color: @obsidian_foreground_strong"))
    out.append(rule(".pane-solid .solid-row:selected", "background-color: @obsidian_glass_cursor",
                    "color: @obsidian_foreground_strong"))
    out.append(rule(".solid-row.cursor", "background-color: @obsidian_glass_cursor",
                    "color: @obsidian_foreground_strong"))
    out.append(rule(".solid-row.destructive:selected",
                    "background-color: @obsidian_red_dim", "color: @obsidian_red"))
    out.append(rule(".solid-row.destructive.cursor",
                    "background-color: @obsidian_glass_destructive_wash", "color: @obsidian_glass_destructive"))
    out.append("\n/* Badges and status dots */\n")
    out.append(rule(".badge", "background-color: @obsidian_active_wash", "color: @obsidian_foreground_strong",
                    "border-radius: %dpx" % dim["radius-pill"],
                    "padding: %dpx 7px" % dim["space-half"]))
    for state, hue in (("ok", "green"), ("warning", "yellow"), ("critical", "red")):
        out.append(rule(".badge.%s" % state, "background-color: @obsidian_%s_dim" % hue,
                        "border: 1px solid @obsidian_%s_border" % hue, "color: @obsidian_%s" % hue))
    for finish in FINISHES:
        c = lambda n, f=finish: "@obsidian_%s_%s" % (f, n.replace("-", "_"))
        for state, hue in (("ok", "green"), ("warning", "yellow"), ("critical", "red")):
            out.append(rule(scoped(finish, ".cursor .badge.%s" % state),
                            "background-color: %s" % c("surface-1"),
                            "border: 1px solid @obsidian_%s_border" % hue,
                            "color: @obsidian_%s" % hue))
    out.append(rule(".status-dot", "min-width: %dpx" % dim["dot-size"], "min-height: %dpx" % dim["dot-size"],
                    "border-radius: %dpx" % dim["radius-pill"], "background-color: @obsidian_foreground"))
    for state, hue in (("ok", "green"), ("warning", "yellow"), ("critical", "red")):
        out.append(rule(".status-dot.%s" % state, "background-color: @obsidian_%s" % hue))
    out.append("\n/* Shapes and spacing */\n")
    out.append(rule(".pill", "border-radius: %dpx" % dim["radius-pill"],
                    "padding: 0", "min-height: %dpx" % dim["target-min"]))
    out.append(rule(".pill.active", "padding: %dpx %dpx" % (dim["space-1"], dim["space-3"]),
                    "min-height: %dpx" % dim["control-h"]))
    out.append(rule(".island", "border-radius: %dpx" % dim["radius-island"]))
    out.append(rule(".bento", "border-spacing: 0", "padding: 0"))
    out.append(rule(".bento-tile", "border-radius: %dpx" % dim["radius-lg"], "padding: %dpx" % dim["space-3"]))
    out.append(rule(".launcher", "border-radius: %dpx" % dim["radius-island"], "padding: 0",
                    "border-spacing: 0"))
    out.append(rule(".launcher-row", "border-radius: %dpx" % dim["radius"], "padding: 6px 10px", "min-height: 36px"))
    out.append(rule(".launcher-icon-tile", "min-width: 28px", "min-height: 28px", "border-radius: 7px",
                    "background-color: @obsidian_hover_wash"))
    out.append(rule(".keycap", "background-color: @obsidian_active_wash",
                    "border-radius: 5px", "padding: 0 6px", "min-width: 22px", "min-height: 20px"))
    out.append(rule(".island.top-notch,\n.launcher.top-notch", "border-radius: 0 0 %dpx %dpx" % ((dim["radius-island"],) * 2),
                    "padding: %dpx 0 0 0" % NOTCH_CLEARANCE))
    out.append(rule(".pill.top-notch", "border-radius: 0 0 14px 14px"))
    out.append("\n/* AI Usage bar */\n")
    out.append(rule("progressbar.usage-bar.horizontal > trough", "min-height: %dpx" % dim["meter-h"],
                    "border-radius: %dpx" % dim["radius-pill"], "border: none", "background-image: none",
                    "box-shadow: none", "padding: 0", "margin: 0"))
    out.append(rule("progressbar.usage-bar.horizontal > trough > progress", "min-height: %dpx" % dim["meter-h"],
                    "border-radius: %dpx" % dim["radius-pill"], "border: none", "background-image: none",
                    "box-shadow: none", "padding: 0", "margin: 0", "background-color: @obsidian_foreground_strong"))
    for state, hue in (("ok", "green"), ("warning", "yellow"), ("critical", "red")):
        out.append(rule("progressbar.usage-bar.%s.horizontal > trough > progress" % state, "background-color: @obsidian_%s" % hue))
    out.append("\n/* Cairo settled shadow cap and morph reset */\n")
    out.append(rule(".cairo-renderer .bar-tint,\n.cairo-renderer.bar-tint",
                    "box-shadow: 0 4px 12px -4px rgba(0, 0, 0, 0.28), inset 0 1px 0 @obsidian_graphite_edge_light"))
    out.append(rule(".cairo-renderer .pane-tint,\n.cairo-renderer.pane-tint",
                    "box-shadow: 0 8px 16px -6px rgba(0, 0, 0, 0.28), inset 0 1px 0 @obsidian_graphite_edge_light_strong"))
    for finish in FINISHES:
        c = lambda n, f=finish: "@obsidian_%s_%s" % (f, n.replace("-", "_"))
        out.append(rule(
            ".cairo-renderer .obsidian-%s .bar-tint,\n.cairo-renderer .obsidian-%s.bar-tint" % (finish, finish),
            "box-shadow: 0 4px 12px -4px rgba(0, 0, 0, 0.28), inset 0 1px 0 %s" % c("edge-light"),
        ))
        out.append(rule(
            ".cairo-renderer .obsidian-%s .pane-tint,\n.cairo-renderer .obsidian-%s.pane-tint" % (finish, finish),
            "box-shadow: 0 8px 16px -6px rgba(0, 0, 0, 0.28), inset 0 1px 0 %s" % c("edge-light-strong"),
        ))
    out.append(rule(".morphing,\n.obsidian-graphite .morphing,\n.obsidian-liquid .morphing,\n.obsidian-noir .morphing",
                    "box-shadow: none"))
    out.append("\n/* Controls */\n")
    out.append(rule("entry.ic-search", "background-color: transparent", "background-image: none",
                    "border: none", "box-shadow: none", "color: @obsidian_foreground_strong",
                    "min-height: %dpx" % dim["control-h-lg"], "padding: 0"))
    out.append(rule("entry.ic-search placeholder,\nentry.ic-search > text > placeholder",
                    "color: @obsidian_muted_foreground", "opacity: 0.78"))
    out.append(rule("list.ic-launcher-list,\nlist.launcher", "background-color: transparent",
                    "background-image: none", "border: none", "box-shadow: none", "padding: 0"))
    out.append(rule("list.ic-launcher-list > row,\nlist.launcher > row", "background-color: transparent",
                    "background-image: none", "border: none", "box-shadow: none", "padding: 0", "margin: 0"))
    out.append(rule("scrollbar,\nscrollbar > range > trough", "background-color: transparent",
                    "background-image: none", "border: none", "box-shadow: none", "padding: 2px"))
    out.append(rule("scrollbar > range > trough > slider", "background-color: @obsidian_scrollbar_thumb",
                    "background-image: none", "border: none", "box-shadow: none",
                    "border-radius: %dpx" % dim["radius-pill"], "min-width: 4px", "min-height: 24px"))
    out.append(rule("overshoot,\nundershoot", "background-color: transparent", "background-image: none",
                    "border: none", "box-shadow: none"))
    out.append(rule("button.ic-ghost", "background-color: transparent", "background-image: none",
                    "border: none", "box-shadow: none", "color: @obsidian_foreground",
                    "border-radius: %dpx" % dim["radius"], "padding: %dpx %dpx" % (dim["space-1"], dim["space-2"])))
    out.append(rule("button.ic-ghost:hover", "background-color: @obsidian_glass_hover",
                    "color: @obsidian_foreground_strong"))
    out.append(rule("button.ic-ghost:active", "background-color: @obsidian_glass_pressed",
                    "color: @obsidian_foreground_strong"))
    out.append(rule("button.primary", "background-color: @obsidian_primary", "background-image: none",
                    "border: none", "box-shadow: none", "color: @obsidian_primary_foreground",
                    "border-radius: %dpx" % dim["radius"],
                    "padding: 0 %dpx" % dim["space-3"],
                    "min-height: %dpx" % dim["control-h-sm"], "font-weight: 600"))
    out.append(rule("button.primary:hover", "background-color: @obsidian_primary_pressed"))
    out.append(rule("button.primary:active", "background-color: @obsidian_primary_pressed"))
    out.append(rule("button.ic-chip", "background-color: @obsidian_hover_wash", "background-image: none",
                    "box-shadow: none", "color: @obsidian_foreground",
                    "border-radius: %dpx" % dim["radius-pill"],
                    "padding: 2px 10px", "min-height: 22px"))
    out.append(rule("button.ic-chip:hover", "background-color: @obsidian_glass_hover",
                    "color: @obsidian_foreground_strong"))
    out.append(rule("button.ic-chip.active", "background-color: @obsidian_glass_cursor",
                    "border: 1px solid @obsidian_border_control", "color: @obsidian_foreground_strong"))
    out.append(rule("button.ic-tone", "background-color: @obsidian_hover_wash", "background-image: none",
                    "box-shadow: none", "border-radius: %dpx" % dim["radius-pill"],
                    "padding: 0", "min-width: 22px", "min-height: 22px"))
    out.append(rule("button.ic-tone:hover", "background-color: @obsidian_glass_hover"))
    out.append(rule("button.ic-tone.active", "background-color: @obsidian_glass_cursor",
                    "border: 2px solid @obsidian_foreground_strong"))
    out.append(rule("button.ic-destructive", "background-color: @obsidian_red_dim", "background-image: none",
                    "border: 1px solid @obsidian_red_border", "box-shadow: none",
                    "color: @obsidian_red", "border-radius: %dpx" % dim["radius"],
                    "padding: 0 %dpx" % dim["space-3"], "min-height: 26px", "font-weight: 600"))
    out.append(rule("button.ic-destructive:hover", "background-color: @obsidian_glass_destructive_wash",
                    "color: @obsidian_glass_destructive"))
    out.append(rule("entry.ic-input", "background-color: @obsidian_hover_wash", "background-image: none",
                    "box-shadow: none", "border-radius: %dpx" % dim["radius"],
                    "color: @obsidian_foreground_strong", "min-height: 22px", "padding: 2px 10px"))
    out.append(rule("entry.ic-input:focus-within", "border: 1px solid @obsidian_ring"))
    out.append(rule("entry.ic-input placeholder,\nentry.ic-input > text > placeholder",
                    "color: @obsidian_glass_muted_foreground", "opacity: 1"))
    out.append(rule(".pane-tint entry.ic-input placeholder,\n.pane-tint entry.ic-input > text > placeholder",
                    "color: @obsidian_foreground_strong", "opacity: 1"))
    out.append(rule("dropdown > button", "background-color: @obsidian_hover_wash", "background-image: none",
                    "box-shadow: none", "border-radius: %dpx" % dim["radius"],
                    "color: @obsidian_foreground_strong", "min-height: 22px", "padding: 2px 10px"))
    out.append(rule("dropdown > button:hover", "background-color: @obsidian_glass_hover"))
    out.append(rule("popover.menu modelbutton", "border-radius: %dpx" % dim["radius"],
                    "color: @obsidian_foreground", "padding: 4px 10px", "min-height: 24px"))
    out.append(rule("popover.menu modelbutton:hover,\npopover.menu modelbutton:selected",
                    "background-color: @obsidian_glass_cursor", "color: @obsidian_foreground_strong"))
    out.append(rule("flowboxchild", "background-color: transparent", "background-image: none",
                    "border: none", "box-shadow: none", "border-radius: %dpx" % dim["radius"],
                    "padding: 0", "margin: 0"))
    out.append(rule("flowboxchild:selected", "background-color: @obsidian_glass_cursor",
                    "color: @obsidian_foreground_strong"))
    out.append(rule("switch", "background-image: none", "box-shadow: none",
                    "border-radius: %dpx" % dim["radius-pill"],
                    "min-width: 40px", "min-height: 20px", "padding: 0"))
    out.append(rule("switch:checked", "background-color: @obsidian_primary", "border: 1px solid @obsidian_primary"))
    out.append(rule("switch > slider", "background-color: @obsidian_foreground_strong", "background-image: none",
                    "border: none", "box-shadow: none", "border-radius: %dpx" % dim["radius-pill"],
                    "min-width: 16px", "min-height: 16px", "margin: 2px"))
    out.append(rule("switch:checked > slider", "background-color: @obsidian_primary_foreground"))
    out.append(rule("scale > trough", "background-image: none",
                    "border: none", "box-shadow: none", "border-radius: %dpx" % dim["radius-pill"], "min-height: 6px"))
    out.append(rule("scale > trough > highlight", "background-color: @obsidian_foreground_strong", "background-image: none",
                    "border: none", "box-shadow: none", "border-radius: %dpx" % dim["radius-pill"], "min-height: 6px"))
    out.append(rule("scale > trough > slider", "background-color: @obsidian_primary", "background-image: none",
                    "border: none", "box-shadow: none", "border-radius: %dpx" % dim["radius-pill"],
                    "min-width: 14px", "min-height: 14px"))
    out.append(rule(".emoji-cell", "border-radius: %dpx" % dim["radius"], "padding: 0",
                    "min-width: 46px", "min-height: 46px", "font-size: 18px"))
    out.append(rule(".ic-swatch", "border-radius: %dpx" % dim["radius-sm"],
                    "min-width: 16px", "min-height: 16px"))
    out.append(rule(
        ".settings-flush,\n.obsidian-graphite .settings-flush,\n"
        ".obsidian-liquid .settings-flush,\n.obsidian-noir .settings-flush",
        "border: none", "border-radius: 0"))
    out.append(rule(".pill.pill-dim", "opacity: 0.45"))
    out.append(rule("button:disabled,\nentry:disabled,\nswitch:disabled,\ncheckbutton:disabled,\nscale:disabled,\nprogressbar:disabled",
                    "opacity: %s" % decimal(disabled, 2)))
    # GTK4 sets :focus-visible on every ancestor of the focused widget too.
    out.append(rule("*:focus:focus-visible", "outline: 2px solid @obsidian_ring", "outline-offset: 1px"))
    search = ("", ":focus", ":focus-within", ":focus-visible", ":focus:focus-visible")
    text = ("", ":focus", ":focus-visible", ":focus:focus-visible")
    out.append(rule(",\n".join(["entry.ic-search" + s for s in search] + ["entry.ic-search > text" + s for s in text]),
                    "outline: none", "box-shadow: none", "border: none"))
    out.append(rule(",\n".join(["entry.ic-input:focus-within"] + ["entry.ic-input > text" + s for s in text]),
                    "outline: none"))
    out.append(rule("list.ic-launcher-list > row:focus,\nlist.ic-launcher-list > row:focus-visible", "outline: none"))
    return "".join(out)


def generate_rust_tokens(dist: str) -> str:
    tables = read_dist(dist)
    base = tables[FINISHES[0]]
    version = re.search(r"OBSIDIAN (\d+\.\d+\.\d+)", dist)
    if not version:
        raise TokenError("%s has no OBSIDIAN version stamp" % DIST)
    dim = {n: px(value(base, n), n) for n in RUST_TOKENS}
    lines = [
        "// Generated by design/gtk/generate-gtk-css.py from OBSIDIAN %s; do not edit.\n" % version.group(1),
        "#![allow(dead_code)]\n\n",
    ]
    for name in RUST_TOKENS:
        const_name = name.upper().replace("-", "_")
        lines.append("pub const %s: i32 = %d;\n" % (const_name, dim[name]))
    return "".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="exit 1 when the output file differs")
    parser.add_argument("--obsidian", type=Path, default=OBSIDIAN, help="the exported design/obsidian folder")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--tokens-out", type=Path, default=None,
                        help="generated Rust scalar tokens path (defaults to crates/linux-ui/src/style_tokens.rs when --out is default)")
    args = parser.parse_args(argv)
    tokens_out = args.tokens_out if args.tokens_out is not None else (TOKENS_OUT if args.out == OUT else None)
    try:
        dist = (args.obsidian / DIST).read_text(encoding="utf-8")
    except OSError as err:
        raise TokenError("cannot read the export: %s" % err)
    css = generate(dist)
    rust_tokens = generate_rust_tokens(dist) if tokens_out is not None else None
    if args.check:
        current = args.out.read_text(encoding="utf-8") if args.out.exists() else None
        if current != css:
            print("generate-gtk-css: %s drifts from design/obsidian; run design/gtk/generate-gtk-css.py" % args.out.name,
                  file=sys.stderr)
            return 1
        if tokens_out is not None:
            current_tokens = tokens_out.read_text(encoding="utf-8") if tokens_out.exists() else None
            if current_tokens != rust_tokens:
                print("generate-gtk-css: %s drifts from design/obsidian; run design/gtk/generate-gtk-css.py" % tokens_out.name,
                      file=sys.stderr)
                return 1
        return 0
    args.out.write_text(css, encoding="utf-8")
    if tokens_out is not None and rust_tokens is not None:
        tokens_out.parent.mkdir(parents=True, exist_ok=True)
        tokens_out.write_text(rust_tokens, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
