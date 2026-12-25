// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI
import Testing

/// The lists are in a window that never appears.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct FileListTests {
    private let core = StandInCore()
    private let place = folder("/DCIM")
    private let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 800, height: 500), styleMask: [.titled], backing: .buffered, defer: true
    )
    private let actions = FileActions(open: { _ in }, sort: { _ in })

    private func show(_ list: FileListController, _ contents: FolderContents, _ actions: FileActions? = nil) {
        if window.contentView !== list.scrollView { window.contentView = list.scrollView }
        list.show(contents, title: "DCIM", actions: actions ?? self.actions)
        window.contentView?.layoutSubtreeIfNeeded()
    }

    private func read(_ entries: [FolderEntry]) async throws -> FolderContents {
        core.set(place, .init(pages: [entries]))
        let contents = FolderContents(folder: place, core: core, sort: ItemSort(), filter: ItemFilter())
        contents.read()
        try await waitUntil { contents.isSettled }
        return contents
    }

    private func names(_ list: FileTable) -> [String] {
        let column = list.table.column(withIdentifier: FileTable.Column.name.identifier)
        return (0..<min(5, list.table.numberOfRows)).compactMap {
            (list.table.view(atColumn: column, row: $0, makeIfNecessary: true) as? NSTableCellView)?.textField?.stringValue
        }
    }

    @Test("Two items with the same name are both listed, with safe names")
    func rows() async throws {
        let table = FileTable()
        show(table, try await read([file("a"), file("a"), file("b\n")]))
        #expect(names(table) == ["a", "a", "b␊"])
    }

    @Test("In right-to-left languages, every name starts on the right")
    func rightToLeft() async throws {
        let table = FileTable()
        table.table.userInterfaceLayoutDirection = .rightToLeft
        show(table, try await read([file("a"), file("صورة")]))
        #expect(table.table.tableColumns[0].headerCell.alignment == .right)
        for row in 0..<2 {
            let cell = try #require(table.table.view(atColumn: 0, row: row, makeIfNecessary: true) as? NSTableCellView)
            cell.layoutSubtreeIfNeeded()
            #expect(cell.textField?.alignment == .right)
            let (icon, name) = (try #require(cell.imageView), try #require(cell.textField))
            #expect(icon.frame.minX >= name.frame.maxX)
        }
    }

    @Test("In right-to-left languages, icons start on the right, and the arrow keys follow")
    func rightToLeftIcons() async throws {
        let grid = FileGrid()
        grid.grid.userInterfaceLayoutDirection = .rightToLeft
        let contents = try await read(["a", "b", "c"].map { file($0) })
        show(grid, contents)
        let frames = try (0..<2).map { try #require(grid.frame(ofRow: $0)) }
        #expect(frames[0].minX > frames[1].maxX - 1 && frames[0].maxX > 780)
        contents.select([contents.shown[0].id])
        show(grid, contents)
        grid.grid.moveLeft(nil)
        #expect(contents.selectedItems.map(\.entry.name) == ["b"])
    }

    @Test("VoiceOver opens an item of the icon view, and knows its name and whether it is selected (A11Y-1)")
    func pressing() async throws {
        let grid = FileGrid(), contents = try await read(["a", "b"].map { file($0) })
        var opened: [String] = []
        show(grid, contents, FileActions(open: { opened.append($0.entry.name) }, sort: { _ in }))
        grid.grid.layoutSubtreeIfNeeded()
        let item = try #require(grid.grid.item(at: 1))
        #expect(item.view.accessibilityLabel() == "b" && !item.view.isAccessibilitySelected())
        #expect(item.view.accessibilityPerformPress() && opened == ["b"])
        item.isSelected = true
        #expect(item.view.isAccessibilitySelected())
    }

    @Test("Hidden files aren't pale if the user wants more contrast (A11Y-3)")
    func contrast() {
        let hidden = items([file(".a")])[0], other = items([file("a")])[0]
        #expect(FileListController.opacity(hidden, increasesContrast: false) < 1)
        #expect(FileListController.opacity(hidden, increasesContrast: true) == 1)
        #expect(FileListController.opacity(other, increasesContrast: false) == 1)
    }

    @Test("The columns fill the width, and the name gives way first")
    func columns() async throws {
        let table = FileTable()
        show(table, try await read([file("a")]))
        #expect(abs(table.table.frame.width - 800) < 2)
        window.setContentSize(NSSize(width: 600, height: 500))
        window.contentView?.layoutSubtreeIfNeeded()
        #expect(abs(table.table.frame.width - 600) < 2)
    }

    @Test("Switching between list and icons keeps the keyboard in the files, and leaves it elsewhere")
    func focus() async throws {
        func find<V: NSView>(_: V.Type, in view: NSView?) -> V? {
            guard let view else { return nil }
            return view as? V ?? view.subviews.lazy.compactMap { find(V.self, in: $0) }.first
        }
        let mode = Mode()
        window.contentView = NSHostingView(
            rootView: Files(contents: try await read([file("a")]), mode: mode, actions: actions)
        )
        func show<V: NSView>(_ value: BrowsePreferences.ViewMode, _ type: V.Type) async throws -> V {
            mode.value = value
            try await waitUntil {
                window.contentView?.layoutSubtreeIfNeeded()
                let old: NSView? = value == .list
                    ? find(FileGridView.self, in: window.contentView) : find(FileTableView.self, in: window.contentView)
                return find(type, in: window.contentView) != nil && old == nil
            }
            return try #require(find(type, in: window.contentView))
        }
        let table = try await show(.list, FileTableView.self)
        window.makeFirstResponder(table)
        #expect(window.firstResponder === table)
        let grid = try await show(.icons, FileGridView.self)
        #expect(window.firstResponder === grid)
        let next = try await show(.list, FileTableView.self)
        #expect(window.firstResponder === next)

        let field = try #require(find(NSTextField.self, in: window.contentView))
        window.makeFirstResponder(field)
        let typing = window.firstResponder
        _ = try await show(.icons, FileGridView.self)
        #expect(window.firstResponder === typing && typing !== window)
    }

    @Test("The rows in sight change with the order")
    func reorders() async throws {
        let table = FileTable()
        let contents = try await read((1...5).map { file("\($0)", size: UInt64($0)) })
        show(table, contents)
        #expect(names(table) == ["1", "2", "3", "4", "5"])
        contents.sort = ItemSort(.size)
        try await waitUntil { contents.isSettled }
        show(table, contents)
        #expect(names(table) == ["5", "4", "3", "2", "1"])
    }

    @Test("Of 10,000 files, only those in sight get views", arguments: [true, false])
    func largeFolder(isTable: Bool) async throws {
        let contents = try await read(cameraItems(10_000).map(\.entry))
        let list: FileListController = isTable ? FileTable() : FileGrid()
        show(list, contents)
        // The first row isn't hidden behind the titles.
        let clip = list.scrollView.contentView
        #expect(clip.bounds.minY == -clip.contentInsets.top)
        if let table = list as? FileTable {
            var count = 0
            table.table.enumerateAvailableRowViews { _, _ in count += 1 }
            #expect(table.table.numberOfRows == 10_000 && count > 0 && count < 200)
        } else if let grid = list as? FileGrid {
            #expect(grid.grid.numberOfItems(inSection: 0) == 10_000)
            #expect(!grid.grid.visibleItems().isEmpty && grid.grid.visibleItems().count < 200)
        }
    }

    @Test("Selecting works in both directions", arguments: [true, false])
    func selection(isTable: Bool) async throws {
        let contents = try await read(["a", "b", "c"].map { file($0) })
        let list: FileListController = isTable ? FileTable() : FileGrid()
        show(list, contents)
        contents.select([contents.shown[1].id])
        show(list, contents)
        if let table = (list as? FileTable)?.table {
            #expect(table.selectedRowIndexes == [1])
            table.selectAll(nil)
        } else if let grid = (list as? FileGrid)?.grid {
            #expect(grid.selectionIndexPaths == [IndexPath(item: 1, section: 0)])
            grid.selectAll(nil)
        }
        #expect(contents.selectedItems.count == 3)
    }

    @Test("A click on a row that is out of date never selects another item", arguments: [
        ([file("a", size: 2), file("a", size: 1)], false),
        ([directory("a"), file("a", size: 2)], false),
        ([file("0"), file("a", size: 1), file("a", size: 2)], true),
    ])
    func staleRow(next: [FolderEntry], isFound: Bool) async throws {
        for isTable in [true, false] {
            let contents = try await read([file("a", size: 1), file("a", size: 2)])
            let list: FileListController = isTable ? FileTable() : FileGrid()
            show(list, contents)
            core.set(place, .init(pages: [next]))
            contents.read()
            try await waitUntil { contents.isSettled }
            // The same numbers are selected in the new list, but not in the one in sight.
            contents.select([contents.shown[0].id])

            // The new list isn't shown yet, so this is the file of one byte.
            let row = try #require(list.items.firstIndex { $0.entry == file("a", size: 1) })
            if let table = (list as? FileTable)?.table {
                table.selectRowIndexes([row], byExtendingSelection: false)
            } else if let grid = (list as? FileGrid)?.grid {
                let path = IndexPath(item: row, section: 0)
                grid.selectionIndexPaths = [path]
                grid.delegate?.collectionView?(grid, didSelectItemsAt: [path])
            }
            #expect(contents.selectedItems.map(\.entry) == (isFound ? [file("a", size: 1)] : []))
        }
    }

    @Test("A click on a file that became a folder selects nothing")
    func fileBecameFolder() async throws {
        let contents = try await read([file("a")])
        let table = FileTable()
        show(table, contents)
        core.set(place, .init(pages: [[directory("a")]]))
        contents.read()
        try await waitUntil { contents.isSettled }
        table.table.selectRowIndexes([0], byExtendingSelection: false)
        #expect(contents.shown.count == 1 && contents.selection.isEmpty)
    }

    @Test("New items above don't move the ones in sight, and coming back finds the same place", arguments: [true, false])
    func position(isTable: Bool) async throws {
        let entries = (1000..<3000).map { file("\($0)") }
        let contents = try await read(entries)
        let list: FileListController = isTable ? FileTable() : FileGrid()
        show(list, contents)
        let clip = list.scrollView.contentView
        clip.scroll(to: NSPoint(x: 0, y: 5000))
        list.scrollView.reflectScrolledClipView(clip)
        let position = try #require(contents.position)
        guard case .top(let first, _) = position else { return }

        core.set(place, .init(pages: [(0..<1000).map { file("0\($0)") } + entries]))
        contents.read()
        try await waitUntil { contents.isSettled }
        show(list, contents)
        #expect(clip.bounds.minY > 10_000)
        // The icons can end up in other columns.
        if isTable { #expect(contents.position == position) } else { #expect(contents.position != nil) }

        // Another folder, and back in a new view.
        show(list, try await read([file("x")]))
        #expect(clip.bounds.minY <= 0)
        contents.pendingPosition = contents.position
        let again: FileListController = isTable ? FileTable() : FileGrid()
        show(again, contents)
        #expect(contents.pendingPosition == nil && again.scrollView.contentView.bounds.minY > 5000)
        if isTable { #expect(try #require(contents.position) == .top(first, offset: offset(position))) }
    }

    private func offset(_ position: FolderContents.ScrollPosition) -> Double {
        if case .top(_, let offset) = position { offset } else { 0 }
    }

    @Test("A column title changes the order, and ⌘↓ opens")
    func actionsAreCalled() async throws {
        let contents = try await read([directory("folder")])
        var opened: [String] = [], sorts: [ItemSort] = []
        let actions = FileActions(open: { opened.append($0.entry.name) }, sort: { sorts.append($0) })
        let table = FileTable()
        show(table, contents, actions)
        #expect(sorts.isEmpty)
        table.table.sortDescriptors = [NSSortDescriptor(key: "size", ascending: false)]
        #expect(sorts == [ItemSort(.size)])
        table.table.selectAll(nil)
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command, .numericPad, .function], timestamp: 0, windowNumber: 0,
            context: nil, characters: "\u{F701}", charactersIgnoringModifiers: "\u{F701}", isARepeat: false, keyCode: 125
        ))
        table.table.keyDown(with: event)
        let grid = FileGrid()
        show(grid, contents, actions)
        grid.grid.keyDown(with: event)
        #expect(opened == ["folder", "folder"])
        #expect(actions.menuItems(for: contents.shown).count == 1)
        #expect(actions.menuItems(for: items([file("a")])).isEmpty)
    }

    /// What the system tells a view while something is dragged over it.
    @MainActor
    private final class Drag: NSObject, NSDraggingInfo {
        let draggingPasteboard = NSPasteboard.withUniqueName()
        var draggingLocation = NSPoint.zero
        var draggingSource: Any?
        var draggingSourceOperationMask: NSDragOperation = .every
        let draggingDestinationWindow: NSWindow? = nil
        let draggedImageLocation = NSPoint.zero
        let draggedImage: NSImage? = nil
        let draggingSequenceNumber = 1
        var draggingFormation = NSDraggingFormation.default
        var animatesToDestination = false
        var numberOfValidItemsForDrop = 1
        let springLoadingHighlight = NSSpringLoadingHighlight.none
        func slideDraggedImage(to _: NSPoint) {}
        func enumerateDraggingItems(
            options _: NSDraggingItemEnumerationOptions, for _: NSView?, classes _: [AnyClass],
            searchOptions _: [NSPasteboard.ReadingOptionKey: Any],
            using _: (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void
        ) {}
        func resetSpringLoading() {}

        init(_ object: any NSPasteboardWriting) {
            super.init()
            draggingPasteboard.writeObjects([object])
        }
    }

    @Test("Files from the Finder go to the folder under the pointer, or else to the one that is shown")
    func dropping() async throws {
        var dropped: [([URL], String?)] = []
        var actions = actions
        let contents = try await read([directory("folder"), file("a")])
        let table = FileTable()
        let drag = Drag(NSURL(fileURLWithPath: "/tmp/x"))
        func validate(_ row: Int) -> NSDragOperation {
            table.tableView(table.table, validateDrop: drag, proposedRow: row, proposedDropOperation: .on)
        }
        show(table, contents, actions)
        #expect(validate(0) == [])
        actions.copyHere = { files, item in dropped.append((files, item?.entry.name)) }
        show(table, contents, actions)
        // Never a move, whatever the other app offers.
        #expect(validate(0) == .copy && validate(1) == .copy)
        for row in [0, 1, -1] {
            #expect(table.tableView(table.table, acceptDrop: drag, row: row, dropOperation: .on))
        }
        #expect(dropped.map(\.1) == ["folder", nil, nil] && dropped[0].0.map(\.lastPathComponent) == ["x"])

        let grid = FileGrid()
        show(grid, contents, actions)
        let frame = try #require(grid.frame(ofRow: 0))
        drag.draggingLocation = grid.grid.convert(NSPoint(x: frame.midX, y: frame.midY), to: nil)
        #expect(grid.collectionView(grid.grid, acceptDrop: drag, indexPath: IndexPath(item: 1, section: 0), dropOperation: .before))
        #expect(dropped.last?.1 == "folder")

        // Files of this window are on the phone already, and a web address is no file.
        drag.draggingSource = table.table
        #expect(validate(0) == [])
        let link = Drag(try #require(NSURL(string: "https://example.com")))
        defer { [drag, link].forEach { $0.draggingPasteboard.releaseGlobally() } }
        #expect(table.tableView(table.table, validateDrop: link, proposedRow: 0, proposedDropOperation: .on) == [])
    }

    @Test("A narrow list leaves out columns instead of cutting them off, and never the names")
    func narrow() async throws {
        let table = FileTable()
        show(table, try await read([file("a")]))
        func shown(at width: CGFloat) -> [String] {
            window.setContentSize(NSSize(width: width, height: 300))
            window.contentView?.layoutSubtreeIfNeeded()
            #expect(table.table.frame.width <= width + 1)
            return table.table.tableColumns.filter { !$0.isHidden }.map(\.identifier.rawValue)
        }
        #expect(shown(at: 800) == ["name", "date", "size", "kind"])
        #expect(shown(at: 400) == ["name", "date", "size"])
        #expect(shown(at: 300) == ["name", "size"])
        #expect(shown(at: 200) == ["name"])
        #expect(shown(at: 800) == ["name", "date", "size", "kind"])
    }

    @Test("Files go from one pane to the other, always as copies, and nowhere else")
    func betweenPanes() async throws {
        var dropped: [(names: [String], into: String?)] = []
        let table = FileTable(), grid = FileGrid()
        show(table, try await read([file("a"), directory("b"), file("..")]))
        var actions = actions
        actions.copyItemsHere = { items, _, into in dropped.append((items.map(\.entry.name), into?.entry.name)) }
        let macFolder = MacFolder(root: UUID())
        actions.accepts = { CopyStarter.canCopy(from: $0, to: .mac(macFolder)) }
        var reader = ItemReader(place: .mac(macFolder))
        grid.setItems(reader.items([directory("Album"), file("x")]))
        grid.show(try await read([directory("Album")]), title: "", actions: actions)

        // What the pasteboard has from a phone is something that the panes listen to.
        let promise = FilePromise(name: "a", type: "public.data") { _ in }
        let drag = Drag(promise)
        defer { drag.draggingPasteboard.releaseGlobally() }
        #expect(drag.draggingPasteboard.availableType(from: FileDrop.types) != nil)
        drag.draggingSource = table.table
        #expect(!grid.canDrop(drag))
        let session = NSDraggingSession()
        table.tableView(table.table, draggingSession: session, willBeginAt: .zero, forRowIndexes: [0, 1, 2])
        #expect(grid.canDrop(drag) && grid.drop(drag, onto: 0) && grid.drop(drag, onto: nil))
        #expect(dropped.map(\.names) == [["b", "a"], ["b", "a"]] && dropped.map(\.into) == ["Album", nil])

        let area = PaneAreaView()
        area.actions = actions
        #expect(area.draggingEntered(drag) == .copy && area.performDragOperation(drag) && dropped.count == 3)
        // With ⌘, the user asks for a move, which dragging doesn't do.
        drag.draggingSourceOperationMask = .generic
        #expect(!grid.canDrop(drag) && area.draggingEntered(drag) == [])
        drag.draggingSourceOperationMask = .copy
        // Not from a phone to a phone, and so not within one list.
        actions.accepts = { CopyStarter.canCopy(from: $0, to: .phone(folder("/"))) }
        area.actions = actions
        #expect(area.draggingEntered(drag) == [])
        table.tableView(table.table, draggingSession: session, endedAt: .zero, operation: .copy)
        #expect(!grid.canDrop(drag))

        // Other apps can't take a file away either.
        for local in [true, false] {
            #expect(table.table.draggingSession(session, sourceOperationMaskFor: local ? .withinApplication : .outsideApplication) == .copy)
        }
    }

    @Test("A dragged file has its name from the phone, and none that leads somewhere else")
    func dragging() async throws {
        var actions = actions
        actions.deliver = { _, _ in throw CocoaError(.userCancelled) }
        let table = FileTable()
        show(table, try await read([file("a.jpg"), file("..")]), actions)
        func promise(_ row: Int) -> FilePromise? {
            table.tableView(table.table, pasteboardWriterForRow: row) as? FilePromise
        }
        let names = (0..<2).map { promise($0).map { $0.filePromiseProvider($0, fileNameForType: "") } }
        #expect(Set(names) == ["a.jpg", nil])
        let file = try #require(promise(0) ?? promise(1))
        let error = await withCheckedContinuation { continuation in
            file.filePromiseProvider(file, writePromiseTo: URL(filePath: "/nowhere")) { continuation.resume(returning: $0) }
        }
        #expect((error as? CocoaError)?.code == .userCancelled)
    }
}

@MainActor
@Observable
private final class Mode {
    var value = BrowsePreferences.ViewMode.list
}

/// A search field above the files of a pane.
private struct Files: View {
    let contents: FolderContents
    let mode: Mode
    let actions: FileActions
    @State private var focus = ListFocus()
    var body: some View {
        VStack {
            TextField("", text: .constant("")).frame(height: 30)
            FileView(contents: contents, title: "", viewMode: mode.value, actions: actions, focus: focus, autosaveName: "test")
        }
    }
}
