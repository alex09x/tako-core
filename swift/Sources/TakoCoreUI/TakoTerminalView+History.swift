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
extension TakoTerminalView {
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
        let height = renderer.metrics.cellHeight
        guard height > 0, way.isFinite, way != 0 else { return 0 }
        let offset = viewportOffset, place = presentedRows(at: offset)
        let wanted = place + way / height
        var reached = min(max(wanted, 0), CGFloat(scrollbackLength))
        // Parts that add up to a row.
        if abs(reached - reached.rounded()) < 1e-6 { reached = reached.rounded() }
        // By rows and not to one: output that comes just now moves it as well.
        let rows = subCellScroll.present(rows: reached) - offset
        if rows > 0 { core.scrollViewportUp(lines: UInt32(rows)) }
        if rows < 0 { core.scrollViewportDown(lines: UInt32(-rows)) }
        if reached != place {
            setNeedsDisplay()
            notifyScrollPositionIfChanged()
        }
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
        guard viewportOffset > 0 else { return core.renderFrame() }
        // One for the shift, and one for the rest of the view below the grid.
        let frame = core.renderFrameOverscan(rowsBelow: 2)
        frameOverscanRows = Int(frame.overscanRows)
        return FfiRenderFrame(snapshot: frame.snapshot, packedCells: frame.packedCells,
                              epoch: frame.epoch, graphemes: frame.graphemes)
    }

    /// Where the grid ends if there is much room below it. In less than a row, the
    /// rows from below go on to the edge of the view.
    var historyClip: CGFloat? {
        guard frameOverscanRows > 0 else { return nil }
        let height = renderer.metrics.cellHeight
        let bottom = gridOrigin.y + CGFloat(rows) * height
        return bounds.height - bottom >= height ? bottom : nil
    }

    /// Fast enough for the display of a phone that draws 120 pictures a second, as
    /// long as something moves.
    static let movingFrameRate = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)

    func setMoving(_ isMoving: Bool) {
        displayLink?.preferredFrameRateRange = isMoving ? Self.movingFrameRate : .default
    }
}
#endif
