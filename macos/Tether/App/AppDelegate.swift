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
        // Exactly one, because a phone can be opened only once.
        let core = DeviceManager()
        let panel = FolderPanel()
        access = FolderAccess(store: FolderStore(defaults: .standard), chooser: panel)
        // In the App Store version, macOS puts this into the container of the app.
        let folder = URL.applicationSupportDirectory.appending(path: Bundle.main.bundleIdentifier ?? "Tether")
        browser = BrowserModel(
            core: core, access: access, chooser: panel, defaults: .standard,
            queueFolder: folder.path(percentEncoded: false)
        ) { text in
            AccessibilityNotification.Announcement(text).post()
        }
        quitting = Quitting { try await core.shutDown() }
    }

    func applicationDidFinishLaunching(_: Notification) {
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if event.modifierFlags.contains(.command) { MenuRefresh.now() }
            return event
        }
    }

    /// There is nothing left to do then, unless something is copied. This changes with the
    /// menu bar item.
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool {
        browser.transfers.totals.active == 0
    }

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
