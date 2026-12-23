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

    func close(_ id: DeviceId) async throws
    func shutDown() async throws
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
}
