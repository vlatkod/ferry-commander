// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// Problems that are only drawn, for people who use VoiceOver (A11Y-2). Each is said once: a
/// folder is read again and again, and what was wrong with it is no news then.
@MainActor
final class SpokenProblems {
    enum State: Equatable {
        /// The folder is being read, or something else tells what is wrong.
        case undecided
        case fine
        case problem(String)
    }

    struct Pane: Equatable {
        let side: PaneSide
        let place: FolderPlace?
        /// Goes up when the user tries again, and wants to know what came of it.
        let attempts: Int
        let state: State
        let isActive: Bool
    }

    struct Now: Equatable {
        var panes: [Pane] = []
        /// About the whole app.
        var others: [String] = []
        /// Not problems yet. Each is said only once while the app runs.
        var hints: [String] = []
    }

    private struct Said: Equatable {
        let place: FolderPlace?
        let attempts: Int
        let text: String
    }

    private var said: [PaneSide: Said] = [:]
    private var others: [String] = []
    private var hints: Set<String> = []

    /// What there is to say now.
    func news(_ now: Now) -> [String] {
        var texts = now.others.filter { !others.contains($0) }
        others = now.others
        texts += now.hints.filter { hints.insert($0).inserted }
        for pane in now.panes {
            switch pane.state {
            case .undecided: break
            case .fine: said[pane.side] = nil
            case .problem(let text):
                let new = Said(place: pane.place, attempts: pane.attempts, text: text)
                guard said[pane.side] != new else { continue }
                said[pane.side] = new
                let name = PaneStatus.name(isFirst: pane.side == .leading, isActive: false)
                texts.append(pane.isActive ? text : "\(name): \(text)")
            }
        }
        return texts
    }
}
