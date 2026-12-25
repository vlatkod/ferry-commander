// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// A folder on the Mac: one that the user chose, or one inside it. It names no path, because
/// only `FolderAccess` can turn it into one.
struct MacFolder: Hashable, Sendable {
    let root: ChosenFolder.ID
    /// The way from the chosen folder to this one.
    var names: [ExactText] = []
}

/// What a pane can show.
enum FolderPlace: Hashable, Sendable {
    case phone(PhoneFolder)
    case mac(MacFolder)

    var phone: PhoneFolder? {
        if case .phone(let folder) = self { folder } else { nil }
    }

    var mac: MacFolder? {
        if case .mac(let folder) = self { folder } else { nil }
    }

    /// The names of the folders on the way here, without the storage or chosen folder.
    var names: [String] {
        switch self {
        case .phone(let folder): folder.path.components()
        case .mac(let folder): folder.names.map(\.text)
        }
    }

    /// The top of the storage, or a chosen folder. There is nothing above it to open.
    var isTop: Bool { names.isEmpty }

    /// The folder that this one is in, or `nil` at the top.
    var parent: FolderPlace? {
        let depth = names.count
        return depth > 0 ? ancestor(depth: depth - 1) : nil
    }

    /// The folder this many levels below the top, on the way to this one.
    func ancestor(depth: Int) -> FolderPlace? {
        switch self {
        case .phone(let folder): folder.ancestor(depth: depth).map(Self.phone)
        case .mac(let folder): .mac(MacFolder(root: folder.root, names: Array(folder.names.prefix(depth))))
        }
    }

    /// `nil` if the item is a file, or has a name that can't be part of a path.
    func folder(_ item: FileItem) -> FolderPlace? {
        switch self {
        case .phone(let folder):
            return folder.folder(item).map(Self.phone)
        case .mac(let folder):
            guard item.isFolder, PathNames.isValid(item.entry.name) else { return nil }
            return .mac(MacFolder(root: folder.root, names: folder.names + [ExactText(item.entry.name)]))
        }
    }
}
