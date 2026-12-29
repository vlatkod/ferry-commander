// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// Nothing here stops anything: `StandInMac` takes the place of macOS.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct FixConnectionTests {
    private let core = StandInCore()
    private let mac = StandInMac()
    private let list: DeviceList
    private let fix: FixConnection
    private let spoken = Spoken()
    private let id = phone().id

    init() {
        let (core, mac, spoken) = (core, mac, spoken)
        list = DeviceList(core: core)
        fix = FixConnection(devices: list, system: mac, announce: { spoken.texts.append($0) }) { time in
            // How long a new button can't be used.
            if time == .seconds(1) { return try await mac.notEarly() }
            await mac.timePassed()
            // Nobody waits for real time to pass.
            try await Task.sleep(for: .milliseconds(1))
        }
        list.onChange(fix.devicesChanged)
        list.start()
        // What the core does when it is asked to try again.
        mac.onLook = { [weak list, mac, core] in
            guard let list, core.checks > 0, let device = list.devices.first, device.checks < core.checks else { return }
            core.send([phone(mac.isFree ? .ready(storages: [storage()]) : .inUse, checks: core.checks, location: 7)])
        }
    }

    private func connect(_ use: PhoneUse) async throws {
        mac.use = use
        core.send([phone(.inUse, location: 7)])
        try await waitUntil { fix.uses[id] == use && (mac.isEarly || !fix.isNew(id)) }
    }

    private func service(_ number: UInt32) -> PhoneUse { PhoneUse(holder: .service(StandInMac.process(number))) }

    private var message: PaneMessage? {
        FixConnectionWording.message(fix, id, device: "Pixel", stillFails: false)
    }

    @Test("Looking stops nothing. One click stops the service, and the phone connects")
    func success() async throws {
        try await connect(service(1))
        #expect(message?.action == .fixConnection && message?.result == nil)
        #expect(mac.stopped.isEmpty && core.checks == 0)

        await fix.fix(id)
        #expect(mac.stopped == [StandInMac.process(1)])
        #expect(list.isReady(id) && fix.problems.isEmpty && !fix.isFixing(id))
        #expect(fix.uses.isEmpty && spoken.texts.isEmpty)
    }

    @Test("A service that starts again at once is stopped a few times, and then the user hears so")
    func startsAgain() async throws {
        mac.restarts = 100
        try await connect(service(1))
        await fix.fix(id)
        #expect(mac.stopped == [1, 2, 3].map(StandInMac.process))
        #expect(fix.problems[id] == .takenAgain)
        #expect(message?.result == FixConnectionWording.text(.takenAgain) && message?.steps.count == 3)
        #expect(spoken.texts == [FixConnectionWording.text(.takenAgain)])
        // The user can try again, and it can work then.
        #expect(message?.action == .fixConnection)
        mac.restarts = 0
        await fix.fix(id)
        #expect(list.isReady(id) && fix.problems.isEmpty)
    }

    @Test("A service that is slower than Freight Commander the second time doesn't matter")
    func startsAgainOnce() async throws {
        mac.restarts = 1
        try await connect(service(1))
        await fix.fix(id)
        #expect(mac.stopped.count == 2 && list.isReady(id))
    }

    @Test("A phone that stays in use for an unknown reason is not passed over in silence")
    func stillInUse() async throws {
        mac.staysInUse = true
        try await connect(service(1))
        await fix.fix(id)
        #expect(mac.stopped.count == 1 && fix.uses[id]?.holder == .unknown(adbHasDevice: false))
        #expect(fix.problems[id] == .takenAgain && message?.result == FixConnectionWording.text(.takenAgain))
        #expect(message?.steps.count == 3 && spoken.texts == [FixConnectionWording.text(.takenAgain)])
    }

    @Test("Freight Commander connects only after the service has let go")
    func waitsForRelease() async throws {
        mac.releaseTakes = 5
        mac.onRelease = { [core] in #expect(core.checks == 0) }
        try await connect(service(1))
        await fix.fix(id)
        #expect(mac.releaseTakes == 0 && mac.stopped.count == 1 && core.checks == 1 && list.isReady(id))
    }

    @Test("A second click while the first one is carried out does nothing")
    func doubleClick() async throws {
        try await connect(service(1))
        mac.onStop = { [mac, fix, id] in
            mac.onStop = {}
            #expect(fix.isFixing(id))
            await fix.fix(id)
        }
        await fix.fix(id)
        #expect(mac.stopped.count == 1 && list.isReady(id))
    }

    @Test("A click meant for “Try Again” doesn't stop anything when the button has just changed")
    func newButton() async throws {
        mac.isEarly = true
        try await connect(PhoneUse(holder: .service(StandInMac.process(1)), importers: ["Photos"]))
        #expect(message?.action == .tryAgain && message?.isActionOff == false)
        mac.use = service(1)
        try await waitUntil { fix.canFix(id) }
        #expect(message?.action == .fixConnection && message?.isActionOff == true)
        await fix.fix(id)
        #expect(mac.stopped.isEmpty)
        mac.isEarly = false
        try await waitUntil { message?.isActionOff == false }
        await fix.fix(id)
        #expect(mac.stopped.count == 1)
    }

    @Test("The browser looks who holds a phone, and the button of the pane fixes the connection")
    func wiring() async throws {
        let defaults = try TemporaryFolder()
        // This one looks at the real Mac, where nothing is plugged in at 0.
        let ownCore = StandInCore()
        let browser = BrowserModel(core: ownCore, defaults: defaults.defaults) { _ in }
        browser.start()
        ownCore.send([phone(.inUse)])
        try await waitUntil { browser.fix.uses[id] != nil }

        let preferences = BrowsePreferences(defaults: defaults.defaults)
        let pane = PaneModel(devices: list, preferences: preferences, access: browser.access)
        list.onChange(pane.devicesChanged)
        try await connect(service(1))
        let view = PaneView(pane: pane, devices: list, preferences: preferences, copies: browser.copies, changes: browser.changes, fix: fix)
        let action = try #require(view.message(pane.screen)?.action)
        #expect(action == .fixConnection)
        view.act(action)
        try await waitUntil { list.isReady(id) }
        #expect(mac.stopped.count == 1)
    }

    @Test("What was seen at the old place says nothing about a phone that has moved")
    func moved() async throws {
        mac.use = service(1)
        mac.onUse = { [mac, core, list, fix, id] in
            mac.onUse = {}
            core.send([phone(.inUse, location: 8)])
            try? await waitUntil { list.devices.first?.location == 8 }
            // Only the first look at the new place. The next one may know what is there.
            mac.onNextUse = {
                mac.onNextUse = {}
                #expect(fix.uses[id] == nil)
            }
        }
        core.send([phone(.inUse, location: 7)])
        try await waitUntil { mac.places.contains(8) && fix.uses[id] != nil }
    }

    @Test("A service that doesn't end is not called a success")
    func doesNotStop() async throws {
        for refuses in [true, false] {
            mac.refuses = refuses
            mac.ignoresSignal = true
            try await connect(service(1))
            await fix.fix(id)
            #expect(fix.problems[id] == .notStopped && message?.result == FixConnectionWording.text(.notStopped))
            #expect(mac.stopped.allSatisfy { $0 == StandInMac.process(1) })
        }
    }

    @Test("After “Try Again” in vain, no message speaks of apps that it doesn't list")
    func triedAgain() async throws {
        let usual = PaneMessage(.device(.inUse), device: "Pixel", stillFails: true)?.result
        for holder in [PhoneHolder.app(name: "Other"), .adb, .terminalApp, .unknown(adbHasDevice: false)] {
            try await connect(PhoneUse(holder: holder))
            let message = FixConnectionWording.message(fix, id, device: "Pixel", stillFails: true)
            #expect(message?.result != nil && (message?.result == usual) == (message?.steps.isEmpty == false))
        }
    }

    @Test("Nothing is stopped for any other holder, or while Photos is open", arguments: [
        PhoneUse(holder: .app(name: "Android File Transfer")), PhoneUse(holder: .adb), PhoneUse(holder: .terminalApp),
        PhoneUse(holder: .unknown(adbHasDevice: false)), PhoneUse(holder: .unknown(adbHasDevice: true)),
        PhoneUse(holder: .service(StandInMac.process(1)), importers: ["Photos"]),
    ])
    func neverStopped(use: PhoneUse) async throws {
        try await connect(use)
        #expect(!fix.canFix(id) && message?.action == .tryAgain)
        await fix.fix(id)
        #expect(mac.stopped.isEmpty && core.checks == 0)
    }

    @Test("What changed after the last look counts, not what the user saw", arguments: [
        PhoneUse(holder: .service(StandInMac.process(1)), importers: ["Photos"]), PhoneUse(holder: .adb),
    ])
    func changedMeanwhile(now: PhoneUse) async throws {
        try await connect(service(1))
        mac.use = now
        await fix.fix(id)
        #expect(mac.stopped.isEmpty && fix.problems.isEmpty)
    }

    @Test("A phone that is unplugged while it is being fixed ends that")
    func unplugged() async throws {
        try await connect(service(1))
        mac.onStop = { [core, list] in
            core.send([])
            try? await waitUntil { list.devices.isEmpty }
        }
        await fix.fix(id)
        #expect(mac.stopped.count == 1 && fix.uses.isEmpty && fix.problems.isEmpty && !fix.isFixing(id))
    }

    @Test("Once the phone is free, it connects without a click, and nobody looks any more")
    func connectsByItself() async throws {
        try await connect(PhoneUse(holder: .service(StandInMac.process(1)), importers: ["Photos"]))
        // Photos was quit, but the service still has the phone.
        mac.use = service(1)
        try await waitUntil { fix.canFix(id) }
        core.send([phone(location: 7)])
        try await waitUntil { list.isReady(id) }
        #expect(fix.uses.isEmpty && mac.stopped.isEmpty)
    }

    @Test("Who uses the phone is said only if it is certain")
    func names() async throws {
        func title(_ holder: PhoneHolder) async throws -> String {
            try await connect(PhoneUse(holder: holder))
            return try #require(message?.title)
        }
        #expect(try await title(.app(name: "Other")).contains("Other"))
        #expect(try await title(.adb).contains("adb"))
        #expect(try await title(.terminalApp).contains("terminal app"))
        #expect(try await title(.unknown(adbHasDevice: true)) == DeviceWording.inUse("Pixel"))
        #expect(message?.steps.count == 4)
        #expect(try await title(.unknown(adbHasDevice: false)) == DeviceWording.inUse("Pixel"))
        #expect(message?.steps.count == 3)
    }

    @Test("Every message fits in the smallest window", arguments: [LayoutDirection.leftToRight, .rightToLeft])
    func fits(direction: LayoutDirection) async throws {
        mac.restarts = 100
        try await connect(service(1))
        await fix.fix(id)
        let failed = try #require(message)
        try await connect(PhoneUse(holder: .service(StandInMac.process(9)), importers: ["Photos", "Image Capture"]))
        for message in [failed, try #require(message)] {
            let view = PaneMessageView(message: message, isWaiting: false) {}
                .environment(\.layoutDirection, direction)
            let size = NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: 460, height: 2000))
            #expect(size.height > 100 && size.height <= 480)
        }
    }

    // MARK: Reading the I/O Registry

    @Test("Only the part for files counts, and only if one program holds it")
    func owners() {
        let process = StandInMac.process(5)
        func holder(_ owners: USBOwners) -> PhoneHolder {
            owners.holder { [5: .service(process), 6: .adb][$0] }
        }
        let files = USBOwners.Part(usbClass: 6, name: "MTP", owner: "pid 5, ptpcamerad")
        let other = USBOwners.Part(usbClass: 255, name: "ADB Interface", owner: "pid 6, adb")
        #expect(holder(USBOwners(parts: [other, files])) == .service(process))
        #expect(holder(USBOwners(parts: [.init(usbClass: 255, name: "MTP", owner: "pid 6, adb")])) == .adb)
        // Something else about the phone is in use, so this isn't what is in the way.
        #expect(holder(USBOwners(parts: [other])) == .unknown(adbHasDevice: false))
        #expect(holder(USBOwners(device: "pid 6, adb", parts: [other])) == .unknown(adbHasDevice: true))
        let second = USBOwners.Part(usbClass: 6, name: nil, owner: "pid 6, adb")
        #expect(holder(USBOwners(parts: [files, second])) == .unknown(adbHasDevice: false))
        // The name isn't enough.
        let pretender = USBOwners.Part(usbClass: 6, name: "MTP", owner: "pid 8, ptpcamerad")
        #expect(holder(USBOwners(parts: [pretender])) == .unknown(adbHasDevice: false))
    }

    @Test("Process numbers are read only where there is one", arguments: [
        ("pid 52603, ptpcamerad", 52603), ("AppleUSBACMControl", nil), ("pid , x", nil), ("pid 0, x", nil),
        ("pid -1, x", nil), ("", nil),
    ] as [(String, pid_t?)])
    func processNumbers(owner: String, id: pid_t?) {
        #expect(USBOwners.process(owner) == id)
    }

    @Test("Photos and Image Capture are recognised by their real identifiers")
    func importers() {
        let apps = ["Photos", "Image Capture"].map { Bundle(path: "/System/Applications/\($0).app")?.bundleIdentifier }
        #expect(apps == MacSystem.importerIdentifiers)
    }

    @Test("Looking at this Mac works, and finds nothing where nothing is plugged in")
    func noDevice() async {
        #expect(USBOwners(ofDeviceAt: 0) == USBOwners())
        #expect(await MacSystem().use(ofPhoneAt: 0).holder == .unknown(adbHasDevice: false))
    }
}

@MainActor
private final class Spoken {
    var texts: [String] = []
}

/// Stands in for macOS and its service.
@MainActor
private final class StandInMac: FixConnectionSystem {
    var use = PhoneUse(holder: .unknown(adbHasDevice: false))
    /// How often the service still starts again after it was stopped.
    var restarts = 0
    var refuses = false
    var ignoresSignal = false
    /// The phone stays in use after the service let go.
    var staysInUse = false
    /// How many looks the service still holds the phone after it was stopped.
    var releaseTakes = 0
    var onRelease: () -> Void = {}
    /// A new button can't be used yet.
    var isEarly = false
    private(set) var stopped: [ServiceProcess] = []
    /// Where somebody looked.
    private(set) var places: Set<UInt64> = []
    var onUse: () async -> Void = {}
    var onNextUse: () -> Void = {}
    var onLook: () -> Void = {}
    var onStop: () async -> Void = {}

    var isFree: Bool { use.holder == .unknown(adbHasDevice: false) && !staysInUse }

    nonisolated static func process(_ number: UInt32) -> ServiceProcess { ServiceProcess(id: 1000, version: number) }

    func timePassed() { onLook() }

    func notEarly() async throws { try await waitUntil { !isEarly } }

    nonisolated func use(ofPhoneAt location: UInt64) async -> PhoneUse {
        await look(at: location)
    }

    private func look(at location: UInt64) async -> PhoneUse {
        places.insert(location)
        let seen = use
        onNextUse()
        await onUse()
        if releaseTakes > 0, !stopped.isEmpty {
            releaseTakes -= 1
            if releaseTakes == 0 {
                onRelease()
                use.holder = .unknown(adbHasDevice: false)
            }
        }
        return seen
    }

    nonisolated func stop(_ process: ServiceProcess) async -> Bool { await stopNow(process) }

    private func stopNow(_ process: ServiceProcess) async -> Bool {
        stopped.append(process)
        await onStop()
        guard !refuses, !ignoresSignal, releaseTakes == 0 else { return !refuses }
        if restarts > 0 {
            restarts -= 1
            use.holder = .service(Self.process(UInt32(stopped.count + 1)))
        } else {
            use.holder = .unknown(adbHasDevice: false)
        }
        return true
    }
}
