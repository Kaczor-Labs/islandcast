#!/usr/bin/env python3
"""Verify the pinned role tokens, their Swift mapping and UI literal policy."""

import hashlib
import json
from pathlib import Path
import re
import sys

design = Path(__file__).resolve().parent
token_file = design / "tokens.json"
raw = token_file.read_bytes()
digest = hashlib.sha256(raw).hexdigest()
if (design / "tokens.sha256").read_text() != f"{digest}  tokens.json\n":
    sys.exit("The pinned role tokens changed")

tokens = json.loads(raw)
colors = ("islandSurface", "launcherSurface", "settingsSurface")
radii = ("launcherRadius", "launcherRowRadius", "launcherKeycapRadius", "settingsHighlightRadius")
motion = ("settingsHighlightFade",)
if list(tokens) != ["generation", *colors, *radii, *motion]:
    sys.exit("The file must contain only the audited role tokens")

mapping = ["// Generated from the pinned role tokens.", "import SwiftUI", "", "enum RoleTokens {"]
for name in colors:
    value = tokens[name]
    if not re.fullmatch(r"#[a-f0-9]{6}", value):
        sys.exit(f"Invalid surface token {name}")
    red, green, blue = bytes.fromhex(value[1:])
    mapping.append(f"    static let {name} = Color(red: {red}/255.0, green: {green}/255.0, blue: {blue}/255.0)")
for name in radii:
    mapping.append(f"    static let {name}: CGFloat = {tokens[name]}")
for name in motion:
    mapping.append(f"    static let {name}: TimeInterval = {tokens[name]}")
mapping = "\n".join([*mapping, "}", ""])
swift = design / "RoleTokens.swift"
if sys.argv[1:] == ["--write-mapping"]:
    swift.write_text(mapping)
elif swift.read_text() != mapping:
    sys.exit("The Swift mapping differs from the pinned role tokens")

color_names = r"(?:black|white|gray|red|green|blue|orange|yellow|pink|purple|mint|cyan|brown|teal|indigo)"
color_components = (
    r"(?:red|white|hue|srgbRed|calibratedRed|deviceRed|displayP3Red|calibratedWhite|deviceWhite)"
)
number = r"[+-]?(?:\d|\.\d)"
forbidden = re.compile("|".join((
    rf"\b(?:Color|NSColor)\s*\(\s*(?:\.\w+\s*,\s*)?{color_components}\s*:",
    rf"\bColor\s*\(\s*nsColor\s*:\s*\.{color_names}\b",
    r"#[0-9a-fA-F]{6,8}\b",
    rf"\b(?:Color|NSColor)\s*\.\s*{color_names}\b",
    rf"\.(?:foregroundStyle|foregroundColor|fill|stroke|tint|background)\s*\(\s*\.{color_names}\b",
    rf"\b(?:cornerRadius|radius|duration|animationDuration)\s*[:=(]\s*{number}",
    rf"\.(?:spring|interactiveSpring|interpolatingSpring)\s*\(\s*response\s*:\s*{number}",
)))
for path in sorted(design.parent.rglob("*.swift")):
    if path.is_relative_to(design):
        continue
    source = path.read_text()
    if match := forbidden.search(source):
        line = source.count("\n", 0, match.start()) + 1
        sys.exit(f"{path.relative_to(design.parent)}:{line}: use a design role token")
