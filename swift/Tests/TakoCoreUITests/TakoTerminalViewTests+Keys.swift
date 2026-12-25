/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

#if canImport(UIKit)
import UIKit
import XCTest
@testable import TakoCoreUI

@MainActor
extension TakoTerminalViewTests {
    private final class MockKey: UIKey {
        private let code: UIKeyboardHIDUsage, flags: UIKeyModifierFlags, typed: String
        init(_ code: UIKeyboardHIDUsage, _ flags: UIKeyModifierFlags = [], typed: String = "") {
            (self.code, self.flags, self.typed) = (code, flags, typed)
            super.init()
        }
        @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }
        override var keyCode: UIKeyboardHIDUsage { code }
        override var modifierFlags: UIKeyModifierFlags { flags }
        override var characters: String { typed }
        override var charactersIgnoringModifiers: String { typed }
    }

    private final class MockPress: UIPress {
        private let pressed: UIKey
        init(_ key: UIKey) { pressed = key }
        override var key: UIKey? { pressed }
    }

    private func host() -> (TakoTerminalView, MockTerminalViewDelegate) {
        let view = TakoTerminalView(frame: CGRect(x: 0, y: 0, width: 800, height: 600))
        let delegate = MockTerminalViewDelegate()
        view.delegate = delegate
        return (view, delegate)
    }

    private func strike(_ view: TakoTerminalView, _ key: MockKey) {
        let press = MockPress(key)
        view.pressesBegan([press], with: nil)
        view.pressesEnded([press], with: nil)
    }

    func testKeysOfAHardwareKeyboard() {
        let (view, delegate) = host()
        let keys: [(MockKey, String)] = [
            (MockKey(.keyboardEscape), "\u{1b}"),
            (MockKey(.keyboardTab), "\t"),
            (MockKey(.keyboardTab, .shift), "\u{1b}[Z"),
            (MockKey(.keyboardUpArrow), "\u{1b}[A"),
            (MockKey(.keyboardLeftArrow, .alternate), "\u{1b}[1;3D"),
            (MockKey(.keyboardRightArrow, [.control, .shift]), "\u{1b}[1;6C"),
            (MockKey(.keyboardHome), "\u{1b}[H"),
            (MockKey(.keyboardPageUp), "\u{1b}[5~"),
            (MockKey(.keyboardDeleteForward), "\u{1b}[3~"),
            (MockKey(.keyboardF5), "\u{1b}[15~"),
            (MockKey(.keyboardC, .control, typed: "c"), "\u{03}"),
            (MockKey(.keyboardC, .control, typed: "с"), "\u{03}"),
            (MockKey(.keyboardB, .alternate, typed: "b"), "\u{1b}b"),
            (MockKey(.keyboardSpacebar, .control, typed: " "), "\u{00}"),
            (MockKey(.keyboardDeleteOrBackspace, .alternate), "\u{1b}\u{7f}"),
        ]
        for (key, bytes) in keys {
            delegate.inputDataReceived = Data()
            strike(view, key)
            XCTAssertEqual(delegate.inputDataReceived, Data(bytes.utf8), "\(key.keyCode.rawValue) \(key.modifierFlags)")
            XCTAssertNil(view.heldKey, "the key is still held")
        }
    }

    /// These come from the text system, with the layout of the keyboard, and
    /// shortcuts belong to the app.
    func testPlainLettersAndCommandsAreLeftToTheSystem() {
        let (view, delegate) = host()
        for key in [MockKey(.keyboardA, typed: "a"), MockKey(.keyboardA, .shift, typed: "A"),
                    MockKey(.keyboardReturnOrEnter, typed: "\r"), MockKey(.keyboardDeleteOrBackspace),
                    MockKey(.keyboardV, .command, typed: "v")] {
            XCTAssertNil(HardwareKey.event(for: key, optionIsAlt: true))
        }
        view.optionIsAlt = false
        strike(view, MockKey(.keyboardL, .alternate, typed: "l"))
        XCTAssertTrue(delegate.inputDataReceived.isEmpty, "Option+L is @ on some keyboards")
    }

    func testAHeldArrowRepeatsUntilItIsReleased() {
        let (view, delegate) = host()
        let window = UIWindow(frame: view.frame)
        window.addSubview(view)
        window.isHidden = false
        XCTAssertTrue(view.becomeFirstResponder())
        let press = MockPress(MockKey(.keyboardDownArrow))
        view.pressesBegan([press], with: nil)
        XCTAssertEqual(delegate.inputDataReceived.count, 3)
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.8))
        let held = delegate.inputDataReceived.count
        XCTAssertGreaterThan(held, 9)
        view.pressesEnded([press], with: nil)
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2))
        XCTAssertEqual(delegate.inputDataReceived.count, held)
        // The end of a press can get lost when the app goes away.
        view.pressesBegan([press], with: nil)
        XCTAssertNotNil(view.heldKey)
        view.handleAppDidEnterBackground()
        XCTAssertNil(view.heldKey)
        // And a key that is held for one session is not for the next.
        for change in [{ view.startOver() }, { view.isReadOnly = true }] {
            view.pressesBegan([press], with: nil)
            XCTAssertNotNil(view.heldKey)
            change()
            XCTAssertNil(view.heldKey)
        }
    }

    func testStickyModifiersAreForOneKey() {
        let (view, delegate) = host()
        view.stickyModifiers = .control
        view.insertText("c")
        XCTAssertEqual(delegate.inputDataReceived, Data([3]))
        XCTAssertEqual(view.stickyModifiers, [])
        XCTAssertEqual(delegate.usedModifiers, 1)
        delegate.inputDataReceived = Data()
        view.insertText("c")
        XCTAssertEqual(delegate.inputDataReceived, Data("c".utf8))

        delegate.inputDataReceived = Data()
        view.stickyModifiers = [.shift, .alt]
        view.press(.left)
        XCTAssertEqual(delegate.inputDataReceived, Data("\u{1b}[1;4D".utf8))
        XCTAssertEqual(delegate.usedModifiers, 2)

        // A word of a suggestion is no key, and they still wait for one.
        delegate.inputDataReceived = Data()
        view.stickyModifiers = .control
        view.insertText("ab")
        XCTAssertEqual(delegate.inputDataReceived, Data("ab".utf8))
        XCTAssertEqual(delegate.usedModifiers, 2)
        view.insertText("c")
        XCTAssertEqual(delegate.inputDataReceived, Data("ab\u{03}".utf8))
        XCTAssertEqual(delegate.usedModifiers, 3)
    }

    /// The row of keys on the screen and a hardware keyboard work together.
    func testStickyModifiersCountForAHardwareKey() {
        let (view, delegate) = host()
        view.optionIsAlt = false
        for (modifier, key, bytes) in [
            (TerminalKeyModifiers.control, MockKey(.keyboardRightArrow), "\u{1b}[1;5C\u{1b}[C"),
            (.control, MockKey(.keyboardC, .control, typed: "c"), "\u{03}\u{03}"),
            (.alt, MockKey(.keyboardLeftArrow, .shift), "\u{1b}[1;4D\u{1b}[1;2D"),
        ] {
            delegate.inputDataReceived = Data()
            view.stickyModifiers = modifier
            strike(view, key)
            strike(view, key)
            XCTAssertEqual(delegate.inputDataReceived, Data(bytes.utf8))
        }
        XCTAssertEqual(delegate.usedModifiers, 3)
        // The letter itself would come from the text system.
        delegate.inputDataReceived = Data()
        view.stickyModifiers = .alt
        strike(view, MockKey(.keyboardB, typed: "b"))
        XCTAssertEqual(delegate.inputDataReceived, Data("\u{1b}b".utf8))
        // A shortcut of the app is not the key that they wait for.
        view.stickyModifiers = .control
        strike(view, MockKey(.keyboardV, .command, typed: "v"))
        XCTAssertEqual(view.stickyModifiers, .control)
    }

    /// The host turns to another session when it gets a key, or hears that a
    /// modifier is used up. The key is not held there, and is not sent there.
    func testAKeyEndsWithTheSessionItWasFor() {
        let (view, delegate) = host()
        let left = MockPress(MockKey(.keyboardLeftArrow)), right = MockPress(MockKey(.keyboardRightArrow))
        delegate.onInput = { view.startOver() }
        view.pressesBegan([left], with: nil)
        XCTAssertEqual(delegate.inputDataReceived, Data("\u{1b}[D".utf8))
        XCTAssertNil(view.heldKey)
        view.pressesBegan([left, right], with: nil)
        XCTAssertEqual(delegate.inputDataReceived.count, 6, "one more key, and not two")
        XCTAssertNil(view.heldKey)
        view.stickyModifiers = .control
        view.pressesBegan([left], with: nil)
        XCTAssertEqual(delegate.usedModifiers, 0, "the next session has heard of it")

        delegate.onInput = nil
        delegate.inputDataReceived = Data()
        var sent = Data()
        delegate.onModifiersUsed = {
            sent = delegate.inputDataReceived
            view.startOver()
        }
        view.stickyModifiers = .control
        view.pressesBegan([left], with: nil)
        XCTAssertEqual(sent, Data("\u{1b}[1;5D".utf8), "it was not sent before")
        XCTAssertEqual(delegate.inputDataReceived, sent)
        XCTAssertNil(view.heldKey)

        // Modifiers wait for a key of their own session.
        delegate.onModifiersUsed = nil
        delegate.usedModifiers = 0
        view.stickyModifiers = .control
        view.startOver()
        view.insertText("c")
        XCTAssertEqual(delegate.inputDataReceived, sent + Data("c".utf8))
        XCTAssertEqual(delegate.usedModifiers, 0)
        sent = delegate.inputDataReceived

        // Nor does a text that was offered to one session go to the next.
        view.pasteStringProvider = { "secret" }
        delegate.onPasteOffer = { view.startOver() }
        view.paste(nil)
        XCTAssertEqual(delegate.offeredPastes, ["secret"])
        XCTAssertEqual(delegate.inputDataReceived, sent)
    }

    /// A program that asked for the keyboard protocol gets the key, and not a
    /// byte that stands for it.
    func testModifiersReachAProgramWithTheKittyProtocol() {
        let (view, delegate) = host()
        view.feed(data: Data("\u{1b}[>1u".utf8))
        view.type("i", modifiers: .control)
        XCTAssertEqual(delegate.inputDataReceived, Data("\u{1b}[105;5u".utf8))
    }

    func testTheHostCanAskBeforeAPaste() {
        let (view, delegate) = host()
        view.pasteStringProvider = { "one\ntwo" }
        delegate.allowsPaste = false
        view.paste(nil)
        XCTAssertEqual(delegate.offeredPastes, ["one\ntwo"])
        XCTAssertTrue(delegate.inputDataReceived.isEmpty)
        view.feed(data: Data("\u{1b}[?2004h".utf8))
        view.paste(text: "one\ntwo")
        XCTAssertEqual(delegate.offeredPastes.count, 1)
        XCTAssertEqual(delegate.inputDataReceived, view.core.encodePaste(text: "one\ntwo"))
        XCTAssertTrue(delegate.inputDataReceived.starts(with: Data("\u{1b}[200~one".utf8)))
    }
}
#endif
