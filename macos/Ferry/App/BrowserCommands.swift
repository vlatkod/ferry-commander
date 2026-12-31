// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The toolbar and the menus do the same things, with the same words.
struct BrowserToolbar: ToolbarContent {
    @Bindable var browser: BrowserModel

    var body: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            ControlGroup {
                Button(action: browser.goBack) {
                    Label { BrowserText.back } icon: { Image(systemName: "chevron.backward") }
                }
                .disabled(!browser.canGoBack)
                .help(BrowserText.back)
                Button(action: browser.pane.goForward) {
                    Label { BrowserText.forward } icon: { Image(systemName: "chevron.forward") }
                }
                .disabled(!browser.pane.canGoForward)
                .help(BrowserText.forward)
            }
            .controlGroupStyle(.navigation)
        }
        ToolbarItem(placement: .primaryAction) {
            Picker(selection: browser.shownViewMode) {
                Label { BrowserText.listView } icon: { Image(systemName: "list.bullet") }
                    .help(BrowserText.listView)
                    .tag(BrowsePreferences.ViewMode?.some(.list))
                Label { BrowserText.iconView } icon: { Image(systemName: "square.grid.2x2") }
                    .help(BrowserText.iconView)
                    .tag(BrowsePreferences.ViewMode?.some(.icons))
            } label: {
                Text("View", bundle: #bundle, comment: "Label of the switch between list and icons in the toolbar.")
            }
            .pickerStyle(.segmented)
            .labelStyle(.iconOnly)
        }
        ToolbarItem(placement: .primaryAction) {
            Toggle(isOn: $browser.showsTwoPanes) {
                Label { BrowserText.twoPanes } icon: { Image(systemName: "rectangle.split.2x1") }
            }
            .help(BrowserText.twoPanes)
        }
        ToolbarItem(placement: .primaryAction) {
            Button(action: browser.makeFolder) {
                Label { Text(verbatim: ChangeText.newFolder) } icon: { Image(systemName: "folder.badge.plus") }
            }
            .dimmed(!browser.canMakeFolder, because: browser.pane.whyReadOnly, help: ChangeText.newFolder)
        }
        ToolbarItem(placement: .primaryAction) {
            Button(action: browser.showImport) {
                Label {
                    Text("Import", bundle: #bundle, comment: "Button in the toolbar that opens the dialog for importing photos and videos.")
                } icon: {
                    Image(systemName: "square.and.arrow.down")
                }
            }
            .labelStyle(.titleAndIcon)
            .disabled(browser.importSource == nil)
            .help(BrowserText.importPhotos)
        }
        ToolbarItem(placement: .primaryAction) {
            @Bindable var preferences = browser.preferences
            Toggle(isOn: $preferences.showsInspector) {
                Label { PreviewText.inspector } icon: { Image(systemName: "info.circle") }
            }
            .help(PreviewText.inspector)
        }
        ToolbarItem(placement: .primaryAction) {
            TransfersButton(actions: browser.transferActions, isOpen: $browser.isShowingTransfers)
        }
    }
}

struct BrowserCommands: Commands {
    let browser: BrowserModel
    @Environment(\.openWindow) private var openWindow

    static let mainWindow = "main"

    var body: some Commands {
        // For the parts of the app that aren't views. The menus also exist while no window is
        // open. It has to be here: SwiftUI never looks at commands without any menu items.
        let _ = browser.openWindow = { [openWindow] in openWindow(id: Self.mainWindow) }
        let pane = browser.pane
        CommandGroup(replacing: .appInfo) {
            Button(action: browser.showAbout) { Text(verbatim: AboutText.title) }
            Button(action: browser.showWelcome) { Text(verbatim: WelcomeView.title) }
        }
        CommandGroup(replacing: .help) {
            Button(action: browser.showDiagnostics) {
                Text("Export Diagnostics…", bundle: #bundle, comment: "Command in the Help menu. It shows a report about a problem, and then saves it.")
            }
        }
        SidebarCommands()
        CommandGroup(replacing: .newItem) {
            Button(action: pane.openSelection) {
                Text("Open", bundle: #bundle, comment: "Command that opens a folder.")
            }
            .keyboardShortcut("o")
            .disabled(!pane.canOpenSelection)
            Button(action: browser.toggleQuickLook) { PreviewText.quickLook }
                .keyboardShortcut(.f3, modifiers: [])
                .disabled(!browser.quickLook.canShow)
            // The files also react to the keys of the Finder, see `ListFocus`.
            Button(action: browser.makeFolder) { Text(verbatim: ChangeText.newFolder) }
                .keyboardShortcut(.f7, modifiers: [])
                .dimmed(!browser.canMakeFolder, because: pane.whyReadOnly)
            Button(action: browser.renameSelection) { Text(verbatim: ChangeText.rename) }
                .dimmed(!browser.canRenameSelection, because: pane.whyReadOnly)
            Button(action: browser.deleteSelection) { Text(verbatim: ChangeText.delete(onMac: pane.isOnMac && browser.storage == nil)) }
                .keyboardShortcut(.f8, modifiers: [])
                .dimmed(!browser.canDeleteSelection, because: browser.whyReadOnly)
            Divider()
            Button(action: browser.showImportIfInFront) { BrowserText.importPhotos }
                .keyboardShortcut("i", modifiers: [.command, .shift])
                .disabled(browser.importSource == nil)
            Button { browser.ifWindowInFront { Task { await browser.chooseFolder() } } } label: { ChooseFolderLabel() }
            Divider()
            // A function key alone never acts while text is edited or a dialog is open, see
            // `MenuRefresh` and `copySelectionToOther`.
            Button { browser.copySelectionToOther(moves: false) } label: { Text(verbatim: CopyText.copyToOther) }
                .keyboardShortcut(.f5, modifiers: [])
                .dimmed(!browser.canCopySelectionToOther, because: browser.whyNotToOther(from: browser.active, moves: false))
            Button { browser.copySelectionToOther(moves: true) } label: { Text(verbatim: CopyText.moveToOther) }
                .keyboardShortcut(.f6, modifiers: [])
                .dimmed(!browser.canCopySelectionToOther, because: browser.whyNotToOther(from: browser.active, moves: true))
            Divider()
            Button { browser.ifWindowInFront { browser.copySelection(moves: false) } } label: { Text(verbatim: CopyText.copyToMac) }
                .disabled(!browser.canCopySelectionToMac)
            Button { browser.ifWindowInFront { browser.copySelection(moves: true) } } label: { Text(verbatim: CopyText.moveToMac) }
                .dimmed(pane.isOnMac || pane.itemsToCopy.isEmpty, because: pane.whyReadOnly)
            Button { browser.ifWindowInFront(browser.copyFromMac) } label: { Text(verbatim: CopyText.copyFromMac) }
                .dimmed(pane.placeForCopies?.phone == nil, because: pane.whyReadOnly)
            Divider()
            Button(action: browser.showAddPhone) { WifiText.add }
            Button {
                if let device = browser.limitedDevice { browser.ifWindowInFront { browser.showSharingHelp(device) } }
            } label: { Text(verbatim: SharingText.showAll) }
                .disabled(browser.limitedDevice == nil)
            Button {
                if let device = browser.ejectable { browser.ifWindowInFront { browser.eject(device) } }
            } label: {
                if let name = browser.ejectable.map({ browser.devices.lastName(of: $0) }) {
                    EjectText.text(name, isOverWifi: browser.ejectable.flatMap { browser.devices[$0] }?.isOverWifi ?? false)
                } else {
                    Text("Eject", bundle: #bundle, comment: "Menu command while there is no phone to eject.")
                }
            }
            .keyboardShortcut("e")
            .disabled(browser.ejectable == nil)
        }
        CommandGroup(after: .textEditing) {
            Button { browser.isSearching = true } label: {
                Text("Search", bundle: #bundle, comment: "Placeholder of the search field, and menu command that moves to it. It searches the current folder.")
            }
            .keyboardShortcut("f")
            .disabled(pane.contents == nil && browser.storage == nil)
        }
        CommandGroup(before: .toolbar) {
            Button(action: browser.showTransfers) { TransfersText.title }
                .keyboardShortcut("l", modifiers: [.command, .option])
            ViewCommands(browser: browser, preferences: browser.preferences, pane: pane)
        }
        CommandMenu(Text("Go", bundle: #bundle, comment: "Title of a menu with the commands Back, Forward and Enclosing Folder.")) {
            Button { browser.unlessAsked(browser.goBack) } label: { BrowserText.back }
                .keyboardShortcut("[")
                .disabled(!browser.canGoBack)
            Button(action: pane.goForward) { BrowserText.forward }
                .keyboardShortcut("]")
                .disabled(!pane.canGoForward)
            Button(action: pane.goUp) {
                Text("Enclosing Folder", bundle: #bundle, comment: "Menu command that opens the folder that the current one is in.")
            }
            .keyboardShortcut(.upArrow)
            .disabled(!pane.canGoUp)
        }
    }
}

private struct ViewCommands: View {
    @Bindable var browser: BrowserModel
    @Bindable var preferences: BrowsePreferences
    let pane: PaneModel

    var body: some View {
        Picker(selection: browser.shownViewMode) {
            Text("as List", bundle: #bundle, comment: "Command in the View menu.")
                .tag(BrowsePreferences.ViewMode?.some(.list))
                .keyboardShortcut("1")
            Text("as Icons", bundle: #bundle, comment: "Command in the View menu.")
                .tag(BrowsePreferences.ViewMode?.some(.icons))
                .keyboardShortcut("2")
        } label: {
            EmptyView()
        }
        .pickerStyle(.inline)
        Toggle(isOn: Binding(
            get: { browser.isShowingStorage }, set: { shows in browser.unlessAsked { browser.isShowingStorage = shows } }
        )) { Text(verbatim: StorageText.title) }
            .keyboardShortcut("3")
            .disabled(!browser.isShowingStorage && browser.defaultStorage == nil)
        // The icon view has no column titles to click.
        Menu {
            Picker(selection: Binding(get: { pane.sort.key }, set: { pane.sort = ItemSort($0) })) {
                ForEach(FileTable.Column.allCases, id: \.self) { column in
                    Text(verbatim: column.title).tag(column.sortKey)
                }
            } label: {
                EmptyView()
            }
            .pickerStyle(.inline)
            Picker(selection: Binding(get: { pane.sort.isAscending }, set: { pane.sort.isAscending = $0 })) {
                Text("Ascending", bundle: #bundle, comment: "Command in the submenu “Sort By”: from A to Z, the oldest first, or the smallest first.").tag(true)
                Text("Descending", bundle: #bundle, comment: "Command in the submenu “Sort By”: from Z to A, the newest first, or the largest first.").tag(false)
            } label: {
                EmptyView()
            }
            .pickerStyle(.inline)
        } label: {
            Text("Sort By", bundle: #bundle, comment: "Submenu of the View menu with the names of the columns.")
        }
        Toggle(isOn: $browser.showsTwoPanes) {
            Text("Two Panes", bundle: #bundle, comment: "Command in the View menu that shows two folders side by side, or only one.")
        }
        .keyboardShortcut("d", modifiers: [.command, .shift])
        Toggle(isOn: $preferences.showsInspector) { PreviewText.inspector }
            .keyboardShortcut("i")
        // Tab does the same, but only in the files. As a shortcut here, it would also be
        // taken away from text fields and dialogs.
        Button { browser.switchPane() } label: { BrowserText.switchPane }
            .disabled(!preferences.showsTwoPanes)
        Toggle(isOn: $preferences.showsHidden) {
            Text("Show Hidden Files", bundle: #bundle, comment: "Command in the View menu, for files whose names start with a dot.")
        }
        .keyboardShortcut(".", modifiers: [.command, .shift])
        Button { browser.unlessAsked(browser.refresh) } label: {
            Text("Refresh", bundle: #bundle, comment: "Command in the View menu that reads the folders in the window again.")
        }
        .keyboardShortcut("r")
        .disabled(browser.storage == nil && browser.sides.allSatisfy { browser.pane($0).contents == nil })
        Divider()
    }
}

extension BrowserModel {
    /// Neither of the two while the view of a storage is open, and both lead back from there.
    fileprivate var shownViewMode: Binding<BrowsePreferences.ViewMode?> {
        Binding(
            get: { [self] in storage == nil ? preferences.viewMode : nil },
            set: { [self] mode in
                guard let mode else { return }
                unlessAsked {
                    leaveStorage()
                    preferences.viewMode = mode
                }
            }
        )
    }
}

extension KeyEquivalent {
    static let f3 = KeyEquivalent("\u{F706}")
    static let f5 = KeyEquivalent("\u{F708}")
    static let f6 = KeyEquivalent("\u{F709}")
    static let f7 = KeyEquivalent("\u{F70A}")
    static let f8 = KeyEquivalent("\u{F70B}")
}

@MainActor
enum BrowserText {
    static var importPhotos: Text { Text("Import Photos & Videos…", bundle: #bundle, comment: "Menu command that opens the dialog for importing from the phone.") }
    static var twoPanes: Text { Text("Two panes", bundle: #bundle, comment: "Button in the toolbar that shows two folders side by side, or only one.") }
    static var switchPane: Text { Text("Switch Pane", bundle: #bundle, comment: "Menu command and button that go to the other half of the window.") }
    static var back: Text { Text("Back", bundle: #bundle, comment: "Button and menu command that returns to the folder before.") }
    static var forward: Text { Text("Forward", bundle: #bundle, comment: "Button and menu command that undoes “Back”.") }
    static var listView: Text { Text("List view", bundle: #bundle, comment: "Button in the toolbar.") }
    static var iconView: Text { Text("Icon view", bundle: #bundle, comment: "Button in the toolbar.") }
}
