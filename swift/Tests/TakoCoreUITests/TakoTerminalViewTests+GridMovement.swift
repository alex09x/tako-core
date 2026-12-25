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

/// Fingers on a grid that is larger than the view.
@MainActor
extension TakoTerminalViewTests {
    func testTheHistoryIsBehindTheUpperEdge() {
        let (view, delegate) = watching()
        view.feed(data: Data((1...200).map { "line \($0)\r\n" }.joined().utf8))
        view.gridFit = .custom
        view.pinch = .init(start: view.renderer.metrics.cellWidth, place: .zero, point: .zero)
        view.pinchText(by: 1.5, isLast: true)
        view.endPinch()
        let height = view.renderer.metrics.cellHeight
        let hidden = height * 46 - 600
        XCTAssertGreaterThan(hidden, 50)
        pan(view, by: CGPoint(x: 0, y: -2000))
        XCTAssertEqual(view.gridOrigin.y, -hidden, accuracy: 0.4)

        pan(view, by: CGPoint(x: 0, y: hidden + 3.5 * height))
        XCTAssertEqual(view.gridOrigin.y, 0)
        XCTAssertEqual(view.presentedScrollRows, 3.5, accuracy: 0.001)
        // Back the same way: first the history, then the rest of the screen.
        pan(view, by: CGPoint(x: 0, y: -2 * height))
        XCTAssertEqual(view.presentedScrollRows, 1.5, accuracy: 0.001)
        XCTAssertEqual(view.gridOrigin.y, 0)
        pan(view, by: CGPoint(x: 0, y: -3 * height))
        XCTAssertEqual(view.viewportOffset, 0)
        XCTAssertLessThan(view.gridOrigin.y, -height)
        XCTAssertTrue(delegate.inputDataReceived.isEmpty)
    }

    func testDoubleTapShowsTheWholeWidthAndGoesBack() {
        let (view, _) = watching()
        let before = view.renderer.metrics.cellWidth
        view.toggleWholeWidth()
        XCTAssertEqual(view.gridFit, .wholeWidth)
        XCTAssertLessThanOrEqual(view.renderer.metrics.cellWidth * 156, 390)
        XCTAssertEqual(view.gridOrigin.x, 0)
        view.toggleWholeWidth()
        XCTAssertEqual(view.renderer.metrics.cellWidth, before)
        XCTAssertEqual(view.gridFit, .wholeHeight)
    }

    private final class MockTap: UITapGestureRecognizer {
        var point = CGPoint.zero
        override func location(in view: UIView?) -> CGPoint { point }
    }

    /// What is below the finger stays there, whether the text grows or shrinks.
    func testADoubleTapKeepsThePlaceBelowTheFinger() throws {
        let (view, _) = watching()
        view.startOver(grid: TerminalGridSize(cols: 80, rows: 200))
        view.pinch = .init(start: view.renderer.metrics.cellWidth, place: .zero, point: .zero)
        view.pinchText(by: 3, isLast: true)
        view.endPinch()
        pan(view, by: CGPoint(x: 0, y: -1500))
        let tap = MockTap()
        tap.point = CGPoint(x: 100, y: 450)
        let row = try XCTUnwrap(view.gridWindow).place(at: tap.point).y
        for fit in [TakoTerminalView.GridFit.wholeWidth, .custom] {
            view.handleDoubleTap(tap)
            XCTAssertEqual(view.gridFit, fit)
            XCTAssertEqual(try XCTUnwrap(view.gridWindow).place(at: tap.point).y, row, accuracy: 0.05)
        }
    }

    func testTwoFingersKeepThePlaceBetweenThem() throws {
        try useShaders()
        let (view, _) = watching()
        pan(view, by: CGPoint(x: -150, y: 0))
        let point = CGPoint(x: 200, y: 300)
        let place = try XCTUnwrap(view.gridWindow).place(at: point)
        view.pinch = .init(start: view.renderer.metrics.cellWidth, place: place, point: point)
        let layer = try XCTUnwrap(view.metalLayer)
        let small = view.renderer.metrics.cellWidth
        view.pinchText(by: 1.1, isLast: false)
        XCTAssertEqual(view.renderer.metrics.cellWidth, small, "drawn anew for a step nobody sees")
        XCTAssertEqual(layer.affineTransform().a, 1.1, accuracy: 0.001)
        view.pinchText(by: 1.6, isLast: false)
        view.pinchText(by: 1.7, isLast: true)
        view.endPinch()
        XCTAssertEqual(view.renderer.metrics.cellWidth, small * 1.7, accuracy: 0.34)
        XCTAssertTrue(layer.affineTransform().isIdentity)
        XCTAssertTrue(view.metalLayer === layer, "the picture was gone for a moment")
        let after = try XCTUnwrap(view.gridWindow).place(at: point)
        XCTAssertEqual(after.x, place.x, accuracy: 0.05)
        XCTAssertEqual(view.gridFit, .custom)
        // There is an end in both directions.
        for (factor, limit) in [(100.0, view.themeMetrics.cellWidth * 2), (0.001, 390.0 / 156)] {
            view.pinch = .init(start: view.renderer.metrics.cellWidth, place: place, point: point)
            view.pinchText(by: factor, isLast: true)
            view.endPinch()
            XCTAssertEqual(view.renderer.metrics.cellWidth, limit, accuracy: 0.34)
        }
    }

    /// A program that has taken the mouse does not take the history from
    /// somebody who only watches.
    func testAWatcherScrollsTheHistoryOfAProgramWithAMouse() {
        let (view, delegate) = watching()
        let lines = (1...200).map { "line \($0)\r\n" }.joined()
        view.feed(data: Data((lines + "\u{1b}[?1000h\u{1b}[?1006h").utf8))
        pan(view, by: CGPoint(x: 0, y: 200))
        XCTAssertGreaterThan(view.viewportOffset, 5)
        XCTAssertTrue(delegate.inputDataReceived.isEmpty)
    }

    func testAWindowCoastsAndStops() {
        let (view, _) = watching()
        pan(view, by: CGPoint(x: -20, y: 0), velocity: CGPoint(x: -900, y: 0))
        XCTAssertNotEqual(view.glide, .zero)
        let start = view.gridOrigin.x
        for _ in 0..<30 { view.stepGlide(deltaTime: 1.0 / 60) }
        XCTAssertLessThan(view.gridOrigin.x, start - 100)
        for _ in 0..<400 { view.stepGlide(deltaTime: 1.0 / 60) }
        XCTAssertEqual(view.glide, .zero)
    }

    /// With a history of `lines`, and with text so large that the grid is higher
    /// than the view.
    private func zoomedIn(history lines: Int) -> (TakoTerminalView, MockTerminalViewDelegate) {
        let (view, delegate) = watching()
        view.feed(data: Data((1...(lines + 45)).map { "line \($0)\r\n" }.joined().utf8))
        view.pinch = .init(start: view.renderer.metrics.cellWidth, place: .zero, point: .zero)
        view.pinchText(by: 1.5, isLast: true)
        view.endPinch()
        view.move(by: CGPoint(x: 0, y: view.gridOrigin.y), at: .zero)
        return (view, delegate)
    }

    func testDoubleTapGoesBackToTheSizeThatTheUserHadChosen() {
        let (view, _) = zoomedIn(history: 0)
        let width = view.renderer.metrics.cellWidth
        XCTAssertGreaterThan(view.zoom, 0.5)
        for _ in 0..<2 {
            view.toggleWholeWidth()
            XCTAssertEqual(view.gridFit, .wholeWidth)
            view.toggleWholeWidth()
            XCTAssertEqual(view.gridFit, .custom)
            XCTAssertEqual(view.renderer.metrics.cellWidth, width)
        }
    }

    /// The picture would stay stretched: nobody ends a pinch that is over.
    func testAnotherGridEndsAPinch() throws {
        try useShaders()
        let (view, delegate) = watching()
        let layer = try XCTUnwrap(view.metalLayer)
        delegate.onZoom = { view in
            delegate.onZoom = nil
            view.fixedGrid = TerminalGridSize(cols: 60, rows: 20)
        }
        view.pinch = .init(start: view.renderer.metrics.cellWidth, place: .zero, point: CGPoint(x: 50, y: 50))
        view.pinchText(by: 1.33, isLast: false)
        XCTAssertNil(delegate.onZoom, "it has not heard of it")
        XCTAssertNil(view.pinch)
        XCTAssertTrue(layer.affineTransform().isIdentity)
    }

    /// Not a point of the way gets lost where the history ends.
    func testTheWayGoesOnFromTheHistoryIntoTheScreen() throws {
        let (view, _) = zoomedIn(history: 100)
        let height = view.renderer.metrics.cellHeight
        func offset() throws -> CGFloat { try XCTUnwrap(view.gridWindow).offset.y / height }
        func move(_ cells: CGFloat) { view.move(by: CGPoint(x: 0, y: cells * height), at: .zero) }
        XCTAssertEqual(try offset(), 0)
        XCTAssertEqual(view.viewportOffset, 0)
        move(-1)
        XCTAssertEqual(view.viewportOffset, 1)
        move(1.75)
        XCTAssertEqual(view.viewportOffset, 0)
        XCTAssertEqual(try offset(), 0.75, accuracy: 0.001)
        move(0.25)
        XCTAssertEqual(try offset(), 1, accuracy: 0.001)
        // Up again and over the edge by less than a line, and back.
        move(-1.6)
        XCTAssertEqual(view.presentedScrollRows, 0.6, accuracy: 0.001)
        move(0.6)
        XCTAssertEqual(view.presentedScrollRows, 0)
        XCTAssertEqual(try offset(), 0, accuracy: 0.001)
        move(0.5)
        XCTAssertEqual(try offset(), 0.5, accuracy: 0.001)
    }

    func testAWindowCoastsFromTheHistoryThroughTheScreen() {
        let (view, _) = zoomedIn(history: 100)
        view.scrollViewportUp(lines: 5)
        pan(view, by: CGPoint(x: 0, y: -10), velocity: CGPoint(x: 0, y: -900))
        for _ in 0..<60 { view.stepGlide(deltaTime: 1.0 / 60) }
        XCTAssertEqual(view.viewportOffset, 0)
        XCTAssertLessThan(view.gridOrigin.y, -100)
    }

    func testAWindowCoastsSidewaysWhereTheHistoryEnds() {
        let (view, _) = zoomedIn(history: 3)
        pan(view, by: CGPoint(x: -10, y: 10), velocity: CGPoint(x: -900, y: 900))
        let start = view.gridOrigin.x
        for _ in 0..<60 { view.stepGlide(deltaTime: 1.0 / 60) }
        XCTAssertEqual(view.viewportOffset, 3)
        XCTAssertLessThan(view.gridOrigin.x, start - 200)
    }

    /// A movement through the history was not meant for the program, and that of
    /// a watcher not for the writer.
    func testACoastingWindowNeverReachesTheProgram() {
        let (view, delegate) = zoomedIn(history: 100)
        view.isReadOnly = false
        pan(view, by: CGPoint(x: 0, y: 100), velocity: CGPoint(x: 0, y: 900))
        view.stepGlide(deltaTime: 1.0 / 60)
        XCTAssertGreaterThan(view.viewportOffset, 3)
        // Past the view, which would notice it with the output.
        _ = view.core.feedWithOutcome(bytes: Data("\u{1b}[?1000h\u{1b}[?1006h".utf8))
        for _ in 0..<30 { view.stepGlide(deltaTime: 1.0 / 60) }
        XCTAssertTrue(delegate.inputDataReceived.isEmpty)
        XCTAssertEqual(view.glide, .zero)

        for isReadOnly in [true, false] {
            pan(view, by: CGPoint(x: -20, y: 0), velocity: CGPoint(x: -900, y: 900))
            XCTAssertNotEqual(view.glide, .zero)
            view.isReadOnly = isReadOnly
            XCTAssertEqual(view.glide, .zero)
        }
    }
}
#endif
