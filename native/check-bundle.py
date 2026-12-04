#!/usr/bin/env python3
"""Compare the signed native bundle to the native app's Info.plist, entitlements and xcconfig."""

import pathlib
import plistlib
import re
import subprocess
import sys

native = pathlib.Path(__file__).resolve().parent
repo = native.parent
app = pathlib.Path(sys.argv[1])
contents = app / "Contents"


def xcconfig(path, settings):
    text = re.sub(r"\\\n", " ", path.read_text())
    for line in text.splitlines():
        line = line.split("//", 1)[0].strip()
        if include := re.fullmatch(r'#include "([^"]+)"', line):
            xcconfig(path.parent / include[1], settings)
        elif setting := re.fullmatch(r"(\w+)\s*=\s*(.*)", line):
            settings[setting[1]] = setting[2]
    return settings


def resolve(value, settings):
    if isinstance(value, str):
        return re.sub(r"\$\((\w+)\)", lambda name: settings[name[1]], value)
    if isinstance(value, list):
        return [resolve(item, settings) for item in value]
    if isinstance(value, dict):
        return {key: resolve(item, settings) for key, item in value.items()}
    return value


settings = xcconfig(native / "App.xcconfig", {})
with (native / settings["INFOPLIST_FILE"]).open("rb") as source:
    expected_info = resolve(plistlib.load(source), settings)
with (contents / "Info.plist").open("rb") as source:
    actual_info = plistlib.load(source)

config = (repo / ".cargo/config.toml").read_text()
deployment = re.search(r'^MACOSX_DEPLOYMENT_TARGET = "([^"]+)"$', config, re.MULTILINE)
if not deployment or deployment[1] != expected_info["LSMinimumSystemVersion"]:
    sys.exit("Cargo deployment target differs from the native app's")
expected_info["CFBundleSupportedPlatforms"] = ["MacOSX"]

# These fields come from Xcode and vary with the build environment.
for key in (
    "BuildMachineOSBuild",
    "DTCompiler",
    "DTPlatformBuild",
    "DTPlatformName",
    "DTPlatformVersion",
    "DTSDKBuild",
    "DTSDKName",
    "DTXcode",
    "DTXcodeBuild",
):
    actual_info.pop(key, None)

with (native / settings["CODE_SIGN_ENTITLEMENTS"]).open("rb") as source:
    expected_entitlements = plistlib.load(source)
signature_entitlements = subprocess.run(
    ["codesign", "-d", "--entitlements", ":-", str(app)], capture_output=True,
)
if signature_entitlements.returncode:
    sys.exit("Could not read signed entitlements from the app")
if not signature_entitlements.stdout.strip():
    sys.exit("Missing signed entitlements")
actual_entitlements = plistlib.loads(signature_entitlements.stdout)

failed = False
for label, expected, actual in (
    ("Info.plist", expected_info, actual_info),
    ("Entitlements", expected_entitlements, actual_entitlements),
):
    for key in sorted(expected.keys() | actual.keys()):
        if (key not in expected or key not in actual or
                plistlib.dumps({key: expected[key]}) != plistlib.dumps({key: actual[key]})):
            print(f"{label} {key}: expected {expected.get(key)!r}, found {actual.get(key)!r}", file=sys.stderr)
            failed = True

if failed:
    sys.exit(1)

expected_executable = contents / "MacOS" / expected_info["CFBundleExecutable"]
if list(expected_executable.parent.iterdir()) != [expected_executable]:
    sys.exit("Expected exactly one executable in Contents/MacOS")

subprocess.run(["codesign", "--verify", "--strict", str(app)], check=True)
signature = subprocess.check_output(["codesign", "-dv", str(app)], stderr=subprocess.STDOUT)
if not re.search(rb"flags=0x[0-9a-f]+\([^\n)]*\bruntime\b", signature):
    sys.exit("Expected Hardened Runtime")
print("Bundle metadata, entitlements and Hardened Runtime match the contract")
