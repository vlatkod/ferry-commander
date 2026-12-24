// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// Tells an item apart from all others, on all phones and on the Mac.
///
/// A name isn't enough, and neither is a path: a folder on a phone can hold two items with
/// the same name. The core then refuses to change either, because the path could mean both.
struct ItemID: Hashable, Sendable {
    let place: FolderPlace
    let name: ExactText
    /// 0, or higher for further items with the same name, in the order in which they are listed.
    let occurrence: Int

    func hash(into hasher: inout Hasher) {
        // Asking the core for the folder's hash would cost more than it helps.
        hasher.combine(name)
        hasher.combine(occurrence)
    }
}

/// A file or folder in a list.
struct FileItem: Identifiable, Sendable {
    let id: ItemID
    let entry: FolderEntry
    /// The name to show and to speak. See `SafeText`.
    let shownName: String
    let kind: ItemKind

    var isFolder: Bool { entry.kind == .folder }
    var isHidden: Bool { entry.name.utf8.first == UInt8(ascii: ".") }
}

/// Turns the pages of one folder into items.
struct ItemReader {
    let place: FolderPlace
    private var occurrences: [ExactText: Int] = [:]

    init(place: FolderPlace) {
        self.place = place
    }

    mutating func items(_ entries: [FolderEntry]) -> [FileItem] {
        entries.map { entry in
            let name = ExactText(entry.name)
            let occurrence = occurrences[name, default: 0]
            occurrences[name] = occurrence + 1
            return FileItem(
                id: ItemID(place: place, name: name, occurrence: occurrence),
                entry: entry,
                shownName: SafeText.shown(entry.name),
                kind: ItemKind.of(entry)
            )
        }
    }
}
