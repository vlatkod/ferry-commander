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
    var body: some View {
        VStack {
            TextField("", text: .constant("")).frame(height: 30)
            FileView(contents: contents, title: "", viewMode: mode.value, actions: actions)
        }
    }
}
