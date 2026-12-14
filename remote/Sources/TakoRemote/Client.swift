// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

public struct RemoteSession: Decodable, Equatable, Identifiable, Sendable {
    public struct Signal: Decodable, Equatable, Sendable {
        public let status: String?
        public let progress: String?
        public let text: String?
        public let notify: Bool?
    }
    public let name: String
    public var id: String { name }
    public let clients: Int
    public let pid: Int
    public let created: UInt64?
    public let cwd: String?
    public let signal: Signal?
}

public struct RemoteHello: Decodable, Sendable {
    public let version: Int
    public let features: [String]?
    public let streams: Int
    public let runtime: Bool
}

public struct RemoteSnapshot: Decodable, Sendable { public let text: String }
public struct RemoteClosure: Decodable, Sendable { public let closed: String }
public struct RemoteAttachment: Decodable, Sendable {
    public let attached: String
    public let signal: RemoteSession.Signal?
}

/// Synchronous client for a connected broker or the two pipes of an SSH
/// process. Keep it off the main thread and serialize calls per connection.
/// For concurrent streams use TRPFrame and TRPDecoder directly.
public final class TRPClient {
    private let input: FileHandle
    private let output: FileHandle
    private var decoder = TRPDecoder()
    private var pending: [TRPFrame] = []
    private var id: UInt64 = 0
    private var channel: UInt32 = 0

    private func nextChannel() throws -> UInt32 {
        guard !attached, channel < .max else { throw TRPError.invalidPayload }
        channel += 1
        return channel
    }
    public private(set) var hello: RemoteHello?
    public private(set) var attached = false

    public init(read: FileHandle, write: FileHandle) throws {
        input = read
        output = write
        let reply: RemoteHello = try request("hello", ["version": 1])
        guard reply.version == 1 else { throw TRPError.incompatibleVersion }
        hello = reply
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
    public func create(_ name: String, argv: [String] = [], cwd: String? = nil) throws -> RemoteSession {
        var p: [String: Any] = ["name":name,"argv":argv]
        p["cwd"] = cwd
        return try request("session.create", p)
    }

    public func attach(_ name: String, size: TerminalSize, identity: RemoteSession? = nil) throws -> RemoteAttachment {
        var p: [String: Any] = ["name":name,"size":size.bytes]
        if let identity {
            guard identity.name == name, let created = identity.created else { throw TRPError.invalidPayload }
            p["identity"] = ["pid":identity.pid,"created":created] as [String:Any]
        }
        let result: RemoteAttachment = try request("session.attach", p, stream: nextChannel())
        attached = true
        return result
    }

    public func run(_ name: String, argv: [String], size: TerminalSize) throws -> RemoteAttachment {
        guard !argv.isEmpty else { throw TRPError.invalidPayload }
        let result: RemoteAttachment = try request("session.run",
            ["name":name,"argv":argv,"size":size.bytes], stream: nextChannel())
        attached = true
        return result
    }

    public func send(_ bytes: Data) throws { try write(.input, bytes) }
    public func resize(_ size: TerminalSize) throws { try write(.resize, Data(size.bytes)) }
    /// Drain through END before the next request.
    public func detach() throws { try write(.end, Data()) }
    public func receive() throws -> TRPFrame {
        guard attached else { throw TRPError.invalidReply }
        let frame = try read()
        guard frame.stream == channel else { throw TRPError.invalidReply }
        if frame.kind == .end { attached = false }
        return frame
    }

    private func write(_ kind: TRPFrame.Kind, _ data: Data) throws {
        guard attached else { throw TRPError.invalidPayload }
        try output.write(contentsOf: TRPFrame(kind, stream: channel, payload: data).encoded)
    }

    private func read() throws -> TRPFrame {
        while pending.isEmpty {
            let chunk = input.availableData
            guard !chunk.isEmpty else { throw TRPError.disconnected }
            pending = try decoder.feed(chunk)
        }
        return pending.removeFirst()
    }

    private struct Reply<T: Decodable>: Decodable {
        struct Failure: Decodable { let code: Int; let message: String }
        let jsonrpc: String
        let id: UInt64
        let result: T?
        let error: Failure?
    }

    private func request<T: Decodable>(_ method: String, _ params: [String:Any],
                                        stream: UInt32 = 0) throws -> T {
        guard !attached else { throw TRPError.invalidPayload }
        id += 1
        let object: [String:Any] = ["jsonrpc":"2.0","method":method,"id":id,"params":params]
        let frame = try TRPFrame(.json, stream: stream, payload: JSONSerialization.data(withJSONObject: object))
        try output.write(contentsOf: frame.encoded)
        let response = try read()
        guard response.kind == .json, response.stream == stream else { throw TRPError.invalidReply }
        let reply = try JSONDecoder().decode(Reply<T>.self, from: response.payload)
        guard reply.jsonrpc == "2.0", reply.id == id else { throw TRPError.invalidReply }
        if let e = reply.error { throw TRPError.remote(e.code, e.message) }
        guard let value = reply.result else { throw TRPError.invalidReply }
        return value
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
