/*
 * tako-core — Terminal engine and TakoCoreUI
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

import Foundation
import XCTest
@testable import TakoCoreUI

/// A host stores a screen without the secrets in it: it finds them with a
/// regular expression, and the engine replaces them.
final class RedactedCheckpointTests: XCTestCase {
    private final class Keys: SecretFinder {
        private let pattern: NSRegularExpression

        init(_ pattern: String) throws {
            self.pattern = try NSRegularExpression(pattern: pattern)
        }

        func find(text: String) -> [FfiTextRange] {
            let whole = NSRange(text.startIndex..., in: text)
            return pattern.matches(in: text, range: whole).map {
                FfiTextRange(start: UInt32($0.range.lowerBound), end: UInt32($0.range.upperBound))
            }
        }
    }

    func testTheMatchesOfARegularExpressionBecomeStars() throws {
        let core = TakoCore(cols: 10, rows: 3)
        // The emoji is two units long for Foundation, and the key is wrapped.
        core.feed(bytes: Data("😀 sk-1234567 é\r\n\u{1b}]2;of sk-1\u{7}ok".utf8))

        let stored = try redactCheckpoint(blob: core.checkpoint(), finder: Keys("sk-[0-9]+"))
        let restored = TakoCore(cols: 10, rows: 3)
        try restored.checkpointImport(blob: stored)
        XCTAssertEqual(restored.bufferText(), "😀 ********** é\nok\n")
        XCTAssertEqual(restored.title(), "of ****")
    }

    func testADamagedCheckpointIsAnError() throws {
        let keys = try Keys("sk-[0-9]+")
        XCTAssertThrowsError(try redactCheckpoint(blob: Data("damaged".utf8), finder: keys))
        XCTAssertThrowsError(try redactCheckpoint(blob: Data(), finder: keys)) { error in
            XCTAssertEqual(error as? TakoCheckpointError, .NullArgument)
        }
    }
}
