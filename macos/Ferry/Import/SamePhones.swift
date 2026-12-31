// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Observation

/// What the user has said about phones that are connected over Wi-Fi: whether one is a phone whose
/// photos were imported over the cable (SAME-1 to SAME-9). Android doesn't tell.
///
/// The answers are in the import history. This only shows and changes them.
@MainActor
@Observable
final class SamePhones {
    /// By the ID from pairing. Phones that aren't in it are open.
    private(set) var answers: [DeviceId: SamePhone] = [:]
    /// Tells that a phone has another ID from now on, as soon as the new one is in the list.
    @ObservationIgnored var onMove: @MainActor (_ old: DeviceId, _ new: DeviceId) -> Void = { _, _ in }

    @ObservationIgnored private let devices: DeviceList
    @ObservationIgnored private let transfers: TransferList
    @ObservationIgnored private var moves: [(old: DeviceId, new: DeviceId)] = []

    init(devices: DeviceList, transfers: TransferList) {
        self.devices = devices
        self.transfers = transfers
    }

    /// Another app can have changed them.
    func load() async {
        guard let known = try? await transfers.samePhones() else { return }
        answers = Dictionary(known.map { ($0.paired, $0.answer) }) { _, last in last }
    }

    /// The phones with a cable that one with this name could be.
    func phones(for name: String?) async throws -> [KnownPhone] {
        guard let name else { return [] }
        return try await transfers.knownPhones(name: name)
    }

    /// The phones to choose from when an answer is changed. If there are none, there is nothing left
    /// that it could be the same as, so the next import asks again.
    func choices(for paired: DeviceId, name: String?) async throws -> [KnownPhone] {
        var phones = try await phones(for: name)
        // It can have had another name when that was answered.
        if let known = answers[paired]?.key, !phones.contains(where: { $0.key == known }) {
            phones.append(KnownPhone(id: known.id, name: known.name, lastImport: nil, newestPhoto: nil))
        }
        if phones.isEmpty { try await say(.open, about: paired) }
        return phones
    }

    /// Remembers the answer. From then on, the phone has the ID of the cable, or its own one again.
    func say(_ answer: SamePhone, about paired: DeviceId) async throws {
        try await transfers.setSamePhone(paired: paired, answer: answer)
        let before = answers[paired]?.phone
        if case .open = answer { answers[paired] = nil } else { answers[paired] = answer }
        moves.removeAll { [paired, before].contains($0.old) || $0.new == paired }
        let now = answer.phone ?? paired
        if now != before {
            if now != paired { moves.append((paired, now)) }
            // With the cable, the phone from before stays what it is.
            if let before, devices[before]?.isOverWifi ?? devices.isAway(before) { moves.append((before, now)) }
        }
        devicesChanged()
    }

    /// Call this before anything else looks at the changed devices.
    func devicesChanged() {
        let due = moves.filter { devices[$0.new] != nil }
        guard !due.isEmpty else { return }
        moves.removeAll { move in due.contains { $0 == move } }
        due.forEach { onMove($0.old, $0.new) }
    }
}

extension KnownPhone {
    /// Two models can have the same serial number.
    struct Key: Hashable {
        let id: DeviceId
        let name: String?
    }

    var key: Key { Key(id: id, name: name) }
}

extension SamePhone {
    var key: KnownPhone.Key? {
        if case .same(let phone, let name) = self { KnownPhone.Key(id: phone, name: name) } else { nil }
    }

    /// The ID over the cable.
    var phone: DeviceId? {
        if case .same(let phone, _) = self { phone } else { nil }
    }
}
