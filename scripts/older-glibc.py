#!/usr/bin/env python3
# tako-core — host programs for older Linux systems
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT
"""Lets a program start where the glibc is older than the one it was linked with.

    scripts/older-glibc.py PROGRAM...

Rust's standard library uses pidfd_spawnp and pidfd_getpid only if they are
there, through weak references. Linked against a glibc that has them, the program
still demands the version that brought them, and an older system refuses to start
it: "version `GLIBC_2.39' not found". This drops the demand if nothing else is
behind it, and tells which version the program still needs.
"""
import os
from pathlib import Path
import re
import struct
import sys
import tempfile

SHT_DYNSYM, SHT_VERNEED, SHT_VERSYM = 11, 0x6FFFFFFE, 0x6FFFFFFF
STB_WEAK, VER_NDX_GLOBAL = 2, 1
# What a program can do without, and the version that brought it. No glibc has
# another version of these functions, so a reference that names none finds the
# right one or nothing. Check this before you add a function.
OPTIONAL = {"pidfd_spawnp": "GLIBC_2.39", "pidfd_getpid": "GLIBC_2.39"}


def number(version):
    return [int(n) for n in version.removeprefix("GLIBC_").split(".")]


def drop(data, optional=OPTIONAL):
    """Changes `data`. Returns the versions that are gone and what an older glibc has to have."""
    if data[:6] != b"\x7fELF\x02\x01":
        raise ValueError("expected a 64-bit little-endian ELF file")
    headers, = struct.unpack_from("<Q", data, 0x28)
    size, count = struct.unpack_from("<HH", data, 0x3A)
    if not count:
        raise ValueError("the file has no section headers to find the versions with")
    sections = [struct.unpack_from("<IIQQQQIIQQ", data, headers + i * size) for i in range(count)]
    found = {section[1]: section for section in sections}
    if not {SHT_DYNSYM, SHT_VERNEED, SHT_VERSYM} <= found.keys():
        return [], []
    symbols, versions, needs = found[SHT_DYNSYM], found[SHT_VERSYM], found[SHT_VERNEED]

    def text(section, at):
        start = sections[section[6]][4] + at
        return data[start:data.index(b"\0", start)].decode()

    # The references behind each version: where its number is, and the name of a weak one.
    behind = {}
    for i in range(symbols[5] // 24):
        name, info = struct.unpack_from("<IB", data, symbols[4] + i * 24)
        at = versions[4] + i * 2
        weak = text(symbols, name) if info >> 4 == STB_WEAK else None
        behind.setdefault(struct.unpack_from("<H", data, at)[0] & 0x7FFF, []).append((at, weak))
    # Every entry of the list with the place that leads to it.
    entries, at = [], needs[4]
    while True:
        _, many, _, first, further = struct.unpack_from("<HHIII", data, at)
        link, entry = at + 8, at + first
        for _ in range(many):
            _, _, index, name, following = struct.unpack_from("<IHHII", data, entry)
            entries.append((text(needs, name), behind.get(index & 0x7FFF, []), at, link, entry))
            link, entry = entry + 12, entry + following
        if not further:
            break
        at += further
    gone = [e for e in entries if e[1] and all(optional.get(weak) == e[0] for _, weak in e[1])]
    for need in {entry[2] for entry in gone}:
        if all(entry in gone for entry in entries if entry[2] == need):
            raise ValueError("a library would be left without any version")
    # From the end, as the entry before can go as well.
    for _, uses, need, link, entry in reversed(gone):
        for at, _ in uses:
            struct.pack_into("<H", data, at, VER_NDX_GLOBAL)
        # What leads here leads to the one behind it now, if there still is one.
        way, = struct.unpack_from("<I", data, link)
        following, = struct.unpack_from("<I", data, entry + 12)
        struct.pack_into("<I", data, link, way + following if following else 0)
        many, = struct.unpack_from("<H", data, need + 2)
        struct.pack_into("<H", data, need + 2, many - 1)
    # The newest version, and names without a number such as GLIBC_ABI_DT_RELR.
    left = {entry[0] for entry in entries if entry not in gone and entry[0].startswith("GLIBC_")}
    numbered = {name for name in left if re.fullmatch(r"GLIBC_[0-9.]+", name)}
    return (sorted({entry[0] for entry in gone}, key=number),
            sorted(numbered, key=number)[-1:] + sorted(left - numbered))


def replace(path, data):
    """Puts a new file in the place of the old one, which a build tool can share with its cache."""
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as file:
        try:
            file.write(data)
            file.flush()
            os.chmod(file.name, path.stat().st_mode)
            os.replace(file.name, path)
        except BaseException:
            os.unlink(file.name)
            raise


def main(paths):
    for path in paths:
        with open(path, "rb") as file:
            data = bytearray(file.read())
        gone, left = drop(data)
        if gone:
            replace(Path(path).resolve(), data)
        print(f"{path}: needs {' and '.join(left) or 'no glibc'}, no longer {', '.join(gone) or 'anything else'}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv[1:])
