// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

@MainActor
struct FolderAccessTests {
    private let files: TemporaryFolder
    private let photos: String

    init() throws {
        files = try TemporaryFolder()
        photos = try files.makeFolder("Photos")
        try files.makeFolder("Photos/Album")
        try files.makeFolder("Music")
    }

    /// A new one with the same store is what a restart of the app does.
    private func makeAccess(
        _ chooser: FakeChooser = FakeChooser(),
        system: any FolderSystem = MacFolderSystem()
    ) -> FolderAccess {
        FolderAccess(store: FolderStore(defaults: files.defaults), chooser: chooser, system: system)
    }

    private func path(_ location: FolderLocation) -> String {
        location.withPath { $0 }
    }

    // MARK: Real bookmarks

    @Test("Remembers a folder after a restart (ACC-1)")
    func restart() async throws {
        let id = try #require(try await makeAccess(FakeChooser(photos)).chooseFolder())

        let restarted = makeAccess()
        #expect(restarted.folders.map(\.path) == [photos])
        #expect(restarted.folders.map(\.status) == [.checking])
        let location = try await restarted.open(id, forWriting: true).location(of: ["Album"], for: .contents)
        #expect(path(location) == "\(photos)/Album")
        #expect(restarted.folders.map(\.status) == [.available])
    }

    @Test("Finds out what happened to a folder while Tether was not running (ACC-3)")
    func changedBetweenLaunches() async throws {
        let access = makeAccess(FakeChooser(photos))
        try await access.chooseFolder()

        try files.move("Photos", to: "Pictures")
        await access.refresh()
        #expect(access.folders.first?.status == .unavailable(.moved(to: "\(files.path)/Pictures")))

        try files.makeFolder("Photos")
        await access.refresh()
        #expect(access.folders.first?.status == .unavailable(.replaced))

        try files.delete("Photos")
        try files.delete("Pictures")
        await access.refresh()
        #expect(access.folders.first?.status == .unavailable(.missing))
    }

    @Test("Damaged settings cost only the damaged entry")
    func damagedStore() async throws {
        try await makeAccess(FakeChooser(photos)).chooseFolder()
        let store = FolderStore(defaults: files.defaults)
        var damaged = try #require(store.load().first)
        damaged.bookmark = Data("damaged".utf8)
        store.save([damaged])
        let entries = try #require(files.defaults.array(forKey: "chosenFolders"))
        files.defaults.set(["text", Data("damaged".utf8)] + entries, forKey: "chosenFolders")

        let access = makeAccess()
        await access.refresh()

        #expect(access.folders.map(\.name) == ["Photos"])
        #expect(access.folders.first?.status == .unavailable(.unreadableBookmark))
    }

    // MARK: Asking

    @Test("Cancelling changes nothing (ACC-2)")
    func cancel() async throws {
        let access = makeAccess(FakeChooser(nil, nil))

        #expect(try await access.chooseFolder() == nil)
        guard case .cancelled = await access.requestAccess(toFolderAt: photos, forWriting: true) else {
            Issue.record("Expected no access")
            return
        }
        #expect(access.folders.isEmpty)
    }

    @Test("Asks for a folder without access, then continues without asking again (ACC-5)")
    func asksOnce() async throws {
        let chooser = FakeChooser(photos)
        let access = makeAccess(chooser)
        let album = "\(photos)/Album"

        for _ in 1 ... 2 {
            guard case let .granted(location) = await access.requestAccess(toFolderAt: album, forWriting: true) else {
                Issue.record("Expected access")
                return
            }
            #expect(path(location) == album)
        }
        #expect(chooser.requests == [.init(wanted: .init(path: album, forWriting: true, problem: .notChosen))])
    }

    @Test("Never takes another folder for the one that was asked for (ACC-3)")
    func otherFolder() async throws {
        let access = makeAccess(FakeChooser("\(files.path)/Music"))

        guard case let .otherFolder(location) = await access.requestAccess(toFolderAt: photos, forWriting: true) else {
            Issue.record("Expected another folder")
            return
        }
        #expect(path(location) == "\(files.path)/Music")
    }

    @Test("A folder with a similar name, or one reached with “..”, needs its own access")
    func similarPaths() async throws {
        let similar = try files.makeFolder("Photos 2")
        let chooser = FakeChooser(photos)
        let access = makeAccess(chooser)
        try await access.chooseFolder()

        for path in [similar, "\(photos)/../Music", "\(photos)/Not there/../../Music"] {
            guard case .cancelled = await access.requestAccess(toFolderAt: path, forWriting: false) else {
                Issue.record("Expected no access to \(path)")
                return
            }
        }
        #expect(chooser.requests.count == 4)
    }

    @Test("Asks again for a moved folder and replaces it in the list (ACC-3)")
    func movedFolder() async throws {
        let moved = "\(files.path)/Pictures"
        let chooser = FakeChooser(photos, moved)
        let access = makeAccess(chooser)
        try await access.chooseFolder()
        try files.move("Photos", to: "Pictures")

        guard case let .otherFolder(location) = await access.requestAccess(toFolderAt: photos, forWriting: true) else {
            Issue.record("Expected the new place")
            return
        }
        #expect(path(location) == moved)
        #expect(chooser.requests.last == .init(wanted: .init(path: moved, forWriting: true, problem: .moved(to: moved))))
        #expect(access.folders.map(\.path) == [moved])
    }

    @Test("Asks again for a deleted folder inside a chosen one, and keeps the chosen one")
    func deletedSubfolder() async throws {
        let chooser = FakeChooser(photos, "\(files.path)/Music")
        let access = makeAccess(chooser)
        try await access.chooseFolder()
        try files.delete("Photos/Album")

        _ = await access.requestAccess(toFolderAt: "\(photos)/Album", forWriting: true)

        #expect(chooser.requests.last?.wanted?.problem == .missing)
        #expect(access.folders.map(\.name) == ["Photos", "Music"])
    }

    @Test("A read-only folder can be read, but not opened for writing")
    func readOnly() async throws {
        let chooser = FakeChooser(photos, photos)
        let access = makeAccess(chooser)
        #expect(chmod(photos, 0o555) == 0)
        defer { chmod(photos, 0o755) }
        let id = try #require(try await access.chooseFolder())

        #expect(access.folders.first?.status == .readOnly)
        _ = try await access.open(id, forWriting: false)
        await #expect(throws: FolderProblem.readOnly) { try await access.open(id, forWriting: true) }
        guard case .unavailable(.readOnly) = await access.requestAccess(toFolderAt: photos, forWriting: true) else {
            Issue.record("Expected the folder to stay read-only")
            return
        }
        #expect(access.folders.count == 1)
    }

    // MARK: The list

    @Test("Choosing a folder twice lists it once")
    func chosenTwice() async throws {
        let access = makeAccess(FakeChooser(photos, "\(files.path)/Music", photos))

        let first = try await access.chooseFolder()
        try await access.chooseFolder()
        #expect(try await access.chooseFolder() == first)

        #expect(access.folders.map(\.name) == ["Photos", "Music"])
    }

    @Test("Removing a folder leaves running copies their access (ACC-5)")
    func removeDuringCopy() async throws {
        let system = FakeFolderSystem()
        let access = makeAccess(FakeChooser(photos), system: system)
        let id = try #require(try await access.chooseFolder())
        var copy: FolderLocation? = try await access.open(id, forWriting: true).location(of: ["a.jpg"], for: .contents)

        access.remove(id)

        #expect(copy != nil && system.now.openScopes == 1)
        await #expect(throws: FolderProblem.notChosen) { try await access.open(id, forWriting: false) }
        #expect(makeAccess().folders.isEmpty)
        copy = nil
        #expect(system.now.openScopes == 0)
    }

    @Test("Renewed bookmarks are stored")
    func renewal() async throws {
        let system = FakeFolderSystem()
        let access = makeAccess(FakeChooser(photos), system: system)
        try await access.chooseFolder()
        let old = FolderStore(defaults: files.defaults).load()

        system.change { $0.isStale = true }
        await access.refresh()

        let new = FolderStore(defaults: files.defaults).load()
        #expect(new.map(\.id) == old.map(\.id))
        #expect(new.first?.bookmark != old.first?.bookmark)
    }

    @Test("A folder on an unplugged drive stays in the list when another is chosen")
    func unpluggedDrive() async throws {
        let system = FakeFolderSystem()
        let chooser = FakeChooser(photos, "\(files.path)/Music")
        let access = makeAccess(chooser, system: system)
        try await access.chooseFolder()
        system.change {
            $0.isMounted = false
            $0.error = .fileNoSuchFile
        }
        chooser.whileOpen = { system.change { $0.error = nil; $0.isMounted = true } }

        _ = await access.requestAccess(toFolderAt: photos, forWriting: true)

        #expect(chooser.requests.last?.wanted?.problem == .driveNotConnected(name: "USB"))
        #expect(access.folders.map(\.name) == ["Photos", "Music"])
    }

    // MARK: Interface

    @Test("Settings grow with the list instead of cutting off explanations")
    func settingsLayout() async throws {
        let access = makeAccess(FakeChooser(photos))
        let empty = sectionHeight(access)
        try await access.chooseFolder()
        let listed = sectionHeight(access)
        try files.move("Photos", to: "Pictures")
        await access.refresh()

        #expect(listed > empty)
        #expect(sectionHeight(access) > listed)
    }

    private func sectionHeight(_ access: FolderAccess) -> CGFloat {
        // Without the form, whose scrolling hides the height of its content.
        NSHostingController(rootView: VStack { FolderAccessSection(access: access) })
            .sizeThatFits(in: CGSize(width: 480, height: 0))
            .height
    }
}
