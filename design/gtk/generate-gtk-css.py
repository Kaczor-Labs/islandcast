#!/usr/bin/env python3
"""Generate design/gtk/obsidian-gtk.css (GTK4 CSS) from the public OBSIDIAN export in design/obsidian/.

    python3 design/gtk/generate-gtk-css.py           # write the CSS
    python3 design/gtk/generate-gtk-css.py --check   # exit 1 when the committed CSS drifts

Finish colors, inks, radii and spacing come from swift/ObsidianTokens.swift, so the desktop takes the
Mac's values. The few roles that file lacks come from the graphite base block of tokens/*.css.
The build stops when a declared text pair falls below 4.5:1 or a control pair below 3:1.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OBSIDIAN = HERE.parent / "obsidian"
SWIFT = "swift/ObsidianTokens.swift"
CSS_FILES = ("tokens/palette.css", "tokens/theme.css", "tokens/spacing.css")
OUT = HERE / "obsidian-gtk.css"
FINISHES = ("graphite", "liquid", "noir")
# GTK name -> FinishTokens field.
FINISH_COLORS = {
    "background": "canvas", "surface-1": "card", "surface-2": "cardLow", "surface-3": "popover",
    "surface-4": "elevated", "border": "border", "border-strong": "borderStrong", "border-subtle": "borderSubtle",
    "edge-light": "edgeLight", "glass-bar": "barTint", "glass-pane": "paneTint", "glass-sheet": "sheetTint",
    "glass-bar-solid": "barSolid", "glass-pane-solid": "paneSolid", "glass-sheet-solid": "sheetSolid",
    "glass-edge": "glassEdge", "glass-rule": "glassRule",
}
# GTK name -> `Enum.member` in the Swift file, or `--css-variable` in the graphite base.
SHARED_COLORS = {
    "foreground-strong": "Ink.foregroundStrong", "foreground": "Ink.foreground",
    "muted-foreground": "Ink.mutedForeground", "foreground-disabled": "--foreground-disabled",
    "primary": "Ink.primary", "primary-foreground": "--primary-foreground", "primary-pressed": "--primary-pressed",
    "ring": "--ring", "border-control": "--border-control", "row-selected": "Ink.rowSelected",
    "glass-muted-foreground-secondary": "Ink.glassMutedForegroundSecondary",
    "glass-muted-foreground-tertiary": "Ink.glassMutedForegroundTertiary", "glass-destructive": "Ink.glassDestructive",
    "glass-hover": "Ink.glassHover", "glass-pressed": "Ink.glassPressed", "glass-cursor": "Ink.glassCursor",
    "glass-destructive-wash": "Ink.glassDestructiveWash",
    "green": "Palette.greenBright", "yellow": "Palette.amberBright", "red": "Palette.redBright",
}
DIMENSIONS = {
    "space-half": "--space-half", "space-1": "Spacing.space1", "space-2": "Spacing.space2",
    "space-3": "Spacing.space3", "space-4": "Spacing.space4", "radius-sm": "Spacing.radiusSm",
    "radius": "Spacing.radius", "radius-lg": "Spacing.radiusLg", "radius-island": "Glass.radiusIsland",
    "radius-pill": "Spacing.radiusPill", "meter-h": "--meter-h", "row-min-dense": "--row-min-dense",
    "control-h": "--control-h",
}
TEXT_MIN, CONTROL_MIN = 4.5, 3.0
NUM = r"(\d+(?:\.\d+)?)"
SWIFT_COLOR = re.compile(r"^Color\(\.sRGB, red: (\d+) / 255\.0, green: (\d+) / 255\.0, blue: (\d+) / 255\.0"
                         r"(?:, opacity: %s)?\)$" % NUM)
SWIFT_SCALAR = re.compile(r"^(?:CGFloat|Double)\(%s\)$" % NUM)
SWIFT_ENUM = re.compile(r"^    public enum (\w+) \{\n(.*?)^    \}", re.M | re.S)
SWIFT_LET = re.compile(r"^\s+public static let (\w+) = (.+)$", re.M)
SWIFT_FINISH = re.compile(r"case \.(\w+): return FinishTokens\((.*?)\n\s*\)\n", re.S)
SWIFT_FIELD = re.compile(r"^\s+(\w+): (Color\(.*\)),?$", re.M)
HEX = re.compile(r"^#([0-9a-fA-F]{6})$")
RGB = re.compile(r"^rgb\((\d+) (\d+) (\d+)(?: / ([0-9.]+))?\)$")
VAR = re.compile(r"^var\(--([\w-]+)\)$")
PX = re.compile(r"^(\d+)px$")


class TokenError(SystemExit):
    def __init__(self, message: str) -> None:
        super().__init__("generate-gtk-css: " + message)


Color = tuple[int, int, int, float]


def swift_color(raw: str, name: str) -> Color:
    m = SWIFT_COLOR.match(raw.strip())
    if not m:
        raise TokenError("%s is not a supported Swift color: %r" % (name, raw))
    return checked(int(m.group(1)), int(m.group(2)), int(m.group(3)), float(m.group(4) or 1), name)


def checked(r: int, g: int, b: int, a: float, name: str) -> Color:
    if max(r, g, b) > 255 or not 0 <= a <= 1:
        raise TokenError("%s is out of range" % name)
    return r, g, b, a


def read_swift(text: str) -> tuple[str, dict[str, str], dict[str, dict[str, Color]]]:
    """Version, `Enum.member` -> raw Swift expression, and finish -> field -> color."""
    version = re.search(r'public static let version = "([\d.]+)"', text)
    if not version:
        raise TokenError("%s has no version" % SWIFT)
    statics = {"%s.%s" % (enum, name): expr.strip()
               for enum, body in SWIFT_ENUM.findall(text) for name, expr in SWIFT_LET.findall(body)}
    finishes = {finish: {field: swift_color(expr, "%s.%s" % (finish, field)) for field, expr in SWIFT_FIELD.findall(body)}
                for finish, body in SWIFT_FINISH.findall(text)}
    return version.group(1), statics, finishes


def read_css(texts: list[str]) -> dict[str, str]:
    """`--name` -> value from the first (graphite base) block of each file, var() chains followed."""
    raw: dict[str, str] = {}
    for text in texts:
        block = re.search(r"\{([^}]*)\}", re.sub(r"/\*.*?\*/", "", text, flags=re.S))
        for name, value in re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", block.group(1) if block else ""):
            raw.setdefault(name, value.strip())

    def resolve(name: str, seen: tuple[str, ...] = ()) -> str:
        if name in seen or name not in raw:
            raise TokenError("cannot resolve %s" % name)
        ref = VAR.match(raw[name])
        return resolve("--" + ref.group(1), seen + (name,)) if ref else raw[name]

    return {name: resolve(name) for name in raw}


def css_color(raw: str, name: str) -> Color:
    if m := HEX.match(raw):
        h = m.group(1)
        return int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 1.0
    if m := RGB.match(raw):
        return checked(int(m.group(1)), int(m.group(2)), int(m.group(3)), float(m.group(4) or 1), name)
    raise TokenError("%s is not a supported color: %r" % (name, raw))


def lookup(key: str, statics: dict[str, str], css: dict[str, str]) -> str:
    source = css if key.startswith("--") else statics
    if key not in source:
        raise TokenError("the export has no %s" % key)
    return source[key]


def color_of(key: str, statics: dict[str, str], css: dict[str, str]) -> Color:
    raw = lookup(key, statics, css)
    return css_color(raw, key) if key.startswith("--") else swift_color(raw, key)


def number_of(key: str, statics: dict[str, str], css: dict[str, str]) -> float:
    raw = lookup(key, statics, css)
    m = PX.match(raw) if key.startswith("--") else SWIFT_SCALAR.match(raw)
    if not m:
        raise TokenError("%s is not a number: %r" % (key, raw))
    return float(m.group(1))


def gtk_color(color: tuple[int, int, int, float]) -> str:
    r, g, b, a = color
    return "#%02x%02x%02x" % (r, g, b) if a == 1 else "rgba(%d, %d, %d, %s)" % (r, g, b, decimal(a, 3))


def decimal(value: float, places: int) -> str:
    return ("%.*f" % (places, value)).rstrip("0").rstrip(".")


def over(top: tuple, bottom: tuple) -> tuple:
    return tuple(t * top[3] + b * (1 - top[3]) for t, b in zip(top[:3], bottom[:3])) + (1.0,)


def luminance(color: tuple) -> float:
    lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in (v / 255 for v in color[:3])]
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
    glass = [("#white", t) for t in ("glass-bar", "glass-pane", "glass-sheet")]
    out = [(ink, bg, TEXT_MIN) for ink in ("foreground-strong", "foreground", "muted-foreground") for bg in solid]
    out += [(ink, bg, TEXT_MIN) for ink in ("foreground-strong", "glass-muted-foreground-secondary",
                                            "glass-muted-foreground-tertiary", "glass-destructive") for bg in glass]
    out += [(ink, (*bg, wash), TEXT_MIN) for bg in glass for ink, wash in (
        ("glass-muted-foreground-secondary", "glass-hover"), ("glass-muted-foreground-secondary", "glass-pressed"),
        ("foreground-strong", "glass-cursor"), ("foreground-strong", "glass-pressed"),
        ("glass-destructive", "glass-destructive-wash"))]
    out += [("foreground-strong", (bg, "row-selected"), TEXT_MIN) for bg in ("surface-1", "surface-2")]
    out += [("primary-foreground", (fill,), TEXT_MIN) for fill in ("primary", "primary-pressed")]
    out += [("ring", bg, CONTROL_MIN) for bg in solid]
    out += [(ink, bg, CONTROL_MIN) for ink in ("foreground-strong", "green", "yellow", "red") for bg in solid + glass]
    # The AI Usage fill against its opaque trough (surface-4), on every ground the bar sits on.
    out += [(ink, (*bg, "surface-4"), CONTROL_MIN) for ink in ("foreground-strong", "green", "yellow", "red")
            for bg in solid + glass]
    return out


def check_contrast(finish: str, colors: dict[str, tuple]) -> None:
    for ink, layers, minimum in pairs():
        stack = [WHITE if layer == "#white" else colors[layer] for layer in layers]
        ratio = contrast(colors[ink], stack, colors["background"])
        if ratio < minimum:
            raise TokenError("%s: %s over %s is %.2f:1, needs %s:1" % (finish, ink, " and ".join(layers), ratio, minimum))


def scoped(finish: str, selector: str) -> str:
    parts = [".obsidian-%s %s" % (finish, s.strip()) for s in selector.split(",")]
    parts += [".obsidian-%s%s" % (finish, s.strip()) for s in selector.split(",") if s.strip().startswith(".")]
    if finish == FINISHES[0]:
        parts = [s.strip() for s in selector.split(",")] + parts
    return ",\n".join(parts)


def rule(selector: str, *decls: str) -> str:
    return "%s {\n%s\n}\n" % (selector, "\n".join("  %s;" % d for d in decls))


def generate(swift: str, css_texts: list[str]) -> str:
    version, statics, finishes = read_swift(swift)
    css = read_css(css_texts)
    shared = {n: color_of(key, statics, css) for n, key in SHARED_COLORS.items()}
    dim = {n: int(number_of(key, statics, css)) for n, key in DIMENSIONS.items()}
    disabled = number_of("Theme.opacityDisabled", statics, css)
    out = [
        "/* OBSIDIAN %s for GTK4. Generated by design/gtk/generate-gtk-css.py from\n"
        " * the public export in design/obsidian/; do not edit. Put one finish class\n"
        " * (.obsidian-graphite, .obsidian-liquid or .obsidian-noir) on the window;\n"
        " * graphite is the default. */\n" % version,
        "\n/* Shared inks and state hues */\n",
    ]
    out += ["@define-color obsidian_%s %s;\n" % (n.replace("-", "_"), gtk_color(c)) for n, c in shared.items()]
    for finish in FINISHES:
        if finish not in finishes:
            raise TokenError("%s has no finish %s" % (SWIFT, finish))
        missing = set(FINISH_COLORS.values()) - set(finishes[finish])
        if missing:
            raise TokenError("%s.%s lacks %s" % (SWIFT, finish, ", ".join(sorted(missing))))
        colors = {n: finishes[finish][field] for n, field in FINISH_COLORS.items()}
        check_contrast(finish, {**shared, **colors})
        out.append("\n/* Finish: %s */\n" % finish)
        out += ["@define-color obsidian_%s_%s %s;\n" % (finish, n.replace("-", "_"), gtk_color(c)) for n, c in colors.items()]
    for finish in FINISHES:
        c = lambda n, f=finish: "@obsidian_%s_%s" % (f, n.replace("-", "_"))
        out.append("\n/* Surfaces: %s */\n" % finish)
        out.append(rule(scoped(finish, ".canvas"), "background-color: %s" % c("background"), "color: @obsidian_foreground"))
        for kind in ("bar", "pane", "sheet"):
            out.append(rule(scoped(finish, ".%s-tint" % kind), "background-color: %s" % c("glass-" + kind),
                            "border: 1px solid %s" % c("glass-edge"), "color: @obsidian_foreground_strong"))
            out.append(rule(scoped(finish, ".%s-solid" % kind), "background-color: %s" % c("glass-%s-solid" % kind),
                            "border: 1px solid %s" % c("border"), "box-shadow: inset 0 1px 0 %s" % c("edge-light"),
                            "color: @obsidian_foreground_strong"))
        out.append(rule(scoped(finish, ".bento-tile"), "background-color: %s" % c("surface-1"),
                        "border: 1px solid %s" % c("border"), "box-shadow: inset 0 1px 0 %s" % c("edge-light")))
        out.append(rule(scoped(finish, "separator"), "background-color: %s" % c("glass-rule"), "min-width: 1px", "min-height: 1px"))
        out.append(rule(scoped(finish, "progressbar.usage-bar.horizontal > trough"), "background-color: %s" % c("surface-4")))
    out.append("\n/* Text */\n")
    for cls, ink in (("text-strong", "foreground_strong"), ("text", "foreground"), ("text-muted", "muted_foreground"),
                     ("text-secondary", "glass_muted_foreground_secondary"),
                     ("text-tertiary", "glass_muted_foreground_tertiary"), ("text-destructive", "glass_destructive")):
        out.append(rule(".%s" % cls, "color: @obsidian_%s" % ink))
    out.append("\n/* Rows on glass */\n")
    out.append(rule(".glass-row", "border-radius: %dpx" % dim["radius"], "color: @obsidian_glass_muted_foreground_secondary"))
    out.append(rule(".glass-row:hover", "background-color: @obsidian_glass_hover"))
    out.append(rule(".glass-row:active", "background-color: @obsidian_glass_pressed", "color: @obsidian_foreground_strong"))
    out.append(rule(".glass-row:selected,\n.glass-row.cursor", "background-color: @obsidian_glass_cursor",
                    "color: @obsidian_foreground_strong"))
    out.append(rule(".glass-row.destructive:selected,\n.glass-row.destructive.cursor",
                    "background-color: @obsidian_glass_destructive_wash", "color: @obsidian_glass_destructive"))
    out.append("\n/* Shapes and spacing */\n")
    out.append(rule(".pill", "border-radius: %dpx" % dim["radius-pill"],
                    "padding: %dpx %dpx" % (dim["space-1"], dim["space-3"]), "min-height: %dpx" % dim["control-h"]))
    out.append(rule(".island", "border-radius: %dpx" % dim["radius-island"]))
    out.append(rule(".bento", "border-spacing: %dpx" % dim["space-2"], "padding: %dpx" % dim["space-2"]))
    out.append(rule(".bento-tile", "border-radius: %dpx" % dim["radius"], "padding: %dpx" % dim["space-3"]))
    out.append(rule(".launcher", "border-radius: %dpx" % dim["radius-lg"], "padding: %dpx" % dim["space-2"],
                    "border-spacing: %dpx" % dim["space-half"]))
    out.append(rule(".launcher-row", "border-radius: %dpx" % dim["radius"],
                    "padding: %dpx %dpx" % (dim["space-2"], dim["space-3"]), "min-height: %dpx" % dim["row-min-dense"]))
    out.append(rule(".keycap", "border-radius: %dpx" % dim["radius-sm"], "padding: 0 %dpx" % dim["space-1"]))
    out.append("\n/* AI Usage bar */\n")
    out.append(rule("progressbar.usage-bar.horizontal > trough", "min-height: %dpx" % dim["meter-h"],
                    "border-radius: %dpx" % dim["radius-pill"]))
    out.append(rule("progressbar.usage-bar.horizontal > trough > progress", "min-height: %dpx" % dim["meter-h"],
                    "border-radius: %dpx" % dim["radius-pill"], "background-color: @obsidian_foreground_strong"))
    for state, hue in (("ok", "green"), ("warning", "yellow"), ("critical", "red")):
        out.append(rule("progressbar.usage-bar.%s.horizontal > trough > progress" % state, "background-color: @obsidian_%s" % hue))
    out.append("\n/* Controls */\n")
    out.append(rule("button.primary", "background-color: @obsidian_primary", "color: @obsidian_primary_foreground",
                    "border-radius: %dpx" % dim["radius"]))
    out.append(rule("button.primary:active", "background-color: @obsidian_primary_pressed"))
    out.append(rule("button:disabled,\nentry:disabled,\nswitch:disabled,\ncheckbutton:disabled,\nscale:disabled,\nprogressbar:disabled",
                    "opacity: %s" % decimal(disabled, 2)))
    # GTK4 sets :focus-visible on every ancestor of the focused widget too.
    out.append(rule("*:focus:focus-visible", "outline: 2px solid @obsidian_ring", "outline-offset: 1px"))
    return "".join(out)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="exit 1 when the output file differs")
    parser.add_argument("--obsidian", type=Path, default=OBSIDIAN, help="the exported design/obsidian folder")
    parser.add_argument("--out", type=Path, default=OUT)
    args = parser.parse_args(argv)
    try:
        swift = (args.obsidian / SWIFT).read_text(encoding="utf-8")
        css_texts = [(args.obsidian / name).read_text(encoding="utf-8") for name in CSS_FILES]
    except OSError as err:
        raise TokenError("cannot read the export: %s" % err)
    css = generate(swift, css_texts)
    if args.check:
        current = args.out.read_text(encoding="utf-8") if args.out.exists() else None
        if current != css:
            print("generate-gtk-css: %s drifts from design/obsidian; run design/gtk/generate-gtk-css.py" % args.out.name,
                  file=sys.stderr)
            return 1
        return 0
    args.out.write_text(css, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
