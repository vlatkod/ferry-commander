// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import os
import Testing

/// New folders, renaming and deleting: a phone, and a real folder on the Mac.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ChangeTests {
    private let core = StandInCore()
    private let files: TemporaryFolder
    private let photos: String
    private let browser: BrowserModel
    private let chooser = FakeChooser()
    private let spoken = Spoken()
    private var changes: FileChanges { browser.changes }
    private var mac: PaneModel { browser.pane(.leading) }
    private var phonePane: PaneModel { browser.pane(.trailing) }

    @MainActor
    private final class Spoken {
        var texts: [String] = []
    }

    init() throws {
        files = try TemporaryFolder()
        photos = try files.makeFolder("Photos")
        try files.makeFolder("Photos/Album")
        try files.makeFolder("Trash")
        try Data("one".utf8).write(to: URL(filePath: "\(photos)/one.txt"))
        try Data("two".utf8).write(to: URL(filePath: "\(photos)/two.txt"))
        browser = BrowserModel(core: core, defaults: files.defaults, chooser: chooser) { [spoken] in spoken.texts.append($0) }
        // Never the real one.
        browser.changes.trash = { [path = files.path] in
            try FileManager.default.moveItem(atPath: $0.path(percentEncoded: false), toPath: "\(path)/Trash/\($0.lastPathComponent)")
        }
        core.set(folder("/"), .init(pages: [[directory("DCIM"), file("a.txt"), file("b.txt"), file("c.txt")]]))
        core.set(folder("/DCIM"), [])
    }

    private func start() async throws {
        chooser.answers = [photos]
        try await browser.access.chooseFolder()
        browser.start()
        core.queue.send([])
        core.send([phone()])
        browser.showsTwoPanes = true
        try await settled(mac)
        try await settled(phonePane)
        try await waitUntil { phonePane.storage != nil }
    }

    private func settled(_ pane: PaneModel) async throws {
        try await waitUntil { pane.contents?.isSettled == true }
    }

    private func item(_ name: String, in pane: PaneModel) throws -> FileItem {
        try #require(pane.contents?.shown.first { $0.entry.name == name })
    }

    private var name: NameDialog? { if case .name(let dialog) = changes.dialog { dialog } else { nil } }
    private var deletion: DeleteDialog? { if case .delete(let dialog) = changes.dialog { dialog } else { nil } }

    private func selected(in pane: PaneModel) -> [String] { pane.contents?.selectedItems.map(\.entry.name) ?? [] }
    private func content(_ name: String) -> String? { try? String(contentsOfFile: "\(photos)/\(name)", encoding: .utf8) }
    private func exists(_ path: String) -> Bool { FileManager.default.fileExists(atPath: "\(files.path)/\(path)") }

    // MARK: Names

    @Test("A new folder on the phone is selected as soon as it is listed")
    func newFolder() async throws {
        core.set(folder("/"), .init(pages: [[directory("new folder"), file("a.txt")]]))
        try await start()
        changes.askForFolder(in: phonePane)
        let dialog = try #require(name)
        #expect(dialog.text == "New Folder 2")
        dialog.text = " Trip "
        core.set(folder("/"), .init(pages: [[directory("new folder"), file("a.txt"), directory("Trip")]]))
        await changes.confirm(dialog)
        #expect(core.changes == ["create / Trip"] && changes.dialog == nil && changes.problem == nil)
        try await waitUntil { selected(in: phonePane) == ["Trip"] }
        #expect(spoken.texts.last == ChangeWording.created("Trip"))
    }

    @Test("A refused name keeps the dialog open with the reason, on the phone and on the Mac")
    func refusedNames() async throws {
        try await start()
        for pane in [phonePane, mac] {
            let (taken, old) = pane.isOnMac ? ("two.txt", "one.txt") : ("B.TXT", "a.txt")
            changes.askForName(of: try item(old, in: pane), in: pane)
            let dialog = try #require(name)
            #expect(dialog.text[dialog.selectedAtFirst] == old.dropLast(4))
            var reasons: Set<String> = []
            for text in ["", "a/b", "a:b", "..", taken, String(repeating: "x", count: 300)] {
                dialog.text = text
                #expect(dialog.problem == nil)
                await changes.confirm(dialog)
                #expect(name === dialog && !dialog.isWorking)
                reasons.insert(try #require(dialog.problem))
            }
            #expect(reasons.count == 6)
            #expect(spoken.texts.last == dialog.problem)
            changes.cancel()
            #expect(changes.dialog == nil && changes.problem == nil)
        }
        #expect(core.changes.isEmpty && content("one.txt") == "one" && content("two.txt") == "two")
    }

    @Test("What the phone refuses is said in the dialog, and another try can work")
    func refusedByPhone() async throws {
        try await start()
        changes.askForName(of: try item("a.txt", in: phonePane), in: phonePane)
        let dialog = try #require(name)
        core.changeErrors["x.txt"] = ChangeError.Refused(reason: .AccessDenied)
        dialog.text = "x.txt"
        await changes.confirm(dialog)
        #expect(name === dialog && dialog.problem == TransferWording().text(.accessDenied))
        core.changeErrors = [:]
        await changes.confirm(dialog)
        #expect(changes.dialog == nil && core.changes.count == 2)
    }

    @Test("If the dialog was closed while the phone was busy, a problem is still told")
    func closedTooEarly() async throws {
        try await start()
        changes.askForName(of: try item("a.txt", in: phonePane), in: phonePane)
        core.changeErrors["x.txt"] = ChangeError.Unknown(reason: .Disconnected)
        core.whileChanging = { _ in changes.cancel() }
        let dialog = try #require(name)
        dialog.text = "x.txt"
        await changes.confirm(dialog)
        #expect(changes.dialog == nil && changes.problem?.title == ChangeWording.uncertain)

        changes.problem = nil
        core.whileChanging = { _ in changes.cancel() }
        core.changeErrors["x.txt"] = ChangeError.Refused(reason: .AccessDenied)
        changes.askForName(of: try item("a.txt", in: phonePane), in: phonePane)
        let second = try #require(name)
        second.text = "x.txt"
        await changes.confirm(second)
        #expect(changes.problem?.title == ChangeWording.notRenamed)
    }

    @Test("If the phone didn't answer, the message stays, also when the folder is read again")
    func uncertain() async throws {
        try await start()
        changes.askForName(of: try item("a.txt", in: phonePane), in: phonePane)
        core.changeErrors["x.txt"] = ChangeError.Unknown(reason: .Changed)
        core.set(folder("/"), .init(pages: [[directory("DCIM"), file("x.txt")]]))
        let dialog = try #require(name)
        dialog.text = "x.txt"
        await changes.confirm(dialog)
        try await waitUntil { phonePane.contents?.shown.count == 2 }
        changes.check()
        #expect(changes.dialog == nil && changes.problem?.title == ChangeWording.uncertain)
        #expect(changes.problem?.text == ChangeWording.text(ChangeError.Unknown(reason: .Changed), name: ""))
    }

    @Test("An unchanged name does nothing")
    func sameName() async throws {
        try await start()
        changes.askForName(of: try item("a.txt", in: phonePane), in: phonePane)
        await changes.confirm(try #require(name))
        #expect(changes.dialog == nil && core.changes.isEmpty)
    }

    @Test("On the Mac, folders are made and items renamed, also when only the case changes")
    func onMac() async throws {
        try await start()
        changes.askForFolder(in: mac)
        await changes.confirm(try #require(name))
        #expect(exists("Photos/New Folder"))
        try await waitUntil { selected(in: mac) == ["New Folder"] }

        changes.askForName(of: try item("one.txt", in: mac), in: mac)
        let dialog = try #require(name)
        dialog.text = "ONE.txt"
        await changes.confirm(dialog)
        #expect(changes.dialog == nil, "\(dialog.problem ?? "")")
        #expect(try FileManager.default.contentsOfDirectory(atPath: photos).contains("ONE.txt") && content("ONE.txt") == "one")
        try await waitUntil { selected(in: mac) == ["ONE.txt"] }
    }

    @Test("Where a drive can't refuse to replace, renaming still never replaces anything")
    func placeholder() throws {
        func rename(_ old: String, _ new: String) -> Int32 {
            MacChange.renameWithPlaceholder("\(photos)/\(old)", "\(photos)/\(new)")
        }
        #expect(rename("one.txt", "two.txt") == EEXIST && content("one.txt") == "one" && content("two.txt") == "two")
        #expect(rename("one.txt", "Album") == EEXIST && rename("Album", "one.txt") == EEXIST)
        #expect(rename("missing", "new") == ENOENT && !exists("Photos/new"))
        #expect(rename("one.txt", "new.txt") == 0 && content("new.txt") == "one" && content("one.txt") == nil)
        #expect(rename("new.txt", "NEW.txt") == 0 && content("NEW.txt") == "one")
        try Data("in".utf8).write(to: URL(filePath: "\(photos)/Album/in.txt"))
        #expect(rename("Album", "Book") == 0 && content("Book/in.txt") == "in")
        // Two names of one file are two items.
        try FileManager.default.linkItem(atPath: "\(photos)/two.txt", toPath: "\(photos)/link.txt")
        #expect(rename("two.txt", "link.txt") == EEXIST && content("two.txt") == "two")
    }

    // MARK: Deleting

    @Test("The question names the items, the storage and the phone, and only those items are deleted")
    func deleting() async throws {
        try await start()
        changes.askToDelete([try item("a.txt", in: phonePane), try item("DCIM", in: phonePane)], in: phonePane)
        let dialog = try #require(deletion)
        #expect(dialog.isForever && dialog.items.map(\.entry.name) == ["a.txt", "DCIM"])
        let text = ChangeWording.text(from: dialog.source)
        #expect(text.contains("Internal storage") && text.contains("Pixel 9 Pro"))
        #expect(core.changes.isEmpty)
        let reads = core.reads.count
        await changes.confirm(dialog)
        #expect(core.changes == ["delete / a.txt", "delete / DCIM"] && changes.dialog == nil && changes.problem == nil)
        #expect(spoken.texts.last == ChangeWording.deleted(2, isForever: true))
        try await waitUntil { core.reads.count > reads }
    }

    @Test("If an item isn't as it was shown, the question is closed and nothing is deleted")
    func listChanged() async throws {
        try await start()
        let entries = [directory("DCIM"), file("a.txt"), file("b.txt"), file("c.txt")]
        let changed: [[FolderEntry]] = [
            [directory("DCIM"), file("b.txt"), file("c.txt")],
            [directory("DCIM"), file("a.txt", size: 2), file("b.txt"), file("c.txt")],
        ]
        for new in changed {
            core.set(folder("/"), .init(pages: [entries]))
            phonePane.refresh()
            try await settled(phonePane)
            changes.askToDelete([try item("a.txt", in: phonePane)], in: phonePane)
            let dialog = try #require(deletion)
            // Reading the same again changes nothing, and neither does another item.
            core.set(folder("/"), .init(pages: [entries + [file("d.txt")]]))
            phonePane.refresh()
            try await settled(phonePane)
            changes.check()
            #expect(deletion === dialog)

            core.set(folder("/"), .init(pages: [new]))
            phonePane.refresh()
            try await settled(phonePane)
            await changes.confirm(dialog)
            #expect(changes.dialog == nil && changes.problem?.title == ChangeWording.nothingDeleted)
            #expect(changes.problem?.text == ChangeWording.listChanged)
            changes.problem = nil
        }
        #expect(core.changes.isEmpty)
    }

    @Test("After the phone was connected again or locked, an open question is worthless", arguments: [true, false])
    func reconnected(isLocked: Bool) async throws {
        try await start()
        changes.askToDelete([try item("a.txt", in: phonePane)], in: phonePane)
        let dialog = try #require(deletion)
        if isLocked {
            core.send([phone(.notReady)])
            try await waitUntil { phonePane.screen == .device(.notReady) }
            core.send([phone()])
        } else {
            core.send([phone(connections: 2)])
            try await waitUntil { phonePane.contents !== (dialog.seen as? SeenItems)?.contents }
        }
        try await waitUntil { phonePane.screen == .files }
        try await settled(phonePane)
        await changes.confirm(dialog)
        #expect(changes.dialog == nil && core.changes.isEmpty)
        #expect(changes.problem?.title == ChangeWording.nothingDeleted)
    }

    @Test("What a search hides is not deleted")
    func hidden() async throws {
        try await start()
        let window = StandInWindow(browser)
        defer { withExtendedLifetime(window) {} }
        let contents = try #require(phonePane.contents)
        contents.select(Set(contents.shown.map(\.id)))
        phonePane.query = "b.txt"
        try await waitUntil { contents.shown.count == 1 }
        browser.deleteSelection()
        #expect(deletion?.items.map(\.entry.name) == ["b.txt"])
        // One dialog at a time.
        browser.makeFolder()
        #expect(deletion != nil)
    }

    @Test("One refusal doesn't stop the others, but a lost connection does")
    func failures() async throws {
        try await start()
        let all = try ["a.txt", "b.txt", "c.txt"].map { try item($0, in: phonePane) }
        core.changeErrors["b.txt"] = ChangeError.Refused(reason: .AccessDenied)
        changes.askToDelete(all, in: phonePane)
        await changes.confirm(try #require(deletion))
        #expect(core.changes.count == 3)
        #expect(changes.problem?.title.contains("b.txt") == true && changes.problem?.text.contains("2 of 3") == true)

        try await settled(phonePane)
        core.changeErrors["b.txt"] = ChangeError.Unknown(reason: .Disconnected)
        changes.askToDelete(try ["a.txt", "b.txt", "c.txt"].map { try item($0, in: phonePane) }, in: phonePane)
        await changes.confirm(try #require(deletion))
        #expect(core.changes.count == 5 && changes.problem?.text.contains("1 of 3") == true)
    }

    @Test("A folder that may have lost files is told before a simple refusal")
    func partlyDeleted() async throws {
        try await start()
        core.changeErrors = [
            "a.txt": ChangeError.Refused(reason: .AccessDenied), "DCIM": ChangeError.PartlyDeleted(reason: .Changed),
        ]
        changes.askToDelete(try ["a.txt", "DCIM", "b.txt"].map { try item($0, in: phonePane) }, in: phonePane)
        await changes.confirm(try #require(deletion))
        #expect(core.changes.count == 3 && changes.problem?.title.contains("DCIM") == true)
    }

    @Test("Ejecting stops deleting first, and the phone isn't opened again")
    func ejecting() async throws {
        try await start()
        let id = try #require(phonePane.device)
        changes.askToDelete(try ["a.txt", "b.txt", "c.txt"].map { try item($0, in: phonePane) }, in: phonePane)
        core.whileChanging = { _ in
            #expect(core.closed.isEmpty)
            browser.eject(id)
        }
        let dialog = try #require(deletion)
        // The phone needs a moment, in which ejecting begins.
        core.changeDelay = .milliseconds(50)
        await changes.confirm(dialog)
        try await waitUntil { core.closed == [id] }
        #expect(core.changes == ["delete / a.txt"] && core.deleters == 1 && changes.dialog == nil)
    }

    @Test("While a phone is ejected, nothing begins on it")
    func beginsNothing() async throws {
        try await start()
        changes.askToDelete([try item("a.txt", in: phonePane)], in: phonePane)
        changes.isEjecting = { _ in true }
        await changes.confirm(try #require(deletion))
        #expect(core.deleters == 0 && changes.problem?.title == ChangeWording.nothingDeleted)
    }

    @Test("If another card is there after the first item, the rest stays")
    func cardSwapped() async throws {
        try await start()
        changes.askToDelete(try ["a.txt", "b.txt"].map { try item($0, in: phonePane) }, in: phonePane)
        let dialog = try #require(deletion)
        core.whileChanging = { _ in (dialog.seen as? SeenItems)?.contents.forget(keepingPlace: false) }
        await changes.confirm(dialog)
        #expect(core.changes == ["delete / a.txt"])
        #expect(changes.problem?.text.contains(ChangeWording.text(SourceGone(), name: "")) == true)
    }

    @Test("Stop keeps what isn't deleted yet")
    func stopping() async throws {
        try await start()
        changes.askToDelete(try ["a.txt", "b.txt"].map { try item($0, in: phonePane) }, in: phonePane)
        let dialog = try #require(deletion)
        core.whileChanging = { _ in
            changes.cancel()
            #expect(dialog.isStopping && deletion === dialog && core.deletionStop?.isStopped() == true)
        }
        await changes.confirm(dialog)
        #expect(core.changes == ["delete / a.txt"] && changes.dialog == nil && changes.problem == nil)

        // The phone wasn't even asked for the first one.
        core.whileChanging = { _ in }
        core.changeErrors = ["b.txt": ChangeError.Stopped]
        changes.askToDelete([try item("b.txt", in: phonePane)], in: phonePane)
        await changes.confirm(try #require(deletion))
        #expect(changes.dialog == nil && changes.problem == nil)
    }

    @Test("After a stop in the middle of a folder, nothing else is deleted, and that is said")
    func stoppingInAFolder() async throws {
        try await start()
        core.changeErrors = ["DCIM": ChangeError.StoppedInside]
        changes.askToDelete(try ["DCIM", "a.txt"].map { try item($0, in: phonePane) }, in: phonePane)
        let dialog = try #require(deletion)
        core.whileChanging = { _ in changes.cancel() }
        await changes.confirm(dialog)
        #expect(core.changes == ["delete / DCIM"] && changes.dialog == nil)
        #expect(changes.problem?.title.contains("DCIM") == true && changes.problem?.text.contains("You stopped") == true)
    }

    @Test("On the Mac, items go to the Trash, and stay where there is none")
    func trash() async throws {
        try await start()
        changes.askToDelete([try item("one.txt", in: mac), try item("Album", in: mac)], in: mac)
        let dialog = try #require(deletion)
        #expect(!dialog.isForever)
        await changes.confirm(dialog)
        #expect(exists("Trash/one.txt") && exists("Trash/Album") && !exists("Photos/one.txt") && core.changes.isEmpty)
        try await waitUntil { mac.contents?.shown.map(\.entry.name) == ["two.txt"] }

        changes.trash = { _ in throw CocoaError(.featureUnsupported) }
        changes.askToDelete([try item("two.txt", in: mac)], in: mac)
        await changes.confirm(try #require(deletion))
        #expect(content("two.txt") == "two" && changes.problem?.text == ChangeWording.text(MacChangeError.noTrash, name: ""))
    }

    // MARK: Keys, menus and words

    @Test("The files know the keys of the Finder, and they do nothing behind a dialog")
    func keys() async throws {
        try await start()
        let window = StandInWindow(browser)
        let focus = browser.focus(of: .trailing)
        let view = try #require(focus.newest)
        func press(_ characters: String, _ modifiers: NSEvent.ModifierFlags) throws -> NSEvent {
            try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: 0, context: nil,
                characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: 0
            ))
        }
        // Nothing is selected.
        #expect(focus.handles(try press("\u{7F}", .command), in: view) && changes.dialog == nil)
        let contents = try #require(phonePane.contents)
        contents.select([try item("a.txt", in: phonePane).id])
        window.dialog = NSWindow()
        #expect(focus.handles(try press("\u{7F}", .command), in: view) && changes.dialog == nil)
        window.dialog = nil
        #expect(focus.handles(try press("\u{7F}", .command), in: view) && deletion?.items.count == 1)
        changes.cancel()
        #expect(focus.handles(try press("N", [.command, .shift]), in: view) && name?.item == nil && name != nil)
        changes.cancel()
        // Without the command key, it is no command.
        #expect(!focus.handles(try press("\u{7F}", []), in: view) && changes.dialog == nil)
        #expect(try press("\r", []).isRenameShortcut && !press("\r", .command).isRenameShortcut)
        focus.rename()
        #expect(name?.item?.entry.name == "a.txt")
    }

    @Test("The menu of the files offers what fits")
    func menu() async throws {
        try await start()
        let view = BrowserView(browser: browser)
        let (onPhone, onMac) = (view.pane(.trailing).actions, view.pane(.leading).actions)
        func titles(_ actions: FileActions, _ items: [FileItem]) -> [String] { actions.menuItems(for: items).map(\.title) }
        #expect(titles(onPhone, []) == [ChangeText.newFolder])
        let one = titles(onPhone, [try item("a.txt", in: phonePane)])
        #expect(one.contains(ChangeText.rename) && one.contains(ChangeText.delete(onMac: false)))
        let two = titles(onMac, [try item("one.txt", in: mac), try item("two.txt", in: mac)])
        #expect(!two.contains(ChangeText.rename) && two.contains(ChangeText.delete(onMac: true)))
    }

    @Test("Each refusal has its own text")
    func texts() {
        let detail = standInDetail(text: "detail")
        let errors: [any Error] = [
            NameError.Empty, NameError.Reserved, NameError.Forbidden(character: "/"), NameError.TrailingDotOrSpace,
            NameError.TooLong, NameError.Taken, ChangeError.ReadOnly, ChangeError.Unsupported, ChangeError.StorageRoot,
            ChangeError.IntoItself, ChangeError.Stopped, ChangeError.IncompleteFolder, ChangeError.PartlyDeleted(reason: .Changed),
            ChangeError.Unknown(reason: .Disconnected), DeviceError.Disconnected, DeviceError.NotReady, DeviceError.InUse,
            DeviceError.NotFound, DeviceError.NotAFolder, DeviceError.DuplicateName, DeviceError.InvalidPath,
            DeviceError.AccessDenied, DeviceError.Changed, DeviceError.Device(detail: detail), DeviceError.Internal,
            MacChangeError.noPermission, MacChangeError.full, MacChangeError.noTrash, MacChangeError.other("x"),
            FolderProblem.readOnly, FolderProblem.missing, SourceGone(),
        ]
        #expect(Set(errors.map { ChangeWording.text($0, name: "x") }).count == errors.count)
        #expect(ChangeWording.text(ChangeError.Refused(reason: .Changed), name: "x") == ChangeWording.text(DeviceError.Changed, name: "x"))
    }
}
