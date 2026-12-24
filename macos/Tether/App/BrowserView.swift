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

/// The main window.
struct BrowserView: View {
    @Bindable var browser: BrowserModel

    var body: some View {
        NavigationSplitView {
            SidebarView(browser: browser)
                .navigationSplitViewColumnWidth(min: 180, ideal: 232, max: 360)
        } detail: {
            detail
                .navigationTitle(Text(verbatim: browser.pane.pathNames.last ?? "Tether"))
                .navigationSubtitle(Text(verbatim: subtitle))
                .toolbar { BrowserToolbar(browser: browser) }
                .searchable(
                    text: Binding(get: { browser.pane.query }, set: { browser.pane.query = $0 }),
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
        .task { browser.start() }
    }

    @ViewBuilder
    private var detail: some View {
        if browser.pane.screen == .waiting {
            // Scrolls only if large text or a small window needs it.
            ViewThatFits(in: .vertical) {
                waiting
                ScrollView { waiting }
            }
        } else {
            #if HOMEBREW
                PaneView(
                    pane: browser.pane, devices: browser.devices, preferences: browser.preferences,
                    copies: browser.copies, fix: browser.fix
                )
            #else
                PaneView(
                    pane: browser.pane, devices: browser.devices, preferences: browser.preferences,
                    copies: browser.copies
                )
            #endif
        }
    }

    private var waiting: some View {
        VStack(spacing: 0) {
            WaitingView()
            if browser.devices.hasProblem {
                DiscoveryProblem(tryAgain: browser.devices.tryAgain)
                    .padding(.bottom, 24)
            }
        }
    }

    /// The phone, unless the title is its name already.
    private var subtitle: String {
        guard browser.pane.pathNames.count > 1 else { return "" }
        return browser.pane.deviceName ?? ""
    }
}
