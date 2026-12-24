# tako-core — host programs for older Linux systems
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

import importlib.util
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("older-glibc.py")
spec = importlib.util.spec_from_file_location("older_glibc", SCRIPT)
older_glibc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(older_glibc)

# A library in two versions stands for the glibc. The newer one has three more functions.
LIBRARY = """
int first(void) { return 1; }
int named(void) { return 16; }
#ifdef NEWER
int second(void) { return 2; }
int third(void) { return 4; }
int fourth(void) { return 8; }
#elif defined(ANOTHER)
int second(void) { return 64; }
#endif
"""
OLDER = "GLIBC_2.1 { global: first; }; GLIBC_ABI_TEST { global: named; };"
NEWER = OLDER + """
GLIBC_2.91 { global: second; } GLIBC_2.1;
GLIBC_2.92 { global: third; } GLIBC_2.91;
GLIBC_2.93 { global: fourth; } GLIBC_2.92;
"""
OPTIONAL = {"second": "GLIBC_2.91", "third": "GLIBC_2.92", "fourth": "GLIBC_2.93"}
PROGRAM = """
#define WEAK __attribute__((weak))
extern int first(void) FIRST, named(void) FIRST;
extern int second(void) WEAK, third(void) THIRD, fourth(void) WEAK;
int main(void) {
    int (*volatile all[])(void) = { first, named, second, third, fourth };
    int sum = 0;
    for (int i = 0; i < 5; i++) sum += all[i] ? all[i]() : 0;
    return sum;
}
"""
ALL, WITHOUT_THE_NEWER = 31, 17
NAMES = ["first", "named", "second", "third", "fourth"]
STANDARD_LIBRARY = """
extern int pidfd_spawnp(void) __attribute__((weak)), pidfd_getpid(void) __attribute__((weak));
int main(void) {
    void *volatile both[] = { (void *) pidfd_spawnp, (void *) pidfd_getpid };
    return !!both[0] + !!both[1];
}
"""


@unittest.skipUnless(sys.platform == "linux" and shutil.which("cc"), "needs a linker for Linux")
class OlderGlibc(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.libraries()

    def cc(self, *arguments):
        subprocess.run(["cc", *arguments], check=True)

    def libraries(self, by=0):
        """The functions swap their names, `by` places on. The names decide the order of the versions in a program."""
        self.named = lambda text: re.sub("|".join(NAMES), lambda name: NAMES[(NAMES.index(name[0]) + by) % 5], text)
        self.library("older", OLDER)
        self.library("newer", NEWER, "-DNEWER")

    def library(self, name, versions, *options):
        (self.root / name).mkdir(exist_ok=True)
        (self.root / "library.c").write_text(self.named(LIBRARY))
        (self.root / "versions").write_text(self.named(versions))
        self.cc(*options, "-shared", "-fPIC", f"-Wl,--version-script={self.root / 'versions'}",
                "-o", self.root / name / "libtest.so", self.root / "library.c")

    def program(self, *options, first="", third="WEAK"):
        (self.root / "program.c").write_text(self.named(PROGRAM))
        self.cc(f"-DFIRST={first}", f"-DTHIRD={third}", *options, "-o", self.root / "program", self.root / "program.c",
                "-Wl,--no-as-needed", "-L", self.root / "newer", "-ltest")
        return self.root / "program"

    def start(self, program, library):
        return subprocess.run([program], env={**os.environ, "LD_LIBRARY_PATH": str(self.root / library)},
                              capture_output=True, text=True)

    def drop(self, program, optional=OPTIONAL):
        data = bytearray(program.read_bytes())
        done = older_glibc.drop(data, {self.named(name): version for name, version in optional.items()})
        program.write_bytes(data)
        return done

    def run_script(self, program):
        done = subprocess.run([sys.executable, SCRIPT, program], capture_output=True, text=True, check=True)
        return done.stdout.removeprefix(f"{program}: ").strip()

    def demands(self, program):
        """What the linker's own tool reads, which would also tell of damage."""
        done = subprocess.run(["readelf", "-W", "-V", program], capture_output=True, text=True, check=True)
        self.assertEqual(done.stderr, "")
        return {line.split("Name: ")[1].split()[0] for line in done.stdout.splitlines() if "Name: GLIBC_" in line}

    def symbols(self, program):
        done = subprocess.run(["readelf", "-W", "--dyn-syms", program], capture_output=True, text=True, check=True)
        return {line.split()[7] for line in done.stdout.splitlines() if " UND " in line and len(line.split()) > 7}

    def test_an_optional_function_demands_no_version(self):
        for by in range(5):
            with self.subTest(by=by):
                self.libraries(by)
                self.check_optional_functions()

    def check_optional_functions(self):
        program = self.program()
        before = self.demands(program)
        refused = self.start(program, "older")
        self.assertNotEqual(refused.returncode, WITHOUT_THE_NEWER)
        self.assertIn("version `GLIBC_2.9", refused.stderr)

        gone = ["GLIBC_2.91", "GLIBC_2.92", "GLIBC_2.93"]
        self.assertEqual(self.drop(program), (gone, ["GLIBC_2.34", "GLIBC_ABI_TEST"]))
        self.assertEqual(self.demands(program), before - set(gone))
        self.assertLessEqual(set(self.named("second third fourth").split()), self.symbols(program))
        for library, sum in [("older", WITHOUT_THE_NEWER), ("newer", ALL)]:
            done = self.start(program, library)
            self.assertEqual((done.returncode, done.stderr), (sum, ""), library)

        after = program.read_bytes()
        self.assertEqual(self.drop(program), ([], ["GLIBC_2.34", "GLIBC_ABI_TEST"]))
        self.assertEqual(program.read_bytes(), after)

    def test_what_the_program_cannot_do_without_stays(self):
        program = self.program(third="")
        before = self.demands(program)
        self.assertEqual(self.drop(program), (["GLIBC_2.91", "GLIBC_2.93"], ["GLIBC_2.92", "GLIBC_ABI_TEST"]))
        self.assertEqual(self.demands(program), before - {"GLIBC_2.91", "GLIBC_2.93"})
        self.assertEqual(self.start(program, "newer").returncode, ALL)

    def test_another_weak_reference_keeps_its_version(self):
        """An older library can have another function with the name. The program must not get that one."""
        self.library("older", OLDER.replace("first;", "first; second;"), "-DANOTHER")
        program = self.program()
        before = self.demands(program)
        optional = {**OPTIONAL, "second": "GLIBC_2.90"}
        self.assertEqual(self.drop(program, optional),
                         (["GLIBC_2.92", "GLIBC_2.93"], ["GLIBC_2.91", "GLIBC_ABI_TEST"]))
        self.assertEqual(self.demands(program), before - {"GLIBC_2.92", "GLIBC_2.93"})
        self.assertIn("version `GLIBC_2.91' not found", self.start(program, "older").stderr)
        self.assertEqual(self.start(program, "newer").returncode, ALL)

    def test_a_version_without_a_reference_stays(self):
        program = self.program("-Wl,-z,pack-relative-relocs")
        before = self.demands(program)
        if "GLIBC_ABI_DT_RELR" not in before:
            self.skipTest("the linker here does not write it")
        self.drop(program)
        self.assertEqual(self.demands(program), before - {"GLIBC_2.91", "GLIBC_2.92", "GLIBC_2.93"})

    def test_a_library_keeps_one_version(self):
        self.library("newer", "GLIBC_2.91 { global: *; };", "-DNEWER")
        program = self.program(first="WEAK")
        with self.assertRaisesRegex(ValueError, "a library would be left without any version"):
            self.drop(program, dict.fromkeys(NAMES, "GLIBC_2.91"))

    def test_the_functions_of_rusts_standard_library(self):
        source, program = self.root / "std.c", self.root / "std"
        source.write_text(STANDARD_LIBRARY)
        self.cc("-o", program, source)
        # As Mitts leaves it: read-only, and the same file as in its cache.
        cache, name = self.root / "cache", self.root / "name"
        os.link(program, cache)
        name.symlink_to(program)
        program.chmod(0o555)
        before = cache.read_bytes()
        there = [int(n) for n in platform.libc_ver()[1].split(".")] >= [2, 39]
        self.assertEqual("GLIBC_2.39" in self.demands(program), there)
        self.assertEqual(self.run_script(name),
                         f"needs GLIBC_2.34, no longer {'GLIBC_2.39' if there else 'anything else'}")
        self.assertNotIn("GLIBC_2.39", self.demands(program))
        self.assertEqual(subprocess.run([program]).returncode, 2 if there else 0)
        self.assertEqual(cache.read_bytes(), before)
        self.assertTrue(name.is_symlink())
        self.assertEqual(oct(program.stat().st_mode & 0o777), "0o555")
        files = {path.name for path in self.root.iterdir()}
        self.assertEqual(files, {"cache", "library.c", "name", "newer", "older", "std", "std.c", "versions"})

    def test_a_program_without_section_headers_is_refused(self):
        data = bytearray(self.program().read_bytes())
        data[0x28:0x30], data[0x3C:0x3E] = bytes(8), bytes(2)
        with self.assertRaisesRegex(ValueError, "no section headers"):
            older_glibc.drop(data)

    def test_another_file_is_refused(self):
        file = self.root / "file"
        file.write_bytes(b"#!/bin/sh\n")
        done = subprocess.run([sys.executable, SCRIPT, file], capture_output=True, text=True)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("expected a 64-bit little-endian ELF file", done.stderr)


if __name__ == "__main__":
    unittest.main()
