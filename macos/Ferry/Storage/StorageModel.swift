// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// What fills one storage of a phone, and its largest files.
///
/// It keeps what it has found while the phone is connected. It only reads while somebody looks at
/// it.
@MainActor
@Observable
final class StorageModel {
    enum Quick: CaseIterable {
        case large, old, downloads, screenshots
    }

    let device: DeviceId
    /// As it was when the phone was ready last.
    private(set) var storage: DeviceStorage
    private(set) var usage: UsageSnapshot?
    /// The largest files that fit, the largest one first.
    private(set) var files: [FileItem] = []
    /// All that fit, also those that aren't in the list.
    private(set) var matching: (count: UInt64, size: UInt64) = (0, 0)
    /// The user has stopped the reading, or it can't go on.
    private(set) var isStopped = false
    /// Something was changed on the phone since it was read.
    private(set) var isOutdated = false
    var selection: Set<ItemID> = []

    // MARK: What to show

    var type: FileType? { didSet { if type != oldValue { filterChanged() } } }
    var quick: Quick? { didSet { if quick != oldValue { filterChanged() } } }
    /// For `Quick.large`.
    var least = StorageModel.sizes[0] { didSet { if least != oldValue { filterChanged() } } }
    var query = "" { didSet { if query != oldValue { filterChanged() } } }
    private var limit = StorageModel.page

    static let sizes: [UInt64] = [100_000_000, 500_000_000, 1_000_000_000]
    private static let page = 200

    @ObservationIgnored private let devices: DeviceList
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    @ObservationIgnored private let now: () -> Date
    /// How long to wait before the next look, so that the view doesn't change all the time.
    @ObservationIgnored private let pause: Duration
    @ObservationIgnored private var reader: any StorageReader
    @ObservationIgnored private var following: Task<Void, Never>?
    @ObservationIgnored private var isOpen = false
    /// The connection that `reader` uses.
    @ObservationIgnored private var connections: UInt64
    /// The phone couldn't be used meanwhile.
    @ObservationIgnored private var wasAway = false
    /// How often the connection was lost since more was found, and what was found until then.
    @ObservationIgnored private var losses = (count: 0, found: UInt64(0))
    /// Goes up when the phone or the card can be another one. If only a file has changed, the core
    /// doesn't delete it, because its size and date are compared.
    @ObservationIgnored private(set) var age = 0

    /// Goes up with everything that changes the list.
    @ObservationIgnored private var wanted = 0
    @ObservationIgnored private var searching: Task<Void, Never>?
    @ObservationIgnored private var lastSearch: ContinuousClock.Instant?
    /// Tells people who use VoiceOver what a filter has found.
    @ObservationIgnored private var sayingFound: Task<Void, Never>?
    /// Where the first of the deleted files was, so that the keyboard goes on from there.
    @ObservationIgnored private var next: Int?
    /// The core is told what was deleted. Until then, it still finds that.
    @ObservationIgnored private var forgetting: Task<Void, Never>?
    /// The files of a folder share it, which saves asking the core whether two are the same.
    @ObservationIgnored private var folders: [ExactText: PhoneFolder] = [:]

    init(
        _ storage: DeviceStorage, of device: Device, devices: DeviceList, pause: Duration = .milliseconds(200),
        now: @escaping () -> Date = Date.init, announce: @escaping @MainActor (String) -> Void
    ) {
        self.device = device.id
        self.storage = storage
        self.devices = devices
        self.pause = pause
        self.now = now
        self.announce = announce
        connections = device.connections
        reader = devices.core.reader(of: storage.id, on: device.id)
    }

    deinit {
        reader.cancel()
        following?.cancel()
        searching?.cancel()
        sayingFound?.cancel()
    }

    // MARK: Reading

    /// The view appears.
    func open() {
        guard !isOpen else { return }
        isOpen = true
        if following == nil { follow() }
        read()
        sayReading()
    }

    /// The view is closed. What was found is kept.
    func close() {
        isOpen = false
        reader.pause()
        sayingFound?.cancel()
    }

    func stop() {
        isStopped = true
        reader.pause()
        announce(StorageText.stopped)
    }

    func resume() {
        isStopped = false
        losses.count = 0
        read()
        sayReading()
    }

    /// Once, and not every number.
    private func sayReading() {
        if isOpen, problem == nil, progress == .reading { announce(StorageText.reading(count)) }
    }

    /// Forgets everything and reads it again.
    func readAgain() {
        reader.cancel()
        following?.cancel()
        reader = devices.core.reader(of: storage.id, on: device)
        usage = nil
        (isStopped, isOutdated, losses) = (false, false, (0, 0))
        // The list stays until there is something new.
        lastSearch = nil
        follow()
        read()
        sayReading()
    }

    /// Files have come or gone. Call `readIfOutdated` once nothing else is going to change.
    func filesChanged() { isOutdated = true }

    func readIfOutdated() { if isOutdated, isOpen, isHere { readAgain() } }

    private func follow() {
        following = Task { [weak self, reader, pause] in
            while let snapshot = await reader.next(), !Task.isCancelled {
                guard let self else { return }
                receive(snapshot)
                try? await Task.sleep(for: pause)
            }
        }
    }

    private func read() {
        guard isOpen, !isStopped, isHere, usage?.state != .complete else { return }
        Task { [reader] in
            do {
                try await reader.read()
                // The view was closed meanwhile.
                if !isOpen || isStopped { reader.pause() }
            } catch {
                guard reader === self.reader else { return }
                // It never began, so nothing else says that it doesn't go on.
                isStopped = true
                hasStopped()
            }
        }
    }

    /// The core finds out what is wrong with the phone, and the view shows that.
    private func hasStopped() {
        devices.core.checkNow()
        if isOpen { announce(StorageText.stopped) }
    }

    private func receive(_ snapshot: UsageSnapshot) {
        let before = usage?.state
        usage = snapshot
        switch snapshot.state {
        case .reading:
            if lastSearch.map({ .now - $0 > pause * 2 }) ?? true { search() }
            return
        case .failed where before != snapshot.state:
            hasStopped()
        case .complete where before != .complete && isOpen:
            announce(StorageText.finished)
        case .complete, .failed, .paused, .givesWay:
            break
        }
        search()
    }

    /// Call this after every change of the devices.
    func devicesChanged() {
        guard let device = devices[device] else {
            // It can be used with something else until it comes back.
            if usage?.state == .complete { isOutdated = true }
            return wasAway = true
        }
        guard case .ready(let storages) = device.status else { return wasAway = true }
        let isNew = connections != device.connections
        let same = storages.first { $0.id == storage.id && $0.isSame(as: storage) }
        guard let current = same ?? (isNew ? PaneModel.same(storage, in: storages) : nil) else {
            // Another card can get the same ID.
            wasAway = true
            if usage != nil { forgetEverything() }
            return
        }
        let isOther = same == nil && !(current.id == storage.id && current.isSame(as: storage)) || current.shares != storage.shares
        if storage != current { storage = current }
        defer { (connections, wasAway) = (device.connections, false) }
        if isOther {
            forgetEverything()
            if hasOnlyPhotos, type != .photo, type != .video { type = nil }
            return read()
        }
        if isNew {
            age += 1
            // It may be another phone.
            selection = []
        }
        guard isNew || wasAway else { return }
        if isOutdated { return readIfOutdated() }
        // A folder could break the connection each time. Then this would never end.
        if usage?.state != .complete, isOpen, !isStopped {
            losses = count > losses.found ? (1, count) : (losses.count + 1, losses.found)
            if losses.count > Self.mostLosses {
                isStopped = true
                return announce(StorageText.stopped)
            }
        }
        read()
    }

    private static let mostLosses = 3

    private func forgetEverything() {
        reader.cancel()
        following?.cancel()
        following = nil
        usage = nil
        isOutdated = false
        reader = devices.core.reader(of: storage.id, on: device)
        age += 1
        wanted += 1
        (files, matching, selection) = ([], (0, 0), [])
        if isOpen { follow() }
    }

    // MARK: The state

    private var isHere: Bool { devices.storages(of: device).contains { $0.id == storage.id } }

    /// Why the storage can't be used. `nil` if it can.
    var problem: PaneModel.Screen? {
        if devices.isAway(device) { return .device(.away) }
        guard let status = devices.status(of: device) else { return .disconnected }
        guard case .ready = status else { return .device(status) }
        return isHere ? nil : .storageMissing
    }

    /// What VoiceOver has to say because it is only drawn. The app tells everything about the phone
    /// itself anyway.
    var spokenProblem: String? {
        guard problem == .storageMissing else { return nil }
        return PaneMessage(.storageMissing, device: name, stillFails: false)?.title
    }

    enum Progress {
        case reading, stopped, complete
    }

    var progress: Progress {
        switch usage?.state {
        case .complete: .complete
        case .failed: .stopped
        case .reading, .givesWay, .paused, nil: isStopped ? .stopped : .reading
        }
    }

    var name: String { devices.lastName(of: device) }
    var count: UInt64 { usage?.types.reduce(0) { $0 + $1.count } ?? 0 }
    var used: UInt64 { storage.capacity - min(storage.free, storage.capacity) }
    /// What is used, but isn't one of the files.
    var rest: UInt64 { used - min(usage?.size ?? 0, used) }
    var hasOnlyPhotos: Bool { storage.shares != .allFiles }

    /// All types, also those without files. If only photos are shared, nobody knows about the
    /// others.
    var types: [UsageAmount] {
        let all = usage?.types ?? FileType.allCases.map { UsageAmount(fileType: $0, count: 0, size: 0) }
        return hasOnlyPhotos ? all.filter { $0.fileType == .photo || $0.fileType == .video } : all
    }

    var whyReadOnly: String? { hasOnlyPhotos ? SharingText.readOnly(name) : nil }

    // MARK: The files

    var selected: [FileItem] { files.filter { selection.contains($0.id) } }
    /// Those that commands are about.
    var usable: [FileItem] { problem == nil ? selected : [] }
    /// The same for a menu, which can be about others than the selected ones.
    func usable(_ ids: Set<ItemID>) -> [FileItem] { problem == nil ? files.filter { ids.contains($0.id) } : [] }

    var hasMore: Bool { matching.count > UInt64(files.count) && !files.isEmpty }

    func showMore() {
        limit += Self.page
        search()
    }

    func showAll() { (type, quick, query) = (nil, nil, "") }

    private func filterChanged() {
        limit = Self.page
        search()
        // The number is only drawn. While somebody types, it is said once they pause.
        sayingFound?.cancel()
        guard isOpen else { return }
        sayingFound = Task { [weak self, pause] in
            try? await Task.sleep(for: pause * 4)
            await self?.searching?.value
            guard let self, !Task.isCancelled, isOpen, problem == nil else { return }
            announce(files.isEmpty ? StorageText.nothingTitle : StorageText.count(matching.count, matching.size))
        }
    }

    private var filter: UsageFilter {
        let place: UsagePlace? = switch quick {
        case .downloads: .downloads
        case .screenshots: .screenshots
        case .large, .old, nil: nil
        }
        return UsageFilter(
            fileType: type, atLeast: quick == .large ? least : 0,
            unchangedSince: quick == .old ? Self.aYear(before: now()) : nil, place: place, name: query
        )
    }

    /// The phone gives its local time. That is nearly always the one of the Mac.
    static func aYear(before date: Date, in zone: TimeZone = .current) -> DeviceDate? {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        guard let then = calendar.date(byAdding: .year, value: -1, to: date) else { return nil }
        let parts = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: then)
        return DeviceDate(
            year: UInt16(clamping: parts.year ?? 0), month: UInt8(clamping: parts.month ?? 1),
            day: UInt8(clamping: parts.day ?? 1), hour: UInt8(clamping: parts.hour ?? 0),
            minute: UInt8(clamping: parts.minute ?? 0), second: UInt8(clamping: min(parts.second ?? 0, 59)),
            utcOffsetMinutes: nil
        )
    }

    /// One after the other, and only the last one that was asked for counts.
    private func search() {
        wanted += 1
        lastSearch = .now
        guard searching == nil else { return }
        searching = Task { [weak self] in
            while let self {
                await forgetting?.value
                let (number, reader, filter, most) = request
                let found = await reader.files(filter, most: most)
                guard !Task.isCancelled else { return }
                if number == wanted {
                    show(found)
                    searching = nil
                    return
                }
            }
        }
    }

    private var request: (Int, any StorageReader, UsageFilter, Int) { (wanted, reader, filter, limit) }

    private func show(_ found: UsageFiles) {
        let before = Dictionary(uniqueKeysWithValues: selected.map { ($0.id, $0.entry) })
        var occurrences: [ExactText: Int] = [:]
        files = found.files.compactMap { file in
            guard let name = file.path.components().last, let folder = folder(of: file.path) else { return nil }
            let path = ExactText(file.path.text())
            let occurrence = occurrences[path, default: 0]
            occurrences[path] = occurrence + 1
            let entry = FolderEntry(name: name, kind: .file(size: file.size), modified: file.modified)
            return FileItem(
                id: ItemID(place: .phone(folder), name: ExactText(name), occurrence: occurrence), entry: entry,
                shownName: SafeText.shown(name), kind: ItemKind.of(entry)
            )
        }
        matching = (found.count, found.size)
        // What nobody sees must not be deleted. With two files of the same name in a folder, the
        // same ID can be the other one now.
        let left = Set(files.filter { before[$0.id] == $0.entry }.map(\.id))
        if left != selection { selection = left }
        if let next, selection.isEmpty, !files.isEmpty { selection = [files[min(next, files.count - 1)].id] }
        next = nil
    }

    private func folder(of path: DevicePath) -> PhoneFolder? {
        guard let parent = PhoneFolder(device: device, storage: storage.id, path: path).parent else { return nil }
        let key = ExactText(parent.path.text())
        if let known = folders[key], known.storage == storage.id { return known }
        if folders.count > 1000 { folders.removeAll() }
        folders[key] = parent
        return parent
    }

    /// The folder that a file is in, for people.
    func place(of item: FileItem) -> String {
        let names = item.id.place.names
        return names.isEmpty ? DeviceWording.name(storage) : names.map(SafeText.shown).joined(separator: " › ")
    }

    /// These were deleted here.
    fileprivate func forget(_ items: [FileItem]) {
        guard !items.isEmpty else { return }
        let ids = Set(items.map(\.id))
        next = files.firstIndex { ids.contains($0.id) }
        files.removeAll { ids.contains($0.id) }
        let paths = items.compactMap { try? $0.id.place.phone?.path.child(name: $0.entry.name) }
        forgetting = Task { [reader, forgetting] in
            await forgetting?.value
            await reader.forget(paths)
        }
        search()
        // For the free space.
        devices.core.checkNow()
    }
}

/// What the user wants to delete in this view.
@MainActor
struct SeenFiles: Seen {
    let model: StorageModel
    let items: [FileItem]
    private let age: Int

    init(_ model: StorageModel, _ items: [FileItem]) {
        self.model = model
        self.items = items
        age = model.age
    }

    var isSamePlace: Bool { model.age == age && model.problem == nil }
    /// The list can change while the phone is read. The core only deletes a file that still has the
    /// same size and date.
    var areCurrent: Bool { isSamePlace && whyReadOnly == nil }
    var whyReadOnly: String? { model.whyReadOnly }
    func deleted(_ items: [FileItem]) { model.forget(items) }
    func folder(of item: FileItem) -> String? { model.place(of: item) }
}

extension DeviceStorage {
    /// Whether it is still the same card, going by what can be seen.
    fileprivate func isSame(as other: DeviceStorage) -> Bool {
        ExactText(name) == ExactText(other.name) && capacity == other.capacity
    }

    /// Less than 5% is free (STO-6).
    var isLow: Bool { capacity > 0 && free < capacity / 20 }
}

extension FileType: CaseIterable {
    public static let allCases: [FileType] = [.photo, .video, .music, .document, .archive, .other]
}
