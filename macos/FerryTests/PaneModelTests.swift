// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PaneModelTests {
    private let core = StandInCore()
    private let defaults: TemporaryFolder
    private let browser: BrowserModel
    private var pane: PaneModel { browser.pane }

    init() throws {
        defaults = try TemporaryFolder()
        browser = BrowserModel(core: core, defaults: defaults.defaults) { _ in }
        core.set(folder("/"), .init(pages: [[directory("DCIM"), directory("Download"), file("notes.txt")]]))
        core.set(folder("/DCIM"), .init(pages: [[directory("Camera"), file("a"), file("b")]]))
        core.set(folder("/DCIM/Camera"), ["1.jpg", "2.jpg"])
        core.set(folder("/Download"), [])
        browser.start()
    }

    private func connect(_ devices: Device...) async throws {
        core.send(devices)
        try await waitUntil { browser.devices.devices == devices }
    }

    private func settled(_ path: String) async throws {
        try await waitUntil { pane.contents?.folder?.path == folder(path).path && pane.contents?.isSettled == true }
    }

    private func item(_ name: String) throws -> FileItem {
        try #require(pane.contents?.shown.first { $0.entry.name == name })
    }

    @Test("The first phone that is ready is shown, and nothing is read before")
    func connecting() async throws {
        #expect(pane.screen == .waiting)
        for status in [DeviceStatus.connecting, .inUse, .notReady] {
            try await connect(phone(status))
            #expect(pane.screen == .device(status))
        }
        #expect(core.reads.isEmpty)
        try await connect(phone(.notReady), phone(key: "tablet"))
        #expect(pane.device == phone(key: "tablet").id)
    }

    @Test("A phone that becomes ready is shown without asking")
    func becomesReady() async throws {
        try await connect(phone(.connecting))
        try await connect(phone())
        try await settled("/")
        #expect(pane.screen == .files && pane.pathNames == ["Pixel 9 Pro"])
    }

    @Test("Going back returns to the selection and the position")
    func backAndForward() async throws {
        try await connect(phone())
        try await settled("/")
        pane.open(try item("DCIM"))
        try await settled("/DCIM")
        let selected = try item("b").id
        pane.contents?.select([selected])
        pane.contents?.position = .top(selected, offset: 7)
        pane.open(try item("Camera"))
        try await settled("/DCIM/Camera")
        #expect(pane.canGoBack && !pane.canGoForward)

        pane.goBack()
        // At once, before the folder was read again.
        #expect(pane.contents?.selectedItems.map(\.id) == [selected])
        #expect(pane.contents?.pendingPosition == .top(selected, offset: 7))
        try await settled("/DCIM")
        #expect(pane.contents?.selection == [selected])
        pane.goForward()
        try await settled("/DCIM/Camera")
        #expect(!pane.canGoForward)

        pane.goUp()
        try await settled("/DCIM")
        #expect(pane.contents?.selectedItems.map(\.entry.name) == ["Camera"])
        pane.openAncestor(0)
        #expect(pane.contents?.folder == folder("/") && !pane.canGoUp)
    }

    @Test("Moving on cancels the reading")
    func movingOn() async throws {
        // Without the search for shortcuts. It reads the same folder, and could take the only
        // page that arrives.
        let core = StandInCore()
        core.set(folder("/"), .init(pages: [[directory("DCIM")], [file("x")]], isHeld: true))
        core.set(folder("/DCIM"), ["a"])
        let devices = DeviceList(core: core)
        let pane = PaneModel(devices: devices, preferences: BrowsePreferences(defaults: defaults.defaults), access: browser.access)
        devices.onChange { pane.devicesChanged() }
        devices.start()
        core.send([phone()])
        try await waitUntil { pane.contents != nil }
        core.deliver(folder("/"))
        try await waitUntil { pane.contents?.shown.count == 1 }
        pane.open(try #require(pane.contents?.shown.first))
        try await waitUntil { core.cancelled == [folder("/")] }
        try await waitUntil { pane.contents?.folder == folder("/DCIM") && pane.contents?.isSettled == true }
        pane.goBack()
        #expect(pane.contents?.isSettled == false)
    }

    @Test("Locking hides the files, and unlocking brings back the folder and the selection")
    func locking() async throws {
        try await connect(phone())
        try await settled("/")
        pane.open(.phone(folder("/DCIM")))
        try await settled("/DCIM")
        let selected = try item("a").id
        pane.contents?.select([selected])

        try await connect(phone(.notReady))
        #expect(pane.screen == .device(.notReady))
        #expect(pane.contents?.shown.isEmpty == true && !pane.canGoBack && !pane.canGoUp && !pane.canOpenSelection)
        try await connect(phone())
        try await settled("/DCIM")
        #expect(pane.contents?.selection == [selected])
    }

    @Test("After unplugging nothing old is shown, and the same folder comes back without a selection")
    func replugging() async throws {
        try await connect(phone())
        try await settled("/")
        pane.open(.phone(folder("/DCIM")))
        try await settled("/DCIM")
        pane.contents?.select([try item("a").id])
        try await connect()
        #expect(pane.screen == .waiting && pane.contents?.shown.isEmpty == true)

        // The storage has another number now.
        core.set(folder("/DCIM", storage: 8), ["a"])
        try await connect(phone(.connecting))
        #expect(pane.screen == .device(.connecting))
        try await connect(phone(.ready(storages: [storage(8)]), connections: 2))
        try await waitUntil { pane.contents?.isSettled == true }
        #expect(pane.contents?.folder == folder("/DCIM", storage: 8) && pane.contents?.shown.count == 1)
        #expect(pane.contents?.selection.isEmpty == true && pane.canGoBack)
    }

    @Test("If the folder is gone after reconnecting, the top folder is shown")
    func folderGone() async throws {
        try await connect(phone())
        try await settled("/")
        pane.open(.phone(folder("/DCIM")))
        try await settled("/DCIM")
        try await connect()
        core.set(folder("/DCIM"), .init(pages: [], error: .NotFound))
        try await connect(phone(connections: 2))
        try await settled("/")
        #expect(pane.screen == .files)
    }

    @Test("If the top folder is gone too, the pane says so and doesn't try for ever", .timeLimit(.minutes(1)))
    func topGone() async throws {
        try await connect(phone())
        try await settled("/")
        pane.open(.phone(folder("/DCIM")))
        try await settled("/DCIM")
        try await connect()
        for path in ["/", "/DCIM"] { core.set(folder(path), .init(pages: [], error: .NotFound)) }
        let before = core.reads.filter { $0 == folder("/") }.count
        try await connect(phone(connections: 2))
        try await waitUntil { pane.screen == .failed(.NotFound) || core.reads.count > 50 }
        for _ in 0..<50 { await Task.yield() }
        #expect(pane.contents?.folder == folder("/") && pane.screen == .failed(.NotFound))
        // Once for the pane, and once for the shortcuts.
        #expect(core.reads.filter { $0 == folder("/") }.count == before + 2)
    }

    @Test("A folder that is deleted after a successful return is reported, not left silently")
    func deletedLater() async throws {
        try await connect(phone())
        try await settled("/")
        pane.open(.phone(folder("/DCIM")))
        try await settled("/DCIM")
        try await connect()
        try await connect(phone(connections: 2))
        try await settled("/DCIM")
        core.set(folder("/DCIM"), .init(pages: [], error: .NotFound))
        pane.refresh()
        try await waitUntil { pane.contents?.reading != .underway && pane.contents?.isSettled == true }
        #expect(pane.contents?.folder == folder("/DCIM") && pane.screen == .failed(.NotFound))
    }

    @Test("Of two storages with the same name, none is taken for the one from before")
    func ambiguousStorages() async throws {
        func card(_ number: UInt64) -> DeviceStorage { storage(number, name: "Card", isRemovable: true) }
        for number in [UInt64(2), 3, 8, 9] { core.set(folder("/", storage: number), ["c\(number)"]) }
        try await connect(phone(.ready(storages: [storage(), card(2), card(3)])))
        try await settled("/")
        pane.open(.phone(folder("/", storage: 2)))
        try await waitUntil { pane.contents?.shown.map(\.entry.name) == ["c2"] }
        try await connect(phone(.ready(storages: [storage(), card(8), card(9)]), connections: 2))
        try await waitUntil { pane.contents?.isSettled == true }
        #expect(pane.contents?.folder == folder("/"))
    }

    @Test("Another card with the same number doesn't get the selection of the first one")
    func cardSwapped() async throws {
        let card = storage(2, name: "Card", isRemovable: true)
        core.set(folder("/", storage: 2), ["c"])
        try await connect(phone(.ready(storages: [storage(), card])))
        try await settled("/")
        pane.open(.phone(folder("/", storage: 2)))
        try await waitUntil { pane.contents?.shown.count == 1 }
        pane.contents?.select([try item("c").id])
        pane.contents?.position = .top(try item("c").id, offset: 3)
        try await connect(phone())
        try await connect(phone(.ready(storages: [storage(), card])))
        try await waitUntil { pane.contents?.isSettled == true && pane.contents?.shown.count == 1 }
        #expect(pane.contents?.selection.isEmpty == true && pane.contents?.pendingPosition == nil)
        #expect(pane.contents?.position == nil)
    }

    @Test("A card that was swapped while the phone was locked is noticed", arguments: [
        ("Card", UInt64(64), true), ("Card", 128, false), ("Other", 64, false),
    ])
    func cardSwappedWhileLocked(name: String, capacity: UInt64, isSame: Bool) async throws {
        func ready(_ name: String, _ capacity: UInt64, free: UInt64) -> Device {
            let card = DeviceStorage(
                id: storage(2).id, name: name, isRemovable: true, capacity: capacity, free: free, shares: .allFiles
            )
            return phone(.ready(storages: [storage(), card]))
        }
        core.set(folder("/", storage: 2), ["c"])
        try await connect(ready("Card", 64, free: 9))
        try await settled("/")
        pane.open(.phone(folder("/", storage: 2)))
        try await waitUntil { pane.contents?.shown.count == 1 }
        pane.contents?.select([try item("c").id])
        let old = pane.contents?.arranged
        let selected = try item("c").id

        try await connect(phone(.notReady))
        try await connect(ready(name, capacity, free: 8))
        try await waitUntil { pane.contents?.isSettled == true && pane.contents?.shown.count == 1 }
        #expect(pane.contents?.selection == (isSame ? [selected] : []))
        // A late click on the list of the old card counts as little.
        pane.contents?.select([selected], in: old)
        #expect(pane.contents?.selection == (isSame ? [selected] : []))
    }

    @Test("Unplugging one of two phones leaves the other alone, and the pane says what happened")
    func twoPhones() async throws {
        core.set(folder("/", on: "tablet"), ["t"])
        try await connect(phone(), phone(key: "tablet"))
        try await settled("/")
        try await connect(phone(key: "tablet"))
        #expect(pane.screen == .disconnected && pane.deviceName?.hasPrefix("Pixel 9 Pro") == true)
        pane.show(phone(key: "tablet").id)
        try await waitUntil { pane.contents?.shown.map(\.entry.name) == ["t"] }
        #expect(pane.screen == .files && !pane.canGoBack)
    }

    @Test("Another phone that is connected instead is shown")
    func otherPhone() async throws {
        core.set(folder("/", on: "tablet"), ["t"])
        try await connect(phone())
        try await settled("/")
        pane.open(.phone(folder("/DCIM")))
        try await settled("/DCIM")
        try await connect()
        try await connect(phone(.connecting, key: "tablet"))
        #expect(pane.screen == .device(.connecting))
        try await connect(phone(key: "tablet"))
        try await waitUntil { pane.contents?.shown.map(\.entry.name) == ["t"] }
        // The first one is still a step back once it returns.
        try await connect(phone(key: "tablet"), phone(connections: 2))
        pane.goBack()
        try await settled("/DCIM")
    }

    @Test("A card that is taken out leaves no files behind")
    func storageRemoved() async throws {
        let card = storage(2, name: "Card", isRemovable: true)
        core.set(folder("/", storage: 2), ["c"])
        try await connect(phone(.ready(storages: [storage(), card])))
        try await settled("/")
        pane.open(.phone(folder("/", storage: 2)))
        try await waitUntil { pane.contents?.shown.map(\.entry.name) == ["c"] }
        #expect(pane.pathNames == ["Card"])
        try await connect(phone())
        #expect(pane.screen == .storageMissing && pane.contents?.shown.isEmpty == true)
        try await connect(phone(.ready(storages: [storage(), card])))
        try await waitUntil { pane.contents?.shown.map(\.entry.name) == ["c"] }
    }

    @Test("The pane tells empty, incomplete, unreadable and searched folders apart")
    func screens() async throws {
        try await connect(phone())
        try await settled("/")
        pane.open(.phone(folder("/Download")))
        try await settled("/Download")
        #expect(pane.screen == .emptyFolder(hasHidden: false) && pane.notice == nil)

        core.set(folder("/Download"), .init(pages: [[file(".x")]], unreadable: 3))
        pane.refresh()
        try await waitUntil { pane.screen == .emptyFolder(hasHidden: true) }
        #expect(pane.notice == .unreadable(3))
        browser.preferences.showsHidden = true
        try await waitUntil { pane.screen == .files }
        pane.query = "nothing"
        try await waitUntil { pane.screen == .noResults(query: "nothing") }
        pane.query = ""

        core.set(folder("/Download"), .init(pages: [[]], error: .Device(detail: standInDetail(text: "test"))))
        pane.refresh()
        try await waitUntil { pane.notice == .interrupted }
        #expect(pane.screen == .files && core.checks == 1)

        core.set(folder("/DCIM"), .init(pages: [], error: .AccessDenied))
        pane.open(.phone(folder("/DCIM")))
        #expect(pane.spokenState == .undecided)
        try await waitUntil { pane.screen == .failed(.AccessDenied) }
        // VoiceOver says it (A11Y-2).
        if case .problem = pane.spokenState {} else { Issue.record("nothing is said") }
        #expect(pane.notice == nil)
    }

    @Test("A problem is spoken once, also if the folder is read again (A11Y-2)")
    func spokenOnce() {
        let problems = SpokenProblems(), place = FolderPlace.phone(folder("/"))
        func say(_ state: SpokenProblems.State, attempts: Int = 0, isActive: Bool = true, others: [String] = []) -> [String] {
            problems.news(.init(panes: [.init(side: .leading, place: place, attempts: attempts, state: state, isActive: isActive)], others: others))
        }
        #expect(say(.undecided).isEmpty)
        #expect(say(.problem("a")) == ["a"])
        #expect(say(.undecided).isEmpty && say(.problem("a")).isEmpty)
        // The user wants to know.
        #expect(say(.undecided, attempts: 1).isEmpty && say(.problem("a"), attempts: 1) == ["a"])
        #expect(say(.fine, attempts: 1).isEmpty && say(.problem("a"), attempts: 1) == ["a"])
        #expect(say(.problem("b"), attempts: 1, isActive: false).first?.hasSuffix(": b") == true)
        #expect(say(.fine, others: ["c"]) == ["c"] && say(.fine, others: ["c"]).isEmpty)
        #expect(say(.fine).isEmpty && say(.fine, others: ["c"]) == ["c"])
    }

    @Test("What is missing in a folder is spoken only when all of it was read")
    func spokenAtTheEnd() async throws {
        try await connect(phone())
        try await settled("/")
        #expect(pane.spokenState == .fine)
        core.set(folder("/DCIM"), .init(pages: [[file("a")], [file("b")]], unreadable: 2))
        pane.open(.phone(folder("/DCIM")))
        var states: [SpokenProblems.State] = []
        try await waitUntil { states.append(pane.spokenState); return pane.contents?.isSettled == true && pane.notice != nil }
        let problem = SpokenProblems.State.problem(PaneModel.Notice.unreadable(2).text())
        #expect(states.allSatisfy { $0 == .undecided || $0 == problem } && states.last == problem)
        // The phone itself is told by others.
        core.set(folder("/DCIM"), .init(pages: [[file("a")]], error: .NotReady))
        pane.refresh()
        try await waitUntil { pane.notice == .interrupted }
        #expect(pane.spokenState == .undecided)
    }

    @Test("“Try Again” is answered for VoiceOver if it didn't help")
    func triedInVain() async throws {
        var spoken: [String] = []
        let core = StandInCore()
        let browser = BrowserModel(core: core, defaults: defaults.defaults) { spoken.append($0) }
        browser.start()
        core.send([phone(.notReady)])
        try await waitUntil { spoken.count == 1 }
        browser.devices.tryAgain()
        core.send([phone(.notReady, checks: 9)])
        try await waitUntil { spoken.count == 2 }
        #expect(spoken[0] == spoken[1])
    }

    @Test("The order and hidden files are remembered")
    func preferences() async throws {
        try await connect(phone())
        try await settled("/")
        pane.sort = ItemSort(.size)
        browser.preferences.viewMode = .icons
        pane.open(.phone(folder("/DCIM")))
        #expect(pane.contents?.sort == ItemSort(.size))
        let next = BrowsePreferences(defaults: defaults.defaults)
        #expect(next.sort == ItemSort(.size) && next.viewMode == .icons && !next.showsHidden)
    }
}
