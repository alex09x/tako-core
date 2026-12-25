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

/// The modifier keys that a terminal knows, for keys that the host presses.
public struct TerminalKeyModifiers: OptionSet, Hashable, Sendable {
    public let rawValue: UInt8
    public init(rawValue: UInt8) { self.rawValue = rawValue }

    public static let shift = TerminalKeyModifiers(rawValue: 1 << 0)
    public static let alt = TerminalKeyModifiers(rawValue: 1 << 1)
    public static let control = TerminalKeyModifiers(rawValue: 1 << 2)
}

extension FfiKeyEvent {
    /// A press of a key that types no text.
    init(pressing key: FfiKey, modifiers: TerminalKeyModifiers, isRepeat: Bool = false) {
        self.init(
            key: key, text: "", physicalText: "", unshiftedText: "",
            shift: modifiers.contains(.shift), alt: modifiers.contains(.alt),
            ctrl: modifiers.contains(.control), superKey: false,
            press: true, repeat: isRepeat, composing: false)
    }

    /// A press of a key that types a character. `latin` is what is on the same
    /// key of an American keyboard: with Control only that one counts, and a
    /// capital letter does not mean Shift.
    init(typing character: Character, latin: Character? = nil, modifiers: TerminalKeyModifiers,
         isRepeat: Bool = false) {
        let plain = String(character).lowercased()
        var shift = modifiers.contains(.shift)
        if !shift, !modifiers.contains(.control) { shift = String(character) != plain }
        let key = latin ?? LatinKeys.key(for: character)
        self.init(
            key: character == " " ? .space : .character,
            text: shift ? plain.uppercased() : plain,
            physicalText: key.map { String($0).lowercased() } ?? plain, unshiftedText: plain,
            shift: shift, alt: modifiers.contains(.alt),
            ctrl: modifiers.contains(.control), superKey: false,
            press: true, repeat: isRepeat, composing: false)
    }
}

/// The software keyboard says which letter was typed and not on which key. For
/// Ctrl+C on a Cyrillic keyboard the terminal has to know that it is the C key.
enum LatinKeys {
    private static let table: [Character: Character] = {
        let latin = Array("qwertyuiop[]asdfghjkl;'zxcvbnm,.`")
        let layouts = ["йцукенгшщзхъфывапролджэячсмитьбюё", "йцукенгшщзхїфівапролджєячсмитьбюґ"]
        var table: [Character: Character] = [:]
        for layout in layouts {
            for (letter, key) in zip(layout, latin) { table[letter] = key }
        }
        return table
    }()

    static func key(for character: Character) -> Character? {
        String(character).lowercased().first.flatMap { table[$0] }
    }
}
