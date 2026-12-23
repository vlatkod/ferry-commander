// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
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
    #if HOMEBREW
        let fix: FixConnection
    #endif
    /// The search field is in use.
    var isSearching = false

    /// Speaks a text to people who use VoiceOver.
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    @ObservationIgnored private var announced: [Device] = []

    init(core: any PhoneCore, defaults: UserDefaults, announce: @escaping @MainActor (String) -> Void) {
        devices = DeviceList(core: core)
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
    }

    func start() {
        devices.start()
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
