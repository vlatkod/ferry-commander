// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// One visit to a folder: what is in it, what is selected and how far it is scrolled. The
/// pane keeps these to go back to.
@MainActor
@Observable
final class FolderContents {
    enum Reading: Equatable {
        /// Nothing is known, or what is known is from an earlier visit.
        case notRead
        case underway
        case complete
        /// Items may be missing or out of date.
        case failed(DeviceError)
    }

    /// Where a list is scrolled to. It names an item instead of a distance, because items
    /// can be added above it.
    enum ScrollPosition: Equatable {
        /// This item is the first visible one, and this much of it is out of sight.
        case top(ItemID, offset: Double)
        /// This item is somewhere in sight.
        case visible(ItemID)
    }

    let folder: PhoneFolder

    // MARK: What the list shows

    private(set) var shown: [PhoneItem] = []
    /// Where each item is in `shown`.
    private(set) var rows: [ItemID: Int] = [:]
    /// Goes up with every change of `shown`.
    private(set) var revision = 0
    private(set) var hiddenCount = 0

    // MARK: How complete it is

    private(set) var reading = Reading.notRead
    /// Items that the phone listed but couldn't describe.
    private(set) var unreadable: UInt64 = 0
    private var isArranging = false
    /// `shown` holds everything that was read. Until then, an empty list means nothing.
    var isSettled: Bool { reading != .underway && reading != .notRead && !isArranging }

    // MARK: What the user did

    /// Can hold items that a search hides at the moment. They are selected again once it is
    /// cleared, but nothing must be done to them until then: use `selectedItems` for that.
    private(set) var selection: Set<ItemID> = []
    private(set) var selectedItems: [PhoneItem] = []
    /// Kept up to date by the list.
    @ObservationIgnored var position: ScrollPosition?
    /// Where the list has to scroll to as soon as the item is there. The list clears it, also
    /// when the user scrolls.
    @ObservationIgnored var pendingPosition: ScrollPosition?

    var sort: ItemSort { didSet { if sort != oldValue { arrange() } } }
    var filter: ItemFilter { didSet { if filter != oldValue { arrange() } } }

    /// Told when reading failed.
    @ObservationIgnored var onFailure: (@MainActor (DeviceError) -> Void)?

    @ObservationIgnored private let core: any PhoneCore
    /// All items, and those of a new reading that hasn't replaced them yet.
    @ObservationIgnored private var items: [PhoneItem] = []
    @ObservationIgnored private var incoming: [PhoneItem]?
    @ObservationIgnored private var isComplete = false
    @ObservationIgnored private var reader: Task<Void, Never>?
    /// Goes up when `items` change, and when they are dropped.
    @ObservationIgnored private var version = 0
    @ObservationIgnored private var dropped = 0
    /// The order that `items` are in already.
    @ObservationIgnored private var sortedBy: ItemSort?
    @ObservationIgnored private var needsArranging = false

    init(folder: PhoneFolder, core: any PhoneCore, sort: ItemSort, filter: ItemFilter) {
        self.folder = folder
        self.core = core
        self.sort = sort
        self.filter = filter
    }

    deinit {
        reader?.cancel()
    }

    // MARK: Reading

    /// Reads the folder, from the start. What is shown stays until the new list has at least
    /// as much, so that a refresh doesn't make the list jump.
    func read() {
        reader?.cancel()
        reading = .underway
        incoming = []
        reader = Task { [weak self, core, folder] in
            do {
                let pages = PageReader(folder: folder)
                try await core.read(folder) { [weak self] page in
                    let items = await pages.items(page.entries)
                    return await self?.receive(items, page) ?? false
                }
            } catch is CancellationError {
            } catch {
                // A cancelled reader has no say any more: there may be a new one.
                guard !Task.isCancelled else { return }
                self?.fail(error as? DeviceError ?? .Internal)
            }
        }
    }

    /// Stops reading. What is there stays, for coming back to it.
    func stop() {
        reader?.cancel()
        reader = nil
        incoming = nil
        if reading == .underway { reading = .notRead }
    }

    /// Drops the items, because the phone can't be asked about them any more, or to save
    /// memory. The selection and position stay, unless it may be another phone next time.
    func forget(keepingPlace: Bool) {
        stop()
        if keepingPlace, reading == .notRead, items.isEmpty { return }
        reading = .notRead
        unreadable = 0
        isComplete = false
        pendingPosition = keepingPlace ? position ?? pendingPosition : nil
        if !keepingPlace {
            position = nil
            selection = []
        }
        setItems([])
        dropped = version
        // At once, so that nothing old stays on the screen.
        apply(Arrangement(sorted: [], shown: [], rows: [:], hiddenCount: 0))
    }

    /// Called by the task that reads. Returns whether to go on.
    private func receive(_ new: [PhoneItem], _ page: FolderPage) -> Bool {
        guard !Task.isCancelled, reading == .underway, var next = incoming else { return false }
        incoming = nil
        next += new
        unreadable = page.unreadable
        if page.isLast {
            keepSelection(next)
            isComplete = true
            reading = .complete
            setItems(next)
        } else {
            // A list that was complete is only replaced by one that is.
            if !isComplete, next.count >= items.count {
                setItems(next)
            }
            incoming = next
        }
        return true
    }

    private func fail(_ error: DeviceError) {
        incoming = nil
        switch error {
        case .NotFound, .NotAFolder, .DuplicateName, .InvalidPath, .AccessDenied:
            // The folder can't be opened, so nothing can be said about what is in it.
            forget(keepingPlace: false)
        case .Discovery, .Disconnected, .NotReady, .InUse, .Changed, .Device, .Internal:
            break
        }
        reading = .failed(error)
        onFailure?(error)
    }

    // MARK: Selecting

    func select(_ ids: Set<ItemID>) {
        guard ids != selection else { return }
        selection = ids
        updateSelectedItems()
    }

    /// Drops what is gone. Where several items have the same name, the numbers that tell
    /// them apart may now mean others, so those stay selected only if nothing changed.
    private func keepSelection(_ next: [PhoneItem]) {
        guard !selection.isEmpty else { return }
        let names = Set(selection.map(\.name))
        func group(_ items: [PhoneItem]) -> [ExactText: [FolderEntry]] {
            Dictionary(grouping: items.filter { names.contains($0.id.name) }, by: \.id.name)
                .mapValues { $0.map(\.entry) }
        }
        let (old, new) = (group(items), group(next))
        selection = selection.filter { id in
            guard let now = new[id.name], id.occurrence < now.count else { return false }
            // Not read before, for example because the pane was only just opened here.
            guard let before = old[id.name] else { return now.count == 1 }
            if before.count == 1, now.count == 1 {
                return (before[0].kind == .folder) == (now[0].kind == .folder)
            }
            return before == now
        }
    }

    // MARK: Arranging

    private func setItems(_ new: [PhoneItem]) {
        items = new
        version += 1
        sortedBy = nil
        arrange()
    }

    /// Sorts and filters in the background. While that runs, further changes are collected,
    /// so a large folder isn't sorted once for every page.
    private func arrange() {
        needsArranging = true
        guard !isArranging else { return }
        isArranging = true
        Task { [weak self] in
            while let job = self?.nextArrangement() {
                let result = await Arrangement.make(job.items, sort: job.sort, filter: job.filter)
                self?.finish(result, job)
            }
        }
    }

    private struct ArrangementJob {
        let version: Int
        let items: [PhoneItem]
        /// `nil` if the items are in the right order already.
        let sort: ItemSort?
        let filter: ItemFilter
    }

    private func nextArrangement() -> ArrangementJob? {
        guard needsArranging else {
            isArranging = false
            return nil
        }
        needsArranging = false
        return ArrangementJob(version: version, items: items, sort: sortedBy == sort ? nil : sort, filter: filter)
    }

    private func finish(_ result: Arrangement, _ job: ArrangementJob) {
        guard job.version >= dropped else { return }
        // Newer items must not be replaced by older ones, but the older ones are worth
        // showing: otherwise nothing would appear while a phone answers quickly.
        if job.version == version {
            items = result.sorted
            if let sort = job.sort { sortedBy = sort }
        }
        apply(result)
    }

    private func apply(_ result: Arrangement) {
        shown = result.shown
        rows = result.rows
        hiddenCount = result.hiddenCount
        revision += 1
        updateSelectedItems()
    }

    private func updateSelectedItems() {
        selectedItems = selection.compactMap { rows[$0] }.sorted().map { shown[$0] }
    }
}

/// Makes the items of one folder in the background.
private actor PageReader {
    private var reader: ItemReader

    init(folder: PhoneFolder) {
        reader = ItemReader(folder: folder)
    }

    func items(_ entries: [FolderEntry]) -> [PhoneItem] {
        reader.items(entries)
    }
}
