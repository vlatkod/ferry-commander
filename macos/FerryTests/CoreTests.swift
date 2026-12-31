// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AVFoundation
import Foundation
import os
import Testing

/// Uses the Rust core through Swift, with a virtual phone.
///
/// One at a time, because each test has a device manager and every manager opens all phones.
@Suite(.serialized, .timeLimit(.minutes(1)))
struct CoreTests {
    @Test("A folder on a phone is listed, whatever the names are")
    func listsFolder() async throws {
        // Swift strings can lose or change some of these: a byte order mark at the start, an
        // accent written as a letter of its own, invisible and control characters.
        let names = ["\u{FEFF}mark", "e\u{301}", "写真 😀", "line\nbreak", "\u{202E}gpj.exe", "a:b", " "]
        try await withPhone(files: names.map { "Download/\($0)" }) { phone in
            let entries = try await phone.entries(of: "/Download")

            #expect(Set(entries.map { Array($0.name.utf8) }) == Set(names.map { Array($0.utf8) }))
            #expect(entries.allSatisfy { $0.kind == .file(size: 1) })
            let top = try await phone.entries(of: "/")
            #expect(top.map(\.kind) == [.folder])

            // The name also has to get back to the phone unchanged.
            let marked = try DevicePath(text: "/Download").child(name: "\u{FEFF}mark")
            try await phone.session.rename(marked, to: "found", on: phone.storage)
            #expect(phone.has("Download/found"))
        }
    }

    @Test("Every loop over a large folder gets all of it, also after another one stopped early")
    func pages() async throws {
        let names = (0..<450).map(String.init)
        try await withPhone(files: names) { phone in
            let pages = phone.session.pages(of: try DevicePath(text: "/"), on: phone.storage)
            for try await page in pages {
                #expect(page.entries.count < names.count)
                break
            }

            async let first = phone.entries(of: "/")
            async let second = phone.entries(of: "/")
            for entries in try await [first, second] {
                #expect(entries.map(\.name).sorted() == names.sorted())
            }
        }
    }

    @Test("Problems arrive as cases, not as text")
    func errors() async throws {
        try await withPhone(files: ["file", "folder/inner"]) { phone in
            let (session, storage) = (phone.session, phone.storage)
            await #expect(throws: DeviceError.NotFound) { try await phone.entries(of: "/missing") }
            await #expect(throws: DeviceError.NotAFolder) { try await phone.entries(of: "/file") }
            #expect(throws: DeviceError.InvalidPath) { try DevicePath(text: "/a/../b") }
            #expect(throws: DeviceError.InvalidPath) { try DevicePath(text: "/a").child(name: "b/c") }

            let file = try DevicePath(text: "/file")
            await #expect(throws: ChangeError.Name(reason: .Taken)) {
                try await session.rename(file, to: "FOLDER", on: storage)
            }
            await #expect(throws: ChangeError.StorageRoot) {
                try await session.delete(try DevicePath(text: "/"), on: storage)
            }
            await #expect(throws: ChangeError.Failed(reason: .NotFound)) {
                try await session.delete(try DevicePath(text: "/missing"), on: storage)
            }
            #expect(phone.has("file") && phone.has("folder/inner"))
        }
        try await withPhone(files: ["file"], isReadOnly: true) { phone in
            let abilities = try await phone.session.abilities(of: phone.storage)
            #expect(abilities.isReadOnly)
            await #expect(throws: ChangeError.ReadOnly) {
                try await phone.session.delete(try DevicePath(text: "/file"), on: phone.storage)
            }
        }
    }

    @Test("Names are checked with the core's rules")
    func checksNames() async throws {
        try await checkName(name: "Café", others: ["Cafe"])
        await #expect(throws: NameError.Taken) { try await checkName(name: "a", others: ["A"]) }
        await #expect(throws: NameError.Forbidden(character: "\0")) {
            try await checkName(name: "a\0b", others: [])
        }
    }

    @Test("Cancelling a task doesn't abandon its request, and the phone still answers")
    func cancelledTask() async throws {
        try await withPhone(files: ["a", "b"], answerDelay: 300) { phone in
            let (session, storage) = (phone.session, phone.storage)
            let deletion = Task { try await session.delete(try DevicePath(text: "/a"), on: storage) }
            // The phone has made the change now, but still owes the answer.
            while phone.has("a") { await Task.yield() }
            let reading = Task { try await session.storages() }
            reading.cancel()
            deletion.cancel()

            await #expect(throws: CancellationError.self) { try await reading.value }
            // The result of a change is never lost.
            try await deletion.value
            let left = try await phone.entries(of: "/")
            #expect(left.map(\.name) == ["b"])
        }
    }

    @Test("A change isn't started by a task that was cancelled before")
    func cancelledBeforeChange() async throws {
        try await withPhone(files: ["a"]) { phone in
            let (session, storage) = (phone.session, phone.storage)
            let deletion = Task {
                while !Task.isCancelled { await Task.yield() }
                try await session.delete(try DevicePath(text: "/a"), on: storage)
            }
            deletion.cancel()

            await #expect(throws: CancellationError.self) { try await deletion.value }
            #expect(phone.has("a"))
        }
    }

    @Test("Waiting stops at once when the task is cancelled, and the request goes on")
    func stopsWaiting() async throws {
        let (begun, begin) = AsyncStream<Void>.makeStream()
        let (allowed, allow) = AsyncStream<Void>.makeStream()
        let (ended, end) = AsyncStream<Bool>.makeStream()
        let task = Task {
            try await waitUnlessCancelled { _ in
                begin.finish()
                for await _ in allowed {}
                end.yield(Task.isCancelled)
            }
        }
        for await _ in begun {}
        task.cancel()

        // This would wait for ever if it waited for the request.
        await #expect(throws: CancellationError.self) { try await task.value }
        allow.finish()
        let wasCancelled = await ended.first { _ in true }
        #expect(wasCancelled == false)
    }

    @Test("A cancelled task withdraws a read that waits behind a change")
    func withdrawnRead() async throws {
        try await withPhone(files: ["a"], answerDelay: 1000) { phone in
            let (session, storage) = (phone.session, phone.storage)
            let (ended, end) = AsyncStream<String>.makeStream()
            let (asked, ask) = AsyncStream<Void>.makeStream()
            let deletion = Task {
                try await session.delete(try DevicePath(text: "/a"), on: storage)
                end.yield("change")
            }
            while phone.has("a") { await Task.yield() }
            let reading = Task {
                try await waitUnlessCancelled { cancellation in
                    ask.finish()
                    await #expect(throws: DeviceError.Internal) {
                        try await session.core.storages(cancellation: cancellation)
                    }
                    end.yield("read")
                }
            }
            for await _ in asked {}
            reading.cancel()

            #expect(await ended.first { _ in true } == "read")
            try await deletion.value
        }
    }

    @Test("Quitting can be given up while a phone is busy, and waits again when it is asked again")
    func quitAnyway() async throws {
        try await withPhone(files: ["a"], answerDelay: 1000) { phone in
            let (session, storage, devices) = (phone.session, phone.storage, phone.devices)
            let isDeleted = OSAllocatedUnfairLock(initialState: false)
            try await withThrowingTaskGroup(of: Void.self) { group in
                group.addTask {
                    try await session.delete(try DevicePath(text: "/a"), on: storage)
                    isDeleted.withLock { $0 = true }
                }
                while phone.has("a") { await Task.yield() }
                let quitting = Task { try await devices.shutDown() }
                quitting.cancel()
                await #expect(throws: CancellationError.self) { try await quitting.value }
                #expect(!isDeleted.withLock { $0 })
                try await group.waitForAll()
                try await devices.shutDown()
            }
        }
    }

    @Test("Names that only look the same stay two entries")
    func similarNames() async throws {
        // Swift's own `==` says that these are equal.
        let names = ["\u{E9}", "e\u{301}"]
        let entries = names.map { FolderEntry(name: $0, kind: .folder, modified: nil) }
        #expect(entries[0] != entries[1])
        #expect(entries[0] == FolderEntry(name: names[0], kind: .folder, modified: nil))
        #expect(Set(entries).count == 2)
        let pages = entries.map { FolderPage(entries: [$0], unreadable: 0, isLast: false) }
        #expect(pages[0] != pages[1] && Set(pages).count == 2)
        #expect(entries.difference(from: entries.reversed()).count == 2)
        let errors = names.map { NameError.Forbidden(character: $0) }
        #expect(errors[0] != errors[1] && Set(errors).count == 2)

        try await withPhone(files: []) { phone in
            let id = phone.storage
            let storages = names.map {
                DeviceStorage(id: id, name: $0, isRemovable: false, capacity: 0, free: 0, shares: .allFiles)
            }
            #expect(storages[0] != storages[1])
            let states = storages.map { DeviceStatus.ready(storages: [$0]) }
            #expect(states[0] != states[1])
            let devices = names.map {
                Device(id: phone.device.id, name: $0, status: .notReady, connections: 1, checks: 0, location: 0)
            }
            #expect(devices[0] != devices[1])
            let snapshots = devices.map { DeviceSnapshot(devices: [$0], error: nil) }
            #expect(snapshots[0] != snapshots[1])
        }
    }

    @Test("Each window follows the devices until its own task is cancelled")
    func twoWindows() async throws {
        try await withPhone(files: []) { phone in
            let devices = phone.devices
            let (seen, see) = AsyncStream<Void>.makeStream()
            let closed = Task {
                for try await _ in devices.snapshots { see.yield() }
            }
            for await _ in seen { break }
            closed.cancel()
            // Ends without an error, although nothing changes on the phone.
            try await closed.value

            async let isUnplugged: Void = phone.waitUntil { $0 == nil }
            phone.unplug()
            try await isUnplugged
            await #expect(throws: DeviceError.Disconnected) { try await phone.session.storages() }
        }
    }

    @Test("Quitting ends every loop and lets nothing begin")
    func shutDown() async throws {
        try await withPhone(files: []) { phone in
            let devices = phone.devices
            let (seen, see) = AsyncStream<Void>.makeStream()
            let window = Task {
                for try await _ in devices.snapshots { see.yield() }
            }
            for await _ in seen { break }
            try await devices.shutDown()

            try await window.value
            // Neither does one that starts now throw an error.
            for try await _ in devices.snapshots { Issue.record("The app is quitting") }
            await #expect(throws: DeviceError.Disconnected) { try await phone.session.storages() }
        }
    }

    @Test("The browser shows the files of a phone, and none after it is unplugged")
    func browser() async throws {
        try await withPhone(files: ["DCIM/Camera/a.jpg", "DCIM/Camera/b.jpg", "Download/c"]) { @MainActor phone in
            let settings = try TemporaryFolder()
            defer { withExtendedLifetime(settings) {} }
            let browser = BrowserModel(core: phone.devices, defaults: settings.defaults) { _ in }
            let pane = browser.pane
            @MainActor func isShown(_ names: [String]) -> Bool {
                pane.contents?.isSettled == true && pane.contents?.shown.map(\.entry.name) == names
            }
            browser.start()
            try await FerryTests.waitUntil { browser.devices.isReady(phone.device.id) }
            browser.go(to: .device(phone.device.id))
            try await FerryTests.waitUntil { isShown(["DCIM", "Download"]) }

            let shortcuts = { @MainActor in browser.shortcuts.shortcuts[phone.device.id] ?? [] }
            try await FerryTests.waitUntil { shortcuts().count == 2 }

            pane.open(try #require(pane.contents?.shown.first))
            try await FerryTests.waitUntil { isShown(["Camera"]) }
            pane.open(try #require(pane.contents?.shown.first))
            try await FerryTests.waitUntil { isShown(["a.jpg", "b.jpg"]) }

            phone.unplug()
            // Nothing reports a virtual phone that goes away.
            phone.devices.checkNow()
            try await FerryTests.waitUntil { pane.screen == .waiting || pane.screen == .disconnected }
            #expect(pane.contents?.shown.isEmpty == true)
        }
    }

    @Test("The browser copies both ways with the real queue, and gives back every folder")
    func copies() async throws {
        try await withPhone(files: ["a.jpg", "b.jpg"]) { @MainActor phone in
            let mac = try TemporaryFolder()
            defer { withExtendedLifetime(mac) {} }
            let photos = try mac.makeFolder("Photos")
            let chooser = FakeChooser(photos)
            let system = FakeFolderSystem()
            let browser = BrowserModel(
                core: phone.devices, defaults: mac.defaults, chooser: chooser, system: system
            ) { _ in }
            browser.start()
            browser.pane.show(phone.device.id)
            try await FerryTests.waitUntil {
                browser.pane.contents?.isSettled == true && browser.transfers.stage == .open
            }
            let shown = try #require(browser.pane.contents)
            let source = try #require(shown.folder)
            await browser.copies.copyToMac(shown.shown, from: source, moves: false)
            #expect(browser.copies.problem == nil)
            try await FerryTests.waitUntil { browser.transfers.totals.clearable == 2 }
            #expect(FileManager.default.fileExists(atPath: "\(photos)/b.jpg") && phone.has("b.jpg"))

            // The same again asks, and the answer replaces nothing.
            chooser.answers = [photos]
            await browser.copies.copyToMac([shown.shown[0]], from: source, moves: false)
            try await FerryTests.waitUntil { browser.transfers.questions.current != nil }
            let conflict = try #require(browser.transfers.questions.current)
            browser.transfers.questions.shown(conflict)
            try await Task.sleep(for: TransferQuestions.pause)
            browser.transfers.answer(conflict, .keepBoth, all: false)
            try await FerryTests.waitUntil { browser.transfers.totals.clearable == 3 }
            #expect(try FileManager.default.contentsOfDirectory(atPath: photos).count == 3)

            try Data("new".utf8).write(to: URL(filePath: "\(photos)/new.txt"))
            await browser.copies.copy([URL(filePath: "\(photos)/new.txt")], into: source)
            try await FerryTests.waitUntil { browser.transfers.totals.clearable == 4 }
            #expect(phone.has("new.txt"))
            // The pane shows it by itself.
            try await FerryTests.waitUntil { shown.shown.contains { $0.entry.name == "new.txt" } }

            // Dragged to the Finder.
            let place = URL(filePath: "\(mac.path)/dropped.jpg")
            try await browser.copies.deliver(shown.shown[0], from: source, to: place)
            #expect(FileManager.default.fileExists(atPath: place.path(percentEncoded: false)))

            // Ejecting has nothing to ask, and every access has ended with its transfer.
            await browser.devices.eject(phone.device.id)
            try await FerryTests.waitUntil { system.now.openScopes == 0 }
        }
    }

    @Test("An import finds what is new, copies it into a folder per day and deletes only what was counted")
    func imports() async throws {
        try await withPhone(files: ["DCIM/Camera/a.jpg", "DCIM/Camera/b.mp4", "other.jpg"]) { @MainActor phone in
            let mac = try TemporaryFolder()
            defer { withExtendedLifetime(mac) {} }
            let photos = try mac.makeFolder("Photos")
            // The import history is next to the folder of the queue.
            let browser = BrowserModel(
                core: phone.devices, defaults: mac.defaults, chooser: FakeChooser(photos),
                queueFolder: "\(mac.path)/Support/queue"
            ) { _ in }
            try await browser.access.chooseFolder()
            browser.start()
            try await FerryTests.waitUntil { browser.devices.isReady(phone.device.id) }
            @MainActor func open() async throws -> (SmartImport, ImportSummary) {
                browser.showImport()
                let model = try #require(browser.smartImport)
                try await FerryTests.waitUntil { if case .finding = model.stage { false } else { true } }
                guard case .found(_, let summary) = model.stage else { throw CancellationError() }
                return (model, summary)
            }
            var (model, summary) = try await open()
            #expect(summary.files == 2 && summary.photos == 1 && summary.videos == 1)
            model.destination = browser.access.folders.first?.id
            model.byDay = true
            model.deletesOriginals = true
            // What arrives after counting stays.
            #expect(FileManager.default.createFile(atPath: "\(phone.folder)/DCIM/Camera/late.jpg", contents: Data([0])))
            await model.start()
            #expect(model.problem == nil && browser.smartImport == nil)
            try await FerryTests.waitUntil { browser.transfers.totals.clearable == 2 }
            #expect(!phone.has("DCIM/Camera/a.jpg") && !phone.has("DCIM/Camera/b.mp4"))
            #expect(phone.has("DCIM/Camera/late.jpg") && phone.has("other.jpg"))
            let days = try FileManager.default.contentsOfDirectory(atPath: photos)
            #expect(days.count == 1)
            let copies = try FileManager.default.contentsOfDirectory(atPath: "\(photos)/\(try #require(days.first))")
            #expect(copies.sorted() == ["a.jpg", "b.mp4"])
            #expect(FileManager.default.fileExists(atPath: "\(mac.path)/Support/cc.alwayscompile.ferrycommander-import-history"))

            (model, summary) = try await open()
            #expect(summary.files == 1 && !model.deletesOriginals)
            #expect(model.destination == browser.access.folders.first?.id)
            browser.closeImport()
            await browser.devices.eject(phone.device.id)
        }
    }

    @Test("A folder is made, renamed and deleted on a phone, and a refused name changes nothing")
    func changing() async throws {
        try await withPhone(files: ["a.jpg", "Trip/b.jpg"]) { phone in
            let top = PhoneFolder(device: phone.device.id, storage: phone.storage, path: try DevicePath(text: "/"))
            let core: any PhoneCore = phone.devices
            try await core.createFolder(named: "New", in: top)
            try await core.rename("New", in: top, to: "Old")
            #expect(phone.has("Old") && !phone.has("New"))
            await #expect(throws: ChangeError.Name(reason: .Taken)) { try await core.rename("a.jpg", in: top, to: "OLD") }
            await #expect(throws: ChangeError.Name(reason: .Taken)) { try await core.createFolder(named: "trip", in: top) }
            let entries = try await phone.entries(of: "/")
            let (trip, file) = (try #require(entries.first { $0.name == "Trip" }), try #require(entries.first { $0.name == "a.jpg" }))
            let delete = try await core.deleter(on: top.device)
            try await delete(trip, top, CoreStop())
            #expect(phone.has("a.jpg") && !phone.has("Trip"))
            // The list is older than the file.
            let old = FolderEntry(name: file.name, kind: .file(size: 5), modified: file.modified)
            await #expect(throws: ChangeError.Failed(reason: .Changed)) { try await delete(old, top, CoreStop()) }
            let stop = CoreStop()
            stop.stop()
            await #expect(throws: ChangeError.Stopped) { try await delete(file, top, stop) }
            #expect(phone.has("a.jpg"))
            // Ejecting ends it for good.
            try await phone.devices.close(phone.device.id)
            await #expect(throws: (any Error).self) { try await delete(file, top, CoreStop()) }
            #expect(phone.has("a.jpg"))
        }
    }

    @Test("What fills a storage is read, and can be deleted")
    func storage() async throws {
        try await withPhone(files: ["a.jpg", "b.mp4"]) { @MainActor phone in
            let files = try TemporaryFolder()
            defer { withExtendedLifetime(files) {} }
            let browser = BrowserModel(core: phone.devices, defaults: files.defaults) { _ in }
            browser.isInFront = { _ in true }
            browser.start()
            try await waitUntil { browser.pane.contents?.isSettled == true && !browser.pane.contents!.shown.isEmpty }
            browser.isShowingStorage = true
            let model = try #require(browser.storage)
            try await waitUntil { model.progress == .complete && model.files.count >= 2 }
            #expect(model.types.first { $0.fileType == .photo }?.count == 1 && model.types.first { $0.fileType == .video }?.count == 1)
            model.query = "B.MP"
            try await waitUntil { model.files.map(\.entry.name) == ["b.mp4"] }
            model.selection = Set(model.files.map(\.id))
            browser.askToDelete(in: model)
            guard case .delete(let dialog) = browser.changes.dialog else { return #expect(Bool(false)) }
            await browser.changes.confirm(dialog)
            #expect(browser.changes.problem == nil && !phone.has("b.mp4") && phone.has("a.jpg"))
            try await waitUntil { model.files.isEmpty && model.types.first { $0.fileType == .video }?.count == 0 }
        }
    }

    @Test("F6 moves a file from the phone to the other pane, and F5 copies it back")
    func otherPane() async throws {
        try await withPhone(files: ["a.jpg", "b.jpg"]) { @MainActor phone in
            let mac = try TemporaryFolder()
            defer { withExtendedLifetime(mac) {} }
            let photos = try mac.makeFolder("Photos")
            let browser = BrowserModel(core: phone.devices, defaults: mac.defaults, chooser: FakeChooser(photos)) { _ in }
            try await browser.access.chooseFolder()
            browser.start()
            browser.showsTwoPanes = true
            let window = StandInWindow(browser)
            defer { withExtendedLifetime(window) {} }
            browser.pane.show(phone.device.id)
            @MainActor func select(_ name: String) async throws {
                try await FerryTests.waitUntil {
                    guard let contents = browser.pane.contents, contents.isSettled,
                          let item = contents.shown.first(where: { $0.entry.name == name })
                    else { return false }
                    contents.select([item.id])
                    return browser.transfers.stage == .open && browser.canCopySelectionToOther
                }
            }
            try await select("a.jpg")
            browser.copySelectionToOther(moves: true)
            try await FerryTests.waitUntil { browser.transfers.totals.clearable == 1 }
            #expect(!phone.has("a.jpg") && phone.has("b.jpg"))
            #expect(FileManager.default.fileExists(atPath: "\(photos)/a.jpg"))

            // Both panes show it by themselves.
            try await FerryTests.waitUntil { browser.pane.contents?.shown.map(\.entry.name) == ["b.jpg"] }
            browser.switchPane()
            try await select("a.jpg")
            browser.copySelectionToOther(moves: false)
            try await FerryTests.waitUntil { browser.transfers.totals.clearable == 2 }
            #expect(phone.has("a.jpg") && FileManager.default.fileExists(atPath: "\(photos)/a.jpg"))
            #expect(browser.copies.problem == nil)
            await browser.devices.eject(phone.device.id)
        }
    }

    @Test("“Replace” replaces the old file, also if the same one was dragged to the Finder before")
    func replacing() async throws {
        try await withPhone(files: ["a.jpg", "b.jpg"]) { @MainActor phone in
            let mac = try TemporaryFolder()
            defer { withExtendedLifetime(mac) {} }
            let photos = try mac.makeFolder("Photos")
            for name in ["a.jpg", "b.jpg"] { try Data("old".utf8).write(to: URL(filePath: "\(photos)/\(name)")) }
            let browser = BrowserModel(
                core: phone.devices, defaults: mac.defaults, chooser: FakeChooser(photos, photos)
            ) { _ in }
            browser.start()
            browser.pane.show(phone.device.id)
            try await FerryTests.waitUntil {
                browser.pane.contents?.isSettled == true && browser.transfers.stage == .open
            }
            let shown = try #require(browser.pane.contents)
            let source = try #require(shown.folder)
            let a = try #require(shown.shown.first { $0.entry.name == "a.jpg" })
            let b = try #require(shown.shown.first { $0.entry.name == "b.jpg" })
            let questions = browser.transfers.questions

            // As long as this one waits for an answer, the queue remembers its copies.
            await browser.copies.copyToMac([b], from: source, moves: false)
            try await FerryTests.waitUntil { questions.current?.name.contains("b.jpg") == true }
            let place = URL(filePath: "\(mac.path)/dropped.jpg")
            try await browser.copies.deliver(a, from: source, to: place)
            await browser.copies.copyToMac([a], from: source, moves: false)
            try await FerryTests.waitUntil { browser.transfers.totals.asking == 2 }

            for (name, answer) in [("b.jpg", Answer.skip), ("a.jpg", .replace)] {
                try await FerryTests.waitUntil { questions.current?.name.contains(name) == true }
                let conflict = try #require(questions.current)
                questions.shown(conflict)
                try await Task.sleep(for: TransferQuestions.pause)
                browser.transfers.answer(conflict, answer, all: false)
            }
            try await FerryTests.waitUntil { browser.transfers.totals.unfinished == 0 || questions.current != nil }
            #expect(questions.current == nil && browser.transfers.totals.failed == 0)
            #expect(try Data(contentsOf: URL(filePath: "\(photos)/a.jpg")) == Data(contentsOf: place))
            #expect(try Data(contentsOf: URL(filePath: "\(photos)/b.jpg")) == Data("old".utf8))
            await browser.devices.eject(phone.device.id)
        }
    }

    @Test("Printing a device doesn't show its serial number")
    func descriptions() async throws {
        try await withPhone(files: []) { phone in
            var text = "\(phone.device) \(String(reflecting: phone.device))"
            dump(phone.device, to: &text)

            #expect(text.contains(phone.device.name ?? "no name"))
            #expect(!text.contains("serial"))
        }
    }
}

extension CoreTests {
    @Test("A preview comes from the phone, as a file that lasts as long as it is used")
    func preview() async throws {
        try await withPhone(files: ["a.txt", "b.txt"]) { phone in
            let entries = try await phone.entries(of: "/")
            let folder = PhoneFolder(device: phone.device.id, storage: phone.storage, path: try DevicePath(text: "/"))
            let last = Collected()
            let entry = try #require(entries.first { $0.name == "a.txt" })
            try await phone.devices.preview(of: entry, in: folder, wanted: .best) { await last.add($0) }
            let snapshot = try #require(await last.snapshots.last)
            guard case .file(let copy) = snapshot.preview, snapshot.state == .ready else {
                Issue.record("\(snapshot)")
                return
            }
            let path = try #require(copy.path())
            #expect(try Data(contentsOf: URL(filePath: path)) == Data([0]) && path.hasSuffix(".txt"))

            // Another file with this name by now.
            try Data("longer".utf8).write(to: URL(filePath: "\(phone.folder)/b.txt"))
            let old = try #require(entries.first { $0.name == "b.txt" })
            let changed = Collected()
            try await phone.devices.preview(of: old, in: folder, wanted: .best) { await changed.add($0) }
            #expect(await changed.snapshots.last?.state == .failed(reason: .Device(reason: .Changed)))
        }
    }

    @Test("A video plays from a phone, and stops when the phone is unplugged")
    func video() async throws {
        let folder = try TemporaryFolder()
        let movie = try await VideoTests.movie(seconds: 180, in: folder)
        try await withPhone(files: ["a.mp4"]) { phone in
            try movie.write(to: URL(filePath: "\(phone.folder)/a.mp4"))
            let entry = try #require(try await phone.entries(of: "/").first)
            let place = PhoneFolder(device: phone.device.id, storage: phone.storage, path: try DevicePath(text: "/"))
            try await playAndUnplug(entry, in: place, phone)
        }
    }

    @MainActor
    private func playAndUnplug(_ entry: FolderEntry, in folder: PhoneFolder, _ phone: Phone) async throws {
        let video = VideoPlayer(core: phone.devices)
        let item = items([entry])[0]
        video.open(item, in: folder, plays: false)
        try await FerryTests.waitUntil { video.stage == .open }
        video.player?.isMuted = true
        video.open(item, in: folder, plays: true)
        try await FerryTests.waitUntil { (video.player?.currentTime().seconds ?? 0) > 0.3 }
        for seconds in [170.0, 5] {
            let time = CMTime(seconds: seconds, preferredTimescale: 600)
            #expect(await video.player?.seek(to: time, toleranceBefore: .zero, toleranceAfter: .zero) == true)
        }
        phone.unplug()
        // It stops as soon as it needs something from the phone.
        video.player?.seek(to: CMTime(seconds: 100, preferredTimescale: 600)) { _ in }
        try await FerryTests.waitUntil { if case .failed = video.stage { true } else { false } }
        #expect(video.player == nil)
        video.close()
    }

    @MainActor
    private final class Collected {
        private(set) var snapshots: [PreviewSnapshot] = []
        func add(_ snapshot: PreviewSnapshot) async { snapshots.append(snapshot) }
    }
}

/// A connected virtual phone.
private struct Phone {
    let devices: DeviceManager
    let device: Device
    let session: DeviceSession
    let storage: StorageId
    /// What is on the phone.
    let folder: String
    private let phone: VirtualPhone

    init(devices: DeviceManager, folder: String, isReadOnly: Bool, answerDelay: UInt64) async throws {
        let name = "Phone \(UUID().uuidString)"
        self.devices = devices
        self.folder = folder
        phone = VirtualPhone(
            name: name,
            folder: folder,
            isReadOnly: isReadOnly,
            answerDelayMs: answerDelay
        )
        device = try #require(
            try await devices.waitUntil(name) { if case .ready = $0?.status { true } else { false } }
        )
        guard case .ready(let storages) = device.status else { throw CancellationError() }
        storage = try #require(storages.first).id
        session = try await devices.open(device.id)
    }

    func entries(of path: String) async throws -> [FolderEntry] {
        var entries: [FolderEntry] = []
        for try await page in session.pages(of: try DevicePath(text: path), on: storage) {
            entries += page.entries
            #expect(page.unreadable == 0)
        }
        return entries
    }

    /// Whether the file is there, without asking the phone.
    func has(_ file: String) -> Bool {
        FileManager.default.fileExists(atPath: "\(folder)/\(file)")
    }

    func unplug() {
        phone.unplug()
    }

    func waitUntil(_ isReached: (Device?) -> Bool) async throws {
        _ = try await devices.waitUntil(device.name, isReached)
    }
}

extension DeviceManager {
    /// Follows the phone with this name.
    fileprivate func waitUntil(_ name: String?, _ isReached: (Device?) -> Bool) async throws -> Device? {
        for try await snapshot in snapshots {
            let device = snapshot.devices.first { $0.name == name }
            if isReached(device) { return device }
            checkNow()
        }
        throw CancellationError()
    }
}

/// Connects a phone with these files, each of one byte, and quits like the app afterwards.
private func withPhone(
    files: [String],
    isReadOnly: Bool = false,
    answerDelay: UInt64 = 0,
    _ test: (Phone) async throws -> Void
) async throws {
    let folder = try TemporaryFolder()
    defer { withExtendedLifetime(folder) {} }
    for file in files {
        if let slash = file.lastIndex(of: "/") {
            try folder.makeFolder(String(file[..<slash]))
        }
        let path = "\(folder.path)/\(file)"
        try #require(FileManager.default.createFile(atPath: path, contents: Data([0])))
    }

    let caches = try TemporaryFolder()
    defer { withExtendedLifetime(caches) {} }
    let devices = DeviceManager(caches: URL(filePath: caches.path))
    let phone = try await Phone(
        devices: devices, folder: folder.path, isReadOnly: isReadOnly, answerDelay: answerDelay
    )
    try await test(phone)
    try await devices.shutDown()
}
