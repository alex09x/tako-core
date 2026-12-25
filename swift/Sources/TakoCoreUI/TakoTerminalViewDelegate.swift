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

#if canImport(UIKit)
import UIKit

/// Delegate protocol for `TakoTerminalView`.
@MainActor
public protocol TakoTerminalViewDelegate: AnyObject {
    /// Called when user input (typing, hardware keys, paste, soft keyboard) produces bytes to send to the PTY.
    func terminalView(_ view: TakoTerminalView, sendInputData data: Data)

    /// Called when the terminal engine generates device reply bytes (e.g. DA/DSR/XTVERSION responses) to send to the PTY.
    func terminalView(_ view: TakoTerminalView, sendDeviceReplyData data: Data)

    /// Called when the terminal grid dimensions change.
    func terminalView(_ view: TakoTerminalView, didResizeCols cols: Int, rows: Int)

    /// A checkpoint was restored into the engine, in parser order.
    func terminalView(_ view: TakoTerminalView, didRestoreCheckpoint restore: TerminalCheckpointRestore)

    /// Optional: Called when the terminal window/session title changes.
    func terminalView(_ view: TakoTerminalView, didChangeTitle title: String)

    /// Optional: Called when a bell event occurs.
    func terminalViewDidBell(_ view: TakoTerminalView)

    /// Shell-integration markers used by hosts to expose command activity.
    func terminalViewCommandDidStart(_ view: TakoTerminalView)
    func terminalView(_ view: TakoTerminalView, commandDidEnd exitCode: Int32?)

    /// A remote program asked for text to be put on the clipboard (OSC 52).
    func terminalView(_ view: TakoTerminalView, didRequestClipboardCopy text: String)

    /// The shell reported its working directory (OSC 7).
    func terminalView(_ view: TakoTerminalView, didChangeWorkingDirectory url: String)

    /// The place in the history has changed, as a fraction: 0 is the oldest retained line, 1 is the live screen.
    /// It also does when the history gets longer or shorter, or the view higher or lower.
    func terminalView(_ view: TakoTerminalView, didScrollTo position: Double)

    /// Screen content changed.
    func terminalViewDidChangeContent(_ view: TakoTerminalView)

    /// The shell reached an OSC 133 prompt mark.
    func terminalViewPromptMark(_ view: TakoTerminalView)

    /// A program set explicit pane status via escape sequence (OSC 1337 / OSC 9;5).
    func terminalView(_ view: TakoTerminalView, didReportStatus status: String, text: String?)

    /// A program cleared explicit pane status via escape sequence.
    func terminalViewDidClearStatus(_ view: TakoTerminalView)

    /// Structured `OSC 7501` program status changed, coalesced, or restored from a checkpoint.
    func terminalView(_ view: TakoTerminalView, didUpdateProgramStatus event: TerminalProgramStatusEvent)

    /// The bounded reply queue dropped one or more excess replies while delivering the surviving FIFO prefix.
    func terminalView(_ view: TakoTerminalView, didDropOverflowedReplies count: UInt32)

    /// A program asked for another size of the screen (`CSI 8 ; rows ; cols t`).
    /// Nothing has changed yet: the size is up to the host.
    func terminalView(_ view: TakoTerminalView, didRequestGridSize size: TerminalGridSize)

    /// The user wants to paste. To show the text first, return false and call
    /// `paste(text:)` later. `core.pasteIsUnsafe(text:)` tells whether it could
    /// run something by itself.
    func terminalView(_ view: TakoTerminalView, shouldPaste text: String) -> Bool

    /// A key has used up the `stickyModifiers`.
    func terminalViewDidUseStickyModifiers(_ view: TakoTerminalView)

    /// The text of a `fixedGrid` has got another size, see `zoom`.
    func terminalViewDidZoom(_ view: TakoTerminalView)

    /// The menu for selected text. `suggested` has Copy.
    func terminalView(_ view: TakoTerminalView, editMenuFor text: String,
                      suggested: [UIMenuElement]) -> [UIMenuElement]
}

public extension TakoTerminalViewDelegate {
    func terminalView(_ view: TakoTerminalView, didRestoreCheckpoint restore: TerminalCheckpointRestore) {}
    func terminalView(_ view: TakoTerminalView, didChangeTitle title: String) {}
    func terminalViewDidBell(_ view: TakoTerminalView) {}
    func terminalViewCommandDidStart(_ view: TakoTerminalView) {}
    func terminalView(_ view: TakoTerminalView, commandDidEnd exitCode: Int32?) {}
    func terminalView(_ view: TakoTerminalView, didRequestClipboardCopy text: String) {}
    func terminalView(_ view: TakoTerminalView, didChangeWorkingDirectory url: String) {}
    func terminalView(_ view: TakoTerminalView, didScrollTo position: Double) {}
    func terminalViewDidChangeContent(_ view: TakoTerminalView) {}
    func terminalViewPromptMark(_ view: TakoTerminalView) {}
    func terminalView(_ view: TakoTerminalView, didReportStatus status: String, text: String?) {}
    func terminalViewDidClearStatus(_ view: TakoTerminalView) {}
    func terminalView(_ view: TakoTerminalView, didUpdateProgramStatus event: TerminalProgramStatusEvent) {}
    func terminalView(_ view: TakoTerminalView, didDropOverflowedReplies count: UInt32) {}
    func terminalView(_ view: TakoTerminalView, didRequestGridSize size: TerminalGridSize) {}
    func terminalView(_ view: TakoTerminalView, shouldPaste text: String) -> Bool { true }
    func terminalViewDidUseStickyModifiers(_ view: TakoTerminalView) {}
    func terminalViewDidZoom(_ view: TakoTerminalView) {}
    func terminalView(_ view: TakoTerminalView, editMenuFor text: String,
                      suggested: [UIMenuElement]) -> [UIMenuElement] { suggested }
}
#endif
