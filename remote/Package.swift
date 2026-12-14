// swift-tools-version: 5.9
// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import PackageDescription

let package = Package(
    name: "TakoRemote",
    platforms: [.macOS(.v14)],
    products: [.library(name: "TakoRemote", targets: ["TakoRemote"])],
    targets: [
        .target(name: "TakoRemote"),
        .testTarget(name: "TakoRemoteTests", dependencies: ["TakoRemote"], path: "ClientTests")
    ]
)
