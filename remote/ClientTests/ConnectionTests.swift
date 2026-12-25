// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import XCTest
@testable import TakoRemote

final class ConnectionTests: XCTestCase {
    private let size = try! TerminalSize(rows: 24, columns: 80)
    private static let echo = ["/bin/sh", "-c",
                               "stty -echo; echo up; while read l; do echo \"<$l>\"; done"]

    /// Reads events until `done` says so, and returns the output on the way.
    private func read(_ events: inout TRPStream.Events.AsyncIterator,
                      until done: (TRPStream.Event, String) -> Bool) async -> String {
        var output = Data()
        while let event = await events.next() {
            if case let .output(bytes) = event { output.append(bytes) }
            let text = String(decoding: output, as: UTF8.self)
            if done(event, text) { return text }
        }
        XCTFail("the stream has ended early: \(String(decoding: output, as: UTF8.self))")
        return ""
    }

    private func isReady(_ event: TRPStream.Event, _: String) -> Bool {
        if case .notification(.ready) = event { return true }
        return false
    }

    private func isOver(_ event: TRPStream.Event, _: String) -> Bool {
        switch event {
        case .end, .lost: return true
        default: return false
        }
    }

    func testSeveralStreamsAndRequestsAtOnce() async throws {
        let server = try LiveServer()
        defer { server.stop(sessions: ["one", "two"]) }
        let (connection, _) = try server.connection()
        let hello = try await connection.greet()
        XCTAssertEqual(hello.enabled, TRPClient.features)
        async let first = connection.create("one", argv: Self.echo)
        async let second = connection.create("two", argv: Self.echo)
        let made = try await (first, second)
        let names = try await connection.list().map(\.name)
        XCTAssertEqual(names, ["one", "two"])

        let one = try await connection.attach("one", size: size, identity: made.0)
        let two = try await connection.attach("two", size: size)
        var fromOne = one.events.makeAsyncIterator(), fromTwo = two.events.makeAsyncIterator()
        _ = await read(&fromOne, until: isReady)
        _ = await read(&fromTwo, until: isReady)
        XCTAssertTrue(two.send(Data("second\n".utf8)))
        XCTAssertTrue(one.send(Data("first\n".utf8)))
        let snapshot = try await connection.snapshot("two").text
        XCTAssertTrue(snapshot.contains("up"))
        _ = await read(&fromOne) { $1.contains("<first>") }
        _ = await read(&fromTwo) { $1.contains("<second>") }

        XCTAssertTrue(one.resize(try TerminalSize(rows: 30, columns: 100)))
        one.detach()
        XCTAssertFalse(one.send(Data("late\n".utf8)))
        _ = await read(&fromOne, until: isOver)
        let nothing = await fromOne.next()
        XCTAssertNil(nothing)
        XCTAssertTrue(two.send(Data("still\n".utf8)))
        _ = await read(&fromTwo) { $1.contains("<still>") }
    }

    func testWatchingAndTakingOver() async throws {
        let server = try LiveServer()
        defer { server.stop(sessions: ["one"]) }
        let (mac, _) = try server.connection(), (phone, _) = try server.connection()
        try await mac.greet()
        try await phone.greet()
        let id = try await XCTUnwrapAsync(mac.create("one", argv: Self.echo).sessionId)
        let writer = try await mac.attach("one", size: TerminalSize(rows: 40, columns: 120))
        var toMac = writer.events.makeAsyncIterator()
        _ = await read(&toMac, until: isReady)

        let viewer = try await phone.view("one", sessionId: id)
        XCTAssertEqual([viewer.attachment.rows, viewer.attachment.columns], [40, 120])
        var toPhone = viewer.events.makeAsyncIterator()
        _ = await read(&toPhone, until: isReady)
        XCTAssertFalse(viewer.send(Data("no\n".utf8)))
        XCTAssertFalse(viewer.resize(size))
        writer.send(Data("hello\n".utf8))
        _ = await read(&toPhone) { $1.contains("<hello>") }

        do {
            _ = try await phone.attach("one", size: size)
            XCTFail("two writers")
        } catch let refusal as TRPRefusal {
            XCTAssertEqual(refusal.code, "session_busy")
            XCTAssertEqual(refusal.details?.effects, "none")
        }
        var options = RemoteAttachOptions()
        options.sessionId = id
        options.takeover = true
        let taken = try await phone.attach("one", size: size, options: options)
        var ending: [TRPStream.Event] = []
        _ = await read(&toMac) { event, _ in
            ending.append(event)
            return self.isOver(event, "")
        }
        XCTAssertEqual(ending.suffix(2), [
            .notification(.end(reason: "superseded", code: nil, signal: nil)), .end(status: nil),
        ])
        var toTaken = taken.events.makeAsyncIterator()
        _ = await read(&toTaken, until: isReady)
        XCTAssertTrue(taken.send(Data("mine\n".utf8)))
        _ = await read(&toTaken) { $1.contains("<mine>") }
        XCTAssertFalse(writer.send(Data("too late\n".utf8)))
    }

    /// The writer comes back on a new connection and gets what it has missed.
    func testTheEndOfTheTransportAndTheWayBack() async throws {
        let server = try LiveServer()
        defer { server.stop(sessions: ["one"]) }
        let (connection, bridge) = try server.connection()
        try await connection.greet()
        let session = try await connection.create("one", argv: Self.echo)
        var options = RemoteAttachOptions()
        options.sessionId = session.sessionId
        options.accepted = true
        let stream = try await connection.attach("one", size: size, options: options)
        let epoch = try XCTUnwrap(stream.attachment.epoch)
        var events = stream.events.makeAsyncIterator()
        var offset: UInt64 = 0
        func count(_ event: TRPStream.Event) {
            if case let .notification(.ready(at)) = event { offset = at }
            if case let .output(bytes) = event, offset > 0 { offset += UInt64(bytes.count) }
        }
        _ = await read(&events) { event, text in
            count(event)
            return self.isReady(event, text)
        }
        stream.send(Data("before\n".utf8))
        _ = await read(&events) { event, text in
            count(event)
            return text.contains("<before>\r\n")
        }
        bridge.terminate()
        var last: TRPStream.Event?
        while let event = await events.next() { last = event }
        XCTAssertEqual(last, .lost)
        XCTAssertTrue(connection.isOver)
        do {
            _ = try await connection.list()
            XCTFail("an answer without a connection")
        } catch { XCTAssertEqual(error as? TRPError, .disconnected) }

        let (again, _) = try server.connection()
        try await again.greet()
        options.resume = .init(epoch: epoch, outputOffset: offset)
        let resumed = try await again.attach("one", size: size, options: options)
        XCTAssertEqual(resumed.attachment.restore, "delta")
        XCTAssertEqual(resumed.attachment.sameWriter, true)
        XCTAssertEqual(resumed.attachment.inputOffset, "7")
        try await again.ping()
    }
}

private func XCTUnwrapAsync<T>(_ value: T?) throws -> T { try XCTUnwrap(value) }
