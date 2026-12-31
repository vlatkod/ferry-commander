// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Shows the questions of the transfers one after the other. The sheet stays while there is
/// another one, and only its content changes.
private struct ConflictSheet: ViewModifier {
    let transfers: TransferList

    func body(content: Content) -> some View {
        content.sheet(isPresented: Binding(get: { transfers.questions.current != nil }, set: { _ in })) {
            if let conflict = transfers.questions.current {
                ConflictView(conflict: conflict, transfers: transfers)
            }
        }
    }
}

private struct ImportSheet: ViewModifier {
    let browser: BrowserModel

    func body(content: Content) -> some View {
        content.sheet(item: Binding(get: { browser.smartImport }, set: { if $0 == nil { browser.closeImport() } })) { model in
            ImportView(model: model, access: browser.access, close: browser.closeImport)
        }
    }
}

private struct SharingSheet: ViewModifier {
    let browser: BrowserModel

    func body(content: Content) -> some View {
        content.sheet(isPresented: Binding(get: { browser.sharingHelp != nil }, set: { if !$0 { browser.closeSharingHelp() } })) {
            if let help = browser.sharingHelp {
                SharingView(
                    name: browser.devices.lastName(of: help.device), shares: help.shares, close: browser.closeSharingHelp
                )
            }
        }
    }
}

/// Says which window a view is in.
private struct WindowReader: NSViewRepresentable {
    let found: @MainActor (NSWindow) -> Void

    func makeNSView(context _: Context) -> Reader { Reader(found: found) }
    func updateNSView(_: Reader, context _: Context) {}

    final class Reader: NSView {
        private let found: @MainActor (NSWindow) -> Void

        init(found: @escaping @MainActor (NSWindow) -> Void) {
            self.found = found
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder _: NSCoder) { fatalError() }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let window { found(window) }
        }
    }
}

/// The main window.
struct BrowserView: View {
    @Bindable var browser: BrowserModel

    var body: some View {
        NavigationSplitView {
            SidebarView(browser: browser)
                .navigationSplitViewColumnWidth(min: 180, ideal: 232, max: 360)
        } detail: {
            detail
                .navigationTitle(Text(verbatim: title))
                .navigationSubtitle(Text(verbatim: subtitle))
                .toolbar { BrowserToolbar(browser: browser) }
                .inspector(isPresented: showsInspector) {
                    InspectorView(browser: browser, preview: browser.preview)
                        .inspectorColumnWidth(min: InspectorView.narrowest, ideal: 280, max: 420)
                }
                .searchable(
                    text: Binding(get: { browser.query }, set: { browser.query = $0 }),
                    isPresented: $browser.isSearching,
                    placement: .toolbar,
                    prompt: Text(
                        "Search", bundle: #bundle,
                        comment: "Placeholder of the search field, and menu command that moves to it. It searches the current folder."
                    )
                )
        }
        .alert(
            Text(
                "\(SafeText.quoted(browser.devices.ejectProblem?.name ?? "")) couldn’t be ejected", bundle: #bundle,
                comment: "Title of a message. The variable is the name of a phone."
            ),
            isPresented: Binding(
                get: { browser.devices.ejectProblem != nil },
                set: { if !$0 { browser.devices.ejectProblem = nil } }
            )
        ) {
            // The system adds “OK”.
        } message: {
            Text("Wait a moment, then try again.", bundle: #bundle, comment: "Text of the message “… couldn’t be ejected”.")
        }
        .alert(
            Text(verbatim: browser.copies.problem?.title ?? ""),
            isPresented: Binding(
                get: { browser.copies.problem != nil },
                set: { if !$0 { browser.copies.problem = nil } }
            )
        ) {
            // The system adds “OK”.
        } message: {
            Text(verbatim: browser.copies.problem?.text ?? "")
        }
        .modifier(ConflictSheet(transfers: browser.transfers))
        .modifier(ImportSheet(browser: browser))
        .modifier(SharingSheet(browser: browser))
        .modifier(ChangeSheet(changes: browser.changes))
        .overlay(alignment: .topTrailing) { NoticeBanners(notices: browser.notices, showTransfers: browser.showTransfers) }
        .background(WindowReader { browser.found($0) })
        .onChange(of: browser.problemsNow, initial: true) { browser.speakProblems() }
        .task { browser.start() }
    }

    @ViewBuilder
    private var detail: some View {
        if let storage = browser.storage {
            StorageView(model: storage, browser: browser)
        } else if browser.showsTwoPanes {
            VStack(spacing: 0) {
                HStack(spacing: 0) {
                    half(.leading)
                    Divider()
                    half(.trailing)
                }
                Divider()
                FunctionBar(browser: browser)
            }
        } else {
            pane(browser.active)
        }
    }

    /// The least for one of two panes, so that both fit next to the sidebar in the smallest
    /// window.
    private static let paneWidth: CGFloat = 200

    private func half(_ side: PaneSide) -> some View {
        pane(side)
            .frame(minWidth: Self.paneWidth, maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityElement(children: .contain)
            .accessibilityLabel(Text(verbatim: PaneStatus.name(isFirst: side == .leading, isActive: browser.active == side)))
    }

    func pane(_ side: PaneSide) -> PaneView {
        #if HOMEBREW
            PaneView(
                pane: browser.pane(side), devices: browser.devices, preferences: browser.preferences,
                copies: browser.copies, changes: browser.changes, fix: browser.fix, neighbor: neighbor(of: side), focus: browser.focus(of: side),
                addPhone: browser.showAddPhone, showAllFiles: { browser.showSharingHelp(side) },
                hideStrip: browser.hidesStrip(browser.pane(side)) ? nil : { browser.hideStrip(browser.pane(side)) },
                lowSpace: lowSpace(in: side)
            )
        #else
            PaneView(
                pane: browser.pane(side), devices: browser.devices, preferences: browser.preferences,
                copies: browser.copies, changes: browser.changes, neighbor: neighbor(of: side), focus: browser.focus(of: side),
                addPhone: browser.showAddPhone, showAllFiles: { browser.showSharingHelp(side) },
                hideStrip: browser.hidesStrip(browser.pane(side)) ? nil : { browser.hideStrip(browser.pane(side)) },
                lowSpace: lowSpace(in: side)
            )
        #endif
    }

    private func lowSpace(in side: PaneSide) -> LowSpace? {
        let pane = browser.pane(side)
        guard browser.isLow(pane), let device = pane.device, let storage = pane.storage else { return nil }
        return LowSpace(
            storage: storage, see: { browser.showStorage(storage, of: device, quick: .large) }, hide: { browser.hideLow(pane) }
        )
    }

    private func neighbor(of side: PaneSide) -> PaneNeighbor? {
        guard browser.showsTwoPanes else { return nil }
        return PaneNeighbor(
            isActive: browser.active == side, isFirst: side == .leading, canCopy: browser.canCopyToOther(from: side),
            canReceive: browser.canCopyToOther(from: side.other),
            whyNotCopy: browser.whyNotToOther(from: side, moves: false), whyNotMove: browser.whyNotToOther(from: side, moves: true),
            copy: { browser.copyToOther($0, from: side, moves: $1) }, activate: { _ = browser.focus(of: side).take() }
        )
    }

    /// It is about a selected file, and the view of a storage has other things to say.
    private var showsInspector: Binding<Bool> {
        Binding(
            get: { browser.preferences.showsInspector && browser.storage == nil },
            set: { if browser.storage == nil { browser.preferences.showsInspector = $0 } }
        )
    }

    private var title: String {
        browser.storage == nil ? browser.pane.pathNames.last ?? "Freight Commander" : StorageText.title
    }

    /// The phone, unless the title is its name already.
    private var subtitle: String {
        if let storage = browser.storage {
            let hasOthers = browser.devices.storages(of: storage.device).count > 1
            return hasOthers ? "\(storage.name) › \(DeviceWording.name(storage.storage))" : storage.name
        }
        guard browser.pane.pathNames.count > 1 else { return "" }
        return browser.pane.deviceName ?? (browser.pane.isOnMac ? SidebarText.thisMac : "")
    }
}

/// The keys for two panes, as buttons: on many keyboards they need the Fn key.
struct FunctionBar: View {
    let browser: BrowserModel

    var body: some View {
        HStack(spacing: 4) {
            button("F5", Text("Copy", bundle: #bundle, comment: "Short button below two panes. It copies the selected files to the other pane.")) {
                browser.copySelectionToOther(moves: false)
            }
            .dimmed(!browser.canCopySelectionToOther, because: browser.whyNotToOther(from: browser.active, moves: false), help: CopyText.copyToOther)
            button("F6", Text("Move", bundle: #bundle, comment: "Short button below two panes. It moves the selected files to the other pane.")) {
                browser.copySelectionToOther(moves: true)
            }
            .dimmed(!browser.canCopySelectionToOther, because: browser.whyNotToOther(from: browser.active, moves: true), help: CopyText.moveToOther)
            button("F7", Text("New Folder", bundle: #bundle, comment: "Name of a new folder at first, title of the dialog for it, and command that opens it.")) {
                browser.makeFolder()
            }
            .dimmed(!browser.canMakeFolder, because: browser.pane.whyReadOnly)
            button("F8", Text("Delete", bundle: #bundle, comment: "Button that deletes files on a phone. They can’t be recovered.")) {
                browser.deleteSelection()
            }
            .dimmed(!browser.canDeleteSelection, because: browser.pane.whyReadOnly, help: ChangeText.delete(onMac: browser.pane.isOnMac))
            button("⇥", BrowserText.switchPane) { browser.switchPane() }
        }
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity, minHeight: 32)
    }

    private func button(_ key: String, _ label: Text, act: @escaping () -> Void) -> some View {
        Button(action: act) {
            HStack(spacing: 6) {
                Text(verbatim: key)
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                label.lineLimit(1).minimumScaleFactor(0.75)
            }
            .frame(maxWidth: .infinity)
        }
        .controlSize(.small)
    }
}
