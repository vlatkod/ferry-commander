// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The files of a pane, as a list or as icons.
struct FileView: View {
    let contents: FolderContents
    let title: String
    let viewMode: BrowsePreferences.ViewMode
    let actions: FileActions

    var body: some View {
        // Read here, so that SwiftUI calls `updateNSView` when one of them changes.
        let state = FileListingState(revision: contents.revision, selection: contents.selection, sort: contents.sort)
        switch viewMode {
        case .list:
            FileListingView(contents: contents, title: title, actions: actions, state: state) {
                FileTable(autosaveName: "files")
            }
        case .icons:
            FileListingView(contents: contents, title: title, actions: actions, state: state) { FileGrid() }
        }
    }
}

private struct FileListingState: Equatable {
    let revision: Int
    let selection: Set<ItemID>
    let sort: ItemSort
}

private struct FileListingView<Listing: FileListController>: NSViewRepresentable {
    let contents: FolderContents
    let title: String
    let actions: FileActions
    let state: FileListingState
    let make: @MainActor () -> Listing

    func makeCoordinator() -> Listing {
        make()
    }

    func makeNSView(context: Context) -> NSScrollView {
        // The other view, or the same one before the phone was locked, noted where it was.
        contents.pendingPosition = contents.pendingPosition ?? contents.position
        return context.coordinator.scrollView
    }

    func updateNSView(_: NSScrollView, context: Context) {
        context.coordinator.show(contents, title: title, actions: actions)
    }
}
