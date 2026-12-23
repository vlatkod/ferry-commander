// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Testing

@MainActor
struct MenuRefreshTests {
    /// Enables its command only when AppKit asks for it, like SwiftUI.
    private final class LazyMenu: NSObject, NSMenuDelegate {
        var isAllowed = false
        var opened = 0

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.items[0].isEnabled = isAllowed
        }

        @objc func open() { opened += 1 }
    }

    @Test("A command that was disabled at first follows its shortcut")
    func enabledLater() {
        // Menus do nothing before there is an application.
        _ = NSApplication.shared
        let lazy = LazyMenu()
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = lazy
        let command = menu.addItem(withTitle: "Open", action: #selector(LazyMenu.open), keyEquivalent: "o")
        command.target = lazy
        command.isEnabled = false
        let main = NSMenu()
        main.addItem(withTitle: "File", action: nil, keyEquivalent: "").submenu = menu

        MenuRefresh.now(main)
        #expect(!command.isEnabled)
        lazy.isAllowed = true
        MenuRefresh.now(main)
        #expect(command.isEnabled)
        menu.performActionForItem(at: 0)
        #expect(lazy.opened == 1)
    }
}
