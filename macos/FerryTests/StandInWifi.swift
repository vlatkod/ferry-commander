// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os

/// Stands in for the network: no test listens or announces anything.
final class StandInWifi: WifiCore {
    struct State {
        /// Everything that was asked for, in order, such as “open code” or “answer 1 true”.
        var calls: [String] = []
        var attempt: UInt64 = 0
        var openError: (any Error)?
        /// Told before `open` returns.
        var early: PairingNews?
        var canSave = true
        var phones: [SavedPhone] = []
    }

    let state = OSAllocatedUnfairLock(initialState: State())
    let whileStartingOver = OSAllocatedUnfairLock<(@Sendable () async -> Void)?>(initialState: nil)
    let whenShutDown = OSAllocatedUnfairLock<(@Sendable () -> Void)?>(initialState: nil)
    let events: AsyncStream<WifiEvent>
    let tell: AsyncStream<WifiEvent>.Continuation

    init(_ phones: [SavedPhone] = []) {
        let (events, tell) = AsyncStream.makeStream(of: WifiEvent.self)
        (self.events, self.tell) = (events, tell)
        state.withLock { $0.phones = phones }
    }

    var calls: [String] { state.withLock { $0.calls } }
    private func note(_ call: String) { state.withLock { $0.calls.append(call) } }
    func send(_ news: PairingNews, of attempt: UInt64) { tell.yield(.news(attempt: attempt, news)) }

    func start() {
        note("start")
        tell.yield(.phones(state.withLock { $0.phones }))
    }

    func open(withCode: Bool, then: @escaping @Sendable (Result<PairingOffer, any Error>) -> Void) {
        note(withCode ? "open code" : "open address")
        let (attempt, error, early) = state.withLock { state in
            state.attempt += 1
            defer { state.early = nil }
            return (state.attempt, state.openError, state.early)
        }
        if let error { return then(.failure(error)) }
        if let early { send(early, of: attempt) }
        let offer = PairingOffer(
            attempt: attempt, code: withCode ? standInCode() : nil, addresses: ["192.168.1.20:50123"], seconds: 120
        )
        DispatchQueue.global().asyncAfter(deadline: .now() + (early == nil ? 0 : 0.05)) { then(.success(offer)) }
    }

    func close() { note("close") }
    func answer(attempt: UInt64, isAllowed: Bool) { note("answer \(attempt) \(isAllowed)") }

    func remove(_ number: Data) async -> Bool {
        note("remove")
        let (phones, canSave) = state.withLock { state in
            state.phones.removeAll { $0.number == number }
            return (state.phones, state.canSave)
        }
        tell.yield(.phones(phones))
        return canSave
    }

    func startOver() async -> Bool {
        note("start over")
        await whileStartingOver.withLock { $0 }?()
        return state.withLock { state in
            state.openError = nil
            return state.canSave
        }
    }

    func rest() { note("rest") }

    func shutDown() async {
        note("shut down")
        whenShutDown.withLock { $0 }?()
    }
}

func savedPhone(_ number: UInt8, name: String? = "Pixel 9 Pro") -> SavedPhone {
    SavedPhone(
        number: Data(repeating: number, count: 16), fingerprint: Data(repeating: number, count: 32), name: name,
        added: Date(timeIntervalSince1970: 1_800_000_000)
    )
}
