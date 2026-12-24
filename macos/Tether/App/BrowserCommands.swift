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
                Button(action: browser.pane.goBack) {
                    Label { BrowserText.back } icon: { Image(systemName: "chevron.backward") }
                }
                .disabled(!browser.pane.canGoBack)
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
            @Bindable var preferences = browser.preferences
            Picker(selection: $preferences.viewMode) {
                Label { BrowserText.listView } icon: { Image(systemName: "list.bullet") }
                    .help(BrowserText.listView)
                    .tag(BrowsePreferences.ViewMode.list)
                Label { BrowserText.iconView } icon: { Image(systemName: "square.grid.2x2") }
                    .help(BrowserText.iconView)
                    .tag(BrowsePreferences.ViewMode.icons)
            } label: {
                Text("View", bundle: #bundle, comment: "Label of the switch between list and icons in the toolbar.")
            }
            .pickerStyle(.segmented)
            .labelStyle(.iconOnly)
        }
        ToolbarItem(placement: .primaryAction) {
            TransfersButton(actions: browser.transferActions, isOpen: $browser.isShowingTransfers)
        }
    }
}

struct BrowserCommands: Commands {
    let browser: BrowserModel

    var body: some Commands {
        let pane = browser.pane
        SidebarCommands()
        CommandGroup(replacing: .newItem) {
            Button(action: pane.openSelection) {
                Text("Open", bundle: #bundle, comment: "Command that opens a folder.")
            }
            .keyboardShortcut("o")
            .disabled(!pane.canOpenSelection)
            Divider()
            Button { browser.copySelection(moves: false) } label: { Text(verbatim: CopyText.copyToMac) }
                .disabled(pane.itemsToCopy.isEmpty)
            Button { browser.copySelection(moves: true) } label: { Text(verbatim: CopyText.moveToMac) }
                .disabled(pane.itemsToCopy.isEmpty)
            Button(action: browser.copyFromMac) { Text(verbatim: CopyText.copyFromMac) }
                .disabled(pane.folderForCopies == nil)
            Divider()
            Button {
                if let device = browser.ejectable { browser.eject(device) }
            } label: {
                if browser.ejectable != nil, let name = pane.deviceName {
                    EjectText.text(name)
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
            .disabled(pane.contents == nil)
        }
        CommandGroup(before: .toolbar) {
            Button { browser.isShowingTransfers = true } label: { TransfersText.title }
                .keyboardShortcut("l", modifiers: [.command, .option])
            ViewCommands(preferences: browser.preferences, pane: pane, refresh: browser.refresh)
        }
        CommandMenu(Text("Go", bundle: #bundle, comment: "Title of a menu with the commands Back, Forward and Enclosing Folder.")) {
            Button(action: pane.goBack) { BrowserText.back }
                .keyboardShortcut("[")
                .disabled(!pane.canGoBack)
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
    @Bindable var preferences: BrowsePreferences
    let pane: PaneModel
    let refresh: () -> Void

    var body: some View {
        Picker(selection: $preferences.viewMode) {
            Text("as List", bundle: #bundle, comment: "Command in the View menu.")
                .tag(BrowsePreferences.ViewMode.list)
                .keyboardShortcut("1")
            Text("as Icons", bundle: #bundle, comment: "Command in the View menu.")
                .tag(BrowsePreferences.ViewMode.icons)
                .keyboardShortcut("2")
        } label: {
            EmptyView()
        }
        .pickerStyle(.inline)
        // The icon view has no column titles to click.
        Picker(selection: Binding(get: { pane.sort.key }, set: { pane.sort = ItemSort($0) })) {
            ForEach(FileTable.Column.allCases, id: \.self) { column in
                Text(verbatim: column.title).tag(column.sortKey)
            }
        } label: {
            Text("Sort By", bundle: #bundle, comment: "Submenu of the View menu with the names of the columns.")
        }
        Toggle(isOn: $preferences.showsHidden) {
            Text("Show Hidden Files", bundle: #bundle, comment: "Command in the View menu, for files whose names start with a dot.")
        }
        .keyboardShortcut(".", modifiers: [.command, .shift])
        Button(action: refresh) {
            Text("Refresh", bundle: #bundle, comment: "Command in the View menu that reads the folder on the phone again.")
        }
        .keyboardShortcut("r")
        .disabled(pane.contents == nil)
        Divider()
    }
}

@MainActor
private enum BrowserText {
    static var back: Text { Text("Back", bundle: #bundle, comment: "Button and menu command that returns to the folder before.") }
    static var forward: Text { Text("Forward", bundle: #bundle, comment: "Button and menu command that undoes “Back”.") }
    static var listView: Text { Text("List view", bundle: #bundle, comment: "Button in the toolbar.") }
    static var iconView: Text { Text("Icon view", bundle: #bundle, comment: "Button in the toolbar.") }
}
