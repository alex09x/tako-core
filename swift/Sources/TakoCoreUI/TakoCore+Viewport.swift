/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

extension TakoCore {
    /// Scrolls from one viewport offset to another, by the difference: output that
    /// comes just now moves the viewport as well. A way that ends in the history does
    /// not lead over the live screen. There a full history lets go of the lines that
    /// it has kept for a reader.
    func scrollViewport(from offset: Int, to target: Int) {
        if target <= 0 {
            scrollViewportBottom()
        } else if target > offset {
            scrollViewportUp(lines: UInt32(clamping: target - offset))
        } else if target < offset {
            scrollViewportDown(lines: UInt32(clamping: offset - target))
        }
    }
}

/// When a host hears of another place in the history.
enum ScrollNotice {
    /// Small steps add up first. But the host hears at once whether one of the ends
    /// is there: in a long history the last step to the live screen is that small, and
    /// a button that leads there would stay.
    static func isDue(_ position: Double, after last: Double) -> Bool {
        abs(position - last) > 0.0001 || [0, 1].contains { (position == $0) != (last == $0) }
    }
}
