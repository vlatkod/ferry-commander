// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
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

    @Test("A function key follows its command, but not while text is edited")
    func functionKeys() throws {
        _ = NSApplication.shared
        let lazy = LazyMenu()
        lazy.isAllowed = true
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = lazy
        let command = menu.addItem(withTitle: "Copy", action: #selector(LazyMenu.open), keyEquivalent: String(KeyEquivalent.f5.character))
        command.keyEquivalentModifierMask = []
        command.target = lazy
        command.isEnabled = false
        let main = NSMenu()
        main.addItem(withTitle: "File", action: nil, keyEquivalent: "").submenu = menu
        let window = NSWindow(contentRect: .zero, styleMask: [], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        // As from a keyboard.
        func key(isARepeat: Bool) throws -> NSEvent {
            try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: .function, timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: "\u{F708}",
                charactersIgnoringModifiers: "\u{F708}", isARepeat: isARepeat, keyCode: 96
            ))
        }
        let event = try key(isARepeat: false)

        let text = NSTextView()
        window.contentView = text
        window.makeFirstResponder(text)
        #expect(event.window === window && MenuRefresh.before(event, main) == nil && !command.isEnabled)

        window.makeFirstResponder(nil)
        #expect(MenuRefresh.before(event, main) === event && command.isEnabled)
        #expect(main.performKeyEquivalent(with: event) && lazy.opened == 1)
        // Holding the key down doesn't start another copy.
        #expect(MenuRefresh.before(try key(isARepeat: true), main) == nil)
    }
}
