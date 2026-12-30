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
        /// The same for a folder on the Mac. Nothing of it is shown.
        case unavailable(FolderProblem)
    }

    /// Who is asked what is in the folder.
    private enum Source {
        case phone(PhoneFolder, any PhoneCore)
        case mac(MacFolder, FolderAccess)
    }

    /// Where a list is scrolled to. It names an item instead of a distance, because items
    /// can be added above it.
    enum ScrollPosition: Equatable {
        /// This item is the first visible one, and this much of it is out of sight.
        case top(ItemID, offset: Double)
        /// This item is somewhere in sight.
        case visible(ItemID)
    }

    let place: FolderPlace
    /// `nil` for a folder on the Mac.
    var folder: PhoneFolder? { place.phone }

    // MARK: What the list shows

    private(set) var shown: [FileItem] = []
    /// Where each item is in `shown`.
    private(set) var rows: [ItemID: Int] = [:]
    /// Goes up with every change of `shown`.
    private(set) var revision = 0
    private(set) var hiddenCount = 0

    // MARK: How complete it is

    private(set) var reading = Reading.notRead
    var isUnavailable: Bool { if case .unavailable = reading { true } else { false } }
    /// Items that the phone listed but couldn't describe.
    private(set) var unreadable: UInt64 = 0
    private var isArranging = false
    /// `shown` holds everything that was read. Until then, an empty list means nothing.
    var isSettled: Bool { reading != .underway && reading != .notRead && !isArranging }

    // MARK: On the Mac

    /// Keeps the access open while the folder is shown. Empty until it is read.
    private(set) var location: FolderLocation?
    private(set) var free: UInt64?

    /// Where an item on the Mac is.
    func file(_ item: FileItem) -> URL? {
        location?.withPath { path in
            URL(
                filePath: PathNames.join(PathNames.split(path) + [item.entry.name]),
                directoryHint: item.isFolder ? .isDirectory : .notDirectory
            )
        }
    }

    // MARK: What the user did

    /// Can hold items that a search hides at the moment. They are selected again once it is
    /// cleared, but nothing must be done to them until then: use `selectedItems` for that.
    ///
    /// Empty while a selection waits in `remembered`.
    private(set) var selection: Set<ItemID> = []
    private(set) var selectedItems: [FileItem] = []
    /// Kept up to date by the list.
    @ObservationIgnored var position: ScrollPosition?
    /// Where the list has to scroll to as soon as the item is there. The list clears it, also
    /// when the user scrolls.
    @ObservationIgnored var pendingPosition: ScrollPosition?

    var sort: ItemSort { didSet { if sort != oldValue { arrange() } } }
    var filter: ItemFilter { didSet { if filter != oldValue { arrange() } } }

    /// Told when reading a folder on a phone has ended, with the error if it failed.
    @ObservationIgnored var onEnd: (@MainActor (DeviceError?) -> Void)?

    @ObservationIgnored private let source: Source
    @ObservationIgnored private let arranger: Arranger
    /// All items, and those of a new reading that hasn't replaced them yet.
    @ObservationIgnored private var current = Listing()
    @ObservationIgnored private var incoming: [FileItem]?
    /// What `shown` was made from. It can be older than `current`.
    @ObservationIgnored private(set) var arranged = Listing()
    @ObservationIgnored private var readings = 0
    /// Nothing from this reading or an earlier one may be selected any more.
    @ObservationIgnored private var lastDropped = 0
    @ObservationIgnored private var remembered: RememberedSelection?
    /// Selected and shown as soon as the folder is read again. See `selectOnceRead`.
    @ObservationIgnored private var expected: ExactText?
    /// Goes up when the items are dropped. Whatever is here afterwards may be from another
    /// phone or card.
    private(set) var timesForgotten = 0
    @ObservationIgnored private var reader: Task<Void, Never>?
    /// A reading of a folder on the Mac hasn't come back from the drive yet, and whether to
    /// read once more afterwards.
    @ObservationIgnored private var isAtDrive = false
    @ObservationIgnored private var readsAgain = false
    /// Goes up when `current` changes, and when they are dropped.
    @ObservationIgnored private var version = 0
    @ObservationIgnored private var dropped = 0
    /// The order that `current` is in already.
    @ObservationIgnored private var sortedBy: ItemSort?
    @ObservationIgnored private var needsArranging = false

    typealias Arranger = @Sendable ([FileItem], ItemSort?, ItemFilter) async -> Arrangement

    convenience init(
        folder: PhoneFolder, core: any PhoneCore, sort: ItemSort, filter: ItemFilter,
        arranger: @escaping Arranger = { await Arrangement.make($0, sort: $1, filter: $2) }
    ) {
        self.init(.phone(folder), .phone(folder, core), sort, filter, arranger)
    }

    convenience init(folder: MacFolder, access: FolderAccess, sort: ItemSort, filter: ItemFilter) {
        self.init(.mac(folder), .mac(folder, access), sort, filter) { await Arrangement.make($0, sort: $1, filter: $2) }
    }

    private init(
        _ place: FolderPlace, _ source: Source, _ sort: ItemSort, _ filter: ItemFilter, _ arranger: @escaping Arranger
    ) {
        self.arranger = arranger
        self.place = place
        self.source = source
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
        // Each reading of a dead drive blocks a thread, also after it was cancelled, and those
        // are limited. So there is never more than one, but one more afterwards.
        if isAtDrive {
            readsAgain = true
            if reading != .underway { begin() }
            return
        }
        reader?.cancel()
        begin()
        if case .mac = source { isAtDrive = true }
        reader = Task { [weak self, source, place] in
            do {
                let pages = PageReader(place: place)
                switch source {
                case .phone(let folder, let core):
                    try await core.read(folder) { [weak self] page in
                        let items = await pages.items(page.entries)
                        return await self?.receive(items, page) ?? false
                    }
                case .mac(let folder, let access):
                    let result: Result<MacListing, FolderProblem>
                    do throws(FolderProblem) {
                        result = .success(try await MacListing.read(folder, access))
                    } catch {
                        result = .failure(error)
                    }
                    guard self?.leftDrive() == false else { return }
                    let listing = try result.get()
                    self?.receive(await pages.items(listing.entries), listing)
                }
            } catch is CancellationError {
            } catch let problem as FolderProblem {
                guard !Task.isCancelled else { return }
                self?.fail(problem)
            } catch {
                // A cancelled reader has no say any more: there may be a new one.
                guard !Task.isCancelled else { return }
                self?.fail(error as? DeviceError ?? .Internal)
            }
        }
    }

    private func begin() {
        reading = .underway
        readings += 1
        incoming = []
    }

    /// The drive has answered. Returns `true` if that was too early, and a new reading began.
    private func leftDrive() -> Bool {
        isAtDrive = false
        guard readsAgain else { return false }
        readsAgain = false
        read()
        return true
    }

    /// Stops reading. What is there stays, for coming back to it.
    func stop() {
        reader?.cancel()
        reader = nil
        readsAgain = false
        incoming = nil
        location = nil
        if reading == .underway { reading = .notRead }
    }

    /// Drops the items, because the phone can't be asked about them any more, or to save
    /// memory. The selection and position stay, unless it may be another phone next time.
    func forget(keepingPlace: Bool) {
        stop()
        timesForgotten += 1
        expected = nil
        if keepingPlace {
            if reading == .notRead, current.items.isEmpty { return }
            pendingPosition = position ?? pendingPosition
            rememberSelection()
            remembered?.shorten()
        } else {
            pendingPosition = nil
            position = nil
            remembered = nil
            selection = []
            lastDropped = readings
        }
        reading = .notRead
        unreadable = 0
        replace(with: Listing())
        dropped = version
        // At once, so that nothing old stays on the screen.
        apply(Arrangement(sorted: [], shown: [], rows: [:], hiddenCount: 0), of: current)
    }

    /// Called by the task that reads. Returns whether to go on.
    private func receive(_ new: [FileItem], _ page: FolderPage) -> Bool {
        guard !Task.isCancelled, reading == .underway, var next = incoming else { return false }
        incoming = nil
        next += new
        unreadable = page.unreadable
        if page.isLast {
            reading = .complete
            replace(with: Listing(reading: readings, isComplete: true, items: next))
            selectExpected()
            onEnd?(nil)
        } else {
            // A list that was complete is only replaced by one that is.
            if !current.isComplete, next.count >= current.items.count {
                replace(with: Listing(reading: readings, isComplete: false, items: next))
            }
            incoming = next
        }
        return true
    }

    private func receive(_ items: [FileItem], _ listing: MacListing) {
        guard !Task.isCancelled else { return }
        location = listing.location
        free = listing.free
        _ = receive(items, FolderPage(entries: [], unreadable: listing.unreadable, isLast: true))
    }

    /// Nothing old may stay: another folder or drive can be in this place by now. The
    /// selection only waits for a drive that may come back.
    private func fail(_ problem: FolderProblem) {
        forget(keepingPlace: !problem.isLasting)
        free = nil
        reading = .unavailable(problem)
    }

    private func fail(_ error: DeviceError) {
        incoming = nil
        switch error {
        case .NotFound, .NotAFolder, .DuplicateName, .InvalidPath, .AccessDenied, .NotShared:
            // The folder can't be opened, so nothing can be said about what is in it.
            forget(keepingPlace: false)
        case .Discovery, .Disconnected, .NotReady, .InUse, .Changed, .Device, .Internal, .Away, .Reconnecting, .NotPaired,
             .NetworkBlocked, .NotAllowed:
            break
        }
        reading = .failed(error)
        onEnd?(error)
    }

    // MARK: Selecting

    /// `list` is the one that the user sees. It can be older than `shown` for a moment, and
    /// the same ID may have meant another file in it.
    func select(_ ids: Set<ItemID>, in list: Listing? = nil) {
        let list = list ?? arranged
        // Dropped because it may be from another phone or card.
        guard list.reading == 0 || list.reading > lastDropped else { return }
        remembered = nil
        expected = nil
        if list.reading == current.reading, ids.allSatisfy({ rows[$0] != nil }) {
            guard ids != selection else { return }
            selection = ids
        } else {
            // Selected in a list that was replaced a moment ago, or before the item was read.
            selection = []
            remembered = RememberedSelection(ids: ids, list: list)
            restoreSelection()
        }
        updateSelectedItems()
    }

    /// For an item that was just made or renamed. Call `read` afterwards. What the user selects
    /// until then counts more.
    func selectOnceRead(_ name: String) {
        expected = ExactText(name)
    }

    private func selectExpected() {
        guard let expected else { return }
        let id = ItemID(place: place, name: expected, occurrence: 0)
        select([id])
        if selection.contains(id) { pendingPosition = .visible(id) }
    }

    /// Within one reading, items are only added at the end, and their IDs stay right. Another
    /// one can give the same ID to another file. So the selection waits until that is complete
    /// and can be compared.
    private func rememberSelection() {
        guard !selection.isEmpty else { return }
        remembered = RememberedSelection(ids: selection, list: current)
        selection = []
    }

    private func restoreSelection() {
        guard current.isComplete, let remembered else { return }
        selection = remembered.found(in: current)
        self.remembered = nil
    }

    // MARK: Arranging

    private func replace(with new: Listing) {
        if new.reading != current.reading { rememberSelection() }
        current = new
        restoreSelection()
        updateSelectedItems()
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
                let result = await job.arranger(job.list.items, job.sort, job.filter)
                self?.finish(result, job)
            }
        }
    }

    private struct ArrangementJob {
        let version: Int
        let list: Listing
        let arranger: Arranger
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
        return ArrangementJob(
            version: version, list: current, arranger: arranger, sort: sortedBy == sort ? nil : sort, filter: filter
        )
    }

    private func finish(_ result: Arrangement, _ job: ArrangementJob) {
        guard job.version >= dropped else { return }
        // Newer items must not be replaced by older ones, but the older ones are worth
        // showing: otherwise nothing would appear while a phone answers quickly.
        if job.version == version {
            current.items = result.sorted
            if let sort = job.sort { sortedBy = sort }
        }
        apply(result, of: job.list)
    }

    private func apply(_ result: Arrangement, of list: Listing) {
        arranged = list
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

/// What was read of a folder, in any order.
struct Listing {
    /// Which reading it is from. 0 is none.
    var reading = 0
    var isComplete = false
    var items: [FileItem] = []

    /// The items with these names, in the order of the phone.
    func groups(_ names: Set<ExactText>) -> [ExactText: [FolderEntry]] {
        Dictionary(grouping: items.filter { names.contains($0.id.name) }, by: \.id.name)
            .mapValues { $0.sorted { $0.id.occurrence < $1.id.occurrence }.map(\.entry) }
    }
}

/// A selection, with the list that it was made in.
private struct RememberedSelection {
    let ids: Set<ItemID>
    var list: Listing

    /// Forgets all items that don't matter here, to save memory.
    mutating func shorten() {
        let names = Set(ids.map(\.name))
        list.items = list.items.filter { names.contains($0.id.name) }
    }

    /// Leaves out what is gone. Where several items have the same name, the numbers that tell
    /// them apart may now mean others, so those stay selected only if nothing changed.
    func found(in new: Listing) -> Set<ItemID> {
        let names = Set(ids.map(\.name))
        let (before, now) = (list.groups(names), new.groups(names))
        return ids.filter { id in
            guard let now = now[id.name], id.occurrence < now.count else { return false }
            // Not read before, for example because the pane was only just opened here.
            guard let before = before[id.name] else { return now.count == 1 }
            // A file that was changed is still the same. In an incomplete list, there may have
            // been others with its name.
            if list.isComplete, before.count == 1, now.count == 1 {
                return (before[0].kind == .folder) == (now[0].kind == .folder)
            }
            return before == now
        }
    }
}

/// Makes the items of one folder in the background.
private actor PageReader {
    private var reader: ItemReader

    init(place: FolderPlace) {
        reader = ItemReader(place: place)
    }

    func items(_ entries: [FolderEntry]) -> [FileItem] {
        reader.items(entries)
    }
}
