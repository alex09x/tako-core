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
import Metal
import UIKit
import XCTest
@testable import TakoCoreUI

/// The history moves with the finger, by pixels.
@MainActor
extension TakoTerminalViewTests {
    /// A terminal of its own size with `lines` in the history, every row different.
    private func scrolled(lines: Int = 100, height: CGFloat = 606) -> (TakoTerminalView, MockTerminalViewDelegate) {
        let view = TakoTerminalView(frame: CGRect(x: 0, y: 0, width: 390, height: height))
        let delegate = MockTerminalViewDelegate()
        view.delegate = delegate
        view.layoutIfNeeded()
        view.flushPendingResizeForTesting()
        fill(view, lines: lines + view.rows)
        return (view, delegate)
    }

    private func fill(_ view: TakoTerminalView, lines: Int) {
        let text = (1...lines).map { row in
            "\u{1b}[4\(row % 7 + 1)m\u{1b}[3\((row + 3) % 7 + 1)mrow \(row) " + String(repeating: "\(row % 10)", count: 20) + "\u{1b}[m"
        }
        view.feed(data: Data((("\u{1b}[?25l") + text.joined(separator: "\r\n")).utf8))
    }

    /// Moves a finger by rows, down to older lines.
    private func drag(_ view: TakoTerminalView, _ rows: CGFloat, steps: Int = 1) {
        let finger = MockPanGestureRecognizer()
        finger.setMockLocation(CGPoint(x: 100, y: 100))
        finger.state = .began
        view.handlePan(finger)
        finger.state = .changed
        for _ in 0..<steps {
            finger.setTranslation(CGPoint(x: 0, y: rows * view.renderer.metrics.cellHeight / CGFloat(steps)), in: view)
            view.handlePan(finger)
        }
        finger.state = .ended
        view.handlePan(finger)
    }

    func testTheHistoryFollowsTheFinger() {
        let (view, delegate) = scrolled()
        XCTAssertEqual(view.presentedScrollRows, 0)
        drag(view, 0.25)
        XCTAssertEqual(view.presentedScrollRows, 0.25, accuracy: 0.001)
        XCTAssertEqual(view.viewportOffset, 1)
        // The next touch goes on from there, in as many steps as it likes.
        drag(view, 7.5, steps: 31)
        XCTAssertEqual(view.presentedScrollRows, 7.75, accuracy: 0.001)
        drag(view, -7.5, steps: 7)
        drag(view, 100.25, steps: 400)
        XCTAssertEqual(view.presentedScrollRows, CGFloat(view.scrollbackLength), "beyond the oldest line")
        XCTAssertEqual(view.scrollPosition, 0)
        drag(view, -200)
        XCTAssertEqual(view.presentedScrollRows, 0)
        XCTAssertEqual(view.viewportOffset, 0)
        XCTAssertEqual(view.scrollPosition, 1)
        XCTAssertTrue(delegate.inputDataReceived.isEmpty)
        // The host hears of every part of a row that shows.
        delegate.scrollPositions = []
        drag(view, 1, steps: 4)
        XCTAssertEqual(delegate.scrollPositions.count, 4)
        XCTAssertEqual(delegate.scrollPositions.last ?? 0, 1 - 1 / Double(view.scrollbackLength), accuracy: 1e-9)
    }

    /// A part of a row is next to nothing of a long history, but the host has to know
    /// whether the live screen is there.
    func testTheHostHearsOfBothEndsOfALongHistory() {
        let (view, delegate) = scrolled(lines: 6000)
        let oldest = CGFloat(view.scrollbackLength)
        for (place, isEnd) in [(0.4, false), (0, true), (oldest, true), (oldest - 0.4, false), (oldest, true)] {
            delegate.scrollPositions = []
            view.presentedScrollRows = place
            XCTAssertEqual(delegate.scrollPositions, [view.scrollPosition], "at \(place)")
            XCTAssertEqual([0, 1].contains(view.scrollPosition), isEnd, "at \(place)")
        }
        // On the way small steps add up.
        view.presentedScrollRows = 3000
        delegate.scrollPositions = []
        for _ in 0..<20 { view.presentedScrollRows += 0.125 }
        XCTAssertEqual(delegate.scrollPositions.count, 4)
    }

    func testAHostCanGoToAPlaceInTheHistory() {
        let (view, _) = scrolled()
        view.presentedScrollRows = 12.5
        XCTAssertEqual(view.presentedScrollRows, 12.5)
        XCTAssertEqual(view.viewportOffset, 13)
        view.presentedScrollRows = 1000
        XCTAssertEqual(view.presentedScrollRows, CGFloat(view.scrollbackLength))
        // What goes by rows ends on a row.
        for step in [{ view.scrollViewportUp() }, { view.scrollViewportDown() }, { view.scrollToOffset(9) },
                     { view.scrollPosition = 0.5 }, { view.scrollViewportToBottom() }] {
            view.presentedScrollRows = 20.3
            step()
            XCTAssertEqual(view.presentedScrollRows, CGFloat(view.viewportOffset))
        }
        XCTAssertEqual(view.viewportOffset, 0)
        view.presentedScrollRows = 20.3
        view.insertText("x")
        XCTAssertEqual(view.presentedScrollRows, 0, "whoever types sees the live screen")
    }

    /// Output does not move what somebody reads, and an end of the history does.
    func testOutputKeepsThePlace() {
        let (view, _) = scrolled()
        view.presentedScrollRows = 10.4
        let first = view.plainText(startRow: 0, maxRows: 1)
        view.feed(data: Data("\r\nnew\r\nlines\r\nhere".utf8))
        XCTAssertEqual(view.presentedScrollRows, 13.4, accuracy: 0.001)
        XCTAssertEqual(view.plainText(startRow: 0, maxRows: 1), first)
        view.feed(data: Data("\u{1b}[3J".utf8))
        XCTAssertEqual(view.presentedScrollRows, 0)
        fill(view, lines: 80)
        XCTAssertEqual(view.presentedScrollRows, 0)
        drag(view, 0.5)
        XCTAssertEqual(view.presentedScrollRows, 0.5, accuracy: 0.001)
    }

    /// Without steps of a row: every picture is a little further than the last.
    func testTheHistoryCoastsByPixels() {
        TakoTerminalView.allowOffscreenKineticStepForTesting = true
        defer { TakoTerminalView.allowOffscreenKineticStepForTesting = false }
        let (view, _) = scrolled(lines: 400)
        view.startKineticScroll(initialVelocityY: 2000, location: .zero)
        var expected = TerminalKineticDeceleration(initialVelocity: 2000)
        var place: CGFloat = 0, way = 0.0, parts = 0
        while view.isKineticScrolling {
            XCTAssertTrue(view.stepKineticScroll(deltaTime: 1.0 / 120))
            way += expected.advance(deltaTime: 1.0 / 120)
            XCTAssertGreaterThan(view.presentedScrollRows, place)
            place = view.presentedScrollRows
            XCTAssertEqual(place * view.renderer.metrics.cellHeight, way, accuracy: 0.01)
            if place != place.rounded() { parts += 1 }
        }
        XCTAssertGreaterThan(place, 40)
        XCTAssertGreaterThan(parts, 100)
    }

    /// The picture between two rows is the one of the row, moved by that part. The
    /// selection is on its text, also on the last row, which shows only partly.
    func testThePictureMovesByPixels() throws {
        try useShaders()
        for isSelected in [false, true] {
            let (view, _) = scrolled()
            view.presentedScrollRows = 12
            if isSelected {
                view.core.startSelection(row: 5, col: 3, mode: .linear)
                view.core.extendSelection(row: UInt32(view.rows) + 6, col: 8)
            }
            let base = try picture(of: view)
            let scale = view.metalContentScale
            let row = Int((view.renderer.metrics.cellHeight * scale).rounded()), size = base.width * 4
            for part in [0.25, 0.5, 0.9] {
                // Newer lines come from below, so the picture goes up.
                view.presentedScrollRows = 12 - CGFloat(part)
                let moved = try picture(of: view)
                let shift = Int((CGFloat(part) * CGFloat(row)).rounded())
                let height = moved.pixels.count / size
                var different = 0
                for y in 0..<(height - shift)
                where !moved.pixels[(y * size)..<((y + 1) * size)].elementsEqual(base.pixels[((y + shift) * size)..<((y + shift + 1) * size)]) {
                    different += 1
                }
                XCTAssertEqual(different, 0, "rows of pixels that differ at \(part), selected: \(isSelected)")
                // Below that the next line is in the picture, to its edge.
                view.presentedScrollRows = 11
                let next = try picture(of: view)
                let rest = row - shift
                let below = (height - shift)..<height
                let same = below.allSatisfy { y in
                    y - rest < 0 || moved.pixels[(y * size)..<((y + 1) * size)]
                        .elementsEqual(next.pixels[((y - rest) * size)..<((y - rest + 1) * size)])
                }
                XCTAssertTrue(same, "the lower edge at \(part), selected: \(isSelected)")
            }
        }
    }

    /// A grid of 60 by `rows` in a view with room for more, and `lines` of text.
    private func short(rows: Int, lines: Int) throws -> (TakoTerminalView, MockTerminalViewDelegate) {
        let (view, delegate) = watching()
        view.startOver(grid: try XCTUnwrap(TerminalGridSize(cols: 60, rows: rows)))
        fill(view, lines: lines)
        return (view, delegate)
    }

    /// The room above a short grid shows what a higher terminal would.
    func testTheHistoryIsAboveAShortGrid() throws {
        try useShaders()
        let (view, _) = try short(rows: 12, lines: 80)
        let above = view.rowsAbove
        XCTAssertEqual(above, Int(600 / view.renderer.metrics.cellHeight) - 12)
        XCTAssertGreaterThan(above, 8)
        XCTAssertEqual([view.core.cols(), view.core.rows()], [60, 12], "the host's size")
        let (higher, _) = try short(rows: 12 + above, lines: 80)
        XCTAssertEqual(higher.rowsAbove, 0)
        XCTAssertEqual(higher.renderer.metrics.cellHeight, view.renderer.metrics.cellHeight)
        for place in [0, 3, 3.3, 7.99] {
            for one in [view, higher] { one.presentedScrollRows = CGFloat(place) }
            for one in [view, higher] {
                one.core.startSelectionAbove(rowsAbove: UInt32(one.rowsAbove), row: 2, col: 3, mode: .linear)
                one.core.extendSelectionAbove(rowsAbove: UInt32(one.rowsAbove), row: UInt32(above) + 4, col: 9)
            }
            XCTAssertEqual(view.selectedText, higher.selectedText)
            XCTAssertEqual(try picture(of: view).pixels, try picture(of: higher).pixels, "at \(place)")
        }
        // The oldest line is at the top of the view, and no further down.
        for one in [view, higher] { one.scrollPosition = 0 }
        XCTAssertEqual(view.presentedScrollRows, CGFloat(80 - 12 - above))
        XCTAssertEqual(view.scrollPosition, 0)
        XCTAssertEqual(try picture(of: view).pixels, try picture(of: higher).pixels)
        view.scrollViewportUp(lines: 5)
        XCTAssertEqual(view.presentedScrollRows, CGFloat(80 - 12 - above))
        view.scrollToOffset(1000)
        XCTAssertEqual(view.viewportOffset, 80 - 12 - above)
    }

    func testTheRoomFillsWithTheHistory() throws {
        let (view, _) = try short(rows: 12, lines: 12)
        XCTAssertEqual(view.rowsAbove, 0)
        view.feed(data: Data("\r\n1\r\n2\r\n3".utf8))
        XCTAssertEqual(view.rowsAbove, 3)
        drag(view, 2)
        XCTAssertEqual(view.presentedScrollRows, 0, "all of it is visible")
        XCTAssertEqual(view.scrollPosition, 1)
        // A program with a screen of its own has no history.
        view.feed(data: Data("\u{1b}[?1049h".utf8))
        XCTAssertEqual(view.rowsAbove, 0)
        view.feed(data: Data("\u{1b}[?1049l".utf8))
        XCTAssertEqual(view.rowsAbove, 3)
        // A view that has the size of its own terminal leaves no room.
        view.isReadOnly = false
        view.fixedGrid = nil
        XCTAssertEqual(view.rowsAbove, 0)
    }

    /// At the oldest line more room, or less history, brings newer lines into the view.
    func testTheOldestLineStaysAtTheTopOfTheView() throws {
        let (view, delegate) = try short(rows: 12, lines: 80)
        for change in 0..<5 {
            view.scrollPosition = 0
            XCTAssertEqual(view.presentedScrollRows, CGFloat(view.hiddenRows))
            let before = view.hiddenRows
            switch change {
            case 0, 1:
                // At the upper edge the line stays where it is without a movement.
                view.beginPinch(at: CGPoint(x: 10, y: change * 10))
                view.pinchText(by: 0.93, isLast: true)
                view.endPinch()
            case 2:
                view.frame.size.height += 60
                view.layoutIfNeeded()
            case 3:
                view.gridFit = .wholeWidth
            default:
                view.core.setScrollbackLimit(lines: 60)
                view.feed(data: Data("x".utf8))
            }
            XCTAssertLessThan(view.hiddenRows, before, "change \(change)")
            XCTAssertEqual(view.presentedScrollRows, CGFloat(view.hiddenRows), "change \(change)")
            XCTAssertEqual(view.scrollPosition, 0)
            XCTAssertEqual(view.rowsAbove, view.scrollbackLength - view.viewportOffset)
            XCTAssertGreaterThanOrEqual(delegate.scrollPositions.min() ?? 0, 0)
        }
    }

    /// The first line of the picture, which can be above the grid.
    private func topLine(_ view: TakoTerminalView) -> String {
        view.core.startSelectionAbove(rowsAbove: UInt32(view.rowsAbove), row: 0, col: 0, mode: .linear)
        view.core.extendSelectionAbove(rowsAbove: UInt32(view.rowsAbove), row: 0, col: 8)
        defer { view.core.clearSelection() }
        return view.selectedText ?? ""
    }

    /// A full history keeps what somebody reads, as long as they read it.
    func testTheLinesOfAReaderStayWhereverTheHostGoes() throws {
        for isShort in [false, true] {
            for step in 0..<4 {
                let (view, _) = isShort ? try short(rows: 12, lines: 200) : scrolled(lines: 200)
                view.core.setScrollbackLimit(lines: 100)
                view.scrollPosition = 0
                // The room above the grid is part of the picture.
                _ = view.currentRenderFrame()
                let first = topLine(view), place = view.presentedScrollRows
                XCTAssertTrue(first.hasPrefix("row "), first)
                view.feed(data: Data((1...20).map { "\r\nnew \($0)" }.joined().utf8))
                XCTAssertEqual(topLine(view), first, "short: \(isShort)")
                XCTAssertEqual(view.presentedScrollRows, place + 20)
                switch step {
                case 0: view.scrollPosition = 0
                case 1: view.scrollToOffset(1000)
                case 2:
                    view.scrollPosition = 0.5
                    view.scrollToOffset(1000)
                default:
                    view.presentedScrollRows = 1.5
                    view.presentedScrollRows = 1000
                }
                XCTAssertEqual(view.scrollbackLength, 120, "short: \(isShort), step \(step)")
                XCTAssertEqual(topLine(view), first, "short: \(isShort), step \(step)")
                // Whoever goes back to the live screen has read it.
                view.scrollToOffset(0)
                XCTAssertEqual(view.scrollbackLength, 100)
            }
        }
    }

    /// Saved at the oldest line by a terminal without room above it.
    func testACheckpointOfTheOldestLineFitsTheView() throws {
        let (view, delegate) = try short(rows: 12, lines: 90)
        view.gridFit = .wholeWidth
        XCTAssertGreaterThan(view.rowsAbove, 8)
        delegate.scrollPositions = []
        // The same size, one with smaller text and more room, and back again.
        for (count, cols) in [60, 80, 60].enumerated() {
            let saved = TakoCore(cols: UInt32(cols), rows: 12)
            saved.feed(bytes: Data((1...72).map { "saved \($0)" }.joined(separator: "\r\n").utf8))
            saved.scrollViewportUp(lines: 1000)
            XCTAssertEqual(saved.viewportOffset(), 60)
            try view.importCheckpoint(try saved.checkpointExport(flags: 0, maxBytes: 1 << 20))
            XCTAssertEqual(view.scrollbackLength, 60)
            XCTAssertEqual(view.presentedScrollRows, CGFloat(view.hiddenRows), "\(cols) columns")
            XCTAssertEqual(view.scrollPosition, 0)
            XCTAssertEqual(view.rowsAbove, 60 - view.viewportOffset)
            XCTAssertEqual(topLine(view), "saved 1")
            // The host hears of the checkpoint. A place it hears of only if the size
            // is another one, and that is the place there is.
            XCTAssertEqual(delegate.restores, count + 1)
            XCTAssertEqual(delegate.scrollPositions, count == 0 ? [] : [0])
            view.scrollViewportToBottom()
            view.notifyScrollPositionIfChanged()
            delegate.scrollPositions = []
        }
    }

    /// A host can also scroll the engine, as to a prompt, which knows of no room.
    func testAHostCanScrollTheEngineItself() throws {
        let (view, delegate) = try short(rows: 12, lines: 80)
        view.core.scrollViewportUp(lines: 1000)
        XCTAssertGreaterThan(view.viewportOffset, view.hiddenRows)
        XCTAssertEqual(view.scrollPosition, 0)
        view.feed(data: Data("x".utf8))
        XCTAssertEqual(view.presentedScrollRows, CGFloat(view.hiddenRows))
        XCTAssertEqual(delegate.scrollPositions.last, 0)
        view.presentedScrollRows = 7.5
        view.scrollViewportToBottom()
        view.core.scrollViewportUp(lines: 3)
        XCTAssertEqual(view.presentedScrollRows, 3, "a part of a row from before")
    }

    /// The history is longer or shorter than before, although nobody has scrolled.
    func testTheHostHearsOfThePlaceWhenTheViewChanges() throws {
        for change in 0..<6 {
            let (view, delegate) = try short(rows: 12, lines: 150)
            view.isReadOnly = false
            view.gridFit = change == 2 ? .wholeWidth : .custom
            if change > 3 {
                view.fixedGrid = nil
                view.flushPendingResizeForTesting()
            }
            view.scrollToOffset(20)
            view.notifyScrollPositionIfChanged()
            let before = view.scrollPosition
            XCTAssertEqual(delegate.scrollPositions.last, before)
            delegate.scrollPositions = []
            let height = view.renderer.metrics.cellHeight
            switch change {
            case 0, 4: view.frame.size.height += 10 * height
            case 1: view.frame.size.height -= 5 * height
            case 2: view.fixedGrid = nil
            case 3: view.startOver(grid: view.fixedGrid)
            default: view.startOver()
            }
            view.layoutIfNeeded()
            view.flushPendingResizeForTesting()
            XCTAssertNotEqual(view.scrollPosition, before, "change \(change)")
            XCTAssertEqual(delegate.scrollPositions.last ?? -1, view.scrollPosition, "change \(change)")
            if change < 2 { XCTAssertEqual(view.presentedScrollRows, 20) }
        }
    }

    /// Output on another thread, just when somebody looks at the oldest line.
    func testOutputWhileTheOldestLineIsRead() throws {
        for rows in [12, 60] {
            let (view, _) = try short(rows: rows, lines: 120)
            view.scrollPosition = 0
            let isDone = expectation(description: "output")
            DispatchQueue.global().async {
                for _ in 0..<3000 { view.core.feed(bytes: Data("x\r\n".utf8)) }
                isDone.fulfill()
            }
            // A negative number would end the app.
            for _ in 0..<20_000 { _ = UInt32(view.rowsAbove) }
            wait(for: [isDone], timeout: 20)
        }
    }

    private final class MockTouch: UILongPressGestureRecognizer {
        var point = CGPoint.zero, step = UIGestureRecognizer.State.began
        override var state: UIGestureRecognizer.State { get { step } set { step = newValue } }
        override func location(in view: UIView?) -> CGPoint { point }
    }

    /// Lines above the grid can be selected, and a program hears of its own rows.
    func testAFingerInTheRoomAboveTheGrid() throws {
        let (view, delegate) = try short(rows: 12, lines: 80)
        let cell = CGSize(width: view.renderer.metrics.cellWidth, height: view.renderer.metrics.cellHeight)
        let above = view.rowsAbove, finger = MockTouch()
        func touch(_ state: UIGestureRecognizer.State, row: Int, col: Int) {
            finger.point = CGPoint(x: (CGFloat(col) + 0.5) * cell.width, y: (CGFloat(row) + 0.5) * cell.height)
            finger.step = state
            view.handleLongPress(finger)
        }
        let first = 80 - 12 - above + 1
        touch(.began, row: 0, col: 0)
        touch(.changed, row: 1, col: 5)
        XCTAssertEqual(view.selectedText?.hasPrefix("row \(first) "), true)
        XCTAssertEqual(view.selectedText?.hasSuffix("\nrow \(first + 1)"), true, view.selectedText ?? "nothing")
        touch(.cancelled, row: 1, col: 5)

        view.isReadOnly = false
        view.feed(data: Data("\u{1b}[?1000h\u{1b}[?1006h".utf8))
        view.scroll(lines: 1, direction: .up, at: CGPoint(x: 1, y: (CGFloat(above) + 3.5) * cell.height))
        XCTAssertEqual(String(decoding: delegate.inputDataReceived, as: UTF8.self), "\u{1b}[<64;1;4M")
        delegate.inputDataReceived = Data()
        view.scroll(lines: 1, direction: .up, at: CGPoint(x: 1, y: 1))
        XCTAssertEqual(String(decoding: delegate.inputDataReceived, as: UTF8.self), "\u{1b}[<64;1;1M")
    }

    /// Two fingers keep the line between them also in the history, and the end of
    /// the live screen as long as nobody scrolls.
    func testAnotherSizeKeepsTheLineInTheHistory() throws {
        let point = CGPoint(x: 120, y: 250)
        for rows in [12, 60] {
            let (view, _) = try short(rows: rows, lines: 300)
            let tap = MockTapAt(point)
            view.handleDoubleTap(tap)
            XCTAssertEqual(view.presentedScrollRows, 0)
            view.presentedScrollRows = 80.4
            /// The text of the line that is drawn there.
            func line() -> String {
                let above = UInt32(view.rowsAbove), row = UInt32(view.pictureCell(at: point).row)
                view.core.startSelectionAbove(rowsAbove: above, row: row, col: 0, mode: .linear)
                view.core.extendSelectionAbove(rowsAbove: above, row: row, col: 7)
                return view.selectedText ?? ""
            }
            let first = line(), place = view.anchor(at: point).fromEnd
            XCTAssertTrue(first.hasPrefix("row 1"), first)
            for factor in [1.4, 1.2, 0.5] {
                view.beginPinch(at: point)
                view.pinchText(by: factor, isLast: true)
                view.endPinch()
                XCTAssertEqual(line(), first, "\(rows) rows, \(factor)")
                XCTAssertEqual(view.anchor(at: point).fromEnd, place, accuracy: 0.05)
            }
            view.handleDoubleTap(tap)
            XCTAssertEqual(line(), first)
            view.scrollViewportToBottom()
            view.handleDoubleTap(tap)
            XCTAssertEqual(view.presentedScrollRows, 0)
        }
    }

    private final class MockTapAt: UITapGestureRecognizer {
        private let point: CGPoint
        init(_ point: CGPoint) {
            self.point = point
            super.init(target: nil, action: nil)
        }
        override func location(in view: UIView?) -> CGPoint { point }
    }

    /// The finger is on the row that it sees, the last one included.
    func testASelectionBeginsUnderTheFinger() {
        let (view, _) = scrolled()
        let height = view.renderer.metrics.cellHeight
        view.presentedScrollRows = 10.4
        // The viewport is 0.6 rows higher than its rows say.
        XCTAssertEqual(view.pictureCell(at: CGPoint(x: 1, y: 0.3 * height)).row, 0)
        XCTAssertEqual(view.pictureCell(at: CGPoint(x: 1, y: 0.5 * height)).row, 1)
        let last = view.pictureCell(at: CGPoint(x: 1, y: 605))
        XCTAssertGreaterThanOrEqual(last.row, view.rows)
        view.core.startSelection(row: UInt32(last.row), col: 0, mode: .linear)
        view.core.extendSelection(row: UInt32(last.row), col: 7)
        let text = view.selectedText
        view.presentedScrollRows = 3.7
        XCTAssertEqual(view.selectedText, text)
        view.scrollViewportToBottom()
        XCTAssertEqual(view.selectedText, text)
        XCTAssertEqual(text?.hasPrefix("row "), true)
        XCTAssertEqual(view.pictureCell(at: CGPoint(x: 1, y: 605)).row, view.rows - 1)
    }

    /// In a window the way goes on without a step from the screen into the history.
    func testAWindowGoesIntoTheHistoryByPixels() throws {
        let (view, _) = watching()
        fill(view, lines: 200)
        view.beginPinch(at: .zero)
        view.pinchText(by: 1.5, isLast: true)
        view.endPinch()
        pan(view, by: CGPoint(x: 0, y: -5000))
        let height = view.renderer.metrics.cellHeight
        /// Points above the lowest place there is.
        func place() throws -> CGFloat {
            let window = try XCTUnwrap(view.gridWindow)
            return window.content.height - window.view.height - window.offset.y + view.presentedScrollRows * height
        }
        XCTAssertEqual(try place(), 0, accuracy: 0.001)
        for step in 1...300 {
            pan(view, by: CGPoint(x: 0, y: 3.1))
            XCTAssertEqual(try place(), 3.1 * CGFloat(step), accuracy: 0.01)
        }
        XCTAssertGreaterThan(view.presentedScrollRows, 5)
        pan(view, by: CGPoint(x: 0, y: -930))
        XCTAssertEqual(try place(), 0, accuracy: 0.01)
    }
}
#endif
