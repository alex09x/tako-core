/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

import CoreGraphics
import Foundation
import QuartzCore

#if canImport(UIKit)
import UIKit

extension TakoTerminalView {
    @objc func handleTap(_ gesture: UITapGestureRecognizer) {
        cancelKineticScroll()
        if autoFocusKeyboardOnTap, !isReadOnly, !isFirstResponder {
            _ = becomeFirstResponder()
        }
        if core.hasSelection() {
            core.clearSelection()
            setNeedsDisplay()
        }
    }

    @objc func handlePan(_ gesture: UIPanGestureRecognizer) {
        guard !isSelecting else { return }
        if fixedGrid != nil { return panWindow(gesture) }
        let translation = gesture.translation(in: self)
        let cellH = renderer.metrics.cellHeight
        let cellW = renderer.metrics.cellWidth
        guard cellH > 0, cellW > 0 else { return }

        switch gesture.state {
        case .began:
            cancelKineticScroll()
            panAccumulatedY = 0
        case .changed:
            panAccumulatedY += translation.y
            gesture.setTranslation(.zero, in: self)

            let lines = Int(abs(panAccumulatedY) / cellH)
            if lines >= 1 {
                scroll(lines: lines, direction: panAccumulatedY > 0 ? .up : .down, at: gesture.location(in: self))
                panAccumulatedY = panAccumulatedY.truncatingRemainder(dividingBy: cellH)
            }
        case .ended:
            let velocityY = gesture.velocity(in: self).y
            let point = gesture.location(in: self)
            panAccumulatedY = 0
            startKineticScroll(initialVelocityY: Double(velocityY), location: point)
        case .cancelled, .failed:
            panAccumulatedY = 0
            cancelKineticScroll()
        default:
            panAccumulatedY = 0
            cancelKineticScroll()
        }
    }

    /// The modes that decide what scrolling does. Someone who only watches
    /// scrolls the history and never the program.
    var scrollModes: FfiTerminalModes {
        var modes = core.modes()
        if isReadOnly {
            modes.mouseTracking = .off
            modes.alternateScroll = false
        }
        return modes
    }

    @discardableResult
    func scroll(lines: Int, direction: TerminalPanDirection, at point: CGPoint) -> Bool {
        let (row, col) = cell(at: point)
        return performTouchScrollAction(TerminalTouchScrollDecision.decide(
            lines: lines,
            direction: direction,
            modes: scrollModes,
            touchCol: col,
            touchRow: row,
            core: core
        ))
    }

    private func panWindow(_ gesture: UIPanGestureRecognizer) {
        let point = gesture.location(in: self)
        switch gesture.state {
        case .began:
            cancelKineticScroll()
            panAccumulatedY = 0
        case .changed:
            let way = gesture.translation(in: self)
            gesture.setTranslation(.zero, in: self)
            moveWindow(by: CGPoint(x: -way.x, y: -way.y), at: point)
        case .ended:
            let velocity = gesture.velocity(in: self)
            guard hypot(velocity.x, velocity.y) >= TerminalKineticDeceleration.defaultMinimumVelocity else { return }
            kineticTouchLocation = point
            kineticInitialModes = core.modes()
            glide = CGPoint(x: -velocity.x, y: -velocity.y)
            kineticDisplayLink?.isPaused = false
        default:
            cancelKineticScroll()
        }
    }

    /// One step of a window that coasts after the finger has left.
    func stepGlide(deltaTime: TimeInterval) {
        guard !isSelecting, kineticMayGoOn else { return cancelKineticScroll() }
        moveWindow(by: CGPoint(x: glide.x * deltaTime, y: glide.y * deltaTime), at: kineticTouchLocation)
        let decay = pow(TerminalKineticDeceleration.defaultDecelerationRate, deltaTime * 1000)
        glide = CGPoint(x: glide.x * decay, y: glide.y * decay)
        if hypot(glide.x, glide.y) < TerminalKineticDeceleration.defaultStopVelocity { cancelKineticScroll() }
    }

    @objc func handleLongPress(_ gesture: UILongPressGestureRecognizer) {
        let point = gesture.location(in: self)
        guard renderer.metrics.cellWidth > 0, renderer.metrics.cellHeight > 0 else { return }

        let (row, col) = cell(at: point)

        switch gesture.state {
        case .began:
            cancelKineticScroll()
            isSelecting = true
            core.startSelection(row: UInt32(row), col: UInt32(col), mode: .linear)
            setNeedsDisplay()
        case .changed:
            if isSelecting {
                core.extendSelection(row: UInt32(row), col: UInt32(col))
                setNeedsDisplay()
            }
        case .ended:
            isSelecting = false
            if core.hasSelection() {
                // Without the keyboard the menu does as well.
                let activated = isReadOnly || isFirstResponder || becomeFirstResponder()
                if activated {
                    showEditMenu(at: point)
                }
            }
        case .cancelled, .failed:
            isSelecting = false
        default:
            break
        }
    }

    func startKineticDisplayLink() {
        guard kineticDisplayLink == nil else { return }
        let proxy = KineticDisplayLinkProxy()
        proxy.owner = self
        let link = CADisplayLink(target: proxy, selector: #selector(KineticDisplayLinkProxy.tick(_:)))
        link.isPaused = true
        link.add(to: .main, forMode: .common)
        kineticDisplayLink = link
    }

    func stopKineticDisplayLink() {
        kineticDisplayLink?.invalidate()
        kineticDisplayLink = nil
    }

    final class KineticDisplayLinkProxy: NSObject {
        weak var owner: TakoTerminalView?

        @objc func tick(_ link: CADisplayLink) {
            MainActor.assumeIsolated { owner?.kineticDisplayLinkFired(link) }
        }
    }

    public func startKineticScroll(initialVelocityY: Double, location: CGPoint) {
        cancelKineticScroll()
        guard window != nil || Self.allowOffscreenKineticStepForTesting else { return }
        guard !isSelecting else { return }

        let modes = core.modes()
        kineticInitialModes = modes
        kineticTouchLocation = location
        kineticDeceleration = TerminalKineticDeceleration(initialVelocity: initialVelocityY)

        if kineticDeceleration.isDecelerating {
            kineticDisplayLink?.isPaused = false
        }
    }

    /// A movement that goes on by itself ends when the program below it changes
    /// what scrolling does.
    var kineticMayGoOn: Bool {
        guard let initial = kineticInitialModes else { return true }
        let modes = core.modes()
        return modes.alternateScreen == initial.alternateScreen
            && modes.mouseTracking == initial.mouseTracking
            && modes.alternateScroll == initial.alternateScroll
            && modes.cursorKeyAppMode == initial.cursorKeyAppMode
            && (isReadOnly || !core.isSynchronizedOutputActive())
    }

    /// There is nothing more above or below. A window can still coast sideways.
    private func stopVertically() {
        guard glide.x != 0 else { return cancelKineticScroll() }
        glide.y = 0
    }

    public func cancelKineticScroll() {
        glide = .zero
        kineticDeceleration.cancel()
        kineticDisplayLink?.isPaused = true
        kineticInitialModes = nil
    }

    @objc func handleAppDidEnterBackground() {
        cancelKineticScroll()
        releaseHeldKey()
    }

    func kineticDisplayLinkFired(_ link: CADisplayLink) {
        guard kineticDeceleration.isDecelerating || glide != .zero else {
            kineticDisplayLink?.isPaused = true
            return
        }
        let dt: TimeInterval
        if link.targetTimestamp > link.timestamp {
            dt = link.targetTimestamp - link.timestamp
        } else {
            dt = 1.0 / 60.0
        }
        let clampedDt = min(max(dt, 1.0 / 120.0), 1.0 / 15.0)
        if glide != .zero { return stepGlide(deltaTime: clampedDt) }
        stepKineticScroll(deltaTime: clampedDt)
    }

    @discardableResult
    public func stepKineticScroll(deltaTime: TimeInterval) -> Bool {
        guard kineticDeceleration.isDecelerating else {
            cancelKineticScroll()
            return false
        }
        guard window != nil || Self.allowOffscreenKineticStepForTesting else {
            cancelKineticScroll()
            return false
        }
        guard !isSelecting else {
            cancelKineticScroll()
            return false
        }

        let cellH = renderer.metrics.cellHeight
        let cellW = renderer.metrics.cellWidth
        guard cellH > 0, cellW > 0 else {
            cancelKineticScroll()
            return false
        }

        guard kineticMayGoOn else {
            cancelKineticScroll()
            return false
        }

        guard let (lines, direction) = kineticDeceleration.step(deltaTime: deltaTime, cellHeight: Double(cellH)) else {
            if !kineticDeceleration.isDecelerating {
                cancelKineticScroll()
            }
            return false
        }

        let progressed = scroll(lines: lines, direction: direction, at: kineticTouchLocation)
        if !kineticDeceleration.isDecelerating {
            cancelKineticScroll()
        }
        return progressed
    }

    @discardableResult
    func performTouchScrollAction(_ action: TerminalTouchScrollAction) -> Bool {
        switch action {
        case .scrollViewportUp(let l):
            scrollViewportUp(lines: l)
            notifyScrollPositionIfChanged()
            if viewportOffset >= scrollbackLength {
                stopVertically()
                return false
            }
            return true
        case .scrollViewportDown(let l):
            scrollViewportDown(lines: l)
            notifyScrollPositionIfChanged()
            if viewportOffset <= 0 {
                // A window that coasts goes on through the rest of the screen.
                if glide == .zero { cancelKineticScroll() }
                return false
            }
            return true
        case .sendInput(let data):
            send(data, reveals: false)
            return !data.isEmpty
        case .none:
            stopVertically()
            return false
        }
    }

    func showEditMenu(at point: CGPoint) {
        let rect = CGRect(origin: point, size: CGSize(width: 1, height: 1))
        if #available(iOS 16.0, *) {
            let interaction: UIEditMenuInteraction
            if let existing = editMenuInteractionStorage as? UIEditMenuInteraction {
                interaction = existing
            } else {
                let menuDelegate = TakoTerminalViewEditMenuDelegate(terminalView: self)
                editMenuInteractionDelegateStorage = menuDelegate
                interaction = UIEditMenuInteraction(delegate: menuDelegate)
                addInteraction(interaction)
                editMenuInteractionStorage = interaction
            }
            let config = UIEditMenuConfiguration(identifier: nil, sourcePoint: point)
            interaction.presentEditMenu(with: config)
        } else {
            let menu = UIMenuController.shared
            menu.showMenu(from: self, rect: rect)
        }
    }
}
#endif
