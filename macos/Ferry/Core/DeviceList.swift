// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Observation

/// The connected devices, for all of the app. Everything here comes from the core's
/// snapshots, so nothing claims a connection that isn't there.
@MainActor
@Observable
final class DeviceList {
    private(set) var devices: [Device] = []
    /// Phones that were added over Wi-Fi and aren't connected (PAIR-7).
    private(set) var away: [Device] = []
    /// macOS can't list USB devices right now, so `devices` may be out of date or empty.
    var hasProblem: Bool { problem != nil }
    private(set) var problem: DeviceError?
    /// Set when a device could not be ejected.
    var ejectProblem: EjectProblem? { didSet { if ejectProblem != nil { onProblem?() } } }
    /// Told when there is something to show in the window.
    @ObservationIgnored var onProblem: (@MainActor () -> Void)?

    struct EjectProblem: Equatable {
        let name: String
    }

    let core: any PhoneCore
    @ObservationIgnored private var following: Task<Void, Never>?
    @ObservationIgnored private var listeners: [@MainActor () -> Void] = []
    /// The check that the user is waiting for, for each device.
    private var requestedChecks: [DeviceId: UInt64] = [:]
    /// The last check whose result only the screen would tell.
    @ObservationIgnored private var lastToTell: UInt64 = 0
    private var ejecting: Set<DeviceId> = []
    /// Asks about unfinished work and ends it (CON-6). The device stays if this is `false`.
    @ObservationIgnored var beforeEject: (@MainActor (DeviceId) async -> Bool)?
    @ObservationIgnored var afterEject: (@MainActor (DeviceId) -> Void)?
    /// The names of devices that may be gone, for their transfers.
    private var names: [DeviceId: String] = [:]

    init(core: any PhoneCore) {
        self.core = core
    }

    deinit {
        following?.cancel()
    }

    /// Does nothing if the devices are followed already.
    func start() {
        guard following == nil else { return }
        following = Task { [weak self, core] in
            do {
                try await core.follow { self?.receive($0) }
                // The app quits, or the task was cancelled.
            } catch is CancellationError {
            } catch {
                self?.stopFollowing(error as? DeviceError ?? .Internal)
            }
        }
    }

    /// `nil` if its files can't be used.
    func shares(of id: DeviceId) -> Shares? { self[id]?.status.shares }

    /// Calls this after every change, in the order in which it was asked for.
    func onChange(_ listener: @escaping @MainActor () -> Void) {
        listeners.append(listener)
    }

    private func receive(_ snapshot: DeviceSnapshot) {
        if problem != snapshot.error { problem = snapshot.error }
        let (here, absent) = (snapshot.devices.filter { !$0.isAway }, snapshot.devices.filter(\.isAway))
        guard here != devices || absent != away else { return }
        let old = devices
        devices = here
        away = absent
        for device in snapshot.devices { names[device.id] = name(of: device) }
        // A result is only about the state that the user asked about.
        requestedChecks = requestedChecks.filter { id, _ in
            old.first { $0.id == id }?.status == status(of: id)
        }
        listeners.forEach { $0() }
    }

    /// What was known about the devices is worth nothing from here on.
    private func stopFollowing(_ error: DeviceError) {
        following = nil
        requestedChecks = [:]
        devices = []
        away = []
        problem = error
        listeners.forEach { $0() }
    }

    // MARK: Looking things up

    subscript(id: DeviceId) -> Device? {
        devices.first { $0.id == id }
    }

    func status(of id: DeviceId) -> DeviceStatus? {
        self[id]?.status
    }

    func isAway(_ id: DeviceId) -> Bool { away.contains { $0.id == id } }

    /// Empty unless the device is ready.
    func storages(of id: DeviceId) -> [DeviceStorage] {
        if case .ready(let storages) = status(of: id) { storages } else { [] }
    }

    func isReady(_ id: DeviceId) -> Bool {
        !storages(of: id).isEmpty
    }

    /// The name to show. Two phones of the same model get their short IDs as well (CON-5).
    func name(of device: Device) -> String {
        let name = DeviceWording.name(device)
        let isShared = (devices + away).contains { $0.id != device.id && DeviceWording.name($0) == name }
        return isShared ? "\(name) (\(device.id.short()))" : name
    }

    /// The name to show for a device that doesn't have to be connected. `saved` is what it was
    /// called before the app was opened.
    func lastName(of id: DeviceId, saved: String? = nil) -> String {
        names[id] ?? DeviceWording.name(saved)
    }

    // MARK: Actions

    /// Looks at the devices again. The core does so by itself too, only not at once.
    /// `tellsResult` is `false` for those who tell it themselves.
    func lookAgain(tellsResult: Bool) {
        start()
        let check = core.checkNow()
        guard check > 0 else { return }
        if tellsResult { lastToTell = check }
        for device in devices { requestedChecks[device.id] = check }
    }

    func tryAgain() { lookAgain(tellsResult: true) }

    /// The last “Try Again” of the user, for devices that it didn't help.
    var failedChecks: [DeviceId: UInt64] {
        requestedChecks.filter { id, check in
            guard check == lastToTell, stillFails(id) else { return false }
            return switch status(of: id) {
            case .notReady, .inUse, .unavailable, .notPaired, .networkBlocked, .notAllowed: true
            case .ready, .connecting, .closed, .away, .reconnecting, nil: false
            }
        }
    }

    /// The user chose “Try Again”, and the device hasn't been looked at since.
    func isChecking(_ id: DeviceId) -> Bool {
        guard let check = requestedChecks[id], let device = self[id] else { return false }
        return device.checks < check
    }

    /// The user chose “Try Again”, and it didn't help.
    func stillFails(_ id: DeviceId) -> Bool {
        guard let check = requestedChecks[id], let device = self[id] else { return false }
        return device.checks >= check
    }

    /// Whether ejecting makes sense. Not while another app has the device (CON-7).
    func canEject(_ id: DeviceId) -> Bool {
        guard !ejecting.contains(id) else { return false }
        return switch status(of: id) {
        case .ready, .notReady, .notAllowed: true
        default: false
        }
    }

    /// The device finishes its work and is let go.
    func isEjecting(_ id: DeviceId) -> Bool { ejecting.contains(id) }

    /// Lets go of a device, so that it can be unplugged. The only way to do it, so that
    /// nobody is spared the question about unfinished work (CON-6).
    func eject(_ id: DeviceId) async {
        guard canEject(id), let device = self[id] else { return }
        ejecting.insert(id)
        defer {
            ejecting.remove(id)
            afterEject?(id)
        }
        if let beforeEject, await !beforeEject(id) { return }
        do {
            try await core.close(id)
        } catch DeviceError.Disconnected {
            // Unplugged meanwhile, or the app quits.
        } catch {
            ejectProblem = EjectProblem(name: name(of: device))
        }
    }
}

extension Device {
    fileprivate var isAway: Bool { status == .away }
    /// Nothing has to be unplugged then. The phone is in the list as long as it is connected.
    var isOverWifi: Bool { location == nil }
}
