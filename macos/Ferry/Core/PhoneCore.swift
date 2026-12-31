// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// What the screens need from the core. `DeviceManager` is the real one, and tests bring
/// their own.
protocol PhoneCore: Sendable {
    /// Hands over the connected devices, now and after every change, until the app quits or
    /// the task is cancelled. Throws if they can't be followed.
    func follow(_ receive: @MainActor @Sendable (DeviceSnapshot) -> Void) async throws

    /// See `DeviceManager.checkNow`.
    @discardableResult
    func checkNow() -> UInt64

    /// Reads a folder page by page, until `receive` returns `false`. Only for devices that
    /// are `.ready`.
    ///
    /// The folder is complete only if this returns and `receive` got the last page.
    func read(_ folder: PhoneFolder, _ receive: @Sendable (FolderPage) async -> Bool) async throws

    /// These change something on the phone, and throw what `DeviceSession` does.
    func createFolder(named name: String, in folder: PhoneFolder) async throws
    func rename(_ item: String, in folder: PhoneFolder, to name: String) async throws
    /// Gets ready to delete items for good, each only if it is still as it was
    /// listed. All in one connection: after the phone was ejected or unplugged, the rest fails
    /// instead of opening the phone again.
    func deleter(on device: DeviceId) async throws -> Deleter

    /// Finds out what fills a storage. Nothing is read before `StorageReader.read`.
    func reader(of storage: StorageId, on device: DeviceId) -> any StorageReader

    /// Opens the transfer queue, whose files are in `folder`. Whatever was unfinished when
    /// the app quit goes on. Throws `QueueOpenError`.
    func openQueue(in folder: String, folders: any MacFolders) async throws -> any TransferQueue

    /// Hands over the preview of a file as it gets better, until there won't be a better one or
    /// the task is cancelled. Then the phone isn't asked any more.
    func preview(
        of file: FolderEntry, in folder: PhoneFolder, wanted: PreviewWanted,
        _ receive: @MainActor @Sendable (PreviewSnapshot) async -> Void
    ) async throws

    /// Reads parts of a file, for a player. Close the result.
    func stream(of file: FolderEntry, in folder: PhoneFolder) async throws -> any MediaBytes
    func close(_ id: DeviceId) async throws
    /// Stops the queue first, and then the phones.
    func shutDown() async throws
}

/// Deletes an item of this folder.
typealias Deleter = @Sendable (FolderEntry, PhoneFolder, CoreStop) async throws -> Void

/// Finds out what fills one storage. Letting go of it ends the reading.
protocol StorageReader: AnyObject, Sendable {
    /// Begins, or goes on with the present connection. Throws `DeviceError`.
    func read() async throws
    /// Stops for now. What was found is kept.
    func pause()
    /// Waits for the next change. The first one is there at once. `nil` after `cancel`.
    func next() async -> UsageSnapshot?
    func cancel()
    /// The largest files that fit, but at most `most`.
    func files(_ filter: UsageFilter, most: Int) async -> UsageFiles
    /// These were deleted.
    func forget(_ paths: [DevicePath]) async
}

private final class CoreStorageReader: StorageReader {
    let devices: DeviceManager
    let device: DeviceId
    let usage: CoreUsage

    init(devices: DeviceManager, device: DeviceId, usage: CoreUsage) {
        self.devices = devices
        self.device = device
        self.usage = usage
    }

    func read() async throws { usage.read(session: try await devices.open(device).core) }
    func pause() { usage.pause() }
    func next() async -> UsageSnapshot? { await usage.next() }
    func cancel() { usage.cancel() }

    func files(_ filter: UsageFilter, most: Int) async -> UsageFiles {
        await offMain { [usage] in usage.files(filter: filter, most: UInt32(clamping: most)) }
    }

    func forget(_ paths: [DevicePath]) async { await offMain { [usage] in usage.forget(paths: paths) } }
}

extension DeviceManager: PhoneCore {
    func follow(_ receive: @MainActor @Sendable (DeviceSnapshot) -> Void) async throws {
        for try await snapshot in snapshots {
            await receive(snapshot)
        }
    }

    func read(_ folder: PhoneFolder, _ receive: @Sendable (FolderPage) async -> Bool) async throws {
        let session = try await open(folder.device)
        for try await page in session.pages(of: folder.path, on: folder.storage) {
            guard await receive(page) else { return }
        }
    }

    func createFolder(named name: String, in folder: PhoneFolder) async throws {
        try await open(folder.device).createFolder(named: name, in: folder.path, on: folder.storage)
    }

    func rename(_ item: String, in folder: PhoneFolder, to name: String) async throws {
        try await open(folder.device).rename(folder.path.child(name: item), to: name, on: folder.storage)
    }

    func deleter(on device: DeviceId) async throws -> Deleter {
        let session = try await open(device)
        return { try await session.delete($0, in: $1.path, on: $1.storage, until: $2) }
    }

    func reader(of storage: StorageId, on device: DeviceId) -> any StorageReader {
        CoreStorageReader(devices: self, device: device, usage: CoreUsage(storage: storage))
    }

    func preview(
        of file: FolderEntry, in folder: PhoneFolder, wanted: PreviewWanted,
        _ receive: @MainActor @Sendable (PreviewSnapshot) async -> Void
    ) async throws {
        let session = try await open(folder.device)
        let source = try PreviewSource(file, in: folder)
        let request = previews.request(session: session.core, file: source, wanted: wanted)
        await withTaskCancellationHandler {
            while let snapshot = await request.next() { await receive(snapshot) }
        } onCancel: {
            request.cancel()
        }
    }

    func stream(of file: FolderEntry, in folder: PhoneFolder) async throws -> any MediaBytes {
        let session = try await open(folder.device)
        return previews.stream(session: session.core, file: try PreviewSource(file, in: folder))
    }

    func openQueue(in folder: String, folders: any MacFolders) async throws -> any TransferQueue {
        try await openCoreQueue(in: folder, folders: folders, passage: FolderGate.ownFolder)
    }
}

extension PreviewSource {
    fileprivate init(_ file: FolderEntry, in folder: PhoneFolder) throws {
        guard case .file(let size) = file.kind else { throw DeviceError.NotFound }
        self.init(
            storage: folder.storage, path: try folder.path.child(name: file.name), size: size, modified: file.modified
        )
    }
}
