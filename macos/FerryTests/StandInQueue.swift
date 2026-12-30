// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Foundation

/// Stands in for the transfer queue. It only notes what it is asked, and the tests say what
/// has become of the transfers.
@MainActor
final class StandInQueue: TransferQueue {
    enum Call: Equatable {
        case pause([UInt64]), resume([UInt64]), cancel([UInt64]), retry([UInt64]), clear([UInt64])
        case decide([TransferQuestion], Answer)
    }

    var calls: [Call] = []
    private(set) var added: [NewTransfers] = []
    var addError: QueueAddError?
    var damaged: String?
    var knownDetails: TransferDetails?
    private var changes = AsyncThrowingStream.makeStream(of: QueueChange.self)

    func send(_ transfers: [Transfer], removed: [UInt64] = [], isUnsaved: Bool = false) {
        changes.continuation.yield(QueueChange(transfers: transfers, removed: removed, isUnsaved: isUnsaved))
    }

    func fail() {
        changes.continuation.finish(throwing: DeviceError.Internal)
        changes = AsyncThrowingStream.makeStream(of: QueueChange.self)
    }

    nonisolated func follow(_ receive: @MainActor @Sendable (QueueChange) -> Void) async throws {
        for try await change in await changes.stream { await receive(change) }
        try Task.checkCancellation()
    }

    nonisolated func add(transfers: NewTransfers) async throws { try await note(transfers) }

    private func note(_ transfers: NewTransfers) throws {
        if let addError { throw addError }
        added.append(transfers)
    }

    nonisolated func pause(transfers: [UInt64]) { note(.pause(transfers)) }
    nonisolated func resume(transfers: [UInt64]) { note(.resume(transfers)) }
    nonisolated func cancel(transfers: [UInt64]) { note(.cancel(transfers)) }
    nonisolated func retry(transfers: [UInt64]) { note(.retry(transfers)) }
    nonisolated func clear(transfers: [UInt64]) { note(.clear(transfers)) }
    nonisolated func decide(questions: [TransferQuestion], answer: Answer) { note(.decide(questions, answer)) }
    nonisolated func details(transfer _: UInt64) -> TransferDetails? { MainActor.assumeIsolated { knownDetails } }
    nonisolated func damagedFile() -> String? { MainActor.assumeIsolated { damaged } }

    private nonisolated func note(_ call: Call) { MainActor.assumeIsolated { calls.append(call) } }

    // MARK: The same phone

    var answers: [SamePhoneAnswer] = []
    var knownPhones: [KnownPhone] = []
    var answerError: ImportFindError?
    var knownPhonesError: ImportFindError?
    /// Runs while an answer is saved.
    var whileSaying: @MainActor () -> Void = {}
    private(set) var said: [(paired: DeviceId, answer: SamePhone)] = []

    nonisolated func setSamePhone(paired: DeviceId, answer: SamePhone) async throws { try await note(paired, answer) }
    nonisolated func samePhones() async throws -> [SamePhoneAnswer] { await answers }
    nonisolated func knownPhones(name _: String) async throws -> [KnownPhone] { try await listKnownPhones() }

    private func listKnownPhones() throws -> [KnownPhone] {
        if let knownPhonesError { throw knownPhonesError }
        return knownPhones
    }

    private func note(_ paired: DeviceId, _ answer: SamePhone) throws {
        whileSaying()
        if let answerError { throw answerError }
        said.append((paired, answer))
        answers.removeAll { $0.paired == paired }
        if case .open = answer { return }
        answers.append(SamePhoneAnswer(paired: paired, answer: answer))
    }

    // MARK: Importing

    /// What the next search finds, or why it fails.
    var found: Result<StandInPhotos, ImportFindError> = .success(StandInPhotos())
    /// Searches answer only when the test calls `answerSearches`.
    var holdsSearches = false
    /// Held searches answer also when they were cancelled meanwhile, as if too late.
    var ignoresCancellation = false
    private(set) var returnedSearches = 0
    private(set) var searches: [DeviceId] = []
    private(set) var cancelledSearches = 0
    var free: UInt64 = 1_000_000_000
    /// Happens while the space is looked up.
    var whileAskingForSpace: (@MainActor () -> Void)?
    var importError: QueueAddError?
    var spaceError: ImportFindError?
    private(set) var imports: [Import] = []
    private var held: [AsyncStream<Void>.Continuation] = []

    struct Import: Equatable {
        let photos: ObjectIdentifier
        let folder: String
        let byDay: Bool
        let deleteOriginals: Bool
    }

    /// Lets one held search answer, counted from 0 in the order in which they began.
    func answerSearch(_ number: Int) {
        held[number].finish()
    }

    nonisolated func findNewPhotos(on device: DeviceId) async throws -> any FoundPhotos {
        let (found, wait, isLate) = await begin(device)
        if let wait {
            // A task of its own isn't cancelled with this one.
            if isLate { await Task { for await _ in wait {} }.value } else { for await _ in wait {} }
        }
        if Task.isCancelled, !isLate {
            await noteCancelled()
            throw ImportFindError.Stopped
        }
        await noteReturned()
        return try found.get()
    }

    private func begin(_ device: DeviceId) -> (Result<StandInPhotos, ImportFindError>, AsyncStream<Void>?, Bool) {
        searches.append(device)
        let (stream, continuation) = AsyncStream.makeStream(of: Void.self)
        held.append(continuation)
        return (found, holdsSearches ? stream : nil, ignoresCancellation)
    }

    private func noteReturned() { returnedSearches += 1 }

    private func noteCancelled() { cancelledSearches += 1 }

    nonisolated func space(for photos: any FoundPhotos, in _: String, byDay _: Bool) async throws -> ImportSpace {
        try await space(photos.summary().bytes)
    }

    private func space(_ needed: UInt64) throws -> ImportSpace {
        whileAskingForSpace?()
        if let spaceError { throw spaceError }
        return ImportSpace(needed: needed, available: free)
    }

    nonisolated func importPhotos(
        _ photos: any FoundPhotos, into folder: String, byDay: Bool, deleteOriginals: Bool
    ) async throws {
        try await note(Import(photos: ObjectIdentifier(photos), folder: folder, byDay: byDay, deleteOriginals: deleteOriginals))
    }

    private func note(_ new: Import) throws {
        if let importError { throw importError }
        imports.append(new)
    }
}

final class StandInPhotos: FoundPhotos {
    private let value: ImportSummary
    private let phones: [KnownPhone]

    init(
        files: UInt64 = 3, photos: UInt64 = 2, videos: UInt64 = 1, bytes: UInt64 = 1000,
        incompleteFolders: UInt64 = 0, waiting: UInt64 = 0, imported: UInt64 = 0, otherFiles: UInt64 = 0,
        isHistoryDamaged: Bool = false, couldBe: [KnownPhone] = []
    ) {
        phones = couldBe
        value = ImportSummary(
            files: files, photos: photos, videos: videos, bytes: bytes,
            incompleteFolders: incompleteFolders, waiting: waiting, imported: imported, otherFiles: otherFiles,
            isHistoryDamaged: isHistoryDamaged
        )
    }

    func summary() -> ImportSummary { value }
    func couldBe() -> [KnownPhone] { phones }
}

/// A transfer from the phone to a folder on the Mac, unless something else is asked for.
func transfer(
    _ id: UInt64, _ state: TransferState = .queued, operation: UInt64? = nil, name: String = "a.jpg",
    device: String = "pixel", isToDevice: Bool = false, deviceFolder: String = "/DCIM",
    macFolder: String = "/Users/me/Pictures", moves: Bool = false, question: UInt64? = nil,
    isStopping: Bool = false, bytes: UInt64 = 0, totalBytes: UInt64 = 100, totalFiles: UInt64 = 1,
    speed: UInt64? = nil, secondsLeft: UInt64? = nil, copied: UInt64 = 0, skipped: UInt64 = 0,
    failed: UInt64 = 0, kept: UInt64 = 0, conflicts: UInt64 = 0, firstConflict: String? = nil,
    leftovers: UInt64 = 0, error: TransferError? = nil, deviceName: String? = nil
) -> Transfer {
    Transfer(
        id: id, operation: operation ?? id, device: standInDevice(key: device), deviceName: deviceName, name: name, isToDevice: isToDevice,
        deviceFolder: folder(deviceFolder).path, macFolder: macFolder, moves: moves, state: state,
        question: question.map { standInQuestion(transfer: id, number: $0) }, isStopping: isStopping,
        bytes: bytes, totalBytes: totalBytes, files: 0, totalFiles: totalFiles, speed: speed,
        secondsLeft: secondsLeft, copied: copied, skipped: skipped, failed: failed, leftOut: 0, notShared: 0, kept: kept,
        conflicts: conflicts, firstConflict: firstConflict, leftovers: leftovers, error: error
    )
}

extension BrowserModel {
    /// With a queue in a folder of its own, and without any dialogs. A question is answered
    /// with the safe button.
    convenience init(
        core: any PhoneCore, wifi: any WifiCore = StandInWifi(), defaults: UserDefaults, chooser: any FolderChooser = FakeChooser(),
        system: any FolderSystem = FakeFolderSystem(), deliveries: Deliveries = Deliveries(),
        confirm: @escaping @MainActor (NSAlert) -> NSApplication.ModalResponse = { _ in .alertFirstButtonReturn },
        queueFolder: String? = nil, notifications: (any NotificationSystem)? = nil,
        loginItem: any LoginItem = FakeLoginItem(),
        patience: @escaping @Sendable () async throws -> Void = {}, announce: @escaping @MainActor (String) -> Void
    ) {
        self.init(
            core: core, wifi: wifi, access: FolderAccess(store: FolderStore(defaults: defaults), chooser: chooser, system: system),
            chooser: chooser, defaults: defaults,
            // The import history is next to it, so tests that import pass one of their own.
            queueFolder: queueFolder ?? "\(NSTemporaryDirectory())/FerryTests-queue-\(UUID().uuidString)", deliveries: deliveries,
            notifications: notifications, loginItem: loginItem, patience: patience, confirm: confirm, announce: announce
        )
    }
}

/// A window that counts as being in front, with a view for each pane. It never appears. Keep it
/// for as long as the panes need it.
@MainActor
final class StandInWindow: NSWindow {
    private final class Pane: NSView {
        override var acceptsFirstResponder: Bool { true }
    }

    var isMain = true
    var isKey = true
    var dialog: NSWindow?
    override var isMainWindow: Bool { isMain }
    override var isKeyWindow: Bool { isKey }
    override var attachedSheet: NSWindow? { dialog }

    convenience init(_ browser: BrowserModel) {
        self.init(contentRect: .zero, styleMask: [], backing: .buffered, defer: true)
        isReleasedWhenClosed = false
        browser.found(self)
        for side in PaneSide.allCases {
            let pane = Pane()
            contentView?.addSubview(pane)
            browser.focus(of: side).newest = pane
        }
    }
}
