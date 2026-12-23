// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// Waits for a request to the core, but no longer once the task is cancelled. If the request
/// has begun by then, it goes on, and its result is dropped.
///
/// UniFFI ignores cancellation: `await` on one of its functions lasts until Rust is done. So
/// requests that only read take a `CoreCancellation`, which withdraws them while they wait
/// for others to end. The core would carry out all of them otherwise.
func waitUnlessCancelled<Result: Sendable>(
    _ request: @escaping @Sendable (CoreCancellation) async throws -> Result
) async throws -> Result {
    try Task.checkCancellation()
    let cancellation = CoreCancellation()
    let (results, continuation) = AsyncThrowingStream<Result, any Error>.makeStream()
    // Also called after a result, and then does nothing.
    continuation.onTermination = { _ in cancellation.cancel() }
    // Not a child task, because those are waited for.
    Task.detached(priority: Task.currentPriority) {
        do {
            continuation.yield(try await request(cancellation))
            continuation.finish()
        } catch {
            continuation.finish(throwing: error)
        }
    }
    // Cancelling the task ends the stream.
    do {
        for try await result in results {
            return result
        }
    } catch {
        // A withdrawn request ends with an error of its own, which may arrive first.
        try Task.checkCancellation()
        throw error
    }
    throw CancellationError()
}
