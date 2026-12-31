// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os

/// A phone that was added over Wi-Fi, as it is saved.
struct SavedPhone: Codable, Equatable, Identifiable, Sendable {
    /// 16 random bytes. They say nothing about the phone.
    let number: Data
    /// The 32 bytes by which this Mac recognises it.
    let fingerprint: Data
    /// This is untrusted text.
    let name: String?
    let added: Date

    var id: Data { number }
    /// Its ID in the list of devices.
    var device: DeviceId? { pairedId(number: number) }

    var forCore: PairedPhone { PairedPhone(number: number, fingerprint: fingerprint, name: name) }
}

/// The phones that may connect, in a file that only this user can read. It is left out of Time
/// Machine: a phone that was removed must not come back with a backup.
final class SavedPhones: Sendable {
    private struct State {
        /// `nil` if the file is there but can't be read. Then nothing is saved either, because that
        /// would delete what is in it.
        var phones: [SavedPhone]? = []
    }

    private let file: URL
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(file: URL) { self.file = file }

    var phones: [SavedPhone] { state.withLock { $0.phones ?? [] } }

    /// The file is there but can't be read, so nothing can be saved.
    var isUnreadable: Bool { state.withLock { $0.phones == nil } }

    /// Call this first. A damaged file counts as an empty one: nobody gets in, and every phone can
    /// be added again.
    func load() {
        state.withLock { state in
            do {
                let data = try Data(contentsOf: file)
                state.phones = (try? JSONDecoder().decode([SavedPhone].self, from: data)) ?? []
            } catch CocoaError.fileReadNoSuchFile {
                state.phones = []
            } catch {
                state.phones = nil
            }
        }
    }

    /// Takes the place of one with the same number, which keeps its date: often only the name is new.
    /// Returns whether it is really saved.
    func save(_ phone: SavedPhone) -> Bool {
        change { phones in
            guard let place = phones.firstIndex(where: { $0.number == phone.number }) else { return phones.append(phone) }
            let old = phones[place]
            phones[place] = SavedPhone(number: phone.number, fingerprint: phone.fingerprint, name: phone.name, added: old.added)
        }
    }

    func remove(_ number: Data) -> Bool {
        change { $0.removeAll { $0.number == number } }
    }

    func removeAll() -> Bool { change { $0 = [] } }

    private func change(_ change: @Sendable (inout [SavedPhone]) -> Void) -> Bool {
        state.withLock { state in
            guard var phones = state.phones else { return false }
            change(&phones)
            guard write(phones) else { return false }
            state.phones = phones
            return true
        }
    }

    private func write(_ phones: [SavedPhone]) -> Bool {
        do {
            let manager = FileManager.default
            let folder = file.deletingLastPathComponent()
            try manager.createDirectory(at: folder, withIntermediateDirectories: true)
            var new = folder.appending(path: ".\(UUID().uuidString).phones")
            defer { try? manager.removeItem(at: new) }
            guard manager.createFile(atPath: new.path(percentEncoded: false), contents: nil, attributes: [.posixPermissions: 0o600])
            else { return false }
            let handle = try FileHandle(forWritingTo: new)
            try handle.write(contentsOf: JSONEncoder().encode(phones))
            try handle.synchronize()
            try handle.close()
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try new.setResourceValues(values)
            // In one step, so there is always a complete list.
            return rename(new.path(percentEncoded: false), file.path(percentEncoded: false)) == 0
        } catch {
            return false
        }
    }
}
