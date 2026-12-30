// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

@testable import Ferry

/// What fills a phone, and its largest files (STO-1 to STO-8).
@MainActor
@Suite("Storage", .timeLimit(.minutes(1)))
struct StorageTests {
    private let files: TemporaryFolder
    private let core = StandInCore()
    private let chooser = FakeChooser()
    private let browser: BrowserModel
    private let spoken = Spoken()
    private let mega: UInt64 = 1_000_000

    @MainActor
    private final class Spoken { var texts: [String] = [] }

    init() throws {
        files = try TemporaryFolder()
        browser = BrowserModel(core: core, defaults: files.defaults, chooser: chooser) { [spoken] in spoken.texts.append($0) }
        browser.isInFront = { _ in true }
        core.set(folder("/"), .init(pages: [[directory("DCIM"), directory("Download")]]))
        core.set(folder("/DCIM"), ["a.mp4", "b.jpg", ".c.mp4"])
        core.filesOnStorage = [
            usageFile("/DCIM/a.mp4", 900 * mega), usageFile("/DCIM/b.jpg", 3 * mega, .photo),
            usageFile("/Download/d.zip", 600 * mega, .archive), usageFile("/DCIM/.c.mp4", 120 * mega),
        ]
    }

    private func start(_ storages: [DeviceStorage] = [storage()]) async throws {
        browser.start()
        core.queue.send([])
        try await send(phone(.ready(storages: storages)))
        try await waitUntil { browser.transfers.stage == .open && browser.pane.contents?.isSettled == true }
    }

    private func send(_ device: Device) async throws {
        core.send([device])
        try await waitUntil { browser.devices.devices == [device] }
    }

    private func low(_ free: UInt64 = 1) -> DeviceStorage { storage(free: free) }

    private func open() async throws -> (StorageModel, StandInReader) {
        browser.isShowingStorage = true
        let model = try #require(browser.storage)
        let reader = try #require(core.storageReaders.last)
        try await waitUntil { reader.reads == 1 }
        reader.send(.complete)
        try await waitUntil { model.progress == .complete && model.files.count == 4 }
        return (model, reader)
    }

    private func names(_ model: StorageModel) -> [String] { model.files.map(\.entry.name) }

    private func select(_ names: [String], in model: StorageModel) {
        model.selection = Set(model.files.filter { names.contains($0.entry.name) }.map(\.id))
        #expect(model.usable.count == names.count)
    }

    // MARK: Reading

    @Test("Sizes appear while the phone is read, and reading can be stopped and continued")
    func reading() async throws {
        try await start()
        browser.isShowingStorage = true
        let model = try #require(browser.storage)
        let reader = try #require(core.storageReaders.last)
        try await waitUntil { reader.reads == 1 }
        reader.send(.reading)
        try await waitUntil { model.count == 4 && model.files.count == 4 }
        #expect(model.progress == .reading)
        #expect(StoragePart.all(of: model).contains { $0.kind == .notRead && $0.size == 113_000 * mega - 1623 * mega })
        model.stop()
        #expect(model.progress == .stopped && reader.pauses == 1)
        model.resume()
        try await waitUntil { reader.reads == 2 }
        reader.send(.givesWay)
        #expect(model.progress == .reading)
        reader.send(.complete)
        try await waitUntil { model.progress == .complete }
        #expect(spoken.texts.last == StorageText.finished)
        let parts = StoragePart.all(of: model)
        #expect(parts.map(\.kind).suffix(2) == [.rest, .free])
        #expect(parts.reduce(0) { $0 + $1.size } == model.storage.capacity)
        #expect(names(model) == ["a.mp4", "d.zip", ".c.mp4", "b.jpg"])
        #expect(core.checks == 0)
    }

    @Test("It reads only while the view is open, and keeps what it has found")
    func closed() async throws {
        try await start()
        let (model, reader) = try await open()
        reader.send(.reading)
        try await waitUntil { model.progress == .reading }
        browser.leaveStorage()
        #expect(browser.storage == nil && reader.pauses == 1)
        browser.isShowingStorage = true
        #expect(browser.storage === model && core.storageReaders.count == 1 && model.count == 4)
        try await waitUntil { reader.reads == 2 }
        // Once something was changed on the phone, that isn't right any more.
        browser.leaveStorage()
        browser.changes.changed(.phone(folder("/DCIM")))
        browser.isShowingStorage = true
        #expect(browser.storage !== model && core.storageReaders.count == 2)
    }

    @Test("A stopped reading stays stopped when the phone comes back")
    func comesBack() async throws {
        try await start()
        let (model, reader) = try await open()
        reader.send(.failed(reason: .Disconnected))
        try await waitUntil { model.progress == .stopped }
        #expect(core.checks == 1)
        try await send(phone(.notReady))
        #expect(model.problem == .device(.notReady))
        #expect(reader.reads == 1)
        try await send(phone(connections: 2))
        #expect(model.problem == nil)
        try await waitUntil { reader.reads == 2 }
        // Nothing else begins it again, or it could try for ever.
        try await send(phone(connections: 2, checks: 5))
        model.stop()
        try await send(phone(connections: 3))
        try await Task.sleep(for: .milliseconds(20))
        #expect(reader.reads == 2 && model.count == 4)
    }

    @Test("Another card, or another choice of what is shared, begins from nothing", arguments: [0, 1, 2])
    func otherStorage(change: Int) async throws {
        try await start()
        let (model, reader) = try await open()
        select(["a.mp4"], in: model)
        model.type = .video
        let other = [storage(capacity: 1), storage(shares: .photos), storage(7)][change]
        core.filesOnStorage = [usageFile("/x.jpg", 5, .photo)]
        try await send(phone(.ready(storages: [other]), connections: change == 2 ? 2 : 1))
        // A different card with the same number isn't the one that the user has opened.
        if change == 0 {
            #expect(model.problem == nil && model.files.isEmpty && model.usage == nil)
            return
        }
        #expect(model.files.isEmpty && model.selection.isEmpty && core.storageReaders.count == 2)
        let new = try #require(core.storageReaders.last)
        #expect(new !== reader && new.storage == other.id)
        try await waitUntil { new.reads == 1 }
    }

    // MARK: Filters

    @Test("Filters and the search field ask the core, and only the latest answer counts")
    func filters() async throws {
        try await start()
        let (model, reader) = try await open()
        model.quick = .large
        try await waitUntil { names(model) == ["a.mp4", "d.zip", ".c.mp4"] }
        model.least = StorageModel.sizes[1]
        model.type = .video
        try await waitUntil { names(model) == ["a.mp4"] }
        #expect(model.matching.count == 1 && model.matching.size == 900 * mega)
        select(["a.mp4"], in: model)
        model.showAll()
        browser.query = "jpg"
        try await waitUntil { names(model) == ["b.jpg"] }
        // What nobody sees is never deleted.
        #expect(model.selection.isEmpty && !browser.canDeleteSelection)
        #expect(browser.pane.query.isEmpty)
        for (quick, place) in [(StorageModel.Quick.downloads, UsagePlace.downloads), (.screenshots, .screenshots)] {
            model.quick = quick
            try await waitUntil { reader.filters.last?.place == place }
        }
        model.quick = .old
        try await waitUntil { reader.filters.last?.unchangedSince != nil }
    }

    @Test("A year ago, also on 29 February")
    func aYear() throws {
        let zone = try #require(TimeZone(identifier: "UTC"))
        let day = Date(timeIntervalSince1970: 1_835_438_400) // 29 February 2028
        let before = try #require(StorageModel.aYear(before: day, in: zone))
        #expect((before.year, before.month, before.day, before.hour) == (2027, 2, 28, 12))
    }

    @Test("Long lists are shown in parts")
    func more() async throws {
        core.filesOnStorage = (0..<450).map { usageFile("/f\($0).mp4", UInt64(1000 - $0)) }
        try await start()
        browser.isShowingStorage = true
        let model = try #require(browser.storage)
        try #require(core.storageReaders.last).send(.complete)
        try await waitUntil { model.files.count == 200 }
        #expect(model.hasMore && model.matching.count == 450)
        model.showMore()
        try await waitUntil { model.files.count == 400 }
        model.showMore()
        try await waitUntil { model.files.count == 450 }
        #expect(!model.hasMore)
        model.query = "f1"
        try await waitUntil { model.files.count == 111 }
    }

    // MARK: Using the files

    @Test("Files are deleted with the usual question, each in its own folder")
    func delete() async throws {
        try await start()
        let (model, reader) = try await open()
        select(["a.mp4", "d.zip"], in: model)
        #expect(browser.canDeleteSelection)
        browser.askToDelete(in: model)
        guard case .delete(let dialog) = browser.changes.dialog else { throw CancellationError() }
        #expect(dialog.isForever && dialog.items.count == 2)
        let checks = core.checks
        await browser.changes.confirm(dialog)
        #expect(core.changes == ["delete /DCIM a.mp4", "delete /Download d.zip"] && core.deleters == 1)
        try await waitUntil { reader.forgotten == ["/DCIM/a.mp4", "/Download/d.zip"] && names(model) == [".c.mp4", "b.jpg"] }
        #expect(core.checks == checks + 1)
        // The keyboard goes on from there.
        try await waitUntil { model.selected.map(\.entry.name) == [".c.mp4"] }
        #expect(browser.storage === model)
    }

    @Test("What couldn't be deleted stays in the list")
    func notDeleted() async throws {
        try await start()
        let (model, reader) = try await open()
        select(["a.mp4", "d.zip"], in: model)
        core.changeErrors["a.mp4"] = ChangeError.Failed(reason: .Changed)
        browser.askToDelete(in: model)
        guard case .delete(let dialog) = browser.changes.dialog else { throw CancellationError() }
        await browser.changes.confirm(dialog)
        #expect(browser.changes.problem != nil)
        try await waitUntil { reader.forgotten == ["/Download/d.zip"] && names(model) == ["a.mp4", ".c.mp4", "b.jpg"] }
    }

    @Test("Nothing is deleted from another phone or card than the one the user saw", arguments: [true, false])
    func deleteElsewhere(isWorking: Bool) async throws {
        try await start()
        let (model, _) = try await open()
        select(["a.mp4", "d.zip"], in: model)
        browser.askToDelete(in: model)
        guard case .delete(let dialog) = browser.changes.dialog else { throw CancellationError() }
        if isWorking {
            // It is connected again after the first one.
            core.whileChanging = { [core] _ in core.send([phone(connections: 2)]) }
            core.changeDelay = .milliseconds(100)
            await browser.changes.confirm(dialog)
            #expect(core.changes == ["delete /DCIM a.mp4"])
        } else {
            try await send(phone(connections: 2))
            await browser.changes.confirm(dialog)
            #expect(core.changes.isEmpty)
        }
        #expect(browser.changes.dialog == nil && browser.changes.problem != nil)
    }

    @Test("Files are copied to the Mac, each from its own folder")
    func copy() async throws {
        chooser.answers = [try files.makeFolder("Copies")]
        try await start()
        let (model, _) = try await open()
        #expect(!browser.canCopySelectionToMac)
        select(["a.mp4", "d.zip"], in: model)
        #expect(browser.canCopySelectionToMac)
        // There is no command for this.
        browser.copySelection(moves: true)
        browser.copySelection(moves: false)
        try await waitUntil { !core.queue.added.isEmpty }
        let added = core.queue.added
        #expect(added.count == 1 && added[0].moves == false)
        let paths = added[0].items.compactMap { item in
            if case .toMac(let original, _, _, _) = item { original.text() } else { nil }
        }
        #expect(paths == ["/DCIM/a.mp4", "/Download/d.zip"])
    }

    @Test("A file is shown in its folder, also a hidden one", arguments: [true, false])
    func show(twoPanes: Bool) async throws {
        try await start()
        browser.showsTwoPanes = twoPanes
        if twoPanes { browser.activate(.leading) }
        let (model, _) = try await open()
        let item = try #require(model.files.first { $0.entry.name == ".c.mp4" })
        browser.showInFolder(item)
        #expect(browser.storage == nil && browser.active == .trailing && browser.preferences.showsHidden)
        try await waitUntil { browser.pane.contents?.folder == folder("/DCIM") && browser.pane.contents?.isSettled == true }
        try await waitUntil { browser.pane.contents?.selectedItems.map(\.entry.name) == [".c.mp4"] }
    }

    @Test("With photos only, the rest is counted together and nothing can be deleted")
    func photosOnly() async throws {
        try await start([storage(shares: .photos)])
        let (model, _) = try await open()
        #expect(model.types.map(\.fileType) == [.photo, .video])
        #expect(StoragePart.all(of: model).contains { $0.name == StorageText.rest(isOnPhone: true, hasOnlyPhotos: true) })
        select(["a.mp4"], in: model)
        #expect(!browser.canDeleteSelection && browser.canCopySelectionToMac && browser.whyReadOnly != nil)
        browser.askToDelete(in: model)
        #expect(browser.changes.dialog == nil && browser.changes.problem?.text == model.whyReadOnly)
    }

    // MARK: In the window

    @Test("Commands are never about the panes behind it")
    func covered() async throws {
        try await start()
        let pane = browser.pane
        let contents = try #require(pane.contents)
        contents.select(Set(contents.shown.map(\.id)))
        #expect(browser.canDeleteSelection && browser.quickLook.canShow && browser.canMakeFolder && !browser.canGoBack)
        _ = try await open()
        #expect(!browser.canDeleteSelection && !browser.canRenameSelection && !browser.canMakeFolder && !browser.quickLook.canShow)
        #expect(!pane.canOpenSelection && !pane.canGoUp && pane.itemsToCopy.isEmpty && !browser.canCopySelectionToMac)
        #expect(browser.place == nil && browser.canGoBack && browser.importSource == standInDevice(key: "pixel"))
        browser.deleteSelection()
        browser.copyFromMac()
        browser.goBack()
        #expect(browser.storage == nil && browser.canDeleteSelection && browser.place != nil)
        #expect(browser.changes.dialog == nil && core.queue.added.isEmpty && chooser.requests.isEmpty)
        // A click in the sidebar leaves it too.
        browser.isShowingStorage = true
        browser.go(to: .device(standInDevice(key: "pixel")))
        #expect(browser.storage == nil)
    }

    @Test("The hint about little space can be hidden, until there is enough again")
    func hint() async throws {
        #expect(!low(12_800 * mega).isLow && low(12_799 * mega).isLow)
        try await start([low()])
        #expect(browser.isLow(browser.pane))
        browser.hideLow(browser.pane)
        #expect(!browser.isLow(browser.pane))
        try await send(phone(.notReady))
        try await send(phone(.ready(storages: [low(2)])))
        #expect(!browser.isLow(browser.pane))
        try await send(phone())
        try await send(phone(.ready(storages: [low()])))
        #expect(browser.isLow(browser.pane))
        browser.showStorage(low(), of: standInDevice(key: "pixel"), quick: .large)
        #expect(browser.storage?.quick == .large)
    }

    @Test("The view fits in small and large windows", arguments: [CGSize(width: 440, height: 480), CGSize(width: 1000, height: 700)])
    func draw(size: CGSize) async throws {
        try await start([low(3000 * mega), storage(2, name: "SD card", isRemovable: true)])
        let (model, reader) = try await open()
        for state in [UsageState.complete, .reading, .paused] {
            reader.send(state, unreadable: 2)
            if state == .paused { model.stop() }
            try await waitUntil { model.usage?.state == state }
            select(state == .complete ? ["a.mp4"] : [], in: model)
            model.quick = state == .reading ? .large : .old
            let view = StorageView(model: model, browser: browser).frame(width: size.width, height: size.height)
            for (scheme, direction) in [(ColorScheme.light, LayoutDirection.leftToRight), (.dark, .leftToRight), (.light, .rightToLeft)] {
                let shown = view.background(.background).environment(\.colorScheme, scheme).environment(\.layoutDirection, direction)
                try save(try render(shown, size: size), "storage-\(Int(size.width))-\(state)-\(scheme)-\(direction)")
            }
        }
    }

    private func render(_ view: some View, size: CGSize) throws -> NSBitmapImageRep {
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: size)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        #expect(host.fittingSize.width <= size.width)
        // Without a height of its own, nothing may be cut off.
        #expect(host.fittingSize.height <= size.height)
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        return picture
    }

    private func save(_ picture: NSBitmapImageRep, _ name: String) throws {
        guard let folder = ProcessInfo.processInfo.environment["FERRY_PICTURES"] else { return }
        try picture.representation(using: .png, properties: [:])?.write(to: URL(filePath: "\(folder)/\(name).png"))
    }
}
