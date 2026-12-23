// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Accessibility
import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let browser: BrowserModel
    let quitting: Quitting
    private var alert: QuitAlert?

    override init() {
        // Exactly one, because a phone can be opened only once.
        let core = DeviceManager()
        browser = BrowserModel(core: core, defaults: .standard) { text in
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

    /// There is nothing left to do then. This changes with the menu bar item.
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool {
        true
    }

    func applicationShouldTerminate(_ app: NSApplication) -> NSApplication.TerminateReply {
        switch quitting.stage {
        case .over: return .terminateNow
        case .finishing, .takesLong: return .terminateLater
        case .notAsked: break
        }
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
