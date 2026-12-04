#!/usr/bin/env python3
"""Measure what an app costs while the Mac is left alone.

Launches the app once per config, lets it settle, then reads the kernel's own per-process
counters (proc_pid_rusage) once a second for each run: CPU time, idle wake-ups (the times the
process woke the CPU package from idle, top's IDLEW), all interrupt wake-ups and the physical
footprint. Prints one JSON line per config on stdout; progress goes to stderr.

Islandcast runs with HOME and TMPDIR pointed at a fresh folder that is removed afterwards, so
it never reads or writes the real app data, and with no launcher shortcut. Stock Tinycast
(--app tinycast) cannot be isolated: it uses its real data, and its History switch is set
with `defaults` and put back afterwards.

A result is marked invalid when the Mac was not quiet: input arrived after launch, another
copy of the app was running, or the CPU was less than QUIET_IDLE_PCT idle before or after a run.

--enforce-budgets adds a "budgets" object to each line and exits 1 when a config is invalid or
breaks a budget: footprint under --footprint-limit-mb, mean CPU and idle wake-ups at or under
their limits. --trace-hitches records an Instruments Animation Hitches trace of a running process
instead of measuring.
"""

import argparse
import ctypes
import datetime
import json
import operator
import os
import platform
import resource
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time

QUIET_IDLE_PCT = 70.0
"""Whole-Mac CPU idle share, from `top`, below which a run is marked invalid. An untouched Mac
with a few agents waiting reads 77-85%; a build reads under 30%."""

CONFIGS = {
    # name: (Islandcast clipboard preferences, Tinycast clipboardEnabled)
    "history-on": ({}, True),
    "history-off": ({"history_enabled": False}, False),
    "history-on-index": ({"index_text": True}, None),
}

FOOTPRINT_LIMIT_MB = 100.0
IDLE_CPU_LIMIT_PCT = 0.1
IDLE_WAKEUPS_LIMIT_PER_MIN = 1.0

TINYCAST = "/Applications/Tinycast.app"

if sys.platform == "darwin":
    _libc = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
else:
    # Non-Darwin hosts cannot measure macOS processes; pure helpers remain importable for unit tests.
    _libc = None


class _Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


_timebase = _Timebase()
if _libc is not None:
    _libc.mach_timebase_info(ctypes.byref(_timebase))


def rusage(pid):
    """CPU ns, idle wake-ups, interrupt wake-ups and footprint bytes of `pid` (RUSAGE_INFO_V4)."""
    if _libc is None:
        raise RuntimeError("macOS libSystem is required for idle measurement")
    buffer = (ctypes.c_uint64 * 64)()
    if _libc.proc_pid_rusage(pid, 4, ctypes.byref(buffer)) != 0:
        return None
    # After a 16-byte UUID: user, system, pkg_idle_wkups, interrupt_wkups, pageins, wired,
    # resident, phys_footprint. CPU times are mach absolute time units.
    ticks = buffer[2] + buffer[3]
    return {
        "cpu_ns": ticks * _timebase.numer // _timebase.denom,
        "idle_wakeups": buffer[4],
        "wakeups": buffer[5],
        "footprint": buffer[9],
    }


def output(*command):
    return subprocess.run(command, capture_output=True, text=True).stdout.strip()


def input_idle_seconds():
    """Seconds since the last keyboard or pointer input, from IOHIDSystem (no permission)."""
    for line in output("ioreg", "-c", "IOHIDSystem", "-d", "4", "-r").splitlines():
        if '"HIDIdleTime"' in line:
            return int(line.split("=")[-1]) / 1e9
    return None


def cpu_idle_pct():
    """Whole-Mac CPU idle share over one second."""
    lines = [l for l in output("top", "-l", "2", "-n", "0", "-s", "1").splitlines() if l.startswith("CPU usage")]
    return float(lines[-1].split(",")[-1].strip().split("%")[0]) if lines else None


def hardware():
    gb = int(output("sysctl", "-n", "hw.memsize") or 0) / 2**30
    return {
        "macos": f"{platform.mac_ver()[0]} ({output('sw_vers', '-buildVersion')})",
        "model": output("sysctl", "-n", "hw.model"),
        "chip": output("sysctl", "-n", "machdep.cpu.brand_string"),
        "ram_gb": round(gb),
    }


def build_of(app, binary, build):
    if build:
        return build
    if app == "tinycast":
        plist = os.path.join(binary, "Contents/Info.plist")
        return "Tinycast " + output("defaults", "read", plist, "CFBundleShortVersionString")
    commit = output("git", "-C", os.path.dirname(os.path.abspath(binary)), "rev-parse", "--short", "HEAD")
    return commit or "unknown"


def running(name):
    return [int(p) for p in output("pgrep", "-x", name).split()]


def log(message):
    print(message, file=sys.stderr, flush=True)


def prepare_islandcast(home, config):
    """Writes the config into a fresh data folder: no launcher shortcut, clipboard preferences."""
    data = os.path.join(home, "Library/Application Support/Islandcast")
    os.makedirs(os.path.join(data, "Clipboard"))
    os.makedirs(os.path.join(home, "tmp"))
    with open(os.path.join(data, "settings.json"), "w") as file:
        json.dump({"launcherShortcut": {"chord": None}}, file)
    preferences = CONFIGS[config][0]
    if preferences:
        with sqlite3.connect(os.path.join(data, "Clipboard/clipboard.sqlite3")) as db:
            db.execute("CREATE TABLE preferences (id INTEGER PRIMARY KEY CHECK(id = 1), value TEXT)")
            db.execute("INSERT INTO preferences VALUES(1, ?)", (json.dumps(preferences),))


def launch(app, binary, config, home):
    if app == "tinycast":
        enabled = CONFIGS[config][1]
        if enabled is None:
            raise SystemExit(f"config {config} has no Tinycast equivalent")
        previous = output("defaults", "read", "com.abueammar.tinycast", "clipboardEnabled") or None
        subprocess.run(["defaults", "write", "com.abueammar.tinycast", "clipboardEnabled", "-bool", str(enabled).lower()])
        subprocess.run(["open", "-g", "-a", binary])
        for _ in range(50):
            pids = running("Tinycast")
            if pids:
                return pids[0], previous
            time.sleep(0.2)
        raise SystemExit("Tinycast did not start")
    prepare_islandcast(home, config)
    env = dict(os.environ, HOME=home, TMPDIR=os.path.join(home, "tmp") + "/")
    with open(os.path.join(home, "app.log"), "w") as log_file:
        process = subprocess.Popen([binary], env=env, stdout=log_file, stderr=log_file, start_new_session=True)
    return process.pid, None


def stop(app, pid, previous):
    if app == "tinycast":
        subprocess.run(["osascript", "-e", 'quit app "Tinycast"'], capture_output=True)
        time.sleep(2)
        if previous is None:
            subprocess.run(["defaults", "delete", "com.abueammar.tinycast", "clipboardEnabled"], capture_output=True)
        else:
            subprocess.run(["defaults", "write", "com.abueammar.tinycast", "clipboardEnabled", "-bool", "true" if previous == "1" else "false"])
    try:
        os.kill(pid, signal.SIGTERM)
        for _ in range(25):
            os.kill(pid, 0)
            time.sleep(0.2)
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    try:
        os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        pass


def measure_run(pid, duration):
    """Samples once a second; returns the run's figures."""
    first = previous = rusage(pid)
    start = last_time = time.monotonic()
    peak = 0.0
    for second in range(1, duration + 1):
        time.sleep(max(0.0, start + second - time.monotonic()))
        now, sample = time.monotonic(), rusage(pid)
        if sample is None:
            return None
        peak = max(peak, (sample["cpu_ns"] - previous["cpu_ns"]) / ((now - last_time) * 1e9) * 100)
        previous, last_time = sample, now
    minutes = (last_time - start) / 60
    return {
        "cpu_mean_pct": (previous["cpu_ns"] - first["cpu_ns"]) / ((last_time - start) * 1e9) * 100,
        "cpu_max_pct": peak,
        "idle_wakeups_per_min": (previous["idle_wakeups"] - first["idle_wakeups"]) / minutes,
        "wakeups_per_min": (previous["wakeups"] - first["wakeups"]) / minutes,
        "memory_mb": previous["footprint"] / 2**20,
    }


def measure(args, config, machine):
    if _libc is None:
        raise RuntimeError("macOS libSystem is required for idle measurement")
    name = "Tinycast" if args.app == "tinycast" else os.path.basename(args.binary)
    problems, idle_seen = [], []
    others = running(name)
    if others:
        problems.append(f"another {name} was running")
    home = tempfile.mkdtemp(prefix="idle-measure-")
    pid, previous = launch(args.app, args.binary, config, home)
    launched = time.monotonic()
    log(f"{config}: pid {pid}, settling {args.settle} s")
    runs = []
    try:
        time.sleep(args.settle)
        for n in range(args.runs):
            idle = cpu_idle_pct()
            idle_seen.append(idle)
            if idle is not None and idle < QUIET_IDLE_PCT:
                problems.append(f"CPU {idle:.0f}% idle before run {n + 1}")
            run = measure_run(pid, args.duration)
            if run is None:
                problems.append("the app exited")
                break
            idle = cpu_idle_pct()
            idle_seen.append(idle)
            if idle is not None and idle < QUIET_IDLE_PCT:
                problems.append(f"CPU {idle:.0f}% idle after run {n + 1}")
            runs.append(run)
            log(f"{config}: run {n + 1}: {json.dumps({k: round(v, 4) for k, v in run.items()})}")
        since_input = input_idle_seconds()
        if since_input is not None and since_input < time.monotonic() - launched - 5:
            problems.append(f"input {since_input:.0f} s before the end")
    finally:
        stop(args.app, pid, previous)
        shutil.rmtree(home, ignore_errors=True)
    mean = lambda key: sum(r[key] for r in runs) / len(runs) if runs else None
    rounded = lambda value, places: None if value is None else round(value, places)
    return {
        "date": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "app": args.app,
        "build": build_of(args.app, args.binary, args.build),
        "config": config,
        "duration_s": args.duration,
        "runs": len(runs),
        "settle_s": args.settle,
        "cpu_mean_pct": rounded(mean("cpu_mean_pct"), 4),
        "cpu_max_pct": rounded(max((r["cpu_max_pct"] for r in runs), default=None), 2),
        "idle_wakeups_per_min": rounded(mean("idle_wakeups_per_min"), 2),
        "wakeups_per_min": rounded(mean("wakeups_per_min"), 1),
        "memory_mb": rounded(max((r["memory_mb"] for r in runs), default=None), 1),
        "memory_figure": "phys_footprint, max over runs",
        **machine,
        "mac_cpu_idle_min_pct": min((i for i in idle_seen if i is not None), default=None),
        "isolated": args.app == "islandcast",
        "valid": not problems and len(runs) == args.runs,
        "problems": problems,
        "per_run": [{k: round(v, 4) for k, v in r.items()} for r in runs],
    }


def evaluate_budgets(report, footprint_limit_mb=FOOTPRINT_LIMIT_MB, idle_cpu_limit_pct=IDLE_CPU_LIMIT_PCT,
                     idle_wakeups_limit_per_min=IDLE_WAKEUPS_LIMIT_PER_MIN):
    """Checks one report line against the idle budgets; a missing figure fails."""
    failures = []
    if not report.get("valid"):
        failures.append("invalid: " + ("; ".join(report.get("problems") or []) or "not valid"))
    for key, limit, ok, sign in (
        ("memory_mb", footprint_limit_mb, operator.lt, "<"),
        ("cpu_mean_pct", idle_cpu_limit_pct, operator.le, "<="),
        ("idle_wakeups_per_min", idle_wakeups_limit_per_min, operator.le, "<="),
    ):
        value = report.get(key)
        if value is None:
            failures.append(f"{key} missing")
        elif not ok(value, limit):
            failures.append(f"{key} {value} not {sign} {limit}")
    return {"passed": not failures, "failures": failures}


def xctrace_command(pid, output, seconds=10):
    if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 0:
        raise ValueError("pid must be a positive integer")
    if isinstance(seconds, bool) or not isinstance(seconds, int) or seconds <= 0:
        raise ValueError("seconds must be a positive integer")
    out = str(output).strip()
    if not out:
        raise ValueError("output path must not be empty")
    return ["xcrun", "xctrace", "record", "--template", "Animation Hitches", "--attach", str(pid),
            "--time-limit", f"{seconds}s", "--output", out]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--app", choices=["islandcast", "tinycast"], default="islandcast")
    parser.add_argument("--binary", help="Islandcast executable, or the Tinycast .app (default /Applications/Tinycast.app)")
    parser.add_argument("--build", help="label for the build, such as its commit (default: HEAD of the binary's checkout, or the app's version)")
    parser.add_argument("--config", action="append", choices=sorted(CONFIGS), help="repeat for several; default history-off and history-on")
    parser.add_argument("--duration", type=int, default=60, help="seconds per run (default 60)")
    parser.add_argument("--runs", type=int, default=3, help="runs per config (default 3)")
    parser.add_argument("--settle", type=int, default=60, help="seconds between launch and the first run (default 60)")
    parser.add_argument("--enforce-budgets", action="store_true", help="add a budgets object to each line; exit 1 when a config fails")
    parser.add_argument("--footprint-limit-mb", type=float, default=FOOTPRINT_LIMIT_MB, help=f"phys_footprint must stay under this (default {FOOTPRINT_LIMIT_MB})")
    parser.add_argument("--idle-cpu-limit-pct", type=float, default=IDLE_CPU_LIMIT_PCT, help=f"mean CPU at most (default {IDLE_CPU_LIMIT_PCT})")
    parser.add_argument("--idle-wakeups-limit-per-min", type=float, default=IDLE_WAKEUPS_LIMIT_PER_MIN, help=f"idle wake-ups per minute at most (default {IDLE_WAKEUPS_LIMIT_PER_MIN})")
    parser.add_argument("--trace-hitches", metavar="OUT.trace", help="record an Animation Hitches trace of --trace-pid instead of measuring")
    parser.add_argument("--trace-pid", type=int, help="process to attach the trace to")
    parser.add_argument("--trace-seconds", type=int, default=10, help="trace length in seconds (default 10)")
    args = parser.parse_args(argv)
    if args.trace_hitches is not None:
        if not args.trace_hitches.strip():
            parser.error("--trace-hitches requires a non-empty output path")
        if args.trace_pid is None or args.trace_pid <= 0:
            parser.error("--trace-hitches needs --trace-pid")
        if args.trace_seconds <= 0:
            parser.error("--trace-seconds must be positive")
        subprocess.run(xctrace_command(args.trace_pid, args.trace_hitches.strip(), args.trace_seconds), check=True)
        return 0
    if args.trace_pid is not None:
        parser.error("--trace-pid requires --trace-hitches")
    if args.app == "tinycast":
        args.binary = args.binary or TINYCAST
    elif not args.binary:
        parser.error("--binary is required for Islandcast")
    machine = hardware()
    start = resource.getrusage(resource.RUSAGE_SELF)
    failed = False
    for config in args.config or ["history-off", "history-on"]:
        report = measure(args, config, machine)
        if args.enforce_budgets:
            report["budgets"] = evaluate_budgets(report, args.footprint_limit_mb, args.idle_cpu_limit_pct, args.idle_wakeups_limit_per_min)
            failed = failed or not report["budgets"]["passed"]
        print(json.dumps(report), flush=True)
    end = resource.getrusage(resource.RUSAGE_SELF)
    cpu = end.ru_utime + end.ru_stime - start.ru_utime - start.ru_stime
    log(f"sampler: {cpu:.2f} s CPU, peak RSS {end.ru_maxrss / 2**20:.0f} MB")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
