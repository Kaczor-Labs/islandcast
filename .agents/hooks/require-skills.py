#!/usr/bin/env python3
"""Refuse a step until this session has loaded the skill AGENTS.md names for it.

Claude Code and Codex both run this before a tool call. It notes each skill the session loads, then
refuses a Rust edit, a Swift edit under `native/` or `gh pr create` while the skill for that work has
not been loaded.
"""
import json
import os
import re
import sys
import tempfile

event = json.load(sys.stdin)
tool = event.get("tool_name", "")
tool_input = event.get("tool_input")
if not isinstance(tool_input, dict):
    sys.exit(0)
command = str(tool_input.get("command", ""))
path = str(tool_input.get("file_path", ""))

notes = os.path.join(tempfile.gettempdir(), f"islandcast-skills-{event.get('session_id', 'none')}")
try:
    with open(notes, encoding="utf-8") as file:
        loaded = set(file.read().split())
except OSError:
    loaded = set()

# A session loads a skill with the Skill tool, or by reading its SKILL.md.
seen = set(re.findall(r"skills/([\w-]+)/SKILL\.md", f"{command} {path}"))
if tool == "Skill":
    seen.add(str(tool_input.get("skill", "")).split(":")[-1])
if not seen <= loaded:
    loaded |= seen
    with open(notes, "w", encoding="utf-8") as file:
        file.write("\n".join(sorted(loaded)))

if tool == "apply_patch":
    edited = re.findall(r"^\*\*\* (?:Add|Update) File: (.+)$", command, re.MULTILINE)
elif tool in ("Edit", "Write", "MultiEdit"):
    edited = [path]
else:
    edited = []
rust = [file for file in edited if file.endswith(".rs")]

needed = []
if rust:
    needed.append("rust-best-practices")
    if any("crates/ui/" in file or "crates/app/" in file for file in rust):
        needed.append("gpui-kit")
elif tool == "Bash" and "gh pr create" in command:
    needed.append("rust-review")
# `native/` is a whole path component, so `alternative/` needs nothing.
if any(re.search(r"(?:^|/)native/.+\.swift$", file) for file in edited):
    needed.append("ui-verification")

missing = [skill for skill in needed if skill not in loaded]
if missing:
    print(f"Load the skill {' and '.join(missing)} from .agents/skills, then repeat this step.", file=sys.stderr)
    sys.exit(2)
