// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Observation

/// What became of one operation: everything that was started together (SCR-13).
struct Notice: Identifiable, Equatable, Sendable {
    enum Kind: Sendable { case finished, incomplete, interrupted }

    /// That of the operation, so a new notice takes the place of an older one.
    let id: UInt64
    let kind: Kind
    let title: String
    let text: String
}

/// The notifications of macOS.
@MainActor
protocol NotificationSystem: AnyObject {
    /// Asks the user for permission, unless that has happened before. Returns at once.
    func askForPermission()
    /// Returns `false` if the user doesn't allow it, or hasn't answered yet.
    func show(_ notice: Notice) async -> Bool
    func withdraw(_ id: UInt64)
}

/// Tells the user how operations went: with notifications, or in the window without
/// permission for them.
@MainActor
@Observable
final class Notices {
    /// For the window, the newest first.
    private(set) var banners: [Notice] = []
    /// More would cover the files.
    static let mostBanners = 3

    @ObservationIgnored private let system: (any NotificationSystem)?
    /// One after the other, or an old notice could appear after it was withdrawn.
    @ObservationIgnored private var last: Task<Void, Never>?

    init(system: (any NotificationSystem)?) {
        self.system = system
    }

    /// Now, because the user has just started something and knows what this is about.
    func askForPermission() { system?.askForPermission() }

    func show(_ notice: Notice) {
        next { me in
            me.close(notice.id)
            if await me.system?.show(notice) == true { return }
            me.banners = Array(([notice] + me.banners).prefix(Self.mostBanners))
        }
    }

    /// It isn't true any more.
    func withdraw(_ id: UInt64) {
        next { me in
            me.close(id)
            me.system?.withdraw(id)
        }
    }

    func close(_ id: UInt64) {
        if banners.contains(where: { $0.id == id }) { banners.removeAll { $0.id == id } }
    }

    /// Returns when everything until now was shown.
    func settle() async { await last?.value }

    private func next(_ step: @escaping @MainActor (Notices) async -> Void) {
        last = Task { [weak self, last] in
            await last?.value
            if let self { await step(self) }
        }
    }
}
