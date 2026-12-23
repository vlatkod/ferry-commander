// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

@MainActor
struct WaitingViewTests {
    @Test("Long text wraps and still fits in the smallest window")
    func longTextWrapsAndFits() {
        // Half of the smallest window's width stands in for longer translations.
        let wrapped = height(atWidth: 320)

        #expect(wrapped > height(atWidth: 640))
        #expect(wrapped <= 480)
    }

    /// The least height the screen accepts.
    private func height(atWidth width: CGFloat) -> CGFloat {
        NSHostingController(rootView: WaitingView())
            .sizeThatFits(in: CGSize(width: width, height: 0))
            .height
    }
}
