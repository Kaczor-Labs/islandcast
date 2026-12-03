#!/usr/bin/env python3
"""Compare two commands with alternating paired runs and an exact sign test.

An original implementation on the Python standard library.
"""

import argparse
from fractions import Fraction
from math import comb
import shlex
from statistics import median
import subprocess
import sys
import time

EPILOG = """\
Runs BEFORE and AFTER alternately (BEFORE AFTER BEFORE AFTER ...) for --pairs pairs and
times each run. Each pair gives one difference, AFTER minus BEFORE. The report gives the
median time of each side, the median difference and its share of the BEFORE median, and
the two-sided exact sign-test p-value over the differences. Pairs with equal times are
dropped from the test. A small p-value means AFTER is consistently slower or faster.

Commands are split like a shell would split them but run without a shell.
Exit status: 0 after a full report, 1 when a command fails, 2 for bad arguments.
"""


def sign_test(differences: list[float]) -> tuple[int, int, float]:
    """Return (slower, used, p): positive differences, non-tied pairs, two-sided p-value."""
    slower = sum(1 for d in differences if d > 0)
    used = sum(1 for d in differences if d != 0)
    if used == 0:
        return 0, 0, 1.0
    tail = sum(comb(used, i) for i in range(min(slower, used - slower) + 1))
    return slower, used, float(min(Fraction(1), Fraction(2 * tail, 2**used)))


def run_pairs(pairs: int, before: list[str], after: list[str], run) -> list[tuple[float, float]]:
    return [(run(before), run(after)) for _ in range(pairs)]


def timed(command: list[str]) -> float:
    start = time.perf_counter()
    subprocess.run(command, check=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
    return time.perf_counter() - start


def report(timings: list[tuple[float, float]]) -> str:
    before = median(b for b, _ in timings)
    after = median(a for _, a in timings)
    differences = [a - b for b, a in timings]
    delta = median(differences)
    slower, used, p = sign_test(differences)
    percent = f"{100 * delta / before:+.2f}%" if before else "n/a"
    return "\n".join((
        f"pairs: {len(timings)} ({len(timings) - used} tied, dropped from the sign test)",
        f"before median: {before:.6f} s",
        f"after median: {after:.6f} s",
        f"median delta: {delta:+.6f} s ({percent})",
        f"after slower in {slower} of {used} pairs, sign test p = {p:.6g}",
    ))


def main(argv=None, run=timed) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__.splitlines()[0], epilog=EPILOG,
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--before", required=True, type=shlex.split, help="baseline command")
    parser.add_argument("--after", required=True, type=shlex.split, help="changed command")
    parser.add_argument("-n", "--pairs", type=int, default=20, help="number of pairs (default 20)")
    args = parser.parse_args(argv)
    if args.pairs < 1 or not args.before or not args.after:
        parser.error("--pairs must be at least 1 and both commands must be non-empty")
    try:
        timings = run_pairs(args.pairs, args.before, args.after, run)
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"paired-bench: {error}", file=sys.stderr)
        return 1
    print(report(timings))
    return 0


if __name__ == "__main__":
    sys.exit(main())
