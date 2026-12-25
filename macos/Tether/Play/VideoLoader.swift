// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AVFoundation
import os
import UniformTypeIdentifiers

/// A file on a phone that can be read in any order.
protocol MediaBytes: AnyObject, Sendable {
    /// At least one byte, and nothing only at the end of the file.
    func read(from: UInt64, most: UInt32) async throws -> Data
    /// Nothing can be read until a file was sent to the phone.
    func waitsForCopy() -> Bool
    func close()
}

extension CoreMediaStream: MediaBytes {
    func read(from: UInt64, most: UInt32) async throws -> Data {
        try await waitUnlessCancelled { [self] in try await read(from: from, most: most, cancellation: $0) }
    }
}

/// Gives the video player of macOS what it asks for, from a phone (STR-1).
final class VideoLoader: NSObject, AVAssetResourceLoaderDelegate, Sendable {
    private let bytes: any MediaBytes
    private let size: UInt64
    private let type: UTType
    /// Told once if the phone can't go on, from any thread.
    private let failed: @Sendable (StreamError) -> Void
    private let running = OSAllocatedUnfairLock<[ObjectIdentifier: Running]>(initialState: [:])
    /// The player asks for everything up to the end of the video and takes it as fast as it
    /// can, whatever its settings say. So this holds back what it doesn't need yet.
    private let allowance = OSAllocatedUnfairLock<UInt64>(initialState: 0)
    private let queue = DispatchQueue(label: "tether-video")

    /// Requests can be answered from any thread, but nothing says so to the compiler.
    private struct Request: @unchecked Sendable {
        let loading: AVAssetResourceLoadingRequest
    }

    /// Whoever takes one of these off the list is the only one who may finish it. Data is only
    /// handed over while it is on the list.
    private struct Running {
        let request: Request
        let task: Task<Void, Never>
    }

    init(_ bytes: any MediaBytes, size: UInt64, type: UTType, failed: @escaping @Sendable (StreamError) -> Void) {
        self.bytes = bytes
        self.size = size
        self.type = type
        self.failed = failed
    }

    /// Keep the loader for as long as the asset is used, which doesn't.
    func asset() -> AVURLAsset {
        // macOS only asks others about addresses that it doesn't know. There is no name in it.
        let asset = AVURLAsset(url: URL(string: "tether-video://phone/\(UUID().uuidString)")!)
        asset.resourceLoader.setDelegate(self, queue: queue)
        return asset
    }

    /// Lets the player have this many more bytes. What it didn't take until now is forgotten.
    func allow(_ bytes: UInt64) { allowance.withLock { $0 = bytes } }

    /// Every request gets something at once: after a jump, the player still seems to have
    /// enough.
    private func waitForAllowance(_ count: UInt64, after given: UInt64) async throws {
        guard given >= Self.atOnce else { return }
        while !allowance.withLock({ left in
            guard left > 0 else { return false }
            left -= min(left, count)
            return true
        }) { try await Task.sleep(for: .milliseconds(50)) }
    }

    static let atOnce: UInt64 = 4 << 20

    /// Whoever waits for an answer gets one. The player would wait for ever otherwise.
    func stop() {
        running.withLock { running in
            for one in running.values {
                one.task.cancel()
                one.request.loading.finishLoading(with: CancellationError())
            }
            running = [:]
        }
    }

    func resourceLoader(_: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource loading: AVAssetResourceLoadingRequest) -> Bool {
        if let information = loading.contentInformationRequest {
            information.contentType = type.identifier
            information.contentLength = Int64(clamping: size)
            information.isByteRangeAccessSupported = true
        }
        let (id, request) = (ObjectIdentifier(loading), Request(loading: loading))
        running.withLock { running in
            running[id] = Running(request: request, task: Task { await answer(request, id) })
        }
        return true
    }

    func resourceLoader(_: AVAssetResourceLoader, didCancel loading: AVAssetResourceLoadingRequest) {
        running.withLock { $0.removeValue(forKey: ObjectIdentifier(loading)) }?.task.cancel()
    }

    private func finish(_ id: ObjectIdentifier, _ error: (any Error)? = nil) {
        running.withLock { running in
            guard let loading = running.removeValue(forKey: id)?.request.loading else { return }
            if let error { loading.finishLoading(with: error) } else { loading.finishLoading() }
        }
    }

    private func answer(_ request: Request, _ id: ObjectIdentifier) async {
        guard let data = request.loading.dataRequest else { return finish(id) }
        let start = UInt64(clamping: data.currentOffset)
        var position = start
        let end = data.requestsAllDataToEndOfResource
            ? size : min(size, UInt64(clamping: data.requestedOffset) + UInt64(clamping: data.requestedLength))
        do {
            // Until the player has enough and cancels it.
            while position < end {
                let most = min(end - position, 1 << 20)
                try await waitForAllowance(most, after: position - start)
                let part = try await bytes.read(from: position, most: UInt32(clamping: most))
                try Task.checkCancellation()
                guard !part.isEmpty else { throw CocoaError(.fileReadCorruptFile) }
                running.withLock { if $0[id] != nil { request.loading.dataRequest?.respond(with: part) } }
                position += UInt64(part.count)
            }
            finish(id)
        } catch {
            guard !Task.isCancelled else { return }
            // First, because the player only says that it can't go on.
            if let error = error as? StreamError, error != .Closed { failed(error) }
            finish(id, error)
        }
    }
}
