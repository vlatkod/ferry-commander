// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os
import Testing

/// A private folder that is deleted after the test, with a settings store in it.
final class TemporaryFolder {
    let path: String
    let defaults: UserDefaults

    init() throws {
        let url = FileManager.default.temporaryDirectory.appending(path: "TetherTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        path = try PathNames.resolvingLinks(url.path(percentEncoded: false)).get()
        // A path instead of a name keeps the values out of the user's preferences.
        defaults = try #require(UserDefaults(suiteName: "\(path)/settings"))
    }

    deinit {
        try? FileManager.default.removeItem(atPath: path)
    }

    @discardableResult
    func makeFolder(_ name: String) throws -> String {
        try FileManager.default.createDirectory(atPath: "\(path)/\(name)", withIntermediateDirectories: true)
        return "\(path)/\(name)"
    }

    func makeLink(_ name: String, to target: String) throws {
        try FileManager.default.createSymbolicLink(atPath: "\(path)/\(name)", withDestinationPath: target)
    }

    func move(_ name: String, to newName: String) throws {
        try FileManager.default.moveItem(atPath: "\(path)/\(name)", toPath: "\(path)/\(newName)")
    }

    func delete(_ name: String) throws {
        try FileManager.default.removeItem(atPath: "\(path)/\(name)")
    }
}

/// Stands in for the bookmarks, permissions and drives of macOS. The files are real.
final class FakeFolderSystem: FolderSystem {
    struct State {
        var bookmarksMade = 0
        /// Where a bookmark leads, if not to the folder it was made for.
        var redirect: String?
        var error: CocoaError.Code?
        var isStale = false
        var refusesAccess = false
        var refusesBookmarks = false
        /// Not “/”, which would be the startup disk. Temporary folders are below it.
        var volume = Volume(name: "USB", mountPath: "/private", identifier: "usb-1", isLocal: true)
        /// Drives at other places than `volume`.
        var otherVolumes: [String: Volume] = [:]
        var mountPoints = [MountPoint(path: "/private", isLocal: true)]
        var volumesAsked: [String] = []
        /// Bookmarks of these folders resolve only after their gate opens.
        var gates: [String: Gate] = [:]
        var resolved: [String] = []
        var hasPersistentFileNumbers = true
        var starts = 0
        var stops = 0
        var openScopes: Int { starts - stops }
        var renewedWithoutAccess = false
    }

    private let state = OSAllocatedUnfairLock(initialState: State())
    var now: State { state.withLock { $0 } }

    func change(_ body: @Sendable (inout State) -> Void) {
        state.withLock(body)
    }

    func makeBookmark(for url: URL) throws -> Data {
        try state.withLock { state in
            if state.refusesBookmarks { throw CocoaError(.fileWriteUnknown) }
            if state.openScopes == 0 { state.renewedWithoutAccess = true }
            state.bookmarksMade += 1
            return Data("\(state.bookmarksMade) \(url.path(percentEncoded: false))".utf8)
        }
    }

    func resolve(_ bookmark: Data) throws -> (url: URL, isStale: Bool) {
        let path = PathNames.join(Array(PathNames.split(String(decoding: bookmark, as: UTF8.self)).dropFirst()))
        // The answer is fixed before the wait, like that of a slow drive.
        let (answer, gate) = state.withLock { state in
            state.resolved.append(path)
            let answer = Result<(url: URL, isStale: Bool), CocoaError> {
                () throws(CocoaError) in
                if let error = state.error { throw CocoaError(error) }
                return (URL(filePath: state.redirect ?? path), state.isStale)
            }
            return (answer, state.gates[path])
        }
        gate?.pass()
        return try answer.get()
    }

    func startAccess(to _: URL) -> Bool {
        state.withLock { state in
            if !state.refusesAccess { state.starts += 1 }
            return !state.refusesAccess
        }
    }

    func stopAccess(to _: URL) {
        state.withLock { $0.stops += 1 }
    }

    func volume(at path: String) -> Volume? {
        state.withLock { state in
            state.volumesAsked.append(path)
            return state.otherVolumes[path] ?? state.volume
        }
    }

    func hasPersistentFileNumbers(at _: String) -> Bool {
        now.hasPersistentFileNumbers
    }

    func mountPoints() -> [MountPoint] {
        now.mountPoints
    }
}

/// Holds up calls until the test opens it, like a drive that doesn't answer.
final class Gate: Sendable {
    enum Event { case arrived, finished }

    /// What happened, in order. Tests add `finished` themselves.
    let events = AsyncStream.makeStream(of: Event.self)
    private let semaphore = DispatchSemaphore(value: 0)

    func pass() {
        events.continuation.yield(.arrived)
        semaphore.wait()
        semaphore.signal()
    }

    func open() {
        semaphore.signal()
    }

    func nextEvent() async -> Event? {
        await events.stream.first { _ in true }
    }
}

/// Answers the open dialog and records what it was asked.
@MainActor
final class FakeChooser: FolderChooser {
    var answers: [String?]
    private(set) var requests: [FolderChoiceRequest] = []
    /// What the user chooses to copy.
    var files: [URL] = []
    /// Runs while the dialog is open.
    var whileOpen: () -> Void = {}

    init(_ answers: String?...) {
        self.answers = answers
    }

    func chooseFolder(_ request: FolderChoiceRequest) async -> URL? {
        requests.append(request)
        whileOpen()
        return answers.isEmpty ? nil : answers.removeFirst().map { URL(filePath: $0, directoryHint: .isDirectory) }
    }

    func chooseFiles() async -> [URL] { files }
}
