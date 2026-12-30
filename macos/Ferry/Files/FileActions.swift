// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// What the user can do in a list of files.
@MainActor
struct FileActions {
    var open: (FileItem) -> Void
    var sort: (ItemSort) -> Void
    /// Asks for a folder on the Mac. `moves` deletes the originals afterwards.
    var copyToMac: ((_ items: [FileItem], _ moves: Bool) -> Void)?
    /// The same with the folder of the other pane, for F5 and F6.
    var copyToOther: ((_ items: [FileItem], _ moves: Bool) -> Void)?
    /// Copies files of another app to a folder in the list, or to the one that is shown.
    var copyHere: ((_ files: [URL], _ into: FileItem?) -> Void)?
    /// Copies items that were dragged from another pane, in the same way.
    var copyItemsHere: ((_ items: [FileItem], _ from: FolderPlace, _ into: FileItem?) -> Void)?
    /// Whether items from this folder can be copied here.
    var accepts: (FolderPlace) -> Bool = { _ in false }
    /// Where an item on the Mac is. `nil` for a phone.
    var fileOnMac: ((FileItem) -> URL?)?
    /// Copies an item to a place that the Finder has chosen.
    var deliver: ((FileItem, URL) async throws -> Void)?

    /// These open a dialog first.
    var makeFolder: (() -> Void)?
    var rename: ((FileItem) -> Void)?
    var delete: (([FileItem]) -> Void)?
    /// Why nothing here can be changed. Then the commands are dimmed.
    var whyReadOnly: String?
    /// The same for F5 and F6, which are also about the other pane.
    var whyNotCopy: String?
    var whyNotMove: String?
    /// Explains how to share all files.
    var showAllFiles: (() -> Void)?
    /// Deleted items go to the Trash.
    var isOnMac = false

    /// The menu for a click with the right button. Empty if nothing can be done.
    func menuItems(for items: [FileItem]) -> [NSMenuItem] {
        var menu: [NSMenuItem] = []
        if items.count == 1, items[0].isFolder {
            menu.append(ActionMenuItem(title: String(
                localized: "Open", bundle: #bundle, comment: "Command that opens a folder."
            )) { open(items[0]) })
        }
        if let copyToOther, !items.isEmpty {
            if !menu.isEmpty { menu.append(.separator()) }
            menu.append(ActionMenuItem(title: CopyText.copyToOther, whyNot: whyNotCopy) { copyToOther(items, false) })
            menu.append(ActionMenuItem(title: CopyText.moveToOther, whyNot: whyNotMove) { copyToOther(items, true) })
        }
        if let copyToMac, !items.isEmpty {
            if !menu.isEmpty { menu.append(.separator()) }
            menu.append(ActionMenuItem(title: CopyText.copyToMac) { copyToMac(items, false) })
            menu.append(ActionMenuItem(title: CopyText.moveToMac, whyNot: whyReadOnly) { copyToMac(items, true) })
        }
        if !menu.isEmpty, rename != nil || delete != nil { menu.append(.separator()) }
        if let rename, items.count == 1 {
            menu.append(ActionMenuItem(title: ChangeText.rename, whyNot: whyReadOnly) { rename(items[0]) })
        }
        if let delete, !items.isEmpty {
            menu.append(ActionMenuItem(title: ChangeText.delete(onMac: isOnMac), whyNot: whyReadOnly) { delete(items) })
        }
        if let makeFolder, items.isEmpty {
            menu.append(ActionMenuItem(title: ChangeText.newFolder, whyNot: whyReadOnly) { makeFolder() })
        }
        if let showAllFiles {
            menu.append(.separator())
            menu.append(ActionMenuItem(title: SharingText.showAll) { showAllFiles() })
        }
        return menu
    }
}

/// The names of the commands, which are in several menus.
enum CopyText {
    static var copyToOther: String {
        String(localized: "Copy to Other Pane", bundle: #bundle, comment: "Menu command. It copies the selected files to the folder in the other half of the window.")
    }

    static var moveToOther: String {
        String(localized: "Move to Other Pane", bundle: #bundle, comment: "Menu command. It copies the selected files to the folder in the other half of the window, and then deletes the originals.")
    }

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

enum ChangeText {
    static var newFolder: String {
        String(localized: "New Folder", bundle: #bundle, comment: "Name of a new folder at first, title of the dialog for it, and command that opens it.")
    }

    static var rename: String {
        String(localized: "Rename…", bundle: #bundle, comment: "Menu command. It asks for a new name for the selected file or folder.")
    }

    static func delete(onMac: Bool) -> String {
        onMac
            ? String(localized: "Move to Trash…", bundle: #bundle, comment: "Menu command. It asks first, and then moves the selected files to the Trash.")
            : String(localized: "Delete…", bundle: #bundle, comment: "Menu command. It asks first, and then deletes the selected files from the phone.")
    }
}

/// A menu item with a closure.
final class ActionMenuItem: NSMenuItem {
    private let run: () -> Void

    /// `whyNot` dims it, and says why.
    init(title: String, whyNot: String? = nil, run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: whyNot == nil ? #selector(chosen) : nil, keyEquivalent: "")
        target = self
        if let whyNot {
            isEnabled = false
            toolTip = whyNot
            setAccessibilityHelp(whyNot)
        }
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
    /// Return renames an item, as in Finder. Not again and again while it is held.
    var isRenameShortcut: Bool {
        type == .keyDown && !isARepeat && (specialKey == .carriageReturn || specialKey == .enter)
            && modifierFlags.isDisjoint(with: [.command, .shift, .option, .control])
    }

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

    static func icon(for item: FileItem) -> NSImage {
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
