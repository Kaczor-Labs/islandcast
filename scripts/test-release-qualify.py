#!/usr/bin/env python3
import importlib.util
import json
import os
from pathlib import Path
import plistlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("qualify", Path(__file__).with_name("release-qualify.py"))
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)

ARCHS = ("arm64", "x86_64")
REQUIREMENT = (
    'designated => identifier "com.kaczor-labs.islandcast" and anchor apple generic '
    'and certificate leaf[subject.OU] = ABC1234567\n'
)


class ReleaseChecks(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def test_archive_rejects_missing_signing_input_and_dirty_checkout(self):
        with patch.dict(os.environ, {}, clear=True), self.assertRaisesRegex(release.CheckError, "SIGN_IDENTITY"):
            release.archive(release.ROOT, self.folder / "result")
        with (
            patch.dict(os.environ, {"ISLANDCAST_SIGN_IDENTITY": "test", "ISLANDCAST_SIGN_KEYCHAIN": "test"}),
            patch.object(release, "run", return_value=b"?? stray-file\n"),
            self.assertRaisesRegex(release.CheckError, "clean checkout"),
        ):
            release.archive(release.ROOT, self.folder / "result")

    def test_signature_checks_each_slice_and_rejects_invalid_signatures(self):
        entitlements = (release.ROOT / "native/Islandcast/Islandcast.entitlements").read_bytes()
        details = b"CodeDirectory v=20500 flags=0x10000(runtime)\nTeamIdentifier=ABC1234567\n"
        extra = plistlib.loads(entitlements)
        extra["com.apple.security.get-task-allow"] = True

        for fault, reason in (
            ("verify", "codesign"),
            ("requirement", "designated requirement"),
            ("runtime", "Hardened Runtime"),
            ("entitlements", "entitlements"),
            ("adhoc", "signing team"),
            ("pinned", None),
            ("different-cert", "designated requirement"),
            ("unpinned", "designated requirement"),
            (None, None),
        ):
            def command(*args, **kwargs):
                if "--verify" in args and fault == "verify":
                    raise release.CheckError("codesign exited 1")
                if "-r-" in args:
                    if fault in {"pinned", "different-cert", "unpinned"}:
                        fingerprint = ("b" if fault == "different-cert" else "a") * 40
                        return (
                            f'designated => identifier "{release.IDENTIFIER}" and certificate leaf = H"{fingerprint}"'
                        ).encode()
                    return (b'designated => anchor apple generic\n'
                            if fault == "requirement" and "x86_64" in args else REQUIREMENT.encode())
                if "--entitlements" in args:
                    return plistlib.dumps(extra) if fault == "entitlements" else entitlements
                if "--verbose=4" in args:
                    if fault == "runtime":
                        return details.replace(b"(runtime)", b"(none)")
                    if fault in {"adhoc", "pinned", "different-cert", "unpinned"}:
                        return details.replace(b"ABC1234567", b"not set")
                    return details
                return b""

            signing = {} if fault == "unpinned" else {"ISLANDCAST_SIGN_IDENTITY": "A" * 40}
            with (
                self.subTest(fault=fault),
                patch.dict(os.environ, signing, clear=True),
                patch.object(release, "run", side_effect=command) as run,
            ):
                if reason:
                    with self.assertRaisesRegex(release.CheckError, reason):
                        release.check_signature(self.folder, ARCHS)
                else:
                    release.check_signature(self.folder, ARCHS)
                    self.assertIn("--deep", run.call_args_list[0].args)
                    self.assertIn("--strict", run.call_args_list[0].args)

    def test_linkage_rejects_slice_exports_graph_and_macho_mutations(self):
        exports = (release.ROOT / "crates/facade/include/islandcast_core.h").read_text()
        symbols = sorted(release.nominated_exports(exports))
        for fault, reason in (
            ("architecture", "architectures"),
            ("missing", "exports"),
            ("extra", "exports"),
            ("graph", "dependency graph"),
            ("macho", "Mach-O"),
            ("map", "check-linkage"),
            (None, None),
        ):
            for arch in ARCHS:
                (self.folder / f"cargo-{arch}.txt").write_text(
                    ("objc2 v1\n" if fault == "graph" else "") + "islandcast-facade v1\nlibsqlite3-sys v0.40.0\n"
                )

            def command(*args, **kwargs):
                if "lipo" in args:
                    return b"arm64\n" if fault == "architecture" else b"arm64 x86_64\n"
                if "-exports" in args:
                    exported = symbols
                    if "x86_64" in args and fault == "missing":
                        exported = symbols[:-1]
                    if "x86_64" in args and fault == "extra":
                        exported = symbols + ["ic_extra"]
                    return "".join(f"0x000100 _{name}\n" for name in exported).encode()
                if "-L" in args:
                    return b"binary:\n/usr/lib/libgpui.dylib\n" if fault == "macho" else b"binary:\n/usr/lib/libSystem.B.dylib\n"
                if any(str(arg).endswith("check-linkage.sh") for arg in args) and fault == "map":
                    raise release.CheckError("check-linkage.sh exited 1")
                return b""

            with self.subTest(fault=fault), patch.object(release, "run", side_effect=command):
                if reason:
                    with self.assertRaisesRegex(release.CheckError, reason):
                        release.check_linkage(self.folder, self.folder)
                else:
                    release.check_linkage(self.folder, self.folder)

    def test_sqlite_checks_bundled_symbols_version_and_source_id(self):
        for fault, reason in (
            ("system", "system SQLite"),
            ("symbol", "bundled SQLite"),
            ("version", "version"),
            ("source ID", "source ID"),
            (None, None),
        ):
            def command(*args, **kwargs):
                if "-L" in args:
                    return b"binary:\n/usr/lib/libsqlite3.dylib\n" if fault == "system" else b""
                if "nm" in args:
                    return (b"_sqlite3_libversion t 100 8\n" if fault == "symbol" else
                            b"_sqlite3_libversion t 100 8\n_sqlite3_sourceid t 108 8\n_sqlite3_version s 20f 0\n")
                if "-section_bytes" in args:
                    version = "3.54.0" if fault == "version" else release.SQLITE_VERSION
                    encoded = (version.encode() + b"\0").hex(" ").encode()
                    return b"0x200: " + b"ff " * 15 + encoded[:2] + b"\n0x210: " + encoded[3:]
                if "--dis-symname" in args:
                    source = "wrong" if fault == "source ID" else release.SQLITE_SOURCE_ID
                    return f'_sqlite3_sourceid:\n100: load ; literal pool for: "{source}"\n'.encode()
                return f"0000100  {release.SQLITE_VERSION}\n0000200  {release.SQLITE_SOURCE_ID}\n".encode()

            with self.subTest(fault=fault), patch.object(release, "run", side_effect=command):
                if reason:
                    with self.assertRaisesRegex(release.CheckError, reason):
                        release.check_sqlite(self.folder, ARCHS)
                else:
                    release.check_sqlite(self.folder, ARCHS)

    def test_ledger_requires_every_contract_and_its_fields(self):
        ledger = release.ROOT / "docs/cutover/parity.md"
        release.check_ledger(ledger)
        broken = self.folder / "parity.md"
        for text in (
            ledger.read_text().replace("| 34 |", "| 33 |"),
            ledger.read_text().replace("Cached usage and fake clock.", ""),
        ):
            broken.write_text(text)
            with self.assertRaisesRegex(release.CheckError, "ledger"):
                release.check_ledger(broken)

    def test_evidence_keeps_missing_and_stale_pending_and_rejects_bad_results(self):
        gate = "G7"
        digest = "a" * 64
        path = self.folder / "G7.json"
        checks = {name: {"status": "pass", "reason": "Recorded fixture"} for name in release.GATES[gate]}
        self.assertEqual(release.evidence(self.folder, gate, digest)[0], "Not verified")
        for candidate, status in (
            ({"candidate_sha256": "b" * 64, "checks": checks}, "Not verified"),
            ({"candidate_sha256": digest, "checks": {}}, "fail"),
            ({"candidate_sha256": digest, "checks": checks}, "pass"),
        ):
            path.write_text(json.dumps(candidate))
            self.assertEqual(release.evidence(self.folder, gate, digest)[0], status)
        first = next(iter(checks))
        checks[first]["status"] = "fail"
        path.write_text(json.dumps({"candidate_sha256": digest, "checks": checks}))
        self.assertEqual(release.evidence(self.folder, gate, digest)[0], "fail")

    def test_manifest_detects_swapped_build_evidence(self):
        archive = self.folder / release.APP
        archive.mkdir(parents=True)
        binary = archive / release.EXECUTABLE
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"signed executable")
        for arch in ARCHS:
            (self.folder / f"cargo-{arch}.txt").write_text("cargo tree")
            (self.folder / f"link-{arch}.txt").write_text("link map")
        release.write_manifest(self.folder, "a" * 40)
        release.check_manifest(self.folder)
        (self.folder / "link-arm64.txt").write_text("map from another build")
        with self.assertRaisesRegex(release.CheckError, "link-arm64.txt"):
            release.check_manifest(self.folder)

    def test_report_blocks_failed_checks_and_only_static_mode_accepts_pending(self):
        results = {"G1": {"status": "Not verified"}, "G2": {"status": "pass"}}
        self.assertEqual(release.exit_code(results, {"signature": {"status": "pass"}}, False), 2)
        self.assertEqual(release.exit_code(results, {"signature": {"status": "pass"}}, True), 0)
        self.assertEqual(release.exit_code(results, {"signature": {"status": "fail"}}, True), 1)
        results["G2"]["status"] = "fail"
        self.assertEqual(release.exit_code(results, {"signature": {"status": "pass"}}, False), 1)

    def test_external_path_rejects_repository_and_symlink(self):
        alias = self.folder / "link"
        alias.symlink_to(release.ROOT, target_is_directory=True)
        with self.assertRaisesRegex(release.CheckError, "outside the checkout"):
            release.external_path(alias / "evidence", release.ROOT)

    def test_run_reports_tool_exit_without_private_arguments_or_output(self):
        error = subprocess.CalledProcessError(9, ["codesign", "private argument"], stderr=b"private diagnostic")
        with patch.object(release.subprocess, "run", side_effect=error):
            with self.assertRaisesRegex(release.CheckError, "^codesign exited 9$"):
                release.run("codesign", "private argument")


if __name__ == "__main__":
    unittest.main()
