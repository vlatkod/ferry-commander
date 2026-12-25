// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// An open folder. Access lasts as long as the session or any `FolderLocation`
/// from it exists, even if the user removes the folder from the list meanwhile.
/// Several sessions for one folder don't affect each other.
///
/// After a drive was unplugged, open the folder again: macOS ties the access to the
/// drive as it was connected then.
final class FolderSession: Sendable {
    let folderID: ChosenFolder.ID
    let isWritable: Bool
    private let root: String
    private let device: dev_t
    /// `nil` where file numbers can change while the drive is connected.
    private let fileNumber: UInt64?
    private let scope: SecurityScope

    init(
        folderID: ChosenFolder.ID,
        root: String,
        device: dev_t,
        fileNumber: UInt64?,
        isWritable: Bool,
        scope: SecurityScope
    ) {
        self.folderID = folderID
        self.root = root
        self.device = device
        self.fileNumber = fileNumber
        self.isWritable = isWritable
        self.scope = scope
    }

    /// Finds an item inside the folder. No names mean the folder itself.
    ///
    /// The item need not exist yet, so that it can be created.
    func location(of names: [String], for use: FolderLocation.Use) async throws(FolderPathError) -> FolderLocation {
        try await offMain { () throws(FolderPathError) in try self.blockingLocation(of: names, for: use) }
    }

    /// The same for code that already runs on a thread of its own. Never call it on the
    /// main thread: a slow drive would freeze the app.
    @available(*, noasync, message: "Use location(of:for:), which doesn't block")
    func blockingLocation(of names: [String], for use: FolderLocation.Use) throws(FolderPathError) -> FolderLocation {
        assert(!Thread.isMainThread, "This can block. Use location(of:for:)")
        for name in names where !PathNames.isValid(name) {
            throw .invalidName
        }
        // The chosen folder itself lies in its parent, which the user did not choose.
        if use == .item, names.isEmpty { throw .outsideFolder }

        try checkRoot()

        let rootNames = PathNames.split(root)
        var current = rootNames
        for (index, name) in names.enumerated() {
            let next = PathNames.join(current + [name])
            var info = stat()
            guard lstat(next, &info) == 0 else {
                guard errno == ENOENT else { throw .notReadable(errno: errno) }
                // Nothing exists here, so there are no links left to follow.
                current += names[index...]
                break
            }
            let isLink = info.st_mode & S_IFMT == S_IFLNK
            if isLink, use == .contents || index < names.count - 1 {
                switch PathNames.resolvingLinks(next) {
                case let .success(target): current = PathNames.split(target)
                // Creating a file here would create the link's target, wherever it is.
                case let .failure(error): throw error.isMissing ? .brokenLink : .notReadable(errno: error.code)
                }
                guard PathNames.starts(current, with: rootNames) else { throw .outsideFolder }
            } else {
                current.append(name)
            }
        }
        return FolderLocation(
            session: self,
            names: Array(current.dropFirst(rootNames.count)),
            path: PathNames.join(current)
        )
    }

    /// Another folder or drive may have taken the place since the folder was opened.
    private func checkRoot() throws(FolderPathError) {
        var info = stat()
        guard lstat(root, &info) == 0 else {
            throw errno == ENOENT || errno == ENOTDIR ? .folderChanged : .notReadable(errno: errno)
        }
        // Without file numbers, a link in place of the folder would go unnoticed.
        guard info.st_mode & S_IFMT == S_IFDIR, info.st_dev == device,
              fileNumber == nil || fileNumber == UInt64(info.st_ino) else {
            throw .folderChanged
        }
    }
}

/// An item inside a chosen folder, and the only way to get a path for a file
/// operation. It keeps the access open while it exists.
struct FolderLocation: Sendable {
    /// What will happen to the item, which decides about symbolic links.
    enum Use: Sendable {
        /// List, read, write or create. A link is followed, but only inside the
        /// chosen folder.
        case contents
        /// Rename, move or put in the Trash. This affects a link itself and never
        /// the item it leads to.
        case item
    }

    let session: FolderSession
    /// The way from the chosen folder to the item, with links already followed.
    let names: [String]
    private let path: String

    fileprivate init(session: FolderSession, names: [String], path: String) {
        self.session = session
        self.names = names
        self.path = path
    }

    func child(_ name: String, for use: Use) async throws(FolderPathError) -> FolderLocation {
        try await session.location(of: names + [name], for: use)
    }

    /// Lends the path and keeps the access open until `body` returns.
    ///
    /// If the work goes on after that, keep this value until the work has ended.
    ///
    /// The path has no symbolic links in it, except a last one with `Use.item`.
    /// Another app could add one afterwards. Open files with `O_NOFOLLOW_ANY` to
    /// refuse that.
    func withPath<Success>(_ body: (String) throws -> Success) rethrows -> Success {
        try withExtendedLifetime(session) { try body(path) }
    }

    func withPath<Success>(
        isolation _: isolated (any Actor)? = #isolation,
        _ body: (String) async throws -> Success
    ) async rethrows -> Success {
        defer { withExtendedLifetime(session) {} }
        return try await body(path)
    }
}

enum FolderPathError: Error, Equatable, Sendable {
    /// Empty, “.”, “..”, or with a slash in it.
    case invalidName
    /// A symbolic link leads out of the chosen folder.
    case outsideFolder
    /// A symbolic link leads to an item that doesn't exist.
    case brokenLink
    /// The chosen folder is no longer where it was when it was opened. Open it again to
    /// find out why.
    case folderChanged
    case notReadable(errno: Int32)
}

/// Works on the bytes of paths. Swift compares text by its meaning, which differs:
/// two spellings of “é” are equal, and a slash followed by a combining accent is not
/// a slash.
enum PathNames {
    struct Failure: Error {
        let code: Int32
        var isMissing: Bool { code == ENOENT || code == ENOTDIR }
    }

    static func split(_ path: String) -> [String] {
        path.utf8.split(separator: UInt8(ascii: "/")).map { String(decoding: $0, as: UTF8.self) }
    }

    static func join(_ names: [String]) -> String {
        "/" + names.joined(separator: "/")
    }

    static func isValid(_ name: String) -> Bool {
        !name.isEmpty && name != "." && name != ".." && !name.utf8.contains { $0 == UInt8(ascii: "/") || $0 == 0 }
    }

    static func areEqual(_ names: [String], _ others: [String]) -> Bool {
        names.elementsEqual(others) { $0.utf8.elementsEqual($1.utf8) }
    }

    static func starts(_ names: [String], with prefix: [String]) -> Bool {
        areEqual(Array(names.prefix(prefix.count)), prefix)
    }

    static func isInTrash(_ path: String) -> Bool {
        // macOS uses the first on the startup disk and in iCloud Drive, and the
        // second on other drives.
        split(path).contains { $0 == ".Trash" || $0 == ".Trashes" }
    }

    static func resolvingLinks(_ path: String) -> Result<String, Failure> {
        guard let resolved = realpath(path, nil) else { return .failure(Failure(code: errno)) }
        defer { free(resolved) }
        return .success(String(cString: resolved))
    }
}
