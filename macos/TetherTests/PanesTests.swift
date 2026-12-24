// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// Two panes: one with a phone, and one with a real folder on the Mac.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PanesTests {
    private let core = StandInCore()
    private let files: TemporaryFolder
    private let photos: String
    private let system = FakeFolderSystem()
    private let chooser = FakeChooser()
    private let browser: BrowserModel
    private var mac: PaneModel { browser.pane(.leading) }
    private var phonePane: PaneModel { browser.pane(.trailing) }

    init() throws {
        files = try TemporaryFolder()
        photos = try files.makeFolder("Photos")
        try files.makeFolder("Photos/Album")
        try Data("12345".utf8).write(to: URL(filePath: "\(photos)/x.jpg"))
        browser = BrowserModel(core: core, defaults: files.defaults, chooser: chooser, system: system) { _ in }
        core.set(folder("/"), .init(pages: [[directory("DCIM"), file("a.txt")]]))
        core.set(folder("/DCIM"), [])
    }

    /// Shows the folder “Photos” on the left and a phone on the right.
    private func start() async throws {
        chooser.answers = [photos]
        try await browser.access.chooseFolder()
        browser.start()
        core.queue.send([])
        core.send([phone()])
        browser.showsTwoPanes = true
        try await settled(mac)
        try await settled(phonePane)
        try await waitUntil { browser.transfers.stage == .open }
    }

    private func settled(_ pane: PaneModel) async throws {
        try await waitUntil { pane.contents?.isSettled == true }
    }

    private func select(_ names: String..., in pane: PaneModel) throws {
        let contents = try #require(pane.contents)
        contents.select(Set(contents.shown.filter { names.contains($0.entry.name) }.map(\.id)))
        #expect(contents.selectedItems.count == names.count)
    }

    private func added(_ count: Int = 1) async throws -> NewTransfers {
        try await waitUntil { core.queue.added.count == count }
        return try #require(core.queue.added.last)
    }

    // MARK: A folder on the Mac

    @Test("A folder on the Mac is listed like one on a phone, and access ends when it is left")
    func macFolder() async throws {
        try files.makeLink("Photos/link", to: files.path)
        try Data().write(to: URL(filePath: "\(photos)/.hidden"))
        try await start()
        let contents = try #require(mac.contents)
        #expect(contents.shown.map(\.entry.name) == ["Album", "link", "x.jpg"] && contents.hiddenCount == 1)
        // A link could lead out of the chosen folder.
        #expect(contents.shown.map(\.isFolder) == [true, false, false])
        #expect(contents.shown[2].entry.kind == .file(size: 5) && contents.shown[2].entry.modified != nil)
        #expect(mac.screen == .files && mac.pathNames == ["Photos"] && (mac.free ?? 0) > 0)
        #expect(!mac.canGoUp && mac.device == nil && system.now.openScopes == 1)
        #expect(browser.place == .folder(folder("/")) || browser.place == .device(phone().id))

        mac.open(contents.shown[0])
        try await settled(mac)
        #expect(mac.pathNames == ["Photos", "Album"] && mac.screen == .emptyFolder(hasHidden: false))
        #expect(system.now.openScopes == 1)
        mac.goUp()
        try await settled(mac)
        #expect(mac.contents?.selectedItems.map(\.entry.name) == ["Album"])

        let root = try #require(browser.access.folders.first).id
        browser.access.remove(root)
        #expect(mac.screen == .macFolder(.notChosen) && !mac.canGoBack && mac.placeForCopies == nil)
        #expect(system.now.openScopes == 0)
    }

    @Test("Without a chosen folder, the pane asks for one, and refusing changes nothing")
    func choosing() async throws {
        browser.showsTwoPanes = true
        #expect(mac.screen == .macFolder(.notChosen) && phonePane.screen == .waiting)
        #expect(PaneMessage(mac.screen, device: "")?.action == .chooseFolder)
        await mac.chooseFolder(replacing: true)
        #expect(mac.screen == .macFolder(.notChosen))
        chooser.answers = [photos]
        await mac.chooseFolder(replacing: true)
        try await settled(mac)
        #expect(mac.screen == .files)
    }

    @Test("A folder that is gone shows nothing old, and says why")
    func macFolderGone() async throws {
        try await start()
        try files.move("Photos", to: "Old")
        mac.refresh()
        try await settled(mac)
        #expect(mac.contents?.shown.isEmpty == true && mac.placeForCopies == nil)
        guard case .macFolder(let problem) = mac.screen else {
            Issue.record("the pane shows \(mac.screen)")
            return
        }
        #expect(PaneMessage(mac.screen, device: "")?.text == problem.explanation)
    }

    @Test("Phones that come and go don't take a pane away from the Mac")
    func staysOnMac() async throws {
        try await start()
        let shown = mac.contents
        core.send([])
        try await waitUntil { phonePane.screen == .waiting }
        core.send([phone(key: "tablet")])
        try await waitUntil { phonePane.device == phone(key: "tablet").id }
        #expect(mac.contents === shown && mac.screen == .files)
        // And the user can go from one to the other in the same pane.
        browser.activate(.leading)
        browser.go(to: .device(phone(key: "tablet").id))
        #expect(!mac.isOnMac && mac.device != nil && mac.canGoBack)
        mac.goBack()
        #expect(mac.isOnMac && mac.device == nil && browser.ejectable == nil)
    }

    @Test("A pane that nobody sees reads nothing and keeps no folder open, and comes back as it was")
    func hidden() async throws {
        core.send([phone()])
        browser.start()
        try await settled(phonePane)
        #expect(mac.contents == nil && mac.isOnMac)
        try await start()
        try select("x.jpg", in: mac)
        browser.showsTwoPanes = false
        #expect(system.now.openScopes == 0)
        browser.showsTwoPanes = true
        try await settled(mac)
        #expect(mac.contents?.selectedItems.map(\.entry.name) == ["x.jpg"] && system.now.openScopes == 1)

        browser.activate(.leading)
        browser.showsTwoPanes = false
        let reads = core.reads.filter { $0 == folder("/") }.count
        core.send([phone(connections: 2)])
        // Only the search for shortcuts.
        try await waitUntil { core.reads.filter { $0 == folder("/") }.count > reads }
        #expect(phonePane.contents?.reading == .notRead)
        browser.showsTwoPanes = true
        try await settled(phonePane)
        #expect(phonePane.screen == .files)
    }

    // MARK: Copying to the other pane

    @Test("F5 and F6 go to the folder of the other pane, and only F6 deletes originals")
    func copying() async throws {
        try await start()
        let window = StandInWindow(browser)
        defer { withExtendedLifetime(window) {} }
        #expect(browser.active == .trailing && !browser.canCopySelectionToOther)
        try select("a.txt", in: phonePane)
        #expect(browser.canCopySelectionToOther)
        browser.copySelectionToOther(moves: false)
        var new = try await added()
        guard case .toMac(let original, .file, _, photos) = new.items[0] else {
            Issue.record("something else was added")
            return
        }
        #expect(!new.moves && original.components() == ["a.txt"] && new.items.count == 1)

        browser.switchPane()
        #expect(browser.pane === mac)
        try select("x.jpg", "Album", in: mac)
        browser.copySelectionToOther(moves: true)
        new = try await added(2)
        guard case .toDevice("\(photos)/Album", let target) = new.items[0] else {
            Issue.record("something else was added")
            return
        }
        #expect(new.moves && target.components().isEmpty && new.items.count == 2)
        #expect(chooser.requests.count == 1 && browser.copies.problem == nil)
    }

    @Test("Dragging from one pane to the other copies, also into a folder in the list, and never moves")
    func dragging() async throws {
        try await start()
        let view = BrowserView(browser: browser)
        let (toMac, toPhone) = (view.pane(.leading).actions, view.pane(.trailing).actions)
        let file = try #require(phonePane.contents?.shown.last)
        let (album, picture) = (try #require(mac.contents?.shown.first), try #require(mac.contents?.shown.last))
        #expect(toMac.accepts(file.id.place) && !toMac.accepts(picture.id.place))
        #expect(toPhone.accepts(picture.id.place) && !toPhone.accepts(file.id.place))

        toMac.copyItemsHere?([file], file.id.place, album)
        var new = try await added()
        guard case .toMac(_, _, _, "\(photos)/Album") = new.items[0] else {
            Issue.record("something else was added")
            return
        }
        #expect(!new.moves)
        toPhone.copyItemsHere?([picture], picture.id.place, phonePane.contents?.shown.first)
        new = try await added(2)
        guard case .toDevice("\(photos)/x.jpg", let target) = new.items[0] else {
            Issue.record("something else was added")
            return
        }
        #expect(!new.moves && target.components() == ["DCIM"])
        // The Finder copies between folders of the Mac. It gets the file itself.
        #expect(toMac.copyHere == nil && toMac.copyToMac == nil && toPhone.copyHere != nil)
        #expect(toMac.fileOnMac?(picture)?.path(percentEncoded: false) == "\(photos)/x.jpg")
        #expect(toPhone.fileOnMac == nil && toMac.deliver == nil)
        #expect(toMac.menuItems(for: [picture]).map(\.title).prefix(2) == [CopyText.copyToOther, CopyText.moveToOther])
    }

    @Test("Nothing is copied without two panes, between two phones, or while something else is in front")
    func refusing() async throws {
        try await start()
        try select("a.txt", in: phonePane)
        let item = try #require(phonePane.contents?.selectedItems.first)
        browser.showsTwoPanes = false
        #expect(!browser.canCopySelectionToOther && !browser.switchPane())
        browser.copyToOther([item], from: .trailing, moves: true)

        browser.showsTwoPanes = true
        let macItem = try #require(mac.contents?.shown.last)
        // From a folder that isn't shown any more.
        browser.copyToOther([macItem], from: .trailing, moves: true)
        // The app stays open without its window, and its menus still work.
        #expect(browser.canCopySelectionToOther && browser.focus(of: .trailing).newest == nil)
        browser.copySelectionToOther(moves: true)
        let window = StandInWindow(browser)
        #expect(BrowserModel.isInFront(window))
        // A popover has the keyboard, then another window, then there is a dialog.
        window.isKey = false
        browser.copySelectionToOther(moves: true)
        (window.isMain, window.isKey) = (false, true)
        browser.copySelectionToOther(moves: true)
        (window.isMain, window.dialog) = (true, NSWindow())
        browser.copySelectionToOther(moves: true)

        mac.open(.phone(folder("/DCIM")))
        try await settled(mac)
        #expect(!browser.canCopySelectionToOther)
        browser.copyToOther([item], from: .trailing, moves: true)
        // What was refused would be the first.
        mac.goBack()
        try await settled(mac)
        browser.copyToOther([item], from: .trailing, moves: false)
        #expect(try await added().moves == false)
    }

    @Test("Moving out of a folder that can't be changed copies nothing, and says why")
    func readOnly() async throws {
        try await start()
        let window = StandInWindow(browser)
        defer { withExtendedLifetime(window) {} }
        chmod(photos, 0o555)
        defer { chmod(photos, 0o755) }
        browser.activate(.leading)
        try select("x.jpg", in: mac)
        browser.copySelectionToOther(moves: true)
        try await waitUntil { browser.copies.problem != nil }
        #expect(core.queue.added.isEmpty)
        // Copying only reads.
        browser.copySelectionToOther(moves: false)
        _ = try await added()
    }

    @Test("A drive that doesn't answer is asked once at a time, and once more when it answers")
    func slowDrive() async throws {
        try await start()
        let gate = Gate()
        defer { gate.open() }
        system.change { [photos] in $0.gates = [photos: gate] }
        let before = system.now.resolved.count
        browser.becameActive()
        #expect(await gate.nextEvent() == .arrived)
        // Also when the pane is left and shown again in between.
        mac.hide()
        mac.show()
        for _ in 0..<5 { browser.becameActive() }
        // Another folder of the same drive is asked for later, so a second question would have
        // arrived by then.
        let access = browser.access
        let root = try #require(access.folders.first).id
        let last = Task { try? await access.open(root, forWriting: false) }
        #expect(await gate.nextEvent() == .arrived)
        #expect(system.now.resolved.count == before + 2 && mac.contents?.reading == .underway)

        try Data().write(to: URL(filePath: "\(photos)/new"))
        gate.open()
        _ = await last.value
        try await settled(mac)
        #expect(mac.contents?.shown.contains { $0.entry.name == "new" } == true)
        #expect(system.now.resolved.count == before + 3)
    }

    @Test("A pane that was sent to one of several phones waits for it, whatever was there before")
    func waitsForChosenPhone() async throws {
        try await start()
        core.send([])
        try await waitUntil { phonePane.screen == .waiting }
        let root = try #require(mac.contents?.place)
        phonePane.open(root)
        let (first, second) = (phone(), phone(key: "tablet"))
        core.send([first, second])
        try await waitUntil { browser.devices.devices.count == 2 }
        phonePane.show(first.id)
        core.send([second])
        try await waitUntil { browser.devices.devices == [second] }
        #expect(phonePane.device == first.id && phonePane.screen == .disconnected)
    }

    @Test("An empty folder says how it gets files, and names F5 only if that works")
    func emptyFolders() async throws {
        try await start()
        func text(_ side: PaneSide) -> String? {
            let pane = BrowserView(browser: browser).pane(side)
            return pane.message(pane.pane.screen)?.text
        }
        let withF5 = "Drag files here, or copy them from the other pane with F5."
        phonePane.open(.phone(folder("/DCIM")))
        mac.open(try #require(mac.contents?.shown.first))
        try await settled(phonePane)
        try await settled(mac)
        #expect(text(.leading) == withF5 && text(.trailing) == withF5)

        // Nothing can be copied from one folder of the Mac to another one.
        let album = try #require(mac.contents?.place)
        phonePane.open(album)
        try await settled(phonePane)
        #expect(text(.leading) == nil && text(.trailing) == nil)
        phonePane.goBack()
        try await settled(phonePane)

        browser.showsTwoPanes = false
        #expect(text(.trailing) == "Drag files here to copy them.")
        core.set(folder("/DCIM"), [".x"])
        phonePane.refresh()
        try await waitUntil { phonePane.screen == .emptyFolder(hasHidden: true) }
        #expect(text(.trailing)?.split(separator: "\n").count == 2)
        #expect(text(.trailing)?.hasPrefix("It has hidden files.") == true)
    }

    @Test("The folder on the Mac shows by itself what has arrived there")
    func refreshing() async throws {
        try await start()
        try Data().write(to: URL(filePath: "\(photos)/new"))
        core.queue.send([transfer(1, .running, macFolder: photos)])
        core.queue.send([transfer(1, .done, macFolder: photos)])
        try await waitUntil { mac.contents?.shown.contains { $0.entry.name == "new" } == true }
    }

    // MARK: The window

    /// The whole window, which never appears.
    private func window() async throws -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1000, height: 600), styleMask: [.titled, .resizable],
            backing: .buffered, defer: true
        )
        window.contentView = NSHostingView(rootView: BrowserView(browser: browser))
        try await waitUntil {
            window.contentView?.layoutSubtreeIfNeeded()
            return browser.sides.allSatisfy { browser.focus(of: $0).newest?.window === window }
        }
        return window
    }

    private func key(_ characters: String, _ flags: NSEvent.ModifierFlags = [], isARepeat: Bool = false, in window: NSWindow) throws -> NSEvent {
        try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber,
            context: nil, characters: characters, charactersIgnoringModifiers: characters, isARepeat: isARepeat,
            keyCode: characters == "\r" ? 36 : characters == " " ? 49 : 48
        ))
    }

    @Test("Tab switches panes, also to and from one without files, and Shift-Tab leaves the files")
    func keyboard() async throws {
        try await start()
        let window = try await window()
        #expect(window.makeFirstResponder(browser.focus(of: .trailing).newest))
        for side in [PaneSide.leading, .trailing] {
            window.firstResponder?.keyDown(with: try key("\t", in: window))
            #expect(browser.active == side)
            #expect(window.firstResponder === browser.focus(of: side).newest)
        }

        phonePane.open(.phone(folder("/DCIM")))
        try await waitUntil {
            window.contentView?.layoutSubtreeIfNeeded()
            return browser.focus(of: .trailing).newest is PaneAreaView
        }
        try await waitUntil { window.firstResponder is PaneAreaView }
        window.firstResponder?.keyDown(with: try key("\t", in: window))
        #expect(browser.active == .leading)
        window.firstResponder?.keyDown(with: try key("\t", in: window))
        #expect(browser.active == .trailing && window.firstResponder is PaneAreaView)

        // Everything before the files can be reached.
        for _ in 0..<3 {
            guard let list = window.firstResponder as? NSView,
                  PaneSide.allCases.contains(where: { browser.focus(of: $0).newest === list })
            else { break }
            list.keyDown(with: try key("\u{19}", .shift, in: window))
        }
        #expect(!PaneSide.allCases.contains { browser.focus(of: $0).newest === window.firstResponder })

        // One pane has nowhere to go to. The pane that is left keeps working.
        #expect(browser.focus(of: .trailing).take())
        browser.showsTwoPanes = false
        #expect(!browser.switchPane() && browser.active == .trailing)
    }

    @Test("Return and Space do what the button in the pane does, once")
    func keysOfMessage() throws {
        let area = PaneAreaView()
        let window = NSWindow(contentRect: .zero, styleMask: [], backing: .buffered, defer: true)
        window.contentView = area
        var count = 0
        area.act = { count += 1 }
        area.keyDown(with: try key("\r", in: window))
        area.keyDown(with: try key(" ", in: window))
        // Holding the key down must not do it again.
        area.keyDown(with: try key("\r", isARepeat: true, in: window))
        area.keyDown(with: try key(" ", isARepeat: true, in: window))
        #expect(count == 2)
    }
}
