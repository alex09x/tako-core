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
    /// How the program ended. One of the two is set.
    public struct Exit: Decodable, Equatable, Sendable {
        public let code: Int?
        public let signal: Int?
    }
    public let name: String
    public var id: String { name }
    public let clients: Int
    public let pid: Int
    public let created: UInt64?
    public let cwd: String?
    public let signal: Signal?
    /// Never reused, unlike the name. Absent for sessions of an older runtime.
    public let sessionId: String?
    public let writer: Bool?
    public let viewers: Int?
    /// Set once the program of a retained session has ended.
    public let exit: Exit?
}

public struct RemoteHello: Decodable, Sendable {
    public struct Limits: Decodable, Sendable {
        /// Input a session holds before the program has read it.
        public let inputWindow: Int?
    }
    public let version: Int
    public let features: [String]?
    public let streams: Int
    /// Whether the server can start sessions. One that says nothing about it can.
    public var runtime: Bool { reported ?? true }
    private let reported: Bool?
    /// The offered features the server turned on. Nil if none were offered.
    public let enabled: [String]?
    public let limits: Limits?

    private enum CodingKeys: String, CodingKey {
        case version, features, streams, enabled, limits
        case reported = "runtime"
    }
}

public struct RemoteSnapshot: Decodable, Sendable { public let text: String }
public struct RemoteClosure: Decodable, Sendable { public let closed: String }

public struct RemoteAttachment: Decodable, Sendable {
    public let attached: String
    public let signal: RemoteSession.Signal?
    /// Whether the stream sends `.ready` and `.end`. Nil without `attach.ready`.
    public let ready: Bool?
    public let sessionId: String?
    /// "full": reset the terminal first. "delta": the output continues it.
    public let restore: String?
    /// Nobody else has written since this client did.
    public let sameWriter: Bool?
    public let rows: Int?
    public let columns: Int?
    public let epoch: String?
    /// The writer's input the program has accepted.
    public let inputOffset: String?
}

/// Why the server refused a request.
public struct RemoteRefusal: Decodable, Equatable, Sendable {
    public struct Current: Decodable, Equatable, Sendable {
        public let key: String
        public let revision: String?
    }
    /// A stable identifier such as "session_busy" or "conflict".
    public let code: String
    public let retriable: Bool
    /// "none", or "unknown" when the change may have happened.
    public let effects: String
    /// With "conflict": the revisions the values have now.
    public let current: [Current]?
    /// With "unsupported_modes": what the program uses and the client's
    /// terminal, as `RemoteAttachOptions.modes` describes it, does not have.
    public let missing: [String]?
}

/// What the client's terminal is, for answers to a program's queries.
public struct RemoteTerminal: Sendable {
    public var name: String?
    /// Colors are "rrggbb".
    public var foreground: String?
    public var background: String?
    public var cursor: String?
    public var dark: Bool?
    public var palette: [UInt8: String] = [:]
    public init() {}

    var object: [String: Any] {
        var o: [String: Any] = [:]
        o["name"] = name
        o["foreground"] = foreground
        o["background"] = background
        o["cursor"] = cursor
        o["dark"] = dark
        if !palette.isEmpty {
            o["palette"] = Dictionary(uniqueKeysWithValues: palette.map { ("\($0.key)", $0.value) })
        }
        return o
    }
}

/// How to attach beyond a name and a size. Each part needs its feature.
public struct RemoteAttachOptions: Sendable {
    /// The place to continue from: the epoch of the last attachment and the
    /// output bytes received since the start of the session. If the terminal
    /// was reset, or has changed its size since the last whole screen, pass
    /// `UInt64.max` and draw the whole screen that comes.
    public struct Resume: Sendable {
        public let epoch: String
        public let outputOffset: UInt64
        public init(epoch: String, outputOffset: UInt64) {
            self.epoch = epoch
            self.outputOffset = outputOffset
        }
    }
    public var sessionId: String?
    public var resume: Resume?
    /// Ends the client that is attached now.
    public var takeover = false
    /// Asks for `.accepted` as the program takes the input.
    public var accepted = false
    /// The session answers terminal queries itself, as this terminal. When
    /// nil the client's own terminal has to answer them.
    public var answerAs: RemoteTerminal?
    /// Seconds of silence after which the server ends the stream. Send
    /// `ping()` more often than that.
    public var lease: Int?
    /// The modes the client's terminal has. The server then refuses to attach
    /// it to a program that uses another one. Nil attaches in any case.
    public var modes: [String]?
    /// Everything `modes` can name; a terminal built on TakoCore has it all.
    public static let allModes = ["kitty-keyboard", "modify-other-keys", "sgr-mouse", "bracketed-paste"]
    public init() {}

    var needs: [String] {
        var features: [String] = []
        if sessionId != nil { features.append("session.id") }
        if resume != nil || accepted { features.append("attach.resume") }
        if takeover { features.append("attach.takeover") }
        if answerAs != nil { features.append("terminal.replies") }
        if lease != nil { features.append("attach.lease") }
        if modes != nil { features.append("terminal.modes") }
        return features
    }

    var object: [String: Any] {
        var o: [String: Any] = [:]
        o["sessionId"] = sessionId
        if let resume {
            o["resume"] = ["epoch": resume.epoch, "outputOffset": String(resume.outputOffset)]
        }
        if takeover { o["takeover"] = true }
        if accepted { o["accepted"] = true }
        if let answerAs {
            o["replies"] = "session"
            o["terminal"] = answerAs.object
        }
        o["lease"] = lease
        o["modes"] = modes
        return o
    }
}
