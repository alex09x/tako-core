// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import XCTest
@testable import TakoRemote

/// How a client leaves a stream, and what waits for a reader until then.
final class StreamEndTests: XCTestCase {
    private let size = try! TerminalSize(rows: 24, columns: 80)

    /// A user who has left the screen must not close a session on the way out.
    func testACanceledTaskSendsNothing() async throws {
        let wire = Wire()
        try await wire.greet(TRPClient.features.description)
        let id = String(repeating: "1", count: 32)
        let closing = Task {
            while !Task.isCancelled { await Task.yield() }
            try await wire.connection.close("one", sessionId: id)
        }
        let attaching = Task {
            while !Task.isCancelled { await Task.yield() }
            _ = try await wire.connection.attach("one", size: self.size)
        }
        for task in [closing, attaching] {
            task.cancel()
            do {
                try await task.value
                XCTFail("sent")
            } catch { XCTAssertTrue(error is CancellationError, "\(error)") }
        }
        XCTAssertEqual(wire.sent.count, 1)
    }

    /// Whoever drops a stream, or reads it in a task that ends, has left the
    /// session: the next client can type.
    func testAForgottenStreamIsLeft() async throws {
        let dropped = Wire(), canceled = Wire()
        _ = try await dropped.attach()
        let stream = try await canceled.attach(then: ready())
        let reading = Task { for await _ in stream.events {} }
        try await Task.sleep(nanoseconds: 20_000_000)
        reading.cancel()
        await reading.value
        XCTAssertFalse(stream.send(Data("x".utf8)))
        for wire in [dropped, canceled] {
            let end = try await wire.waitForFrame(2)
            XCTAssertEqual(end, try TRPFrame(.end, stream: 1))
            XCTAssertFalse(wire.connection.isOver)
        }
    }

    /// A task that is canceled just when the answer comes has no stream to leave.
    func testAnAnswerForACanceledTaskIsUndone() async throws {
        for _ in 0..<50 {
            let wire = Wire()
            try await wire.greet(#"["attach.ready"]"#)
            let attempt = Task { try await wire.connection.attach("one", size: self.size) }
            _ = try await wire.waitForFrame(1)
            try wire.answer(1, #"{"jsonrpc":"2.0","id":2,"result":{"attached":"one","ready":true}}"#)
            attempt.cancel()
            let stream = try? await attempt.value
            stream?.detach()
            let end = try await wire.waitForFrame(2)
            XCTAssertEqual(end, try TRPFrame(.end, stream: 1))
        }
    }

    /// The server may have attached a client that did not wait for the answer.
    func testACanceledAttachLeavesTheStream() async throws {
        let wire = Wire()
        try await wire.greet(#"["attach.ready"]"#)
        let attempt = Task { try await wire.connection.attach("one", size: size) }
        _ = try await wire.waitForFrame(1)
        attempt.cancel()
        do {
            _ = try await attempt.value
            XCTFail("attached")
        } catch { XCTAssertTrue(error is CancellationError) }
        let end = try await wire.waitForFrame(2)
        XCTAssertEqual(end, try TRPFrame(.end, stream: 1))
        // What still comes is for nobody.
        try wire.answer(1, #"{"jsonrpc":"2.0","id":2,"result":{"attached":"one","ready":true}}"#)
        wire.connection.received(try TRPFrame(.output, stream: 1, payload: Data("x".utf8)).encoded)
        XCTAssertFalse(wire.connection.isOver)
    }

    #if compiler(>=6.0)
    /// Runs a task on a queue that a test can stop.
    @available(macOS 15.0, *)
    private final class Gate: TaskExecutor {
        let queue = DispatchQueue(label: "gate")
        func enqueue(_ job: consuming ExecutorJob) {
            let job = UnownedJob(job)
            queue.async { job.runSynchronously(on: self.asUnownedTaskExecutor()) }
        }
    }

    /// The server can answer and print before the canceled task has run on.
    func testAnAnswerThatCrossesACancellationHurtsNobody() async throws {
        guard #available(macOS 15.0, *) else { throw XCTSkip("needs an executor for a task") }
        let wire = Wire(), gate = Gate(), size = size
        let other = try await wire.attach(then: ready())
        async let pong: Void = wire.connection.ping()
        _ = try await wire.waitForFrame(2)
        let attempt = Task(executorPreference: gate) { try await wire.connection.attach("two", size: size) }
        _ = try await wire.waitForFrame(3)

        gate.queue.suspend()
        attempt.cancel()
        XCTAssertEqual(wire.sent.last, try TRPFrame(.end, stream: 2))
        let answer = #"{"jsonrpc":"2.0","id":4,"result":{"attached":"two","ready":true}}"#
        let note = #"{"jsonrpc":"2.0","method":"session.ready","params":{"offset":"0"}}"#
        wire.connection.received(try TRPFrame(.json, stream: 2, payload: Data(answer.utf8)).encoded
            + TRPFrame(.json, stream: 2, payload: Data(note.utf8)).encoded
            + TRPFrame(.output, stream: 2, payload: Data("x".utf8)).encoded
            + TRPFrame(.end, stream: 2).encoded)
        XCTAssertFalse(wire.connection.isOver)
        gate.queue.resume()

        do {
            _ = try await attempt.value
            XCTFail("attached")
        } catch { XCTAssertTrue(error is CancellationError, "\(error)") }
        try wire.answer(0, #"{"jsonrpc":"2.0","id":3,"result":{}}"#)
        try await pong
        XCTAssertTrue(other.send(Data("x".utf8)))
        XCTAssertEqual(wire.sent.count, 6, "the end was sent more than once")
    }
    #endif

    /// Why a program has ended is there, however late the client leaves.
    func testTheReasonStaysWhenTheClientLeaves() async throws {
        let reason = #"{"jsonrpc":"2.0","method":"session.end","params":{"reason":"exited","code":7}}"#
        let end = try TRPFrame(.end, stream: 1).encoded
        for isEarly in [true, false] {
            let wire = Wire()
            let stream = try await wire.attach(then: ready("last words")
                + TRPFrame(.json, stream: 1, payload: Data(reason.utf8)).encoded)
            XCTAssertFalse(stream.send(Data("x".utf8)))
            if isEarly { stream.detach() }
            wire.connection.received(end)
            if !isEarly { stream.detach() }
            var last: [TRPStream.Event] = []
            for await event in stream.events { last.append(event) }
            XCTAssertEqual(last, [.notification(.end(reason: "exited", code: 7, signal: nil)), .end(status: nil)])
            // The server knows that the stream is over.
            XCTAssertEqual(wire.sent.count, 2)
        }
    }

    /// Without its connection a stream has no way to hear of the session.
    func testAForgottenConnectionLosesItsStreams() async throws {
        func open() async throws -> (TRPStream, Counter) {
            let wire = Wire()
            return (try await wire.attach(then: ready()), wire.closed)
        }
        let (stream, closed) = try await open()
        let reading = Task {
            var last: TRPStream.Event?
            for await event in stream.events { last = event }
            return last
        }
        let limit = Task {
            try await Task.sleep(nanoseconds: 5_000_000_000)
            reading.cancel()
        }
        let last = await reading.value
        limit.cancel()
        XCTAssertEqual(last, .lost)
        XCTAssertFalse(stream.send(Data("x".utf8)))
        XCTAssertEqual(closed.value, 1)
    }

    /// The one who leaves must not take the other sessions and the answers
    /// along.
    func testLeavingLetsTheOthersGoOn() async throws {
        let wire = Wire()
        let stream = try await wire.attach()
        let piece = try TRPFrame(.output, stream: 1, payload: Data(count: 1_048_576)).encoded
        let end = #"{"jsonrpc":"2.0","method":"session.end","params":{"reason":"detached"}}"#
        let rest = try piece + piece + TRPFrame(.json, stream: 1, payload: Data(end.utf8)).encoded
            + TRPFrame(.end, stream: 1).encoded
            + TRPFrame(.json, stream: 0, payload: Data(#"{"jsonrpc":"2.0","id":3,"result":{}}"#.utf8)).encoded
        let passed = Counter()
        async let pong: Void = wire.connection.ping()
        _ = try await wire.waitForFrame(2)
        Thread {
            for part in [piece, piece, piece, piece, rest] {
                wire.connection.received(part)
                passed.add()
            }
        }.start()
        try await settles(passed, at: 4)
        stream.detach()
        try await pong
        try await settles(passed, at: 5)
        var last: [TRPStream.Event] = []
        for await event in stream.events { last.append(event) }
        XCTAssertEqual(last, [.notification(.end(reason: "detached", code: nil, signal: nil)), .end(status: nil)])
    }

    /// A program that prints faster than the terminal can draw has to wait.
    func testOutputThatIsNotReadHoldsUpTheTransport() async throws {
        let wire = Wire()
        let stream = try await wire.attach()
        let piece = try TRPFrame(.output, stream: 1, payload: Data(count: 1_048_576)).encoded
        let passed = Counter()
        Thread {
            for _ in 0..<8 {
                wire.connection.received(piece)
                passed.add()
            }
        }.start()
        try await settles(passed, at: 4)
        var events = stream.events.makeAsyncIterator()
        for _ in 0..<2 { _ = await events.next() }
        try await settles(passed, at: 6)
    }

    /// Many small pieces take room as well, and what was read takes none.
    func testWaitingOutputIsBounded() async throws {
        let state = StreamState(id: 1, viewer: true) { _ in }
        state.open(waitsForReady: true)
        let passed = Counter(), freed = Counter()
        Thread {
            for _ in 0..<1_000_000 where (try? state.put(.output(Data()))) != nil { passed.add() }
        }.start()
        try await settles(passed, at: TRPStream.Events.limit / 256)
        state.leave()

        let other = StreamState(id: 2, viewer: true) { _ in }
        other.open(waitsForReady: true)
        for _ in 0..<3 {
            let bytes = UnsafeMutableRawPointer.allocate(byteCount: 1000, alignment: 1)
            try other.put(.output(Data(bytesNoCopy: bytes, count: 1000, deallocator: .custom { memory, _ in
                memory.deallocate()
                freed.add()
            })))
        }
        _ = await other.next()
        XCTAssertEqual(freed.value, 1)
    }

    private func settles(_ counter: Counter, at count: Int) async throws {
        for _ in 0..<200 where counter.value < count { try await Task.sleep(nanoseconds: 10_000_000) }
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(counter.value, count)
    }
}
