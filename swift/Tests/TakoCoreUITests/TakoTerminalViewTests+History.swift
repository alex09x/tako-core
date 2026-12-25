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

    /// Under a grid that ends in the middle of the view nothing appears.
    func testNothingIsDrawnBelowAShortGrid() throws {
        try useShaders()
        let (view, _) = watching()
        view.startOver(grid: TerminalGridSize(cols: 60, rows: 12))
        fill(view, lines: 60)
        let scale = view.metalContentScale
        let bottom = Int((view.renderer.metrics.cellHeight * 12 * scale).rounded())
        for place in [0, 3, 3.3, 3.99] {
            view.presentedScrollRows = CGFloat(place)
            let taken = try picture(of: view)
            let size = taken.width * 4
            let blank = taken.pixels[(taken.pixels.count - 4)...]
            let last = stride(from: (bottom - 2) * size, to: (bottom - 1) * size, by: 4)
            XCTAssertTrue(last.contains { !taken.pixels[$0..<($0 + 4)].elementsEqual(blank) }, "the last row is empty")
            let below = stride(from: bottom * size, to: taken.pixels.count, by: 4)
            XCTAssertTrue(below.allSatisfy { taken.pixels[$0..<($0 + 4)].elementsEqual(blank) }, "at \(place)")
        }
    }

    /// The finger is on the row that it sees, the last one included.
    func testASelectionBeginsUnderTheFinger() {
        let (view, _) = scrolled()
        let height = view.renderer.metrics.cellHeight
        view.presentedScrollRows = 10.4
        // The viewport is 0.6 rows higher than its rows say.
        XCTAssertEqual(view.cell(at: CGPoint(x: 1, y: 0.3 * height)).row, 0)
        XCTAssertEqual(view.cell(at: CGPoint(x: 1, y: 0.5 * height)).row, 1)
        let last = view.cell(at: CGPoint(x: 1, y: 605))
        XCTAssertGreaterThanOrEqual(last.row, view.rows)
        view.core.startSelection(row: UInt32(last.row), col: 0, mode: .linear)
        view.core.extendSelection(row: UInt32(last.row), col: 7)
        let text = view.selectedText
        view.presentedScrollRows = 3.7
        XCTAssertEqual(view.selectedText, text)
        view.scrollViewportToBottom()
        XCTAssertEqual(view.selectedText, text)
        XCTAssertEqual(text?.hasPrefix("row "), true)
        XCTAssertEqual(view.cell(at: CGPoint(x: 1, y: 605)).row, view.rows - 1)
    }

    /// In a window the way goes on without a step from the screen into the history.
    func testAWindowGoesIntoTheHistoryByPixels() throws {
        let (view, _) = watching()
        fill(view, lines: 200)
        view.pinch = .init(start: view.renderer.metrics.cellWidth, place: .zero, point: .zero)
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
