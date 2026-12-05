from contextlib import redirect_stderr, redirect_stdout
import importlib.util
from io import StringIO
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("idle_measure", Path(__file__).with_name("idle-measure.py"))
idle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(idle)

GOOD = {"valid": True, "problems": [], "memory_mb": 48.2, "cpu_mean_pct": 0.0, "idle_wakeups_per_min": 0.0}


class BudgetTest(unittest.TestCase):
    def test_quiet_small_app_passes(self):
        self.assertEqual(idle.evaluate_budgets(GOOD), {"passed": True, "failures": []})

    def test_each_breach_fails(self):
        cases = {
            "memory_mb": ({"memory_mb": 100.0}, "memory_mb 100.0 not < 100.0"),
            "cpu": ({"cpu_mean_pct": 0.11}, "cpu_mean_pct 0.11 not <= 0.1"),
            "wakeups": ({"idle_wakeups_per_min": 1.5}, "idle_wakeups_per_min 1.5 not <= 1.0"),
            "invalid": ({"valid": False, "problems": ["the app exited"]}, "invalid: the app exited"),
            "missing_memory": ({"memory_mb": None}, "memory_mb missing"),
            "missing_cpu": ({"cpu_mean_pct": None}, "cpu_mean_pct missing"),
            "missing_wakeups": ({"idle_wakeups_per_min": None}, "idle_wakeups_per_min missing"),
        }
        for name, (change, failure) in cases.items():
            with self.subTest(name):
                self.assertEqual(idle.evaluate_budgets({**GOOD, **change}), {"passed": False, "failures": [failure]})

    def test_limits_are_inclusive_except_footprint(self):
        report = {**GOOD, "memory_mb": 99.9, "cpu_mean_pct": 0.1, "idle_wakeups_per_min": 1.0}
        self.assertTrue(idle.evaluate_budgets(report)["passed"])
        self.assertFalse(idle.evaluate_budgets(report, footprint_limit_mb=50.0)["passed"])


def run_main(argv):
    out, err = StringIO(), StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = idle.main(argv)
    return code, [json.loads(line) for line in out.getvalue().splitlines()]


class MainTest(unittest.TestCase):
    def setUp(self):
        patches = [mock.patch.object(idle, "hardware", return_value={}), mock.patch.object(idle.subprocess, "run")]
        self.run_mock = [p.start() for p in patches][1]
        for p in patches:
            self.addCleanup(p.stop)

    def measure_returning(self, *reports):
        return mock.patch.object(idle, "measure", side_effect=list(reports))

    def test_enforce_budgets_exit_codes(self):
        for memory, code, passed in ((48.2, 0, True), (120.0, 1, False)):
            with self.subTest(memory=memory), self.measure_returning({**GOOD}, {**GOOD, "memory_mb": memory}):
                result, lines = run_main(["--binary", "x", "--enforce-budgets"])
                self.assertEqual(result, code)
                self.assertEqual([l["budgets"]["passed"] for l in lines], [True, passed])

    def test_custom_budget_flags_via_cli(self):
        report = {**GOOD, "memory_mb": 75.0, "cpu_mean_pct": 0.05, "idle_wakeups_per_min": 0.5}
        with self.measure_returning({**report}, {**report}):
            result, _ = run_main(["--binary", "x", "--enforce-budgets", "--footprint-limit-mb", "80",
                                  "--idle-cpu-limit-pct", "0.05", "--idle-wakeups-limit-per-min", "0.5"])
        self.assertEqual(result, 0)
        with self.measure_returning({**report}, {**report}):
            result, lines = run_main(["--binary", "x", "--enforce-budgets", "--footprint-limit-mb", "70"])
        self.assertEqual(result, 1)
        self.assertIn("memory_mb 75.0 not < 70.0", lines[0]["budgets"]["failures"])

    def test_without_enforce_budgets_output_is_unchanged(self):
        with self.measure_returning({**GOOD, "memory_mb": 500.0}, {**GOOD}):
            result, lines = run_main(["--binary", "x"])
        self.assertEqual(result, 0)
        self.assertNotIn("budgets", lines[0])

    def test_darwin_guard_rejects_calls_when_libc_unavailable(self):
        with mock.patch.object(idle, "_libc", None):
            with self.assertRaises(RuntimeError):
                idle.rusage(1)
            with mock.patch.object(idle, "launch") as launch, self.assertRaises(RuntimeError):
                idle.measure(mock.MagicMock(app="islandcast", binary="x"), "history-off", {})
            launch.assert_not_called()

    def test_xctrace_command(self):
        self.assertEqual(
            idle.xctrace_command(4242, Path("out.trace"), seconds=7),
            ["xcrun", "xctrace", "record", "--template", "Animation Hitches", "--attach", "4242",
             "--time-limit", "7s", "--output", "out.trace"],
        )
        for bad in ((0, "a.trace", 10), (-5, "a.trace", 10), (12, "", 10), (12, "   ", 10), (12, "a.trace", 0)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                idle.xctrace_command(*bad)

    def test_trace_hitches_runs_xctrace_without_binary(self):
        with mock.patch.object(idle, "measure") as measure:
            self.assertEqual(run_main(["--trace-hitches", "h.trace", "--trace-pid", "42"])[0], 0)
        measure.assert_not_called()
        self.run_mock.assert_called_once_with(idle.xctrace_command(42, "h.trace", 10), check=True)

    def test_trace_hitches_rejects_bad_arguments(self):
        bad_argvs = (
            ["--trace-hitches", "h.trace"],
            ["--trace-hitches", "h.trace", "--trace-pid", "0"],
            ["--trace-hitches", "h.trace", "--trace-pid", "-1"],
            ["--trace-hitches", "", "--trace-pid", "42"],
            ["--trace-hitches", "   ", "--trace-pid", "42"],
            ["--trace-hitches", "h.trace", "--trace-pid", "42", "--trace-seconds", "0"],
            ["--trace-pid", "42", "--binary", "x"],
        )
        for argv in bad_argvs:
            with self.subTest(argv=argv), self.assertRaises(SystemExit) as raised, redirect_stderr(StringIO()):
                idle.main(argv)
            self.assertEqual(raised.exception.code, 2)
        self.run_mock.assert_not_called()


def fake_proc(root, pid=4242, utime=7, stime=5, threads=((3, 1), (10, 2)), rss=51200, pss=40960):
    base = Path(root) / str(pid)
    (base / "task").mkdir(parents=True)
    # A command name with a space and a closing parenthesis, which a naive split misreads.
    rest = ["S", "1", "1", "1", "0", "-1", "4194560", "9", "0", "0", "0", str(utime), str(stime), "0", "0"]
    (base / "stat").write_text(f"{pid} (islandcast ui) x) " + " ".join(rest) + "\n")
    for tid, (voluntary, involuntary) in enumerate(threads, pid):
        (base / "task" / str(tid)).mkdir()
        (base / "task" / str(tid) / "status").write_text(
            f"Name:\tislandcast-ui\nvoluntary_ctxt_switches:\t{voluntary}\nnonvoluntary_ctxt_switches:\t{involuntary}\n")
    (base / "smaps_rollup").write_text(
        "00400000-7ffd0000 ---p 00000000 00:00 0 [rollup]\n"
        f"Rss:  {rss} kB\nPss:  {pss} kB\nPss_Dirty:  100 kB\n")
    (Path(root) / "stat").write_text("cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3 4 5 6 7 8 0 0\n")
    return base


LINUX_GOOD = {"valid": True, "problems": [], "memory_mb": 48.0,
              "per_run": [{"cpu_mean_pct": 0.0, "cpu_max_pct": 0.0, "ctxt_switches_per_min": 0.0}] * 3}


class LinuxProcTest(unittest.TestCase):
    def test_sample_reads_cpu_ticks_switches_over_every_thread_and_memory(self):
        with tempfile.TemporaryDirectory() as root:
            fake_proc(root)
            self.assertEqual(idle.linux_sample(4242, root),
                             {"cpu_ticks": 12, "ctxt_switches": 16, "rss_kb": 51200, "pss_kb": 40960})

    def test_sample_skips_a_thread_that_exits_mid_read(self):
        with tempfile.TemporaryDirectory() as root:
            fake_proc(root)
            gone = str(Path(root) / "4242" / "task" / "4243" / "status")
            real_open = open

            def flaky_open(path, *args, **kwargs):
                if str(path) == gone:
                    raise ProcessLookupError(3, "No such process")
                return real_open(path, *args, **kwargs)

            with mock.patch.object(idle, "open", flaky_open, create=True):
                self.assertEqual(idle.linux_sample(4242, root),
                                 {"cpu_ticks": 12, "ctxt_switches": 4, "rss_kb": 51200, "pss_kb": 40960})

    def test_a_missing_binary_leaves_no_folder_behind(self):
        with tempfile.TemporaryDirectory() as root:
            home = Path(root) / "home"
            home.mkdir()
            args = mock.MagicMock(binary=str(Path(root) / "absent"), settle=0, runs=1, duration=1, build="x")
            with mock.patch.object(idle.tempfile, "mkdtemp", return_value=str(home)), \
                    mock.patch.object(idle, "running", return_value=[]), \
                    mock.patch.object(idle, "stop") as stop, self.assertRaises(FileNotFoundError), \
                    redirect_stderr(StringIO()):
                idle.measure_linux(args, {})
            self.assertFalse(home.exists())
            stop.assert_not_called()

    def test_sample_of_an_exited_process_is_none(self):
        with tempfile.TemporaryDirectory() as root:
            self.assertIsNone(idle.linux_sample(4242, root))

    def test_machine_idle_share_counts_idle_and_iowait(self):
        with tempfile.TemporaryDirectory() as root:
            stat = Path(root) / "stat"
            fake_proc(root)
            later = "cpu  110 0 60 1070 60 0 0 0 0 0\n"
            with mock.patch.object(idle.time, "sleep", side_effect=lambda _: stat.write_text(later)) as sleep:
                # 300 ticks passed: 270 idle plus 10 iowait.
                self.assertAlmostEqual(idle.linux_cpu_idle_pct(root), 280 / 300 * 100)
            sleep.assert_called_once_with(1)

    def test_run_turns_samples_into_percent_per_minute_and_megabytes(self):
        samples = [
            {"cpu_ticks": 100, "ctxt_switches": 50, "rss_kb": 40960, "pss_kb": 30720},
            {"cpu_ticks": 100, "ctxt_switches": 50, "rss_kb": 51200, "pss_kb": 30720},
            {"cpu_ticks": 101, "ctxt_switches": 53, "rss_kb": 46080, "pss_kb": 35840},
        ]
        clock = iter([0.0, 0.0, 1.0, 1.0, 2.0])
        with mock.patch.object(idle, "linux_sample", side_effect=samples), \
                mock.patch.object(idle.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(idle.time, "sleep") as sleep:
            run = idle.measure_linux_run(4242, 2, clk_tck=100)
        self.assertEqual([c.args for c in sleep.call_args_list], [(1.0,), (1.0,)])
        # One 10 ms tick over 2 s; the second second holds it all; 3 switches in 2 s.
        self.assertEqual(run, {"cpu_mean_pct": 0.5, "cpu_max_pct": 1.0, "ctxt_switches_per_min": 90.0,
                               "rss_mb": 50.0, "pss_mb": 35.0})

    def test_run_of_a_process_that_exits_is_none(self):
        with mock.patch.object(idle, "linux_sample", side_effect=[{"cpu_ticks": 1, "ctxt_switches": 0, "rss_kb": 1,
                                                                    "pss_kb": 1}, None]), \
                mock.patch.object(idle.time, "monotonic", return_value=0.0), mock.patch.object(idle.time, "sleep"):
            self.assertIsNone(idle.measure_linux_run(4242, 3, clk_tck=100))

    def test_env_isolates_home_and_xdg_but_keeps_the_display(self):
        env = idle.linux_env("/tmp/m", {"HOME": "/elsewhere", "XDG_RUNTIME_DIR": "/run/user/1000",
                                        "WAYLAND_DISPLAY": "wayland-1", "XDG_CONFIG_HOME": "/elsewhere/.config"})
        self.assertEqual({k: env[k] for k in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME",
                                             "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY")},
                         {"HOME": "/tmp/m", "XDG_CONFIG_HOME": "/tmp/m/.config", "XDG_DATA_HOME": "/tmp/m/.local/share",
                          "XDG_STATE_HOME": "/tmp/m/.local/state", "XDG_CACHE_HOME": "/tmp/m/.cache",
                          "XDG_RUNTIME_DIR": "/tmp/m/run", "WAYLAND_DISPLAY": "/run/user/1000/wayland-1"})
        self.assertEqual(idle.linux_env("/tmp/m", {"WAYLAND_DISPLAY": "/abs/wayland-0"})["WAYLAND_DISPLAY"],
                         "/abs/wayland-0")


class LinuxBudgetTest(unittest.TestCase):
    def test_quiet_small_app_passes(self):
        self.assertEqual(idle.evaluate_linux_budgets(LINUX_GOOD), {"passed": True, "failures": []})

    def test_each_breach_fails_per_run(self):
        noisy = lambda **change: [LINUX_GOOD["per_run"][0], {**LINUX_GOOD["per_run"][0], **change}]
        cases = {
            "rss": ({"memory_mb": 100.0}, "G-rss: memory_mb 100.0 not < 100.0"),
            "missing_rss": ({"memory_mb": None}, "G-rss: memory_mb missing"),
            "cpu_mean": ({"per_run": noisy(cpu_mean_pct=0.01)}, "G-idle-cpu run 2: cpu_mean_pct 0.01 not <= 0.0"),
            "cpu_max": ({"per_run": noisy(cpu_max_pct=1.0)}, "G-idle-cpu run 2: cpu_max_pct 1.0 not <= 0.0"),
            "wake": ({"per_run": noisy(ctxt_switches_per_min=0.5)}, "G-wake run 2: ctxt_switches_per_min 0.5 not <= 0.0"),
            "no_runs": ({"per_run": []}, "per_run missing"),
            "invalid": ({"valid": False, "problems": ["the app exited"]}, "invalid: the app exited"),
        }
        for name, (change, failure) in cases.items():
            with self.subTest(name):
                self.assertEqual(idle.evaluate_linux_budgets({**LINUX_GOOD, **change}),
                                 {"passed": False, "failures": [failure]})

    def test_limits_can_be_loosened(self):
        report = {**LINUX_GOOD, "per_run": [{"cpu_mean_pct": 0.1, "cpu_max_pct": 0.1, "ctxt_switches_per_min": 1.0}]}
        self.assertTrue(idle.evaluate_linux_budgets(report, cpu_limit_pct=0.1, wake_limit_per_min=1.0)["passed"])


class LinuxMainTest(unittest.TestCase):
    def setUp(self):
        for target, name, value in ((idle, "linux_hardware", {"kernel": "6.x"}), (idle, "hardware", {}),
                                    (idle.subprocess, "run", None)):
            patch = mock.patch.object(target, name, return_value=value)
            patch.start()
            self.addCleanup(patch.stop)

    def test_linux_measures_the_packaged_binary_once_and_enforces_its_gates(self):
        for report, code in ((LINUX_GOOD, 0), ({**LINUX_GOOD, "memory_mb": 120.0}, 1)):
            with self.subTest(code=code), mock.patch.object(idle, "measure_linux", return_value={**report}) as measure, \
                    mock.patch.object(idle, "measure") as mac:
                result, lines = run_main(["--linux", "--enforce-budgets"])
            self.assertEqual(result, code)
            self.assertEqual(len(lines), 1)
            self.assertEqual(lines[0]["budgets"]["passed"], code == 0)
            self.assertEqual(measure.call_args.args[0].binary, idle.LINUX_BINARY)
            mac.assert_not_called()

    def test_linux_takes_a_custom_binary_and_limits(self):
        report = {**LINUX_GOOD, "per_run": [{"cpu_mean_pct": 0.0, "cpu_max_pct": 0.0, "ctxt_switches_per_min": 2.0}]}
        with mock.patch.object(idle, "measure_linux", return_value=report) as measure:
            result, _ = run_main(["--linux", "--binary", "target/release/islandcast-ui", "--enforce-budgets",
                                  "--idle-wakeups-limit-per-min", "2"])
        self.assertEqual(result, 0)
        self.assertEqual(measure.call_args.args[0].binary, "target/release/islandcast-ui")

    def test_rejects_runs_and_durations_that_measure_nothing(self):
        for argv in (["--linux", "--duration", "0"], ["--linux", "--runs", "0"], ["--binary", "x", "--duration", "-1"],
                     ["--linux", "--settle", "-1"]):
            with self.subTest(argv=argv), mock.patch.object(idle, "measure_linux") as measure, \
                    mock.patch.object(idle, "measure") as mac, self.assertRaises(SystemExit) as raised, \
                    redirect_stderr(StringIO()):
                idle.main(argv)
            self.assertEqual(raised.exception.code, 2)
            measure.assert_not_called()
            mac.assert_not_called()

    def test_linux_rejects_mac_only_options(self):
        for argv in (["--linux", "--app", "tinycast"], ["--linux", "--config", "history-on"],
                     ["--linux", "--trace-hitches", "h.trace", "--trace-pid", "42"]):
            with self.subTest(argv=argv), self.assertRaises(SystemExit) as raised, redirect_stderr(StringIO()):
                idle.main(argv)
            self.assertEqual(raised.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
