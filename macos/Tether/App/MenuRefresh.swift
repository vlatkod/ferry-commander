// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Brings the commands in the menus up to date.
///
/// SwiftUI enables and disables them only when AppKit asks for it, which a shortcut doesn't
/// always cause. Without this, a command that was disabled when the app started can ignore
/// its shortcut until somebody opens the menu.
@MainActor
enum MenuRefresh {
    static func now(_ main: NSMenu? = NSApplication.shared.mainMenu) {
        for menu in main?.items.compactMap(\.submenu) ?? [] {
            menu.delegate?.menuNeedsUpdate?(menu)
        }
    }
}
