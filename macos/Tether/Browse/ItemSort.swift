// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// The order of a file list. Folders always come first, as in the prototype and as Finder
/// can do.
struct ItemSort: Equatable, Sendable {
    enum Key: String, CaseIterable, Sendable {
        case name, date, size, kind

        /// The newest and the largest are what people look for.
        var startsAscending: Bool { self == .name || self == .kind }
    }

    var key = Key.name
    var isAscending = true

    init(_ key: Key = .name, isAscending: Bool? = nil) {
        self.key = key
        self.isAscending = isAscending ?? key.startsAscending
    }

    func sorted(_ items: [PhoneItem]) -> [PhoneItem] {
        items.sorted(by: isBefore)
    }

    func isBefore(_ one: PhoneItem, _ other: PhoneItem) -> Bool {
        if one.isFolder != other.isFolder { return one.isFolder }
        let order = switch key {
        case .name: ComparisonResult.orderedSame
        case .date: Self.compare(Self.moment(one), Self.moment(other))
        case .size: Self.compare(Self.size(one), Self.size(other))
        case .kind: one.kind == other.kind ? .orderedSame : one.kind.name.localizedStandardCompare(other.kind.name)
        }
        if order != .orderedSame { return (order == .orderedAscending) == isAscending }

        // What is equal stays in the order of names, whatever the direction.
        let isUp = key != .name || isAscending
        // The same as in Finder: “2.jpg” comes before “10.jpg”.
        let names = one.entry.name.localizedStandardCompare(other.entry.name)
        if names != .orderedSame { return (names == .orderedAscending) == isUp }
        // Different names can count as equal. Without this, they could change places.
        if one.id.name != other.id.name {
            return one.entry.name.utf8.lexicographicallyPrecedes(other.entry.name.utf8) == isUp
        }
        return one.id.occurrence < other.id.occurrence
    }

    private static func compare<Value: Comparable>(_ one: Value, _ other: Value) -> ComparisonResult {
        one < other ? .orderedAscending : one > other ? .orderedDescending : .orderedSame
    }

    /// The parts of the date in one number. No date counts as the oldest.
    private static func moment(_ item: PhoneItem) -> UInt64 {
        guard let date = item.entry.modified else { return 0 }
        return [UInt64(date.month), UInt64(date.day), UInt64(date.hour), UInt64(date.minute), UInt64(date.second)]
            .reduce(UInt64(date.year) + 1) { $0 << 8 | $1 }
    }

    private static func size(_ item: PhoneItem) -> UInt64 {
        if case .file(let size) = item.entry.kind { size } else { 0 }
    }
}

/// Which items of a folder are shown.
struct ItemFilter: Equatable, Sendable {
    /// Names that start with a dot.
    var showsHidden = false
    var query = ""

    func matches(_ item: PhoneItem) -> Bool {
        (showsHidden || !item.isHidden) && (query.isEmpty || item.entry.name.localizedStandardContains(query))
    }
}

/// Sorts and filters away from the main thread: with 10,000 files, that could be felt.
struct Arrangement: Sendable {
    /// All items in the order of `sort`. Typing in the search field needs no new sorting.
    var sorted: [PhoneItem]
    var shown: [PhoneItem]
    var rows: [ItemID: Int]
    /// Items that are left out only because their names start with a dot.
    var hiddenCount: Int

    @concurrent
    static func make(_ items: [PhoneItem], sort: ItemSort?, filter: ItemFilter) async -> Arrangement {
        let sorted = sort?.sorted(items) ?? items
        let shown = sorted.filter(filter.matches)
        var rows: [ItemID: Int] = [:]
        rows.reserveCapacity(shown.count)
        for (row, item) in shown.enumerated() { rows[item.id] = row }
        return Arrangement(
            sorted: sorted, shown: shown, rows: rows,
            hiddenCount: filter.showsHidden ? 0 : sorted.count { $0.isHidden }
        )
    }
}
