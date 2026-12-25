/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

import Foundation

#if canImport(UIKit)
import QuartzCore
import UIKit

extension TakoTerminalView {
    /// How large the text of a `fixedGrid` is.
    public enum GridFit: Hashable, Sendable {
        /// The whole width is visible, but the text is never larger than in the
        /// theme.
        case wholeWidth
        /// The whole height is visible, so that the window only moves sideways.
        /// If the text is larger with the whole width, it is that one.
        case wholeHeight
        /// The size that the user has chosen, or the present one.
        case custom
    }

    /// The size of the text of a `fixedGrid`, 1 being that of the theme.
    public var zoom: CGFloat { renderer.metrics.cellWidth / themeMetrics.cellWidth }

    /// Forgets the terminal and its history, and gives it the size of `grid`,
    /// or without one that of the view. The delegate hears nothing more of what
    /// was enqueued before, and what comes after this is drawn for the new size.
    public func startOver(grid: TerminalGridSize? = nil) {
        cutOff(.everything)
        core.clearSelection()
        // A full reset takes the history along.
        enqueue(data: Data("\u{1b}c".utf8))
        if var window = gridWindow {
            _ = window.move(by: CGPoint(x: -window.offset.x, y: -window.offset.y))
            gridWindow = window
        }
        setNeedsDisplay()
        // Last, because the host hears of it and can start over once more then.
        if grid != fixedGrid {
            fixedGrid = grid
        } else if let grid {
            resize(cols: grid.cols, rows: grid.rows)
        } else {
            fitToBounds()
        }
    }

    /// Between the whole width and the size before, as with a double tap. Without
    /// one before, it is that of the whole height or of the theme.
    public func toggleWholeWidth() {
        zoomToggle(at: CGPoint(x: bounds.midX, y: bounds.midY))
    }

    // MARK: - Fitting

    private var gridScale: GridScale {
        GridScale(full: CGSize(width: themeMetrics.cellWidth, height: themeMetrics.cellHeight),
                  scale: effectiveContentScale)
    }

    /// The pixels that a column has now.
    private var columnWidth: Int {
        gridScale.pixels(CGSize(width: renderer.metrics.cellWidth, height: renderer.metrics.cellHeight))
    }

    func applyFixedGrid() {
        cancelKineticScroll()
        endPinch()
        pinchGesture?.isEnabled = fixedGrid != nil
        doubleTapGesture?.isEnabled = fixedGrid != nil
        sizeBefore = nil
        guard let fixedGrid else {
            gridWindow = nil
            draw(with: themeMetrics)
            // The size of the theme again, which the host knows by itself.
            lastReportedZoom = zoom
            fitToBounds()
            return
        }
        pendingResizeWorkItem?.cancel()
        pendingResizeWorkItem = nil
        pendingGridSize = nil
        gridWindow = nil
        resize(cols: fixedGrid.cols, rows: fixedGrid.rows)
        // Last, because the host hears of it and can choose another grid then.
        fitGrid()
    }

    /// The grid of the view's own size, without waiting for it to settle.
    private func fitToBounds() {
        guard fixedGrid == nil else { return }
        pendingResizeWorkItem?.cancel()
        pendingResizeWorkItem = nil
        pendingGridSize = nil
        guard bounds.width > 0, bounds.height > 0 else { return resize(cols: cols, rows: rows) }
        resize(cols: max(Int(bounds.width / renderer.metrics.cellWidth), 1),
               rows: max(Int(bounds.height / renderer.metrics.cellHeight), 1))
    }

    /// Also if the size seems to be the same. A checkpoint of the last session can
    /// have changed that of the engine, and what was enqueued before, such as a
    /// reset, has happened when this returns.
    private func resize(cols: Int, rows: Int) {
        (self.cols, self.rows) = (cols, rows)
        subCellScroll.clear()
        parserCoordinator.resize(cols: cols, rows: rows)
    }

    /// Fits the text and the window after a change of the view, the theme or
    /// `gridFit`.
    func fitGrid() {
        guard let fixedGrid, bounds.width > 0, bounds.height > 0 else { return }
        let scale = gridScale
        let width = switch gridFit {
        case .wholeWidth: scale.wholeWidth(fixedGrid, in: bounds.size)
        case .wholeHeight: scale.wholeHeight(fixedGrid, in: bounds.size)
        // Of the window, because a new theme has its own size in the renderer.
        case .custom: gridWindow.map { scale.pixels($0.cell) } ?? scale.wholeHeight(fixedGrid, in: bounds.size)
        }
        var window = gridWindow ?? GridWindow(grid: fixedGrid, cell: scale.cell(width), view: bounds.size)
        let isNew = gridWindow == nil
        let corner = window.place(at: .zero)
        window.resize(view: bounds.size)
        window.resize(cell: scale.cell(width), keeping: corner, at: .zero)
        if isNew { window.reveal(row: Int(core.cursorRow()), col: 0) }
        gridWindow = window
        draw(withColumnOf: width)
        settleHistory()
        notifyGeometryIfChanged()
    }

    /// The last thing that another size of the view or of the text does. The host can
    /// turn to another session or grid when it hears of the one, and then hears of
    /// the other as it is there.
    private func notifyGeometryIfChanged() {
        notifyScrollPositionIfChanged()
        notifyZoomIfChanged()
    }

    private func draw(withColumnOf width: Int) {
        let isNew = width != columnWidth || renderer.metrics.cellHeight != gridScale.cell(width).height
        if isNew { draw(with: .init(themeMetrics, cell: gridScale.cell(width))) } else { setNeedsDisplay() }
    }

    private func draw(with metrics: TerminalRenderer.Metrics) {
        renderer = TerminalRenderer(metrics: metrics, theme: theme)
        rebuildMetalRenderer(keepingLayer: true)
        setNeedsDisplay()
    }

    /// Keeps the place visible at which something is typed.
    func followCursor() {
        guard !isReadOnly, viewportOffset == 0, pinch == nil, panGesture?.state != .changed,
              var window = gridWindow else { return }
        window.reveal(row: Int(core.cursorRow()), col: Int(core.cursorCol()))
        guard window != gridWindow else { return }
        gridWindow = window
        setNeedsDisplay()
    }

    // MARK: - Places

    /// The row and the column of the grid below a point, or the nearest ones, for a
    /// program that wants to know.
    func cell(at point: CGPoint) -> (row: Int, col: Int) {
        let (row, col) = pictureCell(at: point)
        return (min(max(row - rowsAbove, 0), rows - 1), col)
    }

    /// Where the grid is drawn, in whole pixels.
    var gridOrigin: CGPoint {
        guard let offset = gridWindow?.offset else { return .zero }
        let scale = effectiveContentScale
        return CGPoint(x: -(offset.x * scale).rounded() / scale, y: -(offset.y * scale).rounded() / scale)
    }

    // MARK: - One finger

    /// Moves the terminal under the finger. A window goes first; what is left at its
    /// upper and lower edge scrolls the history or the program. The history is
    /// behind the upper edge, so on the way down it comes first.
    /// `way` is the way of the view over the lines, positive to newer ones.
    func move(by way: CGPoint, at point: CGPoint) {
        let isProgram = scrollsProgram
        var way = way
        let session = cutCount, grid = fixedGrid
        if way.y > 0, !isProgram { way.y = -moveHistory(by: -way.y) }
        // The host has heard of the history. The rest is not for another session or
        // another grid.
        guard cutCount == session, fixedGrid == grid else { return }
        var rest = way
        if var window = gridWindow {
            rest = window.move(by: way)
            if window != gridWindow {
                gridWindow = window
                setNeedsDisplay()
            }
        }
        if isProgram {
            scrollProgram(by: rest.y, at: point)
        } else {
            if rest.y < 0 { rest.y = -moveHistory(by: -rest.y) }
            if rest.y != 0 { stopVertically() }
        }
        if rest.x != 0 { glide.x = 0 }
    }

    /// Whether scrolling is for the program, or for nobody, and not for the history.
    var scrollsProgram: Bool {
        let modes = scrollModes
        return modes.alternateScreen || modes.mouseTracking != .off
    }

    /// A program knows whole lines. What is less than one waits for the next time.
    private func scrollProgram(by way: CGFloat, at point: CGPoint) {
        panAccumulatedY += way
        let height = renderer.metrics.cellHeight
        let lines = Int(panAccumulatedY / height)
        guard lines != 0 else { return }
        panAccumulatedY -= CGFloat(lines) * height
        scroll(lines: abs(lines), direction: lines > 0 ? .down : .up, at: point)
    }
}

extension TakoTerminalView {
    // MARK: - Two fingers

    /// A place in the lines, for a change of the size of the text: its column, and its
    /// row counted from the end of the live screen.
    struct Anchor: Equatable {
        var col: CGFloat = 0
        var fromEnd: CGFloat = 0
    }

    func anchor(at point: CGPoint) -> Anchor {
        let cell = CGSize(width: renderer.metrics.cellWidth, height: renderer.metrics.cellHeight)
        return Anchor(col: (point.x + (gridWindow?.offset.x ?? 0)) / cell.width,
                      fromEnd: (lowerEnd - point.y) / cell.height)
    }

    struct Pinch {
        /// The width of a column when the fingers came down.
        let start: CGFloat
        /// The place that stays between them.
        let place: Anchor
        var point: CGPoint
    }

    func setupGridGestures() {
        let pinch = UIPinchGestureRecognizer(target: self, action: #selector(handlePinch(_:)))
        let doubleTap = UITapGestureRecognizer(target: self, action: #selector(handleDoubleTap(_:)))
        doubleTap.numberOfTapsRequired = 2
        for gesture in [pinch, doubleTap] {
            gesture.isEnabled = false
            addGestureRecognizer(gesture)
        }
        pinchGesture = pinch
        doubleTapGesture = doubleTap
    }

    @objc func handleDoubleTap(_ gesture: UITapGestureRecognizer) {
        zoomToggle(at: gesture.location(in: self))
    }

    private func zoomToggle(at point: CGPoint) {
        guard let fixedGrid, let window = gridWindow else { return }
        let place = anchor(at: point)
        cancelKineticScroll()
        let scale = gridScale
        let whole = scale.wholeWidth(fixedGrid, in: bounds.size)
        let fit: GridFit, width: Int
        if columnWidth != whole {
            sizeBefore = (gridFit, window.cell)
            (fit, width) = (.wholeWidth, whole)
        } else {
            let before = sizeBefore ?? (.wholeHeight, window.cell)
            let wanted = before.fit == .custom
                ? scale.pixels(before.cell) : scale.wholeHeight(fixedGrid, in: bounds.size)
            // Text that is as large as that already grows to the size of the theme.
            (fit, width) = wanted > whole ? (before.fit, wanted) : (.custom, scale.fullWidth)
        }
        chosenFit = fit
        zoomTo(width: width, keeping: place, at: point)
    }

    /// Goes with a `chosenFit`: the host can choose another one when it hears of this.
    private func zoomTo(width: Int, keeping place: Anchor, at point: CGPoint) {
        guard var window = gridWindow else { return }
        let row = CGFloat(rows) + presentedScrollRows - place.fromEnd
        window.resize(cell: gridScale.cell(width), keeping: CGPoint(x: place.col, y: row), at: point)
        gridWindow = window
        draw(withColumnOf: width)
        // A window that is lower than the view does not move. The history does, but
        // whoever sees the live screen goes on seeing it.
        if presentedScrollRows > 0 {
            _ = shiftHistory(by: point.y - (lowerEnd - place.fromEnd * renderer.metrics.cellHeight))
        }
        settleHistory()
        notifyGeometryIfChanged()
    }

    @objc func handlePinch(_ gesture: UIPinchGestureRecognizer) {
        switch gesture.state {
        case .began:
            beginPinch(at: gesture.location(in: self))
        case .changed:
            // With the first finger gone the point would jump to the other one.
            if gesture.numberOfTouches > 1 { pinch?.point = gesture.location(in: self) }
            pinchText(by: gesture.scale, isLast: false)
        case .ended, .cancelled, .failed:
            pinchText(by: gesture.scale, isLast: true)
            endPinch()
        default:
            break
        }
    }

    func beginPinch(at point: CGPoint) {
        guard gridWindow != nil else { return }
        cancelKineticScroll()
        pinch = Pinch(start: renderer.metrics.cellWidth, place: anchor(at: point), point: point)
    }

    /// The picture grows with the fingers. The text is drawn anew when that
    /// begins to show, and at the end.
    func pinchText(by factor: CGFloat, isLast: Bool) {
        guard let pinch, let fixedGrid, let window = gridWindow else { return }
        let choices = gridScale.choices(fixedGrid, in: bounds.size)
        let pixels = effectiveContentScale
        let wanted = min(max(pinch.start * factor * pixels, CGFloat(choices.lowerBound)), CGFloat(choices.upperBound))
        let stretch = wanted / (window.cell.width * pixels)
        if isLast || !(0.8...1.25).contains(stretch) {
            chosenFit = .custom
            zoomTo(width: Int(wanted.rounded()), keeping: pinch.place, at: pinch.point)
        }
        // The host has heard of it and can have changed the grid, which ends this.
        guard self.pinch != nil, let window = gridWindow else { return }
        let rest = isLast ? 1 : wanted / (window.cell.width * pixels)
        let drawn = CGPoint(x: pinch.place.col * window.cell.width - window.offset.x,
                            y: lowerEnd - pinch.place.fromEnd * window.cell.height)
        stretchPicture(by: rest, around: drawn, to: isLast ? drawn : pinch.point)
    }

    func endPinch() {
        guard pinch != nil else { return }
        pinch = nil
        stretchPicture(by: 1, around: .zero, to: .zero)
    }

    /// Shows the last picture larger or smaller, so that what is at `drawn`
    /// comes to `point`.
    private func stretchPicture(by factor: CGFloat, around drawn: CGPoint, to point: CGPoint) {
        guard let metalLayer else { return }
        let center = CGPoint(x: bounds.midX, y: bounds.midY)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        metalLayer.setAffineTransform(CGAffineTransform(
            a: factor, b: 0, c: 0, d: factor,
            tx: point.x - center.x - factor * (drawn.x - center.x),
            ty: point.y - center.y - factor * (drawn.y - center.y)))
        CATransaction.commit()
    }
}
#endif
