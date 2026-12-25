/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

#if canImport(UIKit)
import UIKit
import XCTest
@testable import TakoCoreUI

/// The host turns to another role or another session, also in the middle of a call.
@MainActor
extension TakoTerminalViewTests {
    /// The program has had its answer from the writer of that moment.
    func testQueriesFromBeforeATakeoverAreNotAnswered() async {
        let query = Data("\u{1b}[6n".utf8)
        for isClassified in [false, true] {
            let (view, delegate) = watching()
            var classified = 0
            if isClassified { view.onClassifiedReplies = { classified += $0.replies.count } }
            var answers: Int { classified + delegate.deviceReplyDataReceived.count }

            view.enqueue(data: query)
            view.isReadOnly = false
            await view.feed(withoutBlocking: Data("x".utf8))
            XCTAssertEqual(answers, 0, "the watcher has answered")

            // The same view for the next session.
            view.enqueue(data: query)
            view.startOver(grid: grid)
            await view.feed(withoutBlocking: Data("x".utf8))
            XCTAssertEqual(answers, 0, "the last session has answered")

            // The role changes while results are handed out, with more to come.
            view.isReadOnly = true
            delegate.onTitleChange = { _ in view.isReadOnly = false }
            for part in [Data("\u{1b}]2;go\u{7}".utf8), query] {
                view.enqueue(data: part)
                view.parserCoordinator.waitForParserQuiescence()
            }
            await view.feed(withoutBlocking: Data("x".utf8))
            XCTAssertFalse(view.isReadOnly)
            XCTAssertEqual(answers, 0, "the watcher has answered late")

            await view.feed(withoutBlocking: query)
            XCTAssertGreaterThan(answers, 0, "nobody answers any more")
        }
    }

    /// More queries than the terminal keeps answers for: the host hears of that
    /// first and turns away, so the answers that are left are for nobody.
    func testAnOverflowOfAnswersCanEndTheRole() {
        let queries = Data(String(repeating: "\u{1b}[6n", count: 300).utf8)
        for change in 0..<3 {
            let (view, delegate) = watching()
            view.isReadOnly = false
            var overflows = 0
            delegate.onOverflow = {
                overflows += 1
                if change == 1 { view.isReadOnly = true }
                if change == 2 { view.startOver(grid: self.grid) }
            }
            view.feed(data: queries)
            XCTAssertEqual(overflows, 1)
            XCTAssertEqual(delegate.deviceReplyDataReceived.isEmpty, change > 0)
        }
    }

    /// A title or a bell of the last session is nothing for the next one.
    func testNothingOfTheLastSessionIsHeardAfterStartingOver() async {
        let (view, delegate) = watching()
        var titles: [String] = []
        delegate.onTitleChange = { titles.append($0) }
        view.enqueue(data: Data("\u{1b}]2;old\u{7}\u{7}".utf8))
        view.startOver(grid: grid)
        await view.feed(withoutBlocking: Data("\u{1b}]2;new\u{7}".utf8))
        XCTAssertEqual(titles, ["new"])
        XCTAssertEqual(delegate.bellCount, 0)
        // Whoever takes over is in the same session.
        view.enqueue(data: Data("\u{1b}]2;same\u{7}".utf8))
        view.isReadOnly = false
        await view.feed(withoutBlocking: Data("x".utf8))
        XCTAssertEqual(titles, ["new", "same"])

        // Text, and a title at which the host turns away: the text is no news then.
        delegate.onTitleChange = { _ in view.startOver(grid: self.grid) }
        var isLate = false
        delegate.onContentChange = { isLate = isLate || view.parserCoordinator.isCutOff(.everything) }
        for part in ["text", "\u{1b}]2;go\u{7}"] {
            view.enqueue(data: Data(part.utf8))
            view.parserCoordinator.waitForParserQuiescence()
        }
        delegate.contentChangeCount = 0
        await view.feed(withoutBlocking: Data("x".utf8))
        XCTAssertGreaterThan(delegate.contentChangeCount, 0)
        XCTAssertFalse(isLate, "the last session has changed for the next one")
    }

    /// The host does something with the last session, and turns to the next one
    /// before that has come to an end: both in the middle of a call.
    func testStartingOverInACallEndsWhatTheCallHasBegun() throws {
        let saved = try TakoCore(cols: 300, rows: 90).checkpointExport(flags: 0, maxBytes: 1 << 20)
        for isFixed in [true, false] {
            for step in 0..<3 {
                let (view, delegate) = watching()
                let grid = isFixed ? grid : nil
                view.fixedGrid = grid
                let size = [view.cols, view.rows]
                view.feed(data: Data("\u{1b}]7501;state=working:id=a\u{1b}\\".utf8))
                XCTAssertGreaterThan(delegate.statusUpdates, 0)
                (delegate.statusUpdates, delegate.resizeCount) = (0, 0)
                delegate.onTitleChange = { _ in
                    if step == 0 { view.notifyProgramStatusInterrupted() }
                    if step == 1 { _ = try? view.importCheckpoint(saved) }
                    if step == 2 { view.startOver(grid: TerminalGridSize(cols: 20, rows: 10)) }
                    view.startOver(grid: grid)
                }
                view.feed(data: Data("\u{1b}]2;go\u{7}".utf8))
                // The reset itself tells that there is no status any more.
                XCTAssertEqual(delegate.statusUpdates, step == 0 ? 1 : 0)
                XCTAssertEqual(delegate.restores, 0)
                XCTAssertEqual(delegate.resizeCount, isFixed ? 0 : 1)
                XCTAssertEqual(view.fixedGrid, grid)
                XCTAssertEqual([view.cols, view.rows], size)
                XCTAssertEqual([Int(view.core.cols()), Int(view.core.rows())], size)
            }
        }
    }

    /// A view that has no size yet, or none for a moment.
    func testStartingOverWithoutASize() throws {
        let view = TakoTerminalView(), delegate = MockTerminalViewDelegate()
        view.delegate = delegate
        // Arrows for an application, and much text before the reset gets its turn.
        view.feed(data: Data("\u{1b}[?1h".utf8))
        view.press(.up)
        XCTAssertEqual(delegate.inputDataReceived, Data("\u{1b}OA".utf8))
        view.enqueue(data: Data(String(repeating: "0123456789", count: 100_000).utf8))
        view.startOver()
        delegate.inputDataReceived = Data()
        view.press(.up)
        XCTAssertEqual(delegate.inputDataReceived, Data("\u{1b}[A".utf8), "a key for the last session")

        let saved = try TakoCore(cols: 300, rows: 90).checkpointExport(flags: 0, maxBytes: 1 << 20)
        view.frame = CGRect(x: 0, y: 0, width: 390, height: 600)
        view.startOver()
        delegate.onTitleChange = { _ in
            _ = try? view.importCheckpoint(saved)
            let bounds = view.bounds
            view.bounds = .zero
            view.startOver()
            view.bounds = bounds
        }
        view.feed(data: Data("\u{1b}]2;go\u{7}".utf8))
        view.layoutIfNeeded()
        view.flushPendingResizeForTesting()
        XCTAssertEqual([Int(view.core.cols()), Int(view.core.rows())], [view.cols, view.rows])
        XCTAssertLessThan(view.cols, 300)
    }

    /// The host hears of the zoom before it hears of the checkpoint.
    func testStartingOverEndsTheNewsOfACheckpoint() throws {
        let saved = try TakoCore(cols: 300, rows: 90).checkpointExport(flags: 0, maxBytes: 1 << 20)
        let (view, delegate) = watching()
        delegate.onZoom = { view in
            delegate.onZoom = nil
            view.startOver(grid: self.grid)
        }
        try view.importCheckpoint(saved)
        XCTAssertNil(delegate.onZoom, "it has not heard of it")
        XCTAssertEqual(delegate.restores, 0)
        XCTAssertEqual(delegate.statusUpdates, 0)
        XCTAssertEqual([view.core.cols(), view.core.rows()], [156, 46])
        // Another role is no other session.
        delegate.onZoom = { $0.isReadOnly = false }
        try view.importCheckpoint(saved)
        XCTAssertEqual(delegate.restores, 1)
        XCTAssertEqual(delegate.statusUpdates, 1)
    }

    func testAHostCanChooseAnotherGridWhenItHearsOfTheZoom() throws {
        let (view, delegate) = watching()
        let other = try XCTUnwrap(TerminalGridSize(cols: 60, rows: 20))
        delegate.onZoom = { view in
            delegate.onZoom = nil
            view.fixedGrid = other
        }
        view.fixedGrid = TerminalGridSize(cols: 300, rows: 90)
        XCTAssertNil(delegate.onZoom, "it has not heard of it")
        XCTAssertEqual(view.fixedGrid, other)
        XCTAssertEqual(view.gridWindow?.grid, other)
        XCTAssertEqual([view.cols, view.rows], [60, 20])
        XCTAssertEqual([view.core.cols(), view.core.rows()], [60, 20])

        let saved = try TakoCore(cols: 300, rows: 90).checkpointExport(flags: 0, maxBytes: 1 << 20)
        delegate.onZoom = { view in
            delegate.onZoom = nil
            view.fixedGrid = other
        }
        try view.importCheckpoint(saved)
        XCTAssertNil(delegate.onZoom, "it has not heard of it")
        XCTAssertEqual([view.cols, view.rows], [60, 20])
        XCTAssertEqual([view.core.cols(), view.core.rows()], [60, 20])
    }
}
#endif
