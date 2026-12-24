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
}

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
}
