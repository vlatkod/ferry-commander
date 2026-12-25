// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// What the user has chosen, here or in the settings. Remembered, and the same for all panes,
/// except for the order: that is only where a new pane starts.
@MainActor
@Observable
final class BrowsePreferences {
    enum ViewMode: String, Sendable {
        case list, icons
    }

    enum Appearance: String, CaseIterable, Sendable {
        case system, light, dark
    }

    /// What to do about names that are taken.
    enum OnTaken: String, CaseIterable, Sendable {
        case ask, keepBoth, skip, replace

        /// `nil` asks.
        var answer: Answer? {
            switch self {
            case .ask: nil
            case .keepBoth: .keepBoth
            case .skip: .skip
            case .replace: .replace
            }
        }
    }

    var appearance: Appearance {
        didSet {
            defaults.set(appearance.rawValue, forKey: "appearance")
            onAppearance?(appearance)
        }
    }
    var onTaken: OnTaken { didSet { defaults.set(onTaken.rawValue, forKey: "onTaken") } }
    var hasSeenWelcome: Bool { didSet { defaults.set(hasSeenWelcome, forKey: "hasSeenWelcome") } }

    var viewMode: ViewMode { didSet { defaults.set(viewMode.rawValue, forKey: "viewMode") } }
    var showsHidden: Bool {
        didSet {
            defaults.set(showsHidden, forKey: "showsHiddenFiles")
            onChange?()
        }
    }
    var showsTwoPanes: Bool { didSet { defaults.set(showsTwoPanes, forKey: "showsTwoPanes") } }
    var showsInspector: Bool { didSet { defaults.set(showsInspector, forKey: "showsInspector") } }
    var sort: ItemSort {
        didSet {
            defaults.set(sort.key.rawValue, forKey: "sortKey")
            defaults.set(sort.isAscending, forKey: "sortIsAscending")
        }
    }

    /// Where the last import went. The folder may not be chosen any more.
    var importFolder: UUID? { didSet { defaults.set(importFolder?.uuidString, forKey: "importFolder") } }

    /// Told after `showsHidden` changed.
    @ObservationIgnored var onChange: (@MainActor () -> Void)?
    @ObservationIgnored var onAppearance: (@MainActor (Appearance) -> Void)?
    @ObservationIgnored private let defaults: UserDefaults

    init(defaults: UserDefaults) {
        self.defaults = defaults
        viewMode = defaults.string(forKey: "viewMode").flatMap(ViewMode.init) ?? .list
        appearance = defaults.string(forKey: "appearance").flatMap(Appearance.init) ?? .system
        onTaken = defaults.string(forKey: "onTaken").flatMap(OnTaken.init) ?? .ask
        hasSeenWelcome = defaults.bool(forKey: "hasSeenWelcome")
        showsHidden = defaults.bool(forKey: "showsHiddenFiles")
        showsTwoPanes = defaults.bool(forKey: "showsTwoPanes")
        showsInspector = defaults.bool(forKey: "showsInspector")
        let key = defaults.string(forKey: "sortKey").flatMap(ItemSort.Key.init)
        sort = key.map { ItemSort($0, isAscending: defaults.bool(forKey: "sortIsAscending")) } ?? ItemSort()
        importFolder = defaults.string(forKey: "importFolder").flatMap(UUID.init)
    }
}
