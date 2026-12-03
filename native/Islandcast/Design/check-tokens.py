#!/usr/bin/env python3
"""Verify pinned role tokens, WCAG contrast, Swift mapping, and tiered UI gates."""

from __future__ import annotations

import argparse
from dataclasses import asdict, dataclass
import hashlib
import json
import math
from pathlib import Path
import re
import sys
from typing import Optional

COLORS = ("islandSurface", "launcherSurface", "settingsSurface")
POINTS = (
    "islandOuterRadius", "cardRadius", "launcherRadius", "launcherRowRadius", "launcherKeycapRadius",
    "settingsHighlightRadius", "rowVerticalPadding", "cardPadding",
)
DURATIONS = ("islandGrow", "islandShrink", "settingsHighlightFade")
EXPECTED_KEYS = ["generation", *COLORS, *POINTS, *DURATIONS]

RULE_TIERS = {
    "wcag-contrast": ("floor", False),
    "design-role-token": ("floor", False),
    "suppression-reason": ("floor", False),
    "suppression-unknown-rule": ("floor", False),
    "suppression-unused": ("floor", False),
    "icon-accessibility": ("floor", True),
    "tap-gesture-traits": ("floor", True),
    "reduce-motion-guard": ("floor", True),
    "idle-wakeup": ("floor", True),
    "no-async-after-choreography": ("floor", True),
    "guarded-glass-effect": ("floor", True),
    "no-become-first-responder": ("floor", True),
    "no-focusable-on-button-or-representable": ("floor", True),
    "focus-effect-disabled-needs-ring": ("floor", True),
    "panel-key-without-nonactivating": ("floor", True),
    "no-mixed-key-view-loop": ("floor", True),
    "no-ease-in": ("reflex", True),
    "no-bouncy-scale-outside-design": ("reflex", True),
    "no-animated-blur": ("reflex", True),
    "max-glass-surfaces": ("reflex", True),
    "no-colored-glow-shadow": ("reflex", True),
    "no-decorative-status-dot": ("reflex", True),
    "no-sparkle-wand-icons": ("reflex", True),
    "no-unvirtualized-scroll": ("reflex", True),
    "no-non-background-ignores-safe-area": ("reflex", True),
    "no-decorative-icon-tile": ("reflex", True),
    "no-stock-control-restyling": ("reflex", True),
    "dynamic-type-swiftui": ("reflex", True),
}

COLOR_NAMES = r"(?:black|white|gray|red|green|blue|orange|yellow|pink|purple|mint|cyan|brown|teal|indigo)"
COLOR_COMPONENTS = (
    r"(?:red|white|hue|srgbRed|calibratedRed|deviceRed|displayP3Red|calibratedWhite|deviceWhite)"
)
NUMBER = r"[+-]?(?:\d+(?:\.\d+)?|\.\d+)"
FORBIDDEN_LITERALS = re.compile("|".join((
    rf"\b(?:Color|NSColor)\s*\(\s*(?:\.\w+\s*,\s*)?{COLOR_COMPONENTS}\s*:",
    rf"\bColor\s*\(\s*nsColor\s*:\s*\.{COLOR_NAMES}\b",
    r"#[0-9a-fA-F]{6,8}\b",
    rf"\b(?:Color|NSColor)\s*\.\s*{COLOR_NAMES}\b",
    rf"\.(?:foregroundStyle|foregroundColor|fill|stroke|tint|background)\s*\(\s*\.{COLOR_NAMES}\b",
    rf"\b(?:cornerRadius|radius|duration|animationDuration)\s*[:=(]\s*{NUMBER}",
    rf"\.(?:spring|interactiveSpring|interpolatingSpring)\s*\(\s*response\s*:\s*{NUMBER}",
)))

NAMED_RGB = {
    "black": (0.0, 0.0, 0.0),
    "white": (1.0, 1.0, 1.0),
    "gray": (0.557, 0.557, 0.576),
    "red": (1.0, 0.231, 0.188),
    "green": (0.204, 0.780, 0.349),
    "blue": (0.0, 0.478, 1.0),
    "orange": (1.0, 0.584, 0.0),
    "yellow": (1.0, 0.800, 0.0),
    "pink": (1.0, 0.176, 0.333),
    "purple": (0.686, 0.322, 0.871),
    "mint": (0.0, 0.780, 0.745),
    "cyan": (0.196, 0.678, 0.902),
    "brown": (0.635, 0.518, 0.369),
    "teal": (0.188, 0.690, 0.780),
    "indigo": (0.345, 0.337, 0.839),
}
ALLOWED_SHADOW_COLORS = {".black", "Color.black", ".clear", "Color.clear", "NSColor.shadowColor", ".primary", ".secondary"}
STOCK_CONTROLS = ("Toggle", "Picker", "Slider", "TextField", "SecureField", "Stepper", "DatePicker")
VISUAL_CHROME_MODS = ("background", "overlay", "clipShape", "cornerRadius", "shadow", "border")
DIRECTIVE_RE = re.compile(r"^\s*//\s*disable-next-line\b(.*)$")


@dataclass
class Finding:
    file: str
    line: int
    tier: str
    rule: str
    message: str
    hint: Optional[str] = None

    def format_line(self) -> str:
        base = f"{self.file}:{self.line}: [{self.tier}:{self.rule}] {self.message}"
        return f"{base} ({self.hint})" if self.hint else base


def parse_hex_rgba(value: str) -> Optional[tuple[float, float, float, float]]:
    if not re.fullmatch(r"#[0-9a-fA-F]{6}(?:[0-9a-fA-F]{2})?", value):
        return None
    raw = bytes.fromhex(value[1:])
    a = raw[3] / 255.0 if len(raw) == 4 else 1.0
    return (raw[0] / 255.0, raw[1] / 255.0, raw[2] / 255.0, a)


def composite_over_black(rgba: tuple[float, float, float, float]) -> tuple[float, float, float]:
    r, g, b, a = rgba
    return (r * a, g * a, b * a)


def composite_fg_over_bg(fg: tuple[float, float, float, float], bg: tuple[float, float, float]) -> tuple[float, float, float]:
    r, g, b, a = fg
    return (r * a + bg[0] * (1.0 - a), g * a + bg[1] * (1.0 - a), b * a + bg[2] * (1.0 - a))


def rel_luminance(rgb: tuple[float, float, float]) -> float:
    def ch(c: float) -> float:
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    return 0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])


def contrast_ratio(a: tuple[float, float, float], b: tuple[float, float, float]) -> float:
    la = rel_luminance(a)
    lb = rel_luminance(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def rgb_to_lab(rgb: tuple[float, float, float]) -> tuple[float, float, float]:
    def lin(c: float) -> float:
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = lin(rgb[0]), lin(rgb[1]), lin(rgb[2])
    x = (r * 0.4124564 + g * 0.3575761 + b * 0.1804375) / 0.95047
    y = (r * 0.2126729 + g * 0.7151522 + b * 0.0721750) / 1.00000
    z = (r * 0.0193339 + g * 0.1191920 + b * 0.9503041) / 1.08883

    def f(t: float) -> float:
        return t ** (1.0 / 3.0) if t > 0.008856 else 7.787 * t + 16.0 / 116.0

    fx, fy, fz = f(x), f(y), f(z)
    return (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))


def nearest_token_hint(rgb: tuple[float, float, float], token_colors: dict[str, tuple[str, tuple[float, float, float]]]) -> str:
    lab = rgb_to_lab(rgb)
    best_name, best_hex, best_de = "", "", 1e9
    for name, (hex_str, t_rgb) in token_colors.items():
        t_lab = rgb_to_lab(t_rgb)
        de = math.sqrt(sum((a - b) ** 2 for a, b in zip(lab, t_lab)))
        if de < best_de:
            best_name, best_hex, best_de = name, hex_str, de
    return f"closest RoleTokens.{best_name} {best_hex} dE={best_de:.1f}"


def parse_color_literal_rgb(snippet: str) -> Optional[tuple[float, float, float]]:
    if rgba := parse_hex_rgba(snippet.strip()):
        return composite_over_black(rgba)
    if m := re.search(rf"\b(?:Color|NSColor)\s*\.\s*({COLOR_NAMES})\b|\.\s*({COLOR_NAMES})\b", snippet):
        name = m.group(1) or m.group(2)
        return NAMED_RGB.get(name)
    vals = [
        eval_simple_div(x)
        for x in re.findall(
            r"(?:red|srgbRed|calibratedRed|deviceRed|displayP3Red|green|blue)\s*:\s*([0-9]+(?:\.[0-9]+)?(?:\s*/\s*255(?:\.0)?)?)",
            snippet,
        )
    ]
    if len(vals) == 3:
        return (max(0.0, min(1.0, vals[0])), max(0.0, min(1.0, vals[1])), max(0.0, min(1.0, vals[2])))
    w_match = re.search(r"(?:white|calibratedWhite|deviceWhite)\s*:\s*([0-9]+(?:\.[0-9]+)?(?:\s*/\s*255(?:\.0)?)?)", snippet)
    if w_match:
        w = max(0.0, min(1.0, eval_simple_div(w_match.group(1))))
        return (w, w, w)
    return None


def eval_simple_div(expr: str) -> float:
    if "/" in expr:
        num, den = expr.split("/", 1)
        return float(num.strip()) / float(den.strip())
    return float(expr.strip())


def scan_swift(source: str) -> tuple[str, str, dict[int, str]]:
    """Return (code_only, no_comments, line_comments) preserving exact newline positions."""
    n = len(source)
    i = 0
    line = 1
    code_chars: list[str] = []
    nocomment_chars: list[str] = []
    line_comments: dict[int, str] = {}

    def push_blank(text: str, out_code: bool = True, out_nc: bool = True) -> None:
        nonlocal line
        for ch in text:
            if ch == "\n":
                line += 1
                code_chars.append("\n")
                nocomment_chars.append("\n")
            else:
                code_chars.append(" " if out_code else ch)
                nocomment_chars.append(" " if out_nc else ch)

    while i < n:
        ch = source[i]
        # Line comment
        if source.startswith("//", i):
            end = source.find("\n", i)
            if end == -1:
                end = n
            comment = source[i:end]
            line_comments[line] = comment
            push_blank(comment, out_code=True, out_nc=True)
            i = end
            continue

        # Nested block comment
        if source.startswith("/*", i):
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if source.startswith("/*", j):
                    depth += 1
                    j += 2
                elif source.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            push_blank(source[i:j], out_code=True, out_nc=True)
            i = j
            continue

        # Raw strings #"..."# or #"""..."""#
        if ch == "#":
            hashes = 0
            while i + hashes < n and source[i + hashes] == "#":
                hashes += 1
            if i + hashes < n and source[i + hashes] == '"':
                is_multi = source.startswith('"""', i + hashes)
                quote = '"""' if is_multi else '"'
                close_delim = quote + ("#" * hashes)
                start_body = i + hashes + len(quote)
                end_body = source.find(close_delim, start_body)
                if end_body == -1:
                    end_body = n
                    end_tok = n
                else:
                    end_tok = end_body + len(close_delim)
                raw_open = source[i:start_body]
                raw_body = source[start_body:end_body]
                raw_close = source[end_body:end_tok]
                # Keep delimiters/newlines intact; mask raw string body in code_only.
                push_blank(raw_open, out_code=False, out_nc=False)
                for c in raw_body:
                    if c == "\n":
                        line += 1
                        code_chars.append("\n")
                        nocomment_chars.append("\n")
                    else:
                        code_chars.append(" ")
                        nocomment_chars.append(c)
                push_blank(raw_close, out_code=False, out_nc=False)
                i = end_tok
                continue

        # Standard multiline or single-line string literal
        if ch == '"':
            is_multi = source.startswith('"""', i)
            quote = '"""' if is_multi else '"'
            j = i + len(quote)
            push_blank(quote, out_code=False, out_nc=False)
            while j < n:
                if is_multi and source.startswith('"""', j) and source[j - 1] != "\\":
                    push_blank('"""', out_code=False, out_nc=False)
                    j += 3
                    break
                if not is_multi and source[j] == '"':
                    push_blank('"', out_code=False, out_nc=False)
                    j += 1
                    break
                if source[j] == "\\":
                    if j + 1 < n and source[j + 1] == "(":
                        # String interpolation: preserve inner Swift tokens in code_chars!
                        push_blank("\\(", out_code=False, out_nc=False)
                        j += 2
                        pdepth = 1
                        while j < n and pdepth > 0:
                            c = source[j]
                            if c == '"':
                                nested_multi = source.startswith('"""', j)
                                nquote = '"""' if nested_multi else '"'
                                nj = j + len(nquote)
                                push_blank(nquote, out_code=False, out_nc=False)
                                while nj < n:
                                    if nested_multi and source.startswith('"""', nj) and source[nj - 1] != "\\":
                                        push_blank('"""', out_code=False, out_nc=False)
                                        nj += 3
                                        break
                                    if not nested_multi and source[nj] == '"':
                                        push_blank('"', out_code=False, out_nc=False)
                                        nj += 1
                                        break
                                    if source[nj] == "\\":
                                        esc = source[nj : min(n, nj + 2)]
                                        for ec in esc:
                                            if ec == "\n":
                                                line += 1
                                                code_chars.append("\n")
                                                nocomment_chars.append("\n")
                                            else:
                                                code_chars.append(" ")
                                                nocomment_chars.append(ec)
                                        nj += len(esc)
                                        continue
                                    nc_ch = source[nj]
                                    if nc_ch == "\n":
                                        line += 1
                                        code_chars.append("\n")
                                        nocomment_chars.append("\n")
                                    else:
                                        code_chars.append(" ")
                                        nocomment_chars.append(nc_ch)
                                    nj += 1
                                j = nj
                                continue
                            if c == "(":
                                pdepth += 1
                            elif c == ")":
                                pdepth -= 1
                            elif c == "\n":
                                line += 1
                            code_chars.append(c)
                            nocomment_chars.append(c)
                            j += 1
                        continue
                    esc = source[j : min(n, j + 2)]
                    for c in esc:
                        if c == "\n":
                            line += 1
                            code_chars.append("\n")
                            nocomment_chars.append("\n")
                        else:
                            code_chars.append(" ")
                            nocomment_chars.append(c)
                    j += len(esc)
                    continue
                c = source[j]
                if c == "\n":
                    line += 1
                    code_chars.append("\n")
                    nocomment_chars.append("\n")
                else:
                    code_chars.append(" ")
                    nocomment_chars.append(c)
                j += 1
            i = j
            continue

        if ch == "\n":
            line += 1
        code_chars.append(ch)
        nocomment_chars.append(ch)
        i += 1

    return ("".join(code_chars), "".join(nocomment_chars), line_comments)


def find_matching(text: str, open_idx: int) -> int:
    pairs = {"(": ")", "{": "}", "[": "]"}
    open_ch = text[open_idx]
    close_ch = pairs[open_ch]
    depth = 1
    i = open_idx + 1
    n = len(text)
    while i < n and depth > 0:
        if text[i] == open_ch:
            depth += 1
        elif text[i] == close_ch:
            depth -= 1
        i += 1
    return i


def skip_ws(text: str, idx: int) -> int:
    n = len(text)
    while idx < n and text[idx].isspace():
        idx += 1
    return idx


def consume_call_tail(text: str, idx: int) -> int:
    """From right after `.name` or `Name`, consume optional `(...)` and trailing closures `{ ... }`."""
    n = len(text)
    cur = skip_ws(text, idx)
    if cur < n and text[cur] == "(":
        cur = find_matching(text, cur)
    # Trailing closure(s): `{ ... }` optionally followed by `label: { ... }`.
    while True:
        nxt = skip_ws(text, cur)
        if nxt < n and text[nxt] == "{":
            cur = find_matching(text, nxt)
            continue
        m = re.match(r"([A-Za-z_]\w*\s*:\s*)\{", text[nxt:])
        if m:
            cur = find_matching(text, nxt + len(m.group(1)))
            continue
        break
    return cur


def extract_modifier_chain(text: str, expr_end: int) -> str:
    """Collect the chained `.modifier(...)` text attached right after an expression."""
    parts: list[str] = []
    cur = expr_end
    n = len(text)
    while True:
        nxt = skip_ws(text, cur)
        if nxt >= n or text[nxt] != ".":
            break
        m = re.match(r"\.([A-Za-z_]\w*)", text[nxt:])
        if not m:
            break
        after_ident = nxt + len(m.group(0))
        end_mod = consume_call_tail(text, after_ident)
        # Include `.enumMember` style only if not terminated? Always safe to capture up to end_mod.
        if end_mod == after_ident:
            end_mod = after_ident
        parts.append(text[nxt:end_mod])
        cur = end_mod
    return "\n".join(parts)


def enclosing_scopes(code_only: str, pos: int) -> list[tuple[int, int]]:
    """Return enclosing `(brace_start, brace_end)` from innermost to outermost around `pos`."""
    stack: list[int] = []
    spans: list[tuple[int, int]] = []
    for idx, ch in enumerate(code_only):
        if ch == "{":
            stack.append(idx)
        elif ch == "}" and stack:
            start = stack.pop()
            if start < pos <= idx:
                spans.append((start, idx + 1))
    return spans


def preceding_token_header(code_only: str, brace_start: int) -> str:
    window = code_only[max(0, brace_start - 160) : brace_start].strip()
    return window


def find_matching_backward(text: str, close_idx: int) -> int:
    pairs = {")": "(", "}": "{", "]": "["}
    close_ch = text[close_idx]
    open_ch = pairs[close_ch]
    depth = 1
    i = close_idx - 1
    while i >= 0 and depth > 0:
        if text[i] == close_ch:
            depth += 1
        elif text[i] == open_ch:
            depth -= 1
        i -= 1
    return i + 1


def skip_ws_backward(text: str, idx: int) -> int:
    while idx >= 0 and text[idx].isspace():
        idx -= 1
    return idx


def is_enclosing_button_or_label(code_only: str, pos: int) -> bool:
    for start, end in enclosing_scopes(code_only, pos):
        cur = skip_ws_backward(code_only, start - 1)
        # Skip `label:` / `icon:` closure header and preceding `{ ... }` closure if present.
        for kw in ("label:", "icon:"):
            if cur >= len(kw) - 1 and code_only[cur - len(kw) + 1 : cur + 1] == kw:
                cur = skip_ws_backward(code_only, cur - len(kw))
                if cur >= 0 and code_only[cur] == "}":
                    cur = skip_ws_backward(code_only, find_matching_backward(code_only, cur) - 1)
                break
        if cur >= 0 and code_only[cur] == ")":
            cur = skip_ws_backward(code_only, find_matching_backward(code_only, cur) - 1)
        m = re.search(r"([A-Za-z_]\w*)$", code_only[max(0, cur - 40) : cur + 1])
        if not m:
            continue
        name = m.group(1)
        if name == "Label":
            return True
        if name == "Button":
            chain = extract_modifier_chain(code_only, end)
            if ".accessibilityLabel(" in chain or ".accessibilityHidden(true)" in chain:
                return True
    return False


def is_inside_background(code_only: str, pos: int) -> bool:
    for start, _ in enclosing_scopes(code_only, pos):
        header = preceding_token_header(code_only, start)
        if re.search(r"\.background\s*(?:\([^)]*\))?\s*$", header):
            return True
    # Walk backward across chained `.modifier(...)` and balanced root view `(...)`.
    cur = skip_ws_backward(code_only, pos - 1)
    while cur >= 0:
        if code_only[cur] == "}":
            cur = skip_ws_backward(code_only, find_matching_backward(code_only, cur) - 1)
        if cur >= 0 and code_only[cur] == ")":
            cur = skip_ws_backward(code_only, find_matching_backward(code_only, cur) - 1)
        m = re.search(r"(\.?[A-Za-z_]\w*)$", code_only[max(0, cur - 60) : cur + 1])
        if not m:
            break
        tok = m.group(1)
        if tok.startswith("."):
            cur = skip_ws_backward(code_only, cur - len(tok))
            continue
        return tok in ("InterfaceSurface", "Color", "Rectangle", "RoundedRectangle", "Capsule")
    return False


def has_available_macos26(code_only: str, pos: int) -> bool:
    for start, _ in enclosing_scopes(code_only, pos):
        header = code_only[max(0, start - 200) : start]
        if re.search(r"#available\s*\(\s*macOS\s+2[6-9]\b", header):
            return True
    # Also check `@available(macOS 26, *)` before the enclosing declaration.
    before_decl = code_only[max(0, pos - 600) : pos]
    return bool(re.search(r"@available\s*\(\s*macOS\s+2[6-9]\b", before_decl))


def has_reduce_motion_guard(code_only: str, pos: int) -> bool:
    if code_only.startswith(".animation", pos):
        open_p = code_only.find("(", pos)
        if open_p != -1:
            anim_call = code_only[pos : find_matching(code_only, open_p)]
            if re.search(r"\b(?:reduceMotion|accessibilityReduceMotion)\b", anim_call):
                return True
    line_start = code_only.rfind("\n", 0, pos) + 1
    prefix = code_only[line_start:pos]
    if re.search(r"\b(?:if|guard)\b[^\n]*\b(?:reduceMotion|accessibilityReduceMotion)\b", prefix) or re.search(
        r"\b(?:reduceMotion|accessibilityReduceMotion)\b[^\n;]*\?", prefix
    ):
        return True
    # Walk innermost -> outermost scopes, stopping at any enclosing type declaration.
    for start, _ in enclosing_scopes(code_only, pos):
        header_line_start = code_only.rfind("\n", 0, start) + 1
        header = code_only[max(header_line_start, start - 200) : start].strip()
        if re.search(r"\b(?:struct|class|enum|extension|actor|protocol)\b", header):
            break
        if re.search(r"\bif\b[^\{]*\b(?:reduceMotion|accessibilityReduceMotion)\b", header):
            return True
        if re.search(r"\belse\s*$", header):
            else_pos = code_only.rfind("else", max(0, start - 30), start)
            before_else = skip_ws_backward(code_only, else_pos - 1) if else_pos != -1 else -1
            if before_else >= 0 and code_only[before_else] == "}":
                if_open = find_matching_backward(code_only, before_else)
                if_header_start = code_only.rfind("\n", 0, if_open) + 1
                if_header = code_only[max(if_header_start, if_open - 200) : if_open]
                if re.search(r"\bif\b[^\{]*\b(?:reduceMotion|accessibilityReduceMotion)\b", if_header):
                    return True
        scope_prefix = code_only[start:pos]
        if re.search(r"\bguard\b[^;\{\n]*\b(?:reduceMotion|accessibilityReduceMotion)\b", scope_prefix):
            return True
    return False


def parse_top_level_shadow_color(args: str) -> Optional[str]:
    m = re.search(r"\bcolor\s*:", args)
    if not m:
        return None
    i = m.end()
    n = len(args)
    depth = 0
    chars: list[str] = []
    # Args includes `.shadow(` prefix through matching `)`.
    end_limit = n - 1 if args.endswith(")") else n
    while i < end_limit:
        ch = args[i]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0:
                break
            depth -= 1
        elif ch == "," and depth == 0:
            break
        chars.append(ch)
        i += 1
    expr = "".join(chars).strip()
    expr = re.sub(r"(?:\.(?:opacity|withAlphaComponent)\s*\([^()]*\)\s*)+$", "", expr).strip()
    return expr


def line_at(text: str, idx: int) -> int:
    return text.count("\n", 0, idx) + 1


def inspect_swift_file(
    path: Path,
    rel: str,
    token_colors: dict[str, tuple[str, tuple[float, float, float]]],
) -> list[Finding]:
    source = path.read_text(encoding="utf-8")
    code_only, no_comments, line_comments = scan_swift(source)
    is_design = "Design" in Path(rel).parts[:-1]
    is_swiftui = bool(re.search(r"^\s*import\s+SwiftUI\b|:\s*(?:[\w.]+,\s*)*View\b", code_only, re.MULTILINE))

    raw_findings: list[Finding] = []

    def add(rule: str, idx_or_line: int, message: str, *, is_line: bool = False, hint: Optional[str] = None) -> None:
        tier, _ = RULE_TIERS[rule]
        ln = idx_or_line if is_line else line_at(code_only, idx_or_line)
        raw_findings.append(Finding(file=rel, line=ln, tier=tier, rule=rule, message=message, hint=hint))

    # 1. Design role tokens + hex colors + CIE76 hints (skip Design/ itself, matching original policy).
    if not is_design:
        for match in FORBIDDEN_LITERALS.finditer(code_only):
            snippet = match.group(0)
            full_snippet = snippet
            if "(" in snippet:
                paren_idx = code_only.find("(", match.start())
                if paren_idx != -1:
                    full_snippet = code_only[match.start() : find_matching(code_only, paren_idx)]
            rgb = parse_color_literal_rgb(full_snippet)
            hint = nearest_token_hint(rgb, token_colors) if rgb else None
            add("design-role-token", match.start(), f"use a design role token instead of {snippet.strip()}", hint=hint)
        for match in re.finditer(r'"(#[0-9a-fA-F]{6,8})"', no_comments):
            hex_lit = match.group(1)
            rgba = parse_hex_rgba(hex_lit)
            hint = nearest_token_hint(composite_over_black(rgba), token_colors) if rgba else None
            add("design-role-token", match.start(), f"use a design role token instead of {hex_lit}", hint=hint)

    # 2. Unguarded glassEffect (checked everywhere including Design/!).
    for match in re.finditer(r"\.glassEffect\s*\(", code_only):
        if not has_available_macos26(code_only, match.start()):
            add("guarded-glass-effect", match.start(), "guard .glassEffect(...) with #available(macOS 26, *)")

    if not is_design:
        # 3. Image(systemName:) accessibility + sparkle/wand + decorative icon tile + decorative status dot.
        for match in re.finditer(r"\bImage\s*\(\s*systemName\s*:", code_only):
            call_open = code_only.find("(", match.start())
            call_end = find_matching(code_only, call_open)
            chain = extract_modifier_chain(code_only, call_end)
            arg_slice = no_comments[call_open:call_end]
            sym_lower = arg_slice.lower()
            if "sparkle" in sym_lower or "wand" in sym_lower:
                add("no-sparkle-wand-icons", match.start(), "avoid AI-cliche sparkle/wand SF Symbols")

            accessible = (
                ".accessibilityLabel(" in chain
                or ".accessibilityHidden(true)" in chain
                or is_enclosing_button_or_label(code_only, match.start())
            )
            if not accessible:
                add("icon-accessibility", match.start(), "add .accessibilityLabel(...) or .accessibilityHidden(true) to Image(systemName:)")

            if ".background(" in chain and "RoundedRectangle" in chain and (".padding(" in chain or ".frame(" in chain):
                add("no-decorative-icon-tile", match.start(), "avoid decorative rounded icon tiles around SF Symbols")
            if re.search(r'"circle(?:\.fill)?"', arg_slice) and not accessible:
                add("no-decorative-status-dot", match.start(), "avoid unlabelled decorative circle status dot")

        # 4. .onTapGesture without .isButton accessibility trait.
        for match in re.finditer(r"\.onTapGesture\b", code_only):
            tail_end = consume_call_tail(code_only, match.end())
            chain = extract_modifier_chain(code_only, tail_end)
            if not (re.search(r"\.accessibilityAddTraits\s*\([^)]*\.isButton", chain)):
                add("tap-gesture-traits", match.start(), "pair .onTapGesture with .accessibilityAddTraits(.isButton) or use Button")

        # 5. Motion & idle CPU rules.
        for match in re.finditer(r"\bwithAnimation\s*(?:\(|\{)|\.animation\s*\(", code_only):
            if re.match(r"\.animation\s*\(\s*nil\b", code_only[match.start() : match.start() + 30]):
                continue
            if not has_reduce_motion_guard(code_only, match.start()):
                add("reduce-motion-guard", match.start(), "guard animations with accessibilityReduceMotion")

        for match in re.finditer(r"\.easeIn\b", code_only):
            add("no-ease-in", match.start(), "use .easeOut or linear interpolation instead of .easeIn")

        for match in re.finditer(r"\.scaleEffect\s*\(|\.(?:bouncy|snappy)\b", code_only):
            add("no-bouncy-scale-outside-design", match.start(), "keep bouncy/snappy presets and scaleEffect transitions inside Design/")

        for match in re.finditer(r"\.blur\s*\(", code_only):
            blur_end = find_matching(code_only, code_only.find("(", match.start()))
            blur_arg = code_only[match.start() : blur_end]
            chain = extract_modifier_chain(code_only, blur_end)
            dynamic_or_anim = ".animation(" in chain or "?" in blur_arg or any(
                "withAnimation" in code_only[s:e] for s, e in enclosing_scopes(code_only, match.start())
            )
            if dynamic_or_anim:
                add("no-animated-blur", match.start(), "avoid animated or state-driven .blur(...) transitions")

        if is_swiftui:
            for match in re.finditer(
                r"\.repeatForever\b|\bTimelineView\s*\(\s*\.(?:animation|periodic|everyMinute)\b|\bTimer\s*\.\s*publish\s*\(",
                code_only,
            ):
                add("idle-wakeup", match.start(), "continuous animation/timer wake primitive forbidden in views")

            for match in re.finditer(r"\bDispatchQueue\s*\.\s*main\s*\.\s*asyncAfter\s*\(", code_only):
                add("no-async-after-choreography", match.start(), "do not use DispatchQueue.main.asyncAfter for view choreography")

        # 6. Anti-slop & stock-control rules.
        surface_hits = list(re.finditer(r"\.glassEffect\s*\(|\.\w*Material\b|\bNSVisualEffectView\b|\bInterfaceSurface\s*\(", code_only))
        if len(surface_hits) >= 3:
            add("max-glass-surfaces", surface_hits[2].start(), f"{len(surface_hits)} glass/material surfaces in one file (max 2)")

        for match in re.finditer(r"\.shadow\s*\(", code_only):
            call_end = find_matching(code_only, code_only.find("(", match.start()))
            args = code_only[match.start() : call_end]
            color_expr = parse_top_level_shadow_color(args)
            if color_expr and color_expr not in ALLOWED_SHADOW_COLORS:
                add("no-colored-glow-shadow", match.start(), f"avoid colored glow shadow ({color_expr})")

        for match in re.finditer(r"\bCircle\s*\(\s*\)", code_only):
            chain = extract_modifier_chain(code_only, match.end())
            frame_m = re.search(r"\.frame\s*\(([^)]*)\)", chain)
            if frame_m and (".fill(" in chain or ".foregroundStyle(" in chain):
                dims = [float(x) for x in re.findall(r"(?:width|height)\s*:\s*([0-9]+(?:\.[0-9]+)?)", frame_m.group(1))]
                if dims and max(dims) <= 12:
                    add("no-decorative-status-dot", match.start(), "avoid decorative Circle status dot")

        for match in re.finditer(r"\bScrollView\b", code_only):
            sv_end = consume_call_tail(code_only, match.end())
            body = code_only[match.start() : sv_end]
            if re.search(r"\b(?:VStack|HStack)\b", body) and not re.search(r"\b(?:LazyVStack|LazyHStack|List)\b", body):
                for stk in re.finditer(r"\b(?:VStack|HStack)\b", body):
                    stk_end = consume_call_tail(body, stk.end())
                    stk_body = body[stk.start() : stk_end]
                    masked_chars = list(stk_body)
                    for sub in re.finditer(r"\b(?:Picker|Menu)\b", stk_body):
                        sub_end = consume_call_tail(stk_body, sub.end())
                        for k in range(sub.start(), sub_end):
                            if masked_chars[k] != "\n":
                                masked_chars[k] = " "
                    if re.search(r"\bForEach\s*\(", "".join(masked_chars)):
                        add("no-unvirtualized-scroll", match.start() + stk.start(), "use LazyVStack/LazyHStack or List inside ScrollView ForEach loops")
                        break

        for match in re.finditer(r"\.ignoresSafeArea\s*\(", code_only):
            call_end = find_matching(code_only, code_only.find("(", match.start()))
            args = code_only[match.start() : call_end]
            if (".all" in args or re.fullmatch(r"\.ignoresSafeArea\s*\(\s*\)", args)) and not is_inside_background(code_only, match.start()):
                add("no-non-background-ignores-safe-area", match.start(), "restrict .ignoresSafeArea(.all) to background layers")

        for match in re.finditer(rf"\b(?:{'|'.join(STOCK_CONTROLS)})\s*\(", code_only):
            ctl_end = consume_call_tail(code_only, code_only.find("(", match.start()))
            chain = extract_modifier_chain(code_only, ctl_end)
            for mod in VISUAL_CHROME_MODS:
                if re.search(rf"\.{mod}\s*(?:\(|\{{)", chain):
                    add("no-stock-control-restyling", match.start(), f"keep stock control unstyled beyond layout modifiers (found .{mod})")
                    break

        if is_swiftui:
            for match in re.finditer(r"\.font\s*\(\s*\.system\s*\(\s*size\s*:", code_only):
                add("dynamic-type-swiftui", match.start(), "use Dynamic Type text styles instead of fixed .font(.system(size:))")

        # 7. macOS focus rules.
        for match in re.finditer(r"\.becomeFirstResponder\s*\(\s*\)", code_only):
            add("no-become-first-responder", match.start(), "use window.makeFirstResponder(...) or @FocusState instead of .becomeFirstResponder()")

        representables = set(re.findall(r"\b(?:struct|class)\s+([A-Za-z_]\w*)\s*:\s*[^\{]*\bNSViewRepresentable\b", code_only))
        focus_targets = ["Button"] + sorted(representables)
        for match in re.finditer(rf"\b(?:{'|'.join(focus_targets)})\b", code_only):
            target_name = match.group(0)
            after_name = skip_ws(code_only, match.end())
            if after_name >= len(code_only) or code_only[after_name] not in "({":
                continue
            ctl_end = consume_call_tail(code_only, after_name)
            chain = extract_modifier_chain(code_only, ctl_end)
            if ".focusable(" in chain:
                add("no-focusable-on-button-or-representable", match.start(), f"remove redundant .focusable() on {target_name}")

        for match in re.finditer(r"\.focusEffectDisabled\s*\(", code_only):
            call_open = code_only.find("(", match.start())
            call_end = find_matching(code_only, call_open)
            arg = code_only[call_open + 1 : call_end - 1].strip()
            if arg != "false":
                # Inspect the full modifier chain on the enclosing view expression.
                line_end = code_only.find("\n\n", call_end)
                scope_tail = code_only[call_end : min(len(code_only), call_end + 350 if line_end == -1 else line_end)]
                has_ring = bool(re.search(r"\.(?:overlay|stroke|strokeBorder|border)\b", scope_tail) and re.search(r"focus|outline|FocusState", code_only[max(0, match.start() - 400) : min(len(code_only), call_end + 350)]))
                if not has_ring:
                    add("focus-effect-disabled-needs-ring", match.start(), "pair .focusEffectDisabled() with an explicit focus ring overlay")

        if "NSPanel" in code_only and not (".nonactivatingPanel" in code_only or "becomesKeyOnlyIfNeeded" in code_only):
            for match in re.finditer(r"\.makeKeyAndOrderFront\s*\(|\bmakeKeyAndOrderFront\s*\(", code_only):
                add("panel-key-without-nonactivating", match.start(), "NSPanel makeKeyAndOrderFront requires .nonactivatingPanel or becomesKeyOnlyIfNeeded")

        if "autorecalculatesKeyViewLoop" in code_only and re.search(r"\.nextKeyView\s*=", code_only):
            m = re.search(r"\.nextKeyView\s*=", code_only)
            assert m is not None
            add("no-mixed-key-view-loop", m.start(), "do not mix autorecalculatesKeyViewLoop with manual nextKeyView")

    # Parse `// disable-next-line <rule> -- <reason>` suppressions.
    suppressed_lines: dict[int, set[str]] = {}
    extra_findings: list[Finding] = []
    used_suppressions: set[tuple[int, str]] = set()
    suppression_specs: list[tuple[int, str]] = []

    for ln, comment in sorted(line_comments.items()):
        m = DIRECTIVE_RE.match(comment)
        if not m:
            continue
        payload = m.group(1).strip()
        if "--" not in payload:
            extra_findings.append(Finding(rel, ln, "floor", "suppression-reason", "disable-next-line requires '-- <reason>'"))
            continue
        rule_part, reason = payload.split("--", 1)
        rule_id = rule_part.strip()
        reason = reason.strip()
        if not rule_id or " " in rule_id:
            extra_findings.append(Finding(rel, ln, "floor", "suppression-reason", "invalid disable-next-line rule name"))
            continue
        if len(reason) < 4:
            extra_findings.append(Finding(rel, ln, "floor", "suppression-reason", f"provide a clear reason after '--' for suppressing {rule_id}"))
            continue
        if rule_id not in RULE_TIERS:
            extra_findings.append(Finding(rel, ln, "floor", "suppression-unknown-rule", f"unknown rule '{rule_id}' in disable-next-line"))
            continue
        suppressed_lines.setdefault(ln + 1, set()).add(rule_id)
        suppression_specs.append((ln + 1, rule_id))

    kept: list[Finding] = []
    for f in raw_findings:
        if f.rule in suppressed_lines.get(f.line, ()):
            used_suppressions.add((f.line, f.rule))
        else:
            kept.append(f)

    for target_ln, rule_id in suppression_specs:
        if (target_ln, rule_id) not in used_suppressions:
            extra_findings.append(Finding(rel, target_ln - 1, "floor", "suppression-unused", f"unused disable-next-line for {rule_id}"))

    all_findings = kept + extra_findings
    all_findings.sort(key=lambda item: (item.line, item.rule))
    return all_findings


def verify_tokens_and_contrast(design: Path, *, write_mapping: bool) -> tuple[dict[str, tuple[str, tuple[float, float, float]]], list[Finding]]:
    token_file = design / "tokens.json"
    raw = token_file.read_bytes()
    digest = hashlib.sha256(raw).hexdigest()
    if (design / "tokens.sha256").read_text(encoding="utf-8") != f"{digest}  tokens.json\n":
        sys.exit("The pinned role tokens changed")

    tokens = json.loads(raw)
    if list(tokens) != EXPECTED_KEYS:
        sys.exit("The file must contain only the audited role tokens")

    findings: list[Finding] = []
    token_colors: dict[str, tuple[str, tuple[float, float, float]]] = {}
    mapping = ["// Generated from the pinned role tokens.", "import SwiftUI", "", "enum RoleTokens {"]

    secondary_fg = (235 / 255.0, 235 / 255.0, 245 / 255.0, 0.60)
    primary_fg = (1.0, 1.0, 1.0)

    for name in COLORS:
        value = tokens[name]
        rgba = parse_hex_rgba(str(value))
        if rgba is None:
            sys.exit(f"Invalid surface token {name}")
        composited = composite_over_black(rgba)
        token_colors[name] = (str(value), composited)
        p_ratio = contrast_ratio(primary_fg, composited)
        s_ratio = contrast_ratio(composite_fg_over_bg(secondary_fg, composited), composited)
        if p_ratio < 4.5 or s_ratio < 4.5:
            findings.append(
                Finding(
                    "Design/tokens.json",
                    1,
                    "floor",
                    "wcag-contrast",
                    f"{name} ({value}) over #000000 fails WCAG AA dark contrast (primary {p_ratio:.2f}:1, secondary {s_ratio:.2f}:1; need >= 4.5:1)",
                )
            )
        r_i, g_i, b_i = round(rgba[0] * 255), round(rgba[1] * 255), round(rgba[2] * 255)
        if rgba[3] < 1.0:
            mapping.append(f"    static let {name} = Color(red: {r_i}/255.0, green: {g_i}/255.0, blue: {b_i}/255.0, opacity: {rgba[3]:.4f})")
        else:
            mapping.append(f"    static let {name} = Color(red: {r_i}/255.0, green: {g_i}/255.0, blue: {b_i}/255.0)")

    for name in POINTS:
        mapping.append(f"    static let {name}: CGFloat = {tokens[name]}")
    for name in DURATIONS:
        mapping.append(f"    static let {name}: TimeInterval = {tokens[name]}")
    mapping_text = "\n".join([*mapping, "}", ""])

    swift = design / "RoleTokens.swift"
    if write_mapping:
        swift.write_text(mapping_text, encoding="utf-8")
    elif swift.read_text(encoding="utf-8") != mapping_text:
        sys.exit("The Swift mapping differs from the pinned role tokens")

    return token_colors, findings


def compare_baseline(findings: list[Finding], baseline_path: Path, *, no_baseline: bool, write_baseline: bool) -> tuple[list[Finding], list[str]]:
    non_baselineable = [f for f in findings if not RULE_TIERS[f.rule][1]]
    baselineable = [f for f in findings if RULE_TIERS[f.rule][1]]

    actual_counts: dict[str, dict[str, int]] = {}
    for f in baselineable:
        by_rule = actual_counts.setdefault(f.file, {})
        by_rule[f.rule] = by_rule.get(f.rule, 0) + 1
    normalized_actual = {
        file: {rule: actual_counts[file][rule] for rule in sorted(actual_counts[file])}
        for file in sorted(actual_counts)
    }

    if write_baseline:
        if non_baselineable:
            return non_baselineable, ["Cannot write baseline while non-baselineable Floor errors exist."]
        baseline_path.write_text(json.dumps(normalized_actual, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        return [], []

    if no_baseline:
        return findings, []

    baseline: dict[str, dict[str, int]] = {}
    if baseline_path.exists():
        baseline = json.loads(baseline_path.read_text(encoding="utf-8"))

    actionable: list[Finding] = list(non_baselineable)
    tighten_notes: list[str] = []

    for file, rules in normalized_actual.items():
        base_rules = baseline.get(file, {})
        file_findings = [f for f in baselineable if f.file == file]
        for rule, count in rules.items():
            allowed = base_rules.get(rule, 0)
            if count > allowed:
                extra = count - allowed
                matching = [f for f in file_findings if f.rule == rule]
                actionable.extend(matching[-extra:])
            elif count < allowed:
                tighten_notes.append(f"{file}: tighten tokens-baseline.json [{rule}: {count} < {allowed}]")

    for file, base_rules in sorted(baseline.items()):
        actual_rules = normalized_actual.get(file, {})
        for rule, allowed in sorted(base_rules.items()):
            if allowed > 0 and actual_rules.get(rule, 0) == 0:
                tighten_notes.append(f"{file}: tighten tokens-baseline.json [{rule}: 0 < {allowed}]")

    return actionable, tighten_notes


def main(argv: Optional[list[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Verify design tokens and Swift UI quality gates.")
    parser.add_argument("--write-mapping", action="store_true", help="Regenerate RoleTokens.swift from tokens.json")
    parser.add_argument("--write-baseline", action="store_true", help="Record current baselineable findings into tokens-baseline.json")
    parser.add_argument("--no-baseline", action="store_true", help="Fail on all findings regardless of tokens-baseline.json")
    parser.add_argument("--root", type=Path, default=None, help="Swift source root (defaults to parent of Design/)")
    parser.add_argument("--json", action="store_true", help="Emit JSON output on stdout")
    args = parser.parse_args(argv)

    design = Path(__file__).resolve().parent
    scan_root = (args.root or design.parent).resolve()
    token_colors, token_findings = verify_tokens_and_contrast(design, write_mapping=args.write_mapping)

    findings: list[Finding] = list(token_findings)
    design_tests = design / "tests"
    for path in sorted(scan_root.rglob("*.swift")):
        if path.is_relative_to(design_tests):
            continue
        rel = str(path.relative_to(scan_root))
        findings.extend(inspect_swift_file(path, rel, token_colors))

    baseline_path = design / "tokens-baseline.json"
    actionable, tighten_notes = compare_baseline(
        findings, baseline_path, no_baseline=args.no_baseline, write_baseline=args.write_baseline
    )
    failed = bool(actionable or tighten_notes)

    if args.json:
        payload = {
            "findings": [asdict(f) for f in findings],
            "actionable": [asdict(f) for f in actionable],
            "tighten": tighten_notes,
        }
        print(json.dumps(payload, indent=2))
    else:
        for f in actionable:
            print(f.format_line(), file=sys.stderr)
        for note in tighten_notes:
            print(note, file=sys.stderr)

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
