// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// What VoiceOver was told.
@MainActor
private final class Spoken {
    var texts: [String] = []
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ImportTests {
    private let core = StandInCore()
    private let files: TemporaryFolder
    private let chooser = FakeChooser()
    private let system = FakeFolderSystem()
    private let spoken = Spoken()
    private let browser: BrowserModel
    private let window: StandInWindow
    private let destination: String

    private var queue: StandInQueue { core.queue }
    private var pixel: DeviceId { standInDevice(key: "pixel") }

    init() throws {
        files = try TemporaryFolder()
        destination = try files.makeFolder("Photos")
        browser = BrowserModel(core: core, defaults: files.defaults, chooser: chooser, system: system) { [spoken] in
            spoken.texts.append($0)
        }
        window = StandInWindow(browser)
    }

    private func start(_ devices: [Device] = [phone()]) async throws {
        browser.start()
        queue.send([])
        core.send(devices)
        try await waitUntil { browser.devices.devices == devices && browser.transfers.stage == .open }
    }

    private func send(_ devices: [Device]) async throws {
        core.send(devices)
        try await waitUntil { browser.devices.devices == devices }
    }

    private func choose() async throws -> ChosenFolder.ID {
        chooser.answers = [destination]
        return try #require(try await browser.access.chooseFolder())
    }

    /// The sheet, once the phone was searched.
    private func open() async throws -> SmartImport {
        browser.showImport()
        let model = try #require(browser.smartImport)
        try await waitUntil { if case .finding = model.stage { false } else { true } }
        return model
    }

    /// Open, with a destination.
    private func ready() async throws -> SmartImport {
        let folder = try await choose()
        let model = try await open()
        model.destination = folder
        return model
    }

    private func found(_ model: SmartImport) -> ImportSummary? {
        if case .found(_, let summary) = model.stage { summary } else { nil }
    }

    @Test("The shortcut works only while the window is in front, and the command needs a phone")
    func command() async throws {
        try await start([])
        #expect(browser.importSource == nil)
        browser.showImport()
        #expect(browser.smartImport == nil)

        try await send([phone()])
        window.isKey = false
        browser.showImportIfInFront()
        #expect(browser.smartImport == nil && queue.searches.isEmpty)
        window.isKey = true
        window.dialog = NSWindow()
        browser.showImportIfInFront()
        #expect(browser.smartImport == nil)
        window.dialog = nil
        browser.showImportIfInFront()
        #expect(browser.smartImport != nil)
    }

    @Test("The phone is that of the active pane, then of the other one")
    func source() async throws {
        let tablet = standInDevice(key: "tablet")
        try await start([phone(), phone(key: "tablet", name: "Tablet")])
        browser.pane.show(tablet)
        #expect(browser.importSource == tablet)
        browser.showsTwoPanes = true
        browser.switchPane()
        #expect(browser.pane.isOnMac || browser.pane.device == nil)
        #expect(browser.importSource == tablet)
        browser.showImport()
        #expect(browser.smartImport?.device == tablet && browser.smartImport?.name == "Tablet")
    }

    @Test("Deleting is off every time the sheet opens, and is stored nowhere")
    func deletingIsOff() async throws {
        try await start()
        var model = try await ready()
        #expect(!model.deletesOriginals)
        model.deletesOriginals = true
        await model.start()
        #expect(queue.imports.map(\.deleteOriginals) == [true])
        // The sheet closes by itself.
        #expect(browser.smartImport == nil)
        model = try await open()
        #expect(!model.deletesOriginals && !model.byDay)
        // Neither under this name nor under any other one.
        let stored = files.defaults.persistentDomain(forName: "\(files.path)/settings") ?? [:]
        #expect(!stored.keys.contains { $0.localizedCaseInsensitiveContains("delete") })
        #expect(!stored.values.contains { $0 as? Bool == true })
    }

    @Test("What was counted is imported as the sheet shows it, and the folder is remembered")
    func starting() async throws {
        try await start()
        let photos = StandInPhotos()
        queue.found = .success(photos)
        let model = try await open()
        #expect(model.destination == nil && !model.canStart)
        model.destination = try await choose()
        model.byDay = true
        await model.start()
        #expect(queue.imports == [.init(photos: ObjectIdentifier(photos), folder: destination, byDay: true, deleteOriginals: false)])
        #expect(browser.smartImport == nil)
        #expect(browser.preferences.importFolder == model.destination)
        #expect(try await open().destination == model.destination)

        // A folder that was removed isn't replaced by another one.
        browser.closeImport()
        browser.access.remove(try #require(model.destination))
        #expect(try await open().destination == nil)
    }

    @Test("A phone that was connected again is counted again, and deleting is off again")
    func reconnected() async throws {
        try await start()
        let model = try await ready()
        model.deletesOriginals = true
        try await send([phone(connections: 2)])
        #expect(!model.deletesOriginals)
        try await waitUntil { found(model) != nil }
        #expect(queue.searches.count == 2)

        // Another memory card, too. Free space alone changes nothing.
        model.deletesOriginals = true
        let used = storage()
        let other = DeviceStorage(
            id: used.id, name: used.name, isRemovable: used.isRemovable, capacity: used.capacity, free: used.free - 1, shares: .allFiles
        )
        try await send([phone(.ready(storages: [other]), connections: 2)])
        #expect(queue.searches.count == 2 && model.deletesOriginals)
        try await send([phone(.ready(storages: [storage(), storage(2, isRemovable: true)]), connections: 2)])
        try await waitUntil { queue.searches.count == 3 }
        #expect(!model.deletesOriginals)
    }

    @Test("A phone that is locked or gone has nothing to import, until it is back")
    func gone() async throws {
        try await start()
        queue.holdsSearches = true
        browser.showImport()
        let model = try #require(browser.smartImport)
        try await waitUntil { queue.searches.count == 1 }
        try await send([phone(.notReady)])
        try await waitUntil { queue.cancelledSearches == 1 }
        guard case .unusable(.notReady) = model.stage else { Issue.record("Not locked"); return }
        try await send([])
        guard case .unusable(nil) = model.stage else { Issue.record("Not gone"); return }
        #expect(!model.canStart)

        queue.holdsSearches = false
        try await send([phone(connections: 2)])
        try await waitUntil { found(model) != nil }
        #expect(queue.searches.count == 2)
    }

    @Test("Closing the sheet ends the search")
    func closing() async throws {
        try await start()
        queue.holdsSearches = true
        browser.showImport()
        let model = try #require(browser.smartImport)
        try await waitUntil { queue.searches.count == 1 }
        browser.closeImport()
        try await waitUntil { queue.cancelledSearches == 1 }
        try await send([phone(connections: 2)])
        #expect(browser.smartImport == nil && queue.searches.count == 1)
        guard case .over = model.stage else { Issue.record("Still open"); return }
    }

    @Test("Nothing is started if the phone, the folder, an option or the sheet changes meanwhile")
    func changedWhileStarting() async throws {
        try await start()
        let model = try await ready()
        let folder = model.destination
        let changes: [@MainActor () -> Void] = [
            { model.deletesOriginals = true },
            { model.byDay = true },
            { model.destination = nil },
            { model.find() },
            { browser.closeImport() },
        ]
        for change in changes {
            try await waitUntil { found(model) != nil }
            model.destination = folder
            model.deletesOriginals = false
            model.byDay = false
            queue.whileAskingForSpace = change
            await model.start()
            #expect(queue.imports.isEmpty)
        }
    }

    @Test("Without enough space, also for what waits in the queue, nothing is started")
    func space() async throws {
        try await start()
        let model = try await ready()
        queue.free = 999
        await model.start()
        #expect(queue.imports.isEmpty && model.problem != nil)

        // Enough for the photos alone.
        queue.free = 1000
        queue.send([transfer(1, macFolder: "\(destination)/2026-07-01", bytes: 40, totalBytes: 100)])
        try await waitUntil { !browser.transfers.items.isEmpty }
        #expect(await browser.transfers.bytesToCome(onDriveOf: destination) == 60)
        await model.start()
        #expect(queue.imports.isEmpty && model.problem != nil)
        queue.free = 1060
        await model.start()
        #expect(queue.imports.count == 1 && browser.smartImport == nil)
    }

    @Test("A folder that is gone is asked for, and another one is shown before anything goes there")
    func folderGone() async throws {
        try await start()
        let model = try await ready()
        let old = model.destination
        let other = try files.makeFolder("Other")
        try files.delete("Photos")
        // Cancel.
        await model.start()
        #expect(queue.imports.isEmpty && chooser.requests.count == 2)
        chooser.answers = [other]
        await model.start()
        #expect(queue.imports.isEmpty && model.destination != old && model.problem == ImportWording.otherFolder)
        #expect(browser.access.folders.first { $0.id == model.destination }?.path == other)
        await model.start()
        #expect(queue.imports.map(\.folder) == [other] && browser.smartImport == nil)
    }

    @Test("A failed search says why, and can be tried again")
    func failing() async throws {
        try await start()
        for error in [ImportFindError.HistoryNewer, .HistoryInUse, .Device(reason: .NotReady), .Internal] {
            queue.found = .failure(error)
            let model = try await open()
            guard case .failed(let text) = model.stage else { Issue.record("No problem"); return }
            #expect(text?.isEmpty == false && !model.canStart)
            queue.found = .success(StandInPhotos())
            model.lookAgain()
            try await waitUntil { found(model) != nil }
            browser.closeImport()
        }
    }

    @Test("No folder dialog opens when a slow drive fails after the sheet was closed")
    func slowDriveAfterClosing() async throws {
        try await start()
        let model = try await ready()
        let gate = Gate()
        system.change { [destination] state in
            state.gates[destination] = gate
            state.error = .fileNoSuchFile
        }
        let asked = system.now.resolved.count
        let starting = Task { await model.start() }
        try await waitUntil { system.now.resolved.count > asked }
        browser.closeImport()
        gate.open()
        await starting.value
        #expect(chooser.requests.count == 1 && queue.imports.isEmpty && model.problem == nil)
    }

    @Test("A problem of a start that nobody waits for is not told")
    func lateProblem() async throws {
        try await start()
        let folder = try await choose()
        let changes: [@MainActor (SmartImport) -> Void] = [{ $0.find() }, { _ in browser.closeImport() }]
        for change in changes {
            let model = try await open()
            model.destination = folder
            queue.spaceError = .Folder(detail: standInDetail(text: "gone"))
            queue.whileAskingForSpace = { change(model) }
            let before = spoken.texts.count
            await model.start()
            #expect(model.problem == nil)
            #expect(!spoken.texts.dropFirst(before).contains(FolderProblem.notReadable.explanation))
            browser.closeImport()
        }
    }

    @Test("A search that was stopped, as when the app quits, says nothing")
    func stopped() async throws {
        try await start()
        queue.found = .failure(.Stopped)
        let before = spoken.texts.count
        let model = try await open()
        guard case .failed(nil) = model.stage else { Issue.record("Something is said"); return }
        #expect(spoken.texts.count == before)
        #expect(ImportWording.problem(ImportFindError.Stopped, name: "Pixel") == nil)
        #expect(ImportWording.problem(ImportFindError.Internal, name: "Pixel") != nil)
    }

    @Test("A folder that is removed while the sheet is open is no destination any more")
    func removed() async throws {
        try await start()
        let model = try await ready()
        browser.access.remove(try #require(model.destination))
        #expect(model.destination == nil && !model.canStart)
    }

    @Test("A search that answers too late doesn’t replace a newer one")
    func lateSearch() async throws {
        try await start()
        queue.holdsSearches = true
        queue.ignoresCancellation = true
        queue.found = .success(StandInPhotos(files: 1))
        browser.showImport()
        let model = try #require(browser.smartImport)
        try await waitUntil { queue.searches.count == 1 }
        queue.found = .success(StandInPhotos(files: 2))
        try await send([phone(connections: 2)])
        try await waitUntil { queue.searches.count == 2 }
        queue.answerSearch(1)
        try await waitUntil { found(model)?.files == 2 }
        queue.answerSearch(0)
        try await waitUntil { queue.returnedSearches == 2 }
        // Everything that the answer passes through runs on this actor.
        for _ in 0..<100 { await Task.yield() }
        #expect(found(model)?.files == 2)
    }

    @Test("Nobody is told that everything is imported if nothing was, or something was left out")
    func nothingNew() {
        func summary(
            incomplete: UInt64 = 0, waiting: UInt64 = 0, imported: UInt64 = 5, other: UInt64 = 0
        ) -> ImportSummary {
            StandInPhotos(
                files: 0, photos: 0, videos: 0, bytes: 0, incompleteFolders: incomplete, waiting: waiting,
                imported: imported, otherFiles: other
            ).summary()
        }
        func text(_ summary: ImportSummary) -> String { ImportWording.nothing(summary, name: "Pixel") }
        #expect(text(summary()).contains("Everything"))
        // Nothing was ever imported: no camera folder, or an empty one.
        #expect(text(summary(imported: 0)).contains("No photos or videos found on"))
        #expect(text(summary(imported: 0)).contains("Pixel"))
        for other in [summary(incomplete: 1), summary(waiting: 2), summary(other: 3), summary(imported: 0, other: 3)] {
            #expect(!ImportWording.spoken(other, name: "Pixel").contains("Everything"))
            #expect(!ImportWording.notes(other).isEmpty)
        }
    }

    /// Draws the sheet. To look at the pictures, set the variable FERRY_PICTURES to a folder.
    private func draw(_ model: SmartImport, _ name: String, dark: Bool = false, direction: LayoutDirection = .leftToRight) throws -> NSSize {
        let view = ImportView(model: model, access: browser.access, close: {})
            .environment(\.layoutDirection, direction)
            .background(Color(nsColor: .windowBackgroundColor))
        let host = NSHostingView(rootView: view)
        host.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        if let folder = ProcessInfo.processInfo.environment["FERRY_PICTURES"] {
            try picture.representation(using: .png, properties: [:])?.write(to: URL(filePath: "\(folder)/\(name).png"))
        }
        return host.frame.size
    }

    @Test("The sheet is drawn in each state, and keeps its width")
    func drawing() async throws {
        try await start([phone(name: String(repeating: "A very long name ", count: 8))])
        queue.holdsSearches = true
        browser.showImport()
        var model = try #require(browser.smartImport)
        #expect(try draw(model, "import-finding").width == 460)
        browser.closeImport()
        queue.holdsSearches = false

        queue.found = .success(StandInPhotos(files: 130, photos: 120, videos: 8, bytes: 2_400_000_000, incompleteFolders: 1, waiting: 3, isHistoryDamaged: true))
        model = try await ready()
        model.deletesOriginals = true
        queue.free = 1
        await model.start()
        #expect(try draw(model, "import-found").width == 460)
        #expect(try draw(model, "import-found-dark", dark: true).width == 460)
        #expect(try draw(model, "import-found-rtl", direction: .rightToLeft).width == 460)
        browser.closeImport()

        queue.found = .success(StandInPhotos(files: 0, photos: 0, videos: 0, bytes: 0))
        #expect(try draw(await open(), "import-nothing").width == 460)
        browser.closeImport()
        queue.found = .failure(.HistoryNewer)
        #expect(try draw(await open(), "import-failed").width == 460)
    }
}
