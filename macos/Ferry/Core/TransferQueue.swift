// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// What the screens need from the transfer queue. `CoreQueue` is the real one.
///
/// Nothing here waits for the disk or a phone, apart from `add`, which waits without
/// blocking a thread.
protocol TransferQueue: AnyObject, Sendable {
    /// Hands over what is new, at most five times a second, and at first everything. Ends
    /// when the app quits, and throws if the queue has failed.
    func follow(_ receive: @MainActor @Sendable (QueueChange) -> Void) async throws

    func add(transfers: NewTransfers) async throws
    func pause(transfers: [UInt64])
    func resume(transfers: [UInt64])
    func cancel(transfers: [UInt64])
    func retry(transfers: [UInt64])
    func clear(transfers: [UInt64])
    func decide(questions: [TransferQuestion], answer: Answer)
    func details(transfer: UInt64) -> TransferDetails?
    func damagedFile() -> String?

    /// The photos and videos on a phone that weren't imported yet. Cancelling the task ends
    /// the search, which then throws `ImportFindError.Stopped`.
    func findNewPhotos(on device: DeviceId) async throws -> any FoundPhotos
    /// How much space they need in a folder, which the app must have access to meanwhile.
    func space(for photos: any FoundPhotos, in folder: String, byDay: Bool) async throws -> ImportSpace
    /// Adds a transfer for each file that was counted, and for no other.
    func importPhotos(_ photos: any FoundPhotos, into folder: String, byDay: Bool, deleteOriginals: Bool) async throws

    /// Remembers whether a phone from pairing is one with a cable. It then has the ID of that one.
    func setSamePhone(paired: DeviceId, answer: SamePhone) async throws
    func samePhones() async throws -> [SamePhoneAnswer]
    /// The phones with a cable that one with this name could be.
    func knownPhones(name: String) async throws -> [KnownPhone]
}

/// What a search has found. The real one keeps the files themselves in the core.
protocol FoundPhotos: AnyObject, Sendable {
    func summary() -> ImportSummary
    /// The phones with a cable that this one could be. If there are any, the user is asked.
    func couldBe() -> [KnownPhone]
}

extension CoreImportPlan: FoundPhotos {}

extension CoreQueue: TransferQueue {
    func follow(_ receive: @MainActor @Sendable (QueueChange) -> Void) async throws {
        let updates = updates()
        // UniFFI doesn't tell Rust about a cancelled task.
        try await withTaskCancellationHandler {
            while let change = try await updates.next() { await receive(change) }
        } onCancel: {
            updates.cancel()
        }
    }

    func findNewPhotos(on device: DeviceId) async throws -> any FoundPhotos {
        let stop = CoreImportStop()
        // UniFFI doesn't tell Rust about a cancelled task.
        return try await withTaskCancellationHandler {
            try await findNewPhotos(device: device, stop: stop)
        } onCancel: {
            stop.stop()
        }
    }

    func space(for photos: any FoundPhotos, in folder: String, byDay: Bool) async throws -> ImportSpace {
        try await importSpace(plan: try Self.plan(photos), into: folder, byDay: byDay)
    }

    func importPhotos(_ photos: any FoundPhotos, into folder: String, byDay: Bool, deleteOriginals: Bool) async throws {
        try await importPhotos(plan: try Self.plan(photos), into: folder, byDay: byDay, deleteOriginals: deleteOriginals)
    }

    private static func plan(_ photos: any FoundPhotos) throws -> CoreImportPlan {
        // Only tests have other ones.
        guard let plan = photos as? CoreImportPlan else { throw QueueAddError.Internal }
        return plan
    }
}
