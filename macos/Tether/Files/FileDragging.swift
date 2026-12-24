// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Dragging files into and out of the lists. It always copies: a slip of the hand must not
/// delete anything.
extension FileListController {
    /// The folder that files would go to if they were dropped here: a folder in the list, or
    /// the one that is shown (`nil`). Returns `false` if nothing can be dropped.
    func canDrop(_ info: any NSDraggingInfo) -> Bool {
        // Files of this app are on the phone already.
        guard actions?.copyHere != nil, info.draggingSource == nil,
              info.draggingSourceOperationMask.contains(.copy)
        else { return false }
        return info.draggingPasteboard.canReadObject(forClasses: [NSURL.self], options: Self.onlyFiles)
    }

    func folder(at row: Int?) -> PhoneItem? {
        guard let row, items.indices.contains(row), items[row].isFolder else { return nil }
        return items[row]
    }

    func drop(_ info: any NSDraggingInfo, onto row: Int?) -> Bool {
        guard canDrop(info), let copyHere = actions?.copyHere,
              let files = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: Self.onlyFiles) as? [URL],
              !files.isEmpty
        else { return false }
        copyHere(files, folder(at: row))
        return true
    }

    func promise(row: Int) -> (any NSPasteboardWriting)? {
        guard items.indices.contains(row), let deliver = actions?.deliver else { return nil }
        let item = items[row]
        // These could lead out of the folder that they are dropped in.
        guard PathNames.isValid(item.entry.name) else { return nil }
        return FilePromise(name: item.entry.name, type: item.kind.type.identifier) { place in
            try await deliver(item, place)
        }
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
