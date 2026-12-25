#!/usr/bin/env python3
# tako-core — the host programs on many Linux systems
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

"""Tries `tako` and `tako-session` on many Linux systems, each in a container.

    python3 scripts/linux-matrix.py [NAME=]DIR... [--only WORD]... [--jobs N]

Every DIR has the two programs as linux-tools.sh builds them on this machine. The
table has a column for each. A container has no network, and runs
linux-matrix.sh: sessions, typed input, a restart of the server, exit status.

This covers the files of the systems: their C library, shell and tools. The kernel
is the one of this machine. "newer calls refused" answers system calls that came
after Linux 3.10 as an older kernel does, except `statx`, without which Docker
itself cannot start a container.

The images stay for the next time, about 4 GB.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile
from threading import Lock
import time

CHECK = Path(__file__).with_suffix(".sh")
OLD = " (newer calls refused)"
# The official images are in several places, and each lets one address fetch only
# so much. A machine of GitHub shares its address with others.
LIBRARIES = ["public.ecr.aws/docker/library/", "mirror.gcr.io/library/", "docker.io/library/"]
LIBRARY = LIBRARIES[0]
SYSTEMS = [
    *(LIBRARY + name for name in (
        "centos:7", "centos:7" + OLD, "oraclelinux:7-slim", "rockylinux:8", "almalinux:9", "fedora:41", "fedora:43",
        "debian:9-slim", "debian:10-slim", "debian:11-slim", "debian:12-slim", "debian:13-slim",
        "ubuntu:16.04", "ubuntu:18.04", "ubuntu:20.04", "ubuntu:22.04", "ubuntu:24.04",
        "archlinux:latest", "alpine:3.10", "alpine:3.20", "alpine:3.20" + OLD, "busybox:musl",
    )),
    "quay.io/centos/centos:stream9", "quay.io/centos/centos:stream10",
    "registry.access.redhat.com/ubi8", "registry.access.redhat.com/ubi9", "registry.access.redhat.com/ubi10",
    "public.ecr.aws/amazonlinux/amazonlinux:2", "public.ecr.aws/amazonlinux/amazonlinux:2023",
    "registry.opensuse.org/opensuse/leap:15.6", "registry.opensuse.org/opensuse/tumbleweed",
    "ghcr.io/nixos/nix:latest",
]
ONLY_X86 = {LIBRARY + "archlinux:latest"}
# What Linux has got since 3.10, as far as a program could ask for it.
NEW_CALLS = [
    "getrandom", "memfd_create", "renameat2", "execveat", "copy_file_range", "preadv2", "pwritev2",
    "pidfd_open", "pidfd_send_signal", "pidfd_getfd", "clone3", "close_range", "openat2", "faccessat2",
    "epoll_pwait2", "io_uring_setup", "futex_waitv", "fchmodat2",
]
TELL = (
    'test ! -r /etc/os-release || . /etc/os-release; l=$( (ldd --version 2>&1 || true) | head -1 | grep -oE "[0-9]+[.][0-9]+" | tail -1);'
    ' ls /lib/ld-musl-* >/dev/null 2>&1 && l=musl; echo "${PRETTY_NAME:-$1} | ${l:--}"'
)


# The status of `run` for a command that took too long, as that of timeout(1).
NO_END = 124


def run(*command, limit=60):
    try:
        done = subprocess.run(command, capture_output=True, text=True, timeout=limit)
    except subprocess.TimeoutExpired:
        return NO_END, f"no end after {limit} seconds"
    # The result is on standard output. A shell can have warnings, too.
    return done.returncode, (done.stdout.strip() or done.stderr.strip())


FETCHING = Lock()


def fetch(image):
    """The name of the image on this machine, or None and what is wrong. One at a time and again after a
    pause, as the registries want it."""
    with FETCHING:
        # Not earlier: the image before can have found out that a registry hangs.
        names = [image]
        if image.startswith(LIBRARY):
            names = [place + image.removeprefix(LIBRARY) for place in LIBRARIES]
        # An image that is here stays as it is: it can belong to somebody.
        for name in names:
            if run("docker", "image", "inspect", name)[0] == 0:
                return name, None
        wrong = ""
        for pause in (0, 3, 6, 12, 24):
            if not names:
                break
            time.sleep(pause)
            for name in list(names):
                code, said = run("docker", "pull", "--quiet", name, limit=240)
                if code == 0:
                    return name, None
                if code == NO_END:
                    # It hangs, and the next image asks there last.
                    names.remove(name)
                    LIBRARIES.sort(key=name.startswith)
                wrong = said.splitlines()[-1][-80:] if said else f"exit status {code}"
        return None, wrong


def container(image, options, *command, limit=60):
    name = f"tako-matrix-{os.getpid()}-{time.monotonic_ns()}"
    try:
        return run("docker", "run", "--rm", "--name", name, "--network", "none", "--memory", "512m",
                   "--pids-limit", "300", "--cap-drop", "ALL", "--security-opt", "no-new-privileges", *options,
                   "--entrypoint", "sh", image, *command, limit=limit)
    finally:
        run("docker", "rm", "--force", name)


def system(entry, tools, profile):
    """The line of one system: its name, its library, and a result for each of the tools."""
    image, wrong = fetch(entry.removesuffix(OLD))
    if image is None:
        return entry, "-", [f"no image: {wrong}"] * len(tools)
    told = container(image, [], "-c", TELL, "sh", image)[1].splitlines()[-1:]
    name, _, library = (told[0] if told else entry).partition(" | ")
    old = ["--security-opt", f"seccomp={profile}"] if entry.endswith(OLD) else []
    results = []
    for directory in tools:
        mounts = ["--volume", f"{directory}:/tools:ro", "--volume", f"{CHECK}:/check.sh:ro"]
        code, said = container(image, [*old, *mounts], "/check.sh")
        last = said.splitlines()[-1] if said else f"exit status {code}"
        # Docker's own error is not in the last line.
        wrong = next((line for line in said.splitlines() if "Error response" in line), last)
        results.append("works" if code == 0 and last == "OK" else wrong.removeprefix("FAIL ")[:160])
    return name + (OLD if old else ""), library, results


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("tools", nargs="+", metavar="[NAME=]DIR")
    parser.add_argument("--only", action="append", help="systems with this word in their name")
    parser.add_argument("--jobs", type=int, default=8)
    args = parser.parse_args()
    named = [text.rpartition("=") for text in args.tools]
    names = [name or Path(directory).name for name, _, directory in named]
    tools = [Path(directory).resolve() for _, _, directory in named]
    for directory in tools:
        for program in ("tako", "tako-session"):
            if not (directory / program).is_file():
                sys.exit(f"{directory} has no {program}")
    wanted = [s for s in SYSTEMS if not args.only or any(word in s for word in args.only)]
    chosen = [s for s in wanted if s not in ONLY_X86 or platform.machine() == "x86_64"]
    if not chosen:
        sys.exit("no system has such a name")
    with tempfile.NamedTemporaryFile("w", suffix=".json") as profile, ThreadPoolExecutor(args.jobs) as pool:
        refused = {"names": NEW_CALLS, "action": "SCMP_ACT_ERRNO", "errnoRet": 38}
        json.dump({"defaultAction": "SCMP_ACT_ALLOW", "syscalls": [refused]}, profile)
        profile.flush()
        lines = list(pool.map(lambda entry: system(entry, tools, profile.name), chosen))
    print(f"| System ({platform.machine()}) | Library | " + " | ".join(names) + " |")
    print("| --- | --- |" + " --- |" * len(names))
    for name, library, results in lines:
        print(f"| {name} | {library} | " + " | ".join(results) + " |")
    bad = [sum(result != "works" for result in column) for column in zip(*(line[2] for line in lines))]
    for name, count in zip(names, bad):
        print(f"{name}: {len(lines) - count} of {len(lines)} systems")
    sys.exit(1 if any(bad) else 0)


if __name__ == "__main__":
    main()
