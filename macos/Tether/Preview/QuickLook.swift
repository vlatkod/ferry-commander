// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Quartz
import SwiftUI

/// Shows the selected files in the real Quick Look panel (SCR-11).
///
/// The panel asks the view with the keyboard who fills it. Lists pass that on to here, see
/// `ListFocus`.
@MainActor
final class QuickLook: NSObject {
    /// One file in the panel.
    private final class Item: NSObject, QLPreviewItem {
        /// Until there is one, the panel says that it is loading.
        nonisolated(unsafe) var previewItemURL: URL?
        let previewItemTitle: String?

        init(_ url: URL?, _ title: String) {
            previewItemURL = url
            previewItemTitle = title
        }
    }

    /// Only one of a phone is loaded at a time, the one in the panel.
    private let preview: FilePreview
    private let contents: @MainActor () -> FolderContents?
    /// The list with the keyboard. Arrow keys in the panel go there.
    private let list: @MainActor () -> NSView?
    private let announce: @MainActor (String) -> Void

    private var files: [FileItem] = []
    private var shown: [Item] = []
    private weak var panel: QLPreviewPanel?
    /// Pictures with a text, for files that can't be shown. Only as long as the panel is open.
    private var cards: URL?
    /// Tells which file the preview was last asked for.
    private var watching = 0

    init(
        core: any PhoneCore, contents: @escaping @MainActor () -> FolderContents?,
        list: @escaping @MainActor () -> NSView?, announce: @escaping @MainActor (String) -> Void
    ) {
        preview = FilePreview(core: core)
        self.contents = contents
        self.list = list
        self.announce = announce
    }

    var canShow: Bool { contents()?.selectedItems.isEmpty == false }

    /// Opens or closes the panel. Returns `false` if there is nothing to show.
    @discardableResult
    func toggle() -> Bool {
        if QLPreviewPanel.sharedPreviewPanelExists(), let panel = QLPreviewPanel.shared(), panel.isVisible {
            panel.orderOut(nil)
            return true
        }
        guard canShow, let panel = QLPreviewPanel.shared() else { return false }
        // The panel looks for whoever fills it, beginning at the list.
        panel.updateController()
        panel.makeKeyAndOrderFront(nil)
        return true
    }

    // MARK: Filling the panel

    func begin(_ panel: QLPreviewPanel) {
        self.panel = panel
        panel.dataSource = self
        panel.delegate = self
        update()
    }

    func end(_ panel: QLPreviewPanel) {
        if panel.dataSource === self { panel.dataSource = nil }
        if panel.delegate === self { panel.delegate = nil }
        self.panel = nil
        watching += 1
        files = []
        shown = []
        preview.clear()
        if let cards { try? FileManager.default.removeItem(at: cards) }
        cards = nil
    }

    /// Something else is selected, or the folder was read again.
    func selectionChanged() {
        guard panel != nil else { return }
        update()
    }

    /// The items in the panel. Not private, for tests.
    var urls: [URL?] { shown.map(\.previewItemURL) }

    /// Not private, for tests, which open no panel.
    func update() {
        guard let contents = contents() else { return }
        let new = contents.selectedItems
        // The panel stays as it is while nothing is selected, like in the Finder.
        guard !new.isEmpty, !Self.isSame(new, files) else { return }
        files = new
        shown = new.map { Item(contents.file($0), $0.shownName) }
        preview.clear()
        panel?.reloadData()
        panel?.currentPreviewItemIndex = 0
        load()
    }

    private static func isSame(_ one: [FileItem], _ other: [FileItem]) -> Bool {
        one.count == other.count && zip(one, other).allSatisfy { $0.id == $1.id && $0.entry == $1.entry }
    }

    /// Loads the file in the panel, if it is on a phone.
    private func load(_ index: Int = 0) {
        guard files.indices.contains(index), shown[index].previewItemURL == nil, let contents = contents() else { return }
        watching += 1
        let item = files[index]
        if item.isFolder {
            showCard(item, "", at: index)
            return
        }
        preview.show(item, in: contents)
        follow(item, index, watching)
    }

    private func follow(_ item: FileItem, _ index: Int, _ number: Int) {
        guard number == watching else { return }
        let stage = withObservationTracking { preview.stage } onChange: { [weak self] in
            Task { @MainActor in self?.follow(item, index, number) }
        }
        guard stage.isOver else { return }
        if let file = preview.file {
            shown[index].previewItemURL = file.url
            refresh(index)
        } else {
            showCard(item, PreviewWording.text(stage, canLoad: false) ?? PreviewWording.text(.nothing, canLoad: false), at: index)
        }
    }

    private func refresh(_ index: Int) {
        if panel?.currentPreviewItemIndex == index { panel?.refreshCurrentPreviewItem() }
    }

    /// The panel can only show files, and would say “loading” forever.
    private func showCard(_ item: FileItem, _ text: String, at index: Int) {
        let card = QuickLookCard(
            picture: preview.picture.map { NSImage(cgImage: $0, size: .zero) }, icon: FileIcons.icon(for: item),
            name: item.shownName, text: text
        )
        let renderer = ImageRenderer(content: card)
        renderer.scale = 2
        if !text.isEmpty { announce(text) }
        guard let image = renderer.cgImage else { return }
        do {
            let folder = try cards ?? FileManager.default.url(
                for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: .temporaryDirectory, create: true
            )
            cards = folder
            let url = folder.appending(path: "\(UUID().uuidString).png")
            try NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
            shown[index].previewItemURL = url
            refresh(index)
        } catch {
            // The panel goes on saying that it is loading, but the text was spoken, and the
            // inspector has it too.
        }
    }
}

extension QuickLook: @preconcurrency QLPreviewPanelDataSource, @preconcurrency QLPreviewPanelDelegate {
    func numberOfPreviewItems(in _: QLPreviewPanel!) -> Int { shown.count }

    func previewPanel(_: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        guard shown.indices.contains(index) else { return nil }
        // With several files, the panel asks for the one that it goes to.
        if index == panel?.currentPreviewItemIndex, shown[index].previewItemURL == nil, preview.item?.id != files[index].id {
            Task { @MainActor [weak self] in self?.load(index) }
        }
        return shown[index]
    }

    /// The arrow keys go through the folder, if only one file is selected. Otherwise the panel
    /// goes through those.
    func previewPanel(_: QLPreviewPanel!, handle event: NSEvent!) -> Bool {
        guard event.type == .keyDown, let list = list() else { return false }
        switch event.specialKey {
        case .upArrow, .downArrow:
            break
        case .leftArrow, .rightArrow:
            // The table has no use for them.
            guard list is NSCollectionView else { return false }
        default:
            return false
        }
        guard files.count == 1, event.modifierFlags.isDisjoint(with: [.command, .option, .control, .shift]) else { return false }
        list.keyDown(with: event)
        return true
    }
}

/// What Quick Look shows for a file on a phone that it can't open.
private struct QuickLookCard: View {
    let picture: NSImage?
    let icon: NSImage
    let name: String
    let text: String

    var body: some View {
        VStack(spacing: 16) {
            Image(nsImage: picture ?? icon)
                .resizable()
                .scaledToFit()
                .frame(maxWidth: 480, maxHeight: picture == nil ? 128 : 320)
            Text(verbatim: name).font(.title2.weight(.semibold)).lineLimit(2)
            if !text.isEmpty {
                Text(verbatim: text).font(.title3).foregroundStyle(.secondary)
            }
        }
        .multilineTextAlignment(.center)
        .padding(32)
        .frame(width: 640, height: 480)
        // The same in the dark, because the panel shows it like a photo.
        .background(.white)
        .environment(\.colorScheme, .light)
    }
}
