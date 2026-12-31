// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import os
import SwiftUI
import Testing

/// The list on the disk decides who may connect.
struct SavedPhonesTests {
    private let files: TemporaryFolder
    private var file: URL { URL(filePath: files.path).appending(path: "own/phones.json") }

    init() throws { files = try TemporaryFolder() }

    private func opened() -> SavedPhones {
        let saved = SavedPhones(file: file)
        saved.load()
        return saved
    }

    @Test("Phones are there after the next start, and only this user can read the list")
    func remembered() throws {
        let saved = opened()
        #expect(saved.phones.isEmpty)
        #expect(saved.save(savedPhone(1)) && saved.save(savedPhone(2)))
        // A phone with a new name stays where it is, and was still added when it was.
        let renamed = savedPhone(1, name: "New")
        let now = SavedPhone(number: renamed.number, fingerprint: renamed.fingerprint, name: "New", added: .now)
        #expect(saved.save(now))
        #expect(opened().phones == [renamed, savedPhone(2)])
        let path = file.path(percentEncoded: false)
        let mode = try FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? Int
        #expect(mode == 0o600)
        // A backup would bring back a phone that was removed.
        #expect(try file.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup == true)
        #expect(saved.remove(savedPhone(2).number))
        #expect(opened().phones == [savedPhone(1, name: "New")])
        #expect(saved.removeAll() && opened().phones.isEmpty)
        // Nothing unfinished stays.
        let folder = file.deletingLastPathComponent().path(percentEncoded: false)
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder) == ["phones.json"])
    }

    @Test("Nobody gets in with a damaged list, and phones can be added again")
    func damaged() throws {
        #expect(opened().save(savedPhone(1)))
        try Data("[{".utf8).write(to: file)
        let saved = opened()
        #expect(saved.phones.isEmpty)
        #expect(saved.save(savedPhone(2)) && opened().phones == [savedPhone(2)])
    }

    @Test("A list that can't be read is never replaced")
    func unreadable() throws {
        #expect(opened().save(savedPhone(1)))
        let path = file.path(percentEncoded: false)
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: path)
        let saved = opened()
        #expect(saved.isUnreadable && saved.phones.isEmpty && !saved.save(savedPhone(2)) && !saved.removeAll())
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path)
        #expect(opened().phones == [savedPhone(1)])
    }

    @Test("Adding a phone isn't even tried if it couldn't be saved")
    func unreadableConnection() async throws {
        #expect(opened().save(savedPhone(1)))
        let path = file.path(percentEncoded: false)
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path) }
        let wifi = WifiConnection(devices: DeviceManager(), folder: file.deletingLastPathComponent(), keys: NoKeys())
        wifi.start()
        let error = await withCheckedContinuation { continuation in
            wifi.open(withCode: true) { result in continuation.resume(returning: result.failure) }
        }
        #expect(error as? WifiProblem == .System)
        var events = wifi.events.makeAsyncIterator()
        var problems: [AddingProblem?] = []
        while problems.isEmpty { if case .problem(let problem)? = await events.next() { problems.append(problem) } }
        #expect(problems == [.other])
        await wifi.shutDown()
    }

    @Test("It says so if the list can't be saved")
    func notSaved() throws {
        let saved = opened()
        #expect(saved.save(savedPhone(1)))
        let folder = file.deletingLastPathComponent().path(percentEncoded: false)
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: folder)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder) }
        #expect(!saved.save(savedPhone(2)) && !saved.remove(savedPhone(1).number))
        #expect(saved.phones == [savedPhone(1)])
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct AddingTests {
    private let core = StandInWifi()
    private let spoken = Spoken()
    private let list: WifiPhoneList
    private var adding: PhoneAdding { list.adding }

    @MainActor
    private final class Spoken { var texts: [String] = [] }

    init() {
        list = WifiPhoneList(core: core) { [spoken] in spoken.texts.append($0) }
        list.start()
    }

    private func open(withCode: Bool = true) async throws {
        adding.begin(withCode: withCode)
        try await waitUntil { if case .waiting = adding.stage { true } else { false } }
    }

    private let phone = PairedPhone(number: Data(repeating: 1, count: 16), fingerprint: Data(repeating: 1, count: 32), name: "Pixel")

    @Test("The person is asked before a phone gets in", arguments: [true, false])
    func adds(withCode: Bool) async throws {
        try await open(withCode: withCode)
        guard case .waiting(let code, let addresses, _) = adding.stage else { return }
        #expect((code != nil) == withCode && addresses == ["192.168.1.20:50123"])
        core.send(.question(digits: "123456"), of: 1)
        try await waitUntil { adding.stage == .question(digits: "123456", hasCode: withCode) }
        #expect(!core.calls.contains { $0.hasPrefix("answer") })
        #expect(spoken.texts == [WifiText.question(hasCode: withCode)])
        adding.answer(true)
        // Only the first answer counts.
        adding.answer(false)
        #expect(adding.stage == .connecting && core.calls.last == "answer 1 true")
        core.send(.added(phone: phone), of: 1)
        try await waitUntil { adding.stage == .done(phone) }
        #expect(spoken.texts.last == WifiText.added("Pixel"))
        adding.close()
        #expect(adding.stage == .closed && core.calls.last == "close")
    }

    @Test("News of an earlier attempt, or after the window was closed, change nothing")
    func late() async throws {
        try await open()
        try await open()
        core.send(.question(digits: "111111"), of: 1)
        core.send(.question(digits: "222222"), of: 2)
        try await waitUntil { adding.stage == .question(digits: "222222", hasCode: true) }
        adding.close()
        core.send(.added(phone: phone), of: 2)
        core.tell.yield(.denied(true))
        try await waitUntil { list.isDenied }
        #expect(adding.stage == .closed)
        adding.answer(true)
        #expect(!core.calls.contains { $0.hasPrefix("answer") })
    }

    @Test("A phone that is faster than the window isn't lost")
    func early() async throws {
        core.state.withLock { $0.early = .question(digits: "123456") }
        adding.begin(withCode: false)
        try await waitUntil { adding.stage == .question(digits: "123456", hasCode: false) }
    }

    @Test("The window that was closed while it opened stays closed, and the core is told")
    func closedAtOnce() async throws {
        core.state.withLock { $0.early = .question(digits: "123456") }
        adding.begin()
        adding.close()
        try await Task.sleep(for: .milliseconds(150))
        // In this order, or the Mac would go on listening without a window.
        #expect(adding.stage == .closed && core.calls == ["start", "open code", "close"])
    }

    @Test("Starting over doesn't open anything after the window was closed")
    func closedWhileStartingOver() async throws {
        core.state.withLock { $0.openError = KeyProblem.Damaged }
        adding.begin()
        try await waitUntil { adding.stage == .failed(.keyDamaged) }
        core.whileStartingOver.withLock { [adding] in $0 = { await adding.close() } }
        await list.startOver()
        #expect(adding.stage == .closed && core.calls.suffix(2) == ["start over", "close"])
    }

    @Test("In another network, there is a new code, but nobody who compares digits is disturbed")
    func moves() async throws {
        try await open(withCode: false)
        core.send(.moved, of: 1)
        try await waitUntil { core.state.withLock { $0.attempt } == 2 }
        try await waitUntil { if case .waiting(nil, _, _) = adding.stage { true } else { false } }
        core.send(.question(digits: "123456"), of: 2)
        core.send(.moved, of: 2)
        core.tell.yield(.denied(true))
        try await waitUntil { list.isDenied }
        #expect(adding.stage == .question(digits: "123456", hasCode: false))
    }

    @Test("Sleep ends adding a phone")
    func sleeps() async throws {
        try await open()
        core.send(.question(digits: "123456"), of: 1)
        try await waitUntil { if case .question = adding.stage { true } else { false } }
        list.sleeps()
        #expect(adding.stage == .expired && core.calls.suffix(2) == ["close", "rest"])
        adding.close()
        list.sleeps()
        #expect(adding.stage == .closed)
    }

    @Test("After two minutes the code is gone, but not while a question is open")
    func expires() async throws {
        let ticks = OSAllocatedUnfairLock(initialState: 0)
        func tick() { ticks.withLock { $0 += 1 } }
        let adding = PhoneAdding(core: core, announce: { [spoken] in spoken.texts.append($0) }, sleep: { _ in
            while !ticks.withLock({ ticks in ticks > 0 ? { ticks -= 1; return true }() : false }) {
                try await Task.sleep(for: .milliseconds(1))
            }
        })
        adding.begin()
        try await waitUntil { if case .waiting = adding.stage { true } else { false } }
        #expect(!adding.showsTips)
        tick()
        try await waitUntil { adding.showsTips }
        #expect(core.calls.last == "open code")
        tick()
        try await waitUntil { adding.stage == .expired }
        #expect(core.calls.last == "close" && spoken.texts.last == WifiText.expired)
        // The same way again.
        adding.begin(withCode: false)
        try await waitUntil { if case .waiting = adding.stage { true } else { false } }
        adding.receive(.question(digits: "123456"), of: 2)
        tick()
        tick()
        try await Task.sleep(for: .milliseconds(50))
        #expect(adding.stage == .question(digits: "123456", hasCode: false))
    }

    @Test("Whoever doesn't see the window hears why the phone can't be found")
    func deniedSaid() async throws {
        // Events only go to one list.
        let core = StandInWifi()
        let patience = PhoneAdding.patience
        let list = WifiPhoneList(core: core, announce: { [spoken] in spoken.texts.append($0) }, sleep: { time in
            if time > patience { try await Task.sleep(for: .seconds(60)) }
        })
        list.start()
        list.adding.begin()
        try await waitUntil { list.adding.showsTips }
        #expect(spoken.texts == [WifiText.firstTip])
        // Known before the window opens again, and then in place of the tips.
        list.adding.close()
        core.tell.yield(.denied(true))
        try await waitUntil { list.isDenied }
        #expect(spoken.texts.count == 1)
        list.adding.begin()
        try await waitUntil { list.adding.showsTips }
        #expect(spoken.texts.dropFirst() == [WifiText.isDenied])
        list.adding.fail(.pairing(.lost))
        let message = WifiText.message(.pairing(.lost))
        #expect(spoken.texts.last == [message.title, message.text].compactMap(\.self).joined(separator: " "))
    }

    @Test("Every problem is explained")
    func problems() async throws {
        let locked = KeyProblem.Unavailable(detail: standInDetail(text: "secret"))
        for (error, problem) in [
            (WifiProblem.NoNetwork as any Error, AddingProblem.noNetwork), (WifiProblem.System, .other),
            (KeyProblem.Damaged, .keyDamaged), (locked, .keyLocked),
        ] {
            core.state.withLock { $0.openError = error }
            adding.begin()
            try await waitUntil { adding.stage == .failed(problem) }
            #expect(WifiText.message(problem).text?.contains("secret") == false)
        }
        core.state.withLock { $0.openError = nil }
        for reason in [PairingFailure.declined, .declinedOnPhone, .codeSeen, .notPrivate, .tooLate, .notSaved, .lost] {
            try await open()
            core.send(.failed(reason: reason), of: core.state.withLock { $0.attempt })
            try await waitUntil { adding.stage == .failed(.pairing(reason)) }
            #expect(core.calls.last == "close")
        }
        // A key that is of no use any more is replaced only if the person wants it.
        #expect(!core.calls.contains("start over"))
        await list.startOver()
        try await waitUntil { if case .waiting = adding.stage { true } else { false } }
    }

    @Test("A phone that was removed is gone, and the person hears if it could come back")
    func removes() async throws {
        core.tell.yield(.phones([savedPhone(1), savedPhone(2, name: "Tab")]))
        core.state.withLock { $0.phones = [savedPhone(1), savedPhone(2, name: "Tab")] }
        try await waitUntil { list.phones.count == 2 }
        await list.remove(savedPhone(1))
        try await waitUntil { list.phones == [savedPhone(2, name: "Tab")] }
        #expect(spoken.texts == [WifiText.removed("Pixel 9 Pro")] && list.notRemoved == nil)
        core.state.withLock { $0.canSave = false }
        await list.remove(savedPhone(2, name: "Tab"))
        #expect(list.notRemoved == "Tab")
    }

    /// Draws the window. To look at the pictures, set the variable FERRY_PICTURES to a folder.
    @discardableResult
    private func draw(_ name: String, of list: WifiPhoneList? = nil, _ change: (AddPhoneView) -> some View = { $0 }) throws -> NSWindow {
        let view = change(AddPhoneView(list: list ?? self.list, showFiles: { _ in }, close: {}))
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        host.appearance = NSAppearance(named: name.hasSuffix("dark") ? .darkAqua : .aqua)
        host.frame = NSRect(origin: .zero, size: AddPhoneView.size)
        let window = NSWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        if let folder = ProcessInfo.processInfo.environment["FERRY_PICTURES"] {
            try picture.representation(using: .png, properties: [:])?.write(to: URL(filePath: "\(folder)/wifi-\(name).png"))
        }
        return window
    }

    @Test("Every page can be drawn, and none lets a phone in with the Return key")
    func pages() async throws {
        try await open()
        try draw("code")
        try draw("code-dark")
        try draw("code-rtl") { $0.environment(\.layoutDirection, .rightToLeft) }
        let patience = PhoneAdding.patience
        let patient = WifiPhoneList(core: core, announce: { _ in }, sleep: { time in
            if time > patience { try await Task.sleep(for: .seconds(60)) }
        })
        for withCode in [true, false] {
            patient.adding.begin(withCode: withCode)
            try await waitUntil { patient.adding.showsTips }
            try draw(withCode ? "tips" : "tips-address", of: patient)
        }
        core.tell.yield(.denied(true))
        try await waitUntil { list.isDenied }
        try await open(withCode: false)
        try draw("address")
        try await open()
        try draw("denied")
        for hasCode in [true, false] {
            try await open(withCode: hasCode)
            core.send(.question(digits: "123456"), of: core.state.withLock { $0.attempt })
            try await waitUntil { if case .question = adding.stage { true } else { false } }
            let window = try draw(hasCode ? "allow" : "match")
            #expect(window.defaultButtonCell == nil)
            let enter = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36
            ))
            #expect(!window.performKeyEquivalent(with: enter))
        }
        #expect(!core.calls.contains { $0.hasPrefix("answer") })
        adding.receive(.added(phone: phone), of: core.state.withLock { $0.attempt })
        try draw("done")
        for problem in [AddingProblem.pairing(.codeSeen), .pairing(.lost), .keyDamaged] {
            adding.begin()
            adding.fail(problem)
            try draw("failed-\(problem == .keyDamaged ? "key" : problem == .pairing(.lost) ? "lost" : "seen")")
        }
    }

    @Test("A scanner can read the code on a dark screen: black on white, with a white border")
    func code() async throws {
        let squares = try #require(standInCode()).squares()
        #expect(squares.count > 20 && squares.allSatisfy { $0.count == squares.count })
        let renderer = ImageRenderer(content: CodeView(squares: squares).environment(\.colorScheme, .dark).environment(\.layoutDirection, .rightToLeft))
        let image = try #require(renderer.cgImage)
        let detector = try #require(CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]))
        // On black, so that the border has to be part of the picture.
        let picture = CIImage(cgImage: image).composited(over: CIImage(color: .black).cropped(to: CGRect(x: -50, y: -50, width: 360, height: 360)))
        let found = detector.features(in: picture).compactMap { ($0 as? CIQRCodeFeature)?.messageString }
        #expect(found.count == 1 && found.first?.isEmpty == false)
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct AwayTests {
    private let core = StandInCore()
    private let files: TemporaryFolder
    private let browser: BrowserModel
    private var pane: PaneModel { browser.pane }
    private let away = phone(.away, key: "wifi", name: "Pixel", location: nil)

    init() throws {
        files = try TemporaryFolder()
        browser = BrowserModel(core: core, defaults: files.defaults) { _ in }
        core.set(folder("/"), ["usb.txt"])
        core.set(folder("/", on: "wifi"), ["wifi.txt"])
        browser.start()
    }

    private func connect(_ devices: Device...) async throws {
        core.send(devices)
        try await waitUntil { browser.devices.devices + browser.devices.away == devices }
    }

    @Test("A phone that isn't here doesn't count as connected")
    func notConnected() async throws {
        try await connect(away)
        #expect(browser.devices.devices.isEmpty && browser.devices.away == [away])
        #expect(browser.importSource == nil && browser.ejectable == nil && pane.screen == .waiting)
        #expect(browser.devices.status(of: away.id) == nil && !browser.devices.canEject(away.id))
        // Another phone is shown as always.
        try await connect(phone(), away)
        try await waitUntil { pane.screen == .files && pane.device == phone().id }
    }

    @Test("Whoever chooses it reads how to connect it, and sees its files once it is here")
    func chosen() async throws {
        try await connect(phone(), away)
        try await waitUntil { pane.screen == .files }
        browser.go(to: .device(away.id))
        #expect(pane.screen == .device(.away) && browser.place == .device(away.id))
        let message = try #require(PaneMessage(pane.screen, device: pane.deviceName ?? ""))
        #expect(message.title.contains("Pixel") && message.steps.count == 2)
        // Something about the other phone changes.
        try await connect(phone(checks: 3), away)
        #expect(pane.screen == .device(.away))
        try await connect(phone(checks: 3), phone(key: "wifi", name: "Pixel", location: nil))
        try await waitUntil { pane.screen == .files && pane.contents?.shown.first?.shownName == "wifi.txt" }
        // It goes away, and comes back to the same folder.
        try await connect(phone(checks: 3), away)
        #expect(pane.screen == .device(.away))
        try await connect(phone(checks: 3), phone(key: "wifi", name: "Pixel", connections: 2, location: nil))
        try await waitUntil { pane.screen == .files }
        #expect(pane.contents?.folder?.device == away.id)
    }

    @Test("Phones with the same name can be told apart, also if one isn't here")
    func names() async throws {
        let absent = phone(.away, key: "wifi", location: nil)
        try await connect(phone(), absent)
        #expect(browser.devices.name(of: phone()) != browser.devices.name(of: absent))
    }

    @Test("Without a cable, nothing is ejected")
    func disconnect() async throws {
        let wifi = phone(key: "wifi", name: "Pixel", location: nil)
        #expect(wifi.isOverWifi && !phone().isOverWifi)
        #expect(MenuBarView.lines(wifi, isEjecting: false).first == WifiText.viaWifi)
        #expect(MenuBarView.lines(wifi, isEjecting: true) != MenuBarView.lines(phone(), isEjecting: true))
        let titles = [true, false].map { TransferConfirmation.eject("Pixel", 2, isOverWifi: $0).messageText }
        #expect(titles[0] != titles[1])
    }

    @Test("Quitting says goodbye to the phones last")
    func quits() async throws {
        let wifi = StandInWifi()
        let isLast = OSAllocatedUnfairLock(initialState: false)
        wifi.whenShutDown.withLock { [core] in $0 = { isLast.withLock { $0 = core.hasShutDown.withLock { $0 } } } }
        let browser = BrowserModel(core: core, wifi: wifi, defaults: files.defaults) { _ in }
        try await browser.shutDown()
        #expect(isLast.withLock { $0 } && wifi.calls == ["shut down"])
    }
}

/// No test asks the Keychain.
private struct NoKeys: KeyStorage {
    private static let locked = KeyProblem.Unavailable(detail: standInDetail(text: "test"))
    func load() throws(KeyProblem) -> Data? { throw Self.locked }
    func storeFirst(_: Data) throws(KeyProblem) { throw Self.locked }
    func replace(with _: Data) throws(KeyProblem) { throw Self.locked }
}

private extension Result {
    var failure: Failure? { if case .failure(let error) = self { error } else { nil } }
}
