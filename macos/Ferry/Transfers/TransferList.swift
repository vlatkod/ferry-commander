// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// All transfers of the app. Everything here comes from the queue: a button only asks for
/// something, and the list shows it once it has happened.
@MainActor
@Observable
final class TransferList {
    enum Stage: Equatable {
        case opening
        case open
        /// The file of the queue can't be used. Its transfers aren't lost.
        case unavailable(QueueOpenError)
        /// The queue has stopped because of a mistake in Freight Commander.
        case failed
    }

    private(set) var stage = Stage.opening
    /// The newest first.
    private(set) var items: [TransferItem] = []
    private(set) var totals = TransferTotals()
    /// The queue can't be saved, for example because the disk is full.
    private(set) var isUnsaved = false
    /// The file of the queue was damaged, and is here now.
    private(set) var damagedFile: String?
    let questions: TransferQuestions

    /// Something that is worth a word to people who use VoiceOver (A11Y-2).
    enum News {
        case started(TransferItem, count: Int)
        case asks(Conflict)
        /// Without those that the user has canceled or skipped. `kept` is the number of
        /// originals that a move has left in place.
        case finished(TransferItem, count: Int, failed: Int, kept: Int = 0)
        /// It ended because the user canceled the rest or skipped everything, and knows.
        case canceled(TransferItem)
        /// It had begun, and `count` transfers have been waiting for the phone for a while.
        case interrupted(TransferItem, count: Int)
        /// The phone is back.
        case continued(TransferItem)

        /// One of those that it is about. `nil` for a question.
        var item: TransferItem? {
            switch self {
            case .started(let item, _), .finished(let item, _, _, _), .canceled(let item), .interrupted(let item, _),
                 .continued(let item): item
            case .asks: nil
            }
        }
    }

    @ObservationIgnored var onNews: (@MainActor (News) -> Void)?
    /// Called when copying starts and when nothing is copied any more.
    @ObservationIgnored var onWorking: (@MainActor (Bool) -> Void)?

    /// Returns when an interruption has lasted long enough to be told. After a short problem
    /// with the connection, the queue goes on by itself.
    @ObservationIgnored private let patience: @Sendable () async throws -> Void
    @ObservationIgnored private let open: @Sendable () async throws -> any TransferQueue
    @ObservationIgnored private var queue: (any TransferQueue)?
    @ObservationIgnored private var following: Task<Void, Never>?
    @ObservationIgnored private var byID: [UInt64: TransferItem] = [:]
    @ObservationIgnored private var operations: [UInt64: Operation] = [:]
    @ObservationIgnored private var waiting: [CheckedContinuation<Void, Never>] = []
    /// Devices that are being ejected.
    @ObservationIgnored private var leaving: Set<DeviceId> = []
    /// The folders of dragged files that somebody waits for, and how to stop their last step.
    @ObservationIgnored private var expected: [String: @Sendable () -> Void] = [:]
    /// The group of what was dragged last.
    @ObservationIgnored private var dragGroup: UInt64?
    /// Dragged to the Finder before the app was opened.
    @ObservationIgnored private var abandoned: Set<UInt64> = []

    private struct Operation {
        var count = 0
        var unfinished = 0
        var failed = 0
        var canceled = 0
        var interrupted = 0
        /// Nothing was copied, because the user chose so.
        var skipped = 0
        var kept = 0
        var isStarted = false
        /// The user was told that it is interrupted.
        var isInterrupted = false
        /// Tells the user soon, unless it goes on by then.
        var interruption: Task<Void, Never>?

        /// Those that say something about how it went.
        var counted: Int { count - canceled - skipped }

        mutating func count(_ transfer: Transfer, _ sign: Int) {
            count += sign
            if !transfer.isFinished { unfinished += sign }
            if transfer.state == .failed { failed += sign }
            if transfer.state == .canceled { canceled += sign }
            if transfer.state == .interrupted { interrupted += sign }
            if transfer.isOnlySkipped { skipped += sign }
            kept += sign * Int(clamping: transfer.kept)
        }
    }

    /// An operation that a change is about.
    private struct Touched {
        let item: TransferItem
        let hadUnfinished: Bool
        var isWorking = false
        /// The user has just canceled something.
        var isCanceled = false
    }

    init(
        now: @escaping @MainActor () -> ContinuousClock.Instant = { .now },
        patience: @escaping @Sendable () async throws -> Void = { try await Task.sleep(for: .seconds(5)) },
        open: @escaping @Sendable () async throws -> any TransferQueue
    ) {
        questions = TransferQuestions(now: now)
        self.patience = patience
        self.open = open
    }

    deinit {
        following?.cancel()
    }

    // MARK: Following the queue

    /// Opens the queue, also again after a problem. Does nothing while it is open.
    func start() {
        guard following == nil else { return }
        stage = .opening
        following = Task { [weak self, open] in
            do {
                let queue = try await open()
                self?.opened(queue)
                try await queue.follow { self?.receive($0) }
                // The app quits.
            } catch is CancellationError {
            } catch let error as QueueOpenError {
                self?.end(.unavailable(error))
            } catch {
                self?.end(.failed)
            }
        }
    }

    private func opened(_ queue: any TransferQueue) {
        self.queue = queue
        damagedFile = queue.damagedFile()
    }

    private func end(_ stage: Stage) {
        following = nil
        queue = nil
        self.stage = stage
        for (id, operation) in operations {
            operation.interruption?.cancel()
            // Nobody would take the message back later.
            if operation.isInterrupted, let item = items.first(where: { $0.group == id }) { onNews?(.continued(item)) }
        }
        // A new queue has new numbers.
        items = []
        byID = [:]
        operations = [:]
        totals = TransferTotals()
        isUnsaved = false
        questions.removeAll()
        onWorking?(false)
        wake()
    }

    func receive(_ change: QueueChange) { receive(change, deliveries: [:]) }

    /// `deliveries` has what else is new.
    private func receive(_ change: QueueChange, deliveries: [UInt64: TransferItem.Delivery]) {
        let isFirst = stage != .open
        let wasWorking = totals.working > 0
        var totals = totals
        var touched: [UInt64: Touched] = [:]
        var new: [TransferItem] = []
        var news: [News] = []

        for reported in change.transfers {
            let known = byID[reported.id]
            let delivery = deliveries[reported.id] ?? known?.delivery ?? firstDelivery(reported)
            let id = known?.group ?? group(reported)
            var operation = operations[id] ?? Operation()
            let hadUnfinished = operation.unfinished > 0 || operation.count == 0
            let wasCanceled = known?.transfer.state == .canceled
            let item: TransferItem
            if let known {
                item = known
                let old = known.transfer
                known.update(reported, delivery)
                totals.replace(old, with: known.transfer)
                operation.count(old, -1)
            } else {
                item = TransferItem(reported, delivery, group: id)
                byID[reported.id] = item
                new.append(item)
                totals.add(item.transfer)
                if isFirst, reported.isDragged { abandoned.insert(reported.id) }
            }
            let transfer = item.transfer
            operation.count(transfer, 1)
            operations[id] = operation
            var change = touched[id] ?? Touched(item: item, hadUnfinished: hadUnfinished)
            if transfer.isWorking { change.isWorking = true }
            if transfer.state == .canceled, !wasCanceled { change.isCanceled = true }
            touched[id] = change
            questions.changed(item)
        }
        if !change.removed.isEmpty { remove(change.removed, &totals) }
        if !new.isEmpty { items.insert(contentsOf: new.reversed(), at: 0) }
        if totals != self.totals { self.totals = totals }
        if change.isUnsaved != isUnsaved { isUnsaved = change.isUnsaved }
        if isFirst { stage = .open }
        dropAbandoned()

        // The first ones aren't news: the user started them before the app was opened.
        for (id, touched) in touched.sorted(by: { $0.key < $1.key }) {
            guard let operation = operations[id] else { continue }
            if operation.unfinished == 0 {
                operations[id]?.isStarted = false
                operations[id]?.isInterrupted = false
                operations[id]?.interruption?.cancel()
                guard touched.hadUnfinished, !isFirst else { continue }
                news.append(result(operation, id, touched))
            } else if touched.isWorking, !operation.isStarted {
                operations[id]?.isStarted = true
                if !isFirst { news.append(.started(touched.item, count: operation.count)) }
            }
            guard operation.unfinished > 0 else { continue }
            if operation.interrupted == 0 {
                operations[id]?.interruption?.cancel()
                operations[id]?.interruption = nil
                // A message from the last time may still be there.
                if operation.isInterrupted || isFirst { news.append(.continued(touched.item)) }
                operations[id]?.isInterrupted = false
            } else if isFirst {
                operations[id]?.isInterrupted = true
            } else if operation.isStarted, !operation.isInterrupted, operation.interruption == nil {
                // Others hadn't begun, so nothing has changed for them.
                operations[id]?.interruption = Task { [weak self, patience] in
                    guard (try? await patience()) != nil, !Task.isCancelled else { return }
                    self?.tellInterrupted(id)
                }
            }
        }
        if let conflict = questions.choose() { news.append(.asks(conflict)) }
        news.forEach { onNews?($0) }
        if wasWorking != (totals.working > 0) { onWorking?(totals.working > 0) }
        wake()
    }

    private func result(_ operation: Operation, _ id: UInt64, _ touched: Touched) -> News {
        // Whoever cancels the rest looks at it. But a failure is never kept back.
        if operation.counted == 0 || touched.isCanceled && operation.failed == 0 { return .canceled(touched.item) }
        // The name of a single one is told, so it has to be the right one.
        var item = touched.item
        if operation.counted == 1, !item.transfer.saysHowItWent {
            item = items.first { $0.group == id && $0.transfer.saysHowItWent } ?? item
        }
        return .finished(item, count: operation.counted, failed: operation.failed, kept: operation.kept)
    }

    private func tellInterrupted(_ id: UInt64) {
        guard let operation = operations[id], operation.interrupted > 0,
              let item = items.last(where: { $0.group == id && $0.transfer.state == .interrupted })
        else { return }
        operations[id]?.interruption = nil
        operations[id]?.isInterrupted = true
        onNews?(.interrupted(item, count: operation.interrupted))
    }

    /// Each dragged file is an operation of its own, because the Finder asks for one after the
    /// other. Those that overlap count as one, or VoiceOver would name each of them.
    private func group(_ transfer: Transfer) -> UInt64 {
        guard transfer.isDragged else { return transfer.operation }
        if let dragGroup, let operation = operations[dragGroup], operation.unfinished > 0 { return dragGroup }
        dragGroup = transfer.operation
        return transfer.operation
    }

    private func remove(_ ids: [UInt64], _ totals: inout TransferTotals) {
        for id in ids {
            guard let item = byID.removeValue(forKey: id) else { continue }
            totals.remove(item.transfer)
            operations[item.group]?.count(item.transfer, -1)
            if operations[item.group]?.count == 0 {
                operations[item.group]?.interruption?.cancel()
                operations[item.group] = nil
            }
            questions.removed(id)
            abandoned.remove(id)
        }
        items.removeAll { byID[$0.id] == nil }
    }

    /// The Finder doesn't wait for these any more.
    private func dropAbandoned() {
        guard !abandoned.isEmpty else { return }
        let items = abandoned.compactMap { byID[$0] }
        queue?.cancel(transfers: items.filter { !$0.transfer.isFinished }.map(\.id))
        queue?.clear(transfers: items.filter(\.transfer.isFinished).map(\.id))
    }

    /// Up to this many that aren't finished: first those that are copied, then those that ask,
    /// then the ones that were added first.
    func mostImportant(_ most: Int) -> [TransferItem] {
        var working: [TransferItem] = [], asking: [TransferItem] = [], others: [TransferItem] = []
        for item in items.reversed() where !item.transfer.isFinished {
            if item.transfer.isWorking { working.append(item) }
            else if item.transfer.isAsking { asking.append(item) }
            else if others.count < most { others.append(item) }
            if working.count == most { break }
        }
        return Array((working + asking + others).prefix(most))
    }

    // MARK: Adding

    /// Adds transfers. They are saved when this returns. Throws `QueueAddError`.
    func add(_ new: NewTransfers) async throws {
        guard let queue else { throw QueueAddError.Stopped }
        guard !leaving.contains(new.device) else { throw QueueAddError.NotConnected }
        try await queue.add(transfers: new)
    }

    // MARK: Importing

    func findNewPhotos(on device: DeviceId) async throws -> any FoundPhotos {
        try await opened().findNewPhotos(on: device)
    }

    /// The app may have just been opened.
    private func opened() async throws -> any TransferQueue {
        while stage == .opening { await change() }
        try Task.checkCancellation()
        guard let queue else { throw QueueAddError.Stopped }
        return queue
    }

    func setSamePhone(paired: DeviceId, answer: SamePhone) async throws {
        try await opened().setSamePhone(paired: paired, answer: answer)
    }

    func samePhones() async throws -> [SamePhoneAnswer] { try await opened().samePhones() }

    func knownPhones(name: String) async throws -> [KnownPhone] { try await opened().knownPhones(name: name) }

    func space(for photos: any FoundPhotos, in folder: String, byDay: Bool) async throws -> ImportSpace {
        guard let queue else { throw QueueAddError.Stopped }
        return try await queue.space(for: photos, in: folder, byDay: byDay)
    }

    /// Like `add`, for what a search has found on this device.
    func importPhotos(
        _ photos: any FoundPhotos, from device: DeviceId, into folder: String, byDay: Bool, deleteOriginals: Bool
    ) async throws {
        guard let queue else { throw QueueAddError.Stopped }
        guard !leaving.contains(device) else { throw QueueAddError.NotConnected }
        try await queue.importPhotos(photos, into: folder, byDay: byDay, deleteOriginals: deleteOriginals)
    }

    /// How much is still to be written to the drive of a folder, by what is in the queue.
    func bytesToCome(onDriveOf folder: String) async -> UInt64 {
        let waiting = items.map(\.transfer).filter { !$0.isFinished && !$0.isToDevice }
            .map { (folder: $0.macFolder, bytes: $0.totalBytes > $0.bytes ? $0.totalBytes - $0.bytes : 0) }
        return await offMain {
            guard let drive = Self.drive(of: folder) else { return 0 }
            var drives: [String: dev_t?] = [:]
            var sum: UInt64 = 0
            for transfer in waiting {
                if drives[transfer.folder] == nil { drives[transfer.folder] = .some(Self.drive(of: transfer.folder)) }
                if drives[transfer.folder] == drive { sum &+= transfer.bytes }
            }
            return sum
        }
    }

    /// A folder for a day may not be there yet, so the one around it counts.
    private nonisolated static func drive(of folder: String) -> dev_t? {
        var path = folder
        while true {
            var info = stat()
            if stat(path, &info) == 0 { return info.st_dev }
            let parent = (path as NSString).deletingLastPathComponent
            if parent == path || parent.isEmpty { return nil }
            path = parent
        }
    }

    /// Announces a transfer that isn't over when the queue is done with it, but only with
    /// `arrived`. `stop` ends what comes after the queue.
    func expect(in macFolder: String, stop: @escaping @Sendable () -> Void) {
        expected[macFolder] = stop
    }

    private func firstDelivery(_ transfer: Transfer) -> TransferItem.Delivery? {
        guard transfer.isFinished, transfer.state != .canceled, expected[transfer.macFolder] != nil else { return nil }
        return .arriving
    }

    /// Says what became of a transfer that was announced with `expect`.
    func arrived(in macFolder: String, _ delivery: TransferItem.Delivery) {
        expected[macFolder] = nil
        guard stage == .open, let item = items.first(where: { $0.transfer.macFolder == macFolder }),
              item.delivery == .arriving
        else { return }
        receive(QueueChange(transfers: [item.reported], removed: [], isUnsaved: isUnsaved), deliveries: [item.id: delivery])
    }

    /// Waits until the queue is done with a transfer to this folder, or it is gone. For one
    /// folder that only one transfer goes to.
    func result(in macFolder: String) async -> Transfer? {
        while stage == .open {
            guard let item = items.first(where: { $0.transfer.macFolder == macFolder }) else {
                await change()
                continue
            }
            while byID[item.id] != nil, !item.reported.isFinished { await change() }
            return byID[item.id]?.reported
        }
        return nil
    }

    private func change() async {
        await withCheckedContinuation { waiting.append($0) }
    }

    private func wake() {
        let waiting = waiting
        self.waiting = []
        waiting.forEach { $0.resume() }
    }

    // MARK: Buttons

    func pause(_ items: [TransferItem]) {
        queue?.pause(transfers: items.filter(\.transfer.canPause).map(\.id))
    }

    func resume(_ items: [TransferItem]) {
        queue?.resume(transfers: items.filter { $0.transfer.state == .paused }.map(\.id))
    }

    func cancel(_ items: [TransferItem]) {
        for item in items where item.delivery == .arriving { expected[item.transfer.macFolder]?() }
        queue?.cancel(transfers: items.filter { !$0.transfer.isFinished && $0.delivery != .arriving }.map(\.id))
    }

    func retry(_ items: [TransferItem]) {
        queue?.retry(transfers: items.filter(\.transfer.canRetry).map(\.id))
    }

    func clear(_ items: [TransferItem]) {
        queue?.clear(transfers: items.filter(\.transfer.isFinished).map(\.id))
    }

    func pauseAll() { pause(items) }
    func resumeAll() { resume(items) }

    /// Failed transfers stay, because they still need a decision.
    func clearCompleted() {
        clear(items.filter { $0.transfer.state == .done || $0.transfer.state == .canceled })
    }

    /// Once the folder can be used again, everything that failed for the same reason goes on.
    func retryAll(like item: TransferItem) {
        let transfer = item.transfer
        retry(items.filter { $0.transfer.macFolder == transfer.macFolder && $0.transfer.error == transfer.error })
    }

    func details(_ item: TransferItem) -> TransferDetails? {
        queue?.details(transfer: item.id)
    }

    // MARK: Conflicts

    /// Does nothing if the question has only just appeared, or isn't there any more.
    func answer(_ conflict: Conflict, _ answer: Answer, all: Bool) {
        guard questions.accepts(conflict), !(conflict.isEarlierCopyMissing && answer == .replace) else { return }
        let parts = conflict.parts(all: all)
        queue?.decide(questions: parts.map(\.question), answer: answer)
        questions.answer(parts)
    }

    /// Looks again for a drive or folder with an earlier copy.
    func tryAgain(_ conflict: Conflict, all: Bool) {
        guard questions.accepts(conflict) else { return }
        let parts = conflict.parts(all: all)
        queue?.retry(transfers: parts.map(\.transfer))
        questions.retry(parts)
    }

    /// Ends everything that was started together with this one (SCR-9).
    func cancelOperation(_ conflict: Conflict) {
        guard questions.accepts(conflict) else { return }
        let together = items.filter { $0.operation == conflict.operation }
        cancel(together)
        questions.answer(conflict.parts(all: true))
    }

    // MARK: Ejecting

    /// Without those that have left the phone already.
    func unfinished(on device: DeviceId) -> [TransferItem] {
        items.filter { !$0.transfer.isFinished && $0.transfer.device == device && $0.delivery != .arriving }
    }

    /// Cancels everything on a device, and returns once nothing uses it any more. Nothing new
    /// can be added for it until `letBack`.
    func letGo(of device: DeviceId) async {
        leaving.insert(device)
        while stage == .open {
            let items = items.filter { $0.transfer.device == device && $0.delivery != .arriving }
            guard items.contains(where: { !$0.transfer.isFinished || $0.transfer.isStopping }) else { return }
            // Again each time, because one may just have been added.
            cancel(items)
            await change()
        }
    }

    func letBack(_ device: DeviceId) {
        leaving.remove(device)
    }
}
