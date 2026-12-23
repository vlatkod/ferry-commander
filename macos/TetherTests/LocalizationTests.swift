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
}
