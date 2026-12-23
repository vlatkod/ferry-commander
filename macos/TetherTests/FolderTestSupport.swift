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
        var volume = Volume(name: "USB", mountPath: "/", identifier: "usb-1")
        var isMounted = true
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
        try state.withLock { state in
            if let error = state.error { throw CocoaError(error) }
            let path = String(decoding: bookmark, as: UTF8.self).drop { $0 != "/" }
            return (URL(filePath: state.redirect ?? String(path)), state.isStale)
        }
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

    func volume(at _: String) -> Volume? {
        now.volume
    }

    func hasPersistentFileNumbers(at _: String) -> Bool {
        now.hasPersistentFileNumbers
    }

    func mountedVolumes() -> [Volume] {
        now.isMounted ? [now.volume] : []
    }
}

/// Answers the open dialog and records what it was asked.
@MainActor
final class FakeChooser: FolderChooser {
    var answers: [String?]
    private(set) var requests: [FolderChoiceRequest] = []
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
}
