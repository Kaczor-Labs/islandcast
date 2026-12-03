#!/usr/bin/env python3
"""Exercise the build's UI literal checker with one source file per probe."""

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


class UIStyleLintTest(unittest.TestCase):
    def test_literal_probes_are_rejected(self):
        probes = (
            "let animation = Animation.spring(response: 0.4)",
            "let color = Color(.sRGB, red: 0.1, green: 0, blue: 0)",
            "let color = Color(.displayP3, red: 0.1, green: 0, blue: 0)",
            "let color = Color(nsColor: .black)",
            "let color = NSColor(calibratedWhite: 0.1, alpha: 1)",
            "let color = NSColor(displayP3Red: 0.1, green: 0, blue: 0, alpha: 1)",
            "let shape = RoundedRectangle(cornerRadius: 3)",
            "let animation = Animation.easeOut(duration: 1)",
        )
        with tempfile.TemporaryDirectory() as root:
            design = Path(root) / "Design"
            design.mkdir()
            for name in ("check-tokens.py", "tokens.json", "tokens.sha256", "RoleTokens.swift"):
                shutil.copyfile(Path(__file__).with_name(name), design / name)
            source = Path(root) / "Probe.swift"
            command = [sys.executable, str(design / "check-tokens.py")]
            for probe in probes:
                with self.subTest(probe=probe):
                    source.write_text(probe)
                    run = subprocess.run(command, capture_output=True, text=True)
                    self.assertEqual(run.returncode, 1, run.stderr)
                    self.assertIn("Probe.swift:1: use a design role token", run.stderr)
            source.write_text("let color = Color(nsColor: .labelColor)\nlet animation = Animation.spring(response: Token.response)")
            run = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)


if __name__ == "__main__":
    unittest.main()
