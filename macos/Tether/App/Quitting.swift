// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// Quits without cutting off what a phone is doing: stopping in the middle could leave a
/// change half done, or the phone unable to answer.
///
/// This runs on the main thread, but not as part of a `Task` there. AppKit waits for the
/// answer in a run loop of its own. If quitting was asked for by a task, no other task of
/// the main actor gets a turn until then, and the app would wait for ever.
@MainActor
@Observable
final class Quitting {
    enum Stage {
        case notAsked
        /// Usually over at once, so nothing is said.
        case finishing
        /// The user can give up the wait.
        case takesLong
        /// The app may quit. There is no way back, because nothing works any more.
        case over
    }

    private(set) var stage = Stage.notAsked

    @ObservationIgnored private let shutDown: @Sendable () async throws -> Void
    @ObservationIgnored private let patience: @Sendable () async throws -> Void
    @ObservationIgnored private var onOver: (@MainActor () -> Void)?
    @ObservationIgnored private var tasks: [Task<Void, Never>] = []

    /// `patience` returns when it is time to offer “Quit Anyway”.
    init(
        shutDown: @escaping @Sendable () async throws -> Void,
        patience: @escaping @Sendable () async throws -> Void = { try await Task.sleep(for: .seconds(3)) }
    ) {
        self.shutDown = shutDown
        self.patience = patience
    }

    /// Lets nothing new begin, and calls `onOver` once the app may quit.
    func begin(onOver: @escaping @MainActor () -> Void) {
        guard stage == .notAsked else { return }
        stage = .finishing
        self.onOver = onOver
        tasks = [
            Task.detached { [shutDown, weak self] in
                // It only throws if the user gives up.
                try? await shutDown()
                Self.onMainThread { self?.finish() }
            },
            Task.detached { [patience, weak self] in
                guard (try? await patience()) != nil else { return }
                Self.onMainThread {
                    guard let self, self.stage == .finishing else { return }
                    self.stage = .takesLong
                    self.onTakesLong?()
                }
            },
        ]
    }

    /// Called when `stage` becomes `.takesLong`.
    @ObservationIgnored var onTakesLong: (@MainActor () -> Void)?

    func quitAnyway() {
        finish()
    }

    private func finish() {
        guard stage == .finishing || stage == .takesLong else { return }
        stage = .over
        tasks.forEach { $0.cancel() }
        onOver?()
        onOver = nil
    }

    private nonisolated static func onMainThread(_ action: @escaping @MainActor @Sendable () -> Void) {
        RunLoop.main.perform(inModes: [.common, .modalPanel]) {
            MainActor.assumeIsolated(action)
        }
    }
}
