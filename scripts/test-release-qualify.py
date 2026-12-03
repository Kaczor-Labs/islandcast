#!/usr/bin/env python3
import importlib.util
from io import StringIO
import json
import os
from pathlib import Path
import plistlib
import re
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
DEVELOPER_ID_REQUIREMENT = (
    'designated => anchor apple generic and identifier "com.kaczor-labs.islandcast" and '
    '(certificate leaf[field.1.2.840.113635.100.6.1.9] /* exists */ or '
    'certificate 1[field.1.2.840.113635.100.6.2.6] /* exists */ and '
    'certificate leaf[field.1.2.840.113635.100.6.1.13] /* exists */ and '
    'certificate leaf[subject.OU] = ABC1234567)\n'
)
TIMESTAMP = "Dec 2, 2026 at 10:00:00 PM"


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

    def test_archive_preserves_output_and_isolates_signing_inputs(self):
        output = self.folder / "archive"
        signing = {"ISLANDCAST_SIGN_IDENTITY": "Test Signer", "ISLANDCAST_SIGN_KEYCHAIN": "test-keychain"}

        def command(*args, **kwargs):
            return b"a" * 40 + b"\n" if args[:2] == ("git", "rev-parse") else b""

        for overrides, error in (
            ({"ISLANDCAST_SIGN_IDENTITY": "-"}, "non-ad-hoc"),
            ({"ISLANDCAST_SIGN_KEYCHAIN": ""}, "SIGN_KEYCHAIN"),
            ({"ISLANDCAST_SIGN_TIMESTAMP": "off"}, "SIGN_TIMESTAMP"),
        ):
            with (
                self.subTest(error=error),
                patch.dict(os.environ, signing | overrides, clear=True),
                patch.object(release, "run", side_effect=command) as run,
                self.assertRaisesRegex(release.CheckError, error),
            ):
                release.archive(release.ROOT, output)
            run.assert_not_called()
            self.assertFalse(output.exists())

        with patch.object(release, "run", side_effect=command) as run, patch.object(release, "write_manifest") as manifest:
            for mode, option in (("secure", "--timestamp"), ("none", "--timestamp=none")):
                output = self.folder / mode
                with patch.dict(os.environ, signing | {"ISLANDCAST_SIGN_TIMESTAMP": mode, "KEEP_ME": "yes"}, clear=True):
                    release.archive(release.ROOT, output)
                build = next(call for call in run.call_args_list if call.args[0] == "xcodebuild")
                tree = next(call.args for call in run.call_args_list if call.args[0] == "cargo")
                self.assertEqual(tree[tree.index("--prefix") + 1], "depth")
                self.assertEqual(build.kwargs["env"], {"KEEP_ME": "yes", "LIBSQLITE3_SYS_USE_PKG_CONFIG": "0"})
                sign = next(call.args for call in run.call_args_list if call.args[0] == "codesign")
                self.assertEqual(sign[sign.index("--options") + 1], "runtime")
                self.assertEqual(sign[sign.index("--sign") + 1], signing["ISLANDCAST_SIGN_IDENTITY"])
                self.assertEqual(sign[sign.index("--keychain") + 1], Path(signing["ISLANDCAST_SIGN_KEYCHAIN"]))
                self.assertIn(option, sign)
                manifest.assert_called_with(output.resolve(), "a" * 40)
                run.reset_mock()
            sentinel = output / "keep"
            sentinel.write_text("unchanged")
            with patch.dict(os.environ, signing, clear=True), self.assertRaisesRegex(release.CheckError, "already exists"):
                release.archive(release.ROOT, output)
            self.assertEqual(sentinel.read_text(), "unchanged")
            self.assertTrue(all(call.args[0] == "git" for call in run.call_args_list))

    def test_signature_checks_each_slice_and_rejects_invalid_signatures(self):
        entitlements = (release.ROOT / "native/Islandcast/Islandcast.entitlements").read_bytes()
        details = f"CodeDirectory v=20500 flags=0x10000(runtime)\nTeamIdentifier=ABC1234567\nTimestamp={TIMESTAMP}\n".encode()
        extra = plistlib.loads(entitlements)
        extra["com.apple.security.get-task-allow"] = True

        for fault, reason in (
            ("verify", "codesign"),
            ("requirement", "designated requirement"),
            ("missing-anchor", "designated requirement"),
            ("missing-intermediate", "designated requirement"),
            ("missing-leaf-marker", "designated requirement"),
            ("disjunction", "designated requirement"),
            ("negation", "designated requirement"),
            ("different-slice", "differs between architectures"),
            ("policy", "codesign"),
            ("runtime", "Hardened Runtime"),
            ("entitlements", "entitlements"),
            ("empty-entitlements", "entitlements"),
            ("adhoc", "signing team"),
            ("pinned", None),
            ("untimestamped", "timestamp"),
            ("developer-id", None),
            ("different-cert", "designated requirement"),
            ("unpinned", "designated requirement"),
            (None, None),
        ):
            def command(*args, **kwargs):
                if ("--verify" in args and fault == "verify") or ("--test-requirement" in args and fault == "policy"):
                    raise release.CheckError("codesign exited 1")
                if "-r-" in args:
                    if fault in {"pinned", "different-cert", "unpinned"}:
                        fingerprint = ("b" if fault == "different-cert" else "a") * 40
                        return (
                            f'designated => identifier "{release.IDENTIFIER}" and certificate leaf = H"{fingerprint}"'
                        ).encode()
                    requirements = {
                        "missing-anchor": REQUIREMENT.replace(" and anchor apple generic", ""),
                        "missing-intermediate": DEVELOPER_ID_REQUIREMENT.replace("6.2.6", "6.2.7"),
                        "missing-leaf-marker": DEVELOPER_ID_REQUIREMENT.replace("6.1.13", "6.1.14"),
                        "disjunction": REQUIREMENT.replace(" and certificate", " or certificate"),
                        "negation": REQUIREMENT.replace(" and certificate", " and !certificate"),
                        "developer-id": DEVELOPER_ID_REQUIREMENT,
                    }
                    if "x86_64" in args:
                        requirements["requirement"] = "designated => anchor apple generic"
                        requirements["different-slice"] = DEVELOPER_ID_REQUIREMENT
                    return requirements.get(fault, REQUIREMENT).encode()
                if "--entitlements" in args:
                    if fault == "empty-entitlements":
                        return b""
                    return plistlib.dumps(extra) if fault == "entitlements" else entitlements
                if "--verbose=4" in args:
                    if fault == "runtime":
                        return details.replace(b"(runtime)", b"(none)")
                    if fault in {"adhoc", "pinned", "different-cert", "unpinned"}:
                        if fault == "pinned":
                            return details.split(b"Timestamp=")[0].replace(b"ABC1234567", b"not set")
                        return details.replace(b"ABC1234567", b"not set")
                    if fault == "untimestamped":
                        return details.split(b"Timestamp=")[0] + b"Signed Time=local time\n"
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
                    signature = release.check_signature(self.folder, ARCHS, allow_untimestamped=fault == "pinned")
                    expected = {"team": None, "timestamp": None} if fault == "pinned" else {
                        "team": "ABC1234567", "timestamp": TIMESTAMP,
                    }
                    self.assertEqual(signature, dict.fromkeys(ARCHS, expected))
                    self.assertIn("--deep", run.call_args_list[0].args)
                    self.assertIn("--strict", run.call_args_list[0].args)
                    policies = [call.args for call in run.call_args_list if "--test-requirement" in call.args]
                    self.assertEqual([args[args.index("--architecture") + 1] for args in policies], list(ARCHS))
                    policy = (f'certificate leaf = H"{"a" * 40}"' if fault == "pinned" else
                              'anchor apple generic and certificate leaf[subject.OU] = "ABC1234567"')
                    self.assertTrue(all(f'=identifier "{release.IDENTIFIER}" and {policy}' in args for args in policies))

    def test_worker_exports_are_forced_by_the_app_linker(self):
        header = (release.ROOT / "crates/facade/include/islandcast_core.h").read_text()
        config = (release.ROOT / "native/App.xcconfig").read_text()
        expected = {name for name in release.nominated_exports(header) if name.startswith("ic_worker_")}
        forced = set(re.findall(r",-u,_(ic_worker_\w+)\b", config))
        self.assertTrue(expected)
        self.assertEqual(forced, expected)

    def test_linkage_rejects_slice_exports_graph_and_macho_mutations(self):
        exports = (release.ROOT / "crates/facade/include/islandcast_core.h").read_text()
        symbols = sorted(release.nominated_exports(exports))
        for fault, reason in (
            ("architecture", "architectures"),
            ("missing", "exports"),
            ("extra", "exports"),
            ("graph", "dependency graph"),
            ("gpui-with-adapter", "dependency graph"),
            ("no-facade", "dependency graph"),
            ("macho", "Mach-O"),
            ("dynamic-objc2", "Mach-O"),
            ("map", "check-linkage"),
            ("direct-objc2", "dependency graph"),
            ("second-root", "dependency graph"),
            ("malformed", "dependency graph"),
            ("shared-bypass", "dependency graph"),
            ("static-adapter", None),
            (None, None),
        ):
            for arch in ARCHS:
                (self.folder / f"cargo-{arch}.txt").write_text(
                    ("0islandcast-facade v1\n" if fault != "no-facade" else "")
                    + ("1objc2 v1\n" if fault == "graph" else "")
                    + ("1islandcast-mac v1\n2objc2 v1\n3objc2-encode v1\n"
                       if fault in {"static-adapter", "dynamic-objc2", "gpui-with-adapter", "direct-objc2"} else "")
                    + ("1islandcast-core v1\n2objc2-encode v1 (*)\n" if fault == "direct-objc2" else "")
                    + ("1islandcast-mac v1\n2shared v1\n3objc2 v1\n1islandcast-core v1\n2shared v1 (*)\n"
                       if fault == "shared-bypass" else "")
                    + ("1islandcast-mac v1\n1bad-line\n2objc2 v1\n" if fault == "malformed" else "")
                    + ("0other-root v1\n1objc2 v1\n" if fault == "second-root" else "")
                    + ("1gpui v1\n" if fault == "gpui-with-adapter" else "")
                    + "1libsqlite3-sys v0.40.0\n"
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
                    if fault == "dynamic-objc2":
                        return b"binary:\n/usr/lib/libobjc2.dylib\n"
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
        text = ledger.read_text()
        row = next(line for line in text.splitlines() if line.startswith("| 1 |"))
        fields = row.split("|")
        fields[5] = " "
        for mutation in (
            text.replace("| 34 |", "| 33 |"),
            text.replace(row, "|".join(fields)),
            text.replace("/issues/", "/pull/"),
        ):
            broken.write_text(mutation)
            with self.assertRaisesRegex(release.CheckError, "ledger"):
                release.check_ledger(broken)

    def test_evidence_keeps_missing_and_stale_pending_and_rejects_bad_results(self):
        gate = "G7"
        digest = "a" * 64
        path = self.folder / "G7.json"
        checks = {name: {"status": "pass", "reason": "Recorded fixture"} for name in release.GATES[gate]}
        self.assertEqual(release.evidence(self.folder, gate, digest)[0], "Not verified")
        self.assertEqual(release.evidence(None, gate, digest)[0], "Not verified")
        self.assertEqual(release.evidence(self.folder / "missing", gate, digest)[0], "Not verified")
        for candidate, status in (
            ({"candidate_sha256": "wrong", "checks": checks}, "fail"),
            ({"candidate_sha256": "b" * 64, "checks": checks}, "Not verified"),
            ({"candidate_sha256": digest, "checks": {}}, "fail"),
            ({"candidate_sha256": digest, "checks": checks}, "pass"),
        ):
            path.write_text(json.dumps(candidate))
            self.assertEqual(release.evidence(self.folder, gate, digest)[0], status)
        first = next(iter(checks))
        for status, reason in (("fail", "Bad run"), ("skipped", "Bad run"), ("pass", " "), ("pass", "")):
            checks[first] = {"status": status, "reason": reason}
            path.write_text(json.dumps({"candidate_sha256": digest, "checks": checks}))
            result, detail = release.evidence(self.folder, gate, digest)
            self.assertEqual(result, "fail")
            if status != "fail":
                self.assertIn("needs a valid status and reason", detail)
        checks[first] = {"status": "pass", "reason": "Recorded fixture"}
        valid = json.dumps({"candidate_sha256": digest, "checks": checks})
        for broken in (valid[:-1], valid.replace('"status": "pass"', '"status": "fail", "status": "pass"', 1)):
            path.write_text(broken)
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
        accepted = release.check_manifest(self.folder)
        manifest = self.folder / "archive.json"
        for invalid, reason in (
            (accepted | {"commit": "not a commit"}, "manifest commit"),
            (accepted | {"files": accepted["files"] | {"extra": "a" * 64}}, "manifest file list"),
        ):
            manifest.write_text(json.dumps(invalid))
            with self.assertRaisesRegex(release.CheckError, reason):
                release.check_manifest(self.folder)
        manifest.write_text(json.dumps(accepted))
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

    def test_unknown_or_empty_statuses_and_invalid_static_input_fail_closed(self):
        for statuses in ([], ["skipped"], ["pass", "skipped"], ["Not verified", "skipped"]):
            with self.subTest(statuses=statuses):
                self.assertEqual(release.combine(statuses), "fail")
        self.assertEqual(release.combine(["pass", "pass"]), "pass")
        self.assertEqual(release.combine(["pass", "Not verified"]), "Not verified")
        self.assertEqual(release.combine(["Not verified", "fail"]), "fail")

        def malformed():
            raise ValueError("fixture cannot be decoded")

        self.assertEqual(release.static_result(malformed, "good")["status"], "fail")

    def test_qualify_binds_evidence_to_the_signature_and_maps_static_checks(self):
        digest = "a" * 64
        signature = {"arm64": {"team": "ABC1234567", "timestamp": TIMESTAMP}}
        for gate, names in release.GATES.items():
            checks = {name: {"status": "pass", "reason": "Recorded fixture"} for name in names}
            (self.folder / f"{gate}.json").write_text(json.dumps({"candidate_sha256": digest, "checks": checks}))
        manifest = {"commit": "a" * 40, "files": {str(release.APP / release.EXECUTABLE): digest}}
        for failure in ("signature", "sqlite", None):
            with (
                self.subTest(failure=failure),
                patch.object(release, "architectures", return_value=ARCHS),
                patch.object(release, "check_ledger"),
                patch.object(release, "check_manifest", return_value=manifest),
                patch.object(release, "check_linkage"),
                patch.object(release, "check_signature", return_value=signature,
                             side_effect=release.CheckError("signature error") if failure == "signature" else None),
                patch.object(release, "check_sqlite",
                             side_effect=release.CheckError("sqlite error") if failure == "sqlite" else None),
            ):
                report = release.qualify(self.folder, self.folder)
                self.assertEqual(report["candidate_sha256"], None if failure == "signature" else digest)
                actual = {gate: result["status"] for gate, result in report["gates"].items()}
                expected = dict.fromkeys(release.GATES, "Not verified" if failure == "signature" else "pass")
                if failure:
                    gate = "G2" if failure == "signature" else "G3"
                    expected[gate] = "fail"
                    self.assertIn(f"{failure} error", report["gates"][gate]["reason"])
                self.assertEqual(actual, expected)
                self.assertEqual(report["signing"], None if failure == "signature" else signature)

    def test_verify_requires_an_explicit_flag_to_allow_untimestamped_signing(self):
        for flag in ([], ["--allow-untimestamped"]):
            with (
                self.subTest(flag=flag),
                patch.object(release.sys, "argv", ["release-qualify.py", "verify", str(self.folder), *flag]),
                patch.dict(os.environ, {}, clear=True),
                patch.object(release, "qualify", return_value={"gates": {}, "static": {"signature": {"status": "pass"}}})
                as qualify,
                patch.object(release.sys, "stdout", StringIO()),
            ):
                self.assertEqual(release.main(), 0)
                qualify.assert_called_once_with(self.folder.resolve(), None, allow_untimestamped=bool(flag))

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
