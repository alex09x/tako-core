// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation
import XCTest
@testable import TakoRemote

/// A private broker in a new directory, reached the way SSH reaches one.
final class LiveServer {
    private let dir: URL
    private let exe: URL
    private var bridges: [(Process, Pipe)] = []

    init() throws {
        let environment = ProcessInfo.processInfo.environment
        guard let binary = environment["TAKO_TEST_SERVER"] else {
            throw XCTSkip("Set TAKO_TEST_SERVER and TAKO_TEST_SESSION for a live PTY")
        }
        let runtime = try XCTUnwrap(environment["TAKO_TEST_SESSION"])
        dir = URL(fileURLWithPath: "/tmp/trpsw-" + UUID().uuidString.prefix(12))
        exe = dir.appendingPathComponent("tako-server")
        let fm = FileManager.default
        try fm.createDirectory(at: dir, withIntermediateDirectories: false,
                               attributes: [.posixPermissions: 0o700])
        try fm.copyItem(at: URL(fileURLWithPath: binary), to: exe)
        try fm.copyItem(at: URL(fileURLWithPath: runtime), to: dir.appendingPathComponent("tako-session"))
    }

    private func process(_ args: [String]) -> Process {
        let p = Process()
        p.executableURL = exe
        p.arguments = args
        p.environment = ProcessInfo.processInfo.environment
            .merging(["TAKO_SERVER_DIR": dir.path]) { _, v in v }
        return p
    }

    private func bridge() throws -> (Process, Pipe, Pipe) {
        let bridge = process(["server", "connect"])
        let stdin = Pipe(), stdout = Pipe()
        bridge.standardInput = stdin
        bridge.standardOutput = stdout
        try bridge.run()
        bridges.append((bridge, stdin))
        return (bridge, stdin, stdout)
    }

    func client(features: [String] = []) throws -> TRPClient {
        let (_, stdin, stdout) = try bridge()
        return try TRPClient(read: stdout.fileHandleForReading, write: stdin.fileHandleForWriting,
                             features: features)
    }

    /// The process that carries the connection comes along, to break it.
    func connection() throws -> (TRPConnection, Process) {
        let (process, stdin, stdout) = try bridge()
        let connection = TRPConnection(
            send: { try? stdin.fileHandleForWriting.write(contentsOf: $0) },
            close: { try? stdin.fileHandleForWriting.close() })
        stdout.fileHandleForReading.readabilityHandler = { handle in
            let bytes = handle.availableData
            guard bytes.isEmpty else { return connection.received(bytes) }
            handle.readabilityHandler = nil
            connection.ended()
        }
        return (connection, process)
    }

    func stop(sessions: [String] = []) {
        for name in sessions { run(["session", "close", name]) }
        for (_, stdin) in bridges { try? stdin.fileHandleForWriting.close() }
        run(["server", "stop"])
        for (bridge, _) in bridges where bridge.isRunning { bridge.terminate() }
        try? FileManager.default.removeItem(at: dir)
    }

    private func run(_ args: [String]) {
        let p = process(args)
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        try? p.run()
        p.waitUntilExit()
    }
}
