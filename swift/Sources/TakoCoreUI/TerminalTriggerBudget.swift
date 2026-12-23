/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

#if canImport(AppKit) && !targetEnvironment(macCatalyst)
import Darwin
import Foundation

/// The time of the main thread that trigger highlights may take, and what
/// becomes of a pattern that takes more.
struct TerminalTriggerBudget {
    /// For one update of the visible rows.
    static let update: UInt64 = 8_000_000
    /// For one pattern in one row.
    static let match: UInt64 = 2_000_000
    /// A pattern that is too slow in this many updates in a row is switched
    /// off. One slow update can be an accident: the first match of a process
    /// also loads the colors of the system.
    static let slowUpdates = 3

    /// Nanoseconds.
    let now: () -> UInt64
    private var deadline: UInt64 = 0
    private var slow: Set<UUID> = []
    private var slowInARow: [UUID: Int] = [:]

    /// The time that this thread has had on the CPU: to wait for it is not
    /// the work of a pattern.
    init(now: @escaping () -> UInt64 = { clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) }) {
        self.now = now
    }

    mutating func begin() {
        slow.removeAll()
        deadline = now() + Self.update
    }

    var isSpent: Bool { now() > deadline }

    /// A pattern has looked at a row since `start`.
    mutating func matched(_ id: UUID, since start: UInt64) {
        if now() - start > Self.match {
            slow.insert(id)
        }
    }

    /// Returns the patterns to switch off.
    mutating func end() -> [UUID] {
        slowInARow = slow.reduce(into: [:]) { counts, id in
            counts[id] = slowInARow[id, default: 0] + 1
        }
        return slowInARow.filter { $0.value >= Self.slowUpdates }.map(\.key)
    }
}
#endif
