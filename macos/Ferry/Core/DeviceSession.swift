// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// An open connection to one phone. It can be used from several tasks at once. The phone
/// handles their requests one after another.
///
/// A phone can stop answering when a request is abandoned. So the core finishes everything
/// that has begun, even after the task was cancelled or this object is gone:
///
/// - **Reading** stops waiting when the task is cancelled, and throws `CancellationError`. It
///   isn't even begun if other requests were still in front of it.
/// - **Changes** keep waiting, so that their result is never lost. They throw
///   `CancellationError` only if the task was cancelled before they began, and nothing was
///   changed then.
///
/// Otherwise reading throws `DeviceError` and changes throw `ChangeError`. Of the latter,
/// only `.PartlyDeleted`, `.StoppedInside` and `.Unknown` mean that something may have changed.
struct DeviceSession: Sendable {
    let core: CoreSession

    init(core: CoreSession) {
        self.core = core
    }

    // MARK: Reading

    /// The storages with their current free space.
    func storages() async throws -> [DeviceStorage] {
        try await waitUnlessCancelled { [core] in try await core.storages(cancellation: $0) }
    }

    /// What can be changed on a storage.
    func abilities(of storage: StorageId) async throws -> Abilities {
        try await waitUnlessCancelled { [core] in
            try await core.abilities(storage: storage, cancellation: $0)
        }
    }

    /// The contents of a folder, page by page. Every loop reads the folder afresh.
    ///
    /// The folder is complete only if the loop ends without an error. After an error or
    /// cancellation, entries are missing.
    func pages(of folder: DevicePath, on storage: StorageId) -> FolderPages {
        FolderPages(core: core, storage: storage, folder: folder)
    }

    // MARK: Changes

    func createFolder(named name: String, in parent: DevicePath, on storage: StorageId) async throws {
        try Task.checkCancellation()
        try await core.createFolder(storage: storage, parent: parent, name: name)
    }

    func rename(_ path: DevicePath, to name: String, on storage: StorageId) async throws {
        try Task.checkCancellation()
        try await core.rename(storage: storage, path: path, name: name)
    }

    func move(_ path: DevicePath, into folder: DevicePath, on storage: StorageId) async throws {
        try Task.checkCancellation()
        try await core.moveItem(storage: storage, path: path, into: folder)
    }

    /// Deletes a file, or a folder with everything in it. It can't be recovered.
    func delete(_ path: DevicePath, on storage: StorageId) async throws {
        try Task.checkCancellation()
        try await core.delete(storage: storage, path: path)
    }

    /// The same for an item that the user chose from a list. Throws `.Failed(.Changed)` if it
    /// has another size or date by now, because it is another file then, and `.Stopped` if `stop`
    /// ended it.
    func delete(_ seen: FolderEntry, in folder: DevicePath, on storage: StorageId, until stop: CoreStop) async throws {
        try Task.checkCancellation()
        try await core.deleteSeen(
            storage: storage, path: folder.child(name: seen.name), kind: seen.kind, modified: seen.modified, stop: stop
        )
    }
}

/// See `DeviceSession.pages`.
struct FolderPages: AsyncSequence, Sendable {
    fileprivate let core: CoreSession
    fileprivate let storage: StorageId
    fileprivate let folder: DevicePath

    func makeAsyncIterator() -> Iterator {
        Iterator(state: .new(self))
    }

    /// Each has a listing of its own, so two readers can't take pages from each other.
    struct Iterator: AsyncIteratorProtocol {
        fileprivate enum State {
            case new(FolderPages)
            case reading(CoreListing)
            case over
        }

        fileprivate var state: State

        /// The last page has no entries, but the final number of unreadable items.
        mutating func next() async throws -> FolderPage? {
            let current = state
            // An error or cancellation loses a page, so nothing may follow it.
            state = .over
            let listing: CoreListing
            switch current {
            case .new(let pages):
                listing = try await waitUnlessCancelled {
                    try await pages.core.list(
                        storage: pages.storage, folder: pages.folder, cancellation: $0
                    )
                }
            case .reading(let started):
                listing = started
            case .over:
                return nil
            }
            let page = try await waitUnlessCancelled { try await listing.nextPage(cancellation: $0) }
            if !page.isLast {
                state = .reading(listing)
            }
            return page
        }
    }
}
