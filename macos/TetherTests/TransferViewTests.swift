// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// Draws the transfers without opening a window. To look at the pictures, set the variable
/// TETHER_PICTURES to a folder.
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
        queue.damaged = "/Users/me/Library/Application Support/Tether/mac-queue.damaged"
        list.start()
        queue.send(transfers)
        try await waitUntil { list.stage == .open }
    }

    /// Draws a view and returns its size.
    private func draw(_ view: some View, _ name: String, dark: Bool = false) throws -> NSSize {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        host.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        if let folder = ProcessInfo.processInfo.environment["TETHER_PICTURES"] {
            try picture.representation(using: .png, properties: [:])?.write(to: URL(filePath: "\(folder)/\(name).png"))
        }
        return host.frame.size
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
        #expect(try draw(view, "transfers") == NSSize(width: 460, height: 420))
        _ = try draw(view, "transfers-dark", dark: true)
        _ = try draw(view.environment(\.layoutDirection, .rightToLeft), "transfers-rtl")
        _ = try draw(view.dynamicTypeSize(.accessibility1), "transfers-large")
        for item in list.items {
            _ = try draw(TransferRow(item: item, actions: actions()).frame(width: 430), "row-\(item.id)")
        }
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

    @Test("10,000 transfers: adding them, and each change of one, take no noticeable time")
    func many() async throws {
        let count: UInt64 = 10_000
        let clock = ContinuousClock()
        let all = (1...count).map { transfer($0, operation: 1) }
        let add = clock.measure { list.receive(QueueChange(transfers: all, removed: [], isUnsaved: false)) }
        #expect(list.items.count == 10_000)
        let first = list.items
        let step = clock.measure {
            for bytes in 1...100 {
                list.receive(QueueChange(
                    transfers: [transfer(1, .running, operation: 1, bytes: UInt64(bytes))], removed: [], isUnsaved: false
                ))
            }
        } / 100
        #expect(zip(first, list.items).allSatisfy { $0 === $1 })
        let asking = all.map { transfer($0.id, .asking, operation: 1, question: $0.id) }
        let ask = clock.measure { list.receive(QueueChange(transfers: asking, removed: [], isUnsaved: false)) }
        #expect(list.questions.current?.others.count == 9_999)
        print("10,000 transfers: added in \(add), one change \(step), all ask \(ask)")
        // Five changes in a second must leave the main thread nearly all of its time. This is
        // the slow version of the app, and other tests run at the same time.
        #expect(step < .milliseconds(20) && add < .seconds(2) && ask < .seconds(2))
    }
}
