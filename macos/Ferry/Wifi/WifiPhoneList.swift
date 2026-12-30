// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Observation

/// Why a phone couldn't be added, or why the phones can't connect.
enum AddingProblem: Equatable, Sendable {
    case pairing(PairingFailure)
    case noNetwork
    /// The key can't be read now, but it may be later.
    case keyLocked
    /// The key is of no use any more.
    case keyDamaged
    case other

    init(_ error: any Error) {
        self = switch error {
        case KeyProblem.Damaged: .keyDamaged
        case is KeyProblem: .keyLocked
        case WifiProblem.NoNetwork: .noNetwork
        default: .other
        }
    }
}

/// The phones that were added over Wi-Fi, for all of the app.
@MainActor
@Observable
final class WifiPhoneList {
    private(set) var phones: [SavedPhone] = []
    /// macOS keeps the app out of the local network, so no phone finds this Mac.
    private(set) var isDenied = false
    private(set) var problem: AddingProblem?
    /// The name of a phone that may be back after the next start, because the list couldn't be saved.
    var notRemoved: String?
    let adding: PhoneAdding

    @ObservationIgnored private let core: any WifiCore
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    @ObservationIgnored private var following: Task<Void, Never>?
    @ObservationIgnored private var sleeping: Task<Void, Never>?

    init(
        core: any WifiCore, announce: @escaping @MainActor (String) -> Void,
        sleep: @escaping @Sendable (Duration) async throws -> Void = { try await Task.sleep(for: $0) }
    ) {
        self.core = core
        self.announce = announce
        adding = PhoneAdding(core: core, announce: announce, sleep: sleep)
        adding.isDenied = { [weak self] in self?.isDenied ?? false }
    }

    deinit {
        following?.cancel()
        sleeping?.cancel()
    }

    /// The code would still work after a short sleep, but nobody may be looking at the screen then.
    func sleeps() {
        adding.sleeps()
        core.rest()
    }

    func start() {
        guard following == nil else { return }
        following = Task { [weak self, events = core.events] in
            for await event in events { self?.receive(event) }
        }
        core.start()
        sleeping = Task { [weak self] in
            let sleeps = NSWorkspace.shared.notificationCenter.notifications(named: NSWorkspace.willSleepNotification)
            for await _ in sleeps.map({ _ in }) { self?.sleeps() }
        }
    }

    private func receive(_ event: WifiEvent) {
        switch event {
        case .phones(let phones): self.phones = phones
        case .denied(let isDenied):
            let isNew = isDenied && !self.isDenied
            self.isDenied = isDenied
            if isNew { adding.sayDenied() }
        case .problem(let problem): self.problem = problem
        case .news(let attempt, let news): adding.receive(news, of: attempt)
        }
    }

    func name(of phone: SavedPhone) -> String { DeviceWording.name(phone.name) }

    func remove(_ phone: SavedPhone) async {
        let name = name(of: phone)
        if await core.remove(phone.number) { announce(WifiText.removed(name)) } else { notRemoved = name }
    }

    /// Only after the person has agreed, because every phone has to be added again.
    func startOver() async {
        await adding.begin { [core] in await core.startOver() }
    }
}

/// The window for adding a phone. Nobody can be added while it is closed.
@MainActor
@Observable
final class PhoneAdding {
    enum Stage: Equatable {
        case closed
        case preparing
        /// Waits for the phone. The code is `nil` if the person has to type the address. It holds a
        /// key, so never log it.
        case waiting(code: [[Bool]]?, addresses: [String], until: Date)
        case expired
        /// `hasCode` is `false` if the six digits are the only proof that this is the right phone.
        case question(digits: String, hasCode: Bool)
        case connecting
        case done(PairedPhone)
        case failed(AddingProblem)
    }

    private(set) var stage = Stage.closed
    /// The person has waited for a while, so something is probably wrong.
    private(set) var showsTips = false
    /// Which of the two ways the person has chosen.
    private(set) var hasCode = true
    /// Told when the person has to look at the window.
    @ObservationIgnored var needsLook: @MainActor () -> Void = {}
    /// macOS doesn't let the app use the local network. The window says so instead of the tips.
    @ObservationIgnored var isDenied: @MainActor () -> Bool = { false }

    @ObservationIgnored private let core: any WifiCore
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    @ObservationIgnored private let sleep: @Sendable (Duration) async throws -> Void
    /// Goes up with everything that makes older results worthless.
    @ObservationIgnored private var round = 0
    @ObservationIgnored private var attempt: UInt64?
    /// Came before the answer to `open`.
    @ObservationIgnored private var early: [(attempt: UInt64, news: PairingNews)] = []
    @ObservationIgnored private var timer: Task<Void, Never>?

    static let patience = Duration.seconds(20)

    init(
        core: any WifiCore, announce: @escaping @MainActor (String) -> Void,
        sleep: @escaping @Sendable (Duration) async throws -> Void = { try await Task.sleep(for: $0) }
    ) {
        self.core = core
        self.announce = announce
        self.sleep = sleep
    }

    /// Shows a new code, or an address to type. An old one is of no use any more.
    func begin(withCode: Bool = true) {
        let mine = next(.preparing)
        hasCode = withCode
        core.open(withCode: withCode) { [weak self] result in
            Task { @MainActor in
                guard let self, self.round == mine else { return }
                switch result {
                case .success(let offer): self.show(offer)
                case .failure(let error): self.fail(AddingProblem(error))
                }
            }
        }
    }

    /// Shows a code after something else has worked, unless the window was closed meanwhile.
    func begin(after work: () async -> Bool) async {
        let mine = next(.preparing)
        let hasWorked = await work()
        guard round == mine else { return }
        if hasWorked { begin() } else { fail(.other) }
    }

    /// The Mac is about to sleep, which ends adding a phone.
    func sleeps() {
        switch stage {
        case .preparing, .waiting, .question, .connecting: expire()
        case .closed, .expired, .done, .failed: break
        }
    }

    /// The window was closed.
    func close() {
        guard stage != .closed else { return }
        next(.closed)
        core.close()
    }

    @discardableResult
    private func next(_ stage: Stage) -> Int {
        round += 1
        timer?.cancel()
        attempt = nil
        early = []
        showsTips = false
        self.stage = stage
        return round
    }

    private func show(_ offer: PairingOffer) {
        attempt = offer.attempt
        hasCode = offer.code != nil
        let time = Duration.seconds(Int64(offer.seconds))
        stage = .waiting(code: offer.code?.squares(), addresses: offer.addresses, until: .now + TimeInterval(offer.seconds))
        timer = Task { [weak self, sleep] in
            guard (try? await sleep(min(Self.patience, time))) != nil else { return }
            self?.showTips()
            guard (try? await sleep(max(.zero, time - Self.patience))) != nil, !Task.isCancelled else { return }
            self?.expire()
        }
        sayDenied()
        let news = early
        early = []
        for one in news { receive(one.news, of: one.attempt) }
    }

    private func showTips() {
        showsTips = true
        if !isDenied() { announce(WifiText.firstTip) }
    }

    /// Only while the window shows it.
    func sayDenied() {
        if case .waiting = stage, isDenied() { announce(WifiText.isDenied) }
    }

    private func expire() {
        next(.expired)
        core.close()
        announce(WifiText.expired)
    }

    func fail(_ problem: AddingProblem) {
        guard stage != .closed else { return }
        next(.failed(problem))
        core.close()
        let message = WifiText.message(problem)
        announce([message.title, message.text].compactMap(\.self).joined(separator: " "))
    }

    func receive(_ news: PairingNews, of attempt: UInt64) {
        guard stage != .closed else { return }
        guard let current = self.attempt else {
            if stage == .preparing { early.append((attempt, news)) }
            return
        }
        guard attempt == current else { return }
        switch news {
        case .question(let digits):
            timer?.cancel()
            stage = .question(digits: digits, hasCode: hasCode)
            announce(WifiText.question(hasCode: hasCode))
            needsLook()
        case .added(let phone):
            stage = .done(phone)
            announce(WifiText.added(DeviceWording.name(phone.name)))
        case .moved:
            if case .waiting = stage { begin(withCode: hasCode) }
        case .failed(let reason):
            fail(.pairing(reason))
        }
    }

    func answer(_ isAllowed: Bool) {
        guard case .question = stage, let attempt else { return }
        // If the answer is no, the core says next that nothing was added.
        stage = .connecting
        core.answer(attempt: attempt, isAllowed: isAllowed)
    }
}
