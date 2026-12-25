// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// One file in the icon view: an icon above a name of up to two lines.
final class FileGridItem: NSCollectionViewItem {
    static let identifier = NSUserInterfaceItemIdentifier("file")
    /// Grows with the text.
    static let size: NSSize = {
        let font = NSFont.preferredFont(forTextStyle: .callout)
        let line = ceil(font.ascender - font.descender + font.leading)
        return NSSize(width: max(128, line * 8), height: iconSize + 2 * line + 28)
    }()
    private static let iconSize: CGFloat = 64

    private let icon = NSImageView()
    private let iconBackground = RoundedView()
    private let label = NSTextField(wrappingLabelWithString: "")
    private let labelBackground = RoundedView()

    override func loadView() {
        let view = PressableView(frame: NSRect(origin: .zero, size: Self.size))
        view.press = { [weak self] in
            guard let self, let grid = collectionView as? FileGridView, let row = grid.indexPath(for: self)?.item else { return false }
            grid.openItem?(row)
            return true
        }
        self.view = view
        label.alignment = .center
        label.font = .preferredFont(forTextStyle: .callout)
        label.maximumNumberOfLines = 2
        label.lineBreakMode = .byWordWrapping
        label.preferredMaxLayoutWidth = Self.size.width - 6
        label.cell?.truncatesLastVisibleLine = true
        label.isSelectable = false
        label.allowsExpansionToolTips = true
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        icon.imageScaling = .scaleProportionallyUpOrDown
        for part in [iconBackground, icon, labelBackground, label] {
            part.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(part)
        }
        NSLayoutConstraint.activate([
            iconBackground.topAnchor.constraint(equalTo: view.topAnchor, constant: 4),
            iconBackground.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            iconBackground.widthAnchor.constraint(equalToConstant: Self.iconSize + 12),
            iconBackground.heightAnchor.constraint(equalToConstant: Self.iconSize + 12),
            icon.centerXAnchor.constraint(equalTo: iconBackground.centerXAnchor),
            icon.centerYAnchor.constraint(equalTo: iconBackground.centerYAnchor),
            icon.widthAnchor.constraint(equalToConstant: Self.iconSize),
            icon.heightAnchor.constraint(equalToConstant: Self.iconSize),
            label.topAnchor.constraint(equalTo: iconBackground.bottomAnchor, constant: 4),
            label.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            label.widthAnchor.constraint(lessThanOrEqualTo: view.widthAnchor, constant: -6),
            label.bottomAnchor.constraint(lessThanOrEqualTo: view.bottomAnchor),
            labelBackground.topAnchor.constraint(equalTo: label.topAnchor, constant: -1),
            labelBackground.bottomAnchor.constraint(equalTo: label.bottomAnchor, constant: 1),
            labelBackground.leadingAnchor.constraint(equalTo: label.leadingAnchor, constant: -3),
            labelBackground.trailingAnchor.constraint(equalTo: label.trailingAnchor, constant: 3),
        ])
        // One thing for VoiceOver, not an icon and a text.
        icon.setAccessibilityElement(false)
        label.setAccessibilityElement(false)
        view.setAccessibilityElement(true)
        view.setAccessibilityRole(.staticText)
    }

    func show(_ item: FileItem) {
        icon.image = FileIcons.icon(for: item)
        label.stringValue = item.shownName
        icon.alphaValue = FileListController.opacity(item)
        label.alphaValue = icon.alphaValue
        view.setAccessibilityLabel(item.shownName)
        view.setAccessibilityValue(item.kind.name)
        updateSelection()
    }

    override var isSelected: Bool { didSet { updateSelection() } }
    override var highlightState: NSCollectionViewItem.HighlightState { didSet { updateSelection() } }

    func updateSelection() {
        let isShown = highlightState == .forSelection || highlightState == .asDropTarget || (isSelected && highlightState != .forDeselection)
        let isFocused = (collectionView as? FileGridView)?.isFocused ?? false
        iconBackground.color = isShown ? .quaternaryLabelColor : nil
        labelBackground.color = !isShown ? nil : isFocused ? .selectedContentBackgroundColor : .unemphasizedSelectedContentBackgroundColor
        view.setAccessibilitySelected(isSelected)
        label.textColor = isShown && isFocused ? .alternateSelectedControlTextColor : .labelColor
    }
}

/// VoiceOver opens an item with the keys that press a button.
private final class PressableView: NSView {
    var press: () -> Bool = { false }

    override func accessibilityPerformPress() -> Bool { press() }
}

/// Draws its colour itself, so that it follows dark mode and increased contrast.
private final class RoundedView: NSView {
    var color: NSColor? { didSet { if color != oldValue { needsDisplay = true } } }

    override func draw(_: NSRect) {
        guard let color else { return }
        color.setFill()
        NSBezierPath(roundedRect: bounds, xRadius: 5, yRadius: 5).fill()
    }
}
