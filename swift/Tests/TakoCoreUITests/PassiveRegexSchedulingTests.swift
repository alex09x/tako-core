/*
 * tako — Passive trigger scheduling tests
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

import XCTest
@testable import TakoCoreUI

#if canImport(AppKit) && !targetEnvironment(macCatalyst)
import AppKit

@MainActor
final class PassiveRegexSchedulingTests: XCTestCase {
    /// To wait for the CPU is not the work of a pattern.
    func testWaitingDoesNotCount() {
        let budget = TerminalTriggerBudget()
        let start = budget.now()
        Thread.sleep(forTimeInterval: 0.2)
        XCTAssertLessThan(budget.now() - start, 100_000_000)
    }

    func testAnUpdateIsOverWhenItsTimeIsSpent() {
        var time: UInt64 = 5
        var budget = TerminalTriggerBudget(now: { time })
        budget.begin()
        time += TerminalTriggerBudget.update
        XCTAssertFalse(budget.isSpent)
        time += 1
        XCTAssertTrue(budget.isSpent)
        budget.begin()
        XCTAssertFalse(budget.isSpent)
    }

    func testOnlyAPatternThatStaysSlowIsSwitchedOff() {
        var time: UInt64 = 5
        var budget = TerminalTriggerBudget(now: { time })
        let (pattern, other) = (UUID(), UUID())
        func update(_ nanoseconds: UInt64...) -> [UUID] {
            budget.begin()
            for (id, work) in nanoseconds.map({ (pattern, $0) }) + [(other, UInt64(1))] {
                let start = budget.now()
                time += work
                budget.matched(id, since: start)
            }
            return budget.end()
        }
        let limit = TerminalTriggerBudget.match
        for _ in 0..<5 {
            XCTAssertEqual(update(limit), [])
        }
        // In two updates, however many of its rows were slow in them.
        XCTAssertEqual(update(limit + 1, limit + 1, limit + 1), [])
        XCTAssertEqual(update(limit + 1, 1), [])
        XCTAssertEqual(update(1), [])
        XCTAssertEqual(update(limit + 1), [])
        XCTAssertEqual(update(limit + 1), [])
        XCTAssertEqual(update(limit + 1), [pattern])
    }

    /// A host can take longer to post a notification than an update may.
    func testTheWorkOfTheHostDoesNotCount() throws {
        let view = TakoTerminalNSView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        view.feed(data: Data("xyz\r\nxyz".utf8))
        let trigger = try XCTUnwrap(TerminalRegexTrigger(pattern: "xyz", action: .both))
        var time: UInt64 = 0
        view.triggerBudget = TerminalTriggerBudget(now: { time })
        var rows: [Int] = []
        view.onTriggerMatched = { _, _, row in
            rows.append(row)
            time += TerminalTriggerBudget.update + 1
        }
        view.regexTriggers = [trigger]
        XCTAssertEqual(rows, [0, 1])
        XCTAssertEqual(view.triggerHighlightsLayer.sublayers?.count, 2)
    }

    func testTheHostCanTakeThePatternsAwayWhenOneMatches() throws {
        let view = TakoTerminalNSView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        view.triggerBudget = TerminalTriggerBudget(now: { 0 })
        view.feed(data: Data("xyz xyz\r\nxyz".utf8))
        let trigger = try XCTUnwrap(TerminalRegexTrigger(pattern: "xyz", action: .both))
        var rows: [Int] = []
        view.onTriggerMatched = { [unowned view] _, _, row in
            rows.append(row)
            view.regexTriggers = []
        }
        view.regexTriggers = [trigger]
        XCTAssertEqual(rows, [0])
        XCTAssertEqual(view.triggerHighlightsLayer.sublayers?.count ?? 0, 0)

        // The host has not been told of the second row yet.
        view.regexTriggers = [trigger]
        XCTAssertEqual(rows, [0, 1])
        view.regexTriggers = [trigger]
        XCTAssertEqual(rows, [0, 1])
        XCTAssertEqual(view.triggerHighlightsLayer.sublayers?.count, 3)
    }

    func testALineWaitsForAHostThatCanBeToldOfIt() throws {
        let view = TakoTerminalNSView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        view.triggerBudget = TerminalTriggerBudget(now: { 0 })
        view.feed(data: Data("xyz\r\nxyz".utf8))
        view.regexTriggers = [try XCTUnwrap(TerminalRegexTrigger(pattern: "xyz", action: .both))]

        // The first host leaves as soon as it is told of a line.
        var rows: [Int] = []
        view.onTriggerMatched = { [unowned view] _, _, row in
            rows.append(row)
            view.onTriggerMatched = nil
        }
        view.updateRegexTriggerHighlights()
        XCTAssertEqual(rows, [0])
        view.updateRegexTriggerHighlights()

        view.onTriggerMatched = { _, _, row in rows.append(row) }
        view.updateRegexTriggerHighlights()
        XCTAssertEqual(rows, [0, 1])
    }

    func testASlowMatchTakesAHighlightAwayOnlyIfItIsNoAccident() throws {
        let view = TakoTerminalNSView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        view.feed(data: Data("xyz".utf8))
        let trigger = try XCTUnwrap(TerminalRegexTrigger(pattern: "xyz"))
        var time: UInt64 = 0
        var work: UInt64 = 0
        view.triggerBudget = TerminalTriggerBudget(now: { time += work; return time })
        func highlights() -> Int { view.triggerHighlightsLayer.sublayers?.count ?? 0 }

        // Every look at the clock takes longer than a match may.
        work = TerminalTriggerBudget.match + 1
        view.regexTriggers = [trigger]
        XCTAssertEqual(highlights(), 1)
        XCTAssertEqual(view.disabledTriggerIDs, [])

        // It was only the first time.
        work = 0
        for _ in 0..<TerminalTriggerBudget.slowUpdates {
            view.updateRegexTriggerHighlights()
        }
        XCTAssertEqual(view.disabledTriggerIDs, [])
        XCTAssertEqual(highlights(), 1)

        work = TerminalTriggerBudget.match + 1
        for _ in 0..<TerminalTriggerBudget.slowUpdates {
            XCTAssertEqual(view.disabledTriggerIDs, [])
            view.updateRegexTriggerHighlights()
        }
        XCTAssertEqual(view.disabledTriggerIDs, [trigger.id])

        // The host sets the patterns again: they start anew.
        view.regexTriggers = [trigger]
        for _ in 1..<TerminalTriggerBudget.slowUpdates {
            XCTAssertEqual(view.disabledTriggerIDs, [])
            XCTAssertEqual(highlights(), 1)
            view.updateRegexTriggerHighlights()
        }
        XCTAssertEqual(view.disabledTriggerIDs, [trigger.id])
        view.updateRegexTriggerHighlights()
        XCTAssertEqual(highlights(), 0)
    }
}
#endif
