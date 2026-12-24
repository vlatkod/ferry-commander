// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// What the user can do in a list of files.
@MainActor
struct FileActions {
    var open: (PhoneItem) -> Void
    var sort: (ItemSort) -> Void
    /// Asks for a folder on the Mac. `moves` deletes the originals afterwards.
    var copyToMac: ((_ items: [PhoneItem], _ moves: Bool) -> Void)?
    /// Copies files from the Mac to a folder in the list, or to the one that is shown.
    var copyHere: ((_ files: [URL], _ into: PhoneItem?) -> Void)?
    /// Copies an item to a place that the Finder has chosen.
    var deliver: ((PhoneItem, URL) async throws -> Void)?

    /// The menu for a click with the right button. Empty if nothing can be done.
    func menuItems(for items: [PhoneItem]) -> [NSMenuItem] {
        var menu: [NSMenuItem] = []
        if items.count == 1, items[0].isFolder {
            menu.append(ActionMenuItem(title: String(
                localized: "Open", bundle: #bundle, comment: "Command that opens a folder."
            )) { open(items[0]) })
        }
        if let copyToMac, !items.isEmpty {
            if !menu.isEmpty { menu.append(.separator()) }
            menu.append(ActionMenuItem(title: CopyText.copyToMac) { copyToMac(items, false) })
            menu.append(ActionMenuItem(title: CopyText.moveToMac) { copyToMac(items, true) })
        }
        return menu
    }
}

/// The names of the commands, which are in several menus.
enum CopyText {
    static var copyToMac: String {
        String(localized: "Copy to Mac…", bundle: #bundle, comment: "Menu command. It asks for a folder and copies the selected files from the phone.")
    }

    static var moveToMac: String {
        String(localized: "Move to Mac…", bundle: #bundle, comment: "Menu command. It asks for a folder, copies the selected files from the phone, and then deletes them there.")
    }

    static var copyFromMac: String {
        String(localized: "Copy from Mac…", bundle: #bundle, comment: "Menu command. It asks for files and copies them to the folder of the phone that is shown.")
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
