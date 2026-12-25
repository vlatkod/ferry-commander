// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

/// File operations must stay inside the chosen folder. In the Homebrew version, macOS
/// does not enforce that.
struct FolderLocationTests {
    private let files: TemporaryFolder
    private let system = FakeFolderSystem()
    private let session: FolderSession
    private let root: String

    init() throws {
        files = try TemporaryFolder()
        root = try files.makeFolder("Chosen")
        try files.makeFolder("Chosen/Album")
        try files.makeFolder("Chosen-other")
        try files.makeFolder("Outside")
        let opener = FolderOpener(system: system)
        session = try opener.open(opener.makeRecord(for: URL(filePath: root))).session
    }

    private func path(_ names: String..., for use: FolderLocation.Use = .contents) throws -> String {
        try session.blockingLocation(of: names, for: use).withPath { $0 }
    }

    @Test("Finds the folder itself, items in it and items that don't exist yet")
    func inside() async throws {
        #expect(try path() == root)
        #expect(try path("Album") == "\(root)/Album")
        #expect(try path("Album", "New", "photo.jpg") == "\(root)/Album/New/photo.jpg")
        let album = try await session.location(of: ["Album"], for: .contents)
        #expect(try await album.child("a.jpg", for: .item).names == ["Album", "a.jpg"])
    }

    @Test("Refuses names that could lead elsewhere", arguments: [
        "", ".", "..", "/", "../Outside", "Album/../../Outside", "/etc", "a\0b",
        // Swift sees one character here, but the file system sees a slash.
        "..\u{2F}\u{301}",
    ])
    func invalidNames(name: String) {
        #expect(throws: FolderPathError.invalidName) { try path(name) }
        #expect(throws: FolderPathError.invalidName) { try path("Album", name, for: .item) }
        #expect(throws: FolderPathError.invalidName) { try path("Not there", name) }
    }

    @Test("Refuses links that lead out of the folder", arguments: ["../Outside", "..", "../Chosen-other", "/"])
    func linksOutside(target: String) throws {
        try files.makeLink("Chosen/link", to: target)

        #expect(throws: FolderPathError.outsideFolder) { try path("link") }
        #expect(throws: FolderPathError.outsideFolder) { try path("link", "photo.jpg") }
        #expect(throws: FolderPathError.outsideFolder) { try path("link", "photo.jpg", for: .item) }
    }

    @Test("Refuses a chain of links that ends outside")
    func chainOfLinks() throws {
        try files.makeLink("Chosen/second", to: "../Outside")
        try files.makeLink("Chosen/first", to: "Album/../second")

        #expect(throws: FolderPathError.outsideFolder) { try path("first") }
    }

    @Test("Refuses a link to a missing item, which writing would create")
    func brokenLink() throws {
        try files.makeLink("Chosen/link", to: "../Outside/new.jpg")

        #expect(throws: FolderPathError.brokenLink) { try path("link") }
    }

    @Test("Follows links inside the folder")
    func linksInside() throws {
        try files.makeLink("Chosen/link", to: "Album")

        #expect(try path("link", "a.jpg") == "\(root)/Album/a.jpg")
    }

    @Test("Renaming or deleting a link affects the link, not its target")
    func linkItself() throws {
        try files.makeLink("Chosen/inside", to: "Album")
        try files.makeLink("Chosen/outside", to: "../Outside")

        #expect(try path("inside", for: .item) == "\(root)/inside")
        #expect(try path("outside", for: .item) == "\(root)/outside")
    }

    @Test("The chosen folder itself can't be renamed or deleted")
    func rootItself() {
        #expect(throws: FolderPathError.outsideFolder) { try path(for: .item) }
    }

    @Test("Access stays open while a location exists, and ends once")
    func locationKeepsAccess() async throws {
        let system = FakeFolderSystem()
        let opener = FolderOpener(system: system)
        let record = try opener.makeRecord(for: URL(filePath: root))
        #expect(system.now.openScopes == 0)

        var location: FolderLocation? = try await opener.open(record).session.location(of: ["a.jpg"], for: .contents)
        #expect(system.now.openScopes == 1)
        location?.withPath { _ in #expect(system.now.openScopes == 1) }

        location = nil
        #expect(system.now.openScopes == 0)
        #expect(system.now.starts == 2)
    }

    @Test("Work in the background holds nothing any more when it is done")
    func releasesAtOnce() async {
        final class Resource: Sendable {}
        // Without that, only a few in a thousand would still be held.
        for _ in 0..<5000 {
            weak var leftover: Resource?
            func use() async {
                let resource = Resource()
                leftover = resource
                _ = await offMain { withExtendedLifetime(resource) { true } }
            }
            await use()
            if leftover != nil {
                Issue.record("Still held")
                return
            }
        }
    }

    @Test("Access stays open during asynchronous work")
    func asynchronousWork() async throws {
        let system = FakeFolderSystem()
        let opener = FolderOpener(system: system)
        let record = try opener.makeRecord(for: URL(filePath: root))

        let openScopes = try await opener.open(record).session.location(of: [], for: .contents).withPath { _ in
            await Task.yield()
            return system.now.openScopes
        }

        #expect(openScopes == 1)
        #expect(system.now.openScopes == 0)
    }

    @Test("Refuses everything after another folder took the place of the chosen one")
    func replacedWhileOpen() throws {
        try files.move("Chosen", to: "Old")
        #expect(throws: FolderPathError.folderChanged) { try path("a.jpg") }

        try files.makeFolder("Chosen/Album")
        #expect(throws: FolderPathError.folderChanged) { try path("Album", "a.jpg") }
        #expect(throws: FolderPathError.folderChanged) { try path() }

        try files.delete("Chosen")
        try files.move("Old", to: "Chosen")
        #expect(try path("a.jpg") == "\(root)/a.jpg")
    }

    @Test("Changing file numbers cause no false alarm, but another drive is noticed")
    func unstableFileNumbers() throws {
        var info = stat()
        #expect(stat(root, &info) == 0)
        func session(device: dev_t) throws -> FolderSession {
            let scope = try #require(SecurityScope(url: URL(filePath: root), system: system))
            return FolderSession(
                folderID: UUID(), root: root, device: device, fileNumber: nil, isWritable: true, scope: scope
            )
        }

        #expect(throws: Never.self) { try session(device: info.st_dev).blockingLocation(of: ["a"], for: .contents) }
        #expect(throws: FolderPathError.folderChanged) {
            try session(device: info.st_dev + 1).blockingLocation(of: ["a"], for: .contents)
        }

        let open = try session(device: info.st_dev)
        try files.delete("Chosen")
        try files.makeLink("Chosen", to: "Outside")
        #expect(throws: FolderPathError.folderChanged) { try open.blockingLocation(of: ["a"], for: .contents) }
    }
}
