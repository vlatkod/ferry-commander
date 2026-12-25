// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// How files are shown. Remembered, and the same for all panes, except for the order: that
/// is only where a new pane starts.
@MainActor
@Observable
final class BrowsePreferences {
    enum ViewMode: String, Sendable {
        case list, icons
    }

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
    @ObservationIgnored private let defaults: UserDefaults

    init(defaults: UserDefaults) {
        self.defaults = defaults
        viewMode = defaults.string(forKey: "viewMode").flatMap(ViewMode.init) ?? .list
        showsHidden = defaults.bool(forKey: "showsHiddenFiles")
        showsTwoPanes = defaults.bool(forKey: "showsTwoPanes")
        showsInspector = defaults.bool(forKey: "showsInspector")
        let key = defaults.string(forKey: "sortKey").flatMap(ItemSort.Key.init)
        sort = key.map { ItemSort($0, isAscending: defaults.bool(forKey: "sortIsAscending")) } ?? ItemSort()
        importFolder = defaults.string(forKey: "importFolder").flatMap(UUID.init)
    }
}
