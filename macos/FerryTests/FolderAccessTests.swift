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

    @Test("Finds out what happened to a folder while Freight Commander was not running (ACC-3)")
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
            $0.mountPoints = []
            $0.error = .fileNoSuchFile
        }
        chooser.whileOpen = { system.change { $0.error = nil; $0.mountPoints = [MountPoint(path: "/private", isLocal: true)] } }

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

    // MARK: One chosen folder inside another

    @Test("An outer folder gives no access to what took the place of an inner one (ACC-3)")
    func replacedInnerFolder() async throws {
        let album = "\(photos)/Album"
        let chooser = FakeChooser(photos, album)
        let access = makeAccess(chooser)
        try await access.chooseFolder()
        try await access.chooseFolder()

        try files.move("Photos/Album", to: "Album")
        try files.makeFolder("Photos/Album")

        await expectCancelled(access, album)
        #expect(chooser.requests.last?.wanted?.problem == .replaced)
    }

    @Test("An outer folder gives no access to another drive with the name of an inner one (ACC-3)")
    func otherDriveInsideFolder() async throws {
        let album = "\(photos)/Album"
        let system = FakeFolderSystem()
        let chooser = FakeChooser(photos, album)
        let access = makeAccess(chooser, system: system)
        let drive = Volume(name: "Card", mountPath: album, identifier: "card-1", isLocal: true)
        system.change { $0.otherVolumes[album] = drive }
        try await access.chooseFolder()
        try await access.chooseFolder()

        system.change { $0.otherVolumes[album]?.identifier = "card-2" }

        await expectCancelled(access, album)
        #expect(chooser.requests.last?.wanted?.problem == .driveNotConnected(name: "Card"))
    }

    @Test("Two drives with the same name can each have a chosen folder at the same path (ACC-5)")
    func samePathOnTwoDrives() async throws {
        let system = FakeFolderSystem()
        let chooser = FakeChooser(photos, photos)
        let access = makeAccess(chooser, system: system)
        try await access.chooseFolder()
        system.change { $0.volume.identifier = "usb-2" }
        try await access.chooseFolder()
        #expect(access.folders.map(\.path) == [photos, photos])

        guard case let .granted(location) = await access.requestAccess(toFolderAt: photos, forWriting: true) else {
            Issue.record("Expected access to the drive that is connected")
            return
        }
        #expect(path(location) == photos)
        #expect(chooser.requests.count == 2, "Nothing to ask")
    }

    @Test("An outer folder helps when only the permission for an inner one is lost")
    func unreadableInnerFolder() async throws {
        let album = "\(photos)/Album"
        try await makeAccess(FakeChooser(photos)).chooseFolder()
        let store = FolderStore(defaults: files.defaults)
        var inner = try FolderOpener(system: MacFolderSystem()).makeRecord(for: URL(filePath: album))
        inner.bookmark = Data("damaged".utf8)
        store.save(store.load() + [inner])

        guard case let .granted(location) = await makeAccess().requestAccess(toFolderAt: album, forWriting: true) else {
            Issue.record("Expected access through the outer folder")
            return
        }
        #expect(path(location) == album)
    }

    // MARK: Taking the place of a folder

    @Test("Choosing again takes the place of a lost folder, but not of an unplugged one")
    func replacing() async throws {
        let system = FakeFolderSystem()
        let music = "\(files.path)/Music"
        let access = makeAccess(FakeChooser(photos, music, music), system: system)
        let id = try await access.chooseFolder()

        system.change { [photos] in $0.otherVolumes[photos] = Volume(
            name: "Other", mountPath: "/private", identifier: "usb-2", isLocal: true
        ) }
        system.change { $0.mountPoints = [] }
        await access.refresh()
        #expect(access.folders.first?.status == .unavailable(.driveNotConnected(name: "USB")))
        let musicID = try #require(try await access.chooseFolder(replacing: id))
        #expect(access.folders.map(\.name) == ["Photos", "Music"])

        access.remove(musicID)
        try files.delete("Photos")
        await access.refresh()
        #expect(access.folders.first?.status == .unavailable(.missing))
        try await access.chooseFolder(replacing: id)
        #expect(access.folders.map(\.name) == ["Music"])
    }

    @Test("After a move to a new Mac, choosing the same folder repairs its entry")
    func newMac() async throws {
        let system = FakeFolderSystem()
        system.change { $0.volume.mountPath = "/" }
        let access = makeAccess(FakeChooser(photos, photos), system: system)
        try await access.chooseFolder()
        system.change { $0.volume.identifier = "new Mac" }
        await access.refresh()
        #expect(access.folders.first?.status == .unavailable(.replaced))

        try await access.chooseFolder()

        #expect(access.folders.map(\.status) == [.available])
    }

    // MARK: Slow drives

    @Test("A folder whose check still runs is not checked again until it ends")
    func noPiledUpChecks() async throws {
        let (access, system, id) = try await makeSlowAccess()
        let gate = try #require(system.now.gates[photos])
        defer { gate.open() }
        let before = system.now.resolved.count

        let first = Task { await access.refresh() }
        #expect(await gate.nextEvent() == .arrived)
        let second = Task {
            await access.refresh()
            gate.events.continuation.yield(.finished)
        }
        // A second check would arrive at the gate instead.
        #expect(await gate.nextEvent() == .finished)
        #expect(system.now.resolved.count == before + 1)

        gate.open()
        await first.value
        await second.value
        #expect(system.now.resolved.count == before + 2, "The change in between needs one more look")
        #expect(access.folders.first { $0.id == id }?.status == .available)
    }

    @Test("Access removed during a check is not given")
    func removedDuringCheck() async throws {
        let (access, system, id) = try await makeSlowAccess()
        let gate = try #require(system.now.gates[photos])
        system.change { $0.isStale = true }

        let opening = Task { try await access.open(id, forWriting: false) }
        #expect(await gate.nextEvent() == .arrived)
        access.remove(id)
        gate.open()

        await #expect(throws: FolderProblem.notChosen) { try await opening.value }
        #expect(access.folders.isEmpty)
        #expect(FolderStore(defaults: files.defaults).load().isEmpty)
        #expect(system.now.openScopes == 0)
    }

    @Test("An older, slower check doesn't hide what a newer one found")
    func olderCheck() async throws {
        let (access, system, id) = try await makeSlowAccess()
        let gate = try #require(system.now.gates[photos])
        system.change { $0.error = .fileNoSuchFile }
        let older = Task { try? await access.open(id, forWriting: false) }
        #expect(await gate.nextEvent() == .arrived)

        system.change {
            $0.error = nil
            $0.gates = [:]
        }
        _ = try await access.open(id, forWriting: false)
        gate.open()
        _ = await older.value

        #expect(access.folders.first?.status == .available)
    }

    @Test("A check of the old bookmark doesn't overwrite a folder chosen again meanwhile")
    func chosenAgainDuringCheck() async throws {
        let (access, system, id) = try await makeSlowAccess()
        let oldGate = try #require(system.now.gates[photos])
        let newGate = Gate()
        // A stale bookmark makes the old check want to store a renewed one.
        system.change { $0.isStale = true }
        let older = Task { try? await access.open(id, forWriting: false) }
        #expect(await oldGate.nextEvent() == .arrived)

        system.change { [photos] in
            $0.isStale = false
            $0.gates = [photos: newGate]
        }
        let choosing = Task { try await access.chooseFolder() }
        #expect(await newGate.nextEvent() == .arrived)
        let chosen = FolderStore(defaults: files.defaults).load()
        oldGate.open()
        _ = await older.value

        #expect(FolderStore(defaults: files.defaults).load() == chosen)
        #expect(access.folders.map(\.status) == [.checking])
        newGate.open()
        #expect(try await choosing.value == id)
    }

    /// Access to “Photos”, which answers again only when its gate opens. The dialog
    /// answers “Photos” once more.
    private func makeSlowAccess() async throws -> (FolderAccess, FakeFolderSystem, ChosenFolder.ID) {
        let system = FakeFolderSystem()
        let access = makeAccess(FakeChooser(photos, photos), system: system)
        let id = try #require(try await access.chooseFolder())
        system.change { [photos] in $0.gates = [photos: Gate()] }
        return (access, system, id)
    }

    private func expectCancelled(
        _ access: FolderAccess,
        _ path: String,
        sourceLocation: SourceLocation = #_sourceLocation
    ) async {
        guard case .cancelled = await access.requestAccess(toFolderAt: path, forWriting: true) else {
            Issue.record("Expected to be asked", sourceLocation: sourceLocation)
            return
        }
    }
}
