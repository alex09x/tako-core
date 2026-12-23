/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

import Foundation

#if canImport(AppKit) && !targetEnvironment(macCatalyst)
import AppKit

extension TakoTerminalNSView {
    /// The text as the theme has it, or as small as `fixedGrid` needs it here.
    var fittedMetrics: TerminalRenderer.Metrics {
        guard let fixedGrid, bounds.width > 0, bounds.height > 0 else { return themeMetrics }
        let padding = effectivePadding
        let space = CGSize(
            width: bounds.width - padding.left - padding.right,
            height: bounds.height - padding.top - padding.bottom
        )
        return themeMetrics.shrunk(for: fixedGrid, in: space, scale: effectiveContentScale)
    }

    /// The text and the layer that draws it follow the view's size, its
    /// display and `fixedGrid`.
    func fitSurface() {
        let metrics = fittedMetrics
        let drawn = renderer.metrics
        if metrics.cellWidth != drawn.cellWidth || metrics.cellHeight != drawn.cellHeight {
            renderer = TerminalRenderer(metrics: metrics, theme: theme)
            delegate?.terminalViewDidChangePixelMetrics(self)
            rebuildMetalRenderer()
            needsDisplay = true
            updateStickyCommandHeader()
        } else if metalRenderer != nil, effectiveContentScale != metalContentScale {
            rebuildMetalRenderer()
        } else {
            applyMetalLayerGeometry()
        }
    }

    func applyFixedGrid() {
        fitSurface()
        // Without a size of its own yet, the view fits its grid when it gets one.
        guard fixedGrid != nil || (bounds.width > 0 && bounds.height > 0) else { return }
        let fitted = fittedGridLayout(for: bounds.size)
        scheduleGridResize(cols: fitted.cols, rows: fitted.rows, immediate: true)
    }
}
#endif
