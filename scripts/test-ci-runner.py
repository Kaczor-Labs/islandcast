import json
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
from textwrap import dedent
import unittest

WORKFLOWS = Path(__file__).resolve().parent.parent / ".github/workflows"
REPO = "owner/islandcast"
TOKEN = re.compile(r"\s*(?:('(?:[^']|'')*')|(==|!=|&&|\|\||[!(),])|([A-Za-z_][\w.-]*))")


def evaluate(expression, context):
    tokens = []
    position = 0
    while position < len(expression.rstrip()):
        match = TOKEN.match(expression, position)
        if not match:
            raise ValueError(f"cannot parse {expression[position:]!r}")
        tokens.append(match.groups())
        position = match.end()
    index = 0

    def peek():
        return tokens[index] if index < len(tokens) else (None, None, None)

    def take(operator=None):
        nonlocal index
        token = peek()
        if operator is not None and token[1] != operator:
            raise ValueError(f"expected {operator!r} in {expression!r}")
        index += 1
        return token

    def primary():
        string, operator, name = take()
        if string is not None:
            return string[1:-1].replace("''", "'")
        if operator == "(":
            value = either()
            take(")")
            return value
        if operator == "!":
            return not primary()
        if name == "fromJSON" and peek()[1] == "(":
            take("(")
            value = json.loads(either())
            take(")")
            return value
        if name in ("always", "cancelled", "failure", "success") and peek()[1] == "(":
            take("(")
            take(")")
            status = context.get("status", {"success": True, "failure": False})
            return {"always": True, "cancelled": False}.get(name, status.get(name))
        if name in ("true", "false", "null"):
            return json.loads(name)
        value = context
        for part in name.split("."):
            value = value.get(part) if isinstance(value, dict) else None
        return value

    def comparison():
        left = primary()
        while peek()[1] in ("==", "!="):
            equal = take()[1] == "=="
            right = primary()
            if isinstance(left, str) and isinstance(right, str):
                left, right = left.lower(), right.lower()
            left = (left == right) == equal
        return left

    def both():
        left = comparison()
        while peek()[1] == "&&":
            take()
            right = comparison()
            left = right if left else left
        return left

    def either():
        left = both()
        while peek()[1] == "||":
            take()
            right = both()
            left = left if left else right
        return left

    value = either()
    if index != len(tokens):
        raise ValueError(f"trailing tokens in {expression!r}")
    return value


STATUS_CHECK = re.compile(r"\b(?:always|cancelled|failure|success)\s*\(")


def condition(expression, context):
    wrapped = re.fullmatch(r"\s*\$\{\{(.*)\}\}\s*", expression)
    expression = (wrapped[1] if wrapped else expression).strip()
    # GitHub runs a job whose if has no status check only when every needed job succeeded.
    if STATUS_CHECK.search(expression) is None:
        expression = f"success() && ({expression})"
    return bool(evaluate(expression.strip(), context))


def jobs():
    workflow = (WORKFLOWS / "ci.yml").read_text().partition("\njobs:\n")[2]
    parts = re.split(r"^  ([\w-]+):$", workflow, flags=re.MULTILINE)[1:]
    return {name: (re.search(r"^    if: (.+)$", body, re.MULTILINE),
                   re.search(r"^    needs: (.+)$", body, re.MULTILINE), body)
            for name, body in zip(parts[::2], parts[1::2])}


def runner(runs_on, context):
    expression = re.fullmatch(r"\$\{\{(.*)\}\}", runs_on.strip())
    return evaluate(expression[1], context) if expression else runs_on.strip()


def pull_request(head_repo):
    return {"event_name": "pull_request", "repository": REPO,
            "event": {"pull_request": {"head": {"repo": head_repo}}}}


TRUSTED = {
    "push": {"event_name": "push", "repository": REPO, "event": {}},
    "same-repository pull request": pull_request({"full_name": REPO, "fork": False}),
}
UNTRUSTED = {
    "fork pull request": pull_request({"full_name": "someone/islandcast", "fork": True}),
    "pull request without head repository": pull_request(None),
    "pull request without fork flag": pull_request({"full_name": "someone/islandcast"}),
    "pull request without full name": pull_request({"fork": False}),
    "pull_request_target from a fork": {
        **pull_request({"full_name": "someone/islandcast", "fork": True}),
        "event_name": "pull_request_target"},
    "workflow_dispatch": {"event_name": "workflow_dispatch", "repository": REPO, "event": {}},
    "workflow_run": {"event_name": "workflow_run", "repository": REPO, "event": {}},
    "schedule": {"event_name": "schedule", "repository": REPO, "event": {}},
}


class WorkflowRunnerTest(unittest.TestCase):
    def test_only_trusted_events_reach_self_hosted_runners(self):
        lines = [(path.name, line.split(":", 1)[1])
                 for path in sorted(WORKFLOWS.glob("*.y*ml"))
                 for line in path.read_text().splitlines() if line.strip().startswith("runs-on:")]
        self.assertTrue(lines)
        self.assertTrue(any("self-hosted" in runs_on for _, runs_on in lines))
        for name, runs_on in lines:
            self.assertTrue(runs_on.strip(), f"{name}: write runs-on on one line")
            for case, context in {**TRUSTED, **UNTRUSTED}.items():
                hosted = "self-hosted" in json.dumps(runner(runs_on, {"github": context}))
                with self.subTest(workflow=name, runs_on=runs_on.strip(), case=case):
                    if case in UNTRUSTED:
                        self.assertFalse(hosted)
                    elif "self-hosted" in runs_on:
                        self.assertTrue(hosted)

    def test_macos_jobs_share_the_fork_safe_runner(self):
        runs_on = {name: re.search(r"^    runs-on: (.+)$", jobs()[name][2], re.MULTILINE)[1]
                   for name in ("macos", "macos-archive")}
        self.assertEqual(runs_on["macos"], runs_on["macos-archive"])
        for case, context in {**TRUSTED, **UNTRUSTED}.items():
            with self.subTest(case=case):
                hosted = "self-hosted" in json.dumps(runner(runs_on["macos-archive"], {"github": context}))
                self.assertEqual(hosted, case in TRUSTED)

    def test_no_workflow_runs_with_privileged_untrusted_triggers(self):
        for path in WORKFLOWS.glob("*.y*ml"):
            text = re.sub(r"#.*", "", path.read_text())
            for trigger in ("pull_request_target", "workflow_run"):
                with self.subTest(workflow=path.name, trigger=trigger):
                    self.assertNotIn(trigger, text)

    def test_macos_runs_headless_rust_tests(self):
        workflow = (WORKFLOWS / "ci.yml").read_text()
        macos = workflow.partition("\n  macos:\n")[2]
        macos = re.split(r"^  [\w-]+:$", macos, maxsplit=1, flags=re.MULTILINE)[0]
        commands = re.findall(r"^      - run: (cargo (?:\$GC )?test .+)$", macos, re.MULTILINE)
        self.assertIn("cargo test -p islandcast-facade --locked", commands)
        mac_targets = "-p islandcast-mac -p islandcast-mac-backup --locked --lib --test romanization"
        self.assertIn(f"cargo test {mac_targets}", commands)
        self.assertIn(f"cargo $GC test {mac_targets} --no-run", commands)

    def test_native_build_directory_is_fresh_for_each_job(self):
        workflow = (WORKFLOWS / "ci.yml").read_text()
        steps = dict(re.findall(
            r"^      - name: (.+)\n(?:        #[^\n]*\n)*        run: \|\n((?: {10}[^\n]*\n)+)",
            workflow, re.MULTILINE,
        ))
        self.assertIn("Allocate native build directory", steps)
        prepare = dedent(steps["Allocate native build directory"])
        with TemporaryDirectory() as runner_temp:
            build_dirs = []
            for attempt in range(2):
                github_env = Path(runner_temp) / f"env-{attempt}"
                subprocess.run(
                    ["bash", "-e", "-o", "pipefail", "-c", prepare],
                    env={**os.environ, "RUNNER_TEMP": runner_temp, "GITHUB_ENV": str(github_env)},
                    check=True,
                )
                variables = dict(line.split("=", 1) for line in github_env.read_text().splitlines())
                build_dir = Path(variables["ISLANDCAST_NATIVE_BUILD_ROOT"])
                self.assertEqual(build_dir.parent, Path(runner_temp))
                self.assertTrue(build_dir.is_dir())
                build_dirs.append(build_dir)
            self.assertNotEqual(*build_dirs)

        debug = '-derivedDataPath "$ISLANDCAST_NATIVE_BUILD_ROOT/debug"'
        self.assertIn(debug, steps["Build native app"])
        self.assertIn(debug, steps["Run hostless Swift tests"])
        self.assertIn('-derivedDataPath "$ISLANDCAST_NATIVE_BUILD_ROOT/release"',
                      steps["Archive native app"])


FULL = {"changes", "linux", "linux-ui", "facade-address-sanitizer", "macos", "macos-archive", "cargo-deny",
        "gitleaks"}
LIGHT = FULL - {"linux-ui", "facade-address-sanitizer", "macos", "macos-archive"}


class DocsOnlyScopeTest(unittest.TestCase):
    def classify(self, paths):
        body = jobs()["changes"][2]
        script = re.search(r"- name: Classify changed paths\n        id: classify\n"
                           r"        run: \|\n((?: {10}[^\n]*\n)+)", body)
        with TemporaryDirectory() as runner_temp:
            Path(runner_temp, "changed-paths").write_bytes(
                b"".join(path.encode() + b"\0" for path in paths))
            output = Path(runner_temp, "output")
            output.touch()
            subprocess.run(["bash", "-e", "-o", "pipefail", "-c", dedent(script[1])], check=True,
                           env={**os.environ, "RUNNER_TEMP": runner_temp, "GITHUB_OUTPUT": str(output)})
            return dict(line.split("=", 1) for line in output.read_text().splitlines())

    def scheduled(self, github, paths=(), changes_fails=False):
        context = {"github": github, "needs": {}}
        results = {}
        ran = set()
        for name, (test, needs, _) in jobs().items():
            needed = [needs[1].strip()] if needs else []
            self.assertIn(needed, ([], ["changes"]))
            outcomes = [results[job] for job in needed]
            context["status"] = {"success": all(outcome == "success" for outcome in outcomes),
                                 "failure": "failure" in outcomes}
            if condition(test[1] if test else "true", context):
                ran.add(name)
                results[name] = "success"
                if name == "changes":
                    outputs = {} if changes_fails else self.classify(paths)
                    results[name] = "failure" if changes_fails else "success"
                    context["needs"]["changes"] = {"result": results[name], "outputs": outputs}
            else:
                results[name] = "skipped"
                context["needs"][name] = {"result": "skipped", "outputs": {}}
        return ran

    def test_every_push_runs_all_jobs(self):
        for ref in ("refs/heads/main", "refs/heads/native-cutover"):
            with self.subTest(ref=ref):
                github = {**TRUSTED["push"], "ref": ref}
                self.assertEqual(self.scheduled(github), FULL - {"changes"})

    def test_pull_request_scope_follows_changed_paths(self):
        cases = {
            ("README.md",): LIGHT,
            ("docs/features/island.md", "NOTICE.md", "LICENSE"): LIGHT,
            ("docs/shots/launcher.png",): LIGHT,
            (): FULL,
            ("AGENTS.md",): FULL,
            ("docs/not-planned.md",): FULL,
            ("docs/features/island.md", "crates/core/src/lib.rs"): FULL,
            ("native/Islandcast/Island/IslandPanel.swift",): FULL,
            ("native/Islandcast.xcodeproj/project.pbxproj",): FULL,
            ("native/README.md",): FULL,
            ("crates/core/README.md",): FULL,
            ("extra/README.md",): FULL,
            ("scripts/paired-bench.py",): FULL,
            (".github/workflows/ci.yml",): FULL,
            (".cargo/config.toml",): FULL,
            ("Cargo.toml",): FULL,
            ("Cargo.lock",): FULL,
            ("deny.toml",): FULL,
            ("rust-toolchain.toml",): FULL,
        }
        for forked in (False, True):
            github = pull_request({"full_name": "someone/islandcast" if forked else REPO, "fork": forked})
            for paths, expected in cases.items():
                with self.subTest(paths=paths, forked=forked):
                    self.assertEqual(self.scheduled(github, paths), expected)

    def test_native_changes_keep_ui_snapshots(self):
        cases = {
            ("native/Islandcast/Island/IslandPanel.swift",): {"native_changed": "true"},
            ("docs/features/island.md", "native/README.md"): {"native_changed": "true"},
            ("crates/linux-ui/src/main.rs",): {"linux_ui_changed": "true"},
            ("design/gtk/obsidian-gtk.css",): {"linux_ui_changed": "true"},
            ("README.md",): {"docs_only": "true"},
            ("crates/core/src/lib.rs",): {},
            ("docs/native/notes.md",): {"docs_only": "true"},
        }
        for paths, expected in cases.items():
            with self.subTest(paths=paths):
                self.assertEqual(self.classify(paths), expected)

    def test_failed_change_check_runs_all_jobs(self):
        github = pull_request({"full_name": REPO, "fork": False})
        self.assertEqual(self.scheduled(github, ("README.md",), changes_fails=True), FULL)

    def test_embedded_files_are_never_docs_only(self):
        root = WORKFLOWS.parent.parent
        sources = subprocess.check_output(["git", "ls-files", "-z", "*.rs"], cwd=root, text=True)
        embedded = set()
        for source in filter(None, sources.split("\0")):
            for name in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]+)"',
                                   (root / source).read_text(encoding="utf-8")):
                embedded.add(os.path.relpath(os.path.normpath(root / source / ".." / name), root))
        self.assertIn("AGENTS.md", embedded)
        for path in sorted(embedded):
            with self.subTest(path=path):
                self.assertNotIn("docs_only", self.classify([path]))


if __name__ == "__main__":
    unittest.main()
