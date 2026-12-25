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
import UIKit

/// The history moves with the finger, by pixels. The engine scrolls whole rows, so
/// it is asked for the next one further back, and the picture is drawn a part of a
/// row higher. That uncovers the lower edge, which rows from below the viewport
/// fill (`SubCellScrollAccumulator`).
///
/// A `fixedGrid` can be lower than the view. The history fills the room above it, as
/// if the terminal was higher.
extension TakoTerminalView {
    /// The rows that a `fixedGrid` leaves free in the view.
    private var room: Int {
        guard fixedGrid != nil, renderer.metrics.cellHeight > 0 else { return 0 }
        return max(Int(bounds.height / renderer.metrics.cellHeight + 1e-6) - rows, 0)
    }

    /// The rows of the history that are there, above the grid. Output that comes
    /// between the two questions can have moved the viewport further.
    var rowsAbove: Int { min(room, max(scrollbackLength - viewportOffset, 0)) }

    /// The rows that one has to scroll to see the oldest line.
    var hiddenRows: Int { max(scrollbackLength - room, 0) }

    /// More room, or less history: the oldest line is never below the top of the
    /// view. Whoever calls this tells the host.
    func settleHistory() {
        let beyond = presentedScrollRows - CGFloat(hiddenRows)
        if beyond > 0 { _ = shiftHistory(by: -beyond * renderer.metrics.cellHeight) }
    }

    /// How far the terminal is scrolled back, in rows above the live screen, which
    /// is 0. `viewportOffset` is the same without the part of a row.
    public var presentedScrollRows: CGFloat {
        get { presentedRows(at: viewportOffset) }
        set {
            cancelKineticScroll()
            _ = moveHistory(by: (newValue - presentedScrollRows) * renderer.metrics.cellHeight)
        }
    }

    /// Output or a reset can have ended the history meanwhile, and the part of a row
    /// with it.
    private func presentedRows(at offset: Int) -> CGFloat {
        offset == 0 ? 0 : CGFloat(offset) + subCellScroll.presentedRows
    }

    /// Scrolls back by `way` points, or forward if it is negative, and returns what
    /// was left at the oldest line or at the live screen.
    func moveHistory(by way: CGFloat) -> CGFloat {
        let rest = shiftHistory(by: way)
        notifyScrollPositionIfChanged()
        return rest
    }

    /// The same without a word to the host, for a change that is not complete yet.
    func shiftHistory(by way: CGFloat) -> CGFloat {
        let height = renderer.metrics.cellHeight
        guard height > 0, way.isFinite, way != 0 else { return 0 }
        let offset = viewportOffset, place = presentedRows(at: offset)
        let wanted = place + way / height
        var reached = min(max(wanted, 0), CGFloat(hiddenRows))
        // Parts that add up to a row.
        if abs(reached - reached.rounded()) < 1e-6 { reached = reached.rounded() }
        core.scrollViewport(from: offset, to: subCellScroll.present(rows: reached))
        if reached != place { setNeedsDisplay() }
        return (wanted - reached) * height
    }

    /// How much higher the history is drawn, in points and whole pixels.
    var historyShift: CGFloat {
        guard viewportOffset > 0 else { return 0 }
        let scale = effectiveContentScale
        return (subCellScroll.presentedRows * renderer.metrics.cellHeight * scale).rounded() / scale
    }

    func currentRenderFrame() -> FfiRenderFrame {
        frameFetchCount += 1
        frameOverscanRows = 0
        let above = rowsAbove, isBack = viewportOffset > 0
        guard isBack || above > 0 else { return core.renderFrame() }
        // Below, one for the shift and one for the rest of the view.
        let frame = core.renderFrameTaller(rowsAbove: UInt32(above), rowsBelow: isBack ? 2 : 0)
        frameOverscanRows = Int(frame.overscanRows)
        return FfiRenderFrame(snapshot: frame.snapshot, packedCells: frame.packedCells,
                              epoch: frame.epoch, graphemes: frame.graphemes)
    }

    /// The row and the column of the picture below a point, or the nearest ones. It
    /// begins `rowsAbove` rows above the grid, and in the history goes on below it.
    func pictureCell(at point: CGPoint) -> (row: Int, col: Int) {
        let offset = gridWindow?.offset ?? .zero
        let col = Int((point.x + offset.x) / renderer.metrics.cellWidth)
        let row = Int((point.y + offset.y - historyShift) / renderer.metrics.cellHeight)
        let last = rowsAbove + rows + (viewportOffset > 0 ? 1 : -1)
        return (min(max(row, 0), last), min(max(col, 0), cols - 1))
    }

    /// Where the live screen ends, in points from the top of the view.
    var lowerEnd: CGFloat {
        (CGFloat(rowsAbove + rows) + presentedScrollRows) * renderer.metrics.cellHeight - (gridWindow?.offset.y ?? 0)
    }

    /// Fast enough for the display of a phone that draws 120 pictures a second, as
    /// long as something moves.
    static let movingFrameRate = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)

    func setMoving(_ isMoving: Bool) {
        displayLink?.preferredFrameRateRange = isMoving ? Self.movingFrameRate : .default
    }
}
#endif
