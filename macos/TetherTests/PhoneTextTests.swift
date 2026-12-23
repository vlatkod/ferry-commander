// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

struct PhoneTextTests {
    @Test("Dangerous characters in names become visible", arguments: [
        ("line\nbreak\r", "line␊break␍"),
        ("a\u{1B}[2Jb\u{7F}", "a␛[2Jb␡"),
        ("photo\u{202E}gpj.exe", "photo\u{FFFD}gpj.exe"),
        ("\u{2066}a\u{2069}\u{2028}b\u{85}", "\u{FFFD}a\u{FFFD}\u{FFFD}b\u{FFFD}"),
        ("a\u{200B}b.txt", "a\u{FFFD}b.txt"),
        ("\u{FEFF}a\u{200E}\u{200F}\u{61C}\u{2060}", "\u{FFFD}a\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}"),
        ("", "␣"), ("  ", "␣␣"), ("\u{200B}", "␣"),
    ])
    func dangerous(name: String, shown: String) {
        #expect(Array(SafeText.shown(name).utf8) == Array(shown.utf8))
    }

    @Test("Ordinary names stay as they are", arguments: [
        "Vienna–Munich.pdf", "写真 😀", "صور", "👨‍👩‍👧.jpg", "می\u{200C}خواهم", "e\u{301}", "\u{E9}", " a ",
    ])
    func ordinary(name: String) {
        #expect(Array(SafeText.shown(name).utf8) == Array(name.utf8))
    }

    @Test("A name in a sentence can't change the direction of the rest")
    func quoted() {
        // The only isolation left is the one around the name.
        #expect(SafeText.quoted("\u{2069}\u{202E}a") == "\u{2068}\u{FFFD}\u{FFFD}a\u{2069}")
    }

    @Test("Dates are shown as the phone gives them, whatever time zone the Mac is in")
    func dates() {
        var format = ItemFormat(locale: Locale(identifier: "en_GB"))
        format.calendar.timeZone = TimeZone(identifier: "Asia/Tokyo")!
        func date(_ month: UInt8, _ day: UInt8, offset: Int16? = nil) -> DeviceDate {
            DeviceDate(year: 2026, month: month, day: day, hour: 2, minute: 30, second: 0, utcOffsetMinutes: offset)
        }
        // This time doesn't exist in Berlin on that day.
        #expect(format.date(date(3, 29)).contains("29 Mar 2026") && format.date(date(3, 29)).contains("2:30"))
        #expect(format.date(date(3, 29, offset: 540)) == format.date(date(3, 29)))
        #expect(format.date(date(2, 31)) == ItemFormat.nothing)
        #expect(format.date(nil) == ItemFormat.nothing)
    }

    @Test("Sizes use the user's format and can't overflow")
    func sizes() {
        let format = ItemFormat(locale: Locale(identifier: "de_DE"))
        #expect(format.size(.file(size: 1_500_000)).hasPrefix("1,5"))
        #expect(format.size(.folder) == ItemFormat.nothing)
        #expect(!format.bytes(.max).isEmpty)
    }

    @Test("The kind goes by a plausible ending only")
    func kinds() {
        #expect(ItemKind.of(file("a.jpg")).type == .jpeg)
        #expect(ItemKind.of(file("A.JPG")) == ItemKind.of(file("b.jpg")))
        #expect(ItemKind.of(directory("a.jpg")) == .folder)
        #expect(ItemKind.of(file("app.apk")).name == "Android package")
        for name in ["file", ".jpg", "a.", "a.jp\u{202E}g", "a.jpg\u{301}", "a.zzqqxx", "a.jpg/b"] {
            #expect(ItemKind.of(file(name)).name == "File", "\(name.debugDescription)")
        }
    }
}
