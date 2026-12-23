// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

struct LocalizationTests {
    @Test("Text is read from the catalog, not replaced by its key")
    func readsCatalog() {
        // The app's English text equals its keys, so only a separate entry can
        // show that the catalog was found.
        let text = String(localized: "catalog.lookup", table: "TestStrings", bundle: #bundle)

        #expect(text == "Found in the catalog")
    }

    @Test("One item isn't called “1 items”")
    func plurals() {
        // Other languages of the Mac have other digits.
        let english = Locale(identifier: "en_US")
        func status(_ count: Int, isReading: Bool = false) -> String {
            PaneStatus.text(shown: count, selected: 0, isReading: isReading, free: nil, format: ItemFormat(locale: english))
        }
        #expect(status(1) == "1 item" && status(2) == "2 items" && status(0) == "0 items")
        #expect(status(1, isReading: true) == "Loading… 1 item so far")
        #expect(PaneModel.Notice.unreadable(1).text(locale: english) == "1 item couldn’t be read and is missing here.")
        #expect(PaneModel.Notice.unreadable(2).text(locale: english) == "2 items couldn’t be read and are missing here.")
    }
}
