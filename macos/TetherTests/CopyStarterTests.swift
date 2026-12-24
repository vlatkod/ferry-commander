// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Foundation
import Testing

/// Starting copies, and the access to folders that they need.
@MainActor
@Suite(.timeLimit(.minutes(1)))
final class CopyStarterTests {
    let files: TemporaryFolder
    let photos: String
    let system = FakeFolderSystem()
    let queue = StandInQueue()
    let chooser = FakeChooser()
    let access: FolderAccess
    let transfers: TransferList
    let copies: CopyStarter

    init() throws {
        files = try TemporaryFolder()
        photos = try files.makeFolder("Photos")
        try files.makeFolder("Photos/Album")
        access = FolderAccess(store: FolderStore(defaults: files.defaults), chooser: chooser, system: system)
        transfers = TransferList { [queue] in queue }
        copies = CopyStarter(transfers: transfers, access: access, chooser: chooser)
    }

    private func open(_ first: [Transfer] = []) async throws {
        transfers.start()
        queue.send(first)
        try await waitUntil { transfers.stage == .open }
    }

    private func start(_ path: String, _ gate: FolderGate? = nil) async -> UInt64? {
        await offMain { [gate = gate ?? access.gate] in gate.start(path: path) }
    }

    // MARK: Access for the queue

    @Test("The queue gets a chosen folder and what is inside, each time until it gives it back")
    func lending() async throws {
        #expect(await start(photos) == nil)
        chooser.answers = [photos]
        let id = try #require(try await access.chooseFolder())
        #expect(await start(files.path) == nil && system.now.openScopes == 0)

        let first = try #require(await start("\(photos)/Album"))
        let second = try #require(await start(photos))
        #expect(system.now.openScopes == 2)
        // A running copy keeps its access.
        access.remove(id)
        #expect(await start(photos) == nil && system.now.openScopes == 2)
        access.gate.end(access: first)
        access.gate.end(access: first)
        #expect(system.now.openScopes == 1)
        access.gate.end(access: second)
        #expect(system.now.openScopes == 0)
    }

    @Test("After a restart, the queue has its folders before anybody has looked at them")
    func restart() async throws {
        chooser.answers = [photos]
        try await access.chooseFolder()
        let restarted = FolderAccess(store: FolderStore(defaults: files.defaults), chooser: chooser, system: system)
        #expect(await start(photos, restarted.gate) != nil)
    }

    @Test("The queue gets nothing that isn't the folder it was: another drive, a link, or a folder in its place")
    func impostors() async throws {
        chooser.answers = [files.path, photos]
        try await access.chooseFolder()
        try await access.chooseFolder()
        // The folder further out must not give access to what is now in this place.
        try files.move("Photos", to: "Old")
        try files.makeFolder("Photos")
        #expect(await start(photos) == nil)

        try files.makeFolder("Outside")
        try files.makeLink("link", to: "\(files.path)/Outside")
        #expect(await start("\(files.path)/link") == nil)
        #expect(await start("\(files.path)/Outside") != nil)

        system.change { $0.volume.identifier = "another drive" }
        #expect(await start("\(files.path)/Outside") == nil)
    }

    // MARK: To the Mac

    @Test("Copying to the Mac asks for a folder, and only “Move” deletes originals")
    func toMac() async throws {
        try await open()
        let place = folder("/DCIM")
        let all = items([file("a", size: 5), directory("b")], in: place)
        await copies.copyToMac(all, from: place, moves: false)
        #expect(queue.added.isEmpty && copies.problem == nil)

        chooser.answers = [photos, photos]
        await copies.copyToMac(all, from: place, moves: false)
        await copies.copyToMac(all, from: place, moves: true)
        #expect(queue.added.map(\.moves) == [false, true])
        guard case .toMac(let original, .file(size: 5), nil, photos) = queue.added[0].items[0] else {
            Issue.record("something else was added")
            return
        }
        #expect(original.components() == ["DCIM", "a"] && queue.added[0].items.count == 2)
    }

    @Test("If nothing was copied, the user hears why")
    func problems() async throws {
        try await open()
        chooser.answers = [photos]
        queue.addError = .NotSaved
        await copies.copyToMac(items([file("a")]), from: folder("/"), moves: false)
        #expect(copies.problem?.text.contains("space") == true)
    }

    // MARK: To the phone

    @Test("Dropped files are copied and never moved, once Tether may use their folder")
    func toPhone() async throws {
        try await open()
        let urls = ["\(photos)/x.jpg", "\(photos)/Album"].map { URL(filePath: $0) }
        // The dialog opens in the folder of the files, once for both.
        chooser.answers = [photos]
        await copies.copy(urls, into: folder("/Download"))
        #expect(chooser.requests.map(\.wanted?.path) == [photos])
        let added = try #require(queue.added.first)
        #expect(!added.moves && added.items.count == 2)
        guard case .toDevice("\(photos)/x.jpg", let target) = added.items[0] else {
            Issue.record("something else was added")
            return
        }
        #expect(target.components() == ["Download"])

        await copies.copy(urls, into: folder("/"))
        #expect(chooser.requests.count == 1 && queue.added.count == 2)
    }

    @Test("Another folder than that of the files isn't used instead")
    func otherFolder() async throws {
        try await open()
        chooser.answers = [try files.makeFolder("Other")]
        await copies.copy([URL(filePath: "\(photos)/x.jpg")], into: folder("/"))
        #expect(queue.added.isEmpty && copies.problem?.text.contains("Photos") == true)
    }

    @Test("Once the folder can be used again, everything that waited for it goes on")
    func chooseAgain() async throws {
        try await open([
            transfer(1, .failed, macFolder: photos, error: .noAccess),
            transfer(2, .failed, macFolder: photos, error: .noAccess),
            transfer(3, .failed, macFolder: photos, error: .full),
            transfer(4, .failed, macFolder: "/elsewhere", error: .noAccess),
        ])
        let item = try #require(transfers.items.last)
        #expect(item.transfer.needsFolder)
        await copies.chooseFolder(for: item)
        #expect(queue.calls.isEmpty)
        chooser.answers = [photos]
        await copies.chooseFolder(for: item)
        #expect(queue.calls == [.retry([2, 1])])
    }

    // MARK: To the Finder

    /// Drags a file, and lets `transfer` say what became of it.
    private func drag(_ state: TransferState, writes: [String]) async throws -> Result<Void, any Error> {
        let place = URL(filePath: "\(files.path)/dropped-\(UUID().uuidString)")
        let item = items([file("a.jpg")])[0]
        let dragging = Task { try await copies.deliver(item, from: folder("/"), to: place) }
        try await waitUntil { !queue.added.isEmpty }
        guard case .toMac(_, _, _, let staging) = queue.added[0].items[0] else { throw CancellationError() }
        #expect(FolderGate.isOwn(staging) && !queue.added[0].moves)
        #expect(await start(staging) != nil)
        for name in writes { try Data(name.utf8).write(to: URL(filePath: "\(staging)/\(name)")) }
        queue.send([transfer(1, .running, macFolder: staging)])
        try await waitUntil { transfers.items.first?.transfer.state == .running }
        #expect(!FileManager.default.fileExists(atPath: place.path(percentEncoded: false)))
        queue.send([transfer(1, state, macFolder: staging)])
        let result = await dragging.result
        if case .success = result { #expect(try Data(contentsOf: place) == Data("a.jpg".utf8)) }
        try await waitUntil { !FileManager.default.fileExists(atPath: staging) }
        return result
    }

    @Test("A file that was dragged out arrives only when its copy is checked")
    func promise() async throws {
        try await open()
        _ = try await drag(.done, writes: ["a.jpg"]).get()
    }

    @Test("The Finder hears that a dragged file was canceled, or couldn't be copied")
    func brokenPromise() async throws {
        try await open()
        let result = try await drag(.canceled, writes: ["a.jpg"])
        #expect(throws: CocoaError(.userCancelled)) { try result.get() }
    }

    @Test("An unfinished copy of a dragged file isn't delivered")
    func unfinishedPromise() async throws {
        try await open()
        let result = try await drag(.failed, writes: [".tether-part"])
        #expect(throws: CocoaError(.fileReadUnknown)) { try result.get() }
    }

    @Test("What was dragged before the app quit is canceled, and never tried again")
    func abandoned() async throws {
        let own = "\(FolderGate.ownFolder)/x"
        try await open([transfer(1, .running, macFolder: own), transfer(2, .failed, macFolder: own), transfer(3)])
        #expect(queue.calls == [.cancel([1]), .clear([2])])
        #expect(transfers.items.allSatisfy { !$0.transfer.canRetry })
    }
}
