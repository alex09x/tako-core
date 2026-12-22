// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

import Foundation

/// Named values kept with a session or with the server (`metadata.v1`).
public enum RemoteMetadata {
    public enum Scope: Equatable, Sendable {
        case server
        case session(name: String, id: String)

        var object: Any {
            switch self {
            case .server: return "server"
            case let .session(name, id): return ["name": name, "sessionId": id]
            }
        }
    }

    public struct Entry: Decodable, Equatable, Sendable {
        /// `domain/name`, in lower case.
        public let key: String
        public let revision: String
        public let type: String?
        /// Absent in lists and changes.
        public let value: Data?
        public let deleted: Bool?
    }

    public struct Page: Decodable, Sendable {
        public let revision: String
        public let entries: [Entry]
        /// Pass as `after` for the rest. Nil on the last page.
        public let next: String?
    }

    public struct Watch: Decodable, Sendable {
        public let watch: UInt64
        public let revision: String
        public let changes: [Entry]
    }

    public struct Change: Decodable, Equatable, Sendable {
        public let watch: UInt64
        public let revision: String?
        public let changes: [Entry]?
        /// The watch is over: read the values again.
        public let error: RemoteRefusal?
    }

    /// One write. `base` is the revision it replaces, nil to create.
    public enum Edit: Sendable {
        case set(key: String, value: Data, type: String, base: String?)
        case delete(key: String, base: String)

        var object: [String: Any] {
            switch self {
            case let .set(key, value, type, base):
                return ["key": key, "value": value.base64EncodedString(), "type": type,
                        "base": base.map { $0 as Any } ?? NSNull()]
            case let .delete(key, base):
                return ["key": key, "base": base, "delete": true]
            }
        }
    }
}

extension TRPClient {
    private func ask<T: Decodable>(_ method: String, _ params: [String: Any]) throws -> T {
        try need(["metadata.v1"])
        return try request(method, params)
    }

    /// The page's `revision` is the one to watch from.
    public func metadata(_ scope: RemoteMetadata.Scope, keys: [String]) throws -> RemoteMetadata.Page {
        try ask("metadata.get", ["scope": scope.object, "keys": keys])
    }

    public func listMetadata(_ scope: RemoteMetadata.Scope, prefix: String = "",
                             after: String? = nil) throws -> RemoteMetadata.Page {
        var p: [String: Any] = ["scope": scope.object, "prefix": prefix]
        p["after"] = after
        return try ask("metadata.list", p)
    }

    private struct Applied: Decodable { let revision: String }

    /// All of the edits or none. Returns the revision they have. On a
    /// conflict `refusal` says what the values are now.
    @discardableResult
    public func applyMetadata(_ scope: RemoteMetadata.Scope,
                              _ edits: [RemoteMetadata.Edit]) throws -> String {
        let p: [String: Any] = ["scope": scope.object, "changes": edits.map(\.object)]
        let result: Applied = try ask("metadata.apply", p)
        return result.revision
    }

    /// Reports every change after `since` as a `.metadata` notification.
    public func watchMetadata(_ scope: RemoteMetadata.Scope, prefix: String = "",
                              since: String) throws -> RemoteMetadata.Watch {
        try ask("metadata.watch", ["scope": scope.object, "prefix": prefix, "since": since])
    }

    private struct Stopped: Decodable { let stopped: UInt64 }

    public func unwatchMetadata(_ watch: UInt64) throws {
        let _: Stopped = try ask("metadata.unwatch", ["watch": watch])
    }
}
