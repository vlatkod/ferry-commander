// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Observation

/// Finds out who holds a phone, and takes it back from macOS when the user asks for that
/// (CON-2). Only in the Homebrew version: a sandboxed app can't stop other processes.
///
/// Everything for this is in files called `FixConnection…`. `AppStore.xcconfig` leaves them
/// out, and `#if HOMEBREW` marks the few places that use them.
@MainActor
@Observable
final class FixConnection {
    enum Problem {
        /// The service doesn't end.
        case notStopped
        /// The service ended, but the phone is in use again. Usually the service started again
        /// and was faster.
        case takenAgain
    }

    /// Who uses each phone that is in use.
    private(set) var uses: [DeviceId: PhoneUse] = [:]
    /// Why fixing didn't help the last time.
    private(set) var problems: [DeviceId: Problem] = [:]
    private var fixing: Set<DeviceId> = []
    /// Runs for a moment after fixing becomes possible. See `isNew`.
    private var arming: [DeviceId: Task<Void, Never>] = [:]

    private let devices: DeviceList
    private let system: any FixConnectionSystem
    private let announce: @MainActor (String) -> Void
    private let pause: @Sendable (Duration) async throws -> Void
    @ObservationIgnored private var looking: Task<Void, Never>?

    /// How often to stop the service and try to connect, for one click.
    private static let tries = 3

    init(
        devices: DeviceList, system: any FixConnectionSystem, announce: @escaping @MainActor (String) -> Void,
        pause: @escaping @Sendable (Duration) async throws -> Void = { try await Task.sleep(for: $0) }
    ) {
        self.devices = devices
        self.system = system
        self.announce = announce
        self.pause = pause
    }

    deinit {
        looking?.cancel()
    }

    // MARK: Looking

    /// Call this after every change of the devices. Looks who holds a phone for as long as
    /// one is in use, because that can change without any news from the core.
    func devicesChanged() {
        let inUse = Set(devices.devices.filter { $0.status == .inUse }.map(\.id))
        uses = uses.filter { inUse.contains($0.key) }
        problems = problems.filter { inUse.contains($0.key) }
        guard inUse.isEmpty else {
            if looking == nil { startLooking() }
            return
        }
        looking?.cancel()
        looking = nil
    }

    private func startLooking() {
        looking = Task { [weak self, pause] in
            while !Task.isCancelled {
                await self?.look()
                do { try await pause(.seconds(2)) } catch { return }
            }
        }
    }

    private func look() async {
        for device in devices.devices where device.status == .inUse {
            await look(at: device.id)
        }
    }

    @discardableResult
    private func look(at id: DeviceId) async -> PhoneUse? {
        // Over Wi-Fi, no other app can hold the phone.
        guard let device = devices[id], device.status == .inUse, let location = device.location else { return nil }
        let use = await system.use(ofPhoneAt: location)
        // It may be free or somewhere else by now.
        guard let now = devices[id], now.status == .inUse, now.location == device.location else { return nil }
        let couldFix = canFix(id)
        if uses[id] != use { uses[id] = use }
        if canFix(id), !couldFix, !isFixing(id) { arm(id) }
        return use
    }

    private func arm(_ id: DeviceId) {
        arming[id]?.cancel()
        arming[id] = Task { [weak self, pause] in
            try? await pause(.seconds(1))
            if !Task.isCancelled { self?.arming[id] = nil }
        }
    }

    // MARK: Fixing

    func isFixing(_ id: DeviceId) -> Bool { fixing.contains(id) }

    /// Fixing became possible only just now. The button replaces “Try Again” when Photos is
    /// quit, and a click or key meant for that must not stop anything.
    func isNew(_ id: DeviceId) -> Bool { arming[id] != nil }

    /// Whether the macOS service holds the phone, and nothing speaks against stopping it. If
    /// Photos or Image Capture is open, the user may be importing, so only they can decide
    /// when that is over.
    func canFix(_ id: DeviceId) -> Bool {
        uses[id].map { Self.service(in: $0) != nil } ?? false
    }

    private static func service(in use: PhoneUse) -> ServiceProcess? {
        guard case .service(let process) = use.holder, use.importers.isEmpty else { return nil }
        return process
    }

    /// Stops the macOS service that holds the phone, and connects. Only for a click on the
    /// button that says so. The core goes on trying by itself, whatever comes of this.
    func fix(_ id: DeviceId) async {
        guard canFix(id), !isNew(id), !isFixing(id) else { return }
        fixing.insert(id)
        defer { fixing.remove(id) }
        problems[id] = nil

        var held: [ServiceProcess] = []
        var hasStopped = false
        for _ in 0..<Self.tries {
            // What was known when the user clicked may be out of date.
            guard let use = await look(at: id) else { return }
            if let process = Self.service(in: use) {
                held.append(process)
                // It may have ended by itself, so the phone is tried in any case.
                if await system.stop(process) { hasStopped = true }
                await waitUntilReleased(id, by: process)
            }
            guard await connects(id) == false else { return }
        }
        guard let use = await look(at: id) else { return }
        let problem: Problem
        switch use.holder {
        case .service(let process) where !held.isEmpty:
            problem = held.contains { $0 != process } ? .takenAgain : .notStopped
        case .unknown where hasStopped:
            problem = .takenAgain
        case .service, .unknown, .app, .adb, .terminalApp:
            // Nothing was tried, or the pane says who has the phone now.
            return
        }
        problems[id] = problem
        announce(FixConnectionWording.text(problem))
    }

    /// Stopping takes a moment. It can also take long, if the service has something to finish.
    private func waitUntilReleased(_ id: DeviceId, by process: ServiceProcess) async {
        for _ in 0..<20 {
            guard let use = await look(at: id), use.holder == .service(process) else { return }
            try? await pause(.milliseconds(100))
        }
    }

    /// `false` if the phone is still in use, `nil` if it can't be checked any more.
    private func connects(_ id: DeviceId) async -> Bool? {
        devices.lookAgain(tellsResult: false)
        guard devices.isChecking(id) else { return nil }
        while devices.isChecking(id) { try? await pause(.milliseconds(50)) }
        return devices.status(of: id) != .inUse
    }
}
