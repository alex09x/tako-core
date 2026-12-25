// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import XCTest
@testable import TakoRemote

/// A connection whose server is the test, which answers by hand.
final class ConnectionWireTests: XCTestCase {
    private let size = try! TerminalSize(rows: 24, columns: 80)

    func testNothingIsSentToAServerThatDidNotEnableIt() async throws {
        let wire = Wire()
        try await wire.greet("[]")
        let id = String(repeating: "1", count: 32)
        var options = RemoteAttachOptions()
        options.takeover = true
        let attempts: [() async throws -> Void] = [
            { try await wire.connection.close("one", sessionId: id) },
            { _ = try await wire.connection.view("one", sessionId: id) },
            { _ = try await wire.connection.attach("one", size: self.size, options: options) },
            { try await wire.connection.ping() },
        ]
        for attempt in attempts {
            do {
                try await attempt()
                XCTFail("sent")
            } catch { XCTAssertEqual((error as? TRPRefusal)?.code, "not_enabled") }
        }
        XCTAssertEqual(wire.sent.count, 1)
    }

    /// Without a start time, or a server that looks at it, another session that
    /// has the name now would do as well.
    func testAnIdentityThatChecksNothingIsRefused() async throws {
        let wire = Wire()
        try await wire.greet("[]")
        for record in [#"{"name":"one","clients":0,"pid":7}"#,
                       #"{"name":"two","clients":0,"pid":7,"created":1}"#,
                       #"{"name":"one","clients":0,"pid":7,"created":1}"#] {
            let session = try JSONDecoder().decode(RemoteSession.self, from: Data(record.utf8))
            do {
                _ = try await wire.connection.attach("one", size: size, identity: session)
                XCTFail("attached")
            } catch {
                let isOld = (error as? TRPRefusal)?.code == "not_enabled"
                XCTAssertTrue(isOld || error as? TRPError == .invalidPayload, "\(error)")
            }
        }
        XCTAssertEqual(wire.sent.count, 1)
    }

    func testOutputRightBehindTheAnswerIsThere() async throws {
        let wire = Wire()
        let stream = try await wire.attach(then: ready("prompt"))
        var events = stream.events.makeAsyncIterator()
        let first = await events.next(), second = await events.next()
        XCTAssertEqual([first, second], [.notification(.ready(offset: 0)), .output(Data("prompt".utf8))])
        XCTAssertTrue(stream.send(Data("x".utf8)))
    }

    /// Another answer than the one a program asks for is only its own problem.
    func testAnAnswerThatDoesNotFitFailsOneRequest() async throws {
        let wire = Wire()
        try await wire.greet(#"["attach.ready"]"#)
        async let list = wire.connection.list()
        _ = try await wire.waitForFrame(1)
        try wire.answer(0, #"{"jsonrpc":"2.0","id":2,"result":{"text":"no list"}}"#)
        do {
            _ = try await list
            XCTFail("a list")
        } catch { XCTAssertTrue(error is DecodingError) }
        let size = size
        async let stream = wire.connection.attach("one", size: size)
        _ = try await wire.waitForFrame(2)
        try wire.answer(1, #"{"jsonrpc":"2.0","id":3,"result":{}}"#)
        do {
            _ = try await stream
            XCTFail("attached")
        } catch { XCTAssertTrue(error is DecodingError) }
        // For the server this client is attached now.
        let end = try await wire.waitForFrame(3)
        XCTAssertEqual(end, try TRPFrame(.end, stream: 1))
        XCTAssertFalse(wire.connection.isOver)
    }

    func testAStreamBeforeItsAnswerIsNonsense() async throws {
        let ready = Data(#"{"jsonrpc":"2.0","method":"session.ready","params":{"offset":"0"}}"#.utf8)
        for early in [try TRPFrame(.output, stream: 1, payload: Data("x".utf8)),
                      try TRPFrame(.json, stream: 1, payload: ready), try TRPFrame(.end, stream: 1)] {
            let wire = Wire()
            try await wire.greet(#"["attach.ready"]"#)
            let size = size
            async let stream = wire.connection.attach("one", size: size)
            _ = try await wire.waitForFrame(1)
            wire.connection.received(early.encoded)
            XCTAssertTrue(wire.connection.isOver)
            // Changes nothing now, and would let the request go otherwise.
            wire.connection.ended()
            do {
                _ = try await stream
                XCTFail("attached")
            } catch { XCTAssertEqual(error as? TRPError, .invalidReply) }
            XCTAssertEqual(wire.closed.value, 1)
        }
    }

    /// A refused request opens no stream, so nothing can end there.
    func testARefusalLeavesTheConnectionAlone() async throws {
        let wire = Wire()
        try await wire.greet("[]")
        let size = size
        async let stream = wire.connection.attach("one", size: size)
        _ = try await wire.waitForFrame(1)
        let busy = #"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"busy"}}"#
        wire.connection.received(try TRPFrame(.json, stream: 1, payload: Data(busy.utf8)).encoded
            + TRPFrame(.end, stream: 1).encoded)
        do {
            _ = try await stream
            XCTFail("attached")
        } catch { XCTAssertEqual((error as? TRPRefusal)?.message, "busy") }
        XCTAssertFalse(wire.connection.isOver)
        XCTAssertEqual(wire.sent.count, 2)
    }

    func testAServerThatTalksNonsenseLosesTheConnection() async throws {
        for nonsense in [Data("Welcome to Ubuntu 24.04\n".utf8), try TRPFrame(.input, stream: 1).encoded,
                         try TRPFrame(.json, stream: 0, payload: Data("{".utf8)).encoded,
                         try TRPFrame(.json, stream: 0, payload: Data(#"{"id":1,"result":{}}"#.utf8)).encoded,
                         try TRPFrame(.json, stream: 9,
                                      payload: Data(#"{"jsonrpc":"2.0","id":1,"result":{}}"#.utf8)).encoded] {
            let wire = Wire()
            async let hello = wire.connection.greet()
            _ = try await wire.waitForFrame(0)
            wire.connection.received(nonsense)
            do {
                _ = try await hello
                XCTFail("greeted")
            } catch { XCTAssertFalse(error is TRPRefusal) }
            XCTAssertTrue(wire.closed.value == 1 && wire.connection.isOver)
            var notes = wire.connection.notifications.makeAsyncIterator()
            let note = await notes.next()
            XCTAssertNil(note)
        }
    }
}
