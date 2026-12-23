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
/// this type is what keeps Tether inside them, so file operations must take their
/// paths from a `FolderLocation`.
@MainActor
@Observable
final class FolderAccess {
    private(set) var folders: [ChosenFolder]

    @ObservationIgnored private let store: FolderStore
    @ObservationIgnored private let opener: FolderOpener
    @ObservationIgnored private let chooser: any FolderChooser
    @ObservationIgnored private var checksStarted = 0
    @ObservationIgnored private var newestCheck: [ChosenFolder.ID: Int] = [:]

    init(store: FolderStore, chooser: any FolderChooser, system: any FolderSystem = MacFolderSystem()) {
        self.store = store
        self.chooser = chooser
        opener = FolderOpener(system: system)
        folders = store.load().map { ChosenFolder(record: $0, status: .checking) }
    }

    // MARK: Using folders

    /// Opens a chosen folder without asking the user anything.
    func open(_ id: ChosenFolder.ID, forWriting: Bool) async throws(FolderProblem) -> FolderSession {
        let session = try await check(id)
        if forWriting, !session.isWritable { throw .readOnly }
        return session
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

    /// Opens the existing folder at a path, and asks the user for it if Tether has no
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
            let id = try await add(url, replacing: failure.replaceable)
            if case let .success(location) = await findFolder(at: path, forWriting: forWriting) {
                return .granted(location)
            }
            let session = try await open(id, forWriting: forWriting)
            let root = await Self.offMain { try? session.location(of: [], for: .contents) }
            return root.map(RequestResult.otherFolder) ?? .unavailable(.noAccess)
        } catch {
            return .unavailable(error)
        }
    }

    // MARK: Managing the list

    /// Lets the user choose a folder. Returns `nil` if they cancel, which changes
    /// nothing (ACC-2).
    ///
    /// Pass the folder that can't be used any more as `replacing`, to take its place.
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
    func refresh() async {
        await withTaskGroup { group in
            for folder in folders {
                // Separate tasks, so that one slow drive doesn't hold up the others.
                group.addTask { _ = try? await self.check(folder.id) }
            }
        }
    }

    private func add(_ url: URL, replacing oldID: ChosenFolder.ID?) async throws(FolderProblem) -> ChosenFolder.ID {
        let opener = opener
        let made = await Self.offMain { () -> Result<FolderRecord, FolderProblem> in
            Result { () throws(FolderProblem) in try opener.makeRecord(for: url) }
        }
        var record = try made.get()

        // Choosing a folder again renews it instead of listing it twice.
        let sameIndex = folders.firstIndex {
            $0.record.volume.isSame(as: record.volume)
                && PathNames.areEqual($0.record.namesOnVolume, record.namesOnVolume)
        }
        if let sameIndex { record.id = folders[sameIndex].id }
        let folder = ChosenFolder(record: record, status: .checking)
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
        store.save(folders.map(\.record))
    }

    // MARK: Looking at the disk

    private func check(_ id: ChosenFolder.ID) async throws(FolderProblem) -> FolderSession {
        guard let record = folders.first(where: { $0.id == id })?.record else { throw .notChosen }
        checksStarted += 1
        let number = checksStarted

        let opener = opener
        let result = await Self.offMain { () -> Result<FolderOpener.Opened, FolderProblem> in
            Result { () throws(FolderProblem) in try opener.open(record) }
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
        /// The chosen folder to replace when the user chooses again.
        var replaceable: ChosenFolder.ID?
    }

    private func findFolder(at path: String, forWriting: Bool) async -> Result<FolderLocation, SearchFailure> {
        // Chosen folders are stored without links. In the sandbox this can fail for a
        // folder that isn't open yet: its path is then used as it is.
        let wanted = await Self.offMain {
            PathNames.split((try? PathNames.resolvingLinks(path).get()) ?? path)
        }
        // The innermost chosen folder first. It tells most about what went wrong.
        let candidates = folders
            .filter { PathNames.starts(wanted, with: PathNames.split($0.path)) }
            .sorted { $0.path.utf8.count > $1.path.utf8.count }

        var failure: SearchFailure?
        for folder in candidates {
            do throws(FolderProblem) {
                let session = try await open(folder.id, forWriting: forWriting)
                let names = Array(wanted.dropFirst(PathNames.split(folder.path).count))
                let location = await Self.offMain { Self.existingFolder(names, in: session) }
                return .success(try location.get())
            } catch {
                // A drive that comes back, and a read-only folder, stay in the list.
                let isLost = switch error {
                case .moved, .inTrash, .replaced, .unreadableBookmark, .noAccess: true
                case .missing: folders.first { $0.id == folder.id }?.status == .unavailable(.missing)
                case .notChosen, .driveNotConnected, .readOnly: false
                }
                failure = failure ?? SearchFailure(problem: error, replaceable: isLost ? folder.id : nil)
            }
        }
        return .failure(failure ?? SearchFailure())
    }

    private nonisolated static func existingFolder(
        _ names: [String],
        in session: FolderSession
    ) -> Result<FolderLocation, FolderProblem> {
        do throws(FolderPathError) {
            let location = try session.location(of: names, for: .contents)
            let isFolder = location.withPath { path in
                var info = stat()
                return stat(path, &info) == 0 && info.st_mode & S_IFMT == S_IFDIR
            }
            return isFolder ? .success(location) : .failure(.missing)
        } catch {
            return .failure(error == .brokenLink ? .missing : .notChosen)
        }
    }

    /// Runs work that can block for minutes on a network drive. Swift's own threads are
    /// few and shared, so they must not wait for that.
    private nonisolated static func offMain<Success: Sendable>(
        _ work: @escaping @Sendable () -> Success
    ) async -> Success {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: work()) }
        }
    }
}

private extension FolderProblem {
    var newPath: String? {
        if case let .moved(to: path) = self { path } else { nil }
    }
}
