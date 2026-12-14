// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation
import XCTest
@testable import TakoRemote

final class ClientTests: XCTestCase {
    func testProtocolVectorsByteByByte() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent()
        let data = try Data(contentsOf: root.appendingPathComponent("tests/trp-v1-vectors.json"))
        struct Case: Decodable {let kind: UInt8; let stream: UInt32; let bytes: [UInt8]?; let header: String; let payload: String?}
        var decoder = TRPDecoder()
        for item in try JSONDecoder().decode([Case].self, from: data) {
            let kind = try XCTUnwrap(TRPFrame.Kind(rawValue:item.kind))
            let frame = try TRPFrame(kind, stream:item.stream, payload:Data(item.bytes ?? Array((item.payload ?? "").utf8)))
            XCTAssertEqual(frame.encoded.prefix(12).map{String(format:"%02x",$0)}.joined(),item.header)
            var frames: [TRPFrame] = []
            for byte in frame.encoded {frames += try decoder.feed(Data([byte]))}
            XCTAssertEqual(frames,[frame])
        }
        try decoder.finish()
        XCTAssertThrowsError(try decoder.feed(Data(repeating:255,count:12)))
        XCTAssertThrowsError(try TerminalSize(rows:0,columns:80))
        XCTAssertThrowsError(try TRPFrame(.input, stream:1,payload:Data(count:65537)))
    }

    func testServer() throws {
        guard let binary = ProcessInfo.processInfo.environment["TAKO_TEST_SERVER"] else {
            throw XCTSkip("Set TAKO_TEST_SERVER and TAKO_TEST_SESSION for a live PTY")
        }
        let runtime = try XCTUnwrap(ProcessInfo.processInfo.environment["TAKO_TEST_SESSION"])
        let dir = URL(fileURLWithPath:"/tmp/trpsw-" + UUID().uuidString.prefix(12))
        let fm = FileManager.default
        try fm.createDirectory(at:dir,withIntermediateDirectories:false,attributes:[.posixPermissions:0o700])
        defer { try? fm.removeItem(at:dir) }
        let exe = dir.appendingPathComponent("tako-server")
        try fm.copyItem(at:URL(fileURLWithPath:binary),to:exe)
        try fm.copyItem(at:URL(fileURLWithPath:runtime),to:dir.appendingPathComponent("tako-session"))
        func process(_ args: [String]) -> Process {
            let p = Process()
            p.executableURL = exe
            p.arguments = args
            p.environment = ProcessInfo.processInfo.environment.merging(["TAKO_SERVER_DIR":dir.path]) { _, v in v }
            return p
        }
        let proc = process(["server","connect"])
        let stdin = Pipe(), stdout = Pipe()
        proc.standardInput = stdin
        proc.standardOutput = stdout
        try proc.run()
        defer {
            try? stdin.fileHandleForWriting.close()
            let stop = process(["server","stop"])
            try? stop.run()
            stop.waitUntilExit()
            if proc.isRunning {proc.terminate()}
        }
        let client = try TRPClient(read:stdout.fileHandleForReading,write:stdin.fileHandleForWriting)
        struct Document: Codable, Equatable { let version: Int; let windows: [String] }
        let initial = try client.layout(as: Document.self)
        XCTAssertNil(initial.layout)
        let document = Document(version: 1, windows: [])
        XCTAssertEqual(try client.setLayout(document, base: initial.revision), 1)
        XCTAssertEqual(try client.layout(as: Document.self).layout, document)
        XCTAssertThrowsError(try client.setLayout(document, base: 0))
        XCTAssertTrue(try client.list().isEmpty)
        let s = try client.create("swift",argv:["/bin/cat"])
        XCTAssertEqual(try client.info("swift").pid,s.pid)
        let size = try TerminalSize(rows:24,columns:80)
        _ = try client.attach("swift",size:size,identity:s)
        try client.resize(size)
        try client.send(Data("from-swift\n".utf8))
        var output = Data()
        while !String(decoding:output,as:UTF8.self).contains("from-swift") {
            output.append(try client.receive().payload)
        }
        try client.detach()
        while client.attached {_ = try client.receive()}
        _ = try client.attach("swift",size:size,identity:s)
        try client.send(Data("again\n".utf8))
        var second = Data()
        while !String(decoding:second,as:UTF8.self).contains("again") {
            let frame = try client.receive()
            XCTAssertEqual(frame.stream, 2)
            if frame.kind == .output { second.append(frame.payload) }
        }
        try client.detach()
        while client.attached { _ = try client.receive() }
        XCTAssertTrue(try client.snapshot("swift").text.contains("from-swift"))
        XCTAssertEqual(try client.close("swift").closed,"swift")
        _ = try client.run("exit",argv:["/bin/sh","-c","exit 37"],size:size)
        var last: TRPFrame?
        while client.attached { last = try client.receive() }
        XCTAssertEqual(last?.payload,Data([37]))
        XCTAssertEqual(last?.stream,3)
        let target = try client.create("confirmed", argv: ["/bin/cat"])
        XCTAssertThrowsError(try client.closeAll(confirmed: [s]))
        XCTAssertEqual(try client.closeAll(confirmed: [target]), 1)
        XCTAssertTrue(try client.list().isEmpty)
    }
}
