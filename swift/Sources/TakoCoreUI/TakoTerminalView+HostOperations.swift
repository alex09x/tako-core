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

extension TakoTerminalView {
    public func feed(data: Data) {
        parserCoordinator.feedSynchronously(data)
    }

    public func enqueue(data: Data) {
        parserCoordinator.enqueue(data)
    }

    /// Feeds output and returns when the terminal has taken it and the delegate
    /// has heard what it brought. Read from a connection in a loop with this: a
    /// program that prints faster than that then has to wait.
    public func feed(withoutBlocking data: Data) async {
        parserCoordinator.enqueue(data)
        await parserCoordinator.settle()
    }

    @discardableResult
    public func importCheckpoint(_ blob: Data) throws -> TerminalCheckpointRestore {
        try parserCoordinator.importCheckpoint(blob)
    }

    public func inspectCheckpoint(_ blob: Data) throws -> FfiCheckpointInfo {
        try core.checkpointInspect(blob: blob)
    }

    public var checkpointVersion: UInt32 { core.checkpointVersion() }

    public func supportsCheckpointVersion(_ version: UInt32) -> Bool {
        core.checkpointSupports(version: version)
    }

    public func exportCheckpoint(maxBytes: UInt64 = 64 * 1024 * 1024) throws -> Data {
        try core.checkpointExport(flags: 0, maxBytes: maxBytes)
    }

    public func reset() {
        cancelKineticScroll()
        parserCoordinator.feedSynchronously(Data("\u{001B}c".utf8))
        setNeedsDisplay()
    }

    public var bufferText: String {
        core.bufferText()
    }

    /// From 0 at the oldest line to 1 at the live screen, by pixels while a finger
    /// moves the history. Setting it goes to a whole row, `presentedScrollRows`
    /// does not.
    public var scrollPosition: Double {
        get {
            let rows = presentedScrollRows, length = hiddenRows
            // Output between the two questions can have made it more than there is.
            return length == 0 ? 1 : min(max(1 - Double(rows) / Double(length), 0), 1)
        }
        set {
            guard newValue.isFinite else { return }
            scrollToOffset(Int(((1 - min(max(newValue, 0), 1)) * Double(hiddenRows)).rounded()))
            lastReportedScrollPosition = scrollPosition
        }
    }

    public var viewportOffset: Int {
        Int(core.viewportOffset())
    }

    public var scrollbackLength: Int {
        Int(core.scrollbackLen())
    }

    public func scrollViewportUp(lines: Int = 1) {
        subCellScroll.clear()
        // The oldest lines can be in the room above the grid already.
        let lines = min(max(lines, 1), max(hiddenRows - viewportOffset, 0))
        if lines > 0 { core.scrollViewportUp(lines: UInt32(lines)) }
        setNeedsDisplay()
    }

    public func scrollViewportDown(lines: Int = 1) {
        subCellScroll.clear()
        core.scrollViewportDown(lines: UInt32(max(lines, 1)))
        setNeedsDisplay()
    }

    public func scrollViewportToBottom() {
        cancelKineticScroll()
        subCellScroll.clear()
        core.scrollViewportBottom()
        setNeedsDisplay()
    }

    public func scrollToOffset(_ offset: Int) {
        cancelKineticScroll()
        subCellScroll.clear()
        core.scrollViewport(from: viewportOffset, to: min(offset, hiddenRows))
        setNeedsDisplay()
    }

    public func plainText(startRow: Int = 0, maxRows: Int = 100) -> String {
        let totalRows = Int(core.rows())
        let start = max(startRow, 0)
        guard start < totalRows else { return "" }
        let maxR = max(maxRows, 1)
        return core.getPlainText(startRow: UInt32(start), maxRows: UInt32(maxR))
    }

    public var selectedText: String? {
        core.selectedText()
    }
}
#endif
