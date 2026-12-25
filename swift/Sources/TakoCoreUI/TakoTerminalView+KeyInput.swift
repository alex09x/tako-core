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

extension TakoTerminalView {
    public func insertText(_ typed: String) {
        guard !typed.isEmpty, !isReadOnly else { return }
        let text = SpaceBar.text(forCommitted: typed)
        if text == "\n" || text == "\r" {
            type { modifiers in
                var event = FfiKeyEvent(pressing: .enter, modifiers: modifiers)
                event.text = "\r"
                return event
            }
        } else if text.count == 1, let character = text.first {
            type { modifiers in
                guard modifiers.isEmpty else { return FfiKeyEvent(typing: character, modifiers: modifiers) }
                return FfiKeyEvent(
                    key: .character,
                    text: text,
                    physicalText: text,
                    unshiftedText: text,
                    shift: false, alt: false, ctrl: false, superKey: false,
                    press: true, repeat: false, composing: false
                )
            }
        } else {
            // A word is no key, so sticky modifiers wait for the next one.
            paste(text: text)
        }
    }

    public func deleteBackward() { press(.backspace) }

    override public func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)) {
            return !isReadOnly && UIPasteboard.general.hasStrings
        }
        if action == #selector(copy(_:)) {
            return core.hasSelection()
        }
        return super.canPerformAction(action, withSender: sender)
    }

    override public func paste(_ sender: Any?) {
        guard !isReadOnly, let string = pasteStringProvider(), !string.isEmpty else { return }
        let before = cutCount
        guard delegate?.terminalView(self, shouldPaste: string) ?? true, cutCount == before else { return }
        paste(text: string)
    }

    override public func copy(_ sender: Any?) {
        guard let text = core.selectedText() else { return }
        copyStringConsumer(text)
    }
}
#endif
