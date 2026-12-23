// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct FolderContentsTests {
    private let core = StandInCore()
    private let place = folder("/DCIM")

    private func contents() -> FolderContents {
        FolderContents(folder: place, core: core, sort: ItemSort(), filter: ItemFilter())
    }

    private func names(_ contents: FolderContents) -> [String] {
        contents.shown.map(\.entry.name)
    }

    @Test("Items appear page by page, and the folder is complete only after the last one")
    func pages() async throws {
        core.set(place, .init(pages: [[file("b")], [file("a")]], unreadable: 2, isHeld: true))
        let contents = contents()
        contents.read()
        core.deliver(place)
        try await waitUntil { names(contents) == ["b"] }
        #expect(contents.reading == .underway && !contents.isSettled)
        core.deliver(place)
        try await waitUntil { names(contents) == ["a", "b"] }
        #expect(contents.reading == .underway)
        core.deliver(place)
        try await waitUntil { contents.isSettled }
        #expect(contents.reading == .complete && contents.unreadable == 2)
    }

    @Test("What was read before an interruption stays, but isn't called complete")
    func interrupted() async throws {
        core.set(place, .init(pages: [[file("a")]], error: .Disconnected))
        let contents = contents()
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.reading == .failed(.Disconnected) && names(contents) == ["a"])
    }

    @Test("A folder that can't be opened any more shows nothing old")
    func gone() async throws {
        core.set(place, ["a"])
        let contents = contents()
        contents.read()
        try await waitUntil { contents.isSettled }
        core.set(place, .init(pages: [], error: .NotFound))
        contents.read()
        try await waitUntil { contents.reading == .failed(.NotFound) }
        #expect(contents.shown.isEmpty)
    }

    @Test("A refresh keeps the list and the selection until the new list is complete")
    func refresh() async throws {
        core.set(place, ["a", "b", "c"])
        let contents = contents()
        contents.read()
        try await waitUntil { contents.isSettled }
        contents.select(Set(contents.shown.filter { $0.entry.name != "c" }.map(\.id)))

        core.set(place, .init(pages: [[file("0"), file("1"), file("2"), file("b", size: 9)]], isHeld: true))
        contents.read()
        core.deliver(place)
        // The page has arrived when the reader asks for the next one.
        for _ in 0..<50 { await Task.yield() }
        #expect(names(contents) == ["a", "b", "c"])
        core.deliver(place)
        try await waitUntil { contents.isSettled }
        #expect(names(contents) == ["0", "1", "2", "b"])
        #expect(contents.selectedItems.map(\.entry.name) == ["b"])
    }

    @Test("A selected item isn't mixed up with another one of the same name")
    func sameNames() async throws {
        core.set(place, .init(pages: [[file("a", size: 1), file("a", size: 2)]]))
        let contents = contents()
        // Not the order of the phone.
        contents.sort = ItemSort(.size)
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(sizes(contents.shown) == [2, 1])
        for size in [UInt64(1), 2] {
            contents.select(Set(contents.shown.filter { $0.entry.kind == .file(size: size) }.map(\.id)))
            contents.read()
            try await waitUntil { contents.isSettled }
            #expect(sizes(contents.selectedItems) == [size])
        }

        // They changed places, so each now has the number of the other.
        core.set(place, .init(pages: [[file("a", size: 2), file("a", size: 1)]]))
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.selection.isEmpty)
        contents.select([contents.shown[0].id])

        // The first one was deleted, so the other one now has its number.
        core.set(place, .init(pages: [[file("a", size: 2)]]))
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.shown.count == 1 && contents.selection.isEmpty)
    }

    private func sizes(_ items: [PhoneItem]) -> [UInt64] {
        items.map { if case .file(let size) = $0.entry.kind { size } else { 0 } }
    }

    @Test("What was selected in an interrupted list isn't mixed up later", arguments: [
        ([file("a", size: 2), file("a", size: 1)], false),
        ([file("a", size: 2)], false),
        ([directory("a")], false),
        ([file("0"), file("a", size: 1)], true),
    ])
    func selectionAfterInterruption(next: [FolderEntry], isKept: Bool) async throws {
        core.set(place, .init(pages: [[file("a", size: 1)]], error: .Disconnected))
        let contents = contents()
        contents.read()
        try await waitUntil { contents.isSettled }
        contents.select([contents.shown[0].id])

        core.set(place, .init(pages: [next], isHeld: true))
        contents.read()
        let revision = contents.revision
        core.deliver(place)
        try await waitUntil { contents.revision > revision }
        // It isn't known yet whether another "a" follows.
        #expect(contents.selectedItems.isEmpty)
        core.deliver(place)
        try await waitUntil { contents.isSettled }
        #expect(sizes(contents.selectedItems) == (isKept ? [1] : []))
    }

    @Test("A newer selection replaces one that still waits")
    func newerSelection() async throws {
        core.set(place, .init(pages: [[file("a")]], error: .Disconnected))
        let contents = contents()
        contents.read()
        try await waitUntil { contents.isSettled }
        contents.select([contents.shown[0].id])

        core.set(place, .init(pages: [[file("a"), file("b")]], isHeld: true))
        contents.read()
        core.deliver(place)
        try await waitUntil { contents.shown.count == 2 }
        contents.select([contents.shown[1].id])
        core.deliver(place)
        try await waitUntil { contents.isSettled }
        #expect(contents.selectedItems.map(\.entry.name) == ["b"])
    }

    @Test("A selection made while a folder is read stays when more items arrive")
    func selectionWhileReading() async throws {
        core.set(place, .init(pages: [[file("a", size: 1)], [file("a", size: 2)]], isHeld: true))
        let contents = contents()
        contents.read()
        core.deliver(place)
        try await waitUntil { contents.shown.count == 1 }
        contents.select([contents.shown[0].id])
        core.deliver(place)
        core.deliver(place)
        try await waitUntil { contents.isSettled }
        #expect(contents.shown.count == 2 && sizes(contents.selectedItems) == [1])
    }

    @Test("An old reading that fails late has no say any more")
    func lateFailure() async throws {
        core.set(place, .init(pages: [], error: .NotFound, isHeld: true, ignoresCancellation: true))
        let contents = contents()
        var ends = 0
        contents.onEnd = { _ in ends += 1 }
        contents.read()
        try await waitUntil { core.reads.count == 1 }
        core.set(place, .init(pages: [[file("b")]], isHeld: true))
        contents.read()
        try await waitUntil { core.reads.count == 2 && core.errors == 1 }
        for _ in 0..<50 { await Task.yield() }
        #expect(contents.reading == .underway && ends == 0)
        core.deliver(place)
        core.deliver(place)
        try await waitUntil { contents.isSettled }
        #expect(names(contents) == ["b"] && contents.reading == .complete)
    }

    @Test("Sorting that was underway can't bring back items that were dropped")
    func droppedWhileSorting() async throws {
        core.set(place, ["a"])
        let (begun, begin) = AsyncStream<Void>.makeStream()
        let (allowed, allow) = AsyncStream<Void>.makeStream()
        let contents = FolderContents(folder: place, core: core, sort: ItemSort(), filter: ItemFilter()) {
            begin.yield()
            var permits = allowed.makeAsyncIterator()
            _ = await permits.next()
            return await Arrangement.make($0, sort: $1, filter: $2)
        }
        contents.read()
        var jobs = begun.makeAsyncIterator()
        _ = await jobs.next()
        try await waitUntil { contents.reading == .complete }
        contents.forget(keepingPlace: true)
        allow.yield()
        // The next one begins after the result of the first one arrived.
        _ = await jobs.next()
        #expect(contents.shown.isEmpty)
        allow.finish()
    }

    @Test("Searching and hidden files only change what is shown")
    func filter() async throws {
        core.set(place, ["Été.jpg", "b.JPG", "c.txt", ".hidden.jpg"])
        let contents = contents()
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(names(contents) == ["b.JPG", "c.txt", "Été.jpg"] && contents.hiddenCount == 1)
        contents.select(Set(contents.shown.map(\.id)))

        contents.filter.query = "ete"
        try await waitUntil { names(contents) == ["Été.jpg"] }
        // Nothing may happen to items that can't be seen.
        #expect(contents.selectedItems.map(\.entry.name) == ["Été.jpg"])
        contents.filter = ItemFilter(showsHidden: true, query: "jpg")
        try await waitUntil { contents.shown.count == 3 }
        contents.filter = ItemFilter()
        try await waitUntil { contents.shown.count == 3 && contents.hiddenCount == 1 }
        #expect(contents.selectedItems.count == 3)
        #expect(core.reads.count == 1)
    }

    @Test("Stopping cancels the reading, and dropping leaves nothing behind")
    func stops() async throws {
        core.set(place, .init(pages: [[file("a")], [file("b")]], isHeld: true))
        let contents = contents()
        contents.read()
        core.deliver(place)
        try await waitUntil { contents.shown.count == 1 }
        contents.stop()
        try await waitUntil { core.cancelled == [place] }
        #expect(contents.reading == .notRead)

        contents.select(Set(contents.shown.map(\.id)))
        contents.filter.query = "a"
        contents.forget(keepingPlace: true)
        #expect(contents.shown.isEmpty && contents.selectedItems.isEmpty)
        // The sorting that was underway must not bring the items back.
        for _ in 0..<50 { await Task.yield() }
        try await waitUntil { contents.revision > 1 }
        #expect(contents.shown.isEmpty)

        core.set(place, ["a", "b"])
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.selectedItems.map(\.entry.name) == ["a"])
    }

    @Test("10,000 files arrive completely and in order, without a sorting for every page")
    func large() async throws {
        let all = cameraItems(10_000).map(\.entry)
        let pages = stride(from: 0, to: all.count, by: 200).map { Array(all[$0..<$0 + 200]) }
        core.set(place, .init(pages: pages))
        let contents = contents()
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.shown.map(\.entry) == ItemSort().sorted(items(all)).map(\.entry))
        #expect(contents.rows.count == all.count)
        #expect(contents.revision < pages.count)
    }
}
