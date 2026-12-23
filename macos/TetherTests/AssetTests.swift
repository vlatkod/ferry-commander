// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Testing

struct AssetTests {
    @Test("macOS can recolour the menu bar symbol")
    func menuBarSymbolIsTemplate() {
        let symbol = NSImage(resource: .menuBarSymbol)

        #expect(symbol.isTemplate)
        #expect(symbol.size == CGSize(width: 21, height: 18))
    }
}
