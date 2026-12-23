// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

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
}

final class FileGridView: NSCollectionView {
    var openSelected: (() -> Void)?
    var openItem: ((Int) -> Void)?
    /// For the item that was clicked, which is selected by then.
    var menuItems: ((Int?) -> [NSMenuItem])?

    override func keyDown(with event: NSEvent) {
        if event.isOpenShortcut {
            openSelected?()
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
