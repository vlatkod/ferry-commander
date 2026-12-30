// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct DeviceListTests {
    private let core = StandInCore()
    private let list: DeviceList

    init() {
        list = DeviceList(core: core)
        list.start()
    }

    private func connect(_ devices: Device...) async throws {
        core.send(devices)
        try await waitUntil { list.devices == devices }
    }

    @Test("“Try Again” says that it didn't help only once the phone was checked")
    func tryAgain() async throws {
        try await connect(phone(.inUse))
        let id = phone().id
        #expect(!list.isChecking(id) && !list.stillFails(id))
        list.tryAgain()
        #expect(list.isChecking(id) && !list.stillFails(id))
        try await connect(phone(.inUse, checks: 1))
        #expect(!list.isChecking(id) && list.stillFails(id))
        // The next problem is a new one.
        try await connect(phone(.notReady, checks: 1))
        #expect(!list.stillFails(id))
    }

    @Test("Ejecting is offered only where it makes sense, and tells when it fails")
    func eject() async throws {
        let id = phone().id
        for (status, canEject) in [
            (DeviceStatus.ready(storages: [storage()]), true), (.notReady, true),
            (.inUse, false), (.connecting, false), (.closed, false),
        ] {
            try await connect(phone(status))
            #expect(list.canEject(id) == canEject)
        }
        await list.eject(id)
        #expect(core.closed.isEmpty)

        try await connect(phone())
        await list.eject(id)
        #expect(core.closed == [id] && list.ejectProblem == nil)
        // Still ready: only the core decides when the phone is closed.
        #expect(list.isReady(id))
        core.closeError = .Disconnected
        await list.eject(id)
        #expect(list.ejectProblem == nil)
        core.closeError = .Internal
        await list.eject(id)
        #expect(list.ejectProblem?.name == "Pixel 9 Pro")
    }

    @Test("Phones with the same name can be told apart")
    func names() async throws {
        let (one, two, other) = (phone(key: "1"), phone(key: "2"), phone(key: "3", name: "Tablet\n"))
        try await connect(one, two, other)
        #expect(list.name(of: one) != list.name(of: two))
        #expect(list.name(of: one).contains(one.id.short()))
        #expect(list.name(of: other) == "Tablet␊")
        #expect(list.name(of: phone(key: "4", name: " ")) == "Android device")
    }

    @Test("If the phones can't be followed any more, none is shown as connected")
    func failure() async throws {
        try await connect(phone())
        core.send([phone()], error: .Discovery(detail: standInDetail(text: "test")))
        try await waitUntil { list.hasProblem }
        #expect(list.devices.count == 1)
        core.failToFollow()
        try await waitUntil { list.devices.isEmpty }
        #expect(list.hasProblem)
    }

    @Test("VoiceOver hears of new states, but not of free space")
    func news() {
        func news(_ old: Device?, _ new: Device?) -> [String] {
            DeviceWording.news(from: old.map { [$0] } ?? [], to: new.map { [$0] } ?? []) { DeviceWording.name($0) }
        }
        #expect(news(nil, phone(.connecting)).isEmpty)
        #expect(news(phone(.connecting), phone()).count == 1)
        let fuller = DeviceStorage(id: storage().id, name: "Internal storage", isRemovable: false, capacity: 2, free: 1, shares: .allFiles)
        #expect(news(phone(), phone(.ready(storages: [fuller]))).isEmpty)
        #expect(news(phone(), phone(.notReady)) == [DeviceWording.unlock("Pixel 9 Pro")])
        #expect(news(phone(), nil) == [DeviceWording.disconnected("Pixel 9 Pro")])
        // Ejected on purpose, and unplugged then.
        #expect(news(phone(.closed), nil).isEmpty)
    }

    @Test("Every state that has no files has a message", arguments: [
        DeviceStatus.connecting, .notReady, .inUse, .closed, .unavailable(detail: standInDetail(text: "test")), .away, .reconnecting,
        .notPaired, .networkBlocked, .notAllowed,
    ])
    func messages(status: DeviceStatus) throws {
        let message = try #require(PaneMessage(.device(status), device: "Pixel"))
        #expect(message.title.contains("Pixel"))
        let action: PaneMessage.Action? = switch status {
        case .connecting, .closed, .away, .reconnecting: nil
        case .notPaired: .addPhone
        default: .tryAgain
        }
        #expect(message.action == action)
        #expect(PaneMessage(.device(.inUse), device: "Pixel", stillFails: true)?.result != nil)
    }

    @Test("Only shortcuts that exist are listed, and only while the phone is ready")
    func shortcuts() async throws {
        core.set(folder("/"), .init(pages: [[directory("DCIM"), directory("Download"), file("Music"), directory("Pictures")]]))
        core.set(folder("/DCIM"), .init(pages: [[directory("Camera"), directory("Screenshots")]]))
        core.set(folder("/Pictures"), .init(pages: [], error: .AccessDenied))
        let finder = ShortcutFinder(devices: list)
        list.onChange(finder.devicesChanged)
        try await connect(phone())
        try await waitUntil { finder.shortcuts[phone().id] != nil }
        let found = finder.shortcuts[phone().id] ?? []
        #expect(found.map(\.kind) == [.camera, .screenshots, .downloads])
        #expect(found.map(\.folder) == [folder("/DCIM/Camera"), folder("/DCIM/Screenshots"), folder("/Download")])
        // Each folder on the way was read only once.
        #expect(core.reads == [folder("/"), folder("/DCIM"), folder("/Pictures")])
        try await connect(phone(.notReady))
        #expect(finder.shortcuts.isEmpty)
    }
}
