// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Rows of equal items, from the right in right-to-left languages. The layouts of AppKit
/// always start on the left.
final class FileGridLayout: NSCollectionViewLayout {
    private let itemSize: NSSize
    private let spacing = 8.0
    private let margin = NSSize(width: 8, height: 12)

    private var count = 0
    private var width: CGFloat = 0
    private var columns = 1
    private var isRightToLeft = false

    init(itemSize: NSSize) {
        self.itemSize = itemSize
        super.init()
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) {
        fatalError("not used")
    }

    override func prepare() {
        super.prepare()
        guard let collectionView else { return }
        count = collectionView.numberOfSections > 0 ? collectionView.numberOfItems(inSection: 0) : 0
        width = collectionView.enclosingScrollView?.contentView.bounds.width ?? collectionView.bounds.width
        columns = max(1, Int((width - 2 * margin.width + spacing) / (itemSize.width + spacing)))
        isRightToLeft = collectionView.userInterfaceLayoutDirection == .rightToLeft
    }

    override var collectionViewContentSize: NSSize {
        let rows = (count + columns - 1) / columns
        let height = 2 * margin.height + Double(rows) * rowHeight - (rows > 0 ? spacing : 0)
        return NSSize(width: width, height: height)
    }

    override func layoutAttributesForItem(at path: IndexPath) -> NSCollectionViewLayoutAttributes? {
        guard path.item < count else { return nil }
        let attributes = NSCollectionViewLayoutAttributes(forItemWith: path)
        attributes.frame = frame(path.item)
        return attributes
    }

    override func layoutAttributesForElements(in rect: NSRect) -> [NSCollectionViewLayoutAttributes] {
        let first = max(0, Int((rect.minY - margin.height) / rowHeight)) * columns
        let end = min(count, (max(0, Int((rect.maxY - margin.height) / rowHeight)) + 1) * columns)
        guard first < end else { return [] }
        return (first..<end)
            .compactMap { layoutAttributesForItem(at: IndexPath(item: $0, section: 0)) }
            .filter { $0.frame.intersects(rect) }
    }

    override func shouldInvalidateLayout(forBoundsChange new: NSRect) -> Bool {
        new.width != width
    }

    private var rowHeight: Double { itemSize.height + spacing }

    private func frame(_ index: Int) -> NSRect {
        // The space that is left goes between the columns.
        let free = width - 2 * margin.width - itemSize.width
        let step = columns > 1 ? max(itemSize.width, free / Double(columns - 1)) : 0
        let x = (margin.width + Double(index % columns) * step).rounded()
        return NSRect(
            x: isRightToLeft ? width - x - itemSize.width : x,
            y: margin.height + Double(index / columns) * rowHeight,
            width: itemSize.width, height: itemSize.height
        )
    }
}
