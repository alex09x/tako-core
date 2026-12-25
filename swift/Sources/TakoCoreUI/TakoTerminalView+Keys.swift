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
    /// Presses a key that types no text, such as an arrow. `stickyModifiers`
    /// count as well, and are used up.
    public func press(_ key: FfiKey, modifiers: TerminalKeyModifiers = []) {
        type { FfiKeyEvent(pressing: key, modifiers: modifiers.union($0)) }
    }

    /// Types text as the user would. A single character takes modifiers, so
    /// that `type("c", modifiers: .control)` interrupts a program.
    public func type(_ text: String, modifiers: TerminalKeyModifiers = []) {
        guard !modifiers.isEmpty, text.count == 1, let character = text.first else { return insertText(text) }
        type { FfiKeyEvent(typing: character, modifiers: modifiers.union($0)) }
    }

    /// Pastes without asking the delegate first.
    public func paste(text: String) {
        send(core.encodePaste(text: text))
    }

    /// Sends the key that `event` makes of the sticky modifiers, which it uses
    /// up. The host hears of that last.
    func type(_ event: (TerminalKeyModifiers) -> FfiKeyEvent) {
        guard !isReadOnly else { return }
        let sticky = stickyModifiers
        stickyModifiers = []
        let before = cutCount
        send(core.encodeKey(event: event(sticky)))
        if !sticky.isEmpty, cutCount == before { delegate?.terminalViewDidUseStickyModifiers(self) }
    }

    /// The one way to the program for everything that the user does. The host can
    /// turn to another session when it gets the bytes.
    func send(_ input: Data, reveals: Bool = true) {
        guard !isReadOnly, !input.isEmpty else { return }
        if reveals { revealLiveScreen() }
        delegate?.terminalView(self, sendInputData: input)
        if reveals { notifyScrollPositionIfChanged() }
    }

    private func revealLiveScreen() {
        cancelKineticScroll()
        if viewportOffset > 0 { scrollViewportToBottom() }
    }
}

extension TakoTerminalView {
    // MARK: - A hardware keyboard

    /// A key that is held down and types again and again.
    struct HeldKey {
        let code: UIKeyboardHIDUsage
        let timer: Timer
    }

    /// The text system of iOS brings plain letters, with the layout and its dead
    /// keys. What it does not know comes from here.
    override public func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var others = presses
        let before = cutCount
        for press in presses {
            guard !isReadOnly, cutCount == before, let key = press.key,
                  let event = HardwareKey.event(for: key, sticky: stickyModifiers, optionIsAlt: optionIsAlt)
            else { continue }
            others.remove(press)
            // First, so that the host can end it when it gets the key.
            hold(key.keyCode, event)
            type { _ in event }
        }
        if !others.isEmpty { super.pressesBegan(others, with: event) }
    }

    override public func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        release(presses)
        super.pressesEnded(presses, with: event)
    }

    override public func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        release(presses)
        super.pressesCancelled(presses, with: event)
    }

    /// As fast as the text system repeats a letter.
    private func hold(_ code: UIKeyboardHIDUsage, _ event: FfiKeyEvent) {
        heldKey?.timer.invalidate()
        var event = event
        event.repeat = true
        let timer = Timer(fire: Date(timeIntervalSinceNow: 0.4), interval: 0.05, repeats: true) { [weak self] timer in
            MainActor.assumeIsolated {
                guard let self, self.isFirstResponder else { return timer.invalidate() }
                self.send(self.core.encodeKey(event: event))
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        heldKey = HeldKey(code: code, timer: timer)
    }

    private func release(_ presses: Set<UIPress>) {
        guard let heldKey, presses.contains(where: { $0.key?.keyCode == heldKey.code }) else { return }
        releaseHeldKey()
    }

    func releaseHeldKey() {
        heldKey?.timer.invalidate()
        heldKey = nil
    }
}

/// What a key of a hardware keyboard means to a terminal.
enum HardwareKey {
    private static let named: [UIKeyboardHIDUsage: FfiKey] = [
        .keyboardEscape: .escape, .keyboardTab: .tab,
        .keyboardUpArrow: .up, .keyboardDownArrow: .down,
        .keyboardLeftArrow: .left, .keyboardRightArrow: .right,
        .keyboardHome: .home, .keyboardEnd: .end,
        .keyboardPageUp: .pageUp, .keyboardPageDown: .pageDown,
        .keyboardInsert: .insert, .keyboardDeleteForward: .delete,
        .keyboardF1: .f1, .keyboardF2: .f2, .keyboardF3: .f3, .keyboardF4: .f4,
        .keyboardF5: .f5, .keyboardF6: .f6, .keyboardF7: .f7, .keyboardF8: .f8,
        .keyboardF9: .f9, .keyboardF10: .f10, .keyboardF11: .f11, .keyboardF12: .f12,
    ]
    /// These type something without a modifier, which the text system does.
    private static let namedWithModifiers: [UIKeyboardHIDUsage: FfiKey] = [
        .keyboardReturnOrEnter: .enter, .keypadEnter: .enter, .keyboardDeleteOrBackspace: .backspace,
    ]
    private static let punctuation: [UIKeyboardHIDUsage: Character] = [
        .keyboard0: "0", .keyboardSpacebar: " ", .keyboardHyphen: "-", .keyboardEqualSign: "=",
        .keyboardOpenBracket: "[", .keyboardCloseBracket: "]", .keyboardBackslash: "\\",
        .keyboardSemicolon: ";", .keyboardQuote: "'", .keyboardGraveAccentAndTilde: "`",
        .keyboardComma: ",", .keyboardPeriod: ".", .keyboardSlash: "/",
    ]

    /// The character on this key of an American keyboard.
    static func latin(_ code: UIKeyboardHIDUsage) -> Character? {
        let (first, last) = (UIKeyboardHIDUsage.keyboardA.rawValue, UIKeyboardHIDUsage.keyboardZ.rawValue)
        if (first...last).contains(code.rawValue) {
            return Character(UnicodeScalar(UInt8(97 + code.rawValue - first)))
        }
        let (one, nine) = (UIKeyboardHIDUsage.keyboard1.rawValue, UIKeyboardHIDUsage.keyboard9.rawValue)
        if (one...nine).contains(code.rawValue) {
            return Character(UnicodeScalar(UInt8(49 + code.rawValue - one)))
        }
        return punctuation[code]
    }

    /// Nil if the text system shall type it, or for a shortcut with Command.
    @MainActor
    static func event(for key: UIKey, sticky: TerminalKeyModifiers = [], optionIsAlt: Bool) -> FfiKeyEvent? {
        let flags = key.modifierFlags
        guard !flags.contains(.command) else { return nil }
        var modifiers = sticky
        if flags.contains(.shift) { modifiers.insert(.shift) }
        if flags.contains(.control) { modifiers.insert(.control) }
        if flags.contains(.alternate) { modifiers.insert(.alt) }
        if let name = named[key.keyCode] { return FfiKeyEvent(pressing: name, modifiers: modifiers) }
        if !modifiers.isEmpty, let name = namedWithModifiers[key.keyCode] {
            return FfiKeyEvent(pressing: name, modifiers: modifiers)
        }
        if !optionIsAlt, !sticky.contains(.alt) { modifiers.remove(.alt) }
        guard !modifiers.isDisjoint(with: [.control, .alt]), let latin = latin(key.keyCode) else { return nil }
        // Option and the space bar is a slip of the finger.
        if latin == " ", !modifiers.contains(.control) { return nil }
        let typed = key.charactersIgnoringModifiers
        return FfiKeyEvent(typing: typed.count == 1 ? typed.first! : latin, latin: latin, modifiers: modifiers)
    }
}
#endif
