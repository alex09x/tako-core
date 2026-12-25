// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation
import XCTest
@testable import TakoRemote

/// The other end of a connection: keeps what the client sends, and answers by
/// hand.
final class Wire: @unchecked Sendable {
    private let lock = NSLock()
    private var frames: [TRPFrame] = []
    private var decoder = TRPDecoder()
    let closed = Counter()
    lazy var connection = TRPConnection(
        send: { [weak self] in self?.take($0) },
        close: { [closed] in closed.add() })
    var sent: [TRPFrame] { lock.withLock { frames } }

    private func take(_ bytes: Data) { lock.withLock { frames += (try? decoder.feed(bytes)) ?? [] } }

    func answer(_ stream: UInt32, _ json: String) throws {
        connection.received(try TRPFrame(.json, stream: stream, payload: Data(json.utf8)).encoded)
    }
    func waitForFrame(_ index: Int) async throws -> TRPFrame {
        for _ in 0..<500 where sent.count <= index { try await Task.sleep(nanoseconds: 10_000_000) }
        return try XCTUnwrap(sent.indices.contains(index) ? sent[index] : nil)
    }
    func greet(_ enabled: String) async throws {
        async let hello = connection.greet()
        _ = try await waitForFrame(0)
        try answer(0, #"{"jsonrpc":"2.0","id":1,"result":{"version":1,"streams":32,"enabled":\#(enabled)}}"#)
        _ = try await hello
    }

    /// Says hello and attaches to "one". The answer has `more` behind it.
    func attach(then more: Data = Data()) async throws -> TRPStream {
        try await greet(#"["attach.ready","attach.lease"]"#)
        async let stream = connection.attach("one", size: TerminalSize(rows: 24, columns: 80))
        _ = try await waitForFrame(1)
        let answer = #"{"jsonrpc":"2.0","id":2,"result":{"attached":"one","ready":true}}"#
        connection.received(try TRPFrame(.json, stream: 1, payload: Data(answer.utf8)).encoded + more)
        return try await stream
    }
}

/// The end of the restore on stream 1, and output behind it.
func ready(_ text: String = "") throws -> Data {
    let note = #"{"jsonrpc":"2.0","method":"session.ready","params":{"offset":"0"}}"#
    return try TRPFrame(.json, stream: 1, payload: Data(note.utf8)).encoded
        + TRPFrame(.output, stream: 1, payload: Data(text.utf8)).encoded
}

final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var value: Int { lock.withLock { count } }
    func add() { lock.withLock { count += 1 } }
}
