// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Which view of a pane has the keyboard, or gets it when the pane becomes the active one.
/// The list, the icons and `PaneArea` replace each other, and hand it over.
@MainActor
final class ListFocus {
    /// The view that is shown now, or a moment later.
    weak var newest: NSView?
    /// Whether this pane is the one that the keyboard belongs to.
    var isActive: () -> Bool = { true }
    /// Told when a view of this pane gets the keyboard.
    var gained: () -> Void = {}
    /// Goes to the other pane. Returns `false` if there is none.
    var switchPane: () -> Bool = { false }

    /// These act on what is selected in this pane.
    var makeFolder: () -> Void = {}
    var rename: () -> Void = {}
    var delete: () -> Void = {}
    /// Returns `false` if nothing is selected.
    var quickLook: () -> Bool = { false }
    /// Fills the panel of Quick Look for this pane.
    var panel: () -> QuickLook? = { nil }

    /// When a character of a name was typed last.
    private var typed = -TimeInterval.infinity

    /// Call this before a view moves to another window, or to none.
    func leaving(_ old: NSView, for new: NSWindow?) {
        guard let window = old.window, window !== new, window.firstResponder === old,
              let newest, newest !== old, newest.window === window
        else { return }
        window.makeFirstResponder(newest)
    }

    /// Call this after a view was added to a window. Nothing has the keyboard right after the
    /// window opens, or if the old view was removed first.
    func arrived(_ view: NSView) {
        guard isActive(), let window = view.window, window.firstResponder === window else { return }
        window.makeFirstResponder(view)
    }

    /// Gives the keyboard to this pane. Returns `false` if that isn't possible.
    func take() -> Bool {
        guard let newest, let window = newest.window else { return false }
        return window.makeFirstResponder(newest)
    }

    /// Tab goes to the other pane. Shift-Tab always leaves the files, so nobody is trapped.
    ///
    /// ⌘⌫ and ⇧⌘N are as in the Finder. The menu shows F8 and F7, and can only have one shortcut
    /// for each. Here, they also can't be taken away from text that is edited.
    func handles(_ event: NSEvent, in view: NSView) -> Bool {
        let modifiers = event.modifierFlags.intersection([.command, .shift, .option, .control])
        if modifiers == .command, event.specialKey == .delete {
            if !event.isARepeat { delete() }
            return true
        }
        if modifiers == [.command, .shift], event.charactersIgnoringModifiers?.lowercased() == "n" {
            if !event.isARepeat { makeFolder() }
            return true
        }
        guard event.modifierFlags.isDisjoint(with: [.command, .option, .control]) else { return false }
        if modifiers.isEmpty, event.characters == " " {
            // Holding it would open and close the panel again and again.
            // While typing the start of a name, it is a part of that.
            if event.timestamp - typed < 1 {
                typed = event.timestamp
                return false
            }
            return event.isARepeat || quickLook()
        }
        typed = event.isText ? event.timestamp : -.infinity
        switch event.specialKey {
        case .tab where !event.modifierFlags.contains(.shift):
            return switchPane()
        case .backTab, .tab:
            view.window?.selectKeyView(preceding: view)
            return true
        default:
            return false
        }
    }
}

extension NSEvent {
    /// Whether it types something that can be seen.
    fileprivate var isText: Bool {
        guard specialKey == nil, let first = characters?.unicodeScalars.first else { return false }
        return first.properties.generalCategory != .control
    }
}
