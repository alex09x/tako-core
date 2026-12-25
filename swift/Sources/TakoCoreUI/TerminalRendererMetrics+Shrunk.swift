/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

import CoreGraphics
import CoreText

extension TerminalRenderer.Metrics {
    /// These metrics if `grid` fits into `space` with them. Otherwise the same
    /// text in smaller cells, as large as the space lets them be. A cell has
    /// whole pixels of a display with this `scale`, or a part of one if there
    /// are more cells than pixels: the whole grid fits all the same.
    func shrunk(for grid: TerminalGridSize, in space: CGSize, scale: CGFloat) -> Self {
        // A view can be smaller than its padding.
        let factor = min(
            max(space.width, 1) / (CGFloat(grid.cols) * cellWidth),
            max(space.height, 1) / (CGFloat(grid.rows) * cellHeight)
        )
        guard factor < 1 else { return self }
        func side(_ length: CGFloat) -> CGFloat {
            let pixels = length * factor * scale
            return (pixels < 1 ? pixels : (pixels + 1e-6).rounded(.down)) / scale
        }
        return Self(self, cellWidth: side(cellWidth), cellHeight: side(cellHeight))
    }

    /// The same text in cells of this size.
    init(_ full: Self, cell: CGSize) {
        self.init(full, cellWidth: cell.width, cellHeight: cell.height)
    }

    private init(_ full: Self, cellWidth: CGFloat, cellHeight: CGFloat) {
        let factor = min(cellWidth / full.cellWidth, cellHeight / full.cellHeight)
        func smaller(_ font: CTFont) -> CTFont {
            CTFontCreateCopyWithAttributes(font, CTFontGetSize(font) * factor, nil, nil)
        }
        self.cellWidth = cellWidth
        self.cellHeight = cellHeight
        baseline = full.baseline * factor
        font = smaller(full.font)
        boldFont = smaller(full.boldFont)
        italicFont = smaller(full.italicFont)
        boldItalicFont = smaller(full.boldItalicFont)
        boldIsSynthetic = full.boldIsSynthetic
        boldItalicIsSynthetic = full.boldItalicIsSynthetic
        underlinePosition = full.underlinePosition * factor
        underlineThickness = full.underlineThickness * factor
        hasFontFeatures = full.hasFontFeatures
    }
}
