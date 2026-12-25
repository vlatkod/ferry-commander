// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Brings the commands in the menus up to date.
///
/// SwiftUI enables and disables them only when AppKit asks for it, which a shortcut doesn't
/// always cause. Without this, a command that was disabled when the app started can ignore
/// its shortcut until somebody opens the menu.
///
/// Function keys work alone. So they also have to be kept away from text that is edited.
@MainActor
enum MenuRefresh {
    /// Call this for each key before the app handles it. Returns `nil` if that is done.
    static func before(_ event: NSEvent, _ main: NSMenu? = NSApplication.shared.mainMenu) -> NSEvent? {
        if event.modifierFlags.contains(.command) {
            now(main)
        } else if isFunctionKey(event) {
            // Holding F5 would start the same copy again and again.
            if event.isARepeat { return nil }
            // The menus would get the key first.
            if let text = event.window?.firstResponder as? NSText {
                text.keyDown(with: event)
                return nil
            }
            now(main)
        }
        return event
    }

    /// F1 to F35. AppKit also counts the arrow keys as function keys, but not here.
    private static func isFunctionKey(_ event: NSEvent) -> Bool {
        guard let key = event.charactersIgnoringModifiers?.unicodeScalars.first?.value else { return false }
        return (NSF1FunctionKey...NSF35FunctionKey).contains(Int(key))
    }

    static func now(_ main: NSMenu? = NSApplication.shared.mainMenu) {
        for menu in main?.items.compactMap(\.submenu) ?? [] {
            menu.delegate?.menuNeedsUpdate?(menu)
        }
    }
}
