// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation
import ServiceManagement

/// Whether macOS starts Freight Commander when the user logs in.
@MainActor
protocol LoginItem {
    var status: SMAppService.Status { get }
    func register() throws
    func unregister() async throws
    func openSettings()
}

struct MacLoginItem: LoginItem {
    var status: SMAppService.Status { SMAppService.mainApp.status }
    func register() throws { try SMAppService.mainApp.register() }
    func unregister() async throws { try await SMAppService.mainApp.unregister() }
    func openSettings() { SMAppService.openSystemSettingsLoginItems() }
}

/// Opens the window when a phone is connected (ACC-4). Something has to run for that, so
/// macOS starts Freight Commander at login, and then it is only in the menu bar.
@MainActor
@Observable
final class OpenOnConnect {
    private(set) var isOn: Bool
    /// macOS lets the user decide in the System Settings.
    private(set) var needsApproval = false
    private(set) var hasFailed = false
    private(set) var isChanging = false

    @ObservationIgnored private let item: any LoginItem
    @ObservationIgnored private let defaults: UserDefaults
    /// `nil` until macOS has listed the devices for the first time.
    @ObservationIgnored private var known: Set<DeviceId>?
    private static let key = "opensOnConnect"
    /// The name of the app when macOS was last asked. Nothing is stored for 1.0.0.
    private static let nameKey = "opensOnConnectAppName"
    private static let name = "Freight Commander"

    /// Speaks a text to people who use VoiceOver.
    @ObservationIgnored private let announce: @MainActor (String) -> Void

    static var allowText: String {
        String(localized: "Allow Freight Commander under Login Items in System Settings.", bundle: #bundle, comment: "Below a setting that macOS has to allow. “Login Items” is a page there: use Apple’s wording.")
    }

    static var failedText: String {
        String(localized: "macOS didn’t accept this change. Try again.", bundle: #bundle, comment: "Below the setting “Open Freight Commander when an Android device is connected”.")
    }

    init(defaults: UserDefaults, item: any LoginItem, announce: @escaping @MainActor (String) -> Void = { _ in }) {
        self.announce = announce
        self.defaults = defaults
        self.item = item
        isOn = defaults.bool(forKey: Self.key)
        followNewName()
        refresh()
    }

    /// Until 1.0.0 the app was called Ferry.app. macOS may not know it as a login item under its
    /// new name, and that looks as if the user had removed it. So this asks once more, but only
    /// once: after that, what the user does in the System Settings counts.
    private func followNewName() {
        guard defaults.string(forKey: Self.nameKey) != Self.name else { return }
        defaults.set(Self.name, forKey: Self.nameKey)
        if isOn, item.status == .notRegistered || item.status == .notFound { try? item.register() }
    }

    /// The user can also change it in the System Settings.
    func refresh() {
        needsApproval = isOn && item.status == .requiresApproval
        // The user has removed it there. Nothing would start Freight Commander.
        if isOn, !needsApproval, item.status != .enabled { save(false) }
    }

    func set(_ new: Bool) async {
        guard new != isOn, !isChanging else { return }
        isChanging = true
        hasFailed = false
        do {
            if new {
                // This throws if the user has to approve it first.
                do { try item.register() } catch where item.status == .requiresApproval {}
            } else if item.status != .notRegistered, item.status != .notFound {
                try await item.unregister()
            }
            save(new)
        } catch {
            hasFailed = true
        }
        isChanging = false
        refresh()
        if needsApproval { announce(Self.allowText) } else if hasFailed { announce(Self.failedText) }
    }

    private func save(_ new: Bool) {
        isOn = new
        defaults.set(new, forKey: Self.key)
    }

    func openSettings() { item.openSettings() }

    /// Returns whether to open the window. Only for a phone that wasn't there before: after
    /// closing the window, it stays closed.
    func devicesChanged(_ devices: [Device]) -> Bool {
        let ids = Set(devices.map(\.id))
        defer { known = ids }
        return isOn && !ids.subtracting(known ?? []).isEmpty
    }
}
