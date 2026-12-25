// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

/// A message the server sends by itself, on a stream or on the connection.
public enum TRPNotification: Equatable, Sendable {
    /// The restored screen or the missed output is complete; live output
    /// starts at this offset. Input is allowed from here on.
    case ready(offset: UInt64)
    /// The terminal of the session has taken the input up to this offset.
    case accepted(offset: UInt64)
    /// A viewer starts over: reset the terminal and give it this size.
    case restore(rows: Int, columns: Int)
    /// Why the stream is about to end, such as "exited" or "superseded".
    case end(reason: String, code: Int?, signal: Int?)
    case signal(RemoteSession.Signal)
    case metadata(RemoteMetadata.Change)
    /// The connection is about to close.
    case failed(RemoteRefusal)
    /// Something this version does not know, to be ignored.
    case unknown(method: String)

    private struct Head: Decodable { let method: String? }
    private struct Message<T: Decodable>: Decodable { let params: T }
    private struct Offset: Decodable { let offset: String }
    private struct Size: Decodable { let rows: Int; let columns: Int }
    private struct End: Decodable { let reason: String; let code: Int?; let signal: Int? }
    private struct Failure: Decodable { let data: RemoteRefusal }

    /// Nil when the frame is output, a reply or anything else.
    public init?(_ frame: TRPFrame) throws {
        guard frame.kind == .json else { return nil }
        let decoder = JSONDecoder()
        guard let method = try decoder.decode(Head.self, from: frame.payload).method else { return nil }
        func params<T: Decodable>(_ type: T.Type) throws -> T {
            try decoder.decode(Message<T>.self, from: frame.payload).params
        }
        func offset() throws -> UInt64 {
            guard let value = UInt64(try params(Offset.self).offset) else { throw TRPError.invalidReply }
            return value
        }
        switch method {
        case "session.ready": self = .ready(offset: try offset())
        case "session.accepted": self = .accepted(offset: try offset())
        case "session.restore":
            let size = try params(Size.self)
            self = .restore(rows: size.rows, columns: size.columns)
        case "session.end":
            let end = try params(End.self)
            self = .end(reason: end.reason, code: end.code, signal: end.signal)
        case "session.signal": self = .signal(try params(RemoteSession.Signal.self))
        case "metadata.changed": self = .metadata(try params(RemoteMetadata.Change.self))
        case "connection.error": self = .failed(try params(Failure.self).data)
        default: self = .unknown(method: method)
        }
    }
}
