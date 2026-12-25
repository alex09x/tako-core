// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

/// The server has refused a request of a `TRPConnection`.
public struct TRPRefusal: Error, Equatable, Sendable, LocalizedError {
    /// For people. The text can change.
    public let message: String
    /// For programs. Nil if the client has not offered features in `hello`, or
    /// from a server that does not know them.
    public let details: RemoteRefusal?

    /// The stable identifier, such as "session_busy".
    public var code: String { details?.code ?? "failed" }
    public var errorDescription: String? { message }
}

/// The answer to a request, as it comes.
struct TRPReply<Result: Decodable>: Decodable {
    struct Failure: Decodable {
        let code: Int
        let message: String
        let data: RemoteRefusal?
    }
    let jsonrpc: String
    let id: UInt64
    let result: Result?
    let error: Failure?

    /// The answer in `frame`, if it belongs to the request `id` on `stream`.
    static func read(_ frame: TRPFrame, id: UInt64, stream: UInt32) throws -> Self {
        guard frame.kind == .json, frame.stream == stream else { throw TRPError.invalidReply }
        let reply = try JSONDecoder().decode(Self.self, from: frame.payload)
        guard reply.jsonrpc == "2.0", reply.id == id else { throw TRPError.invalidReply }
        return reply
    }
}
