// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

@MainActor
struct DiagnosticsTests {
    @Test("The report has error codes, but no names of files and no serial numbers (REL-2)")
    func isAnonymous() async throws {
        let files = try TemporaryFolder(), core = StandInCore()
        let browser = BrowserModel(core: core, defaults: files.defaults) { _ in }
        browser.start()
        let secret = "SECRET"
        core.send([
            phone(.ready(storages: [storage(name: "\(secret) card")]), key: "\(secret)-serial", name: "Pixel 9 Pro"),
            phone(.unavailable(detail: standInDetail(text: secret)), key: "\(secret)-other", name: nil),
        ], error: .Discovery(detail: standInDetail(text: secret)))
        try await waitUntil { browser.devices.devices.count == 2 }
        let queue = core.queue
        queue.knownDetails = TransferDetails(
            failures: [FailedItem(path: "/\(secret)/\(secret).jpg", error: .device(detail: standInDetail(text: secret)))],
            kept: [KeptOriginal(path: "/\(secret).jpg", reason: .changed)],
            leftovers: [LeftoverFile(path: "/\(secret)", isOnDevice: true, kind: .incomplete)]
        )
        queue.send([
            transfer(1, .failed, name: "\(secret).jpg", deviceFolder: "/\(secret)", macFolder: "/Users/\(secret)", failed: 1, deviceName: secret),
            // It has failed as a whole, so nothing is said about single items.
            transfer(2, .failed, name: secret, error: .disk(detail: standInDetail(text: secret))),
        ])
        try await waitUntil { !browser.transfers.items.isEmpty }
        let text = browser.diagnostics + Diagnostics.text(
            devices: [], listError: nil,
            folderErrors: [
                DeviceError.Device(detail: standInDetail(text: secret)), FolderProblem.moved(to: secret),
                FolderProblem.driveNotConnected(name: secret),
            ], transfers: browser.transfers
        )
        #expect(!text.contains(secret))
        // Every line has to be there, or the test proves nothing.
        for line in [
            "Listing devices: Discovery", "Reading a folder: Device", "Reading a folder: moved",
            "Reading a folder: driveNotConnected", "from device, copy, failed: disk", "original kept: changed", "left over: incomplete",
        ] {
            #expect(text.contains(line), "\(line)")
        }
        #expect(text.contains("Pixel 9 Pro: ready, connections: 1") && text.contains("no model name: unavailable"))
        #expect(text.contains("1 × from device, copy, failed") && text.contains(" × not copied: device"))
        #expect(text.contains("Freight Commander ") && text.contains("macOS "))
    }

    @Test("Of an error, only its kind is told, also of one inside another")
    func codes() {
        #expect(Diagnostics.code(DeviceError.Disconnected) == "Disconnected")
        #expect(Diagnostics.code(TransferError.notEnoughSpace(needed: 5, available: 1)) == "notEnoughSpace")
        #expect(Diagnostics.code(ChangeError.Refused(reason: .AccessDenied)) == "Refused(AccessDenied)")
        #expect(Diagnostics.code(NameError.Forbidden(character: "SECRET")) == "Forbidden")
        #expect(Diagnostics.code("SECRET") == "?")
    }

    @Test("The licences of the libraries are in the app")
    func licenses() throws {
        let text = try #require(AboutText.licenses)
        #expect(text.contains("uniffi_core") && text.contains("gimli") && text.contains("Mozilla Public License Version 2.0"))
    }
}
