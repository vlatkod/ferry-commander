// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// What the user can do in a list of files.
@MainActor
struct FileActions {
    var open: (PhoneItem) -> Void
    var sort: (ItemSort) -> Void

    /// The menu for a click with the right button. Empty if nothing can be done.
    func menuItems(for items: [PhoneItem]) -> [NSMenuItem] {
        guard items.count == 1, items[0].isFolder else { return [] }
        return [ActionMenuItem(title: String(
            localized: "Open", bundle: #bundle, comment: "Command that opens a folder."
        )) { open(items[0]) }]
    }
}

/// A menu item with a closure.
final class ActionMenuItem: NSMenuItem {
    private let run: () -> Void

    init(title: String, run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(chosen), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder _: NSCoder) {
        fatalError("not used")
    }

    @objc private func chosen() {
        run()
    }
}

extension NSEvent {
    /// ⌘↓ opens an item, as in Finder. The menu can only show one shortcut, ⌘O.
    var isOpenShortcut: Bool {
        type == .keyDown && specialKey == .downArrow
            && modifierFlags.intersection([.command, .shift, .option, .control]) == .command
    }
}

/// The icons for files, as in Finder.
@MainActor
enum FileIcons {
    private static var icons: [String: NSImage] = [:]

    static func icon(for item: PhoneItem) -> NSImage {
        let type = item.kind.type
        if let icon = icons[type.identifier] { return icon }
        let icon = NSWorkspace.shared.icon(for: type)
        icons[type.identifier] = icon
        return icon
    }
}

extension NSView {
    /// Names keep the direction of their own letters, but stand on the same side.
    var leadingAlignment: NSTextAlignment { userInterfaceLayoutDirection == .rightToLeft ? .right : .left }
    var trailingAlignment: NSTextAlignment { userInterfaceLayoutDirection == .rightToLeft ? .left : .right }
}
