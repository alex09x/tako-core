// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

/// A session that is open on a `TRPConnection`, to type into or to watch.
///
/// Read its `events` until the last one, or call `detach()`. Output that nobody
/// reads holds up the whole connection. The stream is also left when nothing
/// refers to it any more, and when a task is canceled while it waits for an
/// event.
public final class TRPStream: Sendable {
    public enum Event: Equatable, Sendable {
        /// Bytes for the terminal: first the restored screen or the missed
        /// output, and after `.ready` what the program prints.
        case output(Data)
        case notification(TRPNotification)
        /// The server wants to hear the size again.
        case sizeWanted
        /// The stream has ended in order. Why is in the notification `.end`
        /// before it. `status` is there after a run.
        case end(status: UInt8?)
        /// The connection has ended, and nobody knows about the program.
        case lost
    }

    /// What the server has said when it opened the stream.
    public let attachment: RemoteAttachment
    public var id: UInt32 { state.id }
    private let state: StreamState

    init(_ state: StreamState, _ attachment: RemoteAttachment) {
        self.state = state
        self.attachment = attachment
    }

    deinit { state.leave() }

    /// Types into the session. False, and nothing is sent, before `.ready`,
    /// after the end and for a viewer.
    @discardableResult
    public func send(_ bytes: Data) -> Bool {
        state.pass(stride(from: 0, to: bytes.count, by: 65536).map { start in
            (.input, Data(bytes.dropFirst(start).prefix(65536)))
        })
    }

    /// Changes the size of the session's terminal, under the same conditions.
    @discardableResult
    public func resize(_ size: TerminalSize) -> Bool { state.pass([(.resize, Data(size.bytes))]) }

    /// Leaves the session, which goes on. What was not read is dropped, and the
    /// reason and the end still come.
    public func detach() { state.leave() }

    /// What happens on the stream, in order, for one reader. The last event is
    /// `.end` or `.lost`.
    public var events: Events { Events(stream: self) }

    /// Output waits here until it is read. When more than `limit` bytes of it
    /// wait, `TRPConnection.received(_:)` does not return before the reader has
    /// caught up. With a transport that waits for it, the program slows down, as
    /// at a slow terminal.
    public struct Events: AsyncSequence, Sendable {
        public static let limit = 4 * 1_048_576

        let stream: TRPStream

        public struct AsyncIterator: AsyncIteratorProtocol {
            let stream: TRPStream

            public mutating func next() async -> Event? { await stream.state.next() }
        }

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(stream: stream) }
    }
}
