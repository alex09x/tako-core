/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

import CoreGraphics
import Foundation
import Testing
@testable import TakoCoreUI

@Suite struct GridWindowTests {
    private let grid = TerminalGridSize(cols: 100, rows: 40)!
    private var window: GridWindow {
        GridWindow(grid: grid, cell: CGSize(width: 10, height: 20), view: CGSize(width: 400, height: 600))
    }

    @Test func aWindowStopsAtTheEdgesAndSaysHowFarItWouldHaveGone() {
        var window = window
        #expect(window.move(by: CGPoint(x: 50, y: 30)) == .zero)
        #expect(window.offset == CGPoint(x: 50, y: 30))
        #expect(window.move(by: CGPoint(x: 1000, y: 180)) == CGPoint(x: 450, y: 10))
        #expect(window.offset == CGPoint(x: 600, y: 200))
        #expect(window.move(by: CGPoint(x: -700, y: -205)) == CGPoint(x: -100, y: -5))
        #expect(window.offset == .zero)
    }

    @Test func aGridSmallerThanTheViewDoesNotMove() {
        var window = GridWindow(grid: grid, cell: CGSize(width: 2, height: 4), view: CGSize(width: 400, height: 600))
        #expect(window.move(by: CGPoint(x: 5, y: -5)) == CGPoint(x: 5, y: -5))
        #expect(window.offset == .zero)
    }

    @Test func whatIsBetweenTheFingersStaysThere() {
        var window = window
        _ = window.move(by: CGPoint(x: 300, y: 100))
        let finger = CGPoint(x: 120, y: 90)
        let place = window.place(at: finger)
        #expect(place == CGPoint(x: 42, y: 9.5))
        window.resize(cell: CGSize(width: 15, height: 30), keeping: place, at: finger)
        #expect(window.place(at: finger) == place)
        // At a corner there is nothing beyond the grid to keep it.
        window.resize(cell: CGSize(width: 4, height: 8), keeping: place, at: finger)
        #expect(window.offset == .zero)
    }

    @Test func aLargerViewShowsMoreAndNothingBeyondTheGrid() {
        var window = window
        _ = window.move(by: CGPoint(x: 600, y: 200))
        window.resize(view: CGSize(width: 700, height: 300))
        #expect(window.offset == CGPoint(x: 300, y: 200))
    }

    @Test func revealingACellMovesNoFurtherThanNeeded() {
        var window = window
        window.reveal(row: 10, col: 20)
        #expect(window.offset == .zero)
        window.reveal(row: 39, col: 60)
        #expect(window.offset == CGPoint(x: 210, y: 200))
        window.reveal(row: 39, col: 30)
        #expect(window.offset == CGPoint(x: 210, y: 200))
        window.reveal(row: 5, col: 0)
        #expect(window.offset == CGPoint(x: 0, y: 100))
    }

    /// A phone of 390 by 600 points with three pixels each, and a font whose
    /// cell is 8 by 17 points.
    private let scale = GridScale(full: CGSize(width: 8, height: 17), scale: 3)
    private let phone = CGSize(width: 390, height: 600)

    @Test func theWholeWidthIsVisible() throws {
        for cols in [40, 49, 80, 156, 211, 400, 1170] {
            let grid = try #require(TerminalGridSize(cols: cols, rows: 24))
            let width = scale.wholeWidth(grid, in: phone)
            #expect(CGFloat(width * cols) <= 390 * 3)
            #expect(width == 24 || CGFloat((width + 1) * cols) > 390 * 3, "\(cols) columns could be larger")
        }
        // More columns than pixels: as small as it gets.
        let widest = try #require(TerminalGridSize(cols: 2000, rows: 5))
        #expect(scale.wholeWidth(widest, in: phone) == 1)
    }

    @Test func theWholeHeightIsVisibleUnlessTheWidthLeavesMoreRoom() throws {
        let wide = try #require(TerminalGridSize(cols: 156, rows: 46))
        let width = scale.wholeHeight(wide, in: phone)
        #expect(scale.cell(width).height * 46 <= 600)
        #expect(scale.cell(width + 1).height * 46 > 600)
        #expect(width > scale.wholeWidth(wide, in: phone))
        let tall = try #require(TerminalGridSize(cols: 80, rows: 120))
        #expect(scale.wholeHeight(tall, in: phone) == scale.wholeWidth(tall, in: phone))
        let small = try #require(TerminalGridSize(cols: 30, rows: 10))
        #expect(scale.wholeHeight(small, in: phone) == scale.fullWidth)
    }

    @Test func aCellHasWholePixels() {
        for width in 1...48 {
            let cell = scale.cell(width)
            #expect(abs(cell.width * 3 - (cell.width * 3).rounded()) < 1e-9)
            #expect(abs(cell.height * 3 - (cell.height * 3).rounded()) < 1e-9)
            #expect(cell.height >= 1.0 / 3)
        }
        #expect(scale.cell(scale.fullWidth) == CGSize(width: 8, height: 17))
        // One pixel of a phone is less than half of one on another screen.
        #expect(GridScale(full: CGSize(width: 8, height: 17), scale: 1).pixels(scale.cell(1)) == 1)
    }
}

@Suite struct TerminalKeyModifiersTests {
    private let core = TakoCore(cols: 80, rows: 24)
    private func bytes(_ event: FfiKeyEvent) -> String { String(decoding: core.encodeKey(event: event), as: UTF8.self) }

    @Test func aLetterWithControlOrAlt() {
        #expect(bytes(FfiKeyEvent(typing: "c", modifiers: .control)) == "\u{03}")
        #expect(bytes(FfiKeyEvent(typing: "C", modifiers: .control)) == "\u{03}")
        #expect(bytes(FfiKeyEvent(typing: "b", modifiers: .alt)) == "\u{1b}b")
        #expect(bytes(FfiKeyEvent(typing: " ", modifiers: .control)) == "\u{00}")
        #expect(bytes(FfiKeyEvent(typing: "B", modifiers: .alt)) == "\u{1b}B")
    }

    /// Ctrl+C is on the same key whatever alphabet is on the keyboard.
    @Test func cyrillicLettersAreOnTheirKeys() {
        for (letter, code) in [("с", 3), ("я", 26), ("в", 4), ("к", 18), ("і", 19), ("Д", 12)] {
            let event = FfiKeyEvent(typing: Character(letter), modifiers: .control)
            #expect(core.encodeKey(event: event) == Data([UInt8(code)]), "\(letter)")
        }
    }

    @Test func arrowsWithModifiers() {
        #expect(bytes(FfiKeyEvent(pressing: .up, modifiers: [])) == "\u{1b}[A")
        #expect(bytes(FfiKeyEvent(pressing: .right, modifiers: [.shift, .control])) == "\u{1b}[1;6C")
        #expect(bytes(FfiKeyEvent(pressing: .tab, modifiers: .shift)) == "\u{1b}[Z")
    }
}
