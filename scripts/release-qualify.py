#!/usr/bin/env python3
"""Archive and inspect Islandcast without starting its application process."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import subprocess
import sys
from xml.parsers.expat import ExpatError

ROOT = Path(__file__).resolve().parents[1]
APP = Path("Islandcast.xcarchive/Products/Applications/Islandcast.app")
EXECUTABLE = Path("Contents/MacOS/islandcast")
IDENTIFIER = "com.kaczor-labs.islandcast"
ARCHITECTURES = {"arm64": "aarch64-apple-darwin", "x86_64": "x86_64-apple-darwin"}
ENTITLEMENTS = ROOT / "native/Islandcast/Islandcast.entitlements"
SQLITE_VERSION = "3.54.1"
SQLITE_SOURCE_ID = "2026-10-16 14:45:20 555e07ef33f69a0957d24d8e555b702464a131d6f1607f4c3c1e4551e8e6ca76"
GATES = {
    "G1": tuple(f"contract-{i:02}" for i in range(1, 35)),
    "G2": ("linux-c-consumer", "linux-core-tests", "linux-storage-off", "macos-swift6-consumer",
           "panic-teardown-cancellation", "sanitizer-soak"),
    "G3": ("signed-process-sqlite", "fresh-and-legacy-indexed", "trigram-and-secure-delete",
           "search-past-resident-window", "wal-recovery", "format-2-live-wal", "old-release-read"),
    "G4": ("guest-permission-lifecycle", "real-operations-per-target", "prompt-timing", "signed-upgrade"),
    "G5": ("single-lease", "dictation-preemption", "http-busy", "discard-stale-text",
           "worker-kill-and-reap", "host-death"),
    "G6": ("owner-recording-acceptance", "activation-and-focus", "ime-and-keys", "voiceover",
           "motion", "displays-spaces-fullscreen"),
    "G7": ("sequential-idle-measurements", "hotkey-quiet-wake-settings", "cpu-wakeups-and-footprint"),
    "G8": ("host-under-100-mb-and-returns", "worker-peaks", "dictation-latency"),
    "G9": ("cancel-and-stale-completion", "kill-worker-during-publish", "kill-host", "conflict-jobs",
           "interrupt-partial-output", "rollback-both-directions"),
}


class CheckError(Exception):
    pass


def run(*args, cwd=ROOT, read_stderr=False, log=None, env=None) -> bytes:
    tool = Path(args[0]).name
    if tool == "xcrun" or tool == "bash":
        tool = Path(args[1]).name
    try:
        if log is not None:
            with log.open("wb") as stream:
                subprocess.run(args, cwd=cwd, env=env, check=True, stdout=stream, stderr=subprocess.STDOUT)
            return b""
        result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, check=True)
        return result.stderr if read_stderr else result.stdout
    except subprocess.CalledProcessError as error:
        detail = f"; see {log.name}" if log is not None else ""
        raise CheckError(f"{tool} exited {error.returncode}{detail}") from None
    except FileNotFoundError:
        raise CheckError(f"could not run {tool}") from None


def external_path(path: Path, root: Path) -> Path:
    path = path.expanduser().resolve()
    root = root.resolve()
    if path == root or root in path.parents:
        raise CheckError("archive and evidence paths must be outside the checkout")
    return path


def archive(root: Path, output: Path) -> None:
    identity = os.environ.get("ISLANDCAST_SIGN_IDENTITY")
    keychain = os.environ.get("ISLANDCAST_SIGN_KEYCHAIN")
    if not identity or identity == "-":
        raise CheckError("set ISLANDCAST_SIGN_IDENTITY to a non-ad-hoc signing identity")
    if not keychain:
        raise CheckError("set ISLANDCAST_SIGN_KEYCHAIN to the signing keychain")
    timestamp = os.environ.get("ISLANDCAST_SIGN_TIMESTAMP", "secure")
    if timestamp not in {"secure", "none"}:
        raise CheckError("ISLANDCAST_SIGN_TIMESTAMP must be secure or none")

    output = external_path(output, root)
    if run("git", "status", "--porcelain", "--untracked-files=all", "--ignore-submodules=none", cwd=root):
        raise CheckError("archive requires a clean checkout")
    commit = run("git", "rev-parse", "HEAD", cwd=root).decode().strip()
    if output.exists():
        raise CheckError("archive output directory already exists")
    output.mkdir(mode=0o700, parents=True)

    build_env = {key: value for key, value in os.environ.items() if not key.startswith("ISLANDCAST_SIGN_")}
    build_env["LIBSQLITE3_SYS_USE_PKG_CONFIG"] = "0"
    for arch, target in ARCHITECTURES.items():
        graph = run("cargo", "tree", "--locked", "-p", "islandcast-facade", "--target", target,
                    "--edges", "normal,build", "--prefix", "depth", "--format", "{p}", cwd=root, env=build_env)
        (output / f"cargo-{arch}.txt").write_bytes(graph)

    # Xcode can archive without searching the user's keychain list. Sign the archived product in place.
    run("xcodebuild", "-quiet", "-project", "native/Islandcast.xcodeproj", "-scheme", "Islandcast",
        "-configuration", "Release", "-destination", "generic/platform=macOS",
        "-derivedDataPath", output / "DerivedData", "-archivePath", output / APP.parts[0],
        "ARCHS=arm64 x86_64", "ONLY_ACTIVE_ARCH=NO", "CODE_SIGNING_ALLOWED=NO",
        f"LD_MAP_FILE_PATH={output}/link-$(CURRENT_ARCH).txt", "archive",
        cwd=root, env=build_env, log=output / "xcodebuild.log")
    app = output / APP
    run("codesign", "--force", "--sign", identity, "--keychain", Path(keychain).expanduser(),
        "--options", "runtime", "--entitlements", root / ENTITLEMENTS.relative_to(ROOT),
        "--timestamp=none" if timestamp == "none" else "--timestamp", app, cwd=root)
    write_manifest(output, commit)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def manifest_paths() -> list:
    return [APP / EXECUTABLE] + [
        Path(f"{name}-{arch}.txt") for arch in ARCHITECTURES for name in ("cargo", "link")
    ]


def write_manifest(folder: Path, commit: str) -> None:
    manifest = {"commit": commit, "files": {str(path): sha256(folder / path) for path in manifest_paths()}}
    (folder / "archive.json").write_text(json.dumps(manifest, indent=2) + "\n")


def unique_object(pairs: list) -> dict:
    record = dict(pairs)
    if len(record) != len(pairs):
        raise ValueError("duplicate JSON key")
    return record


def check_manifest(folder: Path) -> dict:
    manifest = json.loads((folder / "archive.json").read_text(), object_pairs_hook=unique_object)
    if not isinstance(manifest, dict) or not re.fullmatch(r"[a-f0-9]{40}", str(manifest.get("commit"))):
        raise CheckError("invalid archive manifest commit")
    hashes = manifest.get("files")
    if not isinstance(hashes, dict) or set(hashes) != {str(path) for path in manifest_paths()}:
        raise CheckError("invalid archive manifest file list")
    for path in manifest_paths():
        if hashes[str(path)] != sha256(folder / path):
            raise CheckError(f"archive manifest digest differs for {path.name}")
    return manifest


def architectures(binary: Path) -> tuple:
    actual = run("xcrun", "lipo", "-archs", binary).decode().split()
    if set(actual) != ARCHITECTURES.keys():
        raise CheckError("expected arm64 and x86_64 architectures")
    return tuple(actual)


def developer_id_requirement(requirement: str, identifier: str, team: str) -> bool:
    syntax = requirement.replace(" /* exists */", "")
    name = re.escape(identifier)
    return re.fullmatch(
        rf"designated => (?:anchor apple generic and {name}|{name} and anchor apple generic)"
        r" and \(certificate leaf\[field\.1\.2\.840\.113635\.100\.6\.1\.9\] or "
        r"certificate 1\[field\.1\.2\.840\.113635\.100\.6\.2\.6\] and "
        r"certificate leaf\[field\.1\.2\.840\.113635\.100\.6\.1\.13\] and "
        rf'certificate leaf\[subject\.OU\] = (?:"{team}"|{team})\)', syntax,
    ) is not None


def check_signature(app: Path, archs: tuple, *, allow_untimestamped: bool = False) -> dict:
    run("codesign", "--verify", "--deep", "--strict", "--all-architectures", app)
    expected_entitlements = plistlib.dumps(plistlib.loads(ENTITLEMENTS.read_bytes()))
    requirements = set()
    signing = {}
    identifier = f'identifier "{IDENTIFIER}"'
    for arch in archs:
        display = ("codesign", "-d", "--architecture", arch)
        details = run(*display, "--verbose=4", app, read_stderr=True).decode()
        if not re.search(r"^CodeDirectory .*flags=0x[0-9a-f]+\([^\n)]*\bruntime\b", details, re.MULTILINE):
            raise CheckError(f"{arch}: Hardened Runtime flag missing")
        timestamp = re.search(r"^Timestamp=([^\n]+)$", details, re.MULTILINE)
        timestamp = timestamp[1].strip() if timestamp else None
        if not timestamp and not allow_untimestamped:
            raise CheckError(f"{arch}: secure signing timestamp missing")
        team = re.search(r"^TeamIdentifier=([A-Z0-9]{10})$", details, re.MULTILINE)
        requirement = run(*display, "-r-", app).decode().strip()
        leaf = re.fullmatch(re.escape(f"designated => {identifier}") + r' and certificate leaf = H"([a-fA-F0-9]{40})"',
                            requirement)
        if leaf:
            fingerprint = os.environ.get("ISLANDCAST_SIGN_IDENTITY", "")
            if fingerprint.lower() != leaf[1].lower():
                raise CheckError(f"{arch}: certificate-pinned designated requirement needs the matching identity SHA-1")
            policy = f'{identifier} and certificate leaf = H"{leaf[1]}"'
        else:
            if not team:
                raise CheckError(f"{arch}: signing team missing")
            syntax = re.sub(r'"(?:\\.|[^"\\])*"', '""', requirement)
            developer_id = developer_id_requirement(requirement, identifier, team[1])
            if (not (developer_id or requirement.startswith(f"designated => {identifier} and "))
                    or not re.search(r"\banchor apple generic\b", syntax)
                    or not re.search(r"\bcertificate leaf(?:\[subject\.(?:OU|CN)\])?\s*=", syntax)
                    or (not developer_id and re.search(r"\bor\b|!", syntax))):
                raise CheckError(f"{arch}: unexpected designated requirement")
            policy = f'{identifier} and anchor apple generic and certificate leaf[subject.OU] = "{team[1]}"'
        requirements.add((requirement, policy))
        run("codesign", "--verify", "--strict", "--architecture", arch, "--test-requirement", f"={policy}", app)

        entitlements = run(*display, "--entitlements", ":-", app)
        if not entitlements.strip() or plistlib.dumps(plistlib.loads(entitlements)) != expected_entitlements:
            raise CheckError(f"{arch}: signed entitlements differ from the native entitlement file")
        signing[arch] = {"team": team[1] if team else None, "timestamp": timestamp or None}
    if len(requirements) != 1:
        raise CheckError("signing team or designated requirement differs between architectures")
    return signing


def nominated_exports(header: str) -> set:
    return set(re.findall(r"^int32_t (ic_\w+)\(", header, re.MULTILINE))


def check_linkage(app: Path, folder: Path) -> None:
    binary = app / EXECUTABLE
    expected = nominated_exports((ROOT / "crates/facade/include/islandcast_core.h").read_text())
    if not expected:
        raise CheckError("no nominated exports in the facade header")
    for arch in architectures(binary):
        graph = (folder / f"cargo-{arch}.txt").read_text()
        nodes, children, stack = [], {}, []
        for line in filter(str.strip, graph.splitlines()):
            match = re.fullmatch(r"(\d+)(\S+) (v\S+)(?: .*)?", line)
            # One root, and each line at most one level below the previous: anything else could re-parent crates.
            if not match or int(match[1]) > len(stack) or (int(match[1]) == 0) != (not stack):
                raise CheckError(f"{arch}: invalid native dependency graph")
            depth, name, version = match.groups()
            nodes.append((depth, name, version))
            del stack[int(depth):]
            if stack:
                children.setdefault(stack[-1], set()).add(f"{name} {version}")
            stack.append(f"{name} {version}")
        # objc2 may be reached only through islandcast-mac: walk from the facade without entering it.
        reached, todo = set(), [f"{n} {v}" for d, n, v in nodes[:1] if d == "0" and n == "islandcast-facade"]
        while todo:
            node = todo.pop()
            if node not in reached and not node.startswith("islandcast-mac "):
                reached.add(node)
                todo.extend(children.get(node, ()))
        if (not reached
                or any(re.fullmatch(r"gpui[\w-]*|islandcast-ui", name, re.IGNORECASE) for _, name, _ in nodes)
                or any(node.lower().startswith("objc2") for node in reached)):
            raise CheckError(f"{arch}: invalid native dependency graph")
        dylibs = run("xcrun", "otool", "-arch", arch, "-L", binary).decode().splitlines()[1:]
        if re.search(r"gpui|objc2", "\n".join(dylibs), re.IGNORECASE):
            raise CheckError(f"{arch}: Mach-O loads GPUI or objc2")
        exports = run("xcrun", "dyld_info", "-arch", arch, "-exports", binary).decode()
        actual = set(re.findall(r"(?:^|\s)_(ic_\w+)(?=\s|$)", exports))
        if actual != expected:
            missing = ", ".join(sorted(expected - actual)) or "none"
            extra = ", ".join(sorted(actual - expected)) or "none"
            raise CheckError(f"{arch}: incorrect ic_* exports (missing: {missing}; extra: {extra})")
    run("bash", ROOT / "native/check-linkage.sh", app, folder / "link")


def check_sqlite(binary: Path, archs: tuple) -> None:
    for arch in archs:
        libraries = run("xcrun", "otool", "-arch", arch, "-L", binary).decode().splitlines()[1:]
        if re.search(r"libsqlite|SQLite\.framework", "\n".join(libraries), re.IGNORECASE):
            raise CheckError(f"{arch}: Mach-O loads system SQLite or another SQLite dylib")
        symbols = run("xcrun", "nm", "-arch", arch, "--no-llvm-bc", "-P", binary).decode()
        defined = set(re.findall(r"^_(sqlite3_\w+) [Tt] ", symbols, re.MULTILINE))
        version = re.search(r"^_sqlite3_version [sS] ([a-fA-F0-9]+) ", symbols, re.MULTILINE)
        if not version or not {"sqlite3_libversion", "sqlite3_sourceid"} <= defined:
            raise CheckError(f"{arch}: bundled SQLite version functions missing")
        constants = run("xcrun", "dyld_info", "-arch", arch, "-section_bytes", "__TEXT", "__const", binary)
        expected = SQLITE_VERSION.encode() + b"\0"
        if constant_bytes(constants, int(version[1], 16), len(expected)) != expected:
            raise CheckError(f"{arch}: bundled SQLite version must be {SQLITE_VERSION}")
        source_id = run("xcrun", "llvm-objdump", "--macho", f"--arch={arch}", "--disassemble",
                        "--dis-symname", "_sqlite3_sourceid", binary)
        literals = re.findall(rb'literal pool for: "([^"]+)"', source_id)
        if literals != [SQLITE_SOURCE_ID.encode()]:
            raise CheckError(f"{arch}: bundled SQLite source ID differs from the pinned amalgamation")


def constant_bytes(section: bytes, address: int, length: int) -> bytes:
    value = bytearray()
    for row in re.finditer(rb"^0x([0-9A-Fa-f]+): ((?:[0-9A-Fa-f]{2} *)+)$", section, re.MULTILINE):
        start = int(row[1], 16)
        data = bytes.fromhex(row[2].decode())
        offset = address + len(value) - start
        if 0 <= offset < len(data):
            value.extend(data[offset:offset + length - len(value)])
            if len(value) == length:
                break
    return bytes(value)


def check_ledger(path: Path) -> None:
    rows = []
    for line in path.read_text().splitlines():
        if re.match(r"^\|\s*\d+\s*\|", line):
            fields = [field.strip() for field in line.strip("|").split("|")]
            if len(fields) != 6 or not all(fields) or not re.search(r"/issues/\d+\)", fields[2]):
                raise CheckError("ledger row lacks a contract, owner, fixture or pass condition")
            rows.append(int(fields[0]))
    if rows != list(range(1, 35)):
        raise CheckError("ledger must contain contracts 1 through 34 in order")


def combine(statuses: list) -> str:
    if not statuses or any(status not in ("pass", "Not verified") for status in statuses):
        return "fail"
    if "Not verified" in statuses:
        return "Not verified"
    return "pass"


def evidence(folder: Path, gate: str, digest: str) -> tuple:
    if folder is None:
        return "Not verified", "set ISLANDCAST_RELEASE_EVIDENCE to the private evidence directory"
    filename = f"{gate}.json"
    try:
        record = json.loads((folder / filename).read_text(), object_pairs_hook=unique_object)
    except FileNotFoundError:
        hint = " (use scripts/idle-measure.py for the idle runs)" if gate == "G7" else ""
        return "Not verified", f"missing {filename}{hint}"
    except (OSError, ValueError):
        return "fail", f"cannot read {filename}"
    if not isinstance(record, dict) or not re.fullmatch(r"[a-f0-9]{64}", str(record.get("candidate_sha256"))):
        return "fail", f"{filename} needs a candidate SHA-256"
    if record["candidate_sha256"] != digest or digest is None:
        return "Not verified", f"{filename} does not match the verified archive"
    checks = record.get("checks")
    if not isinstance(checks, dict) or set(checks) != set(GATES[gate]):
        return "fail", f"{filename} must contain exactly the required checks for {gate}"
    reasons = []
    statuses = []
    for name in GATES[gate]:
        check = checks[name]
        if (not isinstance(check, dict) or check.get("status") not in ("pass", "fail", "Not verified")
                or not isinstance(check.get("reason"), str) or not check["reason"].strip()):
            return "fail", f"{filename}: {name} needs a valid status and reason"
        statuses.append(check["status"])
        reasons.append(f"{name} [{check['status']}]: {check['reason']}")
    return combine(statuses), "\n".join(reasons)


def static_result(check, reason: str) -> dict:
    try:
        check()
    except CheckError as error:
        return {"status": "fail", "reason": str(error)}
    except (OSError, ValueError, plistlib.InvalidFileException, ExpatError):
        return {"status": "fail", "reason": "missing, unreadable or malformed input"}
    return {"status": "pass", "reason": reason}


def qualify(folder: Path, evidence_folder: Path, *, allow_untimestamped: bool = False) -> dict:
    app = folder / APP
    binary = app / EXECUTABLE
    manifest = {}
    signing = {}

    def record_manifest():
        manifest.update(check_manifest(folder))

    def record_signature():
        signing.update(check_signature(app, architectures(binary), allow_untimestamped=allow_untimestamped))

    static = {
        "ledger": static_result(
            lambda: check_ledger(ROOT / "docs/cutover/parity.md"), "all 34 rows name owners, fixtures and pass conditions"),
        "archive": static_result(record_manifest, "signed executable, link maps and dependency graphs match archive manifest"),
        "signature": static_result(
            record_signature,
            "strict deep verification, designated requirement, Hardened Runtime and exact entitlements"),
        "linkage": static_result(lambda: check_linkage(app, folder), "Mach-O, exports, link maps and dependency graphs"),
        "sqlite": static_result(
            lambda: check_sqlite(binary, architectures(binary)), f"bundled SQLite {SQLITE_VERSION}; {SQLITE_SOURCE_ID}"),
    }
    by_gate = {"G1": ("ledger",), "G2": ("archive", "signature", "linkage"), "G3": ("sqlite",)}
    candidate = manifest.get("files", {}).get(str(APP / EXECUTABLE))
    if static["signature"]["status"] != "pass":
        candidate = None
    gates = {}
    for gate in GATES:
        status, reason = evidence(evidence_folder, gate, candidate)
        local = [static[name] for name in by_gate.get(gate, ())]
        gates[gate] = {
            "status": combine([status] + [check["status"] for check in local]),
            "reason": "\n".join([check["reason"] for check in local] + [reason]),
        }
    return {"commit": manifest.get("commit"), "candidate_sha256": candidate, "signing": signing or None,
            "static": static, "gates": gates}


def exit_code(gates: dict, static: dict, static_only: bool) -> int:
    statuses = [result["status"] for result in static.values()]
    if not static_only:
        statuses += [result["status"] for result in gates.values()]
    return {"pass": 0, "fail": 1, "Not verified": 2}[combine(statuses)]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("archive").add_argument("directory", type=Path)
    verify = commands.add_parser("verify")
    verify.add_argument("directory", type=Path)
    verify.add_argument("--static-only", action="store_true", help="use only static checks for the exit status")
    verify.add_argument("--allow-untimestamped", action="store_true", help="allow signing without a secure timestamp")
    commands.add_parser("evidence-keys", help="print the required evidence checks for each gate")
    args = parser.parse_args()
    try:
        if args.command == "evidence-keys":
            print(json.dumps(GATES, indent=2))
            return 0
        folder = external_path(args.directory, ROOT)
        if args.command == "archive":
            archive(ROOT, folder)
            return 0
        private_dir = os.environ.get("ISLANDCAST_RELEASE_EVIDENCE")
        report = qualify(folder, external_path(Path(private_dir), ROOT) if private_dir else None,
                         allow_untimestamped=args.allow_untimestamped)
        print(json.dumps(report, indent=2))
        return exit_code(report["gates"], report["static"], args.static_only)
    except CheckError as error:
        print(error, file=sys.stderr)
    except (OSError, ValueError):
        print("could not read or write release qualification inputs", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
