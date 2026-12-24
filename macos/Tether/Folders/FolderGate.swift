// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os

/// Lends the chosen folders to the transfer queue, for exactly as long as it needs them.
///
/// It is separate from `FolderAccess` because the queue asks on its own threads, also right
/// after the app was opened, and must not wait for the main thread. It never asks the user:
/// without access the transfer fails, and its row offers to choose the folder again.
final class FolderGate: MacFolders, Sendable {
    private struct State {
        var records: [FolderRecord]
        /// The access is open for as long as these exist. `nil` for the app's own folder.
        var lent: [UInt64: FolderLocation?] = [:]
        var last: UInt64 = 0
    }

    /// Files on their way to the Finder stay here for a moment. No permission is necessary.
    /// Each version of the app has its own, because it empties the folder when it starts.
    static let ownFolder: String = {
        let temporary = NSTemporaryDirectory()
        return "\((try? PathNames.resolvingLinks(temporary).get()) ?? temporary)/\(Bundle.main.bundleIdentifier ?? "Tether").dragged"
    }()

    private let opener: FolderOpener
    private let state: OSAllocatedUnfairLock<State>

    init(opener: FolderOpener, records: [FolderRecord]) {
        self.opener = opener
        state = OSAllocatedUnfairLock(initialState: State(records: records))
    }

    /// Lends these folders from now on. What was lent before stays open until it is given back.
    func use(_ records: [FolderRecord]) {
        state.withLock { $0.records = records }
    }

    func start(path: String) -> UInt64? {
        let isOwn = Self.isOwn(path)
        let location = isOwn ? nil : find(path)
        guard isOwn || location != nil else { return nil }
        return state.withLock { state in
            state.last += 1
            state.lent[state.last] = .some(location)
            return state.last
        }
    }

    func end(access: UInt64) {
        // Released after the lock, because this makes a call to the system.
        let lent = state.withLock { $0.lent.removeValue(forKey: access) }
        withExtendedLifetime(lent) {}
    }

    static func isOwn(_ path: String) -> Bool {
        PathNames.starts(PathNames.split(path), with: PathNames.split(ownFolder))
    }

    /// Goes by the same rules as `FolderAccess.requestAccess`.
    private func find(_ path: String) -> FolderLocation? {
        let wanted = PathNames.split(path)
        var takenPath: String?
        for record in state.withLock({ $0.records }).containing(wanted) {
            if let takenPath, !takenPath.utf8.elementsEqual(record.path.utf8) { return nil }
            do throws(FolderProblem) {
                let session = try opener.open(record).session
                let names = Array(wanted.dropFirst(PathNames.split(record.path).count))
                guard let location = try? session.blockingLocation(of: names, for: .contents) else { continue }
                // The queue opens the path that it asked for. If that has a link in it by
                // now, it may lead to a folder that nobody chose.
                if location.withPath({ PathNames.areEqual(PathNames.split($0), wanted) }) { return location }
            } catch {
                if error.isTaken { takenPath = record.path }
            }
        }
        return nil
    }
}

extension [FolderRecord] {
    /// The folders that hold this path, the innermost first.
    func containing(_ names: [String]) -> [FolderRecord] {
        filter { PathNames.starts(names, with: PathNames.split($0.path)) }
            .sorted { $0.path.utf8.count > $1.path.utf8.count }
    }
}

extension FolderProblem {
    /// Something else may be at the path of the folder now. So a folder further out must not
    /// give access to it either.
    var isTaken: Bool {
        switch self {
        case .moved, .inTrash, .replaced, .driveNotConnected: true
        case .notChosen, .missing, .unreadableBookmark, .noAccess, .notReadable, .readOnly: false
        }
    }
}
