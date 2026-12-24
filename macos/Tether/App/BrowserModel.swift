// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Observation

/// Everything behind the main window. There is one for the app, because the app has one
/// main window: two panes will be the way to see two folders at once.
@MainActor
@Observable
final class BrowserModel {
    let devices: DeviceList
    let preferences: BrowsePreferences
    let shortcuts: ShortcutFinder
    let pane: PaneModel
    let access: FolderAccess
    let transfers: TransferList
    let copies: CopyStarter
    /// The list of transfers is open.
    var isShowingTransfers = false
    #if HOMEBREW
        let fix: FixConnection
    #endif
    /// The search field is in use.
    var isSearching = false

    /// Speaks a text to people who use VoiceOver.
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    @ObservationIgnored private var announced: [Device] = []
    @ObservationIgnored private let confirm: @MainActor (NSAlert) -> NSApplication.ModalResponse
    @ObservationIgnored private let keepAwake = KeepAwake()
    /// What has to end before the app quits. Needs no turn of the main actor.
    @ObservationIgnored let shutDown: @Sendable () async throws -> Void

    /// `confirm` shows a question and returns its answer.
    init(
        core: any PhoneCore, access: FolderAccess, chooser: any FolderChooser, defaults: UserDefaults,
        queueFolder: String, deliveries: Deliveries = Deliveries(), confirm: @escaping @MainActor (NSAlert) -> NSApplication.ModalResponse = { $0.runModal() },
        announce: @escaping @MainActor (String) -> Void
    ) {
        devices = DeviceList(core: core)
        self.access = access
        self.confirm = confirm
        transfers = TransferList { [gate = access.gate] in
            let queue = try await core.openQueue(in: queueFolder, folders: gate)
            // Only now, because another copy of the app could be using them otherwise.
            await offMain { CopyStarter.removeAbandonedFiles() }
            return queue
        }
        copies = CopyStarter(transfers: transfers, access: access, chooser: chooser, deliveries: deliveries)
        shutDown = {
            // At the same time: a slow drive must not keep the phone from being told to stop.
            async let ended: Void = deliveries.end()
            try await core.shutDown()
            await ended
        }
        preferences = BrowsePreferences(defaults: defaults)
        shortcuts = ShortcutFinder(devices: devices)
        pane = PaneModel(devices: devices, preferences: preferences)
        self.announce = announce
        #if HOMEBREW
            fix = FixConnection(devices: devices, system: MacSystem(), announce: announce)
            devices.onChange { [fix] in fix.devicesChanged() }
        #endif

        preferences.onChange = { [pane] in pane.preferencesChanged() }
        // The pane comes first, so that its folder is read before the shortcuts.
        devices.onChange { [pane] in pane.devicesChanged() }
        devices.onChange { [shortcuts] in shortcuts.devicesChanged() }
        devices.onChange { [weak self] in self?.tellNews() }
        devices.beforeEject = { [weak self] in await self?.endTransfers(on: $0) ?? true }
        devices.afterEject = { [transfers] in transfers.letBack($0) }
        transfers.onNews = { [weak self] in self?.tell($0) }
        transfers.onWorking = { [keepAwake] in keepAwake.set($0) }
    }

    func start() {
        devices.start()
        transfers.start()
    }

    // MARK: Transfers

    var transferActions: TransferActions {
        TransferActions(transfers: transfers, devices: devices, copies: copies)
    }

    private func tell(_ news: TransferList.News) {
        if let text = TransferWording.announcement(news) { announce(text) }
        switch news {
        case .started:
            break
        case .asks:
            // Copying waits for the user, who may be somewhere else by now.
            NSApp?.requestUserAttention(.informationalRequest)
        case .finished(let item, _, _), .canceled(let item):
            // Something has come or gone, but only these transfers can say where.
            let changed = transfers.items.contains {
                $0.operation == item.operation && ($0.transfer.isToDevice || $0.transfer.moves)
                    && $0.transfer.device == pane.device
                    && $0.transfer.deviceFolder == pane.contents?.folder.path
            }
            if changed { pane.refresh() }
        }
    }

    /// Whether the app may quit. Asks if that would stop a transfer (TRF-9).
    func mayQuit() -> Bool {
        let totals = transfers.totals
        guard totals.needsApp else { return true }
        return TransferConfirmation.isConfirmed(confirm(TransferConfirmation.quit(totals.unfinished, dragged: totals.dragged)))
    }

    /// Whether the device may be ejected. Nothing uses it any more then.
    private func endTransfers(on device: DeviceId) async -> Bool {
        let count = transfers.unfinished(on: device).count
        if count > 0 {
            let alert = TransferConfirmation.eject(devices.lastName(of: device), count)
            guard TransferConfirmation.isConfirmed(confirm(alert)) else { return false }
        }
        await transfers.letGo(of: device)
        return true
    }

    func copySelection(moves: Bool) {
        guard let folder = pane.folderForCopies else { return }
        let items = pane.itemsToCopy
        Task { await copies.copyToMac(items, from: folder, moves: moves) }
    }

    func copyFromMac() {
        guard let folder = pane.folderForCopies else { return }
        Task { await copies.copyFromMac(into: folder) }
    }

    private func tellNews() {
        let now = devices.devices
        // The name that a phone had, because it isn't in the list any more.
        let news = DeviceWording.news(from: announced, to: now) { devices.name(of: $0) }
        announced = now
        news.forEach(announce)
    }

    func refresh() {
        pane.refresh()
        if let device = pane.device { shortcuts.refresh(device) }
    }

    /// The phone in the pane, if it can be ejected.
    var ejectable: DeviceId? {
        pane.device.flatMap { devices.canEject($0) ? $0 : nil }
    }

    func eject(_ id: DeviceId) {
        Task { await devices.eject(id) }
    }

    // MARK: The sidebar

    enum Place: Hashable {
        case device(DeviceId)
        case folder(PhoneFolder)
    }

    /// The place in the sidebar that the pane shows, if there is one.
    var place: Place? {
        guard let device = pane.device, devices[device] != nil else { return nil }
        guard devices.isReady(device), let folder = pane.contents?.folder else { return .device(device) }
        let hasRowsForStorages = devices.storages(of: device).count > 1
        return folder.isTop && !hasRowsForStorages ? .device(device) : .folder(folder)
    }

    func go(to place: Place) {
        switch place {
        case .device(let id): pane.show(id)
        case .folder(let folder): pane.open(folder)
        }
    }
}
