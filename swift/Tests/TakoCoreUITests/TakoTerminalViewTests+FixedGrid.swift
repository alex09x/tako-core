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

@MainActor
extension TakoTerminalViewTests {
    var grid: TerminalGridSize { TerminalGridSize(cols: 156, rows: 46)! }

    /// A phone that watches a terminal of 156 by 46.
    func watching() -> (TakoTerminalView, MockTerminalViewDelegate) {
        let view = TakoTerminalView(frame: CGRect(x: 0, y: 0, width: 390, height: 600))
        let delegate = MockTerminalViewDelegate()
        view.delegate = delegate
        view.layoutIfNeeded()
        view.isReadOnly = true
        view.startOver(grid: grid)
        return (view, delegate)
    }

    func pan(_ view: TakoTerminalView, by way: CGPoint, velocity: CGPoint = .zero) {
        let pan = MockPanGestureRecognizer()
        pan.setMockLocation(CGPoint(x: 200, y: 300))
        for state in [UIGestureRecognizer.State.began, .changed, .ended] {
            pan.state = state
            if state == .changed { pan.setTranslation(way, in: view) }
            if state == .ended { pan.setMockVelocity(velocity) }
            view.handlePan(pan)
        }
    }

    func testAFixedGridKeepsItsSizeWhateverTheViewDoes() {
        let (view, delegate) = watching()
        XCTAssertEqual([view.core.cols(), view.core.rows()], [156, 46])
        view.feed(data: Data(String(repeating: "x", count: 150).utf8))
        view.frame = CGRect(x: 0, y: 0, width: 844, height: 300)
        view.layoutIfNeeded()
        view.flushPendingResizeForTesting()
        XCTAssertEqual([view.core.cols(), view.core.rows()], [156, 46])
        XCTAssertEqual(view.plainText(startRow: 0, maxRows: 1).count, 150)
        XCTAssertEqual(delegate.resizeCount, 0, "the host was told about its own size")

        view.isReadOnly = false
        view.startOver()
        XCTAssertNil(view.fixedGrid)
        XCTAssertEqual(delegate.lastResizedCols, Int(844 / view.themeMetrics.cellWidth))
        XCTAssertEqual(Int(view.core.cols()), delegate.lastResizedCols)
        XCTAssertEqual(view.zoom, 1)
        XCTAssertEqual(view.gridOrigin, .zero)
    }

    /// The server sends the whole history again after `startOver`.
    func testStartingOverForgetsTheHistoryButNotWhatComesAfterwards() {
        let (view, _) = watching()
        view.feed(data: Data((1...200).map { "old \($0)\r\n" }.joined().utf8))
        view.scrollViewportUp(lines: 20)
        XCTAssertGreaterThan(view.scrollbackLength, 100)
        view.enqueue(data: Data("last word".utf8))
        view.startOver(grid: TerminalGridSize(cols: 80, rows: 24))
        view.feed(data: Data("new".utf8))
        XCTAssertEqual(view.scrollbackLength, 0)
        XCTAssertEqual(view.viewportOffset, 0)
        XCTAssertEqual(view.bufferText.trimmingCharacters(in: .whitespacesAndNewlines), "new")
        XCTAssertEqual([view.core.cols(), view.core.rows()], [80, 24])
    }

    func testTheTextIsAsLargeAsTheHeightAllowsAndTheWindowMovesSideways() {
        let (view, _) = watching()
        XCTAssertLessThanOrEqual(view.renderer.metrics.cellHeight * 46, 600)
        XCTAssertLessThan(view.zoom, 1)
        XCTAssertGreaterThan(view.renderer.metrics.cellWidth * 156, 390)
        XCTAssertEqual(view.cell(at: CGPoint(x: 1, y: 1)).col, 0)

        pan(view, by: CGPoint(x: -100, y: 0))
        let moved = view.gridOrigin
        XCTAssertEqual(moved.x, -100, accuracy: 0.4)
        XCTAssertEqual(moved.y, 0)
        XCTAssertEqual(view.cell(at: .zero).col, Int(100 / view.renderer.metrics.cellWidth))
        pan(view, by: CGPoint(x: -10000, y: 0))
        XCTAssertEqual(view.cell(at: CGPoint(x: 389, y: 0)).col, 155)
        // Another session of the same size begins at its corner.
        view.startOver(grid: grid)
        XCTAssertEqual(view.gridOrigin, .zero)
    }

    /// Without Metal, Core Text draws the same part of the grid.
    func testTheWindowIsTheSameWithoutMetal() throws {
        TakoTerminalView.isMetalDisabledForTesting = true
        defer { TakoTerminalView.isMetalDisabledForTesting = false }
        let (view, _) = watching()
        XCTAssertNil(view.metalLayer)
        view.beginPinch(at: .zero)
        view.pinchText(by: 2, isLast: true)
        view.endPinch()
        let blank = String(repeating: " ", count: 156)
        view.feed(data: Data("\u{1b}[?25l\u{1b}[41m\(blank)\u{1b}[46H\u{1b}[42m\(blank)".utf8))

        func pixel(_ x: Int, _ y: Int) throws -> [UInt8] {
            let context = try XCTUnwrap(CGContext(
                data: nil, width: 390, height: 600, bitsPerComponent: 8, bytesPerRow: 390 * 4,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
            context.translateBy(x: 0, y: 600)
            context.scaleBy(x: 1, y: -1)
            UIGraphicsPushContext(context)
            view.draw(view.bounds)
            UIGraphicsPopContext()
            let bytes = try XCTUnwrap(context.data).assumingMemoryBound(to: UInt8.self)
            return (0..<3).map { bytes[(y * 390 + x) * 4 + $0] }
        }
        let first = try pixel(200, 3)
        XCTAssertTrue(first[0] > 100 && first[0] > first[1], "the first row is red: \(first)")
        pan(view, by: CGPoint(x: -100, y: -5000))
        let last = try pixel(200, 596)
        XCTAssertTrue(last[1] > 100 && last[1] > last[0], "the last row is green: \(last)")
    }

    /// The shaders of the app, which the test runner has no bundle for.
    func useShaders() throws {
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice())
        let source = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Sources/TakoCoreUI/Resources/TerminalShaders.metal")
        let library = try device.makeLibrary(source: String(contentsOf: source, encoding: .utf8), options: nil)
        TakoTerminalView.metalLibraryProviderForTesting = { _ in library }
        addTeardownBlock { @MainActor in TakoTerminalView.metalLibraryProviderForTesting = nil }
    }

    /// The pixels of the next picture, and how many are in a row.
    func picture(of view: TakoTerminalView) throws -> (pixels: [UInt8], width: Int) {
        let layer = try XCTUnwrap(view.metalLayer), renderer = try XCTUnwrap(view.metalRenderer)
        layer.framebufferOnly = false
        var taken: [UInt8] = []
        renderer.committedFrameCaptureForTesting = { _, pixels in taken = pixels }
        view.setNeedsDisplay()
        view.redrawNow()
        XCTAssertFalse(taken.isEmpty, "nothing was drawn")
        return (taken, Int(layer.drawableSize.width))
    }

    /// Every pixel of the part that is visible is where it is in the whole.
    func testTheWindowShowsThatPartOfThePicture() throws {
        try useShaders()
        var lines: [String] = []
        for row in 0..<46 {
            let codes: [UInt8] = (0..<156).map { UInt8(33 + (row * 7 + $0) % 90) }
            lines.append("\u{1b}[3\(row % 8)m" + String(decoding: codes, as: UTF8.self))
        }
        let text = Data(("\u{1b}[?25l" + lines.joined(separator: "\r\n")).utf8)
        let (view, _) = watching()
        view.feed(data: text)
        view.beginPinch(at: .zero)
        view.pinchText(by: 2, isLast: true)
        view.endPinch()
        pan(view, by: CGPoint(x: -371, y: -205))
        let part = try picture(of: view)

        let metrics = view.renderer.metrics
        let whole = TakoTerminalView(frame: CGRect(x: 0, y: 0, width: metrics.cellWidth * 156,
                                                   height: metrics.cellHeight * 46))
        whole.isReadOnly = true
        whole.gridFit = .custom
        whole.startOver(grid: grid)
        whole.pinch = .init(start: metrics.cellWidth, place: whole.anchor(at: .zero), point: .zero)
        whole.pinchText(by: 1, isLast: true)
        whole.endPinch()
        XCTAssertEqual(whole.renderer.metrics.cellWidth, metrics.cellWidth)
        whole.feed(data: text)
        let all = try picture(of: whole)

        let scale = view.metalContentScale
        let (left, top) = (Int((-view.gridOrigin.x * scale).rounded()), Int((-view.gridOrigin.y * scale).rounded()))
        XCTAssertGreaterThan(left, 300)
        XCTAssertGreaterThan(top, 100)
        var different = 0
        for y in 0..<(part.pixels.count / 4 / part.width) {
            let row = part.pixels[(y * part.width * 4)..<((y + 1) * part.width * 4)]
            let start = ((y + top) * all.width + left) * 4
            if !row.elementsEqual(all.pixels[start..<(start + part.width * 4)]) { different += 1 }
        }
        XCTAssertEqual(different, 0, "rows of pixels that differ")
    }

    func testWhoeverWatchesSendsNothing() {
        let (view, delegate) = watching()
        view.stickyModifiers = .control
        view.feed(data: Data("\u{1b}[?1049h\u{1b}[?1000h\u{1b}[?1006h\u{1b}[c\u{1b}[6n".utf8))
        view.insertText("a")
        view.press(.up)
        view.type("c", modifiers: .control)
        view.deleteBackward()
        view.paste(text: "rm -rf")
        view.pasteStringProvider = { "pasted" }
        view.paste(nil)
        pan(view, by: CGPoint(x: 0, y: 200))
        pan(view, by: CGPoint(x: 0, y: -200))
        XCTAssertTrue(delegate.inputDataReceived.isEmpty)
        XCTAssertTrue(delegate.deviceReplyDataReceived.isEmpty)
        XCTAssertFalse(view.canBecomeFirstResponder)

        // The same terminal, now with the keyboard.
        view.isReadOnly = false
        XCTAssertTrue(view.canBecomeFirstResponder)
        view.press(.up)
        XCTAssertEqual(delegate.inputDataReceived, Data("\u{1b}[A".utf8))
        view.feed(data: Data("\u{1b}[6n".utf8))
        XCTAssertFalse(delegate.deviceReplyDataReceived.isEmpty)
    }

    /// What somebody watches is as bright as what somebody types into.
    func testAWatchedTerminalIsNotDimmed() throws {
        try useShaders()
        let (view, _) = watching()
        XCTAssertEqual(view.metalRenderer?.planner.palette.unfocusedTextAlpha, 1)
        view.isReadOnly = false
        XCTAssertEqual(view.metalRenderer?.planner.palette.unfocusedTextAlpha, 0.75)
        view.redrawNow()
        XCTAssertEqual(view.metalRenderer?.planner.isFocused, false)
        // The keyboard is in a text field of the host.
        view.cursorIsFocused = true
        view.redrawNow()
        XCTAssertEqual(view.metalRenderer?.planner.isFocused, true)
    }

    /// The phone goes dark in the evening, and the text stays as it was.
    func testANewThemeKeepsTheSizeThatTheUserHasChosen() {
        let (view, delegate) = watching()
        view.beginPinch(at: .zero)
        view.pinchText(by: 1.4, isLast: true)
        view.endPinch()
        pan(view, by: CGPoint(x: -150, y: -30))
        let (width, origin) = (view.renderer.metrics.cellWidth, view.gridOrigin)
        XCTAssertNotEqual(view.zoom, 1)
        XCTAssertEqual(delegate.zooms.last, view.zoom)
        delegate.zooms = []
        var theme = view.theme
        theme.background = CGColor(gray: 0, alpha: 1)
        view.theme = theme
        XCTAssertEqual(view.renderer.metrics.cellWidth, width)
        XCTAssertEqual(view.gridOrigin, origin)
        XCTAssertEqual(delegate.zooms, [], "the size is the same")
        // Without such a grid it is that of the theme, which the host knows.
        view.fixedGrid = nil
        XCTAssertEqual(delegate.zooms, [])
        view.fixedGrid = grid
        XCTAssertEqual(delegate.zooms, [view.zoom])
    }

    /// Somebody who types into a grid larger than the phone sees the cursor.
    func testTheWindowFollowsTheCursorOfAWriterOnly() {
        for isReadOnly in [true, false] {
            let (view, _) = watching()
            view.isReadOnly = isReadOnly
            view.feed(data: Data("\u{1b}[1;140H>".utf8))
            let right = (view.gridWindow?.offset.x ?? 0) + 390
            XCTAssertEqual(right >= 140 * view.renderer.metrics.cellWidth, !isReadOnly)
        }
    }

    func testOutputIsTakenWithoutBlocking() async {
        let (view, delegate) = watching()
        let text = Data(String(repeating: "0123456789\r\n", count: 20_000).utf8)
        for _ in 0..<5 { await view.feed(withoutBlocking: text) }
        await view.feed(withoutBlocking: Data("done".utf8))
        XCTAssertTrue(view.core.bufferText().contains("done"))
        // Nothing waits for the main thread afterwards.
        for number in 0..<200 {
            await view.feed(withoutBlocking: Data("\u{1b}]2;title \(number)\u{7}".utf8))
            XCTAssertEqual(delegate.lastTitle, "title \(number)")
        }
    }
}
#endif
