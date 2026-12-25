// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os

/// The macOS calls behind folder access. A protocol, so that tests can stand in
/// for drives and count the start and stop calls.
///
/// These calls can block for a long time on a network drive: never use them on the
/// main thread.
protocol FolderSystem: Sendable {
    func makeBookmark(for url: URL) throws -> Data
    func resolve(_ bookmark: Data) throws -> (url: URL, isStale: Bool)
    func startAccess(to url: URL) -> Bool
    func stopAccess(to url: URL)
    func volume(at path: String) -> Volume?
    func hasPersistentFileNumbers(at path: String) -> Bool
    /// Must not wait for any drive to answer.
    func mountPoints() -> [MountPoint]
}

struct MountPoint: Equatable, Sendable {
    var path: String
    var isLocal: Bool
}

/// Runs work that can block for minutes on a network drive. Swift's own threads are few
/// and shared, so they must not wait for that.
///
/// Everything that `work` holds is released before this returns, except by its caller.
/// Otherwise, access to a folder could last a moment longer than its last user.
func offMain<Success: Sendable, Failure: Error>(
    _ work: @escaping @Sendable () throws(Failure) -> Success
) async throws(Failure) -> Success {
    let job = BlockingJob(work)
    await withCheckedContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async {
            job.run()
            // The queue still holds the job for a moment, but nothing is in it any more.
            continuation.resume()
        }
    }
    return try job.takeResult().get()
}

private final class BlockingJob<Success: Sendable, Failure: Error>: Sendable {
    private enum State {
        case waiting(@Sendable () throws(Failure) -> Success)
        case done(Result<Success, Failure>)
        case empty
    }

    private let state: OSAllocatedUnfairLock<State>

    init(_ work: @escaping @Sendable () throws(Failure) -> Success) {
        state = OSAllocatedUnfairLock(initialState: .waiting(work))
    }

    private func take() -> State {
        state.withLock { state in
            defer { state = .empty }
            return state
        }
    }

    func run() {
        guard case .waiting(let work) = take() else { return }
        let result = Result(catching: work)
        state.withLock { $0 = .done(result) }
    }

    func takeResult() -> Result<Success, Failure> {
        guard case .done(let result) = take() else { preconditionFailure("The work didn't run") }
        return result
    }
}

/// Both versions of the app use security-scoped bookmarks. The Homebrew version
/// doesn't need them, but they work there too, and there is only one flow to test
/// (ACC-6).
struct MacFolderSystem: FolderSystem {
    func makeBookmark(for url: URL) throws -> Data {
        try url.bookmarkData(options: .withSecurityScope, includingResourceValuesForKeys: nil, relativeTo: nil)
    }

    func resolve(_ bookmark: Data) throws -> (url: URL, isStale: Bool) {
        var isStale = false
        let url = try URL(
            resolvingBookmarkData: bookmark,
            // A check must not ask for a password or connect a network drive.
            options: [.withSecurityScope, .withoutUI, .withoutMounting],
            relativeTo: nil,
            bookmarkDataIsStale: &isStale
        )
        return (url, isStale)
    }

    func startAccess(to url: URL) -> Bool {
        url.startAccessingSecurityScopedResource()
    }

    func stopAccess(to url: URL) {
        url.stopAccessingSecurityScopedResource()
    }

    func volume(at path: String) -> Volume? {
        let values = try? URL(filePath: path).resourceValues(forKeys: [
            .volumeURLKey, .volumeNameKey, .volumeUUIDStringKey, .volumeURLForRemountingKey,
            .volumeIsLocalKey,
        ])
        guard let values, let mountPath = values.volume?.path(percentEncoded: false) else { return nil }
        return Volume(
            name: values.volumeName ?? (mountPath as NSString).lastPathComponent,
            mountPath: mountPath,
            identifier: values.volumeUUIDString ?? values.volumeURLForRemounting?.absoluteString,
            isLocal: values.volumeIsLocal ?? true
        )
    }

    func hasPersistentFileNumbers(at path: String) -> Bool {
        let values = try? URL(filePath: path).resourceValues(forKeys: [.volumeSupportsPersistentIDsKey])
        return values?.volumeSupportsPersistentIDs ?? false
    }

    func mountPoints() -> [MountPoint] {
        // `MNT_NOWAIT` returns what the system already knows, without asking the drives.
        let count = getfsstat(nil, 0, MNT_NOWAIT)
        guard count > 0 else { return [] }
        // Some room for drives that are connected between the two calls.
        var systems = Array(repeating: statfs(), count: Int(count) + 8)
        let size = Int32(systems.count * MemoryLayout.stride(ofValue: systems[0]))
        let found = getfsstat(&systems, size, MNT_NOWAIT)
        return systems.prefix(Int(max(found, 0))).map { system in
            let path = withUnsafeBytes(of: system.f_mntonname) { bytes in
                String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
            }
            return MountPoint(path: path, isLocal: system.f_flags & UInt32(MNT_LOCAL) != 0)
        }
    }
}
