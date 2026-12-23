// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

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
    func mountedVolumes() -> [Volume]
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
        ])
        guard let values, let mountPath = values.volume?.path(percentEncoded: false) else { return nil }
        return Volume(
            name: values.volumeName ?? (mountPath as NSString).lastPathComponent,
            mountPath: mountPath,
            identifier: values.volumeUUIDString ?? values.volumeURLForRemounting?.absoluteString
        )
    }

    func hasPersistentFileNumbers(at path: String) -> Bool {
        let values = try? URL(filePath: path).resourceValues(forKeys: [.volumeSupportsPersistentIDsKey])
        return values?.volumeSupportsPersistentIDs ?? false
    }

    func mountedVolumes() -> [Volume] {
        let urls = FileManager.default.mountedVolumeURLs(includingResourceValuesForKeys: nil) ?? []
        return urls.compactMap { volume(at: $0.path(percentEncoded: false)) }
    }
}
