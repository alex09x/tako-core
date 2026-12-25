// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

/// What a connection keeps of a stream: the events on their way to the reader,
/// and whether something may be typed. `TRPStream` is the other end of it.
final class StreamState: @unchecked Sendable {
    typealias Event = TRPStream.Event
    private enum Phase {
        /// The server has not answered yet.
        case asked
        case open
        /// The client has said that it leaves.
        case left
        case over
    }

    let id: UInt32
    private let viewer: Bool
    private let write: @Sendable ([TRPFrame]) -> Void

    private let condition = NSCondition()
    private var phase = Phase.asked
    /// The request is on its way, so the server can have opened the stream.
    private var isSent = false
    /// The server ends a stream that types before it may.
    private var writable = false
    /// The server has said why the stream ends. Its END is still to come.
    private var isEnding = false
    /// An event leaves its place as soon as it is read, and the places before
    /// `head` go together.
    private var events: [Event?] = []
    private var head = 0
    private var weight = 0
    private var reader: CheckedContinuation<Event?, Never>?

    init(id: UInt32, viewer: Bool, write: @escaping @Sendable ([TRPFrame]) -> Void) {
        self.id = id
        self.viewer = viewer
        self.write = write
    }

    // MARK: - For the connection

    func sent() { condition.withLock { isSent = true } }

    /// The server has opened the stream. What follows belongs to it.
    func open(waitsForReady: Bool) {
        condition.withLock {
            guard phase == .asked else { return }
            phase = .open
            writable = !viewer && !waitsForReady
        }
    }

    /// Adds an event, and waits for room before it does.
    func put(_ event: Event) throws {
        try condition.withLock {
            guard phase != .asked else { throw TRPError.invalidReply }
            while phase == .open, weight >= TRPStream.Events.limit { condition.wait() }
            if case .notification(.end) = event, phase != .over, !isEnding {
                // For a client that has left as well.
                (isEnding, writable) = (true, false)
            } else if phase != .open {
                return
            } else if case .notification(.ready) = event {
                writable = !viewer && !isEnding
            }
            add(event)
        }
    }

    /// The END of the server, which cannot come before its answer.
    func end(status: UInt8?) throws {
        guard condition.withLock({ phase != .asked }) else { throw TRPError.invalidReply }
        finish(.end(status: status))
    }

    /// Adds the last event and lets go whoever waits for room.
    func finish(_ last: Event) {
        condition.withLock {
            guard phase != .over else { return }
            phase = .over
            writable = false
            add(last)
            condition.broadcast()
        }
    }

    // MARK: - For the client

    func pass(_ parts: [(TRPFrame.Kind, Data)]) -> Bool {
        condition.withLock {
            guard writable else { return false }
            write(parts.map(frame))
            return true
        }
    }

    /// Drops what was not read, except how the stream has ended. Tells the
    /// server if it does not end the stream itself, and lets go whoever waits
    /// for room: nobody is going to make any.
    func leave() {
        condition.withLock {
            guard phase != .left else { return }
            let ending = events.compactMap { $0 }.filter(\.isEnding)
            (events, head, weight) = ([], 0, 0)
            ending.forEach(add)
            guard phase != .over else { return }
            phase = .left
            writable = false
            if isSent, !isEnding { write([frame(.end, Data())]) }
            condition.broadcast()
        }
    }

    func next() async -> Event? {
        await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                condition.withLock {
                    if let event = take() {
                        continuation.resume(returning: event)
                    } else if phase == .over || Task.isCancelled {
                        continuation.resume(returning: nil)
                    } else {
                        reader = continuation
                    }
                }
            }
        } onCancel: {
            leave()
            condition.withLock {
                reader?.resume(returning: nil)
                reader = nil
            }
        }
    }

    // MARK: - With the lock held

    private func frame(_ kind: TRPFrame.Kind, _ payload: Data) -> TRPFrame {
        // Within the limits, so this cannot fail.
        try! TRPFrame(kind, stream: id, payload: payload)
    }

    /// An empty frame takes room as well.
    private func weight(of event: Event) -> Int {
        guard case let .output(bytes) = event else { return 256 }
        return max(bytes.count, 256)
    }

    private func add(_ event: Event) {
        if let reader {
            self.reader = nil
            return reader.resume(returning: event)
        }
        events.append(event)
        weight += weight(of: event)
    }

    private func take() -> Event? {
        guard head < events.count, let event = events[head] else { return nil }
        events[head] = nil
        head += 1
        if head == events.count || head > 1000 {
            events.removeFirst(head)
            head = 0
        }
        weight -= weight(of: event)
        condition.broadcast()
        return event
    }
}

private extension TRPStream.Event {
    /// Whether it says how the stream has ended.
    var isEnding: Bool {
        switch self {
        case .notification(.end), .end, .lost: return true
        default: return false
        }
    }
}
