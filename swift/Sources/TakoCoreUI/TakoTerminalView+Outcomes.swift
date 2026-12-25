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
import UIKit

extension TakoTerminalView {
    /// Controls whether `OSC 7501 ; ? ST` queues a capability reply on this view's engine.
    public var programStatusProbeReplyEnabled: Bool {
        get { core.isProgramStatusProbeReplyEnabled() }
        set { core.setProgramStatusProbeReplyEnabled(enabled: newValue) }
    }

    /// Current `OSC 7501` status table snapshot.
    public func programStatusSnapshot() -> TerminalProgramStatusSnapshot {
        TerminalProgramStatusSnapshot(ffi: core.programStatusSnapshot())
    }

    public func notifyProgramStatusProcessExited() {
        parserCoordinator.applyProgramStatusLifecycleBarrier(.processExited)
    }

    public func notifyProgramStatusInterrupted() {
        parserCoordinator.applyProgramStatusLifecycleBarrier(.interrupted)
    }

    public func notifyProgramStatusAcknowledged() {
        parserCoordinator.applyProgramStatusLifecycleBarrier(.acknowledged)
    }

    /// Ends what belongs to the role or the session until now: a movement, a
    /// held key, sticky modifiers, and what is under way from the parser.
    func cutOff(_ cut: ParserCut) {
        cutCount += 1
        parserCoordinator.cutOff(cut)
        cancelKineticScroll()
        panAccumulatedY = 0
        releaseHeldKey()
        stickyModifiers = []
    }

    /// Whoever watches does not answer for the terminal, and a new writer not
    /// for what came before.
    private var mayReply: Bool {
        !isReadOnly && ParserCut.allCases.allSatisfy { !parserCoordinator.isCutOff($0) }
    }

    /// Whether an outcome is about the terminal that the host sees now.
    private func isCurrent(_ outcome: FfiFeedOutcome) -> Bool {
        outcome.epoch == core.stateEpoch() && !parserCoordinator.isCutOff(.everything)
    }

    func applyCoordinatorProgramStatus(_ event: TerminalProgramStatusEvent) {
        guard !parserCoordinator.isCutOff(.everything) else { return }
        delegate?.terminalView(self, didUpdateProgramStatus: event)
    }

    private func deliverFeedReplies(_ outcome: FfiFeedOutcome) {
        guard mayReply else { return }
        let batch = TerminalClassifiedReplyBatch(
            replies: outcome.replies.map(TerminalClassifiedReply.init(ffi:)),
            overflowDroppedCount: outcome.replyOverflowCount
        )
        if let classified = onClassifiedReplies {
            if !batch.isEmpty {
                classified(batch)
            }
            return
        }
        if batch.hasOverflowLoss {
            delegate?.terminalView(self, didDropOverflowedReplies: batch.overflowDroppedCount)
        }
        // Again, because the host has heard of the overflow.
        if !outcome.output.isEmpty, mayReply {
            delegate?.terminalView(self, sendDeviceReplyData: outcome.output)
        }
    }

    func applyCheckpointRestore(
        _ restore: TerminalCheckpointRestore,
        restoredStatus: TerminalProgramStatusSnapshot
    ) {
        guard !parserCoordinator.isCutOff(.everything) else { return }
        pendingResizeWorkItem?.cancel()
        pendingResizeWorkItem = nil
        pendingGridSize = nil

        cancelKineticScroll()

        cols = restore.cols
        rows = restore.rows
        subCellScroll.clear()
        // After the size: the host hears of the zoom and can choose another grid.
        if fixedGrid != nil { fixedGrid = TerminalGridSize(cols: restore.cols, rows: restore.rows) }
        // The terminal of the checkpoint had less room for its history.
        settleHistory()
        lastReportedScrollPosition = scrollPosition
        TakoLog.resize.info("checkpoint restored \(restore.cols)×\(restore.rows)")
        setNeedsDisplay()
        // The host can turn to another session in each of these, and before.
        let calls = [
            { self.delegate?.terminalView(self, didRestoreCheckpoint: restore) },
            { self.delegate?.terminalView(self, didUpdateProgramStatus: .restored(restoredStatus)) },
            { self.delegate?.terminalViewDidChangeContent(self) },
        ]
        for call in calls where !parserCoordinator.isCutOff(.everything) { call() }
    }

    func sendQueuedReplies() {
        let drained = core.drainClassifiedReplies(maxReplies: UInt32.max)
        guard mayReply else { return }
        let batch = TerminalClassifiedReplyBatch(
            replies: drained.replies.map(TerminalClassifiedReply.init(ffi:)),
            overflowDroppedCount: drained.overflowDroppedCount
        )
        if let classified = onClassifiedReplies {
            if !batch.isEmpty {
                classified(batch)
            }
            return
        }
        if batch.hasOverflowLoss {
            delegate?.terminalView(self, didDropOverflowedReplies: batch.overflowDroppedCount)
        }
        let queued = batch.combinedData
        if !queued.isEmpty, mayReply {
            delegate?.terminalView(self, sendDeviceReplyData: queued)
        }
    }

    func apply(_ outcomes: [FfiFeedOutcome]) {
        var totalDamage = false
        for outcome in outcomes {
            guard isCurrent(outcome) else {
                parserCoordinator.reclassifyMidRunSuppressedOutcome()
                continue
            }
            deliverFeedReplies(outcome)

            for event in outcome.events {
                guard isCurrent(outcome) else { break }
                switch event {
                case .titleChanged(let title):
                    TakoLog.feed.info("title → \"\(title)\"")
                    delegate?.terminalView(self, didChangeTitle: title)
                case .bell:
                    TakoLog.feed.debug("bell")
                    delegate?.terminalViewDidBell(self)
                case .commandStart:
                    delegate?.terminalViewCommandDidStart(self)
                case .commandEnd(let exitCode):
                    delegate?.terminalView(self, commandDidEnd: exitCode)
                case .clipboardSet(let text):
                    TakoLog.feed.info("OSC 52 → clipboard (\(text.count) chars)")
                    delegate?.terminalView(self, didRequestClipboardCopy: text)
                case .pwdChanged(let url):
                    delegate?.terminalView(self, didChangeWorkingDirectory: url)
                case let .sizeRequest(rows, cols):
                    if let size = TerminalGridSize(cols: Int(cols), rows: Int(rows)) {
                        delegate?.terminalView(self, didRequestGridSize: size)
                    }
                case .promptMark:
                    delegate?.terminalViewPromptMark(self)
                case let .statusSet(status, text):
                    delegate?.terminalView(self, didReportStatus: status, text: text)
                case .statusClear:
                    delegate?.terminalViewDidClearStatus(self)
                case let .programStatusChanged(ffiUpdate, ffiSnapshot):
                    let snapshot = TerminalProgramStatusSnapshot(ffi: ffiSnapshot)
                    delegate?.terminalView(
                        self,
                        didUpdateProgramStatus: .updated(TerminalProgramStatusUpdate(ffi: ffiUpdate), snapshot: snapshot)
                    )
                default:
                    break
                }
            }
            guard isCurrent(outcome) else { continue }
            if outcome.statusOverflowCoalesced, let ffiResync = outcome.statusResyncSnapshot {
                let snapshot = TerminalProgramStatusSnapshot(ffi: ffiResync)
                delegate?.terminalView(
                    self,
                    didUpdateProgramStatus: .overflowCoalesced(
                        fromRevision: outcome.statusOverflowFromRevision,
                        snapshot: snapshot
                    )
                )
            }

            if outcome.hasDamage && !outcome.synchronizedOutputActive {
                totalDamage = true
                setNeedsDisplay()
            }
        }
        if isKineticScrolling || glide != .zero, !kineticMayGoOn { cancelKineticScroll() }
        if redrawHeldBySynchronizedOutput && !core.isSynchronizedOutputActive() {
            redrawHeldBySynchronizedOutput = false
            setNeedsDisplay()
        }
        if totalDamage, !parserCoordinator.isCutOff(.everything) {
            TakoLog.render.debug("damage → setNeedsDisplay (\(outcomes.count) outcomes)")
            followCursor()
            delegate?.terminalViewDidChangeContent(self)
            settleHistory()
            notifyScrollPositionIfChanged()
        }
    }

    func notifyScrollPositionIfChanged() {
        let position = scrollPosition
        guard ScrollNotice.isDue(position, after: lastReportedScrollPosition) else { return }
        lastReportedScrollPosition = position
        delegate?.terminalView(self, didScrollTo: position)
    }

    func notifyZoomIfChanged() {
        let zoom = zoom
        guard zoom != lastReportedZoom else { return }
        lastReportedZoom = zoom
        delegate?.terminalViewDidZoom(self)
    }
}
#endif
