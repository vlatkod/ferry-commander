// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Hands the keyboard over when the list is replaced by the icons, or the other way round.
@MainActor
final class ListFocus {
    /// The view that is shown now, or a moment later.
    weak var newest: NSView?

    /// Call this before a view moves to another window, or to none.
    func leaving(_ old: NSView, for new: NSWindow?) {
        guard let window = old.window, window !== new, window.firstResponder === old,
              let newest, newest !== old, newest.window === window
        else { return }
        window.makeFirstResponder(newest)
    }

    /// Call this after a view was added to a window. Nothing has the keyboard right after the
    /// window opens, or if the old view was removed first.
    func arrived(_ view: NSView) {
        guard let window = view.window, window.firstResponder === window else { return }
        window.makeFirstResponder(view)
    }
}

/// What the list and the icon view have in common: which folder they show, what is selected
/// in it and where it is scrolled to. Each subclass brings a view and answers for its rows.
@MainActor
class FileListController: NSObject {
    let scrollView = NSScrollView()
    private(set) var items: [PhoneItem] = []
    private(set) var actions: FileActions?

    private var contents: FolderContents?
    private var revision = -1
    /// What `items` are from. The folder may have a newer list that isn't shown yet.
    private var list = Listing()
    /// The list changes by itself, not because of the user.
    private var isUpdating = false
    private var size = NSSize.zero

    init(document: NSView) {
        super.init()
        scrollView.documentView = document
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.contentView.postsBoundsChangedNotifications = true
        scrollView.contentView.postsFrameChangedNotifications = true
        let center = NotificationCenter.default
        center.addObserver(
            self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: scrollView.contentView
        )
        center.addObserver(
            self, selector: #selector(resized), name: NSView.frameDidChangeNotification, object: scrollView.contentView
        )
    }

    // MARK: For subclasses

    func reload() {}
    func setSelectedRows(_: IndexSet) {}
    func setSort(_: ItemSort) {}
    /// The view got wider or narrower.
    func fitToWidth() {}
    /// The first row in this part of the document.
    func firstRow(in _: NSRect) -> Int? { nil }
    func frame(ofRow _: Int) -> NSRect? { nil }

    /// Subclasses call this when their view has a new selection.
    final func selectionChanged(to rows: IndexSet) {
        guard !isUpdating, let contents else { return }
        contents.pendingPosition = nil
        contents.select(Set(rows.map { items[$0].id }), in: list)
    }

    final func sortChanged(to sort: ItemSort) {
        if !isUpdating { actions?.sort(sort) }
    }

    final func open(row: Int) {
        if items.indices.contains(row) { actions?.open(items[row]) }
    }

    // MARK: Showing

    /// Shows a folder, or what has changed in it.
    final func show(_ contents: FolderContents, title: String, actions: FileActions) {
        self.actions = actions
        isUpdating = true
        defer { isUpdating = false }
        scrollView.documentView?.setAccessibilityLabel(title)
        setSort(contents.sort)

        let isNew = contents !== self.contents
        guard isNew || contents.revision != revision else {
            select(contents)
            return
        }
        // Items may be added above the ones in sight, which must not make them move.
        let position = isNew ? nil : currentPosition
        self.contents = contents
        revision = contents.revision
        list = contents.arranged
        setItems(contents.shown)
        select(contents)
        if contents.pendingPosition != nil {
            if isNew { scroll(toY: 0) }
            applyPendingPosition()
        } else {
            if let position { scroll(to: position) } else { scroll(toY: 0) }
            notePosition()
        }
    }

    final func setItems(_ new: [PhoneItem]) {
        items = new
        reload()
    }

    private func select(_ contents: FolderContents) {
        setSelectedRows(IndexSet(contents.selection.compactMap { contents.rows[$0] }))
    }

    // MARK: Scrolling

    @objc private func scrolled() {
        // Resizing can scroll too.
        guard !isUpdating, scrollView.contentView.frame.size == size else { return }
        // The user knows better where to go.
        contents?.pendingPosition = nil
        notePosition()
    }

    @objc private func resized() {
        let new = scrollView.contentView.frame.size
        guard new != size else { return }
        let hasNewWidth = new.width != size.width
        size = new
        let wasUpdating = isUpdating
        isUpdating = true
        defer { isUpdating = wasUpdating }
        if hasNewWidth, new.width > 0 { fitToWidth() }
        // New items can make the scroll bar appear. `show` then finds the position itself.
        guard !wasUpdating else { return }
        if contents?.pendingPosition != nil {
            applyPendingPosition()
        } else if let position = contents?.position {
            // Icons move to other rows. The position isn't noted again, so that it can't drift
            // away while the user drags the edge of the window.
            scroll(to: position)
        }
    }

    private func notePosition() {
        guard let contents, !items.isEmpty, contents.pendingPosition == nil, size.height > 0 else { return }
        contents.position = currentPosition
    }

    /// Goes there as soon as the item is read and the view has a size.
    private func applyPendingPosition() {
        guard let contents, let pending = contents.pendingPosition,
              size.height > 0, scroll(to: pending)
        else { return }
        contents.pendingPosition = nil
        notePosition()
    }

    /// The part of the document that can be seen. The titles of the columns cover the rest.
    private var visible: NSRect {
        let clip = scrollView.contentView
        var rect = clip.bounds
        rect.origin.y += clip.contentInsets.top
        rect.size.height -= clip.contentInsets.top + clip.contentInsets.bottom
        return rect
    }

    /// `nil` at the very top: new items should then appear in sight.
    private var currentPosition: FolderContents.ScrollPosition? {
        let visible = visible
        guard visible.minY > 0.5, let row = firstRow(in: visible), items.indices.contains(row),
              let frame = frame(ofRow: row)
        else { return nil }
        return .top(items[row].id, offset: visible.minY - frame.minY)
    }

    /// Returns `false` if the item isn't there.
    @discardableResult
    private func scroll(to position: FolderContents.ScrollPosition) -> Bool {
        // The views find out about their new height only when they are laid out.
        scrollView.documentView?.layoutSubtreeIfNeeded()
        switch position {
        case .top(let id, let offset):
            guard let frame = contents?.rows[id].flatMap(frame(ofRow:)) else { return false }
            scroll(toY: frame.minY + offset)
        case .visible(let id):
            guard let frame = contents?.rows[id].flatMap(frame(ofRow:)) else { return false }
            let visible = visible
            if frame.minY < visible.minY || frame.maxY > visible.maxY {
                scroll(toY: frame.midY - visible.height / 2)
            }
        }
        return true
    }

    /// Puts this height of the document at the top.
    private func scroll(toY y: CGFloat) {
        scrollView.documentView?.layoutSubtreeIfNeeded()
        let clip = scrollView.contentView
        var bounds = clip.bounds
        bounds.origin.y = y - clip.contentInsets.top
        clip.scroll(to: clip.constrainBoundsRect(bounds).origin)
        scrollView.reflectScrolledClipView(clip)
    }
}
