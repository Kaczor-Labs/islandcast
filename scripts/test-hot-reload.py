"""Hot reload stays an opt-in dev build that the standard app never picks up."""

import json
import pathlib
import re
import unittest

native = pathlib.Path(__file__).resolve().parent.parent / "native"
hot = native / "HotReload"


class HotReloadIsolation(unittest.TestCase):
    def test_standard_build_never_references_hot_reload(self):
        project = native / "Islandcast.xcodeproj"
        for path in [native / "App.xcconfig", native / "Build.xcconfig", native / "check-bundle.py",
                     native / "check-linkage.sh", native / "Islandcast/Islandcast.entitlements",
                     project / "project.pbxproj", *project.rglob("*.xcscheme")]:
            text = path.read_text()
            for word in ("HotReload", "InjectionLite", "interposable", "exported_symbols_list",
                         "disable-library-validation", "allow-dyld-environment-variables"):
                self.assertNotIn(word, text, path)
        self.assertRegex((native / "App.xcconfig").read_text(), r"(?m)^ENABLE_HARDENED_RUNTIME = YES$")

    def test_dev_build_is_separate_from_the_app(self):
        config = (hot / "HotReload.xcconfig").read_text()
        self.assertNotIn("#include", config)
        self.assertRegex(config, r"(?m)^ENABLE_HARDENED_RUNTIME = NO$")
        self.assertRegex(config, r"(?m)^PRODUCT_BUNDLE_IDENTIFIER = \S+\.hotreload$")
        self.assertIn('"$(SRCROOT)/HotReload/exports.txt"', config)
        self.assertTrue((hot / "run.sh").stat().st_mode & 0o111)
        script = (hot / "run.sh").read_text()
        self.assertIn("--only-use-versions-from-resolved-file", script)
        self.assertNotIn("exports.txt", script)
        self.assertEqual(re.findall(r"-configuration (\w+)", script), ["Debug"])
        self.assertIn('-xcconfig "$here/HotReload.xcconfig"', script)

    def test_injection_lite_is_pinned_to_commits(self):
        manifest = (hot / "Package.swift").read_text()
        pinned = re.search(r'InjectionLite", revision: "([0-9a-f]{40})"', manifest)
        self.assertIsNotNone(pinned)
        pins = json.loads((hot / "Package.resolved").read_text())["pins"]
        self.assertEqual([pin["state"]["revision"] for pin in pins if pin["identity"] == "injectionlite"],
                         [pinned[1]])
        self.assertTrue(pins)
        for pin in pins:
            self.assertRegex(pin["state"]["revision"], r"^[0-9a-f]{40}$")


if __name__ == "__main__":
    unittest.main()
