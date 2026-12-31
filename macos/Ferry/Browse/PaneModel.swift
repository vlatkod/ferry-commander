// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// One file pane: which folder it shows, how it got there, and what it shows instead while
/// the phone or the folder on the Mac can't be used.
@MainActor
@Observable
final class PaneModel {
    /// The phone that this pane is about. It stays the same after the phone was unplugged,
    /// so that the pane can return to its folder. `nil` while the pane shows the Mac.
    private(set) var device: DeviceId?
    /// The pane shows the Mac, although maybe no folder was chosen yet.
    private(set) var isOnMac = false
    /// Nobody sees the pane while there is only the other one. Then it reads nothing, and
    /// keeps no folder open.
    @ObservationIgnored private var isShown = true
    /// The view of a storage is in front of the panes. They stay as they are, but no command may be
    /// about files that nobody sees.
    var isCovered = false
    /// Why the folder that the user just chose can't be used.
    private var choiceProblem: FolderProblem?
    /// `nil` until the phone was ready once, or a folder on the Mac was chosen.
    private(set) var contents: FolderContents?
    private var back: [FolderContents] = []
    private var forward: [FolderContents] = []

    private let devices: DeviceList
    private let preferences: BrowsePreferences
    private let access: FolderAccess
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

    init(devices: DeviceList, preferences: BrowsePreferences, access: FolderAccess, startsOnMac: Bool = false) {
        self.access = access
        isOnMac = startsOnMac
        isChosen = startsOnMac
        self.devices = devices
        self.preferences = preferences
    }

    // MARK: Following the devices

    /// Call this after every change of the devices.
    func devicesChanged() {
        for device in devices.devices + devices.away { names[device.id] = devices.name(of: device) }
        chooseDevice()
        for device in devices.devices {
            if case .ready(let storages) = device.status {
                connected(device, storages)
            }
        }
        for visit in visits where !canRead(visit.place) {
            guard let folder = visit.folder else { continue }
            // If the phone is ready but the storage is gone, another card may get its ID.
            visit.forget(keepingPlace: !devices.isReady(folder.device))
        }
        openIfPossible()
    }

    /// The phone has another ID from now on, because the user has said that it is the same one as
    /// with a cable, or not. The pane keeps its folder.
    func follow(_ old: DeviceId, to new: DeviceId) {
        func moved(_ visit: FolderContents) -> FolderContents {
            guard let folder = visit.folder, folder.device == old else { return visit }
            visit.stop()
            return visitor(PhoneFolder(device: new, storage: folder.storage, path: folder.path))
        }
        back = back.map(moved)
        forward = forward.map(moved)
        contents = contents.map(moved)
        // It is another connection, so the storages are found again.
        known[new] = known.removeValue(forKey: old).map { Known(connections: .max, storages: $0.storages) } ?? known[new]
        if device == old { device = new }
    }

    private func chooseDevice() {
        // The user went to the Mac, and a phone must not take that away.
        guard !isOnMac else { return }
        // The user has chosen a phone that isn't there, and reads how to connect it.
        if let device, isChosen, contents == nil, devices.isAway(device) { return }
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
        if let last = back.last, last.folder?.device == next.id {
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
            defer {
                if old.storages.first?.shares != storages.first?.shares { sharingChanged(device.id) }
            }
            // While the phone was locked, another card may have got the ID of the first one.
            for visit in visits where visit.folder?.device == device.id {
                func find(_ storages: [DeviceStorage]) -> DeviceStorage? {
                    storages.first { $0.id == visit.folder?.storage }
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
            guard let folder = visit.folder, folder.device == device.id else { return visit }
            visit.stop()
            guard let before = old.storages.first(where: { $0.id == folder.storage }),
                  let storage = Self.same(before, in: storages)
            else { return nil }
            return visitor(PhoneFolder(device: device.id, storage: storage.id, path: folder.path))
        }
        back = back.compactMap(moved)
        forward = forward.compactMap(moved)
        if let contents, contents.folder?.device == device.id {
            self.contents = moved(contents)
            isReturning = true
        }
    }

    /// Other files can be seen now. What is on the screen stays until the folder was read again.
    private func sharingChanged(_ device: DeviceId) {
        for visit in visits where visit.folder?.device == device && visit.reading != .notRead {
            if visit === contents, isShown { visit.read() } else { visit.forget(keepingPlace: true) }
        }
    }

    /// Storages have no lasting ID, so this goes by the name, if only one has it.
    static func same(_ storage: DeviceStorage, in storages: [DeviceStorage]) -> DeviceStorage? {
        let matching = storages.filter {
            ExactText($0.name) == ExactText(storage.name) && $0.isRemovable == storage.isRemovable
        }
        if matching.count == 1 { return matching[0] }
        // The phone itself can have another name over Wi-Fi than with a cable.
        let own = storages.filter { !$0.isRemovable }
        return !storage.isRemovable && own.count == 1 ? own[0] : nil
    }

    private func openIfPossible() {
        guard isShown, let device, devices.isReady(device) else { return }
        if contents == nil, let storage = Self.internalStorage(devices.storages(of: device)) {
            contents = top(of: storage, on: device).map(visitor)
        }
        if let contents, contents.reading == .notRead, canRead(contents.place) {
            contents.read()
        }
    }

    /// The first one that can't be taken out, as the core decides it for the terminal app.
    static func internalStorage(_ storages: [DeviceStorage]) -> DeviceStorage? {
        storages.first { !$0.isRemovable } ?? storages.first
    }

    private func top(of storage: DeviceStorage, on device: DeviceId) -> PhoneFolder? {
        PhoneFolder(top: storage.id, of: device)
    }

    private func canRead(_ place: FolderPlace) -> Bool {
        switch place {
        case .phone(let folder): devices.storages(of: folder.device).contains { $0.id == folder.storage }
        case .mac(let folder): access.folders.contains { $0.id == folder.root }
        }
    }

    // MARK: On the Mac

    /// Call this when the pane appears.
    func show() {
        isShown = true
        if let contents {
            contents.pendingPosition = contents.position ?? contents.pendingPosition
            refresh()
        } else if isOnMac, let first = access.folders.first {
            open(.mac(MacFolder(root: first.id)))
        } else {
            openIfPossible()
        }
    }

    /// Call this when only the other pane stays.
    func hide() {
        isShown = false
        contents?.stop()
    }

    private func showMac() {
        isOnMac = true
        isChosen = true
        device = nil
    }

    /// Asks for a folder and shows it. `replacing` is for one that can't be used any more.
    func chooseFolder(replacing: Bool = false) async {
        let old = replacing ? contents?.place.mac?.root : nil
        do throws(FolderProblem) {
            guard let id = try await access.chooseFolder(replacing: old) else { return }
            open(.mac(MacFolder(root: id)))
            // It can be the same one, which works again.
            if contents?.reading != .underway { refresh() }
        } catch {
            remember()
            contents = nil
            choiceProblem = error
            showMac()
        }
    }

    /// Call this after the chosen folders have changed.
    func foldersChanged() {
        func isGone(_ visit: FolderContents) -> Bool { visit.place.mac != nil && !canRead(visit.place) }
        // Their access ends with them.
        visits.filter(isGone).forEach { $0.forget(keepingPlace: false) }
        back.removeAll(where: isGone)
        forward.removeAll(where: isGone)
        if contents.map(isGone) == true { contents = nil }
    }

    // MARK: Going somewhere

    private var visits: [FolderContents] { back + forward + (contents.map { [$0] } ?? []) }

    private func visitor(_ place: FolderPlace) -> FolderContents {
        switch place {
        case .phone(let folder): visitor(folder)
        case .mac(let folder):
            FolderContents(
                folder: folder, access: access, sort: sort, filter: ItemFilter(showsHidden: preferences.showsHidden)
            )
        }
    }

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
            case .Disconnected, .NotReady, .InUse, .Device, .Away, .Reconnecting, .NotPaired, .NetworkBlocked, .NotAllowed:
                // Something is wrong with the phone. The core finds out what.
                devices.core.checkNow()
            case .Discovery, .NotFound, .NotAFolder, .DuplicateName, .InvalidPath, .AccessDenied, .NotShared, .Changed, .Internal, nil:
                break
            }
        }
        return contents
    }

    /// Shows a phone, for the sidebar: its files, or why they can't be used.
    func show(_ id: DeviceId) {
        isChosen = true
        isAdrift = false
        guard let storage = Self.internalStorage(devices.storages(of: id)), let top = top(of: storage, on: id) else {
            if device != id {
                remember()
                contents = nil
                device = id
                isOnMac = false
            }
            return
        }
        open(.phone(top))
    }

    func open(_ place: FolderPlace) {
        guard canRead(place) else { return }
        isChosen = true
        guard place != contents?.place else { return }
        remember()
        arrive(visitor(place))
    }

    /// Opens a folder in the current one. Files can't be opened yet.
    func open(_ item: FileItem) {
        guard let folder = contents?.place.folder(item) else { return }
        open(folder)
    }

    var canOpenSelection: Bool { folderToOpen != nil }

    func openSelection() {
        if let folderToOpen { open(folderToOpen) }
    }

    private var folderToOpen: FolderPlace? {
        guard isShowingFiles, let contents, contents.selectedItems.count == 1 else { return nil }
        return contents.place.folder(contents.selectedItems[0])
    }

    var canGoUp: Bool { !isCovered && (contents.map { canRead($0.place) && !$0.place.isTop } ?? false) }

    /// Opens the folder that this one is in, with this one selected in it.
    func goUp() {
        guard canGoUp, let place = contents?.place, let parent = place.parent, let name = place.names.last
        else { return }
        open(parent)
        let here = ItemID(place: parent, name: ExactText(name), occurrence: 0)
        contents?.select([here])
        contents?.pendingPosition = .visible(here)
    }

    /// Whether there is a folder to go back to. Those on other phones that aren't ready are
    /// left out.
    var canGoBack: Bool { !isCovered && back.contains { canRead($0.place) } }
    var canGoForward: Bool { !isCovered && forward.contains { canRead($0.place) } }

    func goBack() {
        guard let index = back.lastIndex(where: { canRead($0.place) }) else { return }
        let target = back.remove(at: index)
        if let contents { forward.append(contents) }
        arrive(target)
    }

    func goForward() {
        guard let index = forward.lastIndex(where: { canRead($0.place) }) else { return }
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
        device = next.folder?.device
        isOnMac = next.place.mac != nil
        choiceProblem = nil
        isChosen = true
        // Once the user went somewhere, the pane waits for that phone, and not for any.
        isAdrift = false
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
        guard let contents, canRead(contents.place) else { return }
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

    /// Which files the phone shares. A folder on the Mac has everything.
    var shares: Shares { storage?.shares ?? .allFiles }

    /// Why nothing can be changed here, although the files can be seen.
    var whyReadOnly: String? {
        shares == .allFiles ? nil : SharingText.readOnly(deviceName ?? DeviceWording.unnamed)
    }

    /// Bytes on the storage or disk that is shown, if that is known.
    var free: UInt64? { isOnMac ? contents?.free : storage?.free }

    /// The names of the folders on the way to this one. The first is the storage, or the
    /// phone if it has only one. On the Mac, it is the folder that the user chose.
    var pathNames: [String] {
        guard let contents, let top = topName(of: contents.place) else { return [] }
        return [top] + contents.place.names.map(SafeText.shown)
    }

    private func topName(of place: FolderPlace) -> String? {
        switch place {
        case .phone(let folder):
            guard let storage, let deviceName else { return nil }
            return devices.storages(of: folder.device).count > 1 ? DeviceWording.name(storage) : deviceName
        case .mac(let folder):
            return access.folders.first { $0.id == folder.root }.map { SafeText.shown($0.name) }
        }
    }

    /// Opens one of the folders in `pathNames`.
    func openAncestor(_ index: Int) {
        guard let place = contents?.place.ancestor(depth: index) else { return }
        open(place)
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
        /// The folder on the Mac can't be used. `.notChosen` if there is none yet.
        case macFolder(FolderProblem)
    }

    var screen: Screen {
        if isOnMac {
            guard let contents, canRead(contents.place) else { return .macFolder(choiceProblem ?? .notChosen) }
            if case .unavailable(let problem) = contents.reading { return .macFolder(problem) }
            return screen(of: contents)
        }
        if let device, devices.isAway(device) { return .device(.away) }
        guard !devices.devices.isEmpty, let device else { return .waiting }
        guard let status = devices.status(of: device) else { return .disconnected }
        guard case .ready = status else { return .device(status) }
        guard let contents else { return .files }
        guard canRead(contents.place) else { return .storageMissing }
        return screen(of: contents)
    }

    private func screen(of contents: FolderContents) -> Screen {
        guard contents.shown.isEmpty, contents.isSettled else { return .files }
        if !contents.filter.query.isEmpty { return .noResults(query: contents.filter.query) }
        if case .failed(let error) = contents.reading { return .failed(error) }
        return .emptyFolder(hasHidden: contents.hiddenCount > 0)
    }

    private var isShowingFiles: Bool { !isCovered && screen == .files }

    /// Why the folder can't be shown, or not all of it, for people who use VoiceOver (A11Y-2).
    /// Problems with the phone itself are told by `DeviceWording.news`.
    var spokenState: SpokenProblems.State {
        let screen = screen
        switch screen {
        case .waiting, .disconnected, .device: return .undecided
        case .macFolder(.notChosen): return .fine
        case .macFolder, .storageMissing: break
        case .files, .failed, .emptyFolder, .noResults:
            switch contents?.reading {
            case .complete, .unavailable: break
            case .failed(.Disconnected), .failed(.NotReady), .failed(.InUse), .failed(.Away), .failed(.Reconnecting), .underway,
                 .notRead, nil:
                return .undecided
            case .failed: break
            }
        }
        if let notice { return .problem(notice.text()) }
        switch screen {
        case .failed, .macFolder, .storageMissing:
            guard let message = PaneMessage(screen, device: "") else { return .fine }
            return .problem([message.title, message.text].compactMap(\.self).joined(separator: ". "))
        case .waiting, .disconnected, .device, .files, .emptyFolder, .noResults: return .fine
        }
    }

    /// How often the user has tried to read a folder again after a problem.
    private(set) var attempts = 0

    func tryAgain() {
        attempts += 1
        refresh()
    }

    /// The folder that is shown, if files can be copied to it. Not after a failed reading,
    /// when nobody can see where they would go.
    var placeForCopies: FolderPlace? {
        if isCovered { return nil }
        return switch screen {
        case .files, .emptyFolder, .noResults: contents?.place
        case .waiting, .disconnected, .device, .failed, .storageMissing, .macFolder: nil
        }
    }

    /// What is selected and can be seen.
    var itemsToCopy: [FileItem] { isShowingFiles ? contents?.selectedItems ?? [] : [] }

    /// Said above the files when they aren't everything.
    enum Notice: Equatable {
        case interrupted
        case unreadable(UInt64)
    }

    var notice: Notice? {
        guard let contents else { return nil }
        switch screen {
        case .files, .noResults, .emptyFolder: break
        case .waiting, .disconnected, .device, .failed, .storageMissing, .macFolder: return nil
        }
        if case .failed = contents.reading { return .interrupted }
        return contents.unreadable > 0 ? .unreadable(contents.unreadable) : nil
    }
}
