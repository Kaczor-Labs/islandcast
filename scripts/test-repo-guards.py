import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


GUARD = Path(__file__).with_name("repo-guards.py").resolve()


def run_guard(root, allowlist=""):
    guard = root / GUARD.name
    guard.write_bytes(GUARD.read_bytes())
    (root / "repo-guards.allow").write_text(allowlist, encoding="utf-8")
    return subprocess.run([sys.executable, guard], cwd=root, capture_output=True, text=True)


class RepoGuardsTest(unittest.TestCase):
    def test_rejects_tracked_leaks_and_background_timers(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            (root / "work.rs").write_text(
                "fn worker() { loop { std::thread::sleep(delay); } }\n"
                "fn ticker() { let _ = tokio::time::interval(delay); }\n"
                "use std::thread::sleep as pause;\n"
                "#[cfg(all(unix, test))]\nmod tests { fn sample() { std::thread::sleep(delay); } }\n"
                "// Timer::interval(delay) is reserved for active jobs.\n",
                encoding="utf-8",
            )
            (root / "Work.swift").write_text(
                "let timer = Timer.scheduledTimer(\n    withTimeInterval: 1, repeats: true\n) { _ in }\n"
                "let once = Timer.scheduledTimer(withTimeInterval: 1, repeats: false) { _ in }\n"
                "func poll() { DispatchQueue.main.asyncAfter(deadline: .now() + 1) { poll() } }\n",
                encoding="utf-8",
            )
            (root / "sample.md").write_text(
                " see /" "home/fixture-account/project\n"
                " see ~/" ".config/workstation-tool\n",
                encoding="utf-8",
            )
            (root / "scratch.md").write_text("/" "Users/fixture-account/scratch", encoding="utf-8")
            (root / "worker.sh").write_text("while true; do sleep 1; done\n", encoding="utf-8")
            subprocess.run(
                ["git", "add", "work.rs", "Work.swift", "sample.md", "worker.sh"], cwd=root, check=True,
            )

            result = run_guard(root)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertCountEqual(
                [line.split(": ", 1)[0] for line in result.stderr.splitlines()],
                [
                    "work.rs:1", "work.rs:2", "work.rs:3", "Work.swift:2", "Work.swift:5",
                    "sample.md:1", "sample.md:2", "worker.sh:1",
                ],
            )

    def test_rejects_unused_wake_allowlist_entries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            site = "fn pause() { std::thread::sleep(delay); }"
            (root / "work.rs").write_text(site + "\n", encoding="utf-8")
            subprocess.run(["git", "add", "work.rs"], cwd=root, check=True)

            result = run_guard(root, f"work.rs\t{site}\nwork.rs\t{site}\n")
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertEqual(result.stderr.strip(), "repo-guards.allow:2: unused wake allowlist entry for work.rs")
