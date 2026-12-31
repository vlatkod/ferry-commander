// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// Sizes and dates of files, in the user's format.
struct ItemFormat: Sendable {
    var locale = Locale.autoupdatingCurrent
    var calendar = Calendar.autoupdatingCurrent

    /// Shown where there is no size or date.
    static let nothing = "—"

    func bytes(_ count: UInt64) -> String {
        Int64(clamping: count).formatted(.byteCount(style: .file).locale(locale))
    }

    func size(_ kind: EntryKind) -> String {
        switch kind {
        case .folder: Self.nothing
        case .file(let size): bytes(size)
        }
    }

    /// The date as the phone gives it. It doesn't say in which time zone, so nothing is
    /// converted, and “today” would be a guess.
    func date(_ date: DeviceDate?) -> String {
        guard let date, let moment = Self.moment(date) else { return Self.nothing }
        var style = Date.FormatStyle(date: .abbreviated, time: .shortened, locale: locale, calendar: calendar)
        style.timeZone = .gmt
        return moment.formatted(style)
    }

    /// Only the day of such a date.
    func day(_ date: DeviceDate) -> String? {
        var style = Date.FormatStyle(date: .long, time: .omitted, locale: locale, calendar: calendar)
        style.timeZone = .gmt
        return Self.moment(date)?.formatted(style)
    }

    /// Any time zone does, as long as reading and writing use the same one. GMT has no
    /// hour that is skipped in spring.
    private static let gregorian: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .gmt
        return calendar
    }()

    private static func moment(_ date: DeviceDate) -> Date? {
        let parts = DateComponents(
            calendar: gregorian,
            year: Int(date.year), month: Int(date.month), day: Int(date.day),
            hour: Int(date.hour), minute: Int(date.minute), second: Int(date.second)
        )
        // Foundation would turn 31 February into a day in March.
        return parts.isValidDate ? parts.date : nil
    }
}
