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

#if canImport(AppKit) && !targetEnvironment(macCatalyst)
import AppKit
#elseif canImport(UIKit)
import UIKit
#endif

/// Both terminal views hand `bold-is-bright` to their engine: the theme they
/// start with, and every theme assigned later. Bold red (palette 1) takes the
/// theme's bright red (palette 9) only while the theme says so
/// (alex09x/tako#114).
@MainActor
final class BoldIsBrightViewTests: XCTestCase {
    private static let brightRed = (UInt8(0x10), UInt8(0x20), UInt8(0x30))

    private static func theme(boldIsBright: Bool) -> TerminalTheme {
        TerminalTheme.parse(config: "palette = 9=#102030\nbold-is-bright = \(boldIsBright)")
    }

    private static func boldRedIsBright(_ core: TakoCore) -> Bool {
        guard let cell = core.getCell(row: 0, col: 0) else { return false }
        return (cell.fgR, cell.fgG, cell.fgB) == brightRed
    }

    private static let boldRed = Data("\u{1b}[1;31mX".utf8)

    #if canImport(AppKit) && !targetEnvironment(macCatalyst)
    override func setUp() {
        super.setUp()
        _ = NSApplication.shared
        NSApplication.shared.setActivationPolicy(.accessory)
    }

    func testTheMacViewAppliesBoldIsBrightAtInitAndOnEveryThemeChange() {
        TakoTerminalNSView.isMetalDisabledForTesting = true
        defer { TakoTerminalNSView.isMetalDisabledForTesting = false }

        let view = TakoTerminalNSView(
            frame: NSRect(x: 0, y: 0, width: 400, height: 200),
            theme: Self.theme(boldIsBright: true))
        view.core.feed(bytes: Self.boldRed)
        XCTAssertTrue(Self.boldRedIsBright(view.core), "the initial theme turns it on")

        view.theme = Self.theme(boldIsBright: false)
        XCTAssertFalse(Self.boldRedIsBright(view.core), "a theme without it turns it off")

        view.theme = Self.theme(boldIsBright: true)
        XCTAssertTrue(Self.boldRedIsBright(view.core), "a theme with it turns it back on")
    }
    #elseif canImport(UIKit)
    func testTheUIKitViewAppliesBoldIsBrightAtInitAndOnEveryThemeChange() {
        TakoTerminalView.isMetalDisabledForTesting = true
        defer { TakoTerminalView.isMetalDisabledForTesting = false }

        let view = TakoTerminalView(
            frame: CGRect(x: 0, y: 0, width: 400, height: 200),
            theme: Self.theme(boldIsBright: true))
        view.core.feed(bytes: Self.boldRed)
        XCTAssertTrue(Self.boldRedIsBright(view.core), "the initial theme turns it on")

        view.theme = Self.theme(boldIsBright: false)
        XCTAssertFalse(Self.boldRedIsBright(view.core), "a theme without it turns it off")

        view.theme = Self.theme(boldIsBright: true)
        XCTAssertTrue(Self.boldRedIsBright(view.core), "a theme with it turns it back on")
    }
    #endif
}
