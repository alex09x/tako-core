#!/usr/bin/env bash
# tako-core — the host programs for Linux
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

# Builds `tako` and `tako-session` for the architecture of this machine, or looks
# whether programs need nothing of the system:
#
#     scripts/linux-tools.sh DIR
#     scripts/linux-tools.sh --check PROGRAM...
#
# They have the C library in them and do not depend on the one of a distribution.
# linux-matrix.py tries them on many.
set -euo pipefail

check() {
  local program headers dynamic
  for program in "$@"; do
    # On their own, so that a file that readelf cannot read ends this.
    headers=$(readelf --wide --program-headers "$program")
    dynamic=$(readelf --wide --dynamic "$program")
    if grep -q INTERP <<< "$headers" || grep -q '(NEEDED)' <<< "$dynamic"; then
      echo "$program needs a library of the system" >&2
      exit 1
    fi
    echo "$program needs no library"
  done
}

out=${1:?"usage: scripts/linux-tools.sh DIR | --check PROGRAM..."}
if [ "$out" = --check ]; then
  shift
  check "${@:?"which programs?"}"
  exit
fi
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/.."
target=$(uname -m)-unknown-linux-musl
rustup target add "$target"
# No path of this machine goes into the programs.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/tako"
mitts build --locked --release --target "$target" -p tako-session
(cd remote && mitts build --locked --release --target "$target" -p tako-server)
install -m 755 "target/$target/release/tako-session" "$out/tako-session"
install -m 755 "remote/target/$target/release/tako-server" "$out/tako"
check "$out/tako" "$out/tako-session"
