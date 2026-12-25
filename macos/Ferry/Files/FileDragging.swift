// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Dragging files into and out of the lists. It always copies: a slip of the hand must not
/// move or delete anything.
extension FileListController {
    func canDrop(_ info: any NSDraggingInfo) -> Bool {
        FileDrop(info, for: actions) != nil
    }

    /// The folder in this row. Files that are dropped anywhere else go to the one that is
    /// shown.
    func folder(at row: Int?) -> FileItem? {
        guard let row, items.indices.contains(row), items[row].isFolder else { return nil }
        return items[row]
    }

    func drop(_ info: any NSDraggingInfo, onto row: Int?) -> Bool {
        FileDrop(info, for: actions)?.copy(with: actions, into: folder(at: row)) ?? false
    }

    /// What other apps get: the file itself from the Mac, and a promise from a phone.
    func pasteboardWriter(row: Int) -> (any NSPasteboardWriting)? {
        guard canDrag(row) else { return nil }
        let item = items[row]
        if let file = actions?.fileOnMac?(item) { return file as NSURL }
        guard let deliver = actions?.deliver else { return nil }
        return FilePromise(name: item.entry.name, type: item.kind.type.identifier) { place in
            try await deliver(item, place)
        }
    }

    /// Call this when dragging begins and when it is over.
    func dragging(_ rows: some Sequence<Int>) {
        dragged = rows.filter(canDrag).map { items[$0] }
    }

    /// Other names could lead out of the folder that the file is dropped in.
    private func canDrag(_ row: Int) -> Bool {
        items.indices.contains(row) && PathNames.isValid(items[row].entry.name)
    }
}

/// Files that are over a pane, and may be dropped there.
@MainActor
enum FileDrop {
    /// From another app.
    case files(NSPasteboard)
    /// From a list in this window, all from the same folder.
    case items([FileItem], from: FolderPlace)

    /// What the views of a pane listen to.
    static let types = [.fileURL] + NSFilePromiseReceiver.readableDraggedTypes.map { NSPasteboard.PasteboardType($0) }

    /// `nil` if these files can't be copied to this pane.
    init?(_ info: any NSDraggingInfo, for actions: FileActions?) {
        guard let actions, info.draggingSourceOperationMask.contains(.copy) else { return nil }
        guard let source = info.draggingSource else {
            guard actions.copyHere != nil,
                  info.draggingPasteboard.canReadObject(forClasses: [NSURL.self], options: Self.onlyFiles)
            else { return nil }
            self = .files(info.draggingPasteboard)
            return
        }
        // The list knows better than the pasteboard what it is. A file on a phone has no path.
        let list: Any? = (source as? NSTableView)?.delegate ?? (source as? NSCollectionView)?.delegate
        guard let items = (list as? FileListController)?.dragged, let place = items.first?.id.place,
              actions.copyItemsHere != nil, actions.accepts(place)
        else { return nil }
        self = .items(items, from: place)
    }

    /// `folder` is one in the list. `nil` is the one that is shown.
    func copy(with actions: FileActions?, into folder: FileItem?) -> Bool {
        switch self {
        case .files(let pasteboard):
            guard let files = pasteboard.readObjects(forClasses: [NSURL.self], options: Self.onlyFiles) as? [URL],
                  !files.isEmpty
            else { return false }
            actions?.copyHere?(files, folder)
        case .items(let items, let place):
            actions?.copyItemsHere?(items, place, folder)
        }
        return true
    }

    private static let onlyFiles: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
}

/// A file that is copied from the phone only once it was dropped, for example in the Finder.
final class FilePromise: NSFilePromiseProvider, NSFilePromiseProviderDelegate, @unchecked Sendable {
    private let name: String
    private let deliver: @MainActor (URL) async throws -> Void

    init(name: String, type: String, deliver: @escaping @MainActor (URL) async throws -> Void) {
        self.name = name
        self.deliver = deliver
        super.init()
        fileType = type
        delegate = self
    }

    func filePromiseProvider(_: NSFilePromiseProvider, fileNameForType _: String) -> String {
        name
    }

    func filePromiseProvider(
        _: NSFilePromiseProvider, writePromiseTo place: URL, completionHandler: @escaping @Sendable ((any Error)?) -> Void
    ) {
        Task { @MainActor [deliver] in
            do {
                try await deliver(place)
                completionHandler(nil)
            } catch {
                completionHandler(error)
            }
        }
    }
}
