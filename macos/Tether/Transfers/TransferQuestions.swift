// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Observation

/// What the conflict dialog shows at one moment. An answer is only for the questions in here,
/// so nobody can answer something that wasn't on the screen.
struct Conflict: Equatable {
    struct Part: Equatable {
        let transfer: UInt64
        let question: TransferQuestion
        /// Files whose names are taken.
        let files: UInt64
    }

    let first: Part
    /// The other transfers of the same operation that ask the same.
    let others: [Part]
    let operation: UInt64
    /// The names are safe to show.
    let name: String
    let folder: String
    /// The first file in the way, if the transfer is a folder.
    let firstFile: String?
    /// See `TransferState.earlierCopyMissing`.
    let isEarlierCopyMissing: Bool

    func files(all: Bool) -> UInt64 {
        first.files + (all ? others.reduce(0) { $0 + $1.files } : 0)
    }

    func parts(all: Bool) -> [Part] { all ? [first] + others : [first] }
}

/// Chooses which question the dialog shows.
@MainActor
@Observable
final class TransferQuestions {
    private(set) var current: Conflict?

    /// How long a new question ignores clicks and keys, from the moment when it can be seen. They could have been meant for the
    /// one before it, or for what the dialog has covered.
    static let pause = Duration.milliseconds(700)

    @ObservationIgnored private let now: @MainActor () -> ContinuousClock.Instant
    @ObservationIgnored private var shownSince: ContinuousClock.Instant?
    @ObservationIgnored private var asking: [UInt64: TransferItem] = [:]
    /// Answered, but the queue hasn't said yet that it has understood.
    @ObservationIgnored private var answered: [UInt64: TransferQuestion] = [:]
    /// Tried again. The same question may come back, and has to be shown then.
    @ObservationIgnored private var retried: Set<UInt64> = []

    init(now: @escaping @MainActor () -> ContinuousClock.Instant) {
        self.now = now
    }

    func changed(_ item: TransferItem) {
        retried.remove(item.id)
        guard item.transfer.isAsking, item.transfer.question != nil else { return removed(item.id) }
        asking[item.id] = item
        if answered[item.id] != item.transfer.question { answered[item.id] = nil }
    }

    func removed(_ id: UInt64) {
        asking[id] = nil
        answered[id] = nil
        retried.remove(id)
    }

    func removeAll() {
        asking = [:]
        answered = [:]
        retried = []
        choose()
    }

    /// Call this after all changes that came together. Returns a question that wasn't there
    /// before.
    @discardableResult
    func choose() -> Conflict? {
        guard !asking.isEmpty else {
            if current != nil { current = nil }
            return nil
        }
        let open = asking.values
            .filter { answered[$0.id] == nil && !retried.contains($0.id) }
            .sorted { $0.id < $1.id }
        // The one on the screen stays there as long as it is open.
        let first = open.first { $0.id == current?.first.transfer } ?? open.first
        let next = first.flatMap { Self.conflict($0, among: open) }
        guard next != current else { return nil }
        let isNew = next != nil && next?.first.question != current?.first.question
        current = next
        if isNew { shownSince = nil }
        return isNew ? next : nil
    }

    private static func conflict(_ item: TransferItem, among open: [TransferItem]) -> Conflict? {
        func part(_ item: TransferItem) -> Conflict.Part? {
            item.transfer.question.map {
                Conflict.Part(transfer: item.id, question: $0, files: max(1, item.transfer.conflicts))
            }
        }
        guard let first = part(item) else { return nil }
        let transfer = item.transfer
        let same = open.filter {
            $0.id != item.id && $0.operation == item.operation && $0.transfer.state == transfer.state
        }
        let folder = transfer.isToDevice ? transfer.deviceFolder.components().last : PathNames.split(transfer.macFolder).last
        // The path begins with the name of the transfer. A file has nothing more.
        let file = transfer.firstConflict.map(PathNames.split) ?? []
        return Conflict(
            first: first, others: same.compactMap(part), operation: item.operation,
            name: item.name, folder: folder.map(SafeText.shown) ?? "/",
            firstFile: file.count > 1 ? file.last.map(SafeText.shown) : nil,
            isEarlierCopyMissing: transfer.state == .earlierCopyMissing
        )
    }

    /// Call this when a question is on the screen. Until then, nothing can be an answer to it:
    /// it may have to wait behind another dialog.
    func shown(_ conflict: Conflict) {
        guard shownSince == nil, conflict.first.question == current?.first.question else { return }
        shownSince = now()
    }

    var isShown: Bool { shownSince != nil }

    /// Whether what the user just did can be about this question.
    func accepts(_ conflict: Conflict) -> Bool {
        guard let shownSince, conflict.first.question == current?.first.question else { return false }
        return now() - shownSince >= Self.pause
    }

    func answer(_ parts: [Conflict.Part]) {
        for part in parts { answered[part.transfer] = part.question }
        choose()
    }

    func retry(_ parts: [Conflict.Part]) {
        retried.formUnion(parts.map(\.transfer))
        choose()
    }
}
