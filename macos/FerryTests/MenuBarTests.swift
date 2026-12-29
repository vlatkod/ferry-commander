// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import os
import SwiftUI
import Testing

/// Notes what it is asked to show, instead of macOS.
@MainActor
final class StandInNotifications: NotificationSystem {
    var isAllowed = true
    private(set) var asked = 0
    private(set) var shown: [Notice] = []
    private(set) var withdrawn: [UInt64] = []

    func askForPermission() { asked += 1 }

    func show(_ notice: Notice) async -> Bool {
        // The real one also takes a moment.
        await Task.yield()
        if isAllowed { shown.append(notice) }
        return isAllowed
    }

    func withdraw(_ id: UInt64) { withdrawn.append(id) }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class MenuBarTests {
    let files: TemporaryFolder
    let core = StandInCore()
    let system = StandInNotifications()
    let browser: BrowserModel
    var queue: StandInQueue { core.queue }
    var transfers: TransferList { browser.transfers }
    private var opened = 0
    /// An interruption lasts long enough at once, unless a test says otherwise.
    private let isPatient = OSAllocatedUnfairLock(initialState: false)

    init() throws {
        files = try TemporaryFolder()
        browser = BrowserModel(core: core, defaults: files.defaults, notifications: system, patience: { [isPatient] in
            while isPatient.withLock({ $0 }) { try await Task.sleep(for: .milliseconds(1)) }
        }) { _ in }
        browser.openWindow = { [weak self] in self?.opened += 1 }
    }

    private func open(_ first: [Transfer] = []) async throws {
        browser.start()
        core.send([phone()])
        queue.send(first)
        try await waitUntil { transfers.stage == .open && browser.devices.isReady(standInDevice(key: "pixel")) }
    }

    private func send(_ changed: [Transfer]) async throws {
        queue.send(changed)
        queue.send([], isUnsaved: true)
        try await waitUntil { transfers.isUnsaved }
        queue.send([])
        try await waitUntil { !transfers.isUnsaved }
        // An interruption that has lasted long enough is told by a task of its own.
        for _ in 0..<20 { await Task.yield() }
        try await Task.sleep(for: .milliseconds(5))
        await browser.notices.settle()
    }

    // MARK: Notices

    @Test("An operation leads to one notification at its end, however many files it has")
    func onePerOperation() async throws {
        try await open([transfer(1, .done)])
        try await send((2...30).map { transfer($0, $0 == 2 ? .running : .queued, operation: 2, name: "\($0)") })
        #expect(system.asked == 1)
        for id in 2..<UInt64(30) { try await send([transfer(id, .done, operation: 2, copied: 1), transfer(id + 1, .running, operation: 2)]) }
        #expect(system.shown.isEmpty)
        try await send([transfer(30, .done, operation: 2, copied: 1)])
        #expect(system.shown.map(\.id) == [2] && system.shown[0].kind == .finished)
        #expect(system.shown[0].text == "29 items were copied" && browser.notices.banners.isEmpty)
    }

    @Test("A failure says how much is missing, or why if it is about one item")
    func failures() async throws {
        try await open()
        try await send([transfer(1, .running, operation: 1), transfer(2, operation: 1)])
        try await send([transfer(1, .failed, operation: 1, error: .full), transfer(2, .done, operation: 1, copied: 1)])
        try await send([transfer(3, .running)])
        try await send([transfer(3, .failed, error: .full)])
        #expect(system.shown.map(\.kind) == [.incomplete, .incomplete])
        #expect(system.shown[0].text == "1 of 2 items couldn’t be copied completely")
        #expect(system.shown[1].text.hasSuffix("\n" + TransferWording().text(TransferError.full)))
    }

    @Test("What the user canceled or skipped is no news")
    func known() async throws {
        try await open([transfer(1, .running), transfer(2, .running)])
        try await send([transfer(1, .canceled), transfer(2, .done, skipped: 1)])
        #expect(system.shown.isEmpty)
        // Both of an operation, in either way.
        try await send([transfer(3, .running, operation: 3), transfer(4, operation: 3)])
        try await send([transfer(3, .done, operation: 3, skipped: 1), transfer(4, .done, operation: 3, skipped: 2)])
        try await send([transfer(5, .running, operation: 5), transfer(6, operation: 5)])
        try await send([transfer(5, .done, operation: 5, copied: 1)])
        try await send([transfer(6, .canceled, operation: 5)])
        #expect(system.shown.isEmpty)
    }

    @Test("What was canceled or skipped isn't counted, and never hides how the rest went")
    func partly() async throws {
        try await open()
        try await send([
            transfer(1, .running, operation: 1, name: "x"), transfer(2, operation: 1, name: "y"), transfer(3, operation: 1, name: "z"),
        ])
        try await send([transfer(2, .canceled, operation: 1, name: "y")])
        try await send([transfer(1, .done, operation: 1, name: "x", copied: 1)])
        try await send([transfer(3, .done, operation: 1, name: "z", skipped: 1)])
        #expect(system.shown.map(\.text) == ["“\(SafeText.quoted("x"))” was copied"])
        // The failure is told even if the user ends the rest.
        try await send([transfer(4, .running, operation: 4), transfer(5, operation: 4)])
        try await send([transfer(4, .failed, operation: 4, error: .full)])
        try await send([transfer(5, .canceled, operation: 4)])
        #expect(system.shown.count == 2 && system.shown[1].kind == .incomplete)
        // Originals that stayed are told for several items too.
        try await send([transfer(6, .running, operation: 6, moves: true), transfer(7, operation: 6, moves: true)])
        try await send([
            transfer(6, .done, operation: 6, moves: true, copied: 1, kept: 1), transfer(7, .done, operation: 6, moves: true, copied: 1, kept: 1),
        ])
        #expect(system.shown.last?.text == "2 items were copied\n" + TransferWording.kept(2))
    }

    @Test("A short problem with the connection is no news, and a longer one names what waits")
    func shortInterruption() async throws {
        try await open()
        isPatient.withLock { $0 = true }
        try await send([transfer(1, .running, operation: 1, name: "x"), transfer(2, operation: 1, name: "y")])
        try await send([transfer(1, .interrupted, operation: 1, name: "x"), transfer(2, .interrupted, operation: 1, name: "y")])
        try await send([transfer(1, .running, operation: 1, name: "x"), transfer(2, operation: 1, name: "y")])
        isPatient.withLock { $0 = false }
        try await send([])
        #expect(system.shown.isEmpty && system.withdrawn.isEmpty)
        // The first one is done in the same moment.
        try await send([transfer(1, .done, operation: 1, name: "x", copied: 1), transfer(2, .interrupted, operation: 1, name: "y")])
        #expect(system.shown.count == 1 && system.shown.first?.text.hasPrefix("“\(SafeText.quoted("y"))”") == true)
        // Nobody could take it back after the queue has failed.
        queue.fail()
        try await waitUntil { transfers.stage == .failed }
        await browser.notices.settle()
        #expect(system.withdrawn == [1])
    }

    @Test("An unplugged phone leads to one notification for what had begun, which goes when it is back")
    func interrupted() async throws {
        try await open()
        try await send([transfer(1, .running, operation: 1), transfer(2, operation: 1), transfer(3, .paused, operation: 1), transfer(4)])
        try await send([transfer(1, .interrupted, operation: 1, bytes: 5), transfer(2, .interrupted, operation: 1), transfer(4, .interrupted)])
        #expect(system.shown.map(\.id) == [1] && system.shown[0].kind == .interrupted)
        #expect(system.shown[0].text.hasPrefix("2 items") && system.shown[0].text.contains(SafeText.quoted("Pixel 9 Pro")))
        // More about the same is no news.
        try await send([transfer(1, .interrupted, operation: 1, bytes: 6)])
        #expect(system.shown.count == 1 && system.withdrawn.isEmpty)
        try await send([transfer(1, operation: 1), transfer(2, operation: 1), transfer(4)])
        #expect(system.withdrawn == [1])
        try await send([transfer(1, .running, operation: 1)])
        try await send([transfer(1, .interrupted, operation: 1), transfer(2, .interrupted, operation: 1)])
        #expect(system.shown.count == 2)
    }

    @Test("What waited for its phone already when the app was opened is no news")
    func interruptedBefore() async throws {
        try await open([transfer(1, .interrupted, bytes: 5)])
        try await send([transfer(1, .interrupted, bytes: 5)])
        #expect(system.shown.isEmpty)
        // A notification from last time may still be there.
        try await send([transfer(1, .running, bytes: 5)])
        #expect(system.withdrawn == [1])
    }

    @Test("A notification from last time also goes if the phone is there already")
    func continuedBefore() async throws {
        try await open([transfer(1), transfer(2, .done)])
        await browser.notices.settle()
        #expect(system.withdrawn == [1] && system.shown.isEmpty)
    }

    @Test("Without permission, the window shows the newest ones, one for each operation")
    func banners() async throws {
        system.isAllowed = false
        try await open()
        try await send([transfer(1, .running)])
        try await send([transfer(1, .interrupted)])
        #expect(browser.notices.banners.map(\.kind) == [.interrupted])
        try await send([transfer(1, .running)])
        #expect(browser.notices.banners.isEmpty)
        try await send([transfer(1, .interrupted)])
        try await send([transfer(1, .done, copied: 1)])
        #expect(browser.notices.banners.map(\.kind) == [.finished])
        for id in 2...UInt64(5) {
            try await send([transfer(id, .running)])
            try await send([transfer(id, .failed, error: .full)])
        }
        #expect(browser.notices.banners.map(\.id) == [5, 4, 3] && system.shown.isEmpty)
        browser.notices.close(4)
        #expect(browser.notices.banners.map(\.id) == [5, 3])
        _ = try draw(NoticeBanners(notices: browser.notices, showTransfers: {}), "notices")
    }

    @Test("Only good news goes by itself, once somebody could have seen it")
    func closing() {
        #expect(NoticeBanner.mayClose(.finished, isInFront: true, isUsed: false))
        #expect(!NoticeBanner.mayClose(.finished, isInFront: false, isUsed: false))
        #expect(!NoticeBanner.mayClose(.finished, isInFront: true, isUsed: true))
        #expect(!NoticeBanner.mayClose(.incomplete, isInFront: true, isUsed: false))
        #expect(!NoticeBanner.mayClose(.interrupted, isInFront: true, isUsed: false))
    }

    // MARK: The menu bar item

    @Test("The symbol carries what VoiceOver says, because the menu bar takes nothing else")
    func spoken() async throws {
        try await open()
        let idle = MenuBarLabel.symbol(transfers.totals, needsLook: false)
        #expect(idle.accessibilityDescription == "Freight Commander" && idle.isTemplate && idle.size == CGSize(width: 21, height: 18))
        try await send([transfer(1, .running)])
        #expect(MenuBarLabel.symbol(transfers.totals, needsLook: false).accessibilityDescription == "Freight Commander, 1 transfer in progress")
        let look = MenuBarLabel.symbol(transfers.totals, needsLook: true).accessibilityDescription
        #expect(look == "Freight Commander, Needs attention, 1 transfer in progress")
    }

    @Test("Commands about files do nothing while the window can't be seen, and a problem opens it")
    func closedWindow() async throws {
        try await open()
        var acts = 0
        browser.ifWindowInFront { acts += 1 }
        #expect(acts == 0)
        let window = StandInWindow(browser)
        browser.ifWindowInFront { acts += 1 }
        #expect(acts == 1 && opened == 0)
        #expect(!window.isVisible)
        browser.copies.problem = CopyStarter.Problem(title: "", text: "")
        browser.changes.problem = CopyStarter.Problem(title: "", text: "")
        #expect(opened == 2)
        browser.copies.problem = nil
        #expect(opened == 2)
    }

    @Test("The three transfers are those that matter most")
    func mostImportant() async throws {
        try await open([
            transfer(1, .paused), transfer(2, .done), transfer(3), transfer(4, .asking, question: 1), transfer(5, .running),
            transfer(6, .failed),
        ])
        #expect(transfers.mostImportant(3).map(\.id) == [5, 4, 1])
        #expect(transfers.mostImportant(9).map(\.id) == [5, 4, 1, 3])
    }

    @Test("The menu bar shows a percentage only while something is copied, and never 100 %")
    func progress() async throws {
        let locale = Locale(identifier: "en_US")
        try await open([transfer(1, .interrupted, bytes: 50)])
        #expect(MenuBarLabel.progress(transfers.totals, locale: locale) == nil)
        try await send([transfer(1, .running, bytes: 57)])
        #expect(MenuBarLabel.progress(transfers.totals, locale: locale) == "57%")
        try await send([transfer(1, .verifying, bytes: 100)])
        #expect(MenuBarLabel.progress(transfers.totals, locale: locale) == "99%")
    }

    @Test("Everything in the menu bar item works while the window is closed")
    func withoutWindow() async throws {
        try await open([transfer(1, .running)])
        #expect(browser.window == nil)
        browser.showTransfers()
        #expect(opened == 1 && browser.isShowingTransfers)
        browser.showImportInWindow()
        #expect(opened == 2 && browser.smartImport != nil)
        browser.closeImport()
        // The question comes first.
        browser.isShowingTransfers = false
        try await send([transfer(2, .asking, question: 1)])
        browser.showTransfers()
        browser.showImportInWindow()
        #expect(opened == 4 && !browser.isShowingTransfers && browser.smartImport == nil)
    }

    @Test("If ejecting from the menu bar doesn't work, the window opens with the message")
    func ejecting() async throws {
        try await open()
        let id = standInDevice(key: "pixel")
        browser.ejectFromMenuBar(id)
        try await waitUntil { core.closed == [id] && !browser.devices.isEjecting(id) }
        #expect(opened == 0)
        core.closeError = DeviceError.Internal
        browser.ejectFromMenuBar(id)
        try await waitUntil { opened == 1 }
        #expect(browser.devices.ejectProblem != nil)
    }

    @Test("The item is drawn with and without phones and transfers, and keeps its width")
    func drawing() async throws {
        let empty = try draw(MenuBarView(browser: browser), "menubar-empty")
        let long = String(repeating: "A very long name ", count: 12)
        try await open([
            transfer(1, .running, name: long, bytes: 40_000_000, totalBytes: 100_000_000, speed: 20_000_000, secondsLeft: 3),
            transfer(2, .asking, question: 1), transfer(3), transfer(4), transfer(5), transfer(6, .failed, error: .full),
        ])
        let full = try draw(MenuBarView(browser: browser), "menubar")
        _ = try draw(MenuBarView(browser: browser), "menubar-dark", dark: true)
        _ = try draw(MenuBarView(browser: browser).environment(\.layoutDirection, .rightToLeft), "menubar-rtl")
        #expect(empty.width == 320 && full.width == 320 && full.height > empty.height)
        _ = try draw(MenuBarLabel(transfers: transfers), "menubar-label")
        #expect(MenuBarView.failed(1) == "1 transfer has failed" && MenuBarView.failed(2) == "2 transfers have failed")
    }

    private func draw(_ view: some View, _ name: String, dark: Bool = false) throws -> NSSize {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        host.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        host.frame.size = host.fittingSize
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        if let folder = ProcessInfo.processInfo.environment["FERRY_PICTURES"] {
            try picture.representation(using: .png, properties: [:])?.write(to: URL(filePath: folder).appending(path: "\(name).png"))
        }
        return host.bounds.size
    }
}
