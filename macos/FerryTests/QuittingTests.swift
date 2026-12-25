// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct QuittingTests {
    /// Waits like a phone that doesn't answer, until the user gives up.
    private static let never: @Sendable () async throws -> Void = { try await Task.sleep(for: .seconds(3600)) }

    @Test("The app quits once the phones are done, without a question")
    func waits() async throws {
        let (done, finish) = AsyncStream<Void>.makeStream()
        let quitting = Quitting(shutDown: { for await _ in done {} }, patience: Self.never)
        var isOver = false
        quitting.begin { isOver = true }
        for _ in 0..<50 { await Task.yield() }
        #expect(!isOver && quitting.stage == .finishing)
        finish.finish()
        try await waitUntil { isOver }
        #expect(quitting.stage == .over)
    }

    @Test("After a while the user can quit anyway, and there is no way back")
    func quitAnyway() async throws {
        let quitting = Quitting(shutDown: Self.never, patience: {})
        var asked = 0, over = 0
        quitting.onTakesLong = { asked += 1 }
        quitting.begin { over += 1 }
        try await waitUntil { quitting.stage == .takesLong }
        #expect(asked == 1 && over == 0)
        quitting.quitAnyway()
        quitting.quitAnyway()
        quitting.begin { over += 1 }
        #expect(over == 1 && quitting.stage == .over)
    }

    @Test("The message has one button, and Return doesn't press it")
    func alert() {
        var isPressed = false
        let alert = QuitAlert { isPressed = true }
        #expect(alert.alert.buttons.count == 1 && alert.alert.buttons[0].keyEquivalent.isEmpty)
        alert.alert.buttons[0].performClick(nil)
        #expect(isPressed)
    }
}
