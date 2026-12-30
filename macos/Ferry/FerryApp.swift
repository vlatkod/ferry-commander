// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

@main
struct FerryApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window(Text(verbatim: "Freight Commander"), id: BrowserCommands.mainWindow) {
            BrowserView(browser: delegate.browser)
                .disabled(delegate.quitting.stage != .notAsked)
                .frame(minWidth: delegate.browser.leastWidth, minHeight: 480)
        }
        .defaultSize(width: 960, height: 640)
        .windowResizability(.contentMinSize)
        .commands { BrowserCommands(browser: delegate.browser) }

        MenuBarExtra {
            MenuBarView(browser: delegate.browser)
                .disabled(delegate.quitting.stage != .notAsked)
        } label: {
            MenuBarLabel(transfers: delegate.browser.transfers)
        }
        .menuBarExtraStyle(.window)

        Settings {
            SettingsView(
                access: delegate.access, preferences: delegate.browser.preferences, language: delegate.browser.language,
                openOnConnect: delegate.browser.openOnConnect, wifi: delegate.browser.wifi,
                samePhones: delegate.browser.samePhones, addPhone: delegate.browser.showAddPhone
            )
        }
    }
}
