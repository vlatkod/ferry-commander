// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// What is behind the sheet for importing, for one phone and for as long as the sheet is
/// open (IMP-1, IMP-4).
///
/// What is imported is what was counted and shown. Whenever that may not be true any more,
/// it is counted again, and the originals are not deleted unless the user asks once more.
@MainActor
@Observable
final class SmartImport: Identifiable {
    enum Stage {
        case finding
        case found(any FoundPhotos, ImportSummary)
        /// Before the first import over Wi-Fi: is it one of these phones (SAME-1)?
        case asking([KnownPhone])
        /// The phone can't be used. `nil` if it isn't connected.
        case unusable(DeviceStatus?)
        /// With nothing to say if the search was just stopped.
        case failed(String?)
        /// Closed, or everything is in the queue.
        case over
    }

    /// What has to stay the same for the count to be true.
    private struct Phone: Equatable {
        let connections: UInt64
        let storages: [StorageId]
        let shares: Shares?
    }

    /// Changes if the user says that it is the same phone as one with a cable.
    private(set) var device: DeviceId
    private(set) var stage = Stage.finding
    var byDay = false
    /// The phone deletes nothing while it shares only photos (SHR-4).
    var canDelete: Bool { shares == .allFiles }
    var shares: Shares { devices.shares(of: device) ?? .allFiles }
    /// Never stored, and off whenever something new was counted (IMP-4).
    var deletesOriginals = false {
        didSet { if deletesOriginals, !oldValue { announce(ImportWording.deleteWarning) } }
    }
    var destination: ChosenFolder.ID? {
        // It can be removed in Settings while the sheet is open.
        get { access.folders.contains { $0.id == picked } ? picked : nil }
        set {
            if newValue != picked { problem = nil }
            picked = newValue
        }
    }
    private var picked: ChosenFolder.ID?
    /// Why nothing was started.
    private(set) var problem: String? {
        didSet { if let problem { announce(problem) } }
    }
    private(set) var isStarting = false
    /// The files are being added. That can't be taken back any more.
    private(set) var isAdding = false

    @ObservationIgnored private let devices: DeviceList
    @ObservationIgnored private let transfers: TransferList
    @ObservationIgnored private let samePhones: SamePhones
    @ObservationIgnored private let access: FolderAccess
    @ObservationIgnored private let preferences: BrowsePreferences
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    /// Told when everything is in the queue, to close the sheet.
    @ObservationIgnored private let done: @MainActor (SmartImport) -> Void
    @ObservationIgnored private var search: Task<Void, Never>?
    /// What the last search has found.
    @ObservationIgnored private var counted: (any FoundPhotos)?
    /// The user isn't sure whether it is the same phone. The next import asks again.
    private(set) var isUnsure = false
    /// The phone that this one is by the answer. It isn't in the list yet.
    @ObservationIgnored private var next: DeviceId?
    private(set) var isAnswering = false
    /// The phone as it was when the search began.
    @ObservationIgnored private var searched: Phone?

    init(
        device: DeviceId, devices: DeviceList, transfers: TransferList, samePhones: SamePhones, access: FolderAccess,
        preferences: BrowsePreferences, announce: @escaping @MainActor (String) -> Void,
        done: @escaping @MainActor (SmartImport) -> Void
    ) {
        self.device = device
        self.devices = devices
        self.transfers = transfers
        self.samePhones = samePhones
        self.access = access
        self.preferences = preferences
        self.announce = announce
        self.done = done
        // A folder that was removed is not quietly replaced by another one (ACC-3).
        picked = access.folders.first { $0.id == preferences.importFolder }?.id
    }

    deinit {
        search?.cancel()
    }

    var name: String { devices.lastName(of: device) }

    private var phone: Phone? {
        guard let current = devices[device], case .ready(let storages) = current.status else { return nil }
        return Phone(connections: current.connections, storages: storages.map(\.id), shares: current.status.shares)
    }

    // MARK: Finding

    /// Counts what is new, from the beginning.
    func find() {
        if case .over = stage { return }
        search?.cancel()
        deletesOriginals = false
        problem = nil
        searched = phone
        guard searched != nil else {
            stage = .unusable(devices.status(of: device))
            announce(ImportWording.unusable(devices.status(of: device), name: name))
            return
        }
        stage = .finding
        search = Task { [weak self, transfers, device] in
            do {
                let photos = try await transfers.findNewPhotos(on: device)
                self?.found(photos)
            } catch {
                guard !Task.isCancelled, let name = self?.name else { return }
                self?.finished(.failed(ImportWording.problem(error, name: name)))
            }
        }
    }

    private func found(_ photos: any FoundPhotos) {
        let phones = photos.couldBe()
        counted = photos
        finished(phones.isEmpty || isUnsure ? .found(photos, photos.summary()) : .asking(phones))
    }

    private func finished(_ result: Stage) {
        // A newer search, or nobody, is waiting then.
        guard !Task.isCancelled else { return }
        stage = result
        switch result {
        case .found(_, let summary): announce(ImportWording.spoken(summary, name: name))
        case .failed(let text): if let text { announce(text) }
        case .asking(let phones): announce("\(SamePhoneWording.title) \(SamePhoneWording.body(name: name, phones: phones))")
        case .finding, .unusable, .over: break
        }
    }

    // MARK: The same phone

    /// The user has answered whether this is one of the phones with a cable.
    func answer(_ answer: SamePhone) async {
        guard case .asking = stage, !isAnswering, let counted else { return }
        problem = nil
        if case .open = answer {
            isUnsure = true
            finished(.found(counted, counted.summary()))
            return
        }
        isAnswering = true
        defer { isAnswering = false }
        do {
            try await samePhones.say(answer, about: device)
        } catch {
            if case .asking = stage { problem = ImportWording.problem(error, name: name) }
            return
        }
        // It appears with that ID in a moment, or once the file that is being copied is done.
        if let phone = answer.phone, phone != device { next = phone }
        // The sheet can be closed, or the phone away. The answer still counts.
        guard case .asking = stage else { return devicesChanged() }
        guard next != nil else { return finished(.found(counted, counted.summary())) }
        stage = .finding
        devicesChanged()
    }

    /// Whether it still waits for the phone to appear with its other ID.
    private func isMoving() -> Bool {
        guard let next else { return false }
        if devices[next] == nil, devices[device] != nil { return true }
        device = next
        self.next = nil
        // What was counted is about the other ID.
        searched = nil
        return false
    }

    /// The phone has another ID from now on, because the answer was changed in Settings.
    func follow(_ old: DeviceId, to new: DeviceId) {
        guard device == old else { return }
        device = new
        next = nil
        searched = nil
        devicesChanged()
    }

    /// For “Look Again”, after a search has failed.
    func lookAgain() {
        devices.tryAgain()
        find()
    }

    func devicesChanged() {
        if case .over = stage { return }
        if isMoving() { return }
        if let phone {
            // Connected again, another memory card, or back from being locked.
            if phone != searched { find() }
        } else {
            if case .unusable(let status) = stage, status == devices.status(of: device) { return }
            // Ends the search, too.
            find()
        }
    }

    func close() {
        search?.cancel()
        stage = .over
        deletesOriginals = false
    }

    // MARK: The destination

    func chooseDestination() async {
        do {
            if let id = try await access.chooseFolder(replacing: destination) { destination = id }
        } catch {
            problem = error.explanation
        }
    }

    // MARK: Starting

    var canStart: Bool {
        guard case .found(_, let summary) = stage else { return false }
        return summary.files > 0 && destination != nil && !isStarting
    }

    /// Adds what was counted to the queue, as the sheet shows it now.
    func start() async {
        guard canStart, case .found(let photos, _) = stage, let folder = destination else { return }
        let (searched, byDay, deletes) = (searched, byDay, deletesOriginals)
        /// Whether the sheet is still open with the same count, and the phone is the same.
        func isCurrent() -> Bool {
            guard case .found(let current, _) = stage else { return false }
            return current === photos && phone == searched
        }
        /// And whether the folder and the options are the same, too.
        func isUnchanged() -> Bool {
            isCurrent() && destination == folder && self.byDay == byDay && deletesOriginals == deletes
        }
        isStarting = true
        problem = nil
        defer {
            isStarting = false
            isAdding = false
        }
        do {
            guard let location = try await open(folder, isCurrent: isCurrent, isUnchanged: isUnchanged) else { return }
            // In the App Store version, the access lasts as long as `location`.
            defer { withExtendedLifetime(location) {} }
            let path = location.withPath { $0 }
            guard isUnchanged() else { return }
            let space = try await transfers.space(for: photos, in: path, byDay: byDay)
            let (needed, overflows) = space.needed.addingReportingOverflow(await transfers.bytesToCome(onDriveOf: path))
            // The phone may have gone, or the user may have closed the sheet.
            guard isUnchanged() else { return }
            if overflows || needed > space.available {
                problem = TransferWording().text(TransferError.notEnoughSpace(needed: needed, available: space.available))
                return
            }
            isAdding = true
            try await transfers.importPhotos(
                photos, from: device, into: path, byDay: byDay, deleteOriginals: deletes && canDelete
            )
            preferences.importFolder = folder
            close()
            done(self)
        } catch {
            // Otherwise nobody waits for this one any more.
            if isCurrent() { problem = ImportWording.problem(error, name: name) }
        }
    }

    /// Opens the destination, and asks for it if Freight Commander can't use it (ACC-5). `nil` if the
    /// user cancels, or chooses another folder, which is shown first.
    private func open(
        _ id: ChosenFolder.ID, isCurrent: () -> Bool, isUnchanged: () -> Bool
    ) async throws -> FolderLocation? {
        let root = MacFolder(root: id, names: [])
        do {
            return try await access.location(of: root, forWriting: true)
        } catch FolderProblem.readOnly {
            throw FolderProblem.readOnly
        } catch {
            // A slow drive can fail long after the sheet was closed. No dialog may open then.
            guard isUnchanged() else { return nil }
            // The dialog can replace the old folder in the list, so `destination` isn't compared.
            guard let chosen = try await access.chooseFolder(replacing: id), isCurrent() else { return nil }
            guard chosen == id else {
                destination = chosen
                problem = ImportWording.otherFolder
                return nil
            }
            return try await access.location(of: root, forWriting: true)
        }
    }
}
