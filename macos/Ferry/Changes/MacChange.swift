// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// Why something on the Mac wasn't changed.
enum MacChangeError: Error, Equatable, Sendable {
    case name(NameError)
    /// The item, or the folder that it was in.
    case gone
    case noPermission
    case full
    /// The drive has no Trash. Freight Commander never deletes for good instead.
    case noTrash
    /// What macOS said.
    case other(String)
}

/// Changes files on the Mac. Nothing here ever replaces or deletes a file for good.
///
/// All of it can block on a slow drive, so call it with `offMain`.
enum MacChange {
    /// The rules of the Finder. Whether a name is taken, only the drive knows.
    static func check(_ name: String) throws(MacChangeError) {
        if name.isEmpty { throw .name(.Empty) }
        if name == "." || name == ".." { throw .name(.Reserved) }
        if let character = name.unicodeScalars.first(where: { "/:\0".unicodeScalars.contains($0) }) {
            throw .name(.Forbidden(character: String(character)))
        }
    }

    static func createFolder(at location: FolderLocation) throws(MacChangeError) {
        let code = location.withPath { mkdir($0, 0o777) == 0 ? 0 : errno }
        if code != 0 { throw error(code) }
    }

    static func rename(_ old: FolderLocation, to new: FolderLocation) throws(MacChangeError) {
        let code = old.withPath { old in new.withPath { new in rename(old, new) } }
        if code != 0 { throw error(code) }
    }

    /// Returns 0 or the error. Never replaces what has the new name.
    private static func rename(_ old: String, _ new: String) -> Int32 {
        if renamex_np(old, new, UInt32(RENAME_EXCL)) == 0 { return 0 }
        let code = errno
        // exFAT and some network drives can't refuse to replace something.
        guard code == ENOTSUP || code == EINVAL else { return code }
        return renameWithPlaceholder(old, new)
    }

    /// Reserves the name with something empty first, which fails if the name is taken. Only
    /// that is replaced.
    static func renameWithPlaceholder(_ old: String, _ new: String) -> Int32 {
        var before = stat()
        guard lstat(old, &before) == 0 else { return errno }
        var there = stat()
        if lstat(new, &there) == 0 {
            // Only upper and lower case change.
            guard there.st_dev == before.st_dev, there.st_ino == before.st_ino,
                  old.lowercased() == new.lowercased()
            else { return EEXIST }
            return Darwin.rename(old, new) == 0 ? 0 : errno
        }
        let isFolder = before.st_mode & S_IFMT == S_IFDIR
        if isFolder {
            guard mkdir(new, 0o700) == 0 else { return errno }
        } else {
            let file = open(new, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
            guard file >= 0 else { return errno }
            close(file)
        }
        // Another app could have written to it since. A folder with something in it can't be
        // replaced anyway.
        var reserved = stat()
        guard lstat(new, &reserved) == 0 else { return errno }
        guard isFolder || reserved.st_size == 0 else { return EEXIST }
        if Darwin.rename(old, new) == 0 { return 0 }
        let code = errno
        // Removes only an empty folder. An empty file stays rather than one of another app going.
        if isFolder {
            rmdir(new)
        } else if lstat(new, &there) == 0, there.st_ino == reserved.st_ino, there.st_size == 0 {
            unlink(new)
        }
        return code
    }

    typealias Trash = @Sendable (URL) throws -> Void

    static let trash: Trash = { try FileManager.default.trashItem(at: $0, resultingItemURL: nil) }

    static func moveToTrash(_ location: FolderLocation, with trash: Trash) throws(MacChangeError) {
        do {
            try location.withPath { path in
                try trash(URL(filePath: path))
            }
        } catch let error as CocoaError {
            throw switch error.code {
            case .fileNoSuchFile, .fileReadNoSuchFile: .gone
            case .fileWriteNoPermission, .fileReadNoPermission: .noPermission
            case .featureUnsupported: .noTrash
            case .fileWriteOutOfSpace: .full
            default: .other(error.localizedDescription)
            }
        } catch {
            throw .other(error.localizedDescription)
        }
    }

    private static func error(_ code: Int32) -> MacChangeError {
        switch code {
        case EEXIST, ENOTEMPTY: .name(.Taken)
        case ENAMETOOLONG: .name(.TooLong)
        case ENOENT, ENOTDIR: .gone
        case EPERM, EACCES, EROFS: .noPermission
        case ENOSPC, EDQUOT: .full
        // Some drives allow fewer characters than others, and only say that it didn't work.
        default: .other(String(cString: strerror(code)))
        }
    }
}
