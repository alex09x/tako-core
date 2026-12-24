// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation
import XCTest
@testable import TakoRemote

final class ExtensionClientTests: XCTestCase {
    private let size = try! TerminalSize(rows: 24, columns: 80)

    /// Reads until `done`, collecting the output on the way.
    @discardableResult
    private func read(_ client: TRPClient, until done: (TRPNotification?, String) -> Bool) throws -> Data {
        var output = Data()
        while true {
            let frame = try client.receive()
            if frame.kind == .output { output.append(frame.payload) }
            let text = String(decoding: output, as: UTF8.self)
            if done(try TRPNotification(frame), text) { return output }
            guard client.attached else {
                XCTFail("ended early: \(text)")
                return output
            }
        }
    }

    private func start(_ client: TRPClient) throws -> UInt64 {
        var offset: UInt64 = 0
        try read(client) { note, _ in
            guard case let .ready(at) = note else { return false }
            offset = at
            return true
        }
        return offset
    }

    func testNotificationsDecode() throws {
        func note(_ json: String) throws -> TRPNotification? {
            try TRPNotification(TRPFrame(.json, stream: 1, payload: Data(json.utf8)))
        }
        XCTAssertEqual(try note(#"{"method":"session.ready","params":{"offset":"18446744073709551615"}}"#),
                       .ready(offset: .max))
        XCTAssertEqual(try note(#"{"method":"session.end","params":{"reason":"signaled","signal":9}}"#),
                       .end(reason: "signaled", code: nil, signal: 9))
        XCTAssertEqual(try note(#"{"method":"later","params":[1]}"#), .unknown(method: "later"))
        XCTAssertNil(try note(#"{"jsonrpc":"2.0","id":1,"result":{}}"#))
        XCTAssertNil(try TRPNotification(TRPFrame(.output, stream: 1, payload: Data("{}".utf8))))
        XCTAssertThrowsError(try note(#"{"method":"session.ready","params":{"offset":7}}"#))
    }

    /// Other servers need not know `runtime`.
    func testHelloWithAndWithoutRuntime() throws {
        for (member, expected) in [("", true), (#","runtime":true"#, true), (#","runtime":false"#, false)] {
            let hello = Data(#"{"version":1,"streams":4\#(member)}"#.utf8)
            XCTAssertEqual(try JSONDecoder().decode(RemoteHello.self, from: hello).runtime, expected)
        }
    }

    /// A server that enabled nothing would close or type into whatever has
    /// the name now, so nothing of this may leave the client.
    func testNothingIsSentToAServerThatDidNotEnableIt() throws {
        let toClient = Pipe(), fromClient = Pipe()
        let hello = #"{"jsonrpc":"2.0","id":1,"result":{"version":1,"streams":32,"runtime":true}}"#
        try toClient.fileHandleForWriting.write(
            contentsOf: TRPFrame(.json, stream: 0, payload: Data(hello.utf8)).encoded)
        let client = try TRPClient(read: toClient.fileHandleForReading,
                                   write: fromClient.fileHandleForWriting, features: TRPClient.features)
        XCTAssertFalse(fromClient.fileHandleForReading.availableData.isEmpty)
        let id = String(repeating: "1", count: 32)
        var attempts: [() throws -> Void] = [
            { _ = try client.close("one", sessionId: id) },
            { _ = try client.view("one", sessionId: id) },
            { _ = try client.listMetadata(.server) },
            { try client.applyMetadata(.server, []) },
        ]
        let parts: [(inout RemoteAttachOptions) -> Void] = [
            { $0.sessionId = id }, { $0.takeover = true }, { $0.accepted = true }, { $0.lease = 30 },
            { $0.modes = [] }, { $0.answerAs = RemoteTerminal() }, { $0.resume = .init(epoch: "1", outputOffset: 0) },
        ]
        for part in parts {
            var options = RemoteAttachOptions()
            part(&options)
            attempts.append { [options, size] in
                _ = try client.attach("one", size: size, options: options)
            }
        }
        for attempt in attempts {
            XCTAssertThrowsError(try attempt())
            XCTAssertEqual(client.refusal?.code, "not_enabled")
        }
        try fromClient.fileHandleForWriting.close()
        XCTAssertEqual(try fromClient.fileHandleForReading.readToEnd() ?? Data(), Data())
    }

    func testALateAnswerFromAnEndedStreamIsSkipped() throws {
        let toClient = Pipe(), fromClient = Pipe()
        func answer(_ stream: UInt32, _ id: Int, _ result: String) throws {
            let json = #"{"jsonrpc":"2.0","id":\#(id),"result":\#(result)}"#
            try toClient.fileHandleForWriting.write(
                contentsOf: TRPFrame(.json, stream: stream, payload: Data(json.utf8)).encoded)
        }
        let enabled = #"["attach.ready","session.id","terminal.replies"]"#
        try answer(0, 1, #"{"version":1,"streams":32,"runtime":true,"enabled":\#(enabled)}"#)
        let client = try TRPClient(read: toClient.fileHandleForReading,
                                   write: fromClient.fileHandleForWriting, features: TRPClient.features)
        try answer(1, 2, #"{"attached":"one"}"#)
        _ = try client.attach("one", size: size)
        XCTAssertNil(try client.receive(timeout: 0.05))
        try client.describe(RemoteTerminal())
        try toClient.fileHandleForWriting.write(
            contentsOf: TRPFrame(.end, stream: 1, payload: Data()).encoded)
        XCTAssertEqual(try client.receive(timeout: 5)?.kind, .end)
        try answer(1, 3, "{}")
        try answer(0, 4, "[]")
        XCTAssertEqual(try client.list(), [])
    }

    func testResumeViewAndTakeover() throws {
        let server = try LiveServer()
        defer { server.stop(sessions: ["one"]) }
        let first = try server.client(features: TRPClient.features)
        XCTAssertEqual(first.hello?.enabled, TRPClient.features)
        let created = try first.create("one", argv: ["/bin/sh", "-c",
            "stty -echo; echo up; while read l; do echo \"<$l>\"; done"])
        let id = try XCTUnwrap(created.sessionId)

        var options = RemoteAttachOptions()
        options.sessionId = id
        options.accepted = true
        options.answerAs = RemoteTerminal()
        options.answerAs?.background = "102030"
        let attachment = try first.attach("one", size: size, options: options)
        XCTAssertEqual(attachment.ready, true)
        var offset = try start(first)
        try first.ping()
        try first.send(Data("a\n".utf8))
        offset += UInt64(try read(first) { _, text in text.contains("<a>\r\n") }.count)

        let watcher = try server.client(features: TRPClient.features)
        XCTAssertEqual(try watcher.view("one", sessionId: id).rows, 24)
        _ = try start(watcher)
        XCTAssertEqual(try server.client().info("one").viewers, 1)
        XCTAssertNil(try watcher.receive(timeout: 0.1), "nothing is printed")

        // The same client on a new connection: the exact missing bytes.
        try first.send(Data("b\n".utf8))
        try read(watcher) { _, text in text.contains("<b>") }
        let again = try server.client(features: TRPClient.features)
        let epoch = try XCTUnwrap(attachment.epoch)
        options.resume = .init(epoch: epoch, outputOffset: offset)
        let resumed = try again.attach("one", size: size, options: options)
        XCTAssertEqual(resumed.restore, "delta")
        XCTAssertEqual(resumed.sameWriter, true)
        let missed = try read(again) { note, _ in note == .ready(offset: offset + 5) }
        XCTAssertEqual(String(decoding: missed, as: UTF8.self), "<b>\r\n")
        try read(first) { note, _ in note == .end(reason: "superseded", code: nil, signal: nil) }

        let other = try server.client(features: TRPClient.features)
        options.resume = nil
        XCTAssertThrowsError(try other.attach("one", size: size, options: options))
        XCTAssertEqual(other.refusal?.code, "session_busy")
        XCTAssertEqual(other.refusal?.retriable, true)
        options.takeover = true
        _ = try other.attach("one", size: size, options: options)
        _ = try start(other)
        try other.detach()
        while other.attached { _ = try other.receive() }
        XCTAssertEqual(try other.close("one", sessionId: id).closed, "one")
    }

    func testATerminalWithoutAModeInUseIsRefused() throws {
        let server = try LiveServer()
        defer { server.stop(sessions: ["one"]) }
        let client = try server.client(features: TRPClient.features)
        _ = try client.create("one", argv: ["/bin/sh", "-c", "printf '\\033[?2004h'; echo up; read x"])
        _ = try client.attach("one", size: size)
        try read(client) { _, text in text.contains("up") }
        try client.detach()
        while client.attached { _ = try client.receive() }
        var options = RemoteAttachOptions()
        options.modes = ["kitty-keyboard"]
        XCTAssertThrowsError(try client.attach("one", size: size, options: options))
        XCTAssertEqual(client.refusal?.code, "unsupported_modes")
        XCTAssertEqual(client.refusal?.missing, ["bracketed-paste"])
        options.modes = RemoteAttachOptions.allModes
        let wide = try TerminalSize(rows: 30, columns: 300)
        XCTAssertEqual(try client.attach("one", size: wide, options: options).columns, 300)
    }

    /// The size of a text can only be the same on both sides if the session
    /// joins characters like the terminal of whoever creates it. The programs
    /// print nothing: who comes later hears of it all the same.
    func testASessionJoinsCharactersLikeTheTerminalOfItsCreator() throws {
        let server = try LiveServer()
        defer { server.stop(sessions: ["one", "two", "three", "four"]) }
        let client = try server.client(features: TRPClient.features)
        let program = ["/bin/sleep", "60"]
        _ = try client.create("one", argv: program)
        _ = try client.create("two", argv: program, graphemeClusters: false)
        for (name, clusters) in [("three", true), ("four", false)] {
            _ = try client.run(name, argv: program, size: size, graphemeClusters: clusters)
            try client.detach()
            while client.attached { _ = try client.receive() }
        }
        for (name, mode) in [("one", "h"), ("two", "l"), ("three", "h"), ("four", "l")] {
            let viewer = try server.client(features: TRPClient.features)
            let id = try XCTUnwrap(try viewer.info(name).sessionId)
            _ = try viewer.view(name, sessionId: id)
            let restore = String(decoding: try read(viewer) { note, _ in
                if case .ready = note { return true } else { return false }
            }, as: UTF8.self)
            XCTAssertTrue(restore.contains("\u{1b}[?2027\(mode)"), "\(name): \(restore)")
        }
    }

    func testMetadata() throws {
        let server = try LiveServer()
        defer { server.stop() }
        let writer = try server.client(features: ["metadata.v1"])
        let reader = try server.client(features: ["metadata.v1"])
        let watch = try reader.watchMetadata(.server, prefix: "example.org/", since: "0")
        XCTAssertEqual(watch.revision, "0")
        let value = Data([0, 255, 10])
        let edit = RemoteMetadata.Edit.set(key: "example.org/a", value: value, type: "x/y", base: nil)
        XCTAssertEqual(try writer.applyMetadata(.server, [edit]), "1")
        guard case let .metadata(change) = try reader.receiveNotification() else {
            return XCTFail("expected a change")
        }
        XCTAssertEqual(change.watch, watch.watch)
        XCTAssertEqual(change.changes?.map(\.key), ["example.org/a"])
        let page = try reader.metadata(.server, keys: ["example.org/a"])
        XCTAssertEqual(page.entries.first?.value, value)
        XCTAssertEqual(page.revision, "1")
        XCTAssertThrowsError(try writer.applyMetadata(.server, [edit]))
        XCTAssertEqual(writer.refusal?.current?.first?.revision, "1")
        try writer.applyMetadata(.server, [.delete(key: "example.org/a", base: "1")])
        XCTAssertTrue(try writer.listMetadata(.server).entries.isEmpty)
        try reader.unwatchMetadata(watch.watch)
    }
}
