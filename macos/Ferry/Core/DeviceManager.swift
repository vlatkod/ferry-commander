// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// Finds phones and keeps them open. Create one for the whole app: a phone can be
/// opened only once.
///
/// The work happens in the Rust core, on threads of its own. Nothing here blocks the
/// calling thread.
final class DeviceManager: Sendable {
    private let core = CoreDevices()
    private let caches: URL
    var previews: CorePreviews { core.previews(folder: caches.path(percentEncoded: false)) }

    /// In the App Store version, macOS puts the folder for caches into the container of the
    /// app. Tests use another one.
    init(caches: URL = .cachesDirectory.appending(path: Bundle.main.bundleIdentifier ?? "Ferry")) {
        self.caches = caches
    }

    /// The connected devices, now and after every change. Each window can have its own
    /// loop over this. The first one starts looking for devices, which then goes on
    /// until `shutDown`.
    ///
    /// The loop ends when its task is cancelled or the app quits. It throws
    /// `DeviceError.Discovery` or `.Internal` if devices can't be followed, and a new
    /// loop then starts afresh.
    var snapshots: DeviceSnapshots {
        DeviceSnapshots(core: core)
    }

    /// Checks all devices now, for “Try Again”. A device was checked once its `checks`
    /// reach the returned number, which can take 30 seconds.
    @discardableResult
    func checkNow() -> UInt64 {
        core.checkNow()
    }

    /// Returns the open session of a device, or opens the device.
    ///
    /// Call this only for a device whose status is `.ready`. That one is usually open
    /// already. Calls for a device that doesn’t answer wait for each other, up to 30
    /// seconds each, even if their tasks were cancelled.
    ///
    /// Throws `DeviceError`, or `CancellationError` if the task is cancelled. The device
    /// may be opened nevertheless.
    func open(_ id: DeviceId) async throws -> DeviceSession {
        let core = core
        return DeviceSession(core: try await waitUnlessCancelled { _ in try await core.open(id: id) })
    }

    /// Lets go of a device, so that it can be unplugged. Ends all of its sessions.
    ///
    /// Waits for the result even if the task is cancelled, like the changes in
    /// `DeviceSession`.
    func close(_ id: DeviceId) async throws {
        try await core.close(id: id)
    }

    /// Lists phones that were paired over Wi-Fi, from now on together with the others.
    func makeWifi(phones: [PairedPhone], app: any WifiApp) -> CoreWifi {
        CoreWifi(devices: core, phones: phones, app: app)
    }

    /// See `CoreDevices.openQueue`.
    func openCoreQueue(in folder: String, folders: any MacFolders, passage: String) async throws -> CoreQueue {
        try await core.openQueue(folder: folder, folders: folders, passage: passage)
    }

    /// Call this before the app quits, and quit when it returns. Copies stop where they
    /// are, and any other work on a phone is finished first, because quitting in the middle could leave a change half done
    /// or the phone unable to answer. Nothing new can begin.
    ///
    /// There is no limit to that: a phone may take minutes to delete a large folder, and
    /// changes that wait for others are made too. So offer to quit anyway: cancelling the task
    /// throws `CancellationError`, while everything goes on until the app is gone. Calling
    /// this again waits again.
    func shutDown() async throws {
        let core = core
        try await waitUnlessCancelled { _ in await core.shutDown() }
    }
}

/// See `DeviceManager.snapshots`.
struct DeviceSnapshots: AsyncSequence, Sendable {
    fileprivate let core: CoreDevices

    func makeAsyncIterator() -> Iterator {
        Iterator(core: core)
    }

    struct Iterator: AsyncIteratorProtocol {
        fileprivate let core: CoreDevices
        private var updates: CoreUpdates?

        fileprivate init(core: CoreDevices) {
            self.core = core
        }

        mutating func next() async throws -> DeviceSnapshot? {
            guard let updates = try updates ?? core.updates() else { return nil }
            self.updates = updates
            // UniFFI doesn't tell Rust about a cancelled task.
            return try await withTaskCancellationHandler {
                try await updates.next()
            } onCancel: {
                updates.cancel()
            }
        }
    }
}
