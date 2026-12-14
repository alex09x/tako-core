# tako-core — release documentation checks
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

"""Compare the install docs to the candidate, and optionally to a published release."""
import argparse
import json
from pathlib import Path
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
REPO = "https://github.com/alex09x/tako-core"
VERSION = r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?"


def check(root, release=None, tag=None, before_packaging=False):
    def read(path):
        return (root / path).read_text(encoding="utf-8")

    version = tomllib.loads(read("Cargo.toml"))["package"]["version"]
    expected = "v" + version
    errors = []
    if tag is not None and tag != expected:
        errors.append(f"Release tag {tag} does not match {expected}")
    if tomllib.loads(read("remote/Cargo.toml"))["workspace"]["package"]["version"] != version:
        errors.append(f"remote/Cargo.toml must use {version}")
    swift = read("Package.swift")
    framework = "TakoCore.xcframework.zip"
    if not before_packaging and f'{REPO}/releases/download/{expected}/{framework}"' not in swift:
        errors.append(f"Package.swift must download the {expected} framework")
    docs = {name: read(name) for name in ("README.md", "remote/README.md", "tako-session/README.md")}
    for name, text in docs.items():
        for line_no, line in enumerate(text.splitlines(), 1):
            # Protocol 3 and TRP 1, platform requirements and plugin versions
            # have their own numbering. Only enforce project release pins.
            for pattern in (
                rf"tako-core/releases/(?:tag|download)/([^\s/)]+)",
                rf'tako-core(?:\.git)?".*?(?:exact:|tag\s*=)\s*"([^"]+)"',
                rf"tako-remote-({VERSION})-(?:macos|linux)",
                rf"\[({VERSION}) release\]\(",
                rf"^version=['\"]?({VERSION})",
            ):
                for value in re.findall(pattern, line):
                    if value not in (expected, version):
                        errors.append(f"{name}:{line_no}: found {value}, expected {expected}")
    main = docs["README.md"]
    required = {
        "SwiftPM example": f'.package(url: "{REPO}", exact: "{version}")',
        "Cargo example": f'git = "{REPO}", tag = "{expected}"',
        "host download": f"{REPO}/releases/tag/{expected}",
        "runtime archive": f"tako-remote-{version}-macos-arm64.zip",
        "runtime release": f"release={REPO}/releases/download/{expected}\n",
    }
    for label, fragment in required.items():
        if fragment not in main:
            errors.append(f"README.md: missing current {label} ({fragment})")
    if f"[{version} release]({REPO}/releases/tag/{expected})" not in docs["remote/README.md"]:
        errors.append(f"remote/README.md: missing {expected} release link")
    if release is not None:
        if release.get("tag_name") != expected or release.get("draft") or release.get("prerelease"):
            errors.append(f"Published stable release must be {expected}")
        assets = {item["name"]: item for item in release["assets"]}
        for asset in (framework, "SHA256SUMS", required["runtime archive"],
                      f"tako-remote-{version}-linux-arm64.tar.gz",
                      f"tako-remote-{version}-linux-x86_64.tar.gz"):
            if asset not in assets:
                errors.append(f"Missing release asset: {asset}")
        digest = assets.get(framework, {}).get("digest", "")
        if not digest or not digest.startswith("sha256:") or f'checksum: "{digest[7:]}"' not in swift:
            errors.append("Published framework digest differs from Package.swift")
    return version, errors


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag")
    parser.add_argument("--before-packaging", action="store_true")
    parser.add_argument("--release-json", type=Path)
    args = parser.parse_args()
    release = json.loads(args.release_json.read_text()) if args.release_json else None
    current, issues = check(ROOT, release, args.tag, args.before_packaging)
    if issues:
        sys.exit("\n".join(issues))
    print(f"README installation examples match tako-core v{current}")
