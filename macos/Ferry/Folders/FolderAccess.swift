// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// Asks the user for a folder. The app uses `FolderPanel`.
@MainActor
protocol FolderChooser {
    /// `nil` if the user cancels.
    func chooseFolder(_ request: FolderChoiceRequest) async -> URL?
    /// Files and folders to copy to a phone. Empty if the user cancels.
    func chooseFiles() async -> [URL]
}

struct FolderChoiceRequest: Equatable, Sendable {
    /// `nil` when any folder will do.
    var wanted: Wanted?

    struct Wanted: Equatable, Sendable {
        /// Where the dialog starts.
        var path: String
        var forWriting: Bool
        var problem: FolderProblem
    }
}

/// The folders the user chose, and the only way to files on the Mac.
///
/// macOS limits only the App Store version to these folders. In the Homebrew version
/// this type is what keeps Freight Commander inside them, so file operations must take their
/// paths from a `FolderLocation`.
@MainActor
@Observable
final class FolderAccess {
    private(set) var folders: [ChosenFolder]
    /// For the transfer queue. It always knows the same folders.
    @ObservationIgnored let gate: FolderGate
    /// Told after a folder was added, replaced or removed.
    @ObservationIgnored var onChange: (@MainActor () -> Void)?

    @ObservationIgnored private let store: FolderStore
    @ObservationIgnored private let opener: FolderOpener
    @ObservationIgnored private let chooser: any FolderChooser
    @ObservationIgnored private var checksStarted = 0
    @ObservationIgnored private var newestCheck: [ChosenFolder.ID: Int] = [:]
    /// Folders that `refresh` is looking at, and whether to look once more afterwards.
    @ObservationIgnored private var refreshing: [ChosenFolder.ID: Bool] = [:]

    init(store: FolderStore, chooser: any FolderChooser, system: any FolderSystem = MacFolderSystem()) {
        self.store = store
        self.chooser = chooser
        opener = FolderOpener(system: system)
        let records = store.load()
        gate = FolderGate(opener: opener, records: records)
        folders = records.map { ChosenFolder(record: $0, status: .checking) }
    }

    // MARK: Using folders

    /// Opens a chosen folder without asking the user anything.
    func open(_ id: ChosenFolder.ID, forWriting: Bool) async throws(FolderProblem) -> FolderSession {
        let session = try await check(id)
        if forWriting, !session.isWritable { throw .readOnly }
        return session
    }

    /// Opens a chosen folder, or an existing one inside it, without asking the user anything.
    func location(of folder: MacFolder, forWriting: Bool) async throws(FolderProblem) -> FolderLocation {
        let session = try await open(folder.root, forWriting: forWriting)
        return try await Self.existingFolder(folder.names.map(\.text), in: session)
    }

    enum RequestResult: Sendable {
        /// The folder that was asked for.
        case granted(FolderLocation)
        /// The user chose a different folder. Say where the files go before using it
        /// (ACC-3).
        case otherFolder(FolderLocation)
        /// The user chose a folder that can't be used either.
        case unavailable(FolderProblem)
        case cancelled
    }

    /// Opens the existing folder at a path, and asks the user for it if Freight Commander has no
    /// access (ACC-5).
    func requestAccess(toFolderAt path: String, forWriting: Bool) async -> RequestResult {
        let failure: SearchFailure
        switch await findFolder(at: path, forWriting: forWriting) {
        case let .success(location): return .granted(location)
        case let .failure(error): failure = error
        }

        let request = FolderChoiceRequest(wanted: .init(
            path: failure.problem.newPath ?? path,
            forWriting: forWriting,
            problem: failure.problem
        ))
        guard let url = await chooser.chooseFolder(request) else { return .cancelled }
        do throws(FolderProblem) {
            let id = try await add(url, replacing: failure.folderID)
            if case let .success(location) = await findFolder(at: path, forWriting: forWriting) {
                return .granted(location)
            }
            let session = try await open(id, forWriting: forWriting)
            guard let root = try? await session.location(of: [], for: .contents) else {
                return .unavailable(.notReadable)
            }
            return .otherFolder(root)
        } catch {
            return .unavailable(error)
        }
    }

    // MARK: Managing the list

    /// Lets the user choose a folder. Returns `nil` if they cancel, which changes
    /// nothing (ACC-2).
    ///
    /// Pass a folder that can't be used as `replacing`. The new one takes its place, unless
    /// the old one can work again, for example when its drive is connected.
    @discardableResult
    func chooseFolder(replacing id: ChosenFolder.ID? = nil) async throws(FolderProblem) -> ChosenFolder.ID? {
        var request = FolderChoiceRequest()
        if let folder = folders.first(where: { $0.id == id }), case let .unavailable(problem) = folder.status {
            request.wanted = .init(path: problem.newPath ?? folder.path, forWriting: false, problem: problem)
        }
        guard let url = await chooser.chooseFolder(request) else { return nil }
        return try await add(url, replacing: id)
    }

    /// Forgets a folder. Its files stay, and so does the access of running copies.
    func remove(_ id: ChosenFolder.ID) {
        folders.removeAll { $0.id == id }
        newestCheck[id] = nil
        save()
    }

    /// Looks again whether each folder can be used.
    ///
    /// This can return while another refresh still waits for a drive, so a status may be
    /// old. `open(_:forWriting:)` always gives a current answer.
    func refresh() async {
        await withTaskGroup { group in
            for id in folders.map(\.id) {
                // Each check of a dead drive blocks a thread, and those are limited. So a
                // folder is never checked twice at once, but once more afterwards.
                guard refreshing[id] == nil else {
                    refreshing[id] = true
                    continue
                }
                refreshing[id] = false
                // Separate tasks, so that one slow drive doesn't hold up the others.
                group.addTask { await self.refresh(id) }
            }
        }
    }

    private func refresh(_ id: ChosenFolder.ID) async {
        repeat {
            refreshing[id] = false
            _ = try? await check(id)
        } while refreshing[id] == true
        refreshing[id] = nil
    }

    private func add(_ url: URL, replacing replacedID: ChosenFolder.ID?) async throws(FolderProblem) -> ChosenFolder.ID {
        let opener = opener
        var record = try await offMain { () throws(FolderProblem) in try opener.makeRecord(for: url) }

        // Choosing a folder again renews it instead of listing it twice.
        let sameIndex = folders.firstIndex { $0.record.isSamePlace(as: record) }
        if let sameIndex { record.id = folders[sameIndex].id }
        let folder = ChosenFolder(record: record, status: .checking)
        // Judged only now, because the old folder may have come back while the dialog was
        // open.
        let oldID = folders.first { $0.id == replacedID && $0.isLost }?.id
        if let index = sameIndex ?? folders.firstIndex(where: { $0.id == oldID }) {
            folders[index] = folder
        } else {
            folders.append(folder)
        }
        folders.removeAll { $0.id == oldID && $0.id != record.id }
        save()

        _ = try? await check(record.id)
        return record.id
    }

    private func save() {
        let records = folders.map(\.record)
        store.save(records)
        gate.use(records)
        onChange?()
    }

    // MARK: Looking at the disk

    private func check(_ id: ChosenFolder.ID) async throws(FolderProblem) -> FolderSession {
        guard let record = folders.first(where: { $0.id == id })?.record else { throw .notChosen }
        checksStarted += 1
        let number = checksStarted

        let opener = opener
        let result: Result<FolderOpener.Opened, FolderProblem>
        do throws(FolderProblem) {
            result = .success(try await offMain { () throws(FolderProblem) in try opener.open(record) })
        } catch {
            result = .failure(error)
        }

        // The user may have removed the folder while the drive was answering.
        guard let index = folders.firstIndex(where: { $0.id == id }) else { throw .notChosen }
        // A slow, older check must not hide what a newer one found.
        if number > newestCheck[id, default: 0], folders[index].record == record {
            newestCheck[id] = number
            switch result {
            case let .success(opened):
                folders[index].status = opened.session.isWritable ? .available : .readOnly
                if opened.record != record {
                    folders[index].record = opened.record
                    save()
                }
            case let .failure(problem):
                folders[index].status = .unavailable(problem)
            }
        }
        return try result.get().session
    }

    private struct SearchFailure: Error {
        var problem = FolderProblem.notChosen
        /// The chosen folder that has the problem.
        var folderID: ChosenFolder.ID?
    }

    private func findFolder(at path: String, forWriting: Bool) async -> Result<FolderLocation, SearchFailure> {
        // Chosen folders are stored without links. In the sandbox this can fail for a
        // folder that isn't open yet: its path is then used as it is.
        let wanted = await offMain {
            PathNames.split((try? PathNames.resolvingLinks(path).get()) ?? path)
        }
        // The innermost chosen folder first. It tells most about what went wrong.
        let candidates = folders.map(\.record).containing(wanted)

        var failure: SearchFailure?
        var takenPath: String?
        for folder in candidates {
            // Something else took the place of a chosen folder, so a folder further out
            // must not give access to it either. Another entry for the same path may be the
            // one that is there now: two drives can have the same name.
            if let takenPath, !takenPath.utf8.elementsEqual(folder.path.utf8) { break }
            do throws(FolderProblem) {
                let session = try await open(folder.id, forWriting: forWriting)
                let names = Array(wanted.dropFirst(PathNames.split(folder.path).count))
                return .success(try await Self.existingFolder(names, in: session))
            } catch {
                let found = SearchFailure(problem: error, folderID: folder.id)
                if error.isTaken {
                    if takenPath == nil { failure = found }
                    takenPath = folder.path
                } else {
                    failure = failure ?? found
                }
            }
        }
        return .failure(failure ?? SearchFailure())
    }

    private static func existingFolder(
        _ names: [String],
        in session: FolderSession
    ) async throws(FolderProblem) -> FolderLocation {
        let location: FolderLocation
        do throws(FolderPathError) {
            location = try await session.location(of: names, for: .contents)
        } catch {
            throw switch error {
            case .brokenLink, .notReadable(errno: ENOTDIR): .missing
            case .folderChanged: .replaced
            case .notReadable(errno: EPERM), .notReadable(errno: EACCES): .noAccess
            case .notReadable: .notReadable
            case .invalidName, .outsideFolder: .notChosen
            }
        }
        let isFolder = await offMain {
            location.withPath { path in
                var info = stat()
                return stat(path, &info) == 0 && info.st_mode & S_IFMT == S_IFDIR
            }
        }
        guard isFolder else { throw .missing }
        return location
    }
}

private extension ChosenFolder {
    var isLost: Bool {
        if case let .unavailable(problem) = status { problem.isLasting } else { false }
    }
}

private extension FolderProblem {
    var newPath: String? {
        if case let .moved(to: path) = self { path } else { nil }
    }
}
