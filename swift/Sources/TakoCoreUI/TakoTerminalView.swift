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
import OSLog

#if canImport(UIKit)
import CoreGraphics
import Metal
import QuartzCore
import UIKit
import simd

/// A public production UIKit terminal surface built over `TakoCore` and
/// the shared `MetalTerminalRenderer`.
@MainActor
public class TakoTerminalView: UIView, UIKeyInput {
    public weak var delegate: TakoTerminalViewDelegate?
    /// Optional typed consume-once reply handler. When installed, replies are routed here instead of `sendDeviceReplyData`.
    public var onClassifiedReplies: ((TerminalClassifiedReplyBatch) -> Void)?

    public let core: TakoCore

    /// This view's own parser: every byte fed to the engine goes through it,
    /// off Main, and comes back as outcomes applied here in batch order.
    let parserCoordinator: TerminalParserCoordinator

    public var theme: TerminalTheme {
        didSet {
            themeMetrics = .init(theme: theme)
            renderer = TerminalRenderer(metrics: themeMetrics, theme: theme)
            core.setBaseColors(from: theme)
            core.setDefaultCursorStyle(from: theme)
            core.setGraphemeWidthMethod(from: theme)
            core.setColorScheme(from: theme)
            sendQueuedReplies()
            rebuildMetalRenderer()
            fitGrid()
            updateBlinkTimer()
            setNeedsLayout()
            setNeedsDisplay()
        }
    }
    public internal(set) var renderer: TerminalRenderer
    /// The text as the theme has it, whatever `renderer` makes of it.
    var themeMetrics: TerminalRenderer.Metrics
    public internal(set) var cols: Int = 80
    public internal(set) var rows: Int = 24

    /// Automatically opens the software keyboard when tapped.
    public var autoFocusKeyboardOnTap: Bool = true

    /// Only shows the terminal: nothing that the user does is sent, no query is
    /// answered, and the keyboard stays away. Selecting and copying work.
    public var isReadOnly = false {
        didSet {
            guard isReadOnly != oldValue else { return }
            cutOff(.replies)
            if isReadOnly, isFirstResponder { _ = resignFirstResponder() }
            rebuildMetalRenderer()
        }
    }

    /// Whether the terminal looks as if it had the keyboard, with a filled
    /// cursor and bright text. Nil follows the keyboard. A host with a text
    /// field of its own for what is typed sets it to true.
    public var cursorIsFocused: Bool? {
        didSet { if cursorIsFocused != oldValue { setNeedsDisplay() } }
    }

    // MARK: - Keys (TakoTerminalView+Keys.swift)

    /// Modifiers for the next key only, for a row of keys above the software
    /// keyboard. See `terminalViewDidUseStickyModifiers(_:)`.
    public var stickyModifiers: TerminalKeyModifiers = []
    /// Whether Option on a hardware keyboard is the Alt of the terminal.
    /// Otherwise it types what is printed on the keys, such as `@` on some.
    public var optionIsAlt = true
    var heldKey: HeldKey?
    /// How often the role or the session has changed. A call of the delegate can
    /// do that, and what follows it is not for the new one.
    var cutCount = 0

    // MARK: - A grid of another size (TakoTerminalView+Grid.swift)

    /// The size that the terminal has whatever room the view has for it, as when
    /// watching a session that somebody else types into. The view then shows a
    /// part of it, which moves with one finger and changes its size with two.
    /// Nil fits the grid to the view. The host is not told about a size that it
    /// has set here.
    public var fixedGrid: TerminalGridSize? {
        didSet { if fixedGrid != oldValue { applyFixedGrid() } }
    }
    /// How a `fixedGrid` is fitted. It becomes `.custom` when the user changes
    /// the size of the text.
    public var gridFit: GridFit {
        get { chosenFit }
        set {
            guard newValue != chosenFit else { return }
            chosenFit = newValue
            fitGrid()
        }
    }
    /// `gridFit`, for whoever gives the text its size as well.
    var chosenFit = GridFit.wholeHeight
    var gridWindow: GridWindow?
    /// Where `toggleWholeWidth()` goes back to.
    var sizeBefore: (fit: GridFit, cell: CGSize)?
    var pinch: Pinch?
    var pinchGesture: UIPinchGestureRecognizer?
    var doubleTapGesture: UITapGestureRecognizer?
    /// The way of a coasting window in points a second.
    var glide = CGPoint.zero

    // MARK: - Metal State

    // Set by TakoTerminalView+Metal.swift: read-only outside the module.
    public internal(set) var metalRenderer: MetalTerminalRenderer?
    public internal(set) var metalLayer: CAMetalLayer?
    public internal(set) var metalUnavailableReason: String?
    public internal(set) var lastFrameStatistics: TerminalMetalFrameStatistics?
    public var customShaderErrors: [String] { metalRenderer?.customShaderErrors ?? [] }

    var metalContentScale: CGFloat = 1
    var rendererBuildCount: Int = 0
    var frameFetchCount: Int = 0
    var redrawPending: Bool = false
    var presentationRetryPending: Bool = false
    var unpresentedFrameCount: Int = 0
    var redrawHeldBySynchronizedOutput: Bool = false
    var displayLink: CADisplayLink?

    var pendingResizeWorkItem: DispatchWorkItem?
    var pendingGridSize: (cols: Int, rows: Int)?
    static let resizeSettleDelay: TimeInterval = 0.1

    static var metalLibraryBundle: Bundle { ShaderBundle.resources }
    public static var isMetalDisabledForTesting = false
    public static var metalLibraryProviderForTesting: ((MTLDevice) -> MTLLibrary?)?

    // Cursor blink state
    /// The cursor's blink: lit 0.72 s, out 0.48 s (CursorBlink.swift).
    lazy var blinker = CursorBlinker(
        shouldBlink: { [unowned self] in self.theme.cursorBlink },
        holdsStill: { [unowned self] in self.core.isSynchronizedOutputActive() },
        changed: { [unowned self] in self.setNeedsDisplay() })
    var blinkTimer: Timer? { blinker.timer }
    var blinkStateVisible: Bool { blinker.isLit }

    var pasteStringProvider: () -> String? = { UIPasteboard.general.string }
    var copyStringConsumer: (String) -> Void = { UIPasteboard.general.string = $0 }

    // Gestures & kinetic momentum
    var panGesture: UIPanGestureRecognizer?
    var longPressGesture: UILongPressGestureRecognizer?
    var tapGesture: UITapGestureRecognizer?
    /// What is less than a line of a movement in a program.
    var panAccumulatedY: CGFloat = 0
    /// The part of a row of a place in the history (TakoTerminalView+History.swift).
    var subCellScroll = SubCellScrollAccumulator()
    var frameOverscanRows = 0

    public static var allowOffscreenKineticStepForTesting: Bool = false
    var kineticDeceleration = TerminalKineticDeceleration()
    var kineticDisplayLink: CADisplayLink?
    var kineticTouchLocation: CGPoint = .zero
    var kineticInitialModes: FfiTerminalModes?

    public var isKineticScrolling: Bool {
        kineticDeceleration.isDecelerating
    }

    public var kineticVelocity: Double {
        kineticDeceleration.velocity
    }

    public var isAlternateScreen: Bool { core.modes().alternateScreen }
    public var isAlternateScroll: Bool { core.modes().alternateScroll }

    var isSelecting: Bool = false
    var editMenuInteractionStorage: Any?
    var editMenuInteractionDelegateStorage: Any?

    var lastReportedScrollPosition: Double = 1
    var lastReportedZoom: CGFloat = 1
    let presentationClock = TerminalPresentationClock()
    public var presentationCadence: TerminalPresentationCadence { presentationClock.cadence }

    public var customInputView: UIView? {
        didSet {
            guard customInputView !== oldValue else { return }
            if isFirstResponder {
                reloadInputViews()
            }
        }
    }

    override public var inputView: UIView? {
        get { customInputView }
        set { customInputView = newValue }
    }

    override public var canBecomeFirstResponder: Bool { !isReadOnly }
    public var hasText: Bool { true }

    public var autocapitalizationType: UITextAutocapitalizationType = .none
    public var autocorrectionType: UITextAutocorrectionType = .no
    public var spellCheckingType: UITextSpellCheckingType = .no
    public var smartQuotesType: UITextSmartQuotesType = .no
    public var smartDashesType: UITextSmartDashesType = .no
    public var smartInsertDeleteType: UITextSmartInsertDeleteType = .no
    public var inlinePredictionType: UITextInlinePredictionType = .no

    public init(frame: CGRect = .zero, core: TakoCore? = nil, theme: TerminalTheme = .takoDefault) {
        let initialCore = core ?? TakoCore(cols: 80, rows: 24)
        self.core = initialCore
        self.parserCoordinator = TerminalParserCoordinator(core: initialCore)
        self.theme = theme
        self.themeMetrics = .init(theme: theme)
        self.renderer = TerminalRenderer(metrics: themeMetrics, theme: theme)
        super.init(frame: frame)
        setupView()
        self.core.setBaseColors(from: theme)
        self.core.setDefaultCursorStyle(from: theme)
        self.core.setGraphemeWidthMethod(from: theme)
        self.core.setColorScheme(from: theme)
    }

    public required init?(coder: NSCoder) {
        let initialCore = TakoCore(cols: 80, rows: 24)
        self.core = initialCore
        self.parserCoordinator = TerminalParserCoordinator(core: initialCore)
        self.theme = .takoDefault
        self.themeMetrics = .init(theme: .takoDefault)
        self.renderer = TerminalRenderer(metrics: themeMetrics, theme: .takoDefault)
        super.init(coder: coder)
        setupView()
        self.core.setBaseColors(from: theme)
        self.core.setDefaultCursorStyle(from: theme)
        self.core.setGraphemeWidthMethod(from: theme)
        self.core.setColorScheme(from: theme)
    }

    /// `setNeedsDisplay` is the one redraw entry point every call site
    /// already uses, so the Metal path hangs off it rather than adding a
    /// second, parallel one. (Lost in 5d001fa6's split of this file: from
    /// then on damage, the blink and scrolling drew nothing on the phone.)
    override public func setNeedsDisplay() {
        scheduleRedraw()
        // With Metal owning the pixels the CoreGraphics backing store is
        // dead weight; only the fallback marks it dirty.
        if metalLayer == nil { super.setNeedsDisplay() }
    }

    override public func setNeedsDisplay(_ rect: CGRect) {
        scheduleRedraw()
        if metalLayer == nil { super.setNeedsDisplay(rect) }
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
        // The blinker goes with the view; its last timer finds nobody and stops.
        displayLink?.invalidate()
        kineticDisplayLink?.invalidate()
        kineticDisplayLink = nil
        kineticDeceleration.cancel()
        kineticInitialModes = nil
        heldKey?.timer.invalidate()
        pendingResizeWorkItem?.cancel()
        parserCoordinator.shutDown()
    }

    private func setupView() {
        backgroundColor = .clear
        isOpaque = false
        parserCoordinator.setMainApplicationHandler { [weak self] outcomes in
            MainActor.assumeIsolated { self?.apply(outcomes) }
        }
        parserCoordinator.setCheckpointRestoreWithStatusHandler { [weak self] restore, restoredStatus in
            MainActor.assumeIsolated {
                self?.applyCheckpointRestore(restore, restoredStatus: restoredStatus)
            }
        }
        parserCoordinator.setProgramStatusHandler { [weak self] event in
            MainActor.assumeIsolated { self?.applyCoordinatorProgramStatus(event) }
        }
        parserCoordinator.setResizeHandler { [weak self] cols, rows in
            MainActor.assumeIsolated { self?.applyOrderedResize(cols: cols, rows: rows) }
        }
        rebuildMetalRenderer()

        let tap = UITapGestureRecognizer(target: self, action: #selector(handleTap(_:)))
        addGestureRecognizer(tap)
        self.tapGesture = tap

        let pan = UIPanGestureRecognizer(target: self, action: #selector(handlePan(_:)))
        pan.maximumNumberOfTouches = 1
        addGestureRecognizer(pan)
        self.panGesture = pan

        let longPress = UILongPressGestureRecognizer(target: self, action: #selector(handleLongPress(_:)))
        addGestureRecognizer(longPress)
        self.longPressGesture = longPress
        setupGridGestures()

        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleAppDidEnterBackground),
            name: UIApplication.didEnterBackgroundNotification,
            object: nil
        )

        setupAccessibility()
        startBlinkTimer()
        startKineticDisplayLink()
    }

    private func setupAccessibility() {
        isAccessibilityElement = true
        accessibilityLabel = "Terminal"
        accessibilityIdentifier = "terminal"
        accessibilityTraits = [.updatesFrequently]
    }

    override public var accessibilityValue: String? {
        get { plainText(startRow: 0, maxRows: rows) }
        set { super.accessibilityValue = newValue }
    }
}
#endif
