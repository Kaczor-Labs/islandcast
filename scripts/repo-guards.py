"""Check tracked files for local paths and unapproved wake primitives."""

from collections import defaultdict, deque
import os
from pathlib import Path
import re
import subprocess
import sys


LOCAL_PATH = re.compile(
    r"""(?<![\w./-])(?:/(?:Users|home|root|Volumes|(?:private/)?var/folders|opt/homebrew)/"""
    r"""|~/\.(?:config|local|ssh|aws|cache|bun|npm-global|gnupg|kube)(?![\w.-])|[A-Z]:\\+Users\\+)"""
    r"""[^\s"'<>),;`\x00]*""",
    re.IGNORECASE,
)
FIXTURE_ACCOUNTS = {
    "crates/app/examples/clipboard/shots.rs": {"sam"},
    "crates/core/src/clipboard/screen.rs": {"sam", "samantha"},
    "crates/core/src/clipboard/tests/commands.rs": {"user"},
    "crates/core/src/file_search/query.rs": {"test"},
    "crates/core/src/launcher/palette_tests.rs": {"example"},
    "crates/core/src/launcher/search_scopes.rs": {"sample", "sampler"},
    "crates/core/tests/quicklinks.rs": {"example"},
    "crates/mac/src/file_search/ignores.rs": {"example"},
    "crates/ui/src/clipboard/tests.rs": {"sam"},
    "crates/ui/src/file_search/tests.rs": {"example"},
}
PORTABLE_PATHS = {
    r"~/[.]config/islandcast/commands/?": {
        "README.md", "crates/mac/src/script_commands/mod.rs", "docs/features/script-commands.md",
    },
    r"~/[.]config": {"crates/ui/src/file_search/settings.rs"},
    r"~/[.]local/state/islandcast/island[.]sock": {
        "crates/mac/src/ipc/mod.rs", "docs/features/push-ipc.md",
    },
    r"~/[.](?:local|bun|npm-global)/bin": {"docs/features/ai-usage.md"},
    r"/opt[/]homebrew/bin(?:/tailscale)?": {
        "crates/core/src/ai_usage/mod.rs", "crates/core/src/ai_usage/tests.rs",
        "crates/core/src/archives/process.rs", "crates/core/src/taildrop/mod.rs",
        "crates/mac/src/downloads_extras/mod.rs", "docs/features/ai-usage.md",
    },
    r"~/[.]cache": {"crates/core/src/file_search/policy.rs"},
    r"/[V]olumes/\{name\}": {"crates/app/examples/shots/island_pages.rs"},
    r"/[V]olumes/Media": {"crates/core/src/file_search/mod.rs"},
    r"/[V]olumes/Backup": {"crates/core/src/file_search/policy.rs"},
    r"/[V]olumes/(?:Server|Dock|Image|Data|Odd)": {"crates/core/src/system_monitor/tests.rs"},
    r"/[V]olumes/Stick": {
        "crates/core/src/system_monitor/tests.rs", "crates/ui/src/system_monitor/tests.rs",
    },
}

WAKE = {
    ".rs": re.compile(
        r"\b(?:thread|time|libc)\s*::\s*(?:sleep|usleep|nanosleep|park_timeout|interval(?:_at)?)\b"
        r"|\b(?:Timer|Interval)\s*::\s*(?:after|interval|interval_at)\b"
        r"|\.(?:timer|recv_timeout|wait_timeout)\s*\("
        r"|\b(?:scheduledTimerWithTimeInterval\w*|timerWithTimeInterval\w*|CFRunLoopTimerCreate\w*"
        r"|CVDisplayLinkCreate\w*|dispatch_after|mac\s*::\s*after)\s*\("
    ),
    ".swift": re.compile(
        r"\brepeats\s*:\s*(?!\s*(?:false\s*[,)]))(?=\S)"
        r"|\b(?:Task|Thread)\s*\.\s*sleep\s*\("
        r"|\b(?:Timer\s*\.\s*publish|CADisplayLink|displayLink|CFRunLoopTimerCreate\w*|makeTimerSource"
        r"|dispatch_after|asyncAfter|sleep|usleep|nanosleep)\s*\("
        r"|\bTimelineView\s*\(\s*\.periodic\b"
    ),
    ".py": re.compile(r"\b(?:(?:asyncio|time)\s*\.\s*sleep|threading\s*\.\s*Timer)\s*\("),
    ".sh": re.compile(r"(?:^|[;&|])[ \t]*(?:(?:do|then)[ \t]+)?sleep[ \t]+", re.MULTILINE),
    ".js": re.compile(r"\bsetInterval\s*\("),
}
COMMENTS_AND_STRINGS = re.compile(
    r'//[^\n]*|/\*[\s\S]*?\*/|r(?P<hash>#+)"[\s\S]*?"(?P=hash)'
    r'|"(?:\\[\s\S]|[^"\\])*"|\'(?:\\.|[^\'\\\n])\''
)
RUST_TEST = re.compile(
    r"#\s*\[\s*(?:test|cfg\s*\(\s*(?:test|all\(\s*(?:[^,()\]]+,\s*)*test\b[^\]]*\))\s*\))\s*\]"
    r"(?:\s*#\[[^\]]*\])*\s*[^;{}]*\{"
)
BRACE = re.compile(r"[{}]")


def blank(text):
    return re.sub(r"[^\n]", " ", text)


def production_rust(text):
    pieces = []
    start = 0
    for test in RUST_TEST.finditer(text):
        if test.start() < start:
            continue
        depth = 1
        for brace in BRACE.finditer(text, test.end()):
            depth += 1 if brace[0] == "{" else -1
            if depth == 0:
                end = brace.end()
                pieces.extend((text[start:test.start()], blank(text[test.start():end])))
                start = end
                break
    return "".join(pieces) + text[start:]


def allowed_path(file, value):
    value = value.rstrip(".")
    account = re.match(r"/(?:Users|home)/([^/]+)(?:/|$)", value, re.IGNORECASE)
    if account and account[1].lower() in FIXTURE_ACCOUNTS.get(file, ()):
        return ".." not in value.split("/")
    return any(file in files and re.fullmatch(pattern, value)
               for pattern, files in PORTABLE_PATHS.items())


def wake_sites(file, text):
    path = Path(file)
    if (path.suffix not in WAKE
            or {"tests", "examples", "benches"}.intersection(part.lower() for part in path.parts)
            or re.search(r"(?:^test[-_]|(?:^|_)tests?\.rs$|Tests\.swift$)", path.name)):
        return
    code = text
    if path.suffix in {".rs", ".swift", ".js"}:
        code = COMMENTS_AND_STRINGS.sub(lambda match: blank(match[0]), text)
    if path.suffix == ".rs":
        code = production_rust(code)
    lines = text.split("\n")
    for match in WAKE[path.suffix].finditer(code):
        line = code.count("\n", 0, match.start())
        yield line + 1, lines[line].strip()


def tracked_texts():
    names = subprocess.check_output(["git", "ls-files", "-z", "--cached"])
    for name in sorted(set(names.split(b"\0")) - {b""}):
        file = os.fsdecode(name)
        path = Path(file)
        if path.is_symlink():
            yield file, os.readlink(path)
        elif path.is_file():
            yield file, path.read_bytes().decode("utf-8", errors="surrogateescape")


def main():
    allowlist = Path(__file__).with_name("repo-guards.allow")
    allowed = defaultdict(deque)
    for number, entry in enumerate(allowlist.read_text(encoding="utf-8").splitlines(), 1):
        if entry and not entry.startswith("#"):
            file, site = entry.split("\t", 1)
            allowed[file, site].append(number)
    failed = False
    for file, text in tracked_texts():
        for line, site in wake_sites(file, text):
            key = (file, site)
            if allowed.get(key):
                allowed[key].popleft()
            else:
                print(f"{file}:{line}: unapproved wake primitive", file=sys.stderr)
                failed = True
        for line, source in enumerate(text.split("\n"), 1):
            # Normalize file URLs so the same checks apply as for plain paths.
            source = re.sub(r"(?i)file://(?:localhost)?(?=/)", " ", source)
            for path in LOCAL_PATH.finditer(source):
                if not allowed_path(file, path[0]):
                    print(f"{file}:{line}: local environment path", file=sys.stderr)
                    failed = True
    for (file, _), numbers in allowed.items():
        for number in numbers:
            print(f"{allowlist.name}:{number}: unused wake allowlist entry for {file}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
