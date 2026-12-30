// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import os
import ServiceManagement
import Testing

/// So that no test changes the login items of this Mac.
@MainActor
final class FakeLoginItem: LoginItem {
    var status = SMAppService.Status.notRegistered
    var needsApproval = false
    var fails = false
    private(set) var openedSettings = 0

    func register() throws {
        if fails { throw CocoaError(.featureUnsupported) }
        status = needsApproval ? .requiresApproval : .enabled
        if needsApproval { throw CocoaError(.featureUnsupported) }
    }

    func unregister() async throws {
        if fails { throw CocoaError(.featureUnsupported) }
        status = .notRegistered
    }

    func openSettings() { openedSettings += 1 }
}

/// The settings and the welcome. No test changes the login items of this Mac.
@MainActor
struct SettingsTests {
    let files: TemporaryFolder
    private let item = FakeLoginItem()

    init() throws { files = try TemporaryFolder() }

    @Test("What was chosen is there after the next start")
    func remembered() {
        let preferences = BrowsePreferences(defaults: files.defaults)
        #expect(preferences.appearance == .system && preferences.onTaken == .ask && !preferences.hasSeenWelcome)
        #expect(preferences.onTaken.answer == nil)
        var shown: [BrowsePreferences.Appearance] = []
        preferences.onAppearance = { shown.append($0) }
        preferences.appearance = .dark
        preferences.onTaken = .keepBoth
        #expect(shown == [.dark])
        let next = BrowsePreferences(defaults: files.defaults)
        #expect(next.appearance == .dark && next.onTaken.answer == .keepBoth)
    }

    @Test("Opening on connect is off until the user turns it on, and only for new phones")
    func openOnConnect() async {
        let phones = [phone(key: "a"), phone(key: "b")]
        let open = OpenOnConnect(defaults: files.defaults, item: item)
        #expect(!open.isOn && item.status == .notRegistered && !open.devicesChanged([phones[0]]))
        await open.set(true)
        #expect(open.isOn && item.status == .enabled && !open.needsApproval)
        // It was there before.
        #expect(!open.devicesChanged([phones[0]]))
        #expect(open.devicesChanged(phones))
        #expect(!open.devicesChanged([phones[1]]))
        #expect(open.devicesChanged(phones))

        // After a start at login, a phone can be there already.
        let next = OpenOnConnect(defaults: files.defaults, item: item)
        #expect(next.isOn && next.devicesChanged(phones))
        await next.set(false)
        #expect(!next.isOn && item.status == .notRegistered && !next.devicesChanged([]) && !next.devicesChanged(phones))
        #expect(!OpenOnConnect(defaults: files.defaults, item: item).isOn)
    }

    @Test("Opening on connect stays on after the app got its new name, but only once")
    func openOnConnectAfterRename() {
        files.defaults.set(true, forKey: "opensOnConnect")
        for lost in [SMAppService.Status.notFound, .notRegistered] {
            files.defaults.removeObject(forKey: "opensOnConnectAppName")
            files.defaults.set(true, forKey: "opensOnConnect")
            item.status = lost
            #expect(OpenOnConnect(defaults: files.defaults, item: item).isOn && item.status == .enabled)
        }
        // Now the user removes it in the System Settings.
        item.status = .notRegistered
        #expect(!OpenOnConnect(defaults: files.defaults, item: item).isOn && item.status == .notRegistered)
    }

    @Test("Opening on connect isn't turned on by the new name")
    func offAfterRename() {
        #expect(!OpenOnConnect(defaults: files.defaults, item: item).isOn && item.status == .notRegistered)
    }

    @Test("macOS can refuse to open Freight Commander at login")
    func refused() async {
        item.needsApproval = true
        var spoken: [String] = []
        let open = OpenOnConnect(defaults: files.defaults, item: item) { spoken.append($0) }
        await open.set(true)
        #expect(open.isOn && open.needsApproval && !open.hasFailed)
        #expect(spoken == [OpenOnConnect.allowText])
        item.status = .enabled
        open.refresh()
        #expect(!open.needsApproval)
        // Removed there: the setting must not claim anything else.
        item.status = .notRegistered
        open.refresh()
        #expect(!open.isOn && !open.needsApproval)
        item.needsApproval = false
        await open.set(true)
        item.fails = true
        await open.set(false)
        #expect(open.isOn && open.hasFailed)
        item.fails = false
        await open.set(false)
        #expect(!open.isOn && !open.hasFailed)
    }

    @Test("The language is the one of the System Settings, and changes at the next start")
    func language() {
        let domain = "\(files.path)/settings"
        func make() -> AppLanguage {
            AppLanguage(defaults: files.defaults, domain: domain, available: ["de", "Base", "en", "pt-BR"])
        }
        let language = make()
        // The languages of macOS are no choice.
        #expect(language.chosen == nil && !language.needsRestart)
        #expect(Set(language.available) == ["de", "en", "pt-BR"])
        #expect(AppLanguage.name("de") == "Deutsch" && AppLanguage.name("fr") == "Français")
        language.chosen = "de"
        #expect(language.needsRestart)
        #expect(files.defaults.stringArray(forKey: "AppleLanguages") == ["de"])
        #expect(make().chosen == "de" && !make().needsRestart)
        files.defaults.set(["de-AT", "en"], forKey: "AppleLanguages")
        #expect(make().chosen == "de")
        language.chosen = nil
        #expect(!language.needsRestart && make().chosen == nil)
    }

    @Test("Arabic mirrors the windows, and any other choice undoes it")
    func direction() {
        let domain = "\(files.path)/settings"
        func make() -> AppLanguage { AppLanguage(defaults: files.defaults, domain: domain, available: ["ar", "de", "en"]) }
        func saved() -> Bool? { files.defaults.persistentDomain(forName: domain)?["AppleTextDirection"] as? Bool }
        let language = make()
        #expect(saved() == nil)
        language.chosen = "ar"
        #expect(saved() == true)
        language.chosen = "de"
        #expect(saved() == nil)
        language.chosen = "ar"
        language.chosen = nil
        #expect(saved() == nil)
        // Chosen in the System Settings while the app was closed.
        files.defaults.set(["ar-EG", "en"], forKey: "AppleLanguages")
        #expect(make().chosen == "ar" && saved() == true)
        #expect(files.defaults.stringArray(forKey: "AppleLanguages") == ["ar-EG", "en"])
        files.defaults.set(["en"], forKey: "AppleLanguages")
        #expect(make().chosen == "en" && saved() == nil)
        files.defaults.set(true, forKey: "AppleTextDirection")
        files.defaults.removeObject(forKey: "AppleLanguages")
        #expect(make().chosen == nil && saved() == nil)
    }

    @Test("The settings reach the copies, and a new phone opens the window")
    func wiring() async throws {
        let core = StandInCore()
        let browser = BrowserModel(core: core, defaults: files.defaults, loginItem: item) { _ in }
        var opened = 0
        browser.openWindow = { opened += 1 }
        browser.start()
        browser.preferences.onTaken = .skip
        #expect(browser.copies.onTaken() == .skip)
        browser.preferences.onTaken = .ask
        #expect(browser.copies.onTaken() == nil)

        func connect(_ phones: [Device]) async throws {
            core.send(phones)
            try await waitUntil { browser.devices.devices == phones }
        }
        try await connect([phone(key: "a")])
        #expect(opened == 0)
        await browser.openOnConnect.set(true)
        try await connect([])
        try await connect([phone(key: "a")])
        #expect(opened == 1)
        // Not again, for example when it was locked.
        try await connect([phone(.notReady, key: "a")])
        #expect(opened == 1)
    }

    @Test("After a start at login, the first window is closed, unless the user wants it by then")
    func hiddenAtLogin() async throws {
        func make() -> BrowserModel { BrowserModel(core: StandInCore(), defaults: files.defaults, loginItem: item) { _ in } }
        let browser = make(), window = NSWindow()
        window.isReleasedWhenClosed = false
        let closed = OSAllocatedUnfairLock(initialState: 0)
        let observer = NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: nil) { _ in
            closed.withLock { $0 += 1 }
        }
        defer { NotificationCenter.default.removeObserver(observer) }
        browser.hideFirstWindow()
        browser.found(window)
        try await waitUntil { closed.withLock { $0 } == 1 }
        browser.found(window)
        let other = make()
        other.hideFirstWindow()
        other.showWindow()
        other.found(window)
        try await Task.sleep(for: .milliseconds(20))
        #expect(closed.withLock { $0 } == 1)
    }
}
