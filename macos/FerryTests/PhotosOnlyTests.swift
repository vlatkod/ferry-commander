// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

@testable import Ferry

/// A phone that shares only photos and videos (SHR-2, SHR-4, SHR-6).
@MainActor
@Suite("Photos only", .timeLimit(.minutes(1)))
struct PhotosOnlyTests {
    private let files: TemporaryFolder
    private let photos: String
    private let core = StandInCore()
    private let chooser = FakeChooser()
    private let browser: BrowserModel
    private let spoken = Spoken()
    private var mac: PaneModel { browser.pane(.leading) }
    private var phonePane: PaneModel { browser.pane(.trailing) }

    @MainActor
    private final class Spoken {
        var texts: [String] = []
    }

    init() throws {
        files = try TemporaryFolder()
        photos = try files.makeFolder("Photos")
        try Data("one".utf8).write(to: URL(filePath: "\(photos)/one.txt"))
        browser = BrowserModel(core: core, defaults: files.defaults, chooser: chooser) { [spoken] in spoken.texts.append($0) }
        core.set(folder("/"), .init(pages: [[directory("DCIM"), file("a.jpg")]]))
        core.set(folder("/DCIM"), [])
    }

    private func sharing(_ shares: Shares, connections: UInt64 = 1) -> Device {
        phone(.ready(storages: [storage(shares: shares)]), connections: connections)
    }

    private func start(_ shares: Shares) async throws {
        chooser.answers = [photos]
        try await browser.access.chooseFolder()
        browser.start()
        core.queue.send([])
        core.send([sharing(shares)])
        browser.showsTwoPanes = true
        for pane in [mac, phonePane] { try await waitUntil { pane.contents?.isSettled == true } }
        try await waitUntil { phonePane.storage?.shares == shares }
    }

    private func select(_ pane: PaneModel) throws {
        let contents = try #require(pane.contents)
        contents.select(Set(contents.shown.map(\.id)))
        #expect(!pane.itemsToCopy.isEmpty)
    }

    @Test("What changes the phone is dimmed and says why", arguments: [Shares.photos, .chosenPhotos])
    func dimmed(shares: Shares) async throws {
        try await start(shares)
        try select(phonePane)
        try select(mac)
        let why = SharingText.readOnly("Pixel 9 Pro")
        browser.activate(.trailing)
        #expect(!browser.canMakeFolder && !browser.canRenameSelection && !browser.canDeleteSelection)
        #expect(phonePane.whyReadOnly == why)
        // From the phone, files can be copied but not moved.
        #expect(browser.canCopySelectionToOther)
        #expect(browser.whyNotToOther(from: .trailing, moves: false) == nil)
        #expect(browser.whyNotToOther(from: .trailing, moves: true) == why)
        // To the phone, neither.
        browser.activate(.leading)
        #expect(browser.canMakeFolder && browser.canDeleteSelection && !browser.canCopySelectionToOther)
        #expect(browser.whyNotToOther(from: .leading, moves: false) == why)

        browser.copyToOther(phonePane.itemsToCopy, from: .trailing, moves: true)
        browser.copyToOther(mac.itemsToCopy, from: .leading, moves: false)
        browser.activate(.trailing)
        // Without the reason, this would be copied.
        chooser.files = [URL(filePath: "\(photos)/one.txt")]
        browser.copyFromMac()
        browser.copySelection(moves: true)
        try await Task.sleep(for: .milliseconds(50))
        #expect(core.queue.added.isEmpty && chooser.requests.count == 1)
    }

    @Test("The menu of a file has every command, and the dimmed ones say why")
    func menu() async throws {
        try await start(.photos)
        let view = BrowserView(browser: browser)
        let picture = try #require(phonePane.contents?.shown.first { !$0.isFolder })
        let actions = view.pane(.trailing).actions
        let menu = actions.menuItems(for: [picture])
        let off = menu.filter { !$0.isSeparatorItem && $0.action == nil }
        #expect(off.map(\.title) == [CopyText.moveToOther, CopyText.moveToMac, ChangeText.rename, ChangeText.delete(onMac: false)])
        for item in off {
            #expect(!item.isEnabled && item.toolTip == phonePane.whyReadOnly && item.accessibilityHelp() == phonePane.whyReadOnly)
        }
        #expect(menu.last?.title == SharingText.showAll)
        #expect(actions.menuItems(for: []).map(\.title) == [ChangeText.newFolder, "", SharingText.showAll])
        // Nothing can be dropped there.
        let (macPlace, phonePlace) = try (#require(mac.contents?.place), #require(phonePane.contents?.place))
        #expect(actions.copyHere == nil && !actions.accepts(macPlace))
        #expect(view.pane(.leading).actions.accepts(phonePlace))
    }

    @Test("The strip can be closed, and comes back when the phone shares something else")
    func strip() async throws {
        try await start(.photos)
        #expect(!browser.hidesStrip(phonePane))
        browser.hideStrip(phonePane)
        #expect(browser.hidesStrip(phonePane))
        core.send([sharing(.chosenPhotos)])
        try await waitUntil { phonePane.shares == .chosenPhotos }
        #expect(!browser.hidesStrip(phonePane))
        #expect(spoken.texts.last == SharingText.title("Pixel 9 Pro", .chosenPhotos))
        browser.hideStrip(phonePane)
        browser.showSharingHelp(.trailing)
        #expect(browser.sharingHelp != nil)
        // The phone did what the dialog explains.
        core.set(folder("/"), .init(pages: [[directory("DCIM"), file("a.jpg"), file("b.pdf")]]))
        core.send([sharing(.allFiles)])
        try await waitUntil { phonePane.shares == .allFiles }
        // The dialog says that the list updates by itself.
        try await waitUntil { phonePane.contents?.shown.count == 3 }
        #expect(browser.sharingHelp == nil && phonePane.whyReadOnly == nil && browser.canMakeFolder)
        #expect(spoken.texts.last == SharingText.title("Pixel 9 Pro", .allFiles))
        core.send([sharing(.chosenPhotos)])
        try await waitUntil { phonePane.shares == .chosenPhotos }
        #expect(!browser.hidesStrip(phonePane))
    }

    @Test("An empty folder isn't called empty, because nobody knows")
    func emptyFolder() {
        let all = PaneMessage(.emptyFolder(hasHidden: false), device: "Pixel")
        #expect(all?.action == nil)
        let photos = PaneMessage(.emptyFolder(hasHidden: false), device: "Pixel", filling: .drag, shares: .photos)
        #expect(photos?.title == SharingText.emptyTitle && photos?.action == .showAllFiles)
        #expect(photos?.text?.contains("may contain other files") == true)
        let hidden = PaneMessage(.emptyFolder(hasHidden: true), device: "Pixel", shares: .photos)
        #expect(hidden?.text?.contains("Show Hidden Files") == true)
    }

    @Test("The import never deletes, and says that photos were chosen", arguments: [Shares.photos, .chosenPhotos])
    func importing(shares: Shares) async throws {
        try await start(.allFiles)
        core.queue.found = .success(StandInPhotos())
        browser.showImport()
        let model = try #require(browser.smartImport)
        #expect(model.canDelete)
        model.deletesOriginals = true
        core.send([sharing(shares)])
        try await waitUntil { model.shares == shares }
        // Counted again, because fewer photos can be there now.
        try await waitUntil { core.queue.searches.count == 2 }
        #expect(!model.canDelete && !model.deletesOriginals)
        // Even if something else turns it on.
        model.deletesOriginals = true
        model.destination = browser.access.folders.first?.id
        try await waitUntil { model.canStart }
        await model.start()
        #expect(model.problem == nil)
        #expect(core.queue.imports.map(\.deleteOriginals) == [false])
    }

    @Test("Folders from before are read again when something else is shared")
    func folders() async throws {
        core.set(folder("/DCIM"), .init(pages: [[file("a.jpg"), file("private.pdf")]]))
        try await start(.allFiles)
        let camera = try #require(phonePane.contents?.shown.first { $0.isFolder })
        phonePane.open(camera)
        try await waitUntil { phonePane.contents?.shown.count == 2 }
        phonePane.goBack()
        try await waitUntil { phonePane.contents?.isSettled == true }
        core.set(folder("/DCIM"), .init(pages: [[file("a.jpg")]]))
        core.send([sharing(.photos)])
        try await waitUntil { phonePane.shares == .photos }
        phonePane.goForward()
        try await waitUntil { phonePane.contents?.isSettled == true && phonePane.contents?.shown.count == 1 }
    }

    @Test("A dialog that is open closes when nothing can be changed any more")
    func dialogs() async throws {
        try await start(.allFiles)
        let picture = try #require(phonePane.contents?.shown.first { !$0.isFolder })
        let changes = browser.changes
        changes.askToDelete([picture], in: phonePane)
        #expect(changes.dialog != nil)
        core.send([sharing(.photos)])
        try await waitUntil { phonePane.shares == .photos }
        changes.check()
        #expect(changes.dialog == nil)
        #expect(changes.problem?.text == phonePane.whyReadOnly)
        // A menu that was open before.
        for ask in [
            { changes.askToDelete([picture], in: phonePane) }, { changes.askForName(of: picture, in: phonePane) },
            { changes.askForFolder(in: phonePane) },
        ] {
            changes.problem = nil
            ask()
            #expect(changes.dialog == nil && changes.problem?.text == phonePane.whyReadOnly)
        }
    }

    @Test("VoiceOver says what a phone shares when it connects, and what is new after a break")
    func news() {
        func said(_ old: DeviceStatus?, _ new: DeviceStatus, shared: Shares? = nil) -> [String] {
            let id = standInDevice(key: "pixel")
            return DeviceWording.news(
                from: old.map { [phone($0)] } ?? [], to: [phone(new)], shared: shared.map { [id: $0] } ?? [:]
            ) { DeviceWording.name($0) }
        }
        func ready(_ shares: Shares) -> DeviceStatus { .ready(storages: [storage(shares: shares)]) }
        let name = "Pixel 9 Pro"
        #expect(said(nil, ready(.photos)).last == SharingText.title(name, .photos))
        #expect(said(nil, ready(.photos)).count == 2)
        #expect(said(nil, ready(.allFiles)).count == 1)
        #expect(said(.reconnecting, ready(.allFiles), shared: .photos).last == SharingText.title(name, .allFiles))
        #expect(said(.reconnecting, ready(.allFiles), shared: .allFiles).count == 1)
        #expect(said(ready(.photos), ready(.chosenPhotos)) == [SharingText.title(name, .chosenPhotos)])
        #expect(said(ready(.photos), ready(.photos)).isEmpty)
    }

    /// To look at the pictures, set the variable FERRY_PICTURES to a folder.
    @Test("The strip and the dialog are drawn, also in a narrow pane")
    func drawing() async throws {
        try await start(.photos)
        func draw(_ view: some View, _ name: String, width: CGFloat? = nil) throws -> NSSize {
            let host = NSHostingView(rootView: view.frame(width: width).background(Color(nsColor: .windowBackgroundColor)))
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
        for shares in [Shares.photos, .chosenPhotos] {
            let strip = SharingStrip(name: "Pixel 9 Pro", shares: shares, showAll: {}, hide: {})
            let wide = try draw(strip, "strip-\(shares)", width: 700)
            let narrow = try draw(strip, "strip-\(shares)-narrow", width: 200)
            #expect(narrow.width == 200 && narrow.height > wide.height && narrow.height < 200)
            let dialog = try draw(SharingView(name: "Pixel 9 Pro", shares: shares, close: {}), "dialog-\(shares)")
            #expect(dialog.width == 420 && dialog.height > 200)
        }
        _ = try draw(SidebarView(browser: browser).frame(height: 360), "sidebar", width: 220)
        _ = try draw(browser.showsTwoPanes ? BrowserView(browser: browser).pane(.trailing).frame(height: 360) : nil, "pane", width: 420)
    }
}
