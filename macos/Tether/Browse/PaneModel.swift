// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// One file pane: which folder it shows, how it got there, and what it shows instead while
/// the phone can't be used.
@MainActor
@Observable
final class PaneModel {
    /// The phone that this pane is about. It stays the same after the phone was unplugged,
    /// so that the pane can return to its folder.
    private(set) var device: DeviceId?
    /// `nil` until the phone was ready once.
    private(set) var contents: FolderContents?
    private var back: [FolderContents] = []
    private var forward: [FolderContents] = []

    private let devices: DeviceList
    private let preferences: BrowsePreferences
    /// The user asked for this phone. Otherwise the pane goes to the first one that works.
    @ObservationIgnored private var isChosen = false
    /// No phone was connected any more, so the next one may be another.
    @ObservationIgnored private var isAdrift = false
    /// The pane reads the folder that was open before the phone was unplugged.
    @ObservationIgnored private var isReturning = false
    private var names: [DeviceId: String] = [:]
    /// What was last known about each phone that was ready.
    @ObservationIgnored private var known: [DeviceId: Known] = [:]

    private struct Known {
        var connections: UInt64
        var storages: [DeviceStorage]
    }

    /// Folders to keep the items of. Others are read again from nothing.
    private static let keptFolders = 5
    private static let maxHistory = 100

    init(devices: DeviceList, preferences: BrowsePreferences) {
        self.devices = devices
        self.preferences = preferences
    }

    // MARK: Following the devices

    /// Call this after every change of the devices.
    func devicesChanged() {
        for device in devices.devices { names[device.id] = devices.name(of: device) }
        chooseDevice()
        for device in devices.devices {
            if case .ready(let storages) = device.status {
                connected(device, storages)
            }
        }
        for visit in visits where !canRead(visit.folder) {
            // If the phone is ready but the storage is gone, another card may get its ID.
            visit.forget(keepingPlace: !devices.isReady(visit.folder.device))
        }
        openIfPossible()
    }

    private func chooseDevice() {
        guard !devices.devices.isEmpty else {
            isAdrift = true
            return
        }
        defer { isAdrift = false }
        if let device, devices[device] != nil {
            // The phone is back or still there. Only a pane that never showed anything goes
            // to another one by itself.
            guard contents == nil, !isChosen, !devices.isReady(device) else { return }
        } else if contents != nil, !isAdrift {
            // The pane says that its phone was unplugged, and waits for it.
            return
        }
        // Another phone was connected instead, or this is the first one.
        guard let next = devices.devices.first(where: { devices.isReady($0.id) }) ?? devices.devices.first,
              next.id != device
        else { return }
        remember()
        contents = nil
        if let last = back.last, last.folder.device == next.id {
            contents = back.removeLast()
        }
        device = next.id
        isChosen = false
    }

    private func connected(_ device: Device, _ storages: [DeviceStorage]) {
        let old = known[device.id]
        known[device.id] = Known(connections: device.connections, storages: storages)
        guard let old else { return }
        guard old.connections != device.connections else {
            // While the phone was locked, another card may have got the ID of the first one.
            for visit in visits where visit.folder.device == device.id {
                func find(_ storages: [DeviceStorage]) -> DeviceStorage? {
                    storages.first { $0.id == visit.folder.storage }
                }
                if let before = find(old.storages), let now = find(storages),
                   ExactText(before.name) != ExactText(now.name) || before.capacity != now.capacity {
                    visit.forget(keepingPlace: false)
                }
            }
            return
        }

        // It is probably the same phone, but that isn't certain. So the pane returns to the
        // same folders, but nothing stays selected in them. The storages may have new IDs.
        func moved(_ visit: FolderContents) -> FolderContents? {
            guard visit.folder.device == device.id else { return visit }
            visit.stop()
            guard let before = old.storages.first(where: { $0.id == visit.folder.storage }),
                  let storage = Self.same(before, in: storages)
            else { return nil }
            return visitor(PhoneFolder(device: device.id, storage: storage.id, path: visit.folder.path))
        }
        back = back.compactMap(moved)
        forward = forward.compactMap(moved)
        if let contents, contents.folder.device == device.id {
            self.contents = moved(contents)
            isReturning = true
        }
    }

    /// Storages have no lasting ID, so this goes by the name, if only one has it.
    private static func same(_ storage: DeviceStorage, in storages: [DeviceStorage]) -> DeviceStorage? {
        let matching = storages.filter {
            ExactText($0.name) == ExactText(storage.name) && $0.isRemovable == storage.isRemovable
        }
        return matching.count == 1 ? matching[0] : nil
    }

    private func openIfPossible() {
        guard let device, devices.isReady(device) else { return }
        if contents == nil, let storage = Self.internalStorage(devices.storages(of: device)) {
            contents = top(of: storage, on: device).map(visitor)
        }
        if let contents, contents.reading == .notRead, canRead(contents.folder) {
            contents.read()
        }
    }

    /// The first one that can't be taken out, as the core decides it for the terminal app.
    private static func internalStorage(_ storages: [DeviceStorage]) -> DeviceStorage? {
        storages.first { !$0.isRemovable } ?? storages.first
    }

    private func top(of storage: DeviceStorage, on device: DeviceId) -> PhoneFolder? {
        (try? DevicePath(text: "/")).map { PhoneFolder(device: device, storage: storage.id, path: $0) }
    }

    private func canRead(_ folder: PhoneFolder) -> Bool {
        devices.storages(of: folder.device).contains { $0.id == folder.storage }
    }

    // MARK: Going somewhere

    private var visits: [FolderContents] { back + forward + (contents.map { [$0] } ?? []) }

    private func visitor(_ folder: PhoneFolder) -> FolderContents {
        let contents = FolderContents(
            folder: folder, core: devices.core, sort: sort, filter: ItemFilter(showsHidden: preferences.showsHidden)
        )
        contents.onEnd = { [weak self, devices] error in
            // Only the first reading after reconnecting counts.
            let wasReturning = self?.isReturning ?? false
            self?.isReturning = false
            switch error {
            case .NotFound where wasReturning && !folder.isTop, .NotAFolder where wasReturning && !folder.isTop:
                // The folder is gone, or it is another phone after all.
                self?.contents = nil
                self?.openIfPossible()
            case .Disconnected, .NotReady, .InUse, .Device:
                // Something is wrong with the phone. The core finds out what.
                devices.core.checkNow()
            case .Discovery, .NotFound, .NotAFolder, .DuplicateName, .InvalidPath, .AccessDenied, .Changed, .Internal, nil:
                break
            }
        }
        return contents
    }

    /// Shows a phone, for the sidebar: its files, or why they can't be used.
    func show(_ id: DeviceId) {
        isChosen = true
        guard let storage = Self.internalStorage(devices.storages(of: id)), let top = top(of: storage, on: id) else {
            if device != id {
                remember()
                contents = nil
                device = id
            }
            return
        }
        open(top)
    }

    func open(_ folder: PhoneFolder) {
        guard canRead(folder) else { return }
        isChosen = true
        guard folder != contents?.folder else { return }
        remember()
        arrive(visitor(folder))
    }

    /// Opens a folder in the current one. Files can't be opened yet.
    func open(_ item: PhoneItem) {
        guard let folder = contents?.folder.folder(item) else { return }
        open(folder)
    }

    var canOpenSelection: Bool { folderToOpen != nil }

    func openSelection() {
        if let folderToOpen { open(folderToOpen) }
    }

    private var folderToOpen: PhoneFolder? {
        guard isShowingFiles, let contents, contents.selectedItems.count == 1 else { return nil }
        return contents.folder.folder(contents.selectedItems[0])
    }

    var canGoUp: Bool { contents.map { canRead($0.folder) && !$0.folder.isTop } ?? false }

    /// Opens the folder that this one is in, with this one selected in it.
    func goUp() {
        guard canGoUp, let folder = contents?.folder, let parent = folder.parent,
              let name = folder.path.components().last
        else { return }
        open(parent)
        let here = ItemID(folder: parent, name: ExactText(name), occurrence: 0)
        contents?.select([here])
        contents?.pendingPosition = .visible(here)
    }

    /// Whether there is a folder to go back to. Those on other phones that aren't ready are
    /// left out.
    var canGoBack: Bool { back.contains { canRead($0.folder) } }
    var canGoForward: Bool { forward.contains { canRead($0.folder) } }

    func goBack() {
        guard let index = back.lastIndex(where: { canRead($0.folder) }) else { return }
        let target = back.remove(at: index)
        if let contents { forward.append(contents) }
        arrive(target)
    }

    func goForward() {
        guard let index = forward.lastIndex(where: { canRead($0.folder) }) else { return }
        let target = forward.remove(at: index)
        if let contents { back.append(contents) }
        arrive(target)
    }

    /// Keeps the current folder for going back.
    private func remember() {
        guard let contents else { return }
        contents.stop()
        back.append(contents)
        back.removeFirst(max(0, back.count - Self.maxHistory))
        forward = []
    }

    private func arrive(_ next: FolderContents) {
        contents?.stop()
        device = next.folder.device
        isChosen = true
        isReturning = false
        // The list tells the old one where it is scrolled to when it shows the new one, and
        // needs its items for that.
        contents = next
        next.pendingPosition = next.position ?? next.pendingPosition
        next.sort = sort
        next.filter = ItemFilter(showsHidden: preferences.showsHidden)
        next.read()
        let others = back.reversed() + forward.reversed()
        for visit in others.dropFirst(Self.keptFolders) { visit.forget(keepingPlace: true) }
    }

    /// Reads the folder again. What is on the screen stays until that is done.
    func refresh() {
        guard let contents, canRead(contents.folder) else { return }
        contents.read()
    }

    // MARK: Showing

    /// The order, which stays the same from folder to folder.
    var sort: ItemSort {
        get { ownSort ?? preferences.sort }
        set {
            ownSort = newValue
            preferences.sort = newValue
            contents?.sort = newValue
        }
    }
    private var ownSort: ItemSort?

    var query: String {
        get { contents?.filter.query ?? "" }
        set { contents?.filter.query = newValue }
    }

    func preferencesChanged() {
        contents?.filter.showsHidden = preferences.showsHidden
    }

    /// The phone's name, also after it is gone.
    var deviceName: String? {
        guard let device else { return nil }
        return devices[device].map(devices.name(of:)) ?? names[device]
    }

    /// The storage that is shown, if it is there.
    var storage: DeviceStorage? {
        guard let folder = contents?.folder else { return nil }
        return devices.storages(of: folder.device).first { $0.id == folder.storage }
    }

    /// The names of the folders on the way to this one. The first is the storage, or the
    /// phone if it has only one.
    var pathNames: [String] {
        guard let contents, let storage, let deviceName else { return [] }
        let top = devices.storages(of: contents.folder.device).count > 1 ? DeviceWording.name(storage) : deviceName
        return [top] + contents.folder.path.components().map(SafeText.shown)
    }

    /// Opens one of the folders in `pathNames`.
    func openAncestor(_ index: Int) {
        guard let folder = contents?.folder.ancestor(depth: index) else { return }
        open(folder)
    }

    /// What the pane shows now.
    enum Screen: Equatable {
        /// No phone was connected yet, or none is any more.
        case waiting
        case disconnected
        /// The phone is there, but its files can't be used. Never `.ready`.
        case device(DeviceStatus)
        case files
        case emptyFolder(hasHidden: Bool)
        case noResults(query: String)
        case failed(DeviceError)
        case storageMissing
    }

    var screen: Screen {
        guard !devices.devices.isEmpty, let device else { return .waiting }
        guard let status = devices.status(of: device) else { return .disconnected }
        guard case .ready = status else { return .device(status) }
        guard let contents else { return .files }
        guard canRead(contents.folder) else { return .storageMissing }
        guard contents.shown.isEmpty, contents.isSettled else { return .files }
        if !contents.filter.query.isEmpty { return .noResults(query: contents.filter.query) }
        if case .failed(let error) = contents.reading { return .failed(error) }
        return .emptyFolder(hasHidden: contents.hiddenCount > 0)
    }

    private var isShowingFiles: Bool { screen == .files }

    /// The folder that is shown, if files can be copied to it. Not after a failed reading,
    /// when nobody can see where they would go.
    var folderForCopies: PhoneFolder? {
        switch screen {
        case .files, .emptyFolder, .noResults: contents?.folder
        case .waiting, .disconnected, .device, .failed, .storageMissing: nil
        }
    }

    /// What is selected and can be seen.
    var itemsToCopy: [PhoneItem] { isShowingFiles ? contents?.selectedItems ?? [] : [] }

    /// Said above the files when they aren't everything.
    enum Notice: Equatable {
        case interrupted
        case unreadable(UInt64)
    }

    var notice: Notice? {
        guard let contents else { return nil }
        switch screen {
        case .files, .noResults, .emptyFolder: break
        case .waiting, .disconnected, .device, .failed, .storageMissing: return nil
        }
        if case .failed = contents.reading { return .interrupted }
        return contents.unreadable > 0 ? .unreadable(contents.unreadable) : nil
    }
}
