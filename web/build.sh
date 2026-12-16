#!/bin/sh
# tako-core — Tako Web
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

set -eu
cd "$(dirname "$0")/.."
# The browser consumes Cargo's cdylib directly, without a JS bindgen step.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/tako"
cargo build --locked --lib --release --target wasm32-unknown-unknown
dir=target/tako-web
mkdir -p "$dir"
cp target/wasm32-unknown-unknown/release/tako_core.wasm "$dir/tako-web.wasm"
if LC_ALL=C grep -aFq -e "$HOME/" -e "$PWD/" "$dir/tako-web.wasm"; then
    echo "Local path in browser binary" >&2
    exit 1
fi
cp web/tako-web.js web/example.html web/README.md LICENSE NOTICE.md "$dir/"
version=$(awk -F'"' '/^version = / {print $2;exit}' Cargo.toml)
tar -czf "target/tako-web-v$version.tar.gz" -C "$dir" tako-web.js tako-web.wasm example.html README.md LICENSE NOTICE.md
