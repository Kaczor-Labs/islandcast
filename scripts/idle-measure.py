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

--linux measures the GTK island on Linux instead (default binary /usr/lib/islandcast/islandcast-ui).
It runs one bare config with HOME, XDG_CONFIG_HOME, XDG_DATA_HOME, XDG_STATE_HOME, XDG_CACHE_HOME
and XDG_RUNTIME_DIR in a fresh folder, keeping the session's Wayland display. Once a second it reads
/proc/<pid>/stat (utime + stime, in clock ticks of SC_CLK_TCK, so one tick is the smallest CPU
figure: 10 ms at the usual 100 Hz), the voluntary plus nonvoluntary context switches summed over
/proc/<pid>/task/*/status (a thread that exits takes its count with it, so a run with threads
ending can read low), and Rss and Pss from /proc/<pid>/smaps_rollup (kB, reported as MB = 2**20
bytes, highest sample). Its gates, checked on every run: G-idle-cpu (mean and highest second
<= 0.0%), G-wake (context switches <= 0 per minute) and G-rss (highest Rss < 100 MB). Linux has no
idle wake-up counter and no portable input-idle reading under Wayland, so `input_checked` is false;
the machine's idle share comes from /proc/stat (idle + iowait over all ticks).
"""

import argparse
import ctypes
import datetime
import glob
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

LINUX_BINARY = "/usr/lib/islandcast/islandcast-ui"
LINUX_IDLE_CPU_LIMIT_PCT = 0.0
LINUX_WAKE_LIMIT_PER_MIN = 0.0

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


def linux_sample(pid, proc="/proc"):
    """utime + stime ticks, context switches over every thread, and Rss and Pss kB of `pid`."""
    base = os.path.join(proc, str(pid))
    try:
        with open(os.path.join(base, "stat")) as file:
            # The command name may hold spaces and parentheses; fields resume after the last ")".
            fields = file.read().rpartition(")")[2].split()
        switches = 0
        for status in glob.glob(os.path.join(base, "task", "*", "status")):
            try:
                with open(status) as file:
                    for line in file:
                        key, _, value = line.partition(":")
                        if key in ("voluntary_ctxt_switches", "nonvoluntary_ctxt_switches"):
                            switches += int(value)
            except (FileNotFoundError, ProcessLookupError):
                continue
        memory = {}
        with open(os.path.join(base, "smaps_rollup")) as file:
            for line in file:
                key, _, value = line.partition(":")
                if key in ("Rss", "Pss"):
                    memory[key] = int(value.split()[0])
    except (FileNotFoundError, ProcessLookupError):
        return None
    return {"cpu_ticks": int(fields[11]) + int(fields[12]), "ctxt_switches": switches,
            "rss_kb": memory.get("Rss"), "pss_kb": memory.get("Pss")}


def linux_cpu_idle_pct(proc="/proc"):
    """Whole-machine CPU idle share over one second: idle + iowait over user..steal ticks."""
    def ticks():
        with open(os.path.join(proc, "stat")) as file:
            values = [int(value) for value in file.readline().split()[1:9]]
        return values[3] + values[4], sum(values)
    idle_before, total_before = ticks()
    time.sleep(1)
    idle_after, total_after = ticks()
    if total_after <= total_before:
        return None
    return (idle_after - idle_before) / (total_after - total_before) * 100


def measure_linux_run(pid, duration, proc="/proc", clk_tck=None):
    """Samples once a second; returns the run's figures, or None when the process exited."""
    tck = clk_tck or os.sysconf("SC_CLK_TCK")
    first = previous = linux_sample(pid, proc)
    if first is None:
        return None
    rss, pss = [first["rss_kb"]], [first["pss_kb"]]
    start = last_time = time.monotonic()
    peak = 0.0
    for second in range(1, duration + 1):
        time.sleep(max(0.0, start + second - time.monotonic()))
        now, sample = time.monotonic(), linux_sample(pid, proc)
        if sample is None:
            return None
        peak = max(peak, (sample["cpu_ticks"] - previous["cpu_ticks"]) / tck / (now - last_time) * 100)
        rss.append(sample["rss_kb"])
        pss.append(sample["pss_kb"])
        previous, last_time = sample, now
    elapsed = last_time - start
    highest_mb = lambda values: None if None in values else max(values) / 1024
    return {
        "cpu_mean_pct": (previous["cpu_ticks"] - first["cpu_ticks"]) / tck / elapsed * 100,
        "cpu_max_pct": peak,
        "ctxt_switches_per_min": (previous["ctxt_switches"] - first["ctxt_switches"]) / (elapsed / 60),
        "rss_mb": highest_mb(rss),
        "pss_mb": highest_mb(pss),
    }


def linux_env(home, environ):
    """The session's environment with HOME and every XDG folder in `home`; the display stays reachable."""
    env = dict(environ, HOME=home, XDG_CONFIG_HOME=os.path.join(home, ".config"),
               XDG_DATA_HOME=os.path.join(home, ".local/share"), XDG_STATE_HOME=os.path.join(home, ".local/state"),
               XDG_CACHE_HOME=os.path.join(home, ".cache"), XDG_RUNTIME_DIR=os.path.join(home, "run"))
    display = environ.get("WAYLAND_DISPLAY")
    if display and not os.path.isabs(display) and environ.get("XDG_RUNTIME_DIR"):
        env["WAYLAND_DISPLAY"] = os.path.join(environ["XDG_RUNTIME_DIR"], display)
    return env


def linux_hardware(proc="/proc"):
    def field(name, key):
        try:
            with open(os.path.join(proc, name)) as file:
                for line in file:
                    left, _, right = line.partition(":")
                    if left.strip() == key:
                        return right.strip()
        except OSError:
            pass
        return None
    memory = field("meminfo", "MemTotal")
    return {
        "kernel": platform.release(),
        "cpu": field("cpuinfo", "model name"),
        "ram_gb": round(int(memory.split()[0]) / 2**20) if memory else None,
        "gsk_renderer": os.environ.get("GSK_RENDERER"),
    }


def measure_linux(args, machine):
    name = os.path.basename(args.binary)
    problems, idle_seen = [], []
    if running(name):
        problems.append(f"another {name} was running")
    home = tempfile.mkdtemp(prefix="idle-measure-")
    for folder in (".config", ".local/share", ".local/state", ".cache"):
        os.makedirs(os.path.join(home, folder))
    os.mkdir(os.path.join(home, "run"), 0o700)
    pid = None
    runs = []
    try:
        with open(os.path.join(home, "app.log"), "w") as log_file:
            pid = subprocess.Popen([args.binary], env=linux_env(home, os.environ), stdout=log_file,
                                   stderr=log_file, start_new_session=True).pid
        log(f"bare: pid {pid}, settling {args.settle} s")
        time.sleep(args.settle)
        for n in range(args.runs):
            idle = linux_cpu_idle_pct()
            idle_seen.append(idle)
            if idle is not None and idle < QUIET_IDLE_PCT:
                problems.append(f"CPU {idle:.0f}% idle before run {n + 1}")
            run = measure_linux_run(pid, args.duration)
            if run is None:
                problems.append("the app exited")
                break
            idle = linux_cpu_idle_pct()
            idle_seen.append(idle)
            if idle is not None and idle < QUIET_IDLE_PCT:
                problems.append(f"CPU {idle:.0f}% idle after run {n + 1}")
            runs.append(run)
            log(f"bare: run {n + 1}: {json.dumps(run)}")
    finally:
        if pid is not None:
            stop("islandcast", pid, None)
        shutil.rmtree(home, ignore_errors=True)
    mean = lambda key: sum(r[key] for r in runs) / len(runs) if runs else None
    highest = lambda key: None if not runs or any(r[key] is None for r in runs) else max(r[key] for r in runs)
    rounded = lambda value, places: None if value is None else round(value, places)
    return {
        "date": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "app": "islandcast",
        "platform": "linux",
        "build": build_of("islandcast", args.binary, args.build),
        "config": "bare",
        "duration_s": args.duration,
        "runs": len(runs),
        "settle_s": args.settle,
        "cpu_mean_pct": rounded(mean("cpu_mean_pct"), 4),
        "cpu_max_pct": rounded(highest("cpu_max_pct"), 2),
        "ctxt_switches_per_min": rounded(mean("ctxt_switches_per_min"), 2),
        "memory_mb": rounded(highest("rss_mb"), 1),
        "pss_mb": rounded(highest("pss_mb"), 1),
        "memory_figure": "smaps_rollup Rss, max over runs",
        **machine,
        "machine_cpu_idle_min_pct": min((i for i in idle_seen if i is not None), default=None),
        "isolated": True,
        "input_checked": False,
        "valid": not problems and len(runs) == args.runs,
        "problems": problems,
        "per_run": [{k: None if v is None else round(v, 4) for k, v in r.items()} for r in runs],
    }


def evaluate_linux_budgets(report, rss_limit_mb=FOOTPRINT_LIMIT_MB, cpu_limit_pct=LINUX_IDLE_CPU_LIMIT_PCT,
                           wake_limit_per_min=LINUX_WAKE_LIMIT_PER_MIN):
    """Checks a --linux report against G-rss, and G-idle-cpu and G-wake on every run."""
    failures = []
    if not report.get("valid"):
        failures.append("invalid: " + ("; ".join(report.get("problems") or []) or "not valid"))
    memory = report.get("memory_mb")
    if memory is None:
        failures.append("G-rss: memory_mb missing")
    elif not memory < rss_limit_mb:
        failures.append(f"G-rss: memory_mb {memory} not < {rss_limit_mb}")
    runs = report.get("per_run") or []
    if not runs:
        failures.append("per_run missing")
    for n, run in enumerate(runs, 1):
        for gate, key, limit in (("G-idle-cpu", "cpu_mean_pct", cpu_limit_pct), ("G-idle-cpu", "cpu_max_pct", cpu_limit_pct),
                                 ("G-wake", "ctxt_switches_per_min", wake_limit_per_min)):
            value = run.get(key)
            if value is None:
                failures.append(f"{gate} run {n}: {key} missing")
            elif not value <= limit:
                failures.append(f"{gate} run {n}: {key} {value} not <= {limit}")
    return {"passed": not failures, "failures": failures}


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
    parser.add_argument("--footprint-limit-mb", type=float, default=FOOTPRINT_LIMIT_MB, help=f"phys_footprint, or Rss with --linux, must stay under this (default {FOOTPRINT_LIMIT_MB})")
    parser.add_argument("--idle-cpu-limit-pct", type=float, help=f"mean CPU at most (default {IDLE_CPU_LIMIT_PCT}; with --linux, mean and highest second of every run, default {LINUX_IDLE_CPU_LIMIT_PCT})")
    parser.add_argument("--idle-wakeups-limit-per-min", type=float, help=f"idle wake-ups per minute at most (default {IDLE_WAKEUPS_LIMIT_PER_MIN}; with --linux, context switches of every run, default {LINUX_WAKE_LIMIT_PER_MIN})")
    parser.add_argument("--linux", action="store_true", help=f"measure the Linux island through /proc (default --binary {LINUX_BINARY})")
    parser.add_argument("--trace-hitches", metavar="OUT.trace", help="record an Animation Hitches trace of --trace-pid instead of measuring")
    parser.add_argument("--trace-pid", type=int, help="process to attach the trace to")
    parser.add_argument("--trace-seconds", type=int, default=10, help="trace length in seconds (default 10)")
    args = parser.parse_args(argv)
    if args.duration <= 0 or args.runs <= 0 or args.settle < 0:
        parser.error("--duration and --runs must be positive and --settle not negative")
    if args.linux:
        if args.app != "islandcast" or args.config or args.trace_hitches is not None or args.trace_pid is not None:
            parser.error("--linux measures Islandcast's bare config only: no --app tinycast, --config or tracing")
        args.binary = args.binary or LINUX_BINARY
        cpu_limit = LINUX_IDLE_CPU_LIMIT_PCT if args.idle_cpu_limit_pct is None else args.idle_cpu_limit_pct
        wake_limit = LINUX_WAKE_LIMIT_PER_MIN if args.idle_wakeups_limit_per_min is None else args.idle_wakeups_limit_per_min
        report = measure_linux(args, linux_hardware())
        if args.enforce_budgets:
            report["budgets"] = evaluate_linux_budgets(report, args.footprint_limit_mb, cpu_limit, wake_limit)
        print(json.dumps(report), flush=True)
        return 1 if args.enforce_budgets and not report["budgets"]["passed"] else 0
    if args.idle_cpu_limit_pct is None:
        args.idle_cpu_limit_pct = IDLE_CPU_LIMIT_PCT
    if args.idle_wakeups_limit_per_min is None:
        args.idle_wakeups_limit_per_min = IDLE_WAKEUPS_LIMIT_PER_MIN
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
