// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os
import UniformTypeIdentifiers

/// What kind of file something is, going by the end of its name.
struct ItemKind: Hashable, Sendable {
    /// For the icon.
    let type: UTType
    /// For people, such as “JPEG image”.
    let name: String

    static func of(_ entry: FolderEntry) -> ItemKind {
        if entry.kind == .folder { return folder }
        guard let ending = ending(of: entry.name) else { return file }
        if let known = known.withLock({ $0[ending] }) { return known }
        let kind = lookUp(ending)
        known.withLock {
            // A phone can have any number of made-up endings.
            if $0.count > 1000 { $0.removeAll() }
            $0[ending] = kind
        }
        return kind
    }

    static let folder = ItemKind(
        type: .folder,
        name: String(localized: "Folder", bundle: #bundle, comment: "Kind of an item in the file list.")
    )
    private static let file = ItemKind(
        type: .data,
        name: String(localized: "File", bundle: #bundle, comment: "Kind of a file in the file list if nothing more is known about it.")
    )
    private static let androidPackage = ItemKind(
        type: UTType(filenameExtension: "apk", conformingTo: .data) ?? .data,
        name: String(localized: "Android package", bundle: #bundle, comment: "Kind of an “.apk” file in the file list. It installs an app on Android.")
    )

    /// Asking the system for every file would make large folders slow.
    private static let known = OSAllocatedUnfairLock(initialState: ["apk": androidPackage])

    private static func ending(of name: String) -> String? {
        guard let dot = name.utf8.lastIndex(of: UInt8(ascii: ".")), dot != name.utf8.startIndex else { return nil }
        let ending = name[name.utf8.index(after: dot)...]
        let isPlausible = (1...12).contains(ending.utf8.count)
            && ending.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x41...0x5A).contains($0) || (0x61...0x7A).contains($0) }
        return isPlausible ? ending.lowercased() : nil
    }

    private static func lookUp(_ ending: String) -> ItemKind {
        guard let type = UTType(filenameExtension: ending, conformingTo: .data), !type.isDynamic else { return file }
        return ItemKind(type: type, name: type.localizedDescription ?? file.name)
    }
}
