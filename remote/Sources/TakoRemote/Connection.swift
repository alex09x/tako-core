// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

/// A TRP connection with any number of streams at a time, for a program that
/// must not wait: requests are `async`, and what a session prints comes as an
/// asynchronous sequence. `TRPClient` is the blocking client with one stream.
///
/// The bytes travel however the owner likes, for example over a channel of an
/// `SshConnection` from TakoCoreUI. The owner passes on what arrives, in
/// order, with `received(_:)`, and calls `ended()` when nothing can come any
/// more. All methods can be called from any thread.
///
/// Keep the connection as long as you use its streams. When nothing refers to
/// it any more, they end with `.lost`, and it closes the transport.
public final class TRPConnection: @unchecked Sendable {
    /// Notifications that belong to no stream, such as `.metadata`. It ends
    /// with the connection.
    public let notifications: AsyncStream<TRPNotification>

    private let outlet: Outlet
    private let hangUp: @Sendable () -> Void
    private let notify: AsyncStream<TRPNotification>.Continuation
    /// Held while a piece is taken apart and handed out, so that the next one
    /// cannot overtake it. Never taken with `lock` held.
    private let inbox = NSLock()
    private let lock = NSLock()
    private var decoder = TRPDecoder()
    private var requests: UInt64 = 0
    private var waiting: [UInt64: Waiting] = [:]
    private var opened: UInt32 = 0
    private var streams: [UInt32: StreamState] = [:]
    private var over = false
    private var greeting: RemoteHello?

    private struct Waiting {
        let stream: UInt32
        /// Set if the request opens the stream.
        let opening: StreamState?
        let continuation: CheckedContinuation<TRPFrame, any Error>
    }

    /// `send` gets the bytes for the server, in the order in which they have to
    /// go, and must not call back. `close` ends the transport. It is called
    /// once, also when the transport has ended by itself.
    public init(send: @escaping @Sendable (Data) -> Void, close: @escaping @Sendable () -> Void) {
        outlet = Outlet(send)
        hangUp = close
        (notifications, notify) = AsyncStream.makeStream()
    }

    deinit { finish(TRPError.disconnected) }

    /// The answer to `hello`. Nil before.
    public var hello: RemoteHello? { lock.withLock { greeting } }
    public var isOver: Bool { lock.withLock { over } }

    public func enabled(_ feature: String) -> Bool { hello?.enabled?.contains(feature) == true }

    // MARK: - From the transport

    /// Bytes from the server, one piece after the other. It returns later when
    /// the output of a stream is not read, see `TRPStream.Events`. A server that
    /// breaks the protocol loses the connection.
    public func received(_ bytes: Data) {
        do {
            try inbox.withLock {
                guard !isOver else { return }
                for frame in try decoder.feed(bytes) { try route(frame) }
            }
        } catch {
            finish(error)
        }
    }

    /// The transport has ended. Requests fail, and streams end with `.lost`.
    public func ended() { finish(TRPError.disconnected) }

    /// Ends the connection. The sessions go on without this client.
    public func close() { finish(TRPError.disconnected) }

    private struct Head: Decodable {
        struct Result: Decodable {
            let ready: Bool?
            /// Other results are arrays or have a member of this name.
            init(from decoder: any Decoder) throws {
                enum Key: CodingKey { case ready }
                ready = try? decoder.container(keyedBy: Key.self).decode(Bool.self, forKey: .ready)
            }
        }
        let jsonrpc: String?
        let id: UInt64?
        let result: Result?
    }

    private func route(_ frame: TRPFrame) throws {
        guard frame.kind == .json else {
            let stream = lock.withLock {
                frame.kind == .end ? streams.removeValue(forKey: frame.stream) : streams[frame.stream]
            }
            // A stream that this client has left can still print for a moment.
            switch frame.kind {
            case .output: try stream?.put(.output(frame.payload))
            case .end: try stream?.end(status: frame.payload.first)
            case .resize: try stream?.put(.sizeWanted)
            case .input, .json: throw TRPError.invalidReply
            }
            return
        }
        let head = try JSONDecoder().decode(Head.self, from: frame.payload)
        guard head.jsonrpc == "2.0" else { throw TRPError.invalidReply }
        if let id = head.id {
            // An answer that nobody waits for any more is ignored.
            guard let request = lock.withLock({ waiting.removeValue(forKey: id) }) else { return }
            guard request.stream == frame.stream else {
                request.continuation.resume(throwing: TRPError.invalidReply)
                throw TRPError.invalidReply
            }
            // More can be right behind the answer, before the task wakes up.
            if let stream = request.opening {
                if let result = head.result {
                    stream.open(waitsForReady: result.ready == true)
                } else {
                    // Refused, so there is no such stream.
                    lock.withLock { streams[stream.id] = nil }
                }
            }
            request.continuation.resume(returning: frame)
        } else if let notification = try TRPNotification(frame) {
            if frame.stream == 0 {
                notify.yield(notification)
            } else {
                try lock.withLock { streams[frame.stream] }?.put(.notification(notification))
            }
        }
    }

    private func finish(_ error: any Error) {
        let (first, asked, open) = lock.withLock {
            defer {
                over = true
                waiting = [:]
                streams = [:]
            }
            return (!over, Array(waiting.values), Array(streams.values))
        }
        guard first else { return }
        outlet.shut()
        for request in asked { request.continuation.resume(throwing: error) }
        for stream in open { stream.finish(.lost) }
        notify.finish()
        hangUp()
    }

    // MARK: - Requests

    /// Sends a request and waits for the answer. A refusal is a `TRPRefusal`.
    /// Nothing is sent for a task that is canceled already. If that happens
    /// later, the answer is ignored; the server may have carried the request
    /// out.
    public func call<Result: Decodable & Sendable>(
        _ method: String, _ params: [String: Any] = [:]
    ) async throws -> Result {
        try await call(method, params, opening: nil)
    }

    private func call<Result: Decodable & Sendable>(
        _ method: String, _ params: [String: Any], opening: StreamState?
    ) async throws -> Result {
        let stream = opening?.id ?? 0
        let id = lock.withLock {
            requests += 1
            return requests
        }
        let object: [String: Any] = ["jsonrpc": "2.0", "id": id, "method": method, "params": params]
        let body = try JSONSerialization.data(withJSONObject: object)
        let request = try TRPFrame(.json, stream: stream, payload: body)
        let answer = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let refused: (any Error)? = lock.withLock {
                    if over { return TRPError.disconnected }
                    // From here on `cancel` finds the request.
                    if Task.isCancelled { return CancellationError() }
                    waiting[id] = Waiting(stream: stream, opening: opening, continuation: continuation)
                    opening?.sent()
                    outlet.send([request])
                    return nil
                }
                if let refused { continuation.resume(throwing: refused) }
            }
        } onCancel: {
            cancel(id)
        }
        let reply = try TRPReply<Result>.read(answer, id: id, stream: stream)
        if let error = reply.error { throw TRPRefusal(message: error.message, details: error.data) }
        guard let result = reply.result else { throw TRPError.invalidReply }
        return result
    }

    private func cancel(_ id: UInt64) {
        let request = lock.withLock {
            let request = waiting.removeValue(forKey: id)
            // The answer is for nobody now, and so is what comes on the stream.
            if let stream = request?.opening { streams[stream.id] = nil }
            return request
        }
        request?.opening?.leave()
        request?.continuation.resume(throwing: CancellationError())
    }

    /// The first request of every connection. The features that the server has
    /// turned on are in `enabled` of the result.
    @discardableResult
    public func greet(features: [String] = TRPClient.features) async throws -> RemoteHello {
        let answer: RemoteHello = try await call("hello", ["version": 1, "features": features])
        guard answer.version == 1 else { throw TRPError.incompatibleVersion }
        lock.withLock { greeting = answer }
        return answer
    }

    /// Refuses here what the server did not turn on. An older one ignores
    /// parameters it does not know.
    private func need(_ features: [String]) throws {
        if let missing = features.first(where: { !enabled($0) }) { throw notEnabled(missing) }
    }

    private func notEnabled(_ feature: String) -> TRPRefusal {
        let details = RemoteRefusal(code: "not_enabled", retriable: false, effects: "none",
                                    current: nil, missing: nil)
        return TRPRefusal(message: "the server does not have \(feature)", details: details)
    }

    public func list() async throws -> [RemoteSession] { try await call("session.list") }

    public func info(_ name: String) async throws -> RemoteSession {
        try await call("session.info", ["name": name])
    }

    public func snapshot(_ name: String) async throws -> RemoteSnapshot {
        try await call("session.snapshot", ["name": name])
    }

    public func layout<Document: Decodable & Sendable>(
        as type: Document.Type
    ) async throws -> TRPClient.LayoutRecord<Document> {
        try await call("layout.get")
    }

    /// Starts a session without attaching to it. Without `argv` it is the login
    /// shell of the account.
    public func create(_ name: String, argv: [String] = [], cwd: String? = nil) async throws -> RemoteSession {
        var params: [String: Any] = ["name": name, "argv": argv]
        params["cwd"] = cwd
        return try await call("session.create", params)
    }

    /// Ends a session. With an id only that one, never another that has taken
    /// its name.
    public func close(_ name: String, sessionId: String?) async throws {
        var params: [String: Any] = ["name": name]
        if let sessionId {
            try need(["session.id"])
            params["sessionId"] = sessionId
        }
        let _: RemoteClosure = try await call("session.close", params)
    }

    /// Tells the server that the client is there. It returns when the server
    /// has answered, so it also shows that the connection still works.
    public func ping() async throws {
        struct Pong: Decodable, Sendable {}
        try need(["attach.lease"])
        let _: Pong = try await call("connection.ping")
    }

    // MARK: - Streams

    /// Attaches as the writer. `identity` is for a session without a
    /// `sessionId`: the server then refuses another that has taken the name.
    public func attach(_ name: String, size: TerminalSize, options: RemoteAttachOptions = .init(),
                       identity: RemoteSession? = nil) async throws -> TRPStream {
        try need(options.needs)
        var params: [String: Any] = ["name": name, "size": json(size)]
        if let identity {
            guard identity.name == name, let created = identity.created else { throw TRPError.invalidPayload }
            // A client does not offer this one, so it is not in `enabled`.
            guard hello?.features?.contains("attach.identity") == true else { throw notEnabled("attach.identity") }
            params["identity"] = ["pid": identity.pid, "created": created] as [String: Any]
        }
        params.merge(options.object) { mine, _ in mine }
        return try await open("session.attach", params, viewer: false)
    }

    /// Watches a session. Nothing that the viewer does reaches it.
    public func view(_ name: String, sessionId: String) async throws -> TRPStream {
        try need(["session.view", "session.id"])
        return try await open("session.view", ["name": name, "sessionId": sessionId], viewer: true)
    }

    private func json(_ size: TerminalSize) -> Any {
        enabled("attach.ready") ? size.object : size.bytes
    }

    private func open(_ method: String, _ params: [String: Any], viewer: Bool) async throws -> TRPStream {
        let state = lock.withLock {
            opened += 1
            let state = StreamState(id: opened, viewer: viewer) { [outlet] in outlet.send($0) }
            streams[opened] = state
            return state
        }
        do {
            let attachment: RemoteAttachment = try await call(method, params, opening: state)
            // The answer has come, but nobody waits for the stream any more.
            try Task.checkCancellation()
            return TRPStream(state, attachment)
        } catch {
            // Only a refusal says that the server has not opened the stream.
            if !(error is TRPRefusal) { state.leave() }
            _ = lock.withLock { streams.removeValue(forKey: state.id) }
            throw error
        }
    }
}

/// The way to the server. The connection shares it with its streams. None of
/// them holds the connection, so its last reference never goes away inside a
/// stream.
private final class Outlet: @unchecked Sendable {
    private let transmit: @Sendable (Data) -> Void
    private let lock = NSLock()
    private var isShut = false

    init(_ transmit: @escaping @Sendable (Data) -> Void) { self.transmit = transmit }

    func send(_ frames: [TRPFrame]) {
        lock.withLock {
            guard !isShut else { return }
            for frame in frames { transmit(frame.encoded) }
        }
    }

    func shut() { lock.withLock { isShut = true } }
}
