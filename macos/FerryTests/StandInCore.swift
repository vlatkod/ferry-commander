// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os
import Testing

/// Stands in for the Rust core. Tests decide which phones there are and when a page of a
/// folder arrives.
@MainActor
final class StandInCore: PhoneCore {
    /// What is in a folder.
    struct Contents {
        var pages: [[FolderEntry]]
        var unreadable: UInt64 = 0
        /// Thrown instead of the last page.
        var error: DeviceError?
        /// Pages arrive only when the test calls `deliver`.
        var isHeld = false
        /// The error is thrown even if the task was cancelled meanwhile, as when a phone is
        /// unplugged at the same moment.
        var ignoresCancellation = false
    }

    private var folders: [PhoneFolder: Contents] = [:]
    /// Every folder that was read, in order.
    private(set) var reads: [PhoneFolder] = []
    private(set) var cancelled: [PhoneFolder] = []
    private(set) var errors = 0
    private(set) var closed: [DeviceId] = []
    private(set) var checks: UInt64 = 0
    var closeError: DeviceError?
    let queue = StandInQueue()
    /// Thrown when the queue is opened.
    var queueError: QueueOpenError?
    private(set) var queueFolders: [String] = []
    private var held: [PhoneFolder: (stream: AsyncStream<Void>, continuation: AsyncStream<Void>.Continuation)] = [:]
    private let snapshots = AsyncThrowingStream.makeStream(of: DeviceSnapshot.self)

    // MARK: What tests do

    func send(_ devices: [Device], error: DeviceError? = nil) {
        snapshots.continuation.yield(DeviceSnapshot(devices: devices, error: error))
    }

    func failToFollow() {
        snapshots.continuation.finish(throwing: DeviceError.Internal)
    }

    func set(_ folder: PhoneFolder, _ contents: Contents) {
        folders[folder] = contents
        if contents.isHeld { held[folder] = AsyncStream.makeStream(of: Void.self) } else { held[folder] = nil }
    }

    func set(_ folder: PhoneFolder, _ names: [String]) {
        set(folder, Contents(pages: [names.map { file($0) }]))
    }

    /// Lets one more page of a held folder arrive.
    func deliver(_ folder: PhoneFolder) {
        held[folder]?.continuation.yield()
    }

    // MARK: PhoneCore

    nonisolated func follow(_ receive: @MainActor @Sendable (DeviceSnapshot) -> Void) async throws {
        for try await snapshot in snapshots.stream { await receive(snapshot) }
        try Task.checkCancellation()
    }

    nonisolated func checkNow() -> UInt64 {
        MainActor.assumeIsolated {
            checks += 1
            return checks
        }
    }

    nonisolated func read(_ folder: PhoneFolder, _ receive: @Sendable (FolderPage) async -> Bool) async throws {
        let (contents, permits) = try await begin(folder)
        var permit = permits?.makeAsyncIterator()
        for page in contents.pages {
            _ = await permit?.next()
            try await check(folder)
            guard await receive(FolderPage(entries: page, unreadable: 0, isLast: false)) else { return }
        }
        _ = await permit?.next()
        if !contents.ignoresCancellation { try await check(folder) }
        if let error = contents.error {
            await noteError()
            throw error
        }
        _ = await receive(FolderPage(entries: [], unreadable: contents.unreadable, isLast: true))
    }

    private func noteError() { errors += 1 }

    private func begin(_ folder: PhoneFolder) throws -> (Contents, AsyncStream<Void>?) {
        reads.append(folder)
        guard let contents = folders[folder] else { throw DeviceError.NotFound }
        return (contents, held[folder]?.stream)
    }

    private func check(_ folder: PhoneFolder) throws {
        guard Task.isCancelled else { return }
        cancelled.append(folder)
        throw CancellationError()
    }

    /// Everything that was asked for, such as “delete /DCIM a.jpg”.
    private(set) var changes: [String] = []
    /// Thrown for the change of the item or new name.
    var changeErrors: [String: any Error] = [:]
    /// Runs while the phone makes a change.
    var whileChanging: @MainActor (String) -> Void = { _ in }
    /// How long a change takes after that.
    var changeDelay: Duration?

    private func change(_ change: String, _ name: String) async throws {
        changes.append(change)
        whileChanging(name)
        if let changeDelay { try await Task.sleep(for: changeDelay) }
        if let error = changeErrors[name] { throw error }
    }

    nonisolated func createFolder(named name: String, in folder: PhoneFolder) async throws {
        try await change("create \(folder.path.text()) \(name)", name)
    }

    nonisolated func rename(_ item: String, in folder: PhoneFolder, to name: String) async throws {
        try await change("rename \(folder.path.text()) \(item) \(name)", name)
    }

    /// How often a connection for deleting was asked for.
    private(set) var deleters = 0

    nonisolated func deleter(on _: DeviceId) async throws -> Deleter {
        await noteDeleter()
        return { [weak self] entry, folder, stop in
            await self?.note(stop)
            try await self?.change("delete \(folder.path.text()) \(entry.name)", entry.name)
        }
    }

    private func noteDeleter() { deleters += 1 }

    /// What stops the last deletion.
    private(set) var deletionStop: CoreStop?

    private func note(_ stop: CoreStop) { deletionStop = stop }

    /// Every one that was asked for, in order.
    private(set) var storageReaders: [StandInReader] = []
    /// What the next one finds.
    var filesOnStorage: [UsageFile] = []

    nonisolated func reader(of storage: StorageId, on device: DeviceId) -> any StorageReader {
        MainActor.assumeIsolated {
            let reader = StandInReader(storage: storage, device: device, files: filesOnStorage)
            storageReaders.append(reader)
            return reader
        }
    }

    /// Every preview that was asked for, such as “a.jpg best”, and those that were given up.
    private(set) var previews: [String] = []
    private(set) var endedPreviews: [String] = []
    /// What there is for a file, in order. After that, the preview is over.
    var previewSnapshots: [String: [PreviewSnapshot]] = [:]
    /// These wait for more until nobody wants it any more.
    var heldPreviews: Set<String> = []
    var previewErrors: [String: any Error] = [:]

    nonisolated func preview(
        of file: FolderEntry, in _: PhoneFolder, wanted: PreviewWanted,
        _ receive: @MainActor @Sendable (PreviewSnapshot) async -> Void
    ) async throws {
        for snapshot in try await begin(file.name, wanted) { await receive(snapshot) }
        if await heldPreviews.contains(file.name) { try? await Task.sleep(for: .seconds(3600)) }
        await end(file.name)
    }

    /// The contents of files that can be played.
    var media: [String: StandInMedia] = [:]

    nonisolated func stream(of file: FolderEntry, in _: PhoneFolder) async throws -> any MediaBytes {
        guard let media = await media[file.name] else { throw DeviceError.NotFound }
        media.opened()
        return media
    }

    private func begin(_ name: String, _ wanted: PreviewWanted) throws -> [PreviewSnapshot] {
        previews.append("\(name) \(wanted)")
        if let error = previewErrors[name] { throw error }
        return previewSnapshots[name] ?? []
    }

    private func end(_ name: String) { endedPreviews.append(name) }

    nonisolated func close(_ id: DeviceId) async throws {
        try await noteClosed(id)
    }

    private func noteClosed(_ id: DeviceId) throws {
        closed.append(id)
        if let closeError { throw closeError }
    }

    nonisolated let hasShutDown = OSAllocatedUnfairLock(initialState: false)
    nonisolated func shutDown() async throws { hasShutDown.withLock { $0 = true } }

    nonisolated func openQueue(in folder: String, folders _: any MacFolders) async throws -> any TransferQueue {
        try await openStandIn(folder)
    }

    private func openStandIn(_ folder: String) throws -> any TransferQueue {
        queueFolders.append(folder)
        if let queueError { throw queueError }
        return queue
    }
}

// MARK: Making phones and files

func file(_ name: String, size: UInt64 = 1, modified: DeviceDate? = nil) -> FolderEntry {
    FolderEntry(name: name, kind: .file(size: size), modified: modified)
}

func directory(_ name: String) -> FolderEntry {
    FolderEntry(name: name, kind: .folder, modified: nil)
}

func storage(
    _ number: UInt64 = 1, name: String = "Internal storage", isRemovable: Bool = false, shares: Shares = .allFiles,
    capacity: UInt64 = 256_000_000_000, free: UInt64 = 143_000_000_000
) -> DeviceStorage {
    DeviceStorage(
        id: standInStorage(number: number), name: name, isRemovable: isRemovable,
        capacity: capacity, free: free, shares: shares
    )
}

func phone(
    _ status: DeviceStatus = .ready(storages: [storage()]), key: String = "pixel", name: String? = "Pixel 9 Pro",
    connections: UInt64 = 1, checks: UInt64 = 0, location: UInt64? = 0
) -> Device {
    Device(
        id: standInDevice(key: key), name: name, status: status, connections: connections, checks: checks,
        location: location
    )
}

func folder(_ path: String, on device: String = "pixel", storage: UInt64 = 1) -> PhoneFolder {
    // Only a mistake in a test could make this fail.
    PhoneFolder(
        device: standInDevice(key: device), storage: standInStorage(number: storage),
        path: try! DevicePath(text: path)
    )
}

func items(_ entries: [FolderEntry], in place: PhoneFolder = folder("/")) -> [FileItem] {
    var reader = ItemReader(place: .phone(place))
    return reader.items(entries)
}

/// Lets background work go on until something is true. The time limit of the test ends it
/// otherwise.
@MainActor
func waitUntil(_ isTrue: () -> Bool) async throws {
    while !isTrue() {
        try Task.checkCancellation()
        try await Task.sleep(for: .milliseconds(1))
    }
}
