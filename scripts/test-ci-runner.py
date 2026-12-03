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


if __name__ == "__main__":
    unittest.main()
