// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Observation

/// One transfer in the list. Each is observed on its own, so that progress redraws one row
/// and not the whole list.
@MainActor
@Observable
final class TransferItem: Identifiable {
    nonisolated let id: UInt64
    let operation: UInt64
    /// The name to show and to speak. See `SafeText`.
    let name: String
    /// What to show. For a dragged file, the queue is done before everything is.
    private(set) var transfer: Transfer
    private(set) var delivery: Delivery?

    /// What becomes of a dragged file once the queue is done with it.
    enum Delivery: Equatable {
        /// It is on its way from Freight Commander's folder to its place.
        case arriving
        /// The queue has the last word again.
        case over
        case canceled
        case failed(DeliveryProblem)
    }

    /// Those that belong together for VoiceOver, see `TransferList.group`.
    let group: UInt64
    /// What the queue says.
    @ObservationIgnored private(set) var reported: Transfer

    init(_ transfer: Transfer, _ delivery: Delivery? = nil, group: UInt64? = nil) {
        id = transfer.id
        operation = transfer.operation
        name = SafeText.shown(transfer.name)
        self.group = group ?? transfer.operation
        reported = transfer
        self.delivery = delivery
        self.transfer = transfer.with(delivery)
    }

    func update(_ new: Transfer, _ delivery: Delivery? = nil) {
        reported = new
        if delivery != self.delivery { self.delivery = delivery }
        transfer = new.with(delivery)
    }
}

private extension Transfer {
    /// Nothing may take it for done before it has arrived, or if it hasn't.
    func with(_ delivery: TransferItem.Delivery?) -> Transfer {
        switch delivery {
        case nil, .over: self
        case .arriving: with(.verifying, error: nil)
        case .canceled: with(.canceled, error: error)
        case .failed: with(.failed, error: error)
        }
    }

    private func with(_ state: TransferState, error: TransferError?) -> Transfer {
        Transfer(
            id: id, operation: operation, device: device, deviceName: deviceName, name: name, isToDevice: isToDevice,
            deviceFolder: deviceFolder, macFolder: macFolder, moves: moves, state: state, question: question,
            isStopping: isStopping, bytes: bytes, totalBytes: totalBytes, files: files, totalFiles: totalFiles,
            speed: speed, secondsLeft: secondsLeft, copied: copied, skipped: skipped, failed: failed,
            leftOut: leftOut, notShared: notShared, kept: kept, conflicts: conflicts, firstConflict: firstConflict,
            leftovers: leftovers, error: error
        )
    }
}

extension Transfer {
    var isFinished: Bool {
        switch state {
        case .failed, .canceled, .done: true
        default: false
        }
    }

    /// The user chose to copy nothing of it.
    var isOnlySkipped: Bool { state == .done && copied == 0 && skipped > 0 }

    /// It was copied or has failed, and the user didn't end it.
    var saysHowItWent: Bool { isFinished && state != .canceled && !isOnlySkipped }

    /// Something is being copied right now.
    var isWorking: Bool { state == .running || state == .verifying }

    /// Asks something that only the user can answer.
    var isAsking: Bool { state == .asking || state == .earlierCopyMissing }

    /// It would go on by itself if the app stayed open. What waits for a phone or was paused
    /// loses nothing when the app quits.
    var isActive: Bool { isWorking || isAsking || state == .queued }

    var canPause: Bool {
        switch state {
        case .queued, .running, .interrupted, .locked, .notShared: true
        // The queue can't stop the last step of a dragged one.
        case .verifying: !isDragged
        default: false
        }
    }

    /// It goes to the Finder, by way of a folder of the app.
    var isDragged: Bool { FolderGate.isOwn(macFolder) }

    /// A dragged one has nowhere to go any more: the Finder doesn't wait for it.
    var canRetry: Bool { state == .failed && !isDragged }

    /// The folder on the Mac can't be used, so choosing it again can help.
    var needsFolder: Bool { canRetry && (error == .noAccess || error == .targetMissing && !isToDevice) }
}

/// Counts of all transfers. They are kept up to date with each change, because adding up
/// 10,000 transfers five times a second would be a waste.
struct TransferTotals: Equatable {
    private(set) var unfinished = 0
    private(set) var working = 0
    private(set) var active = 0
    private(set) var pausable = 0
    private(set) var paused = 0
    private(set) var asking = 0
    /// Unfinished ones that go to the Finder.
    private(set) var dragged = 0
    private(set) var failed = 0
    private(set) var clearable = 0
    private var bytes: UInt64 = 0
    private var totalBytes: UInt64 = 0
    /// What was finished since nothing was left to do, so that progress never goes back
    /// when one of many files is done.
    private var finishedBytes: UInt64 = 0

    mutating func add(_ transfer: Transfer) { count(transfer, 1) }
    mutating func remove(_ transfer: Transfer) { count(transfer, -1) }

    mutating func replace(_ old: Transfer, with new: Transfer) {
        remove(old)
        add(new)
        if !old.isFinished, new.isFinished { finishedBytes &+= new.totalBytes }
        if unfinished == 0 { finishedBytes = 0 }
    }

    /// Whether quitting changes something for the user. Dragged files are lost to the Finder,
    /// even if they only wait.
    var needsApp: Bool { active > 0 || dragged > 0 }

    /// From 0 to 1, or `nil` if it isn't known.
    var progress: Double? {
        let total = Double(finishedBytes) + Double(totalBytes)
        guard unfinished > 0, total > 0 else { return nil }
        return min(1, (Double(finishedBytes) + Double(bytes)) / total)
    }

    private mutating func count(_ transfer: Transfer, _ sign: Int) {
        if transfer.isWorking { working += sign }
        if transfer.isActive { active += sign }
        if transfer.canPause { pausable += sign }
        if transfer.state == .paused { paused += sign }
        if transfer.isAsking { asking += sign }
        if transfer.state == .failed { failed += sign }
        if transfer.state == .done || transfer.state == .canceled { clearable += sign }
        guard !transfer.isFinished else { return }
        unfinished += sign
        if transfer.isDragged { dragged += sign }
        if sign > 0 {
            bytes &+= transfer.bytes
            totalBytes &+= transfer.totalBytes
        } else {
            bytes &-= transfer.bytes
            totalBytes &-= transfer.totalBytes
        }
    }
}
