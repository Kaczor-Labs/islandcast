from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import runpy
from pathlib import Path
import subprocess
import unittest

bench = runpy.run_path(str(Path(__file__).with_name("paired-bench.py")))
sign_test = bench["sign_test"]
main = bench["main"]


def fake(timings):
    calls = []
    queue = iter(timings)

    def run(command):
        calls.append(command[0])
        return next(queue)

    return calls, run


class SignTestTest(unittest.TestCase):
    def test_hand_checked_small_n(self):
        # n=10, one slower pair: 2 * (C(10,0) + C(10,1)) / 2**10 = 22/1024.
        self.assertEqual(sign_test([1.0] + [-1.0] * 9), (1, 10, 22 / 1024))
        self.assertEqual(sign_test([-1.0] * 5), (0, 5, 2 / 32))
        self.assertEqual(sign_test([1.0, -1.0, -1.0, -1.0]), (1, 4, 10 / 16))

    def test_no_difference_is_not_significant(self):
        self.assertEqual(sign_test([1.0, -1.0] * 3), (3, 6, 1.0))

    def test_clear_regression_and_improvement_are_symmetric(self):
        self.assertEqual(sign_test([0.5] * 12), (12, 12, 2 / 4096))
        self.assertEqual(sign_test([-0.5] * 12), (0, 12, 2 / 4096))

    def test_ties_are_dropped(self):
        self.assertEqual(sign_test([0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]), (5, 5, 2 / 32))
        self.assertEqual(sign_test([0.0, 0.0, 0.0]), (0, 0, 1.0))
        self.assertEqual(sign_test([]), (0, 0, 1.0))


class HarnessTest(unittest.TestCase):
    def run_main(self, timings, pairs):
        calls, run = fake(timings)
        out = StringIO()
        with redirect_stdout(out):
            code = main(["--before", "old --flag", "--after", "new", "-n", str(pairs)], run=run)
        return code, calls, out.getvalue()

    def test_runs_alternate_before_after(self):
        code, calls, _ = self.run_main([1.0, 2.0] * 3, 3)
        self.assertEqual((code, calls), (0, ["old", "new"] * 3))

    def test_regression_report(self):
        timings = [1.0, 1.5, 1.2, 1.6, 1.1, 1.7, 1.0, 1.4, 1.3, 1.8, 1.0, 1.0]
        _, _, out = self.run_main(timings, 6)
        self.assertEqual(out.splitlines(), [
            "pairs: 6 (1 tied, dropped from the sign test)",
            "before median: 1.050000 s",
            "after median: 1.550000 s",
            "median delta: +0.450000 s (+42.86%)",
            "after slower in 5 of 5 pairs, sign test p = 0.0625",
        ])

    def test_improvement_report(self):
        _, _, out = self.run_main([2.0, 1.0] * 4, 4)
        self.assertIn("median delta: -1.000000 s (-50.00%)", out)
        self.assertIn("after slower in 0 of 4 pairs, sign test p = 0.125", out)

    def test_zero_baseline_has_no_percentage(self):
        _, _, out = self.run_main([0.0, 1.0] * 3, 3)
        self.assertIn("median delta: +1.000000 s (n/a)", out)

    def test_missing_command_exits_one(self):
        def run(command):
            raise FileNotFoundError(2, "No such file or directory", command[0])

        error = StringIO()
        with redirect_stderr(error):
            self.assertEqual(main(["--before", "a", "--after", "b"], run=run), 1)
        self.assertIn("paired-bench: [Errno 2] No such file or directory: 'a'", error.getvalue())

    def test_failing_command_exits_one(self):
        def run(command):
            raise subprocess.CalledProcessError(3, command)

        with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as stop:
            main(["--before", "a", "--after", "b", "-n", "0"])
        self.assertEqual(stop.exception.code, 2)
        with redirect_stderr(StringIO()):
            self.assertEqual(main(["--before", "a", "--after", "b"], run=run), 1)


if __name__ == "__main__":
    unittest.main()
