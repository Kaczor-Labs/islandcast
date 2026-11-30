#!/usr/bin/env python3
"""Refuse a step until this session has loaded the skill AGENTS.md names for it."""
import json
import sys

event = json.load(sys.stdin)
tool_input = event.get("tool_input", {})
path = tool_input.get("file_path", "")

needed = []
if path.endswith(".rs"):
    needed.append("rust-best-practices")
    if "/crates/ui/" in path or "/crates/app/" in path:
        needed.append("gpui-kit")
elif "gh pr create" in tool_input.get("command", ""):
    needed.append("rust-review")
if not needed:
    sys.exit(0)

loaded = set()
try:
    with open(event["transcript_path"], encoding="utf-8") as transcript:
        for line in transcript:
            if '"Skill"' not in line:
                continue
            try:
                parts = json.loads(line)["message"]["content"]
            except (ValueError, KeyError, TypeError):
                continue
            for part in parts if isinstance(parts, list) else []:
                if isinstance(part, dict) and part.get("type") == "tool_use" and part.get("name") == "Skill":
                    loaded.add(str(part.get("input", {}).get("skill", "")).split(":")[-1])
except (OSError, KeyError):
    sys.exit(0)  # No readable transcript: nothing to judge by.

missing = [skill for skill in needed if skill not in loaded]
if missing:
    print(f"Load {' and '.join(missing)} with the Skill tool, then repeat this step.", file=sys.stderr)
    sys.exit(2)
