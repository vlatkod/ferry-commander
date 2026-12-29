// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// A folder the user chose in the standard macOS dialog (ACC-1). Freight Commander uses
/// these folders, what is inside them, and nothing else on the Mac.
struct ChosenFolder: Identifiable, Equatable, Sendable {
    var record: FolderRecord
    var status: FolderStatus

    var id: UUID { record.id }
    var name: String { record.name }
    /// For display only. To work with files, open the folder with `FolderAccess`.
    var path: String { record.path }
}

enum FolderStatus: Equatable, Sendable {
    /// The first check has not finished. On a slow network drive this can last.
    case checking
    case available
    /// Files can be copied from here, but not saved here.
    case readOnly
    case unavailable(FolderProblem)
}

/// Why a folder can't be used. Freight Commander then asks for a folder again and never
/// saves somewhere else by itself (ACC-3).
enum FolderProblem: Error, Equatable, Sendable {
    /// The user never chose this folder, or removed it from the list.
    case notChosen
    /// It is now at another path on the same drive. The user has to confirm that
    /// it is still the right place.
    case moved(to: String)
    case inTrash
    case missing
    /// A different folder now has the same path.
    case replaced
    /// The drive was ejected or unplugged, or the network drive is not connected.
    case driveNotConnected(name: String)
    /// The saved bookmark is damaged, or macOS made it for another app.
    case unreadableBookmark
    /// macOS refuses access.
    case noAccess
    /// The drive reported an error or did not answer. It may work again later.
    case notReadable
    /// Only when the folder was opened for writing.
    case readOnly

    /// The remembered folder will not come back by itself, so a new choice takes its
    /// place in the list.
    var isLasting: Bool {
        switch self {
        case .moved, .inTrash, .missing, .replaced, .unreadableBookmark, .noAccess: true
        case .notChosen, .driveNotConnected, .notReadable, .readOnly: false
        }
    }
}

/// What Freight Commander remembers about a chosen folder between launches.
///
/// The bookmark alone is not enough. macOS falls back to the path when it can't
/// find the original folder, so a bookmark can quietly lead to a different folder,
/// or to another drive with the same name. The other values reveal that.
struct FolderRecord: Codable, Identifiable, Equatable, Sendable {
    var id = UUID()
    /// Free of symbolic links.
    var path: String
    var bookmark: Data
    var volume: Volume
    /// The folder's file number. `nil` where numbers change when the drive is
    /// connected again, as on exFAT.
    var fileNumber: UInt64?

    var name: String {
        path == "/" ? volume.name : (path as NSString).lastPathComponent
    }

    /// The position on the drive, which stays the same when macOS connects the
    /// drive under another name such as “/Volumes/USB 1”.
    var namesOnVolume: [String] {
        Array(PathNames.split(path).dropFirst(PathNames.split(volume.mountPath).count))
    }

    /// The startup disk is the same place even with a new identifier, which it gets when
    /// the user moves to a new Mac or erases and restores this one.
    func isSamePlace(as other: FolderRecord) -> Bool {
        (volume.isSame(as: other.volume) || volume.isStartupDisk && other.volume.isStartupDisk)
            && PathNames.areEqual(namesOnVolume, other.namesOnVolume)
    }
}

struct Volume: Codable, Equatable, Sendable {
    var name: String
    var mountPath: String
    /// The drive's UUID, or the address of a network drive. Some have neither.
    var identifier: String?
    var isLocal: Bool

    var isStartupDisk: Bool { mountPath == "/" }

    func isSame(as other: Volume) -> Bool {
        if let identifier, let otherIdentifier = other.identifier {
            return identifier == otherIdentifier
        }
        return identifier == nil && other.identifier == nil && mountPath == other.mountPath
    }
}

/// Keeps the chosen folders in the app's settings.
struct FolderStore {
    private static let key = "chosenFolders"
    let defaults: UserDefaults

    func load() -> [FolderRecord] {
        // Each folder is stored separately, so a damaged entry costs only itself.
        let entries = defaults.array(forKey: Self.key) ?? []
        return entries.compactMap { entry in
            (entry as? Data).flatMap { try? PropertyListDecoder().decode(FolderRecord.self, from: $0) }
        }
    }

    func save(_ records: [FolderRecord]) {
        let encoder = PropertyListEncoder()
        encoder.outputFormat = .binary
        defaults.set(records.compactMap { try? encoder.encode($0) }, forKey: Self.key)
    }
}
