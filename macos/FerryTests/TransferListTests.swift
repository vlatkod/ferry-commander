// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Foundation
import Testing

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class TransferListTests {
    let files: TemporaryFolder
    let core = StandInCore()
    let browser: BrowserModel
    var queue: StandInQueue { core.queue }
    var transfers: TransferList { browser.transfers }
    private var spoken: [String] = []
    private var asked: [NSAlert] = []
    private var reply = NSApplication.ModalResponse.alertFirstButtonReturn

    init() throws {
        files = try TemporaryFolder()
        weak var me: TransferListTests?
        browser = BrowserModel(
            core: core, defaults: files.defaults,
            confirm: { alert in
                me?.asked.append(alert)
                return me?.reply ?? .alertFirstButtonReturn
            },
            announce: { me?.spoken.append($0) }
        )
        me = self
    }

    private func open(_ first: [Transfer] = []) async throws {
        browser.start()
        core.send([phone()])
        queue.send(first)
        try await waitUntil { transfers.stage == .open && browser.devices.isReady(standInDevice(key: "pixel")) }
    }

    private func send(_ changed: [Transfer], removed: [UInt64] = []) async throws {
        queue.send(changed, removed: removed)
        // One more change, which arrives only after this one.
        queue.send([], isUnsaved: true)
        try await waitUntil { transfers.isUnsaved }
        queue.send([])
        try await waitUntil { !transfers.isUnsaved }
    }

    // MARK: The list

    @Test("The newest transfer is on top, and a change touches only its own row")
    func order() async throws {
        try await open([transfer(1), transfer(2)])
        let rows = transfers.items
        #expect(rows.map(\.id) == [2, 1])
        try await send([transfer(1, .running, bytes: 50), transfer(3)])
        #expect(transfers.items.map(\.id) == [3, 2, 1])
        #expect(transfers.items[2] === rows[1] && rows[1].transfer.bytes == 50)
        try await send([], removed: [2, 9])
        #expect(transfers.items.map(\.id) == [3, 1])
        #expect(transfers.totals.unfinished == 2)
    }

    @Test("Progress goes only forward while files are finished, and starts again after the last")
    func progress() async throws {
        try await open([transfer(1, .running, bytes: 50), transfer(2)])
        #expect(transfers.totals.progress == 0.25)
        try await send([transfer(1, .done, bytes: 100)])
        #expect(transfers.totals.progress == 0.5)
        try await send([transfer(2, .done, bytes: 100)])
        #expect(transfers.totals.progress == nil && transfers.totals.clearable == 2)
        try await send([transfer(3, .running, bytes: 10)])
        #expect(transfers.totals.progress == 0.1)
    }

    @Test("Each button asks only for transfers that it can do something about")
    func buttons() async throws {
        try await open([
            transfer(1, .running), transfer(2, .paused), transfer(3, .failed, error: .full), transfer(4, .done),
            transfer(5, .canceled), transfer(6, .asking, question: 1), transfer(7, .interrupted),
        ])
        transfers.pauseAll()
        transfers.resumeAll()
        transfers.clearCompleted()
        transfers.retry(transfers.items)
        transfers.cancel(transfers.items)
        #expect(queue.calls == [.pause([7, 1]), .resume([2]), .clear([5, 4]), .retry([3]), .cancel([7, 6, 2, 1])])
    }

    @Test("A queue that can't be used says why, and can be tried again")
    func unavailable() async throws {
        core.queueError = .InUse
        browser.start()
        try await waitUntil { transfers.stage == .unavailable(.InUse) }
        #expect(TransferWording.banner(transfers)?.canTryAgain == true)
        await #expect(throws: QueueAddError.Stopped) {
            try await transfers.add(NewTransfers(
                device: standInDevice(key: "pixel"), storage: standInStorage(number: 1), moves: false, items: []
            ))
        }
        core.queueError = .Newer
        transfers.start()
        try await waitUntil { transfers.stage == .unavailable(.Newer) }
        #expect(TransferWording.banner(transfers)?.canTryAgain == false)
        core.queueError = nil
        queue.damaged = "/queue/damaged"
        queue.send([transfer(1, .paused)])
        transfers.start()
        try await waitUntil { transfers.stage == .open }
        #expect(TransferWording.banner(transfers)?.text.contains("/queue/damaged") == true)

        queue.fail()
        try await waitUntil { transfers.stage == .failed }
        #expect(transfers.items.isEmpty && transfers.totals == TransferTotals())
        #expect(TransferWording.banner(transfers)?.canTryAgain == true)
    }

    // MARK: Quitting and ejecting

    @Test("Quitting asks only if something would stop, and goes on only with “Quit Anyway”")
    func quitting() async throws {
        try await open([transfer(1, .paused), transfer(2, .interrupted), transfer(3, .failed)])
        #expect(browser.mayQuit() && asked.isEmpty)
        try await send([transfer(4, .running)])
        #expect(!browser.mayQuit() && asked.count == 1)
        #expect(asked[0].informativeText.contains("(3)"))
        #expect(asked[0].buttons.map(\.title) == ["Keep Transferring", "Quit Anyway"])
        #expect(asked[0].buttons.map(\.keyEquivalent) == ["\r", ""])
        reply = .alertSecondButtonReturn
        #expect(browser.mayQuit())
    }

    @Test("Before quitting, the user hears that dragged files don't continue next time")
    func quittingDragged() async throws {
        try await open()
        let own = "\(FolderGate.ownFolder)/x"
        // It only waits, but the Finder doesn't.
        try await send([transfer(1, .interrupted, macFolder: own)])
        #expect(!browser.mayQuit())
        let first = try #require(asked.last).informativeText
        #expect(!first.contains("next time") && first.contains("(1)"))
        try await send([transfer(2, .paused), transfer(3, .paused)])
        #expect(!browser.mayQuit())
        let both = try #require(asked.last).informativeText
        #expect(both.contains("will stop (2)") && both.contains("canceled (1)"))
    }

    @Test("Ejecting asks first, and changes nothing if the user keeps transferring")
    func ejectingKeeps() async throws {
        try await open([transfer(1, .running), transfer(2, device: "other")])
        let id = standInDevice(key: "pixel")
        await browser.devices.eject(id)
        #expect(asked.count == 1 && asked[0].buttons[0].title == "Keep Transferring")
        #expect(asked[0].informativeText.contains("(1)"))
        #expect(core.closed.isEmpty && queue.calls.isEmpty && browser.devices.canEject(id))
    }

    @Test("Ejecting lets go of the phone only after its transfers have ended")
    func ejecting() async throws {
        try await open([transfer(1, .running), transfer(2, device: "other"), transfer(3)])
        let id = standInDevice(key: "pixel")
        reply = .alertSecondButtonReturn
        let ejecting = Task { await browser.devices.eject(id) }
        try await waitUntil { queue.calls == [.cancel([3, 1])] }
        #expect(browser.devices.isEjecting(id))
        // Nothing may be added now.
        await #expect(throws: QueueAddError.NotConnected) {
            try await transfers.add(NewTransfers(
                device: id, storage: standInStorage(number: 1), moves: false, items: []
            ))
        }
        // This one still finishes a file on the phone.
        try await send([transfer(3, .canceled), transfer(1, .canceled, isStopping: true)])
        #expect(core.closed.isEmpty)
        try await send([transfer(1, .canceled)])
        await ejecting.value
        #expect(core.closed == [id] && !browser.devices.isEjecting(id))
    }

    @Test("Ejecting doesn't ask if nothing is unfinished on that phone")
    func ejectingAtOnce() async throws {
        try await open([transfer(1, .done), transfer(2, device: "other")])
        await browser.devices.eject(standInDevice(key: "pixel"))
        #expect(asked.isEmpty && core.closed.count == 1)
    }

    // MARK: VoiceOver

    @Test("VoiceOver hears the start and the result of what was started together, and nothing between")
    func announcements() async throws {
        try await open([transfer(1, .done)])
        spoken = []
        try await send([transfer(2, .running, operation: 2, name: "x"), transfer(3, operation: 2)])
        for bytes in 1..<20 { try await send([transfer(2, .running, operation: 2, name: "x", bytes: UInt64(bytes))]) }
        try await send([transfer(2, .done, operation: 2, name: "x"), transfer(3, .running, operation: 2)])
        #expect(spoken == ["Copying 2 items"])
        try await send([transfer(3, .failed, operation: 2, error: .full)])
        #expect(spoken == ["Copying 2 items", "1 of 2 items couldn’t be copied completely"])
        try await send([transfer(4, .running)])
        try await send([transfer(4, .canceled)])
        #expect(spoken.count == 3)
        try await send([transfer(5, .asking, name: "y", question: 1)])
        #expect(spoken.last == "“\(SafeText.quoted("y"))” already exists in “\(SafeText.quoted("Pictures"))”")
    }

    @Test("VoiceOver hears about 50 dragged files once at the start and once at the end")
    func draggedAnnouncements() async throws {
        try await open()
        spoken = []
        func dragged(_ id: UInt64, _ state: TransferState) -> Transfer {
            transfer(id, state, macFolder: "\(FolderGate.ownFolder)/\(id)")
        }
        try await send((1...50).map { dragged($0, $0 == 1 ? .running : .queued) })
        for id in 1..<UInt64(50) { try await send([dragged(id, .done), dragged(id + 1, .running)]) }
        try await send([dragged(50, .done)])
        #expect(spoken == ["Copying 50 items", "50 items were copied"])
        // What comes later is something else.
        try await send([dragged(51, .running)])
        try await send([dragged(51, .done)])
        #expect(spoken.count == 4 && spoken.last?.contains("was copied") == true)
    }

    @Test("The folder on the phone is read again once files have come into it")
    func refresh() async throws {
        core.set(folder("/"), ["a"])
        try await open()
        try await waitUntil { browser.pane.contents?.isSettled == true }
        let reads = { @MainActor in self.core.reads.filter { $0 == folder("/") }.count }
        let before = reads()
        try await send([transfer(1, .done, deviceFolder: "/")])
        #expect(reads() == before)
        try await send([transfer(2, .done, isToDevice: true, deviceFolder: "/")])
        try await waitUntil { reads() == before + 1 }
    }

    // MARK: Conflicts

    /// A clock that stands still until the test moves it.
    private final class Clock { var now = ContinuousClock.now }

    private func asking(_ clock: Clock, _ first: [Transfer]) async throws -> TransferList {
        let list = TransferList(now: { clock.now }, open: { [queue] in queue })
        list.start()
        queue.send(first)
        try await waitUntil { list.stage == .open }
        return list
    }

    @Test("An answer is only for the question on the screen, and a new one ignores clicks for a moment")
    func answers() async throws {
        let clock = Clock()
        let list = try await asking(clock, [transfer(1, .asking, question: 1)])
        let first = try #require(list.questions.current)
        // It waits behind another dialog, so no key can be meant for it.
        clock.now += .seconds(9)
        list.cancelOperation(first)
        list.questions.shown(first)
        list.answer(first, .replace, all: false)
        list.cancelOperation(first)
        #expect(queue.calls.isEmpty)
        clock.now += .seconds(1)

        // The file in the way changed, so the question is another one now.
        queue.send([transfer(1, .asking, question: 2)])
        try await waitUntil { list.questions.current != first }
        list.answer(first, .replace, all: false)
        let second = try #require(list.questions.current)
        list.questions.shown(first)
        clock.now += .seconds(1)
        list.questions.shown(second)
        list.answer(second, .replace, all: false)
        #expect(queue.calls.isEmpty)
        clock.now += .seconds(1)
        list.answer(first, .replace, all: false)
        #expect(queue.calls.isEmpty)
        list.answer(second, .skip, all: false)
        #expect(queue.calls == [.decide([standInQuestion(transfer: 1, number: 2)], .skip)])
        #expect(list.questions.current == nil)

        // A second click, and the old question once more before the queue has seen the answer.
        list.answer(second, .replace, all: false)
        queue.send([transfer(1, .asking, question: 2), transfer(9)])
        try await waitUntil { list.items.count == 2 }
        #expect(queue.calls.count == 1 && list.questions.current == nil)
    }

    @Test("“Apply to all” covers the same questions of the same operation, and says how many files")
    func applyToAll() async throws {
        let clock = Clock()
        let list = try await asking(clock, [
            transfer(1, .asking, operation: 1, name: "Camera", question: 1, conflicts: 3, firstConflict: "Camera/a"),
            transfer(2, .asking, operation: 1, question: 2, conflicts: 1),
            transfer(3, .asking, operation: 3, question: 3, conflicts: 1),
            transfer(4, .earlierCopyMissing, operation: 1, question: 4, conflicts: 1),
        ])
        let conflict = try #require(list.questions.current)
        #expect(conflict.files(all: false) == 3 && conflict.files(all: true) == 4)
        #expect(TransferWording.title(conflict, all: true).hasPrefix("4 files"))
        #expect(TransferWording.text(conflict, all: false).contains(SafeText.quoted("a")))
        list.questions.shown(conflict)
        clock.now += .seconds(1)
        list.answer(conflict, .keepBoth, all: true)
        #expect(queue.calls == [
            .decide([standInQuestion(transfer: 1, number: 1), standInQuestion(transfer: 2, number: 2)], .keepBoth),
        ])
        #expect(list.questions.current?.first.transfer == 3)
    }

    @Test("“Replace” isn't possible while an earlier copy can't be looked up, but the same question can come back")
    func earlierCopy() async throws {
        let clock = Clock()
        let list = try await asking(clock, [transfer(1, .earlierCopyMissing, question: 1)])
        let conflict = try #require(list.questions.current)
        list.questions.shown(conflict)
        clock.now += .seconds(1)
        list.answer(conflict, .replace, all: false)
        #expect(queue.calls.isEmpty && conflict.isEarlierCopyMissing)
        list.tryAgain(conflict, all: false)
        #expect(queue.calls == [.retry([1])] && list.questions.current == nil)
        queue.send([transfer(1, .earlierCopyMissing, question: 1)])
        try await waitUntil { list.questions.current == conflict }
    }

    @Test("“Cancel All” ends everything that was started together, and nothing else")
    func cancelAll() async throws {
        let clock = Clock()
        let list = try await asking(clock, [
            transfer(1, .done, operation: 1), transfer(2, .asking, operation: 1, question: 1),
            transfer(3, operation: 1), transfer(4, operation: 4),
        ])
        list.questions.shown(try #require(list.questions.current))
        clock.now += .seconds(1)
        list.cancelOperation(try #require(list.questions.current))
        #expect(queue.calls == [.cancel([3, 2])] && list.questions.current == nil)
    }

    // MARK: Wording

    @Test("Each state says what is going on and what helps")
    func states() {
        let wording = TransferWording(format: ItemFormat(locale: Locale(identifier: "en_US")))
        func status(_ transfer: Transfer, _ status: DeviceStatus? = nil) -> String {
            wording.status(transfer, device: "Pixel", status: status)
        }
        let running = transfer(1, .running, bytes: 1_000_000, totalBytes: 4_000_000, speed: 2_000_000, secondsLeft: 130)
        #expect(status(running) == "1 MB of 4 MB · 2 MB/s · 2 min left" || status(running).contains("2 min"))
        #expect(status(transfer(1, .paused, isStopping: true)) == "Stopping…")
        #expect(status(transfer(1, .locked)).contains("unlock"))
        #expect(status(transfer(1, .notShared)).contains("share all files"))
        #expect(status(transfer(1, .interrupted), .inUse).contains("another app"))
        #expect(status(transfer(1, .interrupted, isToDevice: true, bytes: 5)).contains("starts again"))
        #expect(status(transfer(1, .interrupted, device: "wifi:1", isToDevice: true, bytes: 5)).contains("resume"))
        #expect(status(transfer(1, .interrupted, bytes: 5)).contains("resume"))
        #expect(status(transfer(1, .failed, failed: 1)) == "1 item couldn’t be copied")
        #expect(wording.notes(transfer(1, .done, moves: true, copied: 2, kept: 2)) == ["Copied. 2 originals stayed where they are."])
    }

    @Test("A phone that isn't connected has the name that it had")
    func deviceNames() async throws {
        try await open()
        let actions = browser.transferActions
        let evil = "Pixel\u{202E}"
        #expect(actions.name(of: transfer(1, device: "gone", deviceName: "Anna’s phone")) == "Anna’s phone")
        #expect(actions.name(of: transfer(1, device: "gone")) == DeviceWording.unnamed)
        #expect(!actions.name(of: transfer(1, device: "gone", deviceName: evil)).contains("\u{202E}"))
        // What it is called now counts more.
        #expect(actions.name(of: transfer(1, deviceName: "Old name")) != "Old name")
    }

    @Test("Names in transfers can't disturb the text around them")
    func untrusted() {
        let evil = "a\u{202E}gpj.exe\n"
        #expect(!TransferItem(transfer(1, name: evil)).name.contains("\u{202E}"))
        let shown = TransferWording.destination(transfer(1, macFolder: "/Users/me/\(evil)"), device: "Pixel")
        #expect(!shown.contains("\u{202E}") && !shown.contains("\n"))
        let details = TransferDetails(
            failures: [FailedItem(path: evil, error: .disk(detail: standInDetail(text: evil)))],
            kept: [KeptOriginal(path: evil, reason: .changed)],
            leftovers: [LeftoverFile(path: evil, isOnDevice: true, kind: .incomplete)]
        )
        for line in TransferWording().lines(details) {
            #expect(!line.path.contains("\u{202E}") && !line.text.contains("\u{202E}"))
        }
    }
}
