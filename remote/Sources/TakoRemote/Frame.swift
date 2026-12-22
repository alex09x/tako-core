// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

public enum TRPError: Error, Equatable {
    case invalidHeader, invalidPayload, invalidReply, incompatibleVersion, disconnected
    case remote(Int, String)
}

/// An ordered TRP 1 packet. The payload is deliberately binary.
public struct TRPFrame: Equatable, Sendable {
    public enum Kind: UInt8, Sendable {
        case json, input, output, resize, end
    }
    public let kind: Kind
    public let stream: UInt32
    public let payload: Data
    public static let limit = 1_048_576

    public init(_ kind: Kind, stream: UInt32, payload: Data = Data()) throws {
        guard payload.count <= Self.limit else { throw TRPError.invalidPayload }
        if kind == .input && payload.count > 65536 { throw TRPError.invalidPayload }
        self.kind = kind
        self.stream = stream
        self.payload = payload
    }

    public var encoded: Data {
        var bytes = Data([84, 82, 49, kind.rawValue])
        for value in [stream, UInt32(payload.count)] {
            withUnsafeBytes(of: value.bigEndian) { bytes.append(contentsOf: $0) }
        }
        bytes.append(payload)
        return bytes
    }
}

/// One decoder per connection. Retains at most one partial frame across reads.
public struct TRPDecoder {
    private var pending = Data()
    public init() {}

    public mutating func feed(_ bytes: Data) throws -> [TRPFrame] {
        pending.append(bytes)
        var frames: [TRPFrame] = []
        while pending.count >= 12 {
            let h = Array(pending.prefix(12))
            guard h.prefix(3).elementsEqual([84,82,49]),
                  let kind = TRPFrame.Kind(rawValue: h[3]) else { throw TRPError.invalidHeader }
            let stream = h[4..<8].reduce(UInt32.zero) { ($0 << 8) | UInt32($1) }
            let size = h[8..<12].reduce(0) { ($0 << 8) | Int($1) }
            guard size <= TRPFrame.limit else { throw TRPError.invalidHeader }
            if pending.count < 12 + size { break }
            let payload = Data(pending.dropFirst(12).prefix(size))
            frames.append(try TRPFrame(kind, stream: stream, payload: payload))
            pending.removeFirst(12 + size)
        }
        return frames
    }

    public func finish() throws {
        guard pending.isEmpty else { throw TRPError.disconnected }
    }
}

public struct TerminalSize: Sendable {
    public let bytes: [UInt8]
    /// With names, as a connection with `attach.ready` writes it.
    let object: [String: Int]
    public init(rows: UInt16, columns: UInt16, width: UInt16 = 0, height: UInt16 = 0) throws {
        guard (1...4194304).contains(Int(rows) * Int(columns)) else { throw TRPError.invalidPayload }
        object = ["rows": Int(rows), "columns": Int(columns), "width": Int(width), "height": Int(height)]
        bytes = [rows, columns, width, height].flatMap { [UInt8(truncatingIfNeeded: $0), UInt8($0 >> 8)] }
    }
}
