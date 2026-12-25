// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

struct ItemTests {
    @Test("Items with the same name, or one that looks the same, stay apart")
    func identity() {
        // Swift's own `==` takes the last two for the same.
        let all = items([file("a", size: 1), file("a", size: 2), file("\u{E9}"), file("e\u{301}")])
        #expect(Set(all.map(\.id)).count == 4)
        #expect(all.map(\.id.occurrence) == [0, 1, 0, 0])

        // The same name on another storage or phone is another item.
        let elsewhere = items([file("a")], in: folder("/", storage: 2)) + items([file("a")], in: folder("/", on: "tablet"))
            + items([file("a")], in: folder("/b"))
        #expect(Set(elsewhere.map(\.id) + [all[0].id]).count == 4)
        #expect(items([file("a")]).map(\.id) == [all[0].id])
    }

    @Test("Names are in the order of Finder, with folders first")
    func names() {
        let names = ["10.jpg", "2.jpg", "B", "a", "Ä", "_x"].map { file($0) } + [directory("zoo"), directory("Ant")]
        #expect(ItemSort().sorted(items(names)).map(\.entry.name) == ["Ant", "zoo", "_x", "2.jpg", "10.jpg", "a", "Ä", "B"])
        #expect(ItemSort(.name, isAscending: false).sorted(items(names)).map(\.entry.name)
            == ["zoo", "Ant", "B", "Ä", "a", "10.jpg", "2.jpg", "_x"])
    }

    @Test("Equal items keep one order, however the phone lists them")
    func ties() {
        let one = file("a", size: 5), two = file("\u{E9}", size: 5), three = file("e\u{301}", size: 5)
        for key in ItemSort.Key.allCases {
            let first = ItemSort(key).sorted(items([one, two, three])).map { Array($0.entry.name.utf8) }
            let second = ItemSort(key).sorted(items([three, two, one])).map { Array($0.entry.name.utf8) }
            #expect(first == second)
        }
    }

    @Test("Sizes and dates start with the largest and newest, and no date is the oldest")
    func sizesAndDates() {
        func date(_ year: UInt16, _ second: UInt8) -> DeviceDate {
            DeviceDate(year: year, month: 12, day: 31, hour: 23, minute: 59, second: second, utcOffsetMinutes: nil)
        }
        let all = items([
            file("none", size: .max), file("old", size: 2, modified: date(2025, 59)),
            file("new", size: 3, modified: date(2026, 1)), file("newer", size: 0, modified: date(2026, 2)),
        ])
        #expect(ItemSort(.date).sorted(all).map(\.entry.name) == ["newer", "new", "old", "none"])
        #expect(ItemSort(.size).sorted(all).map(\.entry.name) == ["none", "new", "old", "newer"])
    }

    @Test("A path leads to the folder that was clicked, and not somewhere else")
    func folders() throws {
        let all = items([directory("DCIM"), directory("a/b"), directory(".."), file("c")])
        #expect(folder("/").folder(all[0]) == folder("/DCIM"))
        #expect(all.dropFirst().allSatisfy { folder("/").folder($0) == nil })
        #expect(folder("/a/b/c").parent == folder("/a/b"))
        #expect(folder("/").parent == nil)
        #expect(folder("/a/b/c").ancestor(depth: 0) == folder("/"))
    }
}
