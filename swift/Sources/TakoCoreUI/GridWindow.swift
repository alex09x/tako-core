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

/// A grid whose size somebody else has chosen, and the part of it that a view
/// has room for. All lengths are in points.
///
/// A grid that is smaller than the view begins at the top left corner. Of a
/// larger one the view shows the part that begins at `offset`.
struct GridWindow: Equatable {
    let grid: TerminalGridSize
    private(set) var cell: CGSize
    private(set) var view: CGSize
    private(set) var offset: CGPoint = .zero

    init(grid: TerminalGridSize, cell: CGSize, view: CGSize) {
        self.grid = grid
        self.cell = cell
        self.view = view
    }

    var content: CGSize {
        CGSize(width: cell.width * CGFloat(grid.cols), height: cell.height * CGFloat(grid.rows))
    }

    private var last: CGPoint {
        CGPoint(x: max(content.width - view.width, 0), y: max(content.height - view.height, 0))
    }

    private mutating func show(_ point: CGPoint) {
        offset = CGPoint(x: min(max(point.x, 0), last.x), y: min(max(point.y, 0), last.y))
    }

    /// Moves the window over the grid and returns the way that was left when
    /// it came to an edge.
    mutating func move(by way: CGPoint) -> CGPoint {
        let wanted = CGPoint(x: offset.x + way.x, y: offset.y + way.y)
        show(wanted)
        return CGPoint(x: wanted.x - offset.x, y: wanted.y - offset.y)
    }

    /// The view has got another size. What is at its top left corner stays
    /// there if it can.
    mutating func resize(view: CGSize) {
        self.view = view
        show(offset)
    }

    /// The place in the grid, counted in cells, below a point of the view.
    func place(at point: CGPoint) -> CGPoint {
        CGPoint(x: (point.x + offset.x) / cell.width, y: (point.y + offset.y) / cell.height)
    }

    /// Gives the cells another size, with this place of the grid below `point`
    /// if the edges allow it.
    mutating func resize(cell: CGSize, keeping place: CGPoint, at point: CGPoint) {
        self.cell = cell
        show(CGPoint(x: place.x * cell.width - point.x, y: place.y * cell.height - point.y))
    }

    /// Moves the window as little as it takes to show a cell.
    mutating func reveal(row: Int, col: Int) {
        let (x, y) = (CGFloat(col) * cell.width, CGFloat(row) * cell.height)
        show(CGPoint(x: min(max(offset.x, x + cell.width - view.width), x),
                     y: min(max(offset.y, y + cell.height - view.height), y)))
    }
}

/// How large the text of a grid can be in a view, in pixels per column.
struct GridScale: Equatable {
    /// The cell of the theme's own font, in points.
    let full: CGSize
    /// Pixels in a point.
    let scale: CGFloat

    /// The size of the theme.
    var fullWidth: Int { pixels(full) }

    /// The pixels that a column of such cells has, at least one: a screen with
    /// fewer pixels could round it to nothing.
    func pixels(_ cell: CGSize) -> Int { max(Int((cell.width * scale).rounded()), 1) }

    func cell(_ width: Int) -> CGSize {
        let height = (full.height * CGFloat(width) / full.width + 1e-6 * scale).rounded(.down)
        return CGSize(width: CGFloat(width) / scale, height: max(height, 1) / scale)
    }

    /// The largest text with which the whole width of the grid is visible, but
    /// no larger than the theme wants it.
    func wholeWidth(_ grid: TerminalGridSize, in view: CGSize) -> Int {
        let width = (view.width * scale / CGFloat(grid.cols) + 1e-6).rounded(.down)
        return min(max(Int(width), 1), fullWidth)
    }

    /// The same for the height, and never smaller than `wholeWidth`: at least
    /// one side of the grid is always completely visible.
    func wholeHeight(_ grid: TerminalGridSize, in view: CGSize) -> Int {
        let smallest = wholeWidth(grid, in: view)
        let fits = (smallest...fullWidth).last { cell($0).height * CGFloat(grid.rows) <= view.height + 1e-6 }
        return fits ?? smallest
    }

    /// What the user can choose with two fingers: from the whole width to twice
    /// the size of the theme.
    func choices(_ grid: TerminalGridSize, in view: CGSize) -> ClosedRange<Int> {
        wholeWidth(grid, in: view)...(2 * fullWidth)
    }
}
