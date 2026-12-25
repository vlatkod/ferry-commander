// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// One field of a row in the list view.
final class FileCell: NSTableCellView {
    private let label = NSTextField(labelWithString: "")
    private let isNumber: Bool

    init(_ column: FileTable.Column) {
        isNumber = column == .size
        super.init(frame: .zero)
        identifier = column.identifier
        label.lineBreakMode = column == .name ? .byTruncatingMiddle : .byTruncatingTail
        // One line is all there is, whatever the name holds.
        label.usesSingleLineMode = true
        label.cell?.truncatesLastVisibleLine = true
        // Shows a name in full when the pointer rests on it.
        label.allowsExpansionToolTips = true
        label.font = column == .size
            ? .monospacedDigitSystemFont(ofSize: NSFont.preferredFont(forTextStyle: .body).pointSize, weight: .regular)
            : .preferredFont(forTextStyle: .body)
        label.textColor = column == .name ? .labelColor : .secondaryLabelColor
        addSubview(label)
        textField = label

        if column == .name {
            let icon = NSImageView()
            // The name and the kind say it already.
            icon.setAccessibilityElement(false)
            addSubview(icon)
            imageView = icon
        }
    }

    /// Without Auto Layout, which takes most of the time while a list scrolls.
    override func layout() {
        super.layout()
        var start = 0.0
        if let imageView {
            let size = 18.0
            imageView.frame = mirrored(NSRect(x: 0, y: (bounds.height - size) / 2, width: size, height: size))
            start = size + 6
        }
        let height = min(bounds.height, ceil(label.intrinsicContentSize.height))
        label.frame = mirrored(NSRect(
            x: start, y: ((bounds.height - height) / 2).rounded(), width: max(0, bounds.width - start), height: height
        ))
    }

    private func mirrored(_ frame: NSRect) -> NSRect {
        guard userInterfaceLayoutDirection == .rightToLeft else { return frame }
        return NSRect(x: bounds.width - frame.maxX, y: frame.minY, width: frame.width, height: frame.height)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) {
        fatalError("not used")
    }

    func show(_ text: String, icon: NSImage? = nil) {
        // The letters of the text itself must not decide on which side it stands.
        label.alignment = isNumber ? trailingAlignment : leadingAlignment
        label.stringValue = text
        imageView?.image = icon
    }
}
