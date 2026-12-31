// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Combine
import Observation
import Quartz

/// Where a pane is. In right-to-left languages, the leading one is on the right.
enum PaneSide: CaseIterable, Sendable {
    /// Shows the Mac at first.
    case leading
    /// Shows a phone at first, also when it is the only one.
    case trailing

    var other: PaneSide { self == .leading ? .trailing : .leading }
}

/// Everything behind the main window. There is one for the app, because the app has one
/// main window: two panes are the way to see two folders at once.
@MainActor
@Observable
final class BrowserModel {
    let devices: DeviceList
    let preferences: BrowsePreferences
    let shortcuts: ShortcutFinder
    /// The pane that commands, the search field and the sidebar are about.
    private(set) var active = PaneSide.trailing
    @ObservationIgnored private let panes: [PaneSide: PaneModel]
    @ObservationIgnored private let focuses: [PaneSide: ListFocus]
    /// Can be replaced for tests, whose windows never appear.
    @ObservationIgnored var isInFront: @MainActor (NSWindow) -> Bool = BrowserModel.isInFront
    let access: FolderAccess
    let transfers: TransferList
    let samePhones: SamePhones
    let copies: CopyStarter
    let changes: FileChanges
    let notices: Notices
    /// The list of transfers is open.
    var isShowingTransfers = false
    /// The sheet for importing, while it is open.
    private(set) var smartImport: SmartImport?
    /// The main window.
    @ObservationIgnored private(set) weak var window: NSWindow? {
        didSet {
            guard let window, window !== oldValue else { return }
            // SwiftUI can keep the views of a closed window.
            let center = NotificationCenter.default
            closing = [
                center.publisher(for: NSWindow.willCloseNotification, object: window).sink { [weak self] _ in
                    MainActor.assumeIsolated {
                        self?.inspectorClosed()
                        self?.storage?.close()
                    }
                },
                center.publisher(for: NSWindow.didBecomeKeyNotification, object: window).sink { [weak self] _ in
                    MainActor.assumeIsolated { self?.storage?.open() }
                },
            ]
        }
    }
    @ObservationIgnored private var closing: [AnyCancellable] = []
    @ObservationIgnored private var hidesFirstWindow = false
    /// Off in tests, which must not open windows.
    @ObservationIgnored var offersWelcome = false
    /// Opens the main window, or brings it to the front.
    @ObservationIgnored var openWindow: @MainActor () -> Void = {}
    #if HOMEBREW
        let fix: FixConnection
    #endif
    /// For the inspector.
    let preview: FilePreview
    let video: VideoPlayer
    let videoWindow = ExtraWindow(NSSize(width: 800, height: 450), least: NSSize(width: 480, height: 270))
    let welcomeWindow = ExtraWindow(NSSize(width: 560, height: 520))
    let aboutWindow = ExtraWindow(NSSize(width: 560, height: 560), least: NSSize(width: 480, height: 420))
    let diagnosticsWindow = ExtraWindow(NSSize(width: 560, height: 420), least: NSSize(width: 480, height: 360))
    let addPhoneWindow = ExtraWindow(AddPhoneView.size)
    let wifi: WifiPhoneList
    let language: AppLanguage
    let openOnConnect: OpenOnConnect
    @ObservationIgnored private(set) var quickLook: QuickLook!
    /// The search field is in use.
    var isSearching = false

    /// Speaks a text to people who use VoiceOver.
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    @ObservationIgnored private var announced: [Device] = []
    @ObservationIgnored private var failedChecks: [DeviceId: UInt64] = [:]
    @ObservationIgnored private let confirm: @MainActor (NSAlert) -> NSApplication.ModalResponse
    @ObservationIgnored private let keepAwake = KeepAwake()
    /// What has to end before the app quits. Needs no turn of the main actor.
    @ObservationIgnored let shutDown: @Sendable () async throws -> Void

    /// `confirm` shows a question and returns its answer.
    init(
        core: any PhoneCore, wifi wifiCore: any WifiCore, access: FolderAccess, chooser: any FolderChooser, defaults: UserDefaults,
        queueFolder: String, deliveries: Deliveries = Deliveries(), notifications: (any NotificationSystem)? = nil,
        language: AppLanguage? = nil, loginItem: any LoginItem,
        patience: @escaping @Sendable () async throws -> Void = { try await Task.sleep(for: .seconds(5)) },
        confirm: @escaping @MainActor (NSAlert) -> NSApplication.ModalResponse = { $0.runModal() },
        announce: @escaping @MainActor (String) -> Void
    ) {
        devices = DeviceList(core: core)
        wifi = WifiPhoneList(core: wifiCore, announce: announce)
        preview = FilePreview(core: core, announce: announce)
        video = VideoPlayer(core: core, announce: announce)
        self.access = access
        self.confirm = confirm
        transfers = TransferList(patience: patience) { [gate = access.gate] in
            let queue = try await core.openQueue(in: queueFolder, folders: gate)
            // Only now, because another copy of the app could be using them otherwise.
            await offMain { CopyStarter.removeAbandonedFiles() }
            return queue
        }
        samePhones = SamePhones(devices: devices, transfers: transfers)
        self.language = language ?? AppLanguage(defaults: defaults, domain: nil)
        openOnConnect = OpenOnConnect(defaults: defaults, item: loginItem, announce: announce)
        copies = CopyStarter(transfers: transfers, access: access, chooser: chooser, deliveries: deliveries)
        changes = FileChanges(core: core, access: access, announce: announce)
        notices = Notices(system: notifications)
        shutDown = { [changes] in
            // What is left stays. Over Wi-Fi, this also counts in the middle of a folder.
            await changes.cancel()
            // At the same time: a slow drive must not keep the phone from being told to stop.
            async let ended: Void = deliveries.end()
            try await core.shutDown()
            // Last, because the phones are still told until then what to stop.
            await wifiCore.shutDown()
            await ended
        }
        preferences = BrowsePreferences(defaults: defaults)
        shortcuts = ShortcutFinder(devices: devices)
        let sides = PaneSide.allCases
        panes = Dictionary(uniqueKeysWithValues: sides.map { [devices, preferences] in
            ($0, PaneModel(devices: devices, preferences: preferences, access: access, startsOnMac: $0 == .leading))
        })
        focuses = Dictionary(uniqueKeysWithValues: sides.map { ($0, ListFocus()) })
        if !preferences.showsTwoPanes { panes[.leading]?.hide() }
        self.announce = announce
        #if HOMEBREW
            fix = FixConnection(devices: devices, system: MacSystem(), announce: announce)
            devices.onChange { [fix] in fix.devicesChanged() }
        #endif

        quickLook = QuickLook(
            core: core, contents: { [weak self] in self?.storage == nil ? self?.pane.contents : nil },
            list: { [weak self] in self.flatMap { $0.focus(of: $0.active).newest } }, announce: announce
        )
        let all = Array(panes.values)
        preferences.onChange = { all.forEach { $0.preferencesChanged() } }
        copies.onTaken = { [preferences] in preferences.onTaken.answer }
        access.onChange = { all.forEach { $0.foldersChanged() } }
        samePhones.onMove = { [weak self] old, new in
            all.forEach { $0.follow(old, to: new) }
            self?.forgetStorages(of: old)
            self?.smartImport?.follow(old, to: new)
        }
        devices.onChange { [samePhones] in samePhones.devicesChanged() }
        devices.onChange { [weak self] in self?.storageChanged() }
        // The panes come first, so that their folders are read before the shortcuts.
        devices.onChange { all.forEach { $0.devicesChanged() } }
        for (side, focus) in focuses {
            focus.isActive = { [weak self] in self?.active == side }
            focus.gained = { [weak self] in
                self?.activate(side)
                // Only after this does the view have it.
                Task { @MainActor in QuickLook.focusChanged() }
            }
            focus.switchPane = { [weak self] in self?.switchPane() ?? false }
            focus.makeFolder = { [weak self] in self?.makeFolder() }
            focus.rename = { [weak self] in self?.renameSelection() }
            focus.delete = { [weak self] in self?.deleteSelection() }
            focus.quickLook = { [weak self] in self?.showSelection() ?? false }
            focus.panel = { [weak self] in self?.quickLook }
        }
        devices.onChange { [shortcuts] in shortcuts.devicesChanged() }
        devices.onChange { [weak self] in self?.tellNews() }
        devices.onChange { [weak self] in
            guard let self, openOnConnect.devicesChanged(devices.devices) else { return }
            // Nobody wants a window in front of what they are doing if there is one already.
            if window?.isVisible != true {
                showWindow()
                // macOS can leave the window behind that of the app in use. Nobody has clicked here.
                Task { self.window?.orderFrontRegardless() }
            }
        }
        devices.onChange { [weak self] in self?.smartImport?.devicesChanged() }
        devices.beforeEject = { [weak self] device in
            guard await self?.endTransfers(on: device) ?? true else { return false }
            self?.endVideo(on: device)
            return true
        }
        devices.afterEject = { [transfers] in transfers.letBack($0) }
        let showProblem: @MainActor () -> Void = { [weak self] in
            // Nobody would see it otherwise.
            if let self, self.window?.isVisible != true { self.showWindow() }
        }
        devices.onProblem = showProblem
        copies.onProblem = showProblem
        changes.onProblem = showProblem
        transfers.onNews = { [weak self] in self?.tell($0) }
        changes.changed = { [weak self] in self?.changed($0) }
        changes.isEjecting = { [devices] in devices.isEjecting($0) }
        transfers.onWorking = { [keepAwake] in keepAwake.set($0) }
    }

    func start() {
        devices.start()
        wifi.start()
        transfers.start()
        if preferences.showsTwoPanes { pane(active.other).show() }
    }

    // MARK: The panes

    var pane: PaneModel { pane(active) }
    func pane(_ side: PaneSide) -> PaneModel { panes[side]! }
    func focus(of side: PaneSide) -> ListFocus { focuses[side]! }
    /// The panes that can be seen.
    var sides: [PaneSide] { preferences.showsTwoPanes ? PaneSide.allCases : [active] }

    func activate(_ side: PaneSide) {
        if side != active, sides.contains(side) { active = side }
    }

    /// The active one stays when there is only one again.
    var showsTwoPanes: Bool {
        get { preferences.showsTwoPanes }
        set {
            guard newValue != preferences.showsTwoPanes else { return }
            preferences.showsTwoPanes = newValue
            if newValue { pane(active.other).show() } else { pane(active.other).hide() }
        }
    }

    /// Goes to the other pane, with the keyboard. Returns `false` if there is none.
    @discardableResult
    func switchPane() -> Bool {
        guard preferences.showsTwoPanes else { return false }
        // `active` changes as soon as the other one has the keyboard.
        let next = active.other
        let focus = focus(of: next)
        // The keyboard and the commands must never be about different panes.
        guard focus.newest?.window == nil || focus.take() else { return false }
        activate(next)
        return true
    }

    /// Whether items from this pane can be copied to the other one.
    func canCopyToOther(from side: PaneSide) -> Bool {
        guard preferences.showsTwoPanes, let source = pane(side).contents?.place,
              let target = pane(side.other).placeForCopies, pane(side.other).whyReadOnly == nil
        else { return false }
        return CopyStarter.canCopy(from: source, to: target)
    }

    var canCopySelectionToOther: Bool { canCopyToOther(from: active) && !pane.itemsToCopy.isEmpty }

    /// Why nothing can be copied from this pane to the other one, or moved, if the phone that is
    /// shown shares only photos (SHR-2).
    func whyNotToOther(from side: PaneSide, moves: Bool) -> String? {
        guard preferences.showsTwoPanes, let source = pane(side).contents?.place,
              let target = pane(side.other).placeForCopies, CopyStarter.canCopy(from: source, to: target)
        else { return nil }
        return pane(side.other).whyReadOnly ?? (moves ? pane(side).whyReadOnly : nil)
    }

    /// For F5 and F6, and the commands in the menus. `moves` deletes the originals once the
    /// copies are checked.
    func copySelectionToOther(moves: Bool) {
        // The user can't see what is selected, or looks at something else now. The app can be
        // open without its window.
        guard let window = focus(of: active).newest?.window, isInFront(window) else {
            NSSound.beep()
            return
        }
        copyToOther(pane.itemsToCopy, from: active, moves: moves)
    }

    /// Whether the user looks at this window, and not at a dialog or a popover. A window stays
    /// the main one while a popover has the keyboard.
    static func isInFront(_ window: NSWindow) -> Bool {
        window.isMainWindow && window.isKeyWindow && window.attachedSheet == nil
            && NSApplication.shared.modalWindow == nil
    }

    /// For the menu of the files, which can only be opened where they are seen. The window
    /// doesn't have to be in front for that.
    func copyToOther(_ items: [FileItem], from side: PaneSide, moves: Bool) {
        guard canCopyToOther(from: side), whyNotToOther(from: side, moves: moves) == nil, let source = pane(side).contents?.place,
              let target = pane(side.other).placeForCopies,
              // Nothing from a folder that the pane showed before.
              items.allSatisfy({ $0.id.place == source })
        else { return }
        Task { await copies.copy(items, from: source, to: target, moves: moves) }
    }

    /// Other apps may have changed the folders on the Mac. Nothing tells Freight Commander.
    func becameActive() {
        for side in sides where pane(side).isOnMac { pane(side).refresh() }
    }

    /// So that everything in the window has room.
    var leastWidth: CGFloat { preferences.showsInspector ? 640 + InspectorView.narrowest : 640 }

    // MARK: Storage

    /// What fills a storage, in place of the panes (STO-1).
    private(set) var storage: StorageModel?
    /// Kept while their phones are connected, because reading can take minutes.
    @ObservationIgnored private var storages: [StorageModel] = []
    /// Nobody wants the hint about these any more (STO-6).
    private var hiddenLow: Set<StorageKey> = []

    private struct StorageKey: Hashable {
        let device: DeviceId
        let storage: StorageId
    }

    func showStorage(_ storage: DeviceStorage, of device: DeviceId, quick: StorageModel.Quick? = nil) {
        guard let device = devices[device] else { return }
        let known = storages.first { $0.device == device.id && $0.storage.id == storage.id }
        let model = known ?? StorageModel(storage, of: device, devices: devices, announce: announce)
        if known == nil { storages.append(model) }
        if model !== self.storage {
            self.storage?.close()
            model.showAll()
            model.selection = []
        }
        if let quick { model.quick = quick }
        self.storage = model
        isSearching = false
        panes.values.forEach { $0.isCovered = true }
        updatePreview()
        model.open()
    }

    func leaveStorage() {
        guard let storage else { return }
        // Nobody sees any more what the question is about.
        if case .delete(let delete) = changes.dialog, delete.seen is SeenFiles { changes.cancel() }
        storage.close()
        if storage.isOutdated { storages.removeAll { $0 === storage } }
        self.storage = nil
        isSearching = false
        panes.values.forEach { $0.isCovered = false }
        updatePreview()
    }

    /// The storage for the command in the menu: that of the active pane, or else of the other one,
    /// or else of any phone.
    var defaultStorage: (device: DeviceId, storage: DeviceStorage)? {
        for side in [active, active.other] where sides.contains(side) {
            if let device = pane(side).device, let storage = pane(side).storage { return (device, storage) }
        }
        let device = devices.devices.first { devices.isReady($0.id) }?.id
        return device.flatMap { device in PaneModel.internalStorage(devices.storages(of: device)).map { (device, $0) } }
    }

    var isShowingStorage: Bool {
        get { storage != nil }
        set {
            if !newValue { return leaveStorage() }
            if storage == nil, let (device, storage) = defaultStorage { showStorage(storage, of: device) }
        }
    }

    /// Opens the folder of a file, with that selected.
    func showInFolder(_ item: FileItem) {
        guard let folder = item.id.place.phone else { return }
        leaveStorage()
        if item.isHidden { preferences.showsHidden = true }
        // A pane with the Mac stays, because the file is probably wanted there.
        if let side = [active, active.other].first(where: { sides.contains($0) && !pane($0).isOnMac }) { activate(side) }
        pane.open(.phone(folder))
        pane.refresh()
        pane.contents?.selectOnceRead(item.entry.name)
    }

    func isLow(_ pane: PaneModel) -> Bool {
        guard let device = pane.device, let storage = pane.storage, storage.isLow else { return false }
        return !hiddenLow.contains(StorageKey(device: device, storage: storage.id))
    }

    func hideLow(_ pane: PaneModel) {
        if let device = pane.device, let storage = pane.storage {
            hiddenLow.insert(StorageKey(device: device, storage: storage.id))
        }
    }

    private func storageChanged() {
        // A locked phone comes back with the same storage.
        hiddenLow = hiddenLow.filter { key in
            guard devices.isReady(key.device) else { return devices[key.device] != nil }
            return devices.storages(of: key.device).contains { $0.id == key.storage && $0.isLow }
        }
        storages.removeAll { $0 !== storage && devices[$0.device] == nil }
        storages.forEach { $0.devicesChanged() }
    }

    private func forgetStorages(of device: DeviceId) {
        if storage?.device == device { leaveStorage() }
        storages.removeAll { $0.device == device }
    }

    // MARK: Welcome

    /// Until the user has closed it once. Quitting doesn't count: a new language needs that.
    private func welcomeIfNew() {
        if offersWelcome, !preferences.hasSeenWelcome, !welcomeWindow.isOpen { showWelcome() }
    }

    func showWelcome() {
        welcomeWindow.closed = { [preferences] in preferences.hasSeenWelcome = true }
        welcomeWindow.open(WelcomeView.title, WelcomeView(
            access: access, language: language, openOnConnect: openOnConnect, close: { [welcomeWindow] in welcomeWindow.close() }
        ))
    }

    // MARK: Phones over Wi-Fi

    /// Shows a code, unless the window is open already.
    func showAddPhone() {
        let adding = wifi.adding
        if !addPhoneWindow.isOpen {
            adding.needsLook = { NSApp?.requestUserAttention(.informationalRequest) }
            adding.begin()
        }
        // Nobody can be added without the window.
        addPhoneWindow.closed = { adding.close() }
        addPhoneWindow.open(WifiText.title, AddPhoneView(
            list: wifi,
            showFiles: { [weak self] in self?.showFiles(of: $0) },
            close: { [addPhoneWindow] in addPhoneWindow.close() }
        ))
    }

    func showAddPhoneFromMenuBar() {
        NSApp?.activate()
        showAddPhone()
    }

    private func showFiles(of device: DeviceId) {
        addPhoneWindow.close()
        showWindow()
        go(to: .device(device))
    }

    // MARK: About

    func showAbout() { aboutWindow.open(AboutText.title, AboutView()) }
    func showDiagnostics() { diagnosticsWindow.open(AboutText.diagnostics, DiagnosticsView(report: diagnostics)) }

    var diagnostics: String {
        let errors = panes.values.compactMap { pane -> (any Error)? in
            switch pane.contents?.reading {
            case .failed(let error): error
            case .unavailable(let problem): problem
            case .complete, .underway, .notRead, nil: nil
            }
        }
        return Diagnostics.text(devices: devices.devices, listError: devices.problem, folderErrors: errors, transfers: transfers)
    }

    // MARK: Inspector

    /// Shows the preview of the selected file, but only if somebody can see it: SwiftUI also
    /// keeps the view of a closed inspector up to date.
    func updatePreview() {
        if preferences.showsInspector, storage == nil, let contents = pane.contents, contents.selectedItems.count == 1 {
            preview.show(contents.selectedItems[0], in: contents)
        } else {
            preview.clear()
        }
        // Whoever goes on to another file doesn't listen any more.
        let isStillSelected = preview.item.map(video.isShown) ?? false
        if !videoWindow.isOpen, !isStillSelected { video.close() }
    }

    // MARK: Videos

    /// Also when the main window closes, while the app stays in the menu bar.
    func inspectorClosed() {
        preview.clear()
        if !videoWindow.isOpen { video.close() }
    }

    /// Trying again would connect a phone that the user has just ejected.
    private func endVideo(on device: DeviceId) {
        guard video.folder?.device == device else { return }
        videoWindow.close()
        video.close()
    }

    func playInInspector(_ item: FileItem, in folder: PhoneFolder) {
        videoWindow.close()
        video.open(item, in: folder, plays: true)
    }

    /// Shows what is selected in Quick Look, or in the player if it is a video on a phone
    /// (STR-1). Returns `false` if nothing is selected.
    @discardableResult
    func showSelection() -> Bool {
        guard storage == nil, let contents = pane.contents, let folder = contents.folder, contents.selectedItems.count == 1,
              VideoPlayer.canPlay(contents.selectedItems[0])
        else { return quickLook.toggle() }
        let item = contents.selectedItems[0]
        if videoWindow.isOpen, video.isShown(item) {
            videoWindow.close()
            return true
        }
        video.open(item, in: folder, plays: false)
        videoWindow.closed = { [weak self] in
            // The inspector goes on from there, once the user wants it.
            self?.video.pause()
            self?.updatePreview()
        }
        videoWindow.open(item.shownName, VideoStage(browser: self, isLarge: true))
        return true
    }

    // MARK: Quick Look

    /// For F3. The panel has the keyboard while it is open, and closes then.
    func toggleQuickLook() {
        if QLPreviewPanel.sharedPreviewPanelExists(), QLPreviewPanel.shared()?.isVisible == true {
            quickLook.toggle()
        } else if videoWindow.isInFront {
            videoWindow.close()
        } else {
            ifInFront {
                // The search field or the sidebar can have the keyboard, and the panel asks
                // the view that has it.
                guard focus(of: active).take() else { return }
                showSelection()
            }
        }
    }

    // MARK: Changing files

    var canMakeFolder: Bool { pane.placeForCopies != nil && pane.whyReadOnly == nil }
    var canRenameSelection: Bool { pane.itemsToCopy.count == 1 && pane.whyReadOnly == nil }
    var canDeleteSelection: Bool {
        if let storage { return !storage.usable.isEmpty && storage.whyReadOnly == nil }
        return !pane.itemsToCopy.isEmpty && pane.whyReadOnly == nil
    }

    /// Why files can’t be changed in what the window shows.
    var whyReadOnly: String? { storage.map(\.whyReadOnly) ?? pane.whyReadOnly }

    /// These three are for commands with a shortcut, which also work while the window is
    /// behind something.
    func makeFolder() {
        guard canMakeFolder else { return }
        ifInFront { changes.askForFolder(in: pane) }
    }

    func renameSelection() {
        guard canRenameSelection else { return }
        ifInFront { changes.askForName(of: pane.itemsToCopy[0], in: pane) }
    }

    func deleteSelection() {
        guard canDeleteSelection else { return }
        if let storage { return ifWindowInFront { askToDelete(in: storage) } }
        ifInFront { changes.askToDelete(pane.itemsToCopy, in: pane) }
    }

    func askToDelete(in model: StorageModel) {
        askToDelete(model.usable, in: model)
    }

    func askToDelete(_ items: [FileItem], in model: StorageModel) {
        changes.askToDelete(SeenFiles(model, items), from: (model.name, DeviceWording.name(model.storage)))
    }

    private func ifInFront(_ act: () -> Void) {
        guard let window = focus(of: active).newest?.window, isInFront(window) else {
            NSSound.beep()
            return
        }
        act()
    }

    /// Reads the folder again in every pane that shows it, or something in it.
    private func changed(_ place: FolderPlace) {
        for side in sides {
            guard var shown = pane(side).contents?.place else { continue }
            while shown != place, let parent = shown.parent { shown = parent }
            if shown == place { pane(side).refresh() }
        }
        guard let device = place.phone?.device else { return }
        shortcuts.refresh(device)
        // What they found isn't right any more. The one on the screen knows what it has deleted.
        storages.removeAll { $0 !== storage && $0.device == device }
    }

    // MARK: Importing

    /// The phone that an import is from: that of the active pane, or else of the other one,
    /// or else any that there is.
    var importSource: DeviceId? {
        let shown = [active, active.other].filter(sides.contains).compactMap { side in
            pane(side).isOnMac ? nil : pane(side).device
        }
        if let device = storage?.device, devices[device] != nil { return device }
        if let device = shown.first(where: { devices[$0] != nil }) { return device }
        let connected = devices.devices.filter { $0.status != .closed }
        return (connected.first { devices.isReady($0.id) } ?? connected.first)?.id
    }

    /// Opens the sheet and looks for new photos. Always a new one, so nothing of an earlier
    /// time is left, least of all the choice to delete.
    func showImport() {
        guard smartImport == nil, let device = importSource else { return }
        let model = SmartImport(
            device: device, devices: devices, transfers: transfers, samePhones: samePhones, access: access,
            preferences: preferences, announce: announce,
            done: { [weak self] model in
                if self?.smartImport === model { self?.closeImport() }
            }
        )
        smartImport = model
        model.find()
    }

    /// For the menu bar item: the sheet needs the window.
    func showImportInWindow() {
        showWindow()
        if !hasDialog { showImport() }
    }

    /// For the command in the menu and its shortcut, which also work while the window is
    /// behind something.
    func showImportIfInFront() { ifWindowInFront(showImport) }

    /// For commands that change what the window shows. Not behind a question about that.
    func unlessAsked(_ act: () -> Void) {
        guard changes.dialog == nil, window?.attachedSheet == nil else {
            NSSound.beep()
            return
        }
        act()
    }

    /// For commands in the menus: without the window, nobody sees which files they are about.
    func ifWindowInFront(_ act: () -> Void) {
        guard let window, isInFront(window) else {
            NSSound.beep()
            return
        }
        act()
    }

    func closeImport() {
        smartImport?.close()
        smartImport = nil
    }

    // MARK: The main window

    func found(_ window: NSWindow) {
        self.window = window
        let hides = hidesFirstWindow
        hidesFirstWindow = false
        // SwiftUI is about to show it, and the welcome belongs in front of it.
        Task { if hides { window.close() } else { welcomeIfNew() } }
    }

    /// Call this right after the start, if the user hasn't opened the app.
    func hideFirstWindow() {
        if let window { window.close() } else { hidesFirstWindow = true }
    }

    /// Also if it was closed.
    func showWindow() {
        hidesFirstWindow = false
        // After a start at login, there is no icon in the Dock yet.
        if NSApp?.activationPolicy() == .accessory { NSApp.setActivationPolicy(.regular) }
        NSApp?.activate()
        if window?.isMiniaturized == true { window?.deminiaturize(nil) }
        openWindow()
        // If SwiftUI makes a new window, `found` does this.
        if window != nil { Task { welcomeIfNew() } }
    }

    func showTransfers() {
        showWindow()
        // The user has to answer that first, and sees it now.
        if !hasDialog { isShowingTransfers = true }
    }

    private var hasDialog: Bool { window?.attachedSheet != nil || transfers.questions.current != nil }

    /// Ejecting can lead to a question, which needs the app in front.
    func ejectFromMenuBar(_ id: DeviceId) {
        if !transfers.unfinished(on: id).isEmpty { NSApp?.activate() }
        eject(id)
    }

    // MARK: Transfers

    var transferActions: TransferActions {
        TransferActions(transfers: transfers, devices: devices, copies: copies)
    }

    @ObservationIgnored private let problems = SpokenProblems()

    var problemsNow: SpokenProblems.Now {
        SpokenProblems.Now(panes: (storage == nil ? sides : []).map { side in
            let pane = pane(side)
            return SpokenProblems.Pane(
                side: side, place: pane.contents?.place, attempts: pane.attempts, state: pane.spokenState, isActive: side == active
            )
        }, others: [storage?.spokenProblem, TransferWording.banner(transfers)?.text, devices.hasProblem ? DeviceWording.cannotList : nil].compactMap(\.self),
        hints: (storage == nil ? sides : []).map(pane).filter(isLow).compactMap(\.storage).map(StorageText.low))
    }

    func speakProblems() { problems.news(problemsNow).forEach(announce) }

    private func tell(_ news: TransferList.News) {
        if let text = TransferWording.announcement(news) { announce(text) }
        let item = news.item
        if let item, let notice = NoticeWording.notice(news, device: devices.lastName(of: item.transfer.device, saved: item.transfer.deviceName)) {
            notices.show(notice)
        }
        switch news {
        case .started:
            notices.askForPermission()
        case .interrupted:
            break
        case .continued(let item):
            notices.withdraw(item.group)
        case .asks:
            // Copying waits for the user, who may be somewhere else by now.
            NSApp?.requestUserAttention(.informationalRequest)
        case .finished(let item, _, _, _), .canceled(let item):
            if case .canceled = news { notices.withdraw(item.group) }
            // Something has come or gone, but only these transfers can say where.
            let done = transfers.items.filter { $0.operation == item.operation }.map(\.transfer)
            storages.removeAll { model in model !== storage && done.contains { $0.device == model.device } }
            if let storage {
                let isChanged = done.contains { $0.device == storage.device && ($0.isToDevice || $0.moves) }
                if isChanged { storage.filesChanged() }
                // Not after each of many.
                if transfers.unfinished(on: storage.device).isEmpty { storage.readIfOutdated() }
            }
            for side in sides where done.contains(where: { Self.changes($0, pane(side)) }) { pane(side).refresh() }
        }
    }

    private static func changes(_ transfer: Transfer, _ pane: PaneModel) -> Bool {
        guard let contents = pane.contents else { return false }
        guard let folder = contents.folder else {
            guard !transfer.isToDevice || transfer.moves else { return false }
            // Without a path, the folder is being read, maybe from before the change.
            return contents.location?.withPath { ExactText($0) == ExactText(transfer.macFolder) } ?? true
        }
        return (transfer.isToDevice || transfer.moves) && transfer.device == folder.device
            && transfer.deviceFolder == folder.path
    }

    /// Whether the app may quit. Asks if that would stop a transfer (TRF-9).
    func mayQuit() -> Bool {
        let totals = transfers.totals
        guard totals.needsApp else { return true }
        return TransferConfirmation.isConfirmed(confirm(TransferConfirmation.quit(totals.unfinished, dragged: totals.dragged)))
    }

    /// Whether the device may be ejected. Nothing uses it any more then.
    private func endTransfers(on device: DeviceId) async -> Bool {
        let count = transfers.unfinished(on: device).count
        if count > 0 {
            let alert = TransferConfirmation.eject(
                devices.lastName(of: device), count, isOverWifi: devices[device]?.isOverWifi ?? false
            )
            guard TransferConfirmation.isConfirmed(confirm(alert)) else { return false }
        }
        await changes.letGo(of: device)
        await transfers.letGo(of: device)
        return true
    }

    var canCopySelectionToMac: Bool {
        if let storage { return !storage.usable.isEmpty }
        return !pane.isOnMac && !pane.itemsToCopy.isEmpty
    }

    func copySelection(moves: Bool) {
        if let storage {
            if !moves { copyToMac(storage.usable, from: storage) }
            return
        }
        guard let folder = pane.placeForCopies?.phone, !moves || pane.whyReadOnly == nil else { return }
        let items = pane.itemsToCopy
        Task { await copies.copyToMac(items, from: folder, moves: moves) }
    }

    func copyToMac(_ items: [FileItem], from model: StorageModel) {
        guard let top = PhoneFolder(top: model.storage.id, of: model.device) else { return }
        Task { await copies.copyToMac(items, from: top, moves: false) }
    }

    func copyFromMac() {
        guard let folder = pane.placeForCopies?.phone, pane.whyReadOnly == nil else { return }
        Task { await copies.copyFromMac(into: folder) }
    }

    // MARK: Phones that share only photos

    /// The phone that the dialog “Show All Files…” is about.
    private(set) var sharingHelp: SharingHelp?
    /// What each phone has shared when it was ready last.
    private var lastShares: [DeviceId: Shares] = [:]
    /// The strip was closed. It comes back if the phone shares something else.
    private var hiddenStrips: [DeviceId: Shares] = [:]

    func showSharingHelp(_ device: DeviceId) {
        guard let shares = devices.shares(of: device), shares != .allFiles else { return }
        sharingHelp = SharingHelp(device: device, shares: shares)
    }

    func showSharingHelp(_ side: PaneSide) { if let device = pane(side).device { showSharingHelp(device) } }
    func closeSharingHelp() { sharingHelp = nil }

    /// The phone that the command in the menu is about: the one that is shown, if it shares only
    /// photos.
    var limitedDevice: DeviceId? {
        let device = storage?.device ?? pane.device
        return device.flatMap { id in devices.shares(of: id).flatMap { $0 == .allFiles ? nil : id } }
    }

    func hidesStrip(_ pane: PaneModel) -> Bool {
        pane.device.map { hiddenStrips[$0] == pane.shares } ?? true
    }

    func hideStrip(_ pane: PaneModel) {
        if let device = pane.device { hiddenStrips[device] = pane.shares }
    }

    private func sharingChanged() {
        for (device, shares) in hiddenStrips where devices.isReady(device) && devices.shares(of: device) != shares {
            hiddenStrips[device] = nil
        }
        // Then there is nothing to explain any more.
        // A phone that connects again meanwhile keeps the dialog as it is.
        if let help = sharingHelp, let shares = devices.shares(of: help.device) {
            if shares == .allFiles { closeSharingHelp() } else { sharingHelp?.shares = shares }
        }
    }

    private func tellNews() {
        sharingChanged()
        let now = devices.devices
        // The name that a phone had, because it isn't in the list any more.
        let news = DeviceWording.news(from: announced, to: now, shared: lastShares) { devices.name(of: $0) }
        announced = now
        for device in now {
            if let shares = device.status.shares { lastShares[device.id] = shares }
        }
        news.forEach(announce)
        // “Try Again” changes nothing on the screen, or only a line of text.
        let failed = devices.failedChecks
        for device in now where failed[device.id] != nil && failed[device.id] != failedChecks[device.id] {
            let message = PaneMessage(.device(device.status), device: devices.name(of: device), stillFails: true)
            if let text = message?.result ?? message?.title { announce(text) }
        }
        failedChecks = failed
    }

    func refresh() {
        if let storage { return storage.readAgain() }
        for side in sides { pane(side).refresh() }
        if let device = pane.device { shortcuts.refresh(device) }
    }

    /// The phone in the pane, if it can be ejected.
    var ejectable: DeviceId? {
        (storage?.device ?? pane.device).flatMap { devices.canEject($0) ? $0 : nil }
    }

    func eject(_ id: DeviceId) {
        Task { await devices.eject(id) }
    }

    /// Closes the view of a storage first, which has no place of its own to go back to.
    func goBack() { if storage != nil { leaveStorage() } else { pane.goBack() } }
    var canGoBack: Bool { storage != nil || pane.canGoBack }

    func chooseFolder() async {
        leaveStorage()
        await pane.chooseFolder()
    }

    /// What the search field is about.
    var query: String {
        get { storage?.query ?? pane.query }
        set { if let storage { storage.query = newValue } else { pane.query = newValue } }
    }

    // MARK: The sidebar

    enum Place: Hashable {
        case device(DeviceId)
        case folder(PhoneFolder)
        case mac(MacFolder)
    }

    /// The place in the sidebar that the pane shows, if there is one.
    var place: Place? {
        if storage != nil { return nil }
        if let folder = pane.contents?.place.mac { return .mac(folder) }
        guard let device = pane.device, devices[device] != nil || devices.isAway(device) else { return nil }
        guard devices.isReady(device), let folder = pane.contents?.folder else { return .device(device) }
        let hasRowsForStorages = devices.storages(of: device).count > 1
        return folder.isTop && !hasRowsForStorages ? .device(device) : .folder(folder)
    }

    func go(to place: Place) {
        leaveStorage()
        switch place {
        case .device(let id): pane.show(id)
        case .folder(let folder): pane.open(.phone(folder))
        case .mac(let folder): pane.open(.mac(folder))
        }
    }
}
