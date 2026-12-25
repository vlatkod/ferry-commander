// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Quartz

/// The list view. `NSTableView` and not SwiftUI's `Table`, because it stays fast with 10,000
/// files: see `ListBenchmark`.
final class FileTable: FileListController {
    let table = FileTableView()
    private let format = ItemFormat()

    enum Column: String, CaseIterable {
        case name, date, size, kind

        var title: String {
            switch self {
            case .name: String(localized: "Name", bundle: #bundle, comment: "Column of the file list.")
            case .date: String(localized: "Date Modified", bundle: #bundle, comment: "Column of the file list.")
            case .size: String(localized: "Size", bundle: #bundle, comment: "Column of the file list.")
            case .kind: String(localized: "Kind", bundle: #bundle, comment: "Column of the file list.")
            }
        }

        var sortKey: ItemSort.Key {
            switch self {
            case .name: .name
            case .date: .date
            case .size: .size
            case .kind: .kind
            }
        }

        var identifier: NSUserInterfaceItemIdentifier { .init(rawValue) }

        /// Width at first, and the least.
        var widths: (CGFloat, CGFloat) {
            switch self {
            case .name: (260, 140)
            case .date: (170, 90)
            case .size: (80, 60)
            case .kind: (130, 70)
            }
        }
    }

    /// `autosaveName` remembers the widths and order of the columns.
    init(autosaveName: String? = nil) {
        super.init(document: table)
        for column in Column.allCases {
            let view = NSTableColumn(identifier: column.identifier)
            view.title = column.title
            (view.width, view.minWidth) = column.widths
            view.sortDescriptorPrototype = NSSortDescriptor(
                key: column.rawValue, ascending: column.sortKey.startsAscending
            )
            table.addTableColumn(view)
        }
        table.style = .fullWidth
        table.rowHeight = max(28, ceil(NSFont.preferredFont(forTextStyle: .body).boundingRectForFont.height) + 8)
        table.columnAutoresizingStyle = .firstColumnOnlyAutoresizingStyle
        table.allowsMultipleSelection = true
        table.usesAlternatingRowBackgroundColors = true
        table.dataSource = self
        table.delegate = self
        table.target = self
        table.doubleAction = #selector(openClicked)
        table.openSelected = { [weak self] in self?.openSelected() }
        if let autosaveName {
            table.autosaveName = autosaveName
            table.autosaveTableColumns = true
        }
        table.registerForDraggedTypes(FileDrop.types)
        table.setDraggingSourceOperationMask(.copy, forLocal: false)
        table.setDraggingSourceOperationMask(.copy, forLocal: true)
        let menu = NSMenu()
        menu.delegate = self
        table.menu = menu

        scrollView.hasHorizontalScroller = true
    }

    override func reload() {
        table.alignTitles()
        // `reloadData` would throw away the views of all rows, and take three times as long.
        // While a large folder is read, this happens again and again.
        table.noteNumberOfRowsChanged()
        var rows = IndexSet()
        table.enumerateAvailableRowViews { _, row in rows.insert(row) }
        rows = rows.filteredIndexSet { items.indices.contains($0) }
        table.reloadData(forRowIndexes: rows, columnIndexes: IndexSet(table.tableColumns.indices))
    }

    override func fitToWidth() {
        table.alignTitles()
        leaveOutColumns()
        table.sizeToFit()
        // Or the table stays as wide as before when the view gets narrower.
        table.tile()
    }

    /// In a narrow pane, the least important columns go, so that the names stay in sight.
    private func leaveOutColumns() {
        var width = scrollView.contentView.frame.width
        for column in Column.allCases {
            width -= column.widths.1 + table.intercellSpacing.width
        }
        for column in [Column.kind, .date, .size] {
            guard let view = table.tableColumn(withIdentifier: column.identifier) else { continue }
            if view.isHidden != (width < 0) { view.isHidden = width < 0 }
            if width < 0 { width += column.widths.1 + table.intercellSpacing.width }
        }
    }

    override func setSelectedRows(_ rows: IndexSet) {
        if rows != table.selectedRowIndexes { table.selectRowIndexes(rows, byExtendingSelection: false) }
    }

    override func setSort(_ sort: ItemSort) {
        let descriptor = NSSortDescriptor(key: sort.key.rawValue, ascending: sort.isAscending)
        if table.sortDescriptors.first != descriptor { table.sortDescriptors = [descriptor] }
    }

    override func firstRow(in rect: NSRect) -> Int? {
        let rows = table.rows(in: rect)
        return rows.length > 0 ? rows.location : nil
    }

    override func frame(ofRow row: Int) -> NSRect? {
        table.rect(ofRow: row)
    }

    // MARK: Opening

    @objc private func openClicked() {
        // -1 for the header and the empty area.
        open(row: table.clickedRow)
    }

    private func openSelected() {
        if table.selectedRowIndexes.count == 1, let row = table.selectedRowIndexes.first { open(row: row) }
    }
}

extension FileTable: NSTableViewDataSource, NSTableViewDelegate {
    func numberOfRows(in _: NSTableView) -> Int {
        items.count
    }

    func tableView(_: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        guard let column = column.flatMap({ Column(rawValue: $0.identifier.rawValue) }) else { return nil }
        let item = items[row]
        let cell = table.makeView(withIdentifier: column.identifier, owner: nil) as? FileCell ?? FileCell(column)
        cell.userInterfaceLayoutDirection = table.userInterfaceLayoutDirection
        switch column {
        case .name: cell.show(item.shownName, icon: FileIcons.icon(for: item))
        case .date: cell.show(format.date(item.entry.modified))
        case .size: cell.show(format.size(item.entry.kind))
        case .kind: cell.show(item.kind.name)
        }
        // As in Finder. The dot at the start of the name says the same.
        cell.alphaValue = item.isHidden ? 0.6 : 1
        return cell
    }

    func tableView(_: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
        pasteboardWriter(row: row)
    }

    func tableView(_: NSTableView, draggingSession _: NSDraggingSession, willBeginAt _: NSPoint, forRowIndexes rows: IndexSet) {
        dragging(rows)
    }

    func tableView(_: NSTableView, draggingSession _: NSDraggingSession, endedAt _: NSPoint, operation _: NSDragOperation) {
        dragging([])
    }

    func tableView(
        _: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
        proposedDropOperation operation: NSTableView.DropOperation
    ) -> NSDragOperation {
        guard canDrop(info) else { return [] }
        // The whole list lights up, unless the pointer is on a folder.
        if operation != .on || folder(at: row) == nil { table.setDropRow(-1, dropOperation: .on) }
        return .copy
    }

    func tableView(
        _: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int, dropOperation _: NSTableView.DropOperation
    ) -> Bool {
        drop(info, onto: row)
    }

    func tableViewSelectionDidChange(_: Notification) {
        selectionChanged(to: table.selectedRowIndexes)
    }

    func tableView(_: NSTableView, sortDescriptorsDidChange _: [NSSortDescriptor]) {
        guard let new = table.sortDescriptors.first,
              let key = new.key.flatMap(ItemSort.Key.init)
        else { return }
        sortChanged(to: ItemSort(key, isAscending: new.ascending))
    }

    /// Typing the start of a name selects it.
    func tableView(_: NSTableView, typeSelectStringFor column: NSTableColumn?, row: Int) -> String? {
        column?.identifier == Column.name.identifier ? items[row].shownName : nil
    }
}

extension FileTable: NSMenuDelegate {
    func menuNeedsUpdate(_ menu: NSMenu) {
        let row = table.clickedRow
        let rows = table.selectedRowIndexes.contains(row) ? table.selectedRowIndexes : IndexSet(items.indices.contains(row) ? [row] : [])
        menu.items = actions?.menuItems(for: rows.map { items[$0] }) ?? []
    }
}

final class FileTableView: NSTableView {
    var openSelected: (() -> Void)?

    /// A table swaps its columns for right-to-left languages, but not the text in the titles.
    func alignTitles() {
        for column in tableColumns {
            let isNumber = column.identifier == FileTable.Column.size.identifier
            let alignment = isNumber ? trailingAlignment : leadingAlignment
            guard column.headerCell.alignment != alignment else { continue }
            column.headerCell.alignment = alignment
            headerView?.needsDisplay = true
        }
    }

    // `Quartz` declares these for all objects, without the main actor.
    override nonisolated func acceptsPreviewPanelControl(_: QLPreviewPanel!) -> Bool {
        MainActor.assumeIsolated { focus?.panel() != nil }
    }

    override nonisolated func beginPreviewPanelControl(_: QLPreviewPanel!) {
        MainActor.assumeIsolated {
            if let panel = QLPreviewPanel.shared() { focus?.panel()?.begin(panel) }
        }
    }

    override nonisolated func endPreviewPanelControl(_: QLPreviewPanel!) {
        MainActor.assumeIsolated {
            if let panel = QLPreviewPanel.shared() { focus?.panel()?.end(panel) }
        }
    }

    override func keyDown(with event: NSEvent) {
        if focus?.handles(event, in: self) == true { return }
        if event.isOpenShortcut {
            openSelected?()
        } else if event.isRenameShortcut {
            focus?.rename()
        } else {
            super.keyDown(with: event)
        }
    }

    weak var focus: ListFocus?

    override func becomeFirstResponder() -> Bool {
        focus?.gained()
        return super.becomeFirstResponder()
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        // The commands are about this pane, so it is the active one from now on.
        window?.makeFirstResponder(self)
        return super.menu(for: event)
    }

    override func viewWillMove(toWindow new: NSWindow?) {
        focus?.leaving(self, for: new)
        super.viewWillMove(toWindow: new)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        focus?.arrived(self)
    }
}
