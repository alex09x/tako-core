# tako-core — release documentation checks
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

from pathlib import Path
import shutil
import tempfile
import unittest
from check_readme_versions import ROOT, check


class ReleaseExamples(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        for file in ("Cargo.toml", "Package.swift", "remote/Cargo.toml", "README.md",
                     "remote/README.md", "tako-session/README.md"):
            (self.root / file).parent.mkdir(exist_ok=True)
            shutil.copy(ROOT / file, self.root / file)
        self.version, errors = check(self.root)
        self.assertEqual(errors, [])

    def test_each_stale_example_is_caught(self):
        for name, marker in [
            ("README.md", "exact: "),
            ("README.md", "tag = "),
            ("README.md", "release=https://"),
            ("README.md", "archive=tako-remote-"),
            ("remote/README.md", "release]("),
        ]:
            with self.subTest(example=marker):
                file = self.root / name
                text = file.read_text()
                line = next(s for s in text.splitlines() if marker in s)
                file.write_text(text.replace(line, line.replace(self.version, "9.9.9")))
                self.assertTrue(check(self.root)[1])
                file.write_text(text)

    def test_old_session_tag_and_unrelated_numbers(self):
        file = self.root / "tako-session/README.md"
        with file.open("a") as dest:
            dest.write("\nTRP 1, local protocol 3, macOS 14.0.0\n")
        self.assertEqual(check(self.root)[1], [])
        with file.open("a") as dest:
            dest.write("https://github.com/alex09x/tako-core/releases/download/session-v0.1.0/tako-session-macos-arm64\n")
        self.assertTrue(check(self.root)[1])

    def test_tag_before_packaging_and_missing_assets(self):
        self.assertTrue(check(self.root, tag="v9.9.9", before_packaging=True)[1])
        self.assertTrue(check(self.root, {"tag_name": "v" + self.version, "assets": []})[1])
        file = self.root / "Package.swift"
        file.write_text(file.read_text().replace("v" + self.version, "v9.9.9"))
        self.assertTrue(check(self.root)[1])
        self.assertEqual(check(self.root, before_packaging=True)[1], [])
