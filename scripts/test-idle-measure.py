from contextlib import redirect_stderr, redirect_stdout
import importlib.util
from io import StringIO
import json
from pathlib import Path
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


if __name__ == "__main__":
    unittest.main()
