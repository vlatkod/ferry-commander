// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Accessibility
import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let access: FolderAccess
    let browser: BrowserModel
    let quitting: Quitting
    private var alert: QuitAlert?

    override init() {
        // First of all, because macOS keeps the direction of the text from when it is asked first.
        let language = AppLanguage(domain: Bundle.main.bundleIdentifier)
        // Exactly one, because a phone can be opened only once.
        let core = DeviceManager()
        let panel = FolderPanel()
        let notifications = UserNotifications()
        access = FolderAccess(store: FolderStore(defaults: .standard), chooser: panel)
        // In the App Store version, macOS puts this into the container of the app.
        let folder = URL.applicationSupportDirectory.appending(path: Bundle.main.bundleIdentifier ?? "Ferry")
        browser = BrowserModel(
            core: core, wifi: WifiConnection(devices: core, folder: folder), access: access, chooser: panel, defaults: .standard,
            queueFolder: folder.path(percentEncoded: false), notifications: notifications,
            language: language, loginItem: MacLoginItem()
        ) { text in
            AccessibilityNotification.Announcement(text).post()
        }
        quitting = Quitting(shutDown: browser.shutDown)
        notifications.onOpen = { [browser] in browser.showTransfers() }
    }

    func applicationDidFinishLaunching(_: Notification) {
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { MenuRefresh.before($0) }
        let preferences = browser.preferences
        preferences.onAppearance = Self.show
        Self.show(preferences.appearance)
        // The menu bar item needs it, even if macOS doesn't open the window again.
        browser.start()
        browser.offersWelcome = true
        if Self.wasStartedAtLogin { stayInMenuBar() }
    }

    private static func show(_ appearance: BrowsePreferences.Appearance) {
        NSApp.appearance = switch appearance {
        case .system: nil
        case .light: NSAppearance(named: .aqua)
        case .dark: NSAppearance(named: .darkAqua)
        }
    }

    /// Whether macOS has started the app, see `OpenOnConnect`.
    private static var wasStartedAtLogin: Bool {
        let event = NSAppleEventManager.shared().currentAppleEvent
        return event?.eventID == AEEventID(kAEOpenApplication)
            && event?.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))?.enumCodeValue == OSType(keyAELaunchedAsLogInItem)
    }

    /// SwiftUI always opens the window. There is no icon in the Dock until the user wants it.
    private func stayInMenuBar() {
        NSApp.setActivationPolicy(.accessory)
        browser.hideFirstWindow()
    }

    func applicationDidBecomeActive(_: Notification) {
        browser.becameActive()
    }

    /// When the user opens the app again. SwiftUI would show the window, but after a start at
    /// login there would be no icon in the Dock and no menus.
    func applicationShouldHandleReopen(_: NSApplication, hasVisibleWindows _: Bool) -> Bool {
        guard browser.window?.isVisible != true else { return true }
        browser.showWindow()
        return false
    }

    /// The menu bar item stays.
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { false }

    func applicationShouldTerminate(_ app: NSApplication) -> NSApplication.TerminateReply {
        switch quitting.stage {
        case .over: return .terminateNow
        case .finishing, .takesLong: return .terminateLater
        case .notAsked: break
        }
        guard browser.mayQuit() else { return .terminateCancel }
        quitting.onTakesLong = { [weak self] in self?.offerToQuitAnyway() }
        quitting.begin { [weak self] in
            self?.alert?.close()
            app.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    private func offerToQuitAnyway() {
        alert = QuitAlert { [quitting] in quitting.quitAnyway() }
        alert?.show()
    }
}
