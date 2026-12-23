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
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.shown.count == 2)
        contents.select([contents.shown[0].id])
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.selection.count == 1)

        // The first one was deleted, so the other one now has its number.
        core.set(place, .init(pages: [[file("a", size: 2)]]))
        contents.read()
        try await waitUntil { contents.isSettled }
        #expect(contents.shown.count == 1 && contents.selection.isEmpty)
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
        #expect(contents.shown.isEmpty && contents.selectedItems.isEmpty && contents.selection.count == 1)
        // The sorting that was underway must not bring the items back.
        for _ in 0..<50 { await Task.yield() }
        try await waitUntil { contents.revision > 1 }
        #expect(contents.shown.isEmpty)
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
