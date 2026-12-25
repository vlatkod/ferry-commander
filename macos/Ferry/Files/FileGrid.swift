// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Quartz

/// The icon view.
final class FileGrid: FileListController {
    let grid = FileGridView()

    init() {
        super.init(document: grid)
        grid.collectionViewLayout = FileGridLayout(itemSize: FileGridItem.size)
        grid.register(FileGridItem.self, forItemWithIdentifier: FileGridItem.identifier)
        grid.isSelectable = true
        grid.allowsMultipleSelection = true
        grid.allowsEmptySelection = true
        grid.dataSource = self
        grid.delegate = self
        grid.registerForDraggedTypes(FileDrop.types)
        grid.setDraggingSourceOperationMask(.copy, forLocal: false)
        grid.setDraggingSourceOperationMask(.copy, forLocal: true)
        grid.openSelected = { [weak self] in self?.openSelected() }
        grid.openItem = { [weak self] in self?.open(row: $0) }
        grid.menuItems = { [weak self] index in
            guard let self else { return [] }
            return actions?.menuItems(for: index == nil ? [] : grid.selectionIndexPaths.map { self.items[$0.item] }) ?? []
        }
    }

    override func reload() {
        grid.reloadData()
    }

    override func fitToWidth() {
        grid.collectionViewLayout?.invalidateLayout()
    }

    override func setSelectedRows(_ rows: IndexSet) {
        let paths = Set(rows.map { IndexPath(item: $0, section: 0) })
        if paths != grid.selectionIndexPaths { grid.selectionIndexPaths = paths }
    }

    override func firstRow(in rect: NSRect) -> Int? {
        grid.collectionViewLayout?.layoutAttributesForElements(in: rect).compactMap { $0.indexPath?.item }.min()
    }

    override func frame(ofRow row: Int) -> NSRect? {
        grid.layoutAttributesForItem(at: IndexPath(item: row, section: 0))?.frame
    }

    private func openSelected() {
        if grid.selectionIndexPaths.count == 1, let path = grid.selectionIndexPaths.first { open(row: path.item) }
    }
}

extension FileGrid: NSCollectionViewDataSource, NSCollectionViewDelegate {
    func collectionView(_: NSCollectionView, numberOfItemsInSection _: Int) -> Int {
        items.count
    }

    func collectionView(_: NSCollectionView, itemForRepresentedObjectAt path: IndexPath) -> NSCollectionViewItem {
        let view = grid.makeItem(withIdentifier: FileGridItem.identifier, for: path)
        (view as? FileGridItem)?.show(items[path.item])
        return view
    }

    func collectionView(_: NSCollectionView, didSelectItemsAt _: Set<IndexPath>) {
        selectionChanged(to: IndexSet(grid.selectionIndexPaths.map(\.item)))
    }

    func collectionView(_: NSCollectionView, didDeselectItemsAt _: Set<IndexPath>) {
        selectionChanged(to: IndexSet(grid.selectionIndexPaths.map(\.item)))
    }

    func collectionView(_: NSCollectionView, pasteboardWriterForItemAt path: IndexPath) -> (any NSPasteboardWriting)? {
        pasteboardWriter(row: path.item)
    }

    func collectionView(_: NSCollectionView, draggingSession _: NSDraggingSession, willBeginAt _: NSPoint, forItemsAt paths: Set<IndexPath>) {
        dragging(paths.map(\.item).sorted())
    }

    func collectionView(_: NSCollectionView, draggingSession _: NSDraggingSession, endedAt _: NSPoint, dragOperation _: NSDragOperation) {
        dragging([])
    }

    func collectionView(
        _: NSCollectionView, validateDrop info: any NSDraggingInfo,
        proposedIndexPath path: AutoreleasingUnsafeMutablePointer<NSIndexPath>,
        dropOperation: UnsafeMutablePointer<NSCollectionView.DropOperation>
    ) -> NSDragOperation {
        guard canDrop(info) else { return [] }
        if let row = row(below: info), folder(at: row) != nil {
            path.pointee = NSIndexPath(forItem: row, inSection: 0)
            dropOperation.pointee = .on
        } else {
            dropOperation.pointee = .before
        }
        return .copy
    }

    func collectionView(
        _: NSCollectionView, acceptDrop info: any NSDraggingInfo, indexPath _: IndexPath,
        dropOperation _: NSCollectionView.DropOperation
    ) -> Bool {
        drop(info, onto: row(below: info))
    }

    /// The collection view proposes places between the items, which mean nothing here.
    private func row(below info: any NSDraggingInfo) -> Int? {
        grid.indexPathForItem(at: grid.convert(info.draggingLocation, from: nil))?.item
    }
}

final class FileGridView: NSCollectionView {
    var openSelected: (() -> Void)?
    var openItem: ((Int) -> Void)?
    /// For the item that was clicked, which is selected by then.
    var menuItems: ((Int?) -> [NSMenuItem])?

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

    override func mouseDown(with event: NSEvent) {
        super.mouseDown(with: event)
        if event.clickCount == 2, let path = indexPathForItem(at: convert(event.locationInWindow, from: nil)) {
            openItem?(path.item)
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        // The commands are about this pane, so it is the active one from now on.
        window?.makeFirstResponder(self)
        let path = indexPathForItem(at: convert(event.locationInWindow, from: nil))
        if let path, !selectionIndexPaths.contains(path) {
            selectionIndexPaths = [path]
            delegate?.collectionView?(self, didSelectItemsAt: [path])
        }
        let items = menuItems?(path?.item) ?? []
        guard !items.isEmpty else { return nil }
        let menu = NSMenu()
        menu.items = items
        return menu
    }

    // MARK: Focus

    /// The selection is grey while the keyboard works somewhere else.
    var isFocused: Bool { window?.isKeyWindow == true && window?.firstResponder === self }

    override func becomeFirstResponder() -> Bool {
        focus?.gained()
        defer { focusChanged() }
        return super.becomeFirstResponder()
    }

    override func resignFirstResponder() -> Bool {
        defer { focusChanged() }
        return super.resignFirstResponder()
    }

    weak var focus: ListFocus?

    override func viewWillMove(toWindow new: NSWindow?) {
        focus?.leaving(self, for: new)
        super.viewWillMove(toWindow: new)
        let names = [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification]
        for name in names {
            if let window { NotificationCenter.default.removeObserver(self, name: name, object: window) }
            if let new {
                NotificationCenter.default.addObserver(self, selector: #selector(focusChanged), name: name, object: new)
            }
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        focus?.arrived(self)
    }

    @objc private func focusChanged() {
        // The window changes its first responder only after this.
        RunLoop.main.perform(inModes: [.common]) { [weak self] in
            MainActor.assumeIsolated {
                self?.visibleItems().forEach { ($0 as? FileGridItem)?.updateSelection() }
            }
        }
    }
}
