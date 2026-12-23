// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

/// Synchronous client for a connected broker or the two pipes of an SSH
/// process. Keep it off the main thread and serialize calls per connection.
/// For concurrent streams use TRPFrame and TRPDecoder directly.
public final class TRPClient {
    /// Everything a client may ask a newer server to turn on.
    public static let features = [
        "attach.ready", "attach.resume", "attach.takeover", "attach.lease", "terminal.replies", "terminal.modes",
        "session.id", "session.view", "session.retain", "metadata.v1",
    ]

    private let input: FileHandle
    private let output: FileHandle
    private var decoder = TRPDecoder()
    private var pending: [TRPFrame] = []
    /// Notifications that arrived while a reply was awaited.
    private var notices: [TRPFrame] = []
    private var id: UInt64 = 0
    private var channel: UInt32 = 0

    private func nextChannel() throws -> UInt32 {
        guard !attached, channel < .max else { throw TRPError.invalidPayload }
        channel += 1
        return channel
    }
    public private(set) var hello: RemoteHello?
    public private(set) var attached = false
    /// Details of the last request the server refused.
    public private(set) var refusal: RemoteRefusal?

    /// Without `features` the exchange is the original TRP 1. With some,
    /// `hello?.enabled` tells which of them the server turned on.
    public init(read: FileHandle, write: FileHandle, features: [String] = []) throws {
        input = read
        output = write
        var offer: [String: Any] = ["version": 1]
        if !features.isEmpty { offer["features"] = features }
        let reply: RemoteHello = try request("hello", offer)
        guard reply.version == 1 else { throw TRPError.incompatibleVersion }
        hello = reply
    }

    public func enabled(_ feature: String) -> Bool { hello?.enabled?.contains(feature) == true }

    /// Refuses here what the server did not turn on. An older one ignores
    /// parameters it does not know: a close checked by id would then close
    /// whatever has the name now.
    func need(_ features: [String]) throws {
        guard let missing = features.first(where: { !enabled($0) }) else { return }
        refusal = RemoteRefusal(code: "not_enabled", retriable: false, effects: "none", current: nil,
                                missing: nil)
        throw TRPError.remote(-32000, "\(missing) was not enabled in hello")
    }

    public struct LayoutRecord<Document: Decodable>: Decodable {
        public let revision: UInt64
        public let layout: Document?
    }

    private struct LayoutWrite: Decodable { let revision: UInt64 }

    public func layout<Document: Decodable>(as type: Document.Type) throws -> LayoutRecord<Document> {
        try request("layout.get", [:])
    }

    public func setLayout<Document: Encodable>(_ document: Document, base: UInt64) throws -> UInt64 {
        let object = try JSONSerialization.jsonObject(with: JSONEncoder().encode(document))
        let response: LayoutWrite = try request("layout.set", ["layout": object, "base": base])
        return response.revision
    }

    public func list() throws -> [RemoteSession] { try request("session.list", [:]) }

    private struct CloseResult: Decodable { let closed: Int }

    public func closeAll(confirmed sessions: [RemoteSession]) throws -> Int {
        guard hello?.features?.contains("session.closeAll") == true, !sessions.isEmpty else {
            throw TRPError.invalidPayload
        }
        let rows = try sessions.map { row -> [String: Any] in
            guard let created = row.created else { throw TRPError.invalidPayload }
            return ["name": row.name, "pid": row.pid, "created": created]
        }
        let result: CloseResult = try request("session.closeAll", ["sessions": rows])
        return result.closed
    }
    public func info(_ name: String) throws -> RemoteSession { try request("session.info", ["name":name]) }
    public func snapshot(_ name: String) throws -> RemoteSnapshot { try request("session.snapshot", ["name":name]) }
    public func close(_ name: String) throws -> RemoteClosure { try request("session.close", ["name":name]) }
    /// Closes only the session with this id, never one that took its name.
    public func close(_ name: String, sessionId: String) throws -> RemoteClosure {
        try need(["session.id"])
        return try request("session.close", ["name": name, "sessionId": sessionId])
    }
    /// `graphemeClusters` is false for a terminal that does not join characters
    /// to grapheme clusters by default.
    public func create(_ name: String, argv: [String] = [], cwd: String? = nil,
                       graphemeClusters: Bool = true) throws -> RemoteSession {
        var p: [String: Any] = ["name":name,"argv":argv]
        p["cwd"] = cwd
        if !graphemeClusters { p["graphemeClusters"] = false }
        return try request("session.create", p)
    }

    public func attach(_ name: String, size: TerminalSize, identity: RemoteSession? = nil) throws -> RemoteAttachment {
        var p: [String: Any] = ["name":name,"size":json(size)]
        if let identity {
            guard identity.name == name, let created = identity.created else { throw TRPError.invalidPayload }
            p["identity"] = ["pid":identity.pid,"created":created] as [String:Any]
        }
        return try open("session.attach", p)
    }

    /// Attaches with the extensions of a connection that enabled them.
    public func attach(_ name: String, size: TerminalSize,
                       options: RemoteAttachOptions) throws -> RemoteAttachment {
        try need(options.needs)
        let p: [String: Any] = ["name": name, "size": json(size)]
        return try open("session.attach", p.merging(options.object) { mine, _ in mine })
    }

    /// Watches a session. Nothing can be sent but `detach()` and `ping()`.
    public func view(_ name: String, sessionId: String) throws -> RemoteAttachment {
        try need(["session.view", "session.id"])
        return try open("session.view", ["name": name, "sessionId": sessionId])
    }

    public func run(_ name: String, argv: [String], size: TerminalSize,
                    graphemeClusters: Bool = true) throws -> RemoteAttachment {
        guard !argv.isEmpty else { throw TRPError.invalidPayload }
        var p: [String: Any] = ["name":name,"argv":argv,"size":json(size)]
        if !graphemeClusters { p["graphemeClusters"] = false }
        return try open("session.run", p)
    }

    private func json(_ size: TerminalSize) -> Any {
        hello?.enabled?.contains("attach.ready") == true ? size.object : size.bytes
    }

    private func open(_ method: String, _ params: [String: Any]) throws -> RemoteAttachment {
        let result: RemoteAttachment = try request(method, params, stream: nextChannel())
        attached = true
        return result
    }

    public func send(_ bytes: Data) throws { try write(.input, bytes) }
    public func resize(_ size: TerminalSize) throws { try write(.resize, Data(size.bytes)) }
    /// Drain through END before the next request.
    public func detach() throws { try write(.end, Data()) }

    /// Changes what the session answers queries with. The reply comes as a
    /// frame `receive()` returns.
    public func describe(_ terminal: RemoteTerminal) throws {
        guard attached else { throw TRPError.invalidPayload }
        try need(["terminal.replies"])
        _ = try post("session.terminal", ["terminal": terminal.object], stream: channel)
    }

    /// Tells the server the client is there. The reply comes as a frame
    /// `receive()` returns.
    public func ping() throws { _ = try post("connection.ping", [:], stream: 0) }

    /// The next frame of the open stream, or a message for the connection
    /// (stream 0). `TRPNotification(frame)` decodes what is not output.
    public func receive() throws -> TRPFrame {
        guard attached else { throw TRPError.invalidReply }
        if !notices.isEmpty { return notices.removeFirst() }
        let frame = try read()
        guard frame.stream == channel || (frame.stream == 0 && frame.kind == .json) else {
            throw TRPError.invalidReply
        }
        if frame.kind == .end { attached = false }
        return frame
    }

    /// The same, or nil when nothing has come for `timeout` seconds: with a
    /// lease `ping()` has to go out while the program prints nothing.
    public func receive(timeout: TimeInterval) throws -> TRPFrame? {
        guard attached else { throw TRPError.invalidReply }
        let until = Date(timeIntervalSinceNow: timeout)
        while notices.isEmpty && pending.isEmpty {
            var descriptor = pollfd(fd: input.fileDescriptor, events: Int16(POLLIN), revents: 0)
            let left = max(0, min(until.timeIntervalSinceNow, 3600))
            let ready = poll(&descriptor, 1, Int32((left * 1000).rounded(.up)))
            if ready > 0 {
                try fill()
            } else if ready == 0 || errno != EINTR {
                return nil
            }
        }
        return try receive()
    }

    /// Waits for a notification while no stream is open.
    public func receiveNotification() throws -> TRPNotification {
        guard !attached else { throw TRPError.invalidPayload }
        while true {
            let frame = try notices.isEmpty ? read() : notices.removeFirst()
            if let notification = try TRPNotification(frame) { return notification }
        }
    }

    private func write(_ kind: TRPFrame.Kind, _ data: Data) throws {
        guard attached else { throw TRPError.invalidPayload }
        try output.write(contentsOf: TRPFrame(kind, stream: channel, payload: data).encoded)
    }

    private func read() throws -> TRPFrame {
        while pending.isEmpty { try fill() }
        return pending.removeFirst()
    }

    private func fill() throws {
        let chunk = input.availableData
        guard !chunk.isEmpty else { throw TRPError.disconnected }
        pending = try decoder.feed(chunk)
    }

    private struct Head: Decodable { let id: UInt64?; let method: String? }
    private struct Reply<T: Decodable>: Decodable {
        struct Failure: Decodable { let code: Int; let message: String; let data: RemoteRefusal? }
        let jsonrpc: String
        let id: UInt64
        let result: T?
        let error: Failure?
    }

    private func post(_ method: String, _ params: [String: Any], stream: UInt32) throws -> UInt64 {
        id += 1
        let object: [String:Any] = ["jsonrpc":"2.0","method":method,"id":id,"params":params]
        let frame = try TRPFrame(.json, stream: stream, payload: JSONSerialization.data(withJSONObject: object))
        try output.write(contentsOf: frame.encoded)
        return id
    }

    func request<T: Decodable>(_ method: String, _ params: [String:Any],
                               stream: UInt32 = 0) throws -> T {
        guard !attached else { throw TRPError.invalidPayload }
        refusal = nil
        let id = try post(method, params, stream: stream)
        let decoder = JSONDecoder()
        while true {
            let response = try read()
            guard response.kind == .json else { throw TRPError.invalidReply }
            let head = try decoder.decode(Head.self, from: response.payload)
            // The answer to a request sent while the last stream was open.
            if let old = head.id, old < id { continue }
            guard response.stream == stream || response.stream == 0 else {
                throw TRPError.invalidReply
            }
            if head.id == nil, head.method != nil {
                notices.append(response)
                continue
            }
            guard response.stream == stream else { throw TRPError.invalidReply }
            let reply = try decoder.decode(Reply<T>.self, from: response.payload)
            guard reply.jsonrpc == "2.0", reply.id == id else { throw TRPError.invalidReply }
            if let e = reply.error {
                refusal = e.data
                throw TRPError.remote(e.code, e.message)
            }
            guard let value = reply.result else { throw TRPError.invalidReply }
            return value
        }
    }
}

/// The CLI owns SSH configuration, host key checking and connection sharing.
public enum RemoteCLI {
    public static func listArguments(host: String) -> [String] {
        ["--share-ssh", "--json", "remote", "list", host]
    }
    public static func sessions(from output: Data) throws -> [RemoteSession] {
        struct Response: Decodable { let result: [RemoteSession] }
        return try JSONDecoder().decode(Response.self, from: output).result
    }
}
