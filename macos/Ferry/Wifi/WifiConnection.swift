// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import SystemConfiguration

/// What the screens need for phones over Wi-Fi. `WifiConnection` is the real one, and tests bring
/// their own. Everything happens in the order in which it was asked for.
protocol WifiCore: Sendable {
    /// Only one can listen to this.
    var events: AsyncStream<WifiEvent> { get }

    /// Lists the phones, and lets them connect if there are any.
    func start()
    /// See `CoreWifi.open`. Fails with `KeyProblem` or `WifiProblem`. Not `async`, because a call of
    /// `close` right after this one has to come after it.
    func open(withCode: Bool, then: @escaping @Sendable (Result<PairingOffer, any Error>) -> Void)
    func close()
    func answer(attempt: UInt64, isAllowed: Bool)
    /// The phone can't connect any more, even if this returns `false`. Then it could after the
    /// next start, because the list couldn't be saved.
    func remove(_ number: Data) async -> Bool
    /// Forgets all phones and makes a new key, if the old one can't be used any more.
    func startOver() async -> Bool
    /// The Mac is about to sleep. Nobody can be added any more, and the phones connect again later.
    func rest()
    /// Says goodbye to the phones. Nothing works any more after this.
    func shutDown() async
}

enum WifiEvent: Sendable {
    /// These were added, now and after every change.
    case phones([SavedPhone])
    case news(attempt: UInt64, PairingNews)
    /// Whether macOS keeps the app out of the local network.
    case denied(Bool)
    /// The phones can't connect. `nil` once they can.
    case problem(AddingProblem?)
}

final class WifiConnection: WifiCore, WifiApp, @unchecked Sendable {
    /// `core` is only used on this queue. The core calls back on other threads and waits for them,
    /// so nothing there may wait for this queue.
    private let queue = DispatchQueue(label: "wifi", qos: .userInitiated)
    private var core: CoreWifi?
    private var isStarted = false

    private let devices: DeviceManager
    private let keys: any KeyStorage & Sendable
    private let saved: SavedPhones
    private let bonjour: Bonjour
    let events: AsyncStream<WifiEvent>
    private let tell: AsyncStream<WifiEvent>.Continuation

    init(devices: DeviceManager, folder: URL, keys: any KeyStorage & Sendable = Keychain()) {
        self.devices = devices
        self.keys = keys
        saved = SavedPhones(file: folder.appending(path: "phones.json"))
        let (events, tell) = AsyncStream.makeStream(of: WifiEvent.self)
        (self.events, self.tell) = (events, tell)
        bonjour = Bonjour { tell.yield(.denied($0)) }
    }

    func start() {
        queue.async { [self] in
            let core = prepare()
            guard !saved.phones.isEmpty else { return }
            do {
                try listen(core)
            } catch {
                tell.yield(.problem(AddingProblem(error)))
            }
        }
    }

    private func prepare() -> CoreWifi {
        if let core { return core }
        saved.load()
        let new = devices.makeWifi(phones: saved.phones.map(\.forCore), app: self)
        core = new
        tellPhones()
        if saved.isUnreadable { tell.yield(.problem(.other)) }
        return new
    }

    /// macOS can ask the person for the key first. Without any phone, there is no key and nobody
    /// is asked.
    private func listen(_ core: CoreWifi) throws {
        guard !isStarted else { return }
        let key = try CoreKey(key: InstallationKey(from: keys))
        try core.start(key: key, name: Self.name)
        isStarted = true
        tell.yield(.problem(nil))
    }

    /// What the phone calls this Mac, for example “Studio Mac”.
    private static var name: String { SCDynamicStoreCopyComputerName(nil, nil) as String? ?? "Mac" }

    private func tellPhones() { tell.yield(.phones(saved.phones)) }

    func open(withCode: Bool, then: @escaping @Sendable (Result<PairingOffer, any Error>) -> Void) {
        queue.async { [self] in
            then(Result {
                let core = prepare()
                // The phone couldn't be saved then, so nobody has to try.
                if saved.isUnreadable { throw WifiProblem.System }
                try listen(core)
                return try core.open(withCode: withCode)
            })
        }
    }

    func close() {
        queue.async { [self] in core?.close() }
    }

    func answer(attempt: UInt64, isAllowed: Bool) {
        queue.async { [self] in core?.answer(attempt: attempt, isAllowed: isAllowed) }
    }

    func remove(_ number: Data) async -> Bool {
        let result = try? await onQueue { [self] in
            // This also deletes it from the file.
            prepare().remove(number: number)
        }
        return result ?? false
    }

    func startOver() async -> Bool {
        let result = try? await onQueue { [self] in
            let core = prepare()
            let phones = saved.phones
            guard saved.removeAll() else { return false }
            phones.forEach { _ = core.remove(number: $0.number) }
            tellPhones()
            _ = try InstallationKey(replacingTheOneIn: keys)
            tell.yield(.problem(nil))
            return true
        }
        return result ?? false
    }

    func rest() {
        queue.async { [self] in core?.rest() }
    }

    func shutDown() async {
        _ = try? await onQueue { [self] in core?.shutDown() }
    }

    private func onQueue<Result: Sendable>(_ work: @escaping @Sendable () throws -> Result) async throws -> Result {
        try await withCheckedThrowingContinuation { continuation in
            queue.async { continuation.resume(with: Swift.Result(catching: work)) }
        }
    }

    // MARK: What the core tells

    func announce(entries: [WifiAnnouncement]) { bonjour.announce(entries) }

    func save(phone: PairedPhone) -> Bool {
        let new = SavedPhone(number: phone.number, fingerprint: phone.fingerprint, name: phone.name, added: .now)
        defer { tellPhones() }
        return saved.save(new)
    }

    func forget(number: Data) -> Bool {
        defer { tellPhones() }
        return saved.remove(number)
    }

    func show(attempt: UInt64, news: PairingNews) { tell.yield(.news(attempt: attempt, news)) }
}
