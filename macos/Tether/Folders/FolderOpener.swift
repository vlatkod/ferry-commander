// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// Turns a remembered folder into one that can be used, or says exactly why not.
///
/// Everything here can block on a slow drive: never call it on the main thread.
struct FolderOpener: Sendable {
    let system: any FolderSystem

    struct Opened: Sendable {
        let session: FolderSession
        /// The record to store from now on. It differs if the bookmark was renewed.
        let record: FolderRecord
    }

    /// Remembers a folder that came from the open dialog.
    func makeRecord(for url: URL) throws(FolderProblem) -> FolderRecord {
        // The dialog's URL carries the permission. One rebuilt from its path would not.
        guard let scope = SecurityScope(url: url, system: system) else { throw .noAccess }
        return try withExtendedLifetime(scope) { () throws(FolderProblem) in
            let place = try place(of: url)
            guard let bookmark = try? system.makeBookmark(for: url) else { throw .noAccess }
            return FolderRecord(
                path: place.path,
                bookmark: bookmark,
                volume: place.volume,
                fileNumber: system.hasPersistentFileNumbers(at: place.path) ? place.fileNumber : nil
            )
        }
    }

    func open(_ record: FolderRecord) throws(FolderProblem) -> Opened {
        let url: URL, isStale: Bool
        do {
            (url, isStale) = try system.resolve(record.bookmark)
        } catch {
            throw problem(for: error, record: record)
        }

        guard let scope = SecurityScope(url: url, system: system) else { throw .noAccess }
        // Without this, Swift may end the access before the checks are done.
        return try withExtendedLifetime(scope) { () throws(FolderProblem) in
            let place = try place(of: url)

            // Another drive with the same name must not stand in for this one.
            guard place.volume.isSame(as: record.volume) else {
                throw isMounted(record.volume) ? .missing : .driveNotConnected(name: record.volume.name)
            }
            guard !PathNames.isInTrash(place.path) else { throw .inTrash }

            var current = record
            current.path = place.path
            current.volume = place.volume
            guard PathNames.areEqual(current.namesOnVolume, record.namesOnVolume) else {
                throw .moved(to: place.path)
            }
            if let fileNumber = record.fileNumber, fileNumber != place.fileNumber { throw .replaced }

            // A stale bookmark still works now but may not next time. It can only be
            // renewed while access is active. If that fails, the old one stays.
            if isStale, let renewed = try? system.makeBookmark(for: url) {
                current.bookmark = renewed
            }
            let session = FolderSession(
                folderID: record.id,
                root: place.path,
                isWritable: access(place.path, W_OK) == 0,
                scope: scope
            )
            return Opened(session: session, record: current)
        }
    }

    private struct Place {
        let path: String
        let volume: Volume
        let fileNumber: UInt64
    }

    private func place(of url: URL) throws(FolderProblem) -> Place {
        let path: String
        switch PathNames.resolvingLinks(url.path(percentEncoded: false)) {
        case let .success(resolved): path = resolved
        case let .failure(error): throw error.isMissing ? .missing : .noAccess
        }
        var info = stat()
        guard stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFDIR else { throw .missing }
        guard let volume = system.volume(at: path) else { throw .noAccess }
        return Place(path: path, volume: volume, fileNumber: UInt64(info.st_ino))
    }

    private func problem(for error: any Error, record: FolderRecord) -> FolderProblem {
        // macOS reports an unplugged drive and a deleted folder in the same way.
        guard isMounted(record.volume) else { return .driveNotConnected(name: record.volume.name) }
        return switch (error as? CocoaError)?.code {
        case .fileNoSuchFile, .fileReadNoSuchFile: .missing
        case .fileReadCorruptFile: .unreadableBookmark
        default: .noAccess
        }
    }

    private func isMounted(_ volume: Volume) -> Bool {
        system.mountedVolumes().contains { $0.isSame(as: volume) }
    }
}

/// One start call and its matching stop call.
///
/// The stop call happens when nothing uses the scope any more, so it can't be
/// forgotten or made twice. A missing stop call leaks kernel memory until the app
/// can't open any more folders. One too many ends the access of a running copy.
final class SecurityScope: Sendable {
    private let url: URL
    private let system: any FolderSystem

    /// Fails if macOS refuses access. No stop call may follow then.
    init?(url: URL, system: any FolderSystem) {
        guard system.startAccess(to: url) else { return nil }
        self.url = url
        self.system = system
    }

    deinit {
        system.stopAccess(to: url)
    }
}
