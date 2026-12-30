// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// The language of the app, if it isn't that of macOS. It is the same setting as in the System
/// Settings under Language & Region, and macOS only reads it when an app starts.
@MainActor
@Observable
final class AppLanguage {
    /// The languages that Freight Commander has, such as “de”.
    let available: [String]
    /// `nil` for the language of macOS.
    var chosen: String? { didSet { if chosen != oldValue { save() } } }
    /// Whether the change can't be seen yet.
    var needsRestart: Bool { chosen != atStart }

    @ObservationIgnored private let defaults: UserDefaults
    private let atStart: String?
    private static let key = "AppleLanguages"
    /// Mirrors the windows, but only in a language that is written from right to left. macOS sets it
    /// for its own language, and not for the language of an app.
    private static let direction = "AppleTextDirection"

    /// `domain` is the name of the settings of the app. Without looking there, the languages of
    /// macOS would be taken for a choice.
    init(defaults: UserDefaults = .standard, domain: String?, available: [String] = Bundle.main.localizations) {
        self.defaults = defaults
        let languages = available.filter { $0 != "Base" }
            .sorted { Self.name($0).localizedStandardCompare(Self.name($1)) == .orderedAscending }
        self.available = languages
        let saved = domain.flatMap { defaults.persistentDomain(forName: $0)?[Self.key] as? [String] }
        // The System Settings save them with a region, such as “de-AT”.
        let chosen = saved.flatMap { Bundle.preferredLocalizations(from: languages, forPreferences: $0).first }
        self.chosen = chosen
        atStart = chosen
        // The language can also be chosen in the System Settings. This is early enough for this start.
        let isMirrored = domain.flatMap { defaults.persistentDomain(forName: $0)?[Self.direction] as? Bool }
        if domain != nil, isMirrored != mirrors { saveDirection() }
    }

    /// In the language itself, so that everyone finds their own.
    static func name(_ language: String) -> String {
        let locale = Locale(identifier: language)
        guard let name = locale.localizedString(forIdentifier: language) else { return language }
        return name.prefix(1).uppercased(with: locale) + name.dropFirst()
    }

    /// `nil` leaves it to macOS, which is right for its own language.
    private var mirrors: Bool? {
        chosen.map { Locale.Language(identifier: $0).characterDirection == .rightToLeft } == true ? true : nil
    }

    private func save() {
        if let chosen { defaults.set([chosen], forKey: Self.key) } else { defaults.removeObject(forKey: Self.key) }
        saveDirection()
    }

    private func saveDirection() {
        if let mirrors { defaults.set(mirrors, forKey: Self.direction) } else { defaults.removeObject(forKey: Self.direction) }
    }
}
