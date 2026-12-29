// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// Draws the transfers without opening a window. To look at the pictures, set the variable
/// FERRY_PICTURES to a folder.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct TransferViewTests {
    private let queue = StandInQueue()
    private let list: TransferList
    private let files: TemporaryFolder

    init() throws {
        files = try TemporaryFolder()
        list = TransferList { [queue] in queue }
    }

    private func actions() -> TransferActions {
        let chooser = FakeChooser()
        let access = FolderAccess(
            store: FolderStore(defaults: files.defaults), chooser: chooser, system: FakeFolderSystem()
        )
        return TransferActions(
            transfers: list, devices: DeviceList(core: StandInCore()),
            copies: CopyStarter(transfers: list, access: access, chooser: chooser)
        )
    }

    private func open(_ transfers: [Transfer]) async throws {
        queue.damaged = "/Users/me/Library/Application Support/Freight Commander/mac-queue.damaged"
        list.start()
        queue.send(transfers)
        try await waitUntil { list.stage == .open }
    }

    /// Draws a view and returns its size.
    @discardableResult
    private func draw(_ view: some View, _ name: String, dark: Bool = false) throws -> NSSize {
        try drawn(view, name, dark: dark).frame.size
    }

    private func drawn(_ view: some View, _ name: String, dark: Bool = false) throws -> NSView {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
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
        return host
    }

    @Test("The list is drawn in light and dark, from right to left, and with large text")
    func popover() async throws {
        let long = String(repeating: "A very long name ", count: 12)
        try await open([
            transfer(1, .running, name: long, bytes: 40_000_000, totalBytes: 100_000_000, speed: 20_000_000, secondsLeft: 3),
            transfer(2, .failed, name: "b.jpg", error: .noAccess),
            transfer(3, .done, name: "Camera", moves: true, copied: 9, kept: 2, leftovers: 1),
            transfer(4, .interrupted, isToDevice: true, bytes: 1),
        ])
        let view = TransfersView(actions: actions())
        try check(view, "transfers")
        try check(view, "transfers-dark", dark: true)
        try check(view.environment(\.layoutDirection, .rightToLeft), "transfers-rtl")
        try check(view.dynamicTypeSize(.accessibility1), "transfers-large")
        // Only what has more to say is higher, and a long name doesn't make its row wider.
        let heights = try list.items.map { item in
            let row = TransferRow(item: item, actions: actions()).frame(width: 430)
            return (item.id, try draw(row, "row-\(item.id)").height)
        }
        let height = Dictionary(uniqueKeysWithValues: heights)
        #expect(try #require(height[3]) > #require(height[1]))
    }

    /// Whether the list has every row, and none is cut off or wider than the popover.
    private func check(_ view: some View, _ name: String, dark: Bool = false) throws {
        let host = try drawn(view, name, dark: dark)
        func tables(_ view: NSView) -> [NSTableView] {
            (view as? NSTableView).map { [$0] } ?? view.subviews.flatMap(tables)
        }
        let table = try #require(tables(host).first)
        #expect(table.numberOfRows == list.items.count)
        // The title and the damaged file are above it.
        #expect(table.convert(table.bounds, to: host).width <= host.bounds.width)
        for row in 0..<table.numberOfRows {
            let cell = try #require(table.view(atColumn: 0, row: row, makeIfNecessary: true))
            cell.layoutSubtreeIfNeeded()
            #expect(cell.fittingSize.height <= table.rect(ofRow: row).height + 1)
            #expect(table.rect(ofRow: row).height > 40)
        }
    }

    /// A window that says it is on the screen, or not.
    private final class Window: NSWindow {
        var isShown = false
        override var isVisible: Bool { isShown }
    }

    @Test("A question counts as shown only when its window is, and never keeps the app from quitting")
    func watching() {
        let window = Window(contentRect: .zero, styleMask: [], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.preventsApplicationTerminationWhenModal = true
        let view = SheetWatcherView()
        var shown = 0
        view.onShown = { shown += 1 }
        window.contentView = view
        view.look()
        NotificationCenter.default.post(name: NSWindow.didUpdateNotification, object: window)
        #expect(shown == 0 && !window.preventsApplicationTerminationWhenModal)
        window.isShown = true
        NotificationCenter.default.post(name: NSWindow.didUpdateNotification, object: window)
        #expect(shown == 1)
    }

    @Test("The question itself says when it is shown")
    func watchingQuestion() async throws {
        try await open([transfer(1, .asking, question: 1)])
        let conflict = try #require(list.questions.current)
        let host = NSHostingView(rootView: ConflictView(conflict: conflict, transfers: list))
        let window = Window(contentRect: NSRect(origin: .zero, size: host.fittingSize), styleMask: [], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        #expect(!list.questions.isShown)
        window.isShown = true
        NotificationCenter.default.post(name: NSWindow.didUpdateNotification, object: window)
        #expect(list.questions.isShown)
    }

    @Test("A dialog belongs to the window, and not to the popover that it was opened from")
    func panels() {
        let (main, popover, sheet) = (Window(), Window(), Window())
        [main, popover, sheet].forEach { $0.isReleasedWhenClosed = false }
        popover.parent = main
        #expect(FolderPanel.window(popover) === main && FolderPanel.window(main) === main)
        #expect(FolderPanel.window(sheet) === sheet && FolderPanel.window(nil) == nil)
        popover.parent = nil
    }

    @Test("The question has all of its buttons, also with long names")
    func question() async throws {
        let long = String(repeating: "A very long name ", count: 12)
        try await open([
            transfer(1, .asking, operation: 1, name: "a.jpg", question: 1, conflicts: 1),
            transfer(2, .asking, operation: 1, name: "b.jpg", question: 2, conflicts: 1),
        ])
        let one = try draw(ConflictView(conflict: #require(list.questions.current), transfers: list), "question")
        _ = try draw(ConflictView(conflict: #require(list.questions.current), transfers: list), "question-dark", dark: true)
        queue.send([transfer(1, .earlierCopyMissing, operation: 1, name: long, question: 3)])
        try await waitUntil { list.questions.current?.first.transfer == 2 || list.questions.current?.isEarlierCopyMissing == true }
        queue.send([], removed: [2])
        try await waitUntil { list.questions.current?.isEarlierCopyMissing == true }
        let other = try draw(ConflictView(conflict: #require(list.questions.current), transfers: list), "question-missing")
        #expect(one.width == 520 && other.width == 520 && other.height > one.height * 0.8 && other.height < 480)
    }

    /// The time that this thread has worked. Other programs and tests don't count.
    private func work(_ action: () -> Void) -> Double {
        let start = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
        action()
        return Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - start)
    }

    @Test("With 10,000 transfers, one change is little work, and all together only as much more as there are more")
    func many() throws {
        func change(_ transfers: [Transfer]) -> QueueChange { QueueChange(transfers: transfers, removed: [], isUnsaved: false) }
        /// Adds this many, and then all of them ask.
        func fill(_ count: UInt64) -> (list: TransferList, work: Double) {
            let list = TransferList { [queue] in queue }
            let all = change((1...count).map { transfer($0, operation: 1) })
            let asking = change((1...count).map { transfer($0, .asking, operation: 1, question: $0) })
            let work = work { list.receive(all) } + work { list.receive(asking) }
            #expect(list.items.count == Int(count) && list.questions.current?.others.count == Int(count) - 1)
            return (list, work)
        }
        // The best of a few, because the first time is always slower.
        let few = (0..<5).map { _ in fill(1_000).work }.min() ?? 0
        let (list, all) = fill(10_000)
        // Ten times as much, with room for memory that is slower. If each one looked at all
        // others, it would be a hundred times as much.
        #expect(all < few * 40)

        list.receive(change((1...10_000).map { transfer($0, operation: 1) }))
        let before = list.items
        let steps = (1...50).map { bytes in
            let new = change([transfer(1, .running, operation: 1, bytes: UInt64(bytes))])
            return work { list.receive(new) }
        }
        #expect((steps.min() ?? .infinity) < all / 50)
        #expect(zip(before, list.items).allSatisfy { $0 === $1 })
    }
}
