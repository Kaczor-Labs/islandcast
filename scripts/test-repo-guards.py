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

    def test_rejects_glib_timers_and_ticks_unless_allowlisted(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            allowed = "glib::timeout_add_local_once(deadline, expire);"
            (root / "ui.rs").write_text(
                "fn a() { glib::timeout_add(delay, tick); }\n"
                "fn b() { glib::timeout_add_local(delay, tick); }\n"
                "fn c() { glib::timeout_add_seconds(1, tick); }\n"
                "fn d() { glib::timeout_add_seconds_local (1, tick); }\n"
                "fn e() { glib::timeout_add_once(delay, tick); }\n"
                "fn f() { glib::timeout_add_local_once(delay, tick); }\n"
                "fn g() { widget.add_tick_callback(move |_, _| glib::ControlFlow::Continue); }\n"
                "fn h() { let _ = glib::interval_stream(delay); }\n"
                f"{allowed}\n"
                "// glib::timeout_add_local(delay, tick) and add_tick_callback( are named in a comment.\n"
                "const NOTE: &str = \"widget.add_tick_callback(f)\";\n"
                "fn i() { glib::timeout_add_local_full(delay, tick); }\n"
                "fn j() { glib::timeout_add_seconds_full(1, tick); }\n"
                "fn k() { let _ = glib::interval_stream_seconds(1); }\n"
                "async fn l() { glib::timeout_future(delay).await; }\n"
                "async fn m() { glib::timeout_future_seconds(1).await; }\n"
                "fn n() { let _ = glib::timeout_source_new(delay, None, Priority::DEFAULT, tick); }\n"
                "fn o() { let _ = glib::timeout_source_new_seconds(1, None, Priority::DEFAULT, tick); }\n",
                encoding="utf-8",
            )
            subprocess.run(["git", "add", "ui.rs"], cwd=root, check=True)

            result = run_guard(root, f"ui.rs\t{allowed}\n")
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertEqual(
                [line.split(": ", 1)[0] for line in result.stderr.splitlines()],
                [f"ui.rs:{line}" for line in [*range(1, 9), *range(12, 19)]],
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
