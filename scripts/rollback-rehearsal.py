#!/usr/bin/env python3

import argparse
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile

BUNDLE_ID = "com.kaczor-labs.islandcast"
PATHS = ("old-app", "new-app", "shipping-app", "data-dir", "work-dir")


def arguments():
    parser = argparse.ArgumentParser(description="Rehearse the Islandcast cutover in a macOS guest.")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--dry-run", action="store_true", help="print the plan (default)")
    modes.add_argument("--real", action="store_true", help="install and launch the signed apps")
    for option in PATHS:
        key = "ISLANDCAST_REHEARSAL_" + option.upper().replace("-", "_")
        parser.add_argument(f"--{option}", default=os.environ.get(key), help=f"path (or {key})")
    args = parser.parse_args()
    paths = []
    for option in PATHS:
        attr = option.replace("-", "_")
        value = getattr(args, attr)
        if not value:
            parser.error(f"--{option} is required")
        path = Path(os.path.abspath(os.path.expanduser(value)))
        if option.endswith("-app") and path.suffix != ".app":
            parser.error(f"--{option} must name an .app bundle")
        setattr(args, attr, path)
        paths.append(path)
    try:
        check_separate(paths)
    except ValueError as error:
        parser.error(str(error))
    return args


def contains(parent, path, *, check_filesystem):
    for entry in (path, *path.parents):
        if entry == parent:
            return True
        if check_filesystem:
            try:
                if parent.samefile(entry):
                    return True
            except FileNotFoundError:
                continue
    return False


def check_separate(paths, *, check_filesystem=False):
    for index, path in enumerate(paths):
        for other in paths[:index]:
            if (contains(path, other, check_filesystem=check_filesystem)
                    or contains(other, path, check_filesystem=check_filesystem)):
                raise ValueError(f"paths must be separate: {path} and {other}")


def stages(old, new, work):
    candidate_backup = work / "native.islandcast"
    legacy_backup = work / "gpui.islandcast"
    return [
        ("Seed GPUI reference", old,
         "Verify the seeded stores, set up and exercise the four privacy grants, "
         "and record the pin, rank and settings baseline.", None),
        ("Upgrade to native", new,
         f"Reopen the stores, test the existing grants, copy, pin, deep-search, download, "
         f"and export {candidate_backup}.", candidate_backup),
        ("Roll back to GPUI", old,
         f"Reopen the stores, check the native writes and existing grants, validate "
         f"{candidate_backup} in Settings, write a GPUI marker and export {legacy_backup}.",
         legacy_backup),
        ("Roll forward to native", new,
         f"Reopen the stores, check writes from both versions and existing grants, "
         f"and validate {legacy_backup} in Settings.", None),
    ]


def print_plan(args):
    print(f"Rehearsal plan ({'real' if args.real else 'dry-run'})")
    print(f"Use the same synthetic data directory for every launch: {args.data_dir}")
    print(f"Keep the preflight data copy and backup exports in: {args.work_dir}")
    print(f"Preserve replaced bundles beside the shipping path: {args.shipping_app}")
    for number, (name, app, checks, _) in enumerate(stages(args.old_app, args.new_app, args.work_dir), 1):
        print(f"{number}. {name}: install {app} at {args.shipping_app} and launch through LaunchServices.")
        print(f"   {checks}")
        print("   Quit, verify child exit and check staged output before proceeding.")


def command(*args, capture=False):
    return subprocess.run(args, check=True, capture_output=capture, text=True).stdout


def verify_bundle(app):
    with (app / "Contents/Info.plist").open("rb") as file:
        info = plistlib.load(file)
    executable = info.get("CFBundleExecutable")
    if (info.get("CFBundleIdentifier") != BUNDLE_ID or not isinstance(executable, str)
            or not executable or Path(executable).name != executable
            or executable in {".", ".."}
            or not (app / "Contents/MacOS" / executable).is_file()):
        raise ValueError(f"invalid Islandcast bundle: {app}")
    command("/usr/bin/codesign", "--verify", "--strict", "--deep", app)
    return executable


def require_quit(shipping, executables):
    processes = command("/bin/ps", "-axww", "-o", "pid=", "-o", "comm=", capture=True)
    for process in processes.splitlines():
        _, _, executable = process.strip().partition(" ")
        executable = executable.lstrip()
        if executable.startswith(f"{shipping}/") or Path(executable).name in executables:
            raise ValueError(f"Islandcast process is still running: {process.strip()}")


def confirm(prompt, expected):
    if input(f"{prompt}\nType {expected} to continue: ").strip() != expected:
        raise ValueError("operator stopped the rehearsal")


def rehearse(args):
    if sys.platform != "darwin" or not sys.stdin.isatty():
        raise ValueError("--real requires an interactive shell in a disposable macOS guest")

    shipping = args.shipping_app
    if shipping.is_symlink() or args.work_dir.is_symlink() or args.work_dir.exists():
        raise ValueError("use a regular shipping path and a new work directory")
    shipping = shipping.parent.resolve(strict=True) / shipping.name
    data = args.data_dir.resolve(strict=True)
    work = args.work_dir.parent.resolve(strict=True) / args.work_dir.name
    old = args.old_app.resolve(strict=True)
    new = args.new_app.resolve(strict=True)
    check_separate([old, new, shipping, data, work], check_filesystem=True)
    expected = Path.home() / "Library/Application Support/Islandcast"
    if data != expected.resolve() or not data.is_dir():
        raise ValueError(f"both apps open the current guest user's data at {expected}")
    for file in ("Clipboard/clipboard.sqlite3", "downloads-extras.sqlite3", "settings.json"):
        if not (data / file).is_file():
            raise ValueError(f"seed the synthetic store before running: {data / file}")

    executables = {verify_bundle(old), verify_bundle(new)}
    if shipping.exists():
        executables.add(verify_bundle(shipping))
    require_quit(shipping, executables)
    confirm("Confirm this is a disposable macOS guest with synthetic data and a recovery snapshot.", "GUEST")

    work.mkdir(mode=0o700)
    command("/usr/bin/ditto", data, work / "before-rehearsal")
    saved = Path(tempfile.mkdtemp(prefix=".islandcast-rehearsal-", dir=shipping.parent))
    print(f"Recovery copies of replaced bundles: {saved}", flush=True)
    for number, (name, app, checks, export) in enumerate(stages(old, new, work), 1):
        print(f"\n{number}. {name}", flush=True)
        incoming = saved / f"incoming-{number}.app"
        previous = saved / f"previous-{number}"
        command("/usr/bin/ditto", app, incoming)
        verify_bundle(incoming)
        require_quit(shipping, executables)
        if shipping.exists():
            shipping.rename(previous)
        try:
            incoming.rename(shipping)
        except OSError:
            if previous.exists() and not shipping.exists():
                previous.rename(shipping)
            raise
        command("/usr/bin/open", shipping)
        confirm(f"{checks}\nFollow the runbook, quit the app and verify child exit and staged output.", "PASS")
        require_quit(shipping, executables)
        if export is not None and (not export.is_file() or export.stat().st_size == 0):
            raise ValueError(f"missing backup export: {export}")
    print("Both directions passed the operator checks. The native bundle is installed and stopped.")


def main():
    args = arguments()
    print_plan(args)
    if args.real:
        try:
            rehearse(args)
        except (OSError, ValueError, EOFError, plistlib.InvalidFileException, subprocess.CalledProcessError) as error:
            print(f"Rehearsal stopped: {error}", file=sys.stderr)
            return 1
        except KeyboardInterrupt:
            print("Rehearsal interrupted. Follow the runbook to recover.", file=sys.stderr)
            return 130
    return 0


if __name__ == "__main__":
    sys.exit(main())
