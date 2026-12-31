// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// Whether a phone over Wi-Fi is one that was used with a cable.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct SamePhoneTests {
    @MainActor
    private final class Spoken { var texts: [String] = [] }

    private let core = StandInCore()
    private let files: TemporaryFolder
    private let spoken = Spoken()
    private let browser: BrowserModel

    private var queue: StandInQueue { core.queue }
    private let paired = savedPhone(1)
    private var wifi: DeviceId { paired.device! }
    private var cable: DeviceId { standInDevice(key: "pixel") }
    private let day: Int64 = 1_780_000_000

    init() throws {
        files = try TemporaryFolder()
        browser = BrowserModel(core: core, wifi: StandInWifi([paired]), defaults: files.defaults) { [spoken] in spoken.texts.append($0) }
    }

    private func device(_ id: DeviceId, _ status: DeviceStatus = .ready(storages: [storage()]), location: UInt64? = nil) -> Device {
        Device(id: id, name: "Pixel 9 Pro", status: status, connections: 1, checks: 0, location: location)
    }

    private func known(_ key: String = "pixel", name: String? = "Pixel 9 Pro", lastImport: Int64? = 1_780_000_000) -> KnownPhone {
        KnownPhone(id: standInDevice(key: key), name: name, lastImport: lastImport, newestPhoto: nil)
    }

    private func send(_ devices: [Device]) async throws {
        core.send(devices)
        try await waitUntil { browser.devices.devices == devices.filter { $0.status != .away } }
    }

    /// The dialog for importing from the phone over Wi-Fi, which can be one of these.
    private func open(_ phones: [KnownPhone]) async throws -> SmartImport {
        browser.start()
        queue.send([])
        try await send([device(wifi)])
        try await waitUntil { browser.transfers.stage == .open }
        queue.found = .success(StandInPhotos(couldBe: phones))
        browser.showImport()
        let model = try #require(browser.smartImport)
        try await waitUntil { if case .finding = model.stage { false } else { true } }
        return model
    }

    private func isAsking(_ model: SmartImport) -> Bool {
        if case .asking = model.stage { true } else { false }
    }

    private func isFound(_ model: SmartImport) -> Bool {
        if case .found = model.stage { true } else { false }
    }

    @Test("Nobody is asked without a phone that it could be")
    func noQuestion() async throws {
        let model = try await open([])
        #expect(isFound(model) && !model.isUnsure && queue.said.isEmpty)
    }

    @Test("The same phone is searched again as the one with the cable, once it is in the list")
    func same() async throws {
        let model = try await open([known()])
        #expect(isAsking(model) && !model.canStart)
        #expect(spoken.texts.last?.contains(SamePhoneWording.title) == true)
        queue.found = .success(StandInPhotos(files: 1, photos: 1, videos: 0, imported: 9))
        await model.answer(.same(phone: cable, name: "Pixel 9 Pro"))
        #expect(queue.said.map(\.paired) == [wifi] && queue.said.last?.answer.phone == cable)
        // A file that is being copied is finished first.
        #expect(model.device == wifi && !isFound(model) && queue.searches == [wifi])
        try await send([device(wifi), phone(key: "tablet")])
        #expect(queue.searches == [wifi])
        try await send([device(cable, .connecting)])
        #expect(model.device == cable && queue.searches == [wifi])
        try await send([device(cable)])
        try await waitUntil { isFound(model) }
        #expect(queue.searches == [wifi, cable])
    }

    @Test("If the phone goes away meanwhile, the dialog says so")
    func away() async throws {
        let model = try await open([known()])
        await model.answer(.same(phone: cable, name: nil))
        try await send([])
        #expect(model.device == cable)
        guard case .unusable(nil) = model.stage else {
            Issue.record("\(model.stage)")
            return
        }
    }

    @Test("A different phone, or not being sure, goes on with what was counted", arguments: [true, false])
    func notTheSame(isSure: Bool) async throws {
        let model = try await open([known(), known("old")])
        await model.answer(isSure ? .different : .open)
        #expect(isFound(model) && model.device == wifi && queue.searches == [wifi])
        // Only a real answer is remembered. Otherwise the list can have photos from the cable.
        #expect(queue.said.count == (isSure ? 1 : 0) && model.isUnsure == !isSure)
        // Being unsure is enough for as long as the dialog is open.
        queue.found = .success(StandInPhotos(couldBe: isSure ? [] : [known()]))
        model.find()
        try await waitUntil { isFound(model) }
        browser.closeImport()
        browser.showImport()
        let again = try #require(browser.smartImport)
        try await waitUntil { if case .finding = again.stage { false } else { true } }
        #expect(isAsking(again) == !isSure)
    }

    @Test("An answer that can't be saved changes nothing")
    func notSaved() async throws {
        let model = try await open([known()])
        queue.answerError = .HistoryInUse
        await model.answer(.same(phone: cable, name: nil))
        #expect(isAsking(model) && model.problem != nil && browser.samePhones.answers.isEmpty)
        queue.answerError = nil
        await model.answer(.different)
        #expect(isFound(model) && model.problem == nil)
    }

    @Test("A pane keeps the folder of its phone, also when the answer is taken back")
    func panes() async throws {
        browser.start()
        queue.send([])
        try await send([device(wifi)])
        try await waitUntil { browser.transfers.stage == .open }
        let pane = browser.pane
        pane.show(wifi)
        let path = try DevicePath(text: "/DCIM/Camera")
        // Without the folder, the pane would go to the top once the phone answers.
        for (device, storage) in [(wifi, UInt64(1)), (cable, 1), (cable, 7)] {
            core.set(PhoneFolder(device: device, storage: standInStorage(number: storage), path: path), ["1.jpg"])
        }
        pane.open(.phone(PhoneFolder(device: wifi, storage: standInStorage(number: 1), path: path)))
        func shown() -> PhoneFolder? { pane.contents?.place.phone }
        func settled() async throws { try await waitUntil { pane.contents?.isSettled == true } }
        try await settled()
        #expect(shown()?.device == wifi)
        try await browser.samePhones.say(.same(phone: cable, name: nil), about: wifi)
        // Not before the phone has that ID.
        #expect(pane.device == wifi && shown()?.device == wifi)
        // The storage has another number and name there.
        let own = DeviceStorage(
            id: standInStorage(number: 7), name: "Phone", isRemovable: false, capacity: 5, free: 1, shares: .allFiles
        )
        try await send([device(cable, .ready(storages: [own]))])
        try await settled()
        #expect(pane.device == cable && shown() == PhoneFolder(device: cable, storage: own.id, path: path))

        try await browser.samePhones.say(.different, about: wifi)
        try await send([device(wifi)])
        try await settled()
        #expect(pane.device == wifi && shown() == PhoneFolder(device: wifi, storage: standInStorage(number: 1), path: path))

        // With the cable, the phone stays the one with the cable.
        try await browser.samePhones.say(.same(phone: cable, name: nil), about: wifi)
        try await send([device(cable, location: 0)])
        #expect(pane.device == cable)
        try await browser.samePhones.say(.open, about: wifi)
        try await send([device(cable, location: 0), device(wifi)])
        #expect(pane.device == cable && browser.samePhones.answers.isEmpty)
    }

    @Test("A pane also follows from one phone with a cable to another")
    func otherAnswer() async throws {
        browser.start()
        queue.send([])
        try await waitUntil { browser.transfers.stage == .open }
        let other = standInDevice(key: "other")
        try await browser.samePhones.say(.same(phone: cable, name: nil), about: wifi)
        try await send([device(cable)])
        browser.pane.show(cable)
        #expect(browser.pane.device == cable)
        try await browser.samePhones.say(.same(phone: other, name: nil), about: wifi)
        #expect(browser.pane.device == cable)
        try await send([device(other)])
        #expect(browser.pane.device == other)
    }

    @Test("The dialog follows the phone if it goes away while the answer is saved, and from Settings", arguments: [true, false])
    func follows(goesAway: Bool) async throws {
        let model = try await open([known()])
        if goesAway {
            queue.whileSaying = { [core] in core.send([]) }
            async let answered: Void = model.answer(.same(phone: cable, name: nil))
            try await waitUntil { browser.devices.devices.isEmpty }
            await answered
        } else {
            try await browser.samePhones.say(.same(phone: cable, name: nil), about: wifi)
        }
        queue.found = .success(StandInPhotos(files: 1, photos: 1, videos: 0))
        try await send([device(cable)])
        try await waitUntil { isFound(model) }
        #expect(model.device == cable && queue.searches == [wifi, cable])
    }

    @Test("An answer only goes away if there is nothing left to choose from")
    func choices() async throws {
        browser.start()
        queue.send([])
        try await waitUntil { browser.transfers.stage == .open }
        try await browser.samePhones.say(.different, about: wifi)
        queue.knownPhonesError = .HistoryInUse
        await #expect(throws: ImportFindError.self) { try await browser.samePhones.choices(for: wifi, name: "Pixel 9 Pro") }
        #expect(browser.samePhones.answers.count == 1)
        queue.knownPhonesError = nil
        #expect(try await browser.samePhones.choices(for: wifi, name: "Pixel 9 Pro").isEmpty)
        #expect(browser.samePhones.answers.isEmpty)
        // The one that was chosen is offered, also under an earlier name. Two models with the
        // same ID are two phones.
        try await browser.samePhones.say(.same(phone: cable, name: "Old name"), about: wifi)
        queue.knownPhones = [known()]
        let phones = try await browser.samePhones.choices(for: wifi, name: "Pixel 9 Pro")
        #expect(phones.map(\.name) == ["Pixel 9 Pro", "Old name"] && Set(phones.map(\.key)).count == 2)
    }

    @Test("The question says what tells phones apart, and Settings what was answered")
    func words() {
        let photo = DeviceDate(year: 2026, month: 5, day: 3, hour: 23, minute: 59, second: 0, utcOffsetMinutes: nil)
        let old = KnownPhone(id: cable, name: "Pixel 9 Pro", lastImport: nil, newestPhoto: photo)
        let nothing = KnownPhone(id: cable, name: nil, lastImport: nil, newestPhoto: nil)
        #expect(SamePhoneWording.when(known())?.contains("2026") == true)
        #expect(SamePhoneWording.when(old)?.contains("3") == true)
        #expect(SamePhoneWording.when(nothing) == nil)
        let texts = [[known()], [old], [nothing], [known(), old]].map { SamePhoneWording.body(name: "Pixel 9 Pro", phones: $0) }
        #expect(Set(texts).count == 4 && texts.allSatisfy { !$0.isEmpty })
        #expect(SamePhoneWording.setting(nil) == nil && SamePhoneWording.setting(.open) == nil)
        #expect(SamePhoneWording.setting(.different) != SamePhoneWording.setting(.same(phone: cable, name: nil)))
    }

    /// To look at the pictures, set the variable FERRY_PICTURES to a folder.
    @Test("The question is drawn for one and for several phones")
    func drawing() async throws {
        func draw(_ view: some View, _ name: String) throws -> NSSize {
            let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: picture)
            if let folder = ProcessInfo.processInfo.environment["FERRY_PICTURES"] {
                try picture.representation(using: .png, properties: [:])?.write(to: URL(filePath: "\(folder)/\(name).png"))
            }
            return host.frame.size
        }
        let one = try await open([known()])
        let single = try draw(ImportView(model: one, access: browser.access, close: {}), "same-one")
        await one.answer(.open)
        _ = try draw(ImportView(model: one, access: browser.access, close: {}), "same-unsure")
        browser.closeImport()
        let several = try await open([known(), known("old", name: "SAMSUNG_Android", lastImport: nil)])
        let list = try draw(ImportView(model: several, access: browser.access, close: {}), "same-several")
        #expect(single.width == 460 && list.width == 460 && list.height > single.height)
        let sheet = SamePhoneSheet(name: "Pixel 9 Pro", phones: [known()], say: { _ in }, close: {}, picked: known().key)
        #expect(try draw(sheet, "same-settings").width == 500)

        queue.answers = [SamePhoneAnswer(paired: wifi, answer: .same(phone: cable, name: nil))]
        await browser.samePhones.load()
        try await waitUntil { !browser.wifi.phones.isEmpty }
        let section = Form { WifiPhoneSection(list: browser.wifi, samePhones: browser.samePhones, add: {}) }
            .formStyle(.grouped).frame(width: 520, height: 260)
        _ = try draw(section, "same-section")
    }
}
