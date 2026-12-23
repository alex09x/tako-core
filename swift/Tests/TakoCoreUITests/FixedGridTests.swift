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
import AppKit
import Metal
import XCTest
@testable import TakoCoreUI

/// A screen whose size somebody else decides keeps its grid in a view of any
/// size. The text gets smaller for that.
@MainActor
final class FixedGridTests: XCTestCase {
    private let grid = TerminalGridSize(cols: 200, rows: 50)!

    private func makeView(_ config: String = "", size: CGSize = CGSize(width: 800, height: 600)) -> TakoTerminalNSView {
        let theme = TerminalTheme.parse(config: "font-family = Menlo\nfont-size = 13\n" + config)
        return TakoTerminalNSView(frame: NSRect(origin: .zero, size: size), theme: theme)
    }

    private func textSize(_ view: TakoTerminalNSView) -> CGFloat {
        CTFontGetSize(view.renderer.metrics.font)
    }

    /// The whole grid is in the view, and with cells a pixel larger it is not.
    /// A click on the last cell is one on the last cell.
    private func assertFilled(_ view: TakoTerminalNSView, line: UInt = #line) {
        let (cols, rows) = (CGFloat(grid.cols), CGFloat(grid.rows))
        XCTAssertEqual([view.cols, view.rows], [grid.cols, grid.rows], line: line)
        let padding = view.effectivePadding
        let width = view.bounds.width - padding.left - padding.right
        let height = view.bounds.height - padding.top - padding.bottom
        XCTAssertLessThanOrEqual(cols * view.cellWidth, width, line: line)
        XCTAssertLessThanOrEqual(rows * view.cellHeight, height, line: line)
        let pixel = 1 / view.effectiveContentScale
        XCTAssertTrue(cols * (view.cellWidth + pixel) > width || rows * (view.cellHeight + pixel) > height,
                      "\(view.cellWidth) x \(view.cellHeight) in \(view.bounds.size)", line: line)
        for side in [view.cellWidth, view.cellHeight] where side > pixel {
            XCTAssertEqual((side / pixel).rounded(), side / pixel, "a cell of half a pixel", line: line)
        }
        let last = view.cellOrigin(row: grid.rows - 1, col: grid.cols - 1)
        let clicked = view.cellAt(NSPoint(x: last.x + view.cellWidth / 2, y: last.y + view.cellHeight / 2))
        XCTAssertEqual([clicked.row, clicked.col], [grid.rows - 1, grid.cols - 1], line: line)
        let font = view.renderer.metrics.font
        XCTAssertLessThanOrEqual(CTFontGetAscent(font) + CTFontGetDescent(font), view.cellHeight, line: line)
        var glyph = CTFontGetGlyphWithName(font, "M" as CFString)
        XCTAssertLessThanOrEqual(CTFontGetAdvancesForGlyphs(font, .horizontal, &glyph, nil, 1),
                                 Double(view.cellWidth) + 0.001, line: line)
        if let drawn = view.metalRenderer?.planner.metrics {
            XCTAssertEqual([drawn.cellWidth, drawn.cellHeight], [view.cellWidth, view.cellHeight], line: line)
            XCTAssertEqual(CTFontGetSize(drawn.font), CTFontGetSize(font), line: line)
        }
    }

    func testTheTextGetsAsSmallAsTheViewNeeds() {
        let view = makeView()
        let full = view.renderer.metrics
        view.fixedGrid = grid
        assertFilled(view)
        XCTAssertLessThan(textSize(view), 13)

        for size in [CGSize(width: 500, height: 600), CGSize(width: 1500, height: 300), CGSize(width: 1200, height: 700)] {
            view.setFrameSize(size)
            assertFilled(view)
        }

        // There is room for more, but nobody asked for larger text.
        view.setFrameSize(CGSize(width: 4000, height: 3000))
        XCTAssertEqual([view.cols, view.rows], [grid.cols, grid.rows])
        XCTAssertEqual([view.cellWidth, view.cellHeight], [full.cellWidth, full.cellHeight])
        XCTAssertEqual(textSize(view), 13)
    }

    func testTheMetalLayerHasTheSameText() throws {
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice(), "no Metal device")
        let shaders = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Sources/TakoCoreUI/Resources/TerminalShaders.metal")
        let library = try device.makeLibrary(source: String(contentsOf: shaders, encoding: .utf8), options: nil)
        TakoTerminalNSView.metalLibraryProviderForTesting = { _ in library }
        defer { TakoTerminalNSView.metalLibraryProviderForTesting = nil }
        let view = makeView()
        view.fixedGrid = grid
        view.setFrameSize(CGSize(width: 1200, height: 700))
        XCTAssertNotNil(view.metalRenderer)
        assertFilled(view)

        // The layer is not made anew while the text stays the same.
        let renderer = view.metalRenderer
        view.setFrameSize(CGSize(width: 1201, height: 701))
        XCTAssertTrue(view.metalRenderer === renderer)
        XCTAssertEqual(view.metalLayer?.frame.size, CGSize(width: 1201, height: 701))
    }

    func testTheProgramGetsTheGridOnceWhateverTheViewDoes() {
        let view = makeView()
        view.layoutSubtreeIfNeeded()
        let fitting = view.fittedGridLayout(for: view.bounds.size)
        let delegate = MockTerminalNSViewDelegate()
        view.delegate = delegate
        func settle() {
            view.flushPendingResizeForTesting()
            view.parserCoordinator.waitForParserQuiescence()
            let applied = expectation(description: "applied")
            DispatchQueue.main.async { applied.fulfill() }
            wait(for: [applied], timeout: 5)
        }
        settle()
        delegate.resizeCount = 0

        view.fixedGrid = grid
        settle()
        XCTAssertEqual([view.core.cols(), view.core.rows()], [200, 50])
        XCTAssertEqual([delegate.lastResizedCols, delegate.lastResizedRows], [200, 50])
        view.setFrameSize(CGSize(width: 500, height: 300))
        view.layout()
        view.viewDidEndLiveResize()
        XCTAssertEqual(view.fittedGridLayout(for: CGSize(width: 90, height: 40)).cols, 200)
        settle()
        XCTAssertEqual(delegate.resizeCount, 1)

        // Then it has as many cells as fit again, in the text of the theme.
        view.setFrameSize(CGSize(width: 800, height: 600))
        view.fixedGrid = nil
        settle()
        XCTAssertEqual([Int(view.core.cols()), Int(view.core.rows())], [fitting.cols, fitting.rows])
        XCTAssertEqual(delegate.resizeCount, 2)
        XCTAssertEqual(textSize(view), 13)
    }

    func testAViewWithoutASizeFitsTheTextLater() {
        let view = makeView("window-padding-y = 20", size: .zero)
        view.fixedGrid = grid
        XCTAssertEqual([view.cols, view.rows], [grid.cols, grid.rows])
        XCTAssertEqual(textSize(view), 13)
        view.setFrameSize(CGSize(width: 800, height: 600))
        assertFilled(view)

        // Smaller than its padding.
        view.setFrameSize(CGSize(width: 3, height: 3))
        XCTAssertGreaterThan(view.cellWidth, 0)
        XCTAssertGreaterThan(view.cellHeight, 0)
        XCTAssertGreaterThan(textSize(view), 0)
    }

    /// More columns than points, and more than pixels. The text in the last
    /// one is in the view all the same.
    func testNoColumnIsLostInANarrowView() throws {
        let view = makeView()
        view.fixedGrid = grid
        view.parserCoordinator.waitForParserQuiescence()
        view.feed(data: Data("\u{1b}[50;200HM\u{1b}[H".utf8))
        for width in [160, 90, 40] {
            view.setFrameSize(CGSize(width: width, height: 600))
            assertFilled(view)
            XCTAssertLessThan(view.cellWidth, 1)

            let metrics = TerminalMetalCellMetrics(view.renderer.metrics, scale: view.effectiveContentScale)
            XCTAssertEqual([metrics.cellWidth, metrics.cellHeight], [view.cellWidth, view.cellHeight])
            let planner = TerminalMetalFramePlanner(metrics: metrics)
            let space = Float(CGFloat(width) * metrics.scale)
            planner.plan(frame: view.core.renderFrame(),
                         viewport: TerminalMetalViewport(drawableWidth: space, drawableHeight: 600 * Float(metrics.scale)))
            let glyph = try XCTUnwrap(planner.glyphInstances.first)
            XCTAssertEqual(planner.glyphInstances.count, 1)
            XCTAssertGreaterThanOrEqual(glyph.destRect.x, metrics.pixelCellWidth * 199 - 1)
            XCTAssertLessThan(glyph.destRect.x, space - Float(view.effectivePadding.left * metrics.scale))
        }
    }

    func testAnotherThemeOrGutterIsFittedToo() {
        let view = makeView("adjust-cell-height = 5\nwindow-padding-x = 12\nwindow-padding-y = 20")
        view.fixedGrid = grid
        assertFilled(view)
        let small = textSize(view)
        view.setFrameSize(CGSize(width: 1500, height: 300))
        assertFilled(view)
        view.setFrameSize(CGSize(width: 800, height: 600))

        view.theme = TerminalTheme.parse(config: "font-family = Menlo\nfont-size = 26")
        assertFilled(view)
        XCTAssertLessThan(textSize(view), 13)

        view.theme = TerminalTheme.parse(config: "font-family = Menlo\nfont-size = 4")
        XCTAssertEqual(textSize(view), 4, "smaller than it has to be, as the theme has it")
        XCTAssertGreaterThan(small, 4)

        view.theme = TerminalTheme.parse(config: "font-family = Menlo\nfont-size = 13")
        view.commandDurationsEnabled = true
        view.layout()
        XCTAssertEqual(view.gridLayout.left, 44)
        assertFilled(view)
    }

    /// Bold, italics and font features look the same in small text.
    func testSmallTextHasTheSameFaces() {
        let view = makeView("font-feature = -calt\nadjust-underline-position = 2")
        let full = view.renderer.metrics
        view.fixedGrid = grid
        let small = view.renderer.metrics
        let factor = CTFontGetSize(small.font) / 13
        for face in [\TerminalRenderer.Metrics.font, \.boldFont, \.italicFont, \.boldItalicFont] {
            let (big, tiny) = (full[keyPath: face], small[keyPath: face])
            XCTAssertEqual(CTFontCopyPostScriptName(tiny), CTFontCopyPostScriptName(big))
            XCTAssertEqual(CTFontGetSize(tiny), CTFontGetSize(big) * factor, accuracy: 0.001)
            XCTAssertEqual(CTFontGetMatrix(tiny).c, CTFontGetMatrix(big).c)
            XCTAssertEqual(CTFontCopyFeatureSettings(tiny), CTFontCopyFeatureSettings(big))
        }
        XCTAssertTrue(small.hasFontFeatures)
        XCTAssertEqual(small.baseline, full.baseline * factor, accuracy: 0.001)
        XCTAssertEqual(small.underlinePosition, full.underlinePosition * factor, accuracy: 0.001)
    }

    /// The last cell of the grid is on screen, and what is drawn there too.
    func testTheLastCellIsDrawn() throws {
        TakoTerminalNSView.isMetalDisabledForTesting = true
        defer { TakoTerminalNSView.isMetalDisabledForTesting = false }
        let view = makeView()
        view.fixedGrid = grid
        view.parserCoordinator.waitForParserQuiescence()
        view.feed(data: Data("\u{1b}[50;200H\u{1b}[48;2;255;0;0m \u{1b}[H".utf8))
        // Each point of the narrow view has eight pixels here, or one of them
        // would show more than the cell.
        for (width, detail) in [(800, 1), (160, 8)] {
            view.setFrameSize(CGSize(width: width, height: 600))
            let image = try XCTUnwrap(NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: width * detail, pixelsHigh: 600 * detail, bitsPerSample: 8,
                samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
                bitsPerPixel: 0))
            image.size = view.bounds.size
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
            view.scheduleRedraw()
            view.draw(view.bounds)
            NSGraphicsContext.restoreGraphicsState()

            let corner = view.cellOrigin(row: 49, col: 199)
            let cell = NSRect(origin: corner, size: CGSize(width: view.cellWidth, height: view.cellHeight))
            XCTAssertTrue(view.bounds.contains(cell))
            let x = Int(cell.midX * CGFloat(detail)), y = Int((600 - cell.midY) * CGFloat(detail))
            let color = try XCTUnwrap(image.colorAt(x: x, y: y))
            XCTAssertGreaterThan(color.redComponent, 0.9)
            XCTAssertLessThan(color.greenComponent, 0.2)
        }

        // Text of another size is drawn at once, without Metal too.
        XCTAssertFalse(view.redrawPending)
        view.setFrameSize(CGSize(width: 500, height: 300))
        XCTAssertTrue(view.redrawPending)
    }

    func testAProgramAsksForAnotherSize() {
        let view = makeView()
        let delegate = MockTerminalNSViewDelegate()
        view.delegate = delegate
        let before = [view.cols, view.rows]
        view.feed(data: Data("\u{1b}[8;50;200t".utf8))
        XCTAssertEqual(delegate.gridSizeRequests, [grid])
        XCTAssertEqual([view.cols, view.rows], before, "the size is up to the host")
    }
}
#endif
