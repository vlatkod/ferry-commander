// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// Waits for a request to the core, but no longer once the task is cancelled. The request
/// goes on, and its result is dropped.
///
/// UniFFI ignores cancellation: `await` on one of its functions lasts until Rust is done,
/// which can take 30 seconds with a phone that doesn't answer.
func waitUnlessCancelled<Result: Sendable>(
    _ request: @escaping @Sendable () async throws -> Result
) async throws -> Result {
    try Task.checkCancellation()
    let (results, continuation) = AsyncThrowingStream<Result, any Error>.makeStream()
    // Not a child task, because those are waited for.
    Task.detached(priority: Task.currentPriority) {
        do {
            continuation.yield(try await request())
            continuation.finish()
        } catch {
            continuation.finish(throwing: error)
        }
    }
    // Cancelling the task ends the stream.
    for try await result in results {
        return result
    }
    throw CancellationError()
}
