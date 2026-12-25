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
    @MainActor
    private final class Item: NSObject, QLPreviewItem {
        let file: FileItem
        /// Keeps the file and the access to it. Until there is one, the panel says that it is
        /// loading.
        var source: FilePreview.Source? { didSet { previewItemURL = source?.url } }
        nonisolated(unsafe) var previewItemURL: URL?
        let previewItemTitle: String?

        init(_ file: FileItem, _ source: FilePreview.Source?) {
            self.file = file
            self.source = source
            previewItemURL = source?.url
            previewItemTitle = file.shownName
        }
    }

    /// Only one of a phone is loaded at a time, the one in the panel.
    private let preview: FilePreview
    private let contents: @MainActor () -> FolderContents?
    /// The list with the keyboard. Arrow keys in the panel go there.
    private let list: @MainActor () -> NSView?
    private let announce: @MainActor (String) -> Void

    private var files: [FileItem] = []
    /// The folder of the files. Another one can be active while they are still shown.
    private var origin: FolderContents?
    private var revision = 0
    /// Made when the panel asks for them, because thousands can be selected.
    private var items: [Int: Item] = [:]
    /// Loaded from a phone, the last one at the end. Older ones are let go, so that the cache
    /// can't grow without limit.
    private var loaded: [Item] = []
    private static let mostLoaded = 8

    private weak var panel: QLPreviewPanel?
    private var moves: NSKeyValueObservation?
    /// Pictures with a text, for files that can't be shown. Only as long as the panel is open.
    private var cards: URL?
    /// Tells which file the preview was last asked for.
    private var watching = 0
    /// Tells which opening of the panel it is.
    private var opening = 0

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
        // The panel looks for whoever fills it, beginning at the view with the keyboard.
        panel.updateController()
        panel.makeKeyAndOrderFront(nil)
        return true
    }

    /// Another view has the keyboard. The panel only looks for who fills it when the window
    /// changes.
    static func focusChanged() {
        guard QLPreviewPanel.sharedPreviewPanelExists(), let panel = QLPreviewPanel.shared(), panel.isVisible else { return }
        panel.updateController()
    }

    // MARK: Filling the panel

    func begin(_ panel: QLPreviewPanel) {
        self.panel = panel
        panel.dataSource = self
        panel.delegate = self
        // With several files, the panel goes from one to the next by itself.
        moves = panel.observe(\.currentPreviewItemIndex) { [weak self] _, _ in
            Task { @MainActor in self?.load() }
        }
        opening += 1
        followSelection(opening)
    }

    func end(_ panel: QLPreviewPanel) {
        if panel.dataSource === self { panel.dataSource = nil }
        if panel.delegate === self { panel.delegate = nil }
        moves = nil
        self.panel = nil
        opening += 1
        watching += 1
        files = []
        items = [:]
        loaded = []
        origin = nil
        preview.clear()
        if let cards { try? FileManager.default.removeItem(at: cards) }
        cards = nil
    }

    /// Updates the panel each time that something else is selected or the folder was read again.
    private func followSelection(_ number: Int) {
        guard number == opening else { return }
        withObservationTracking { update() } onChange: { [weak self] in
            Task { @MainActor in self?.followSelection(number) }
        }
    }

    /// The items in the panel. Not private, for tests.
    var urls: [URL?] { files.indices.map { item(at: $0)?.previewItemURL } }

    /// Not private, for tests, which open no panel.
    func update() {
        guard let contents = contents() else { return }
        let new = contents.selectedItems
        let revision = contents.timesForgotten
        // The panel stays as it is while nothing is selected, like in the Finder. A folder on
        // the Mac that the user comes back to can't be opened before it is read again.
        guard !new.isEmpty, contents.folder != nil || contents.location != nil else { return }
        guard contents !== origin || revision != self.revision || !Self.isSame(new, files) else { return }
        watching += 1
        let current = files.indices.contains(index) ? files[index].id : nil
        origin = contents
        self.revision = revision
        files = new
        items = [:]
        loaded = []
        preview.clear()
        panel?.reloadData()
        panel?.currentPreviewItemIndex = new.firstIndex { $0.id == current } ?? 0
        load()
    }

    private static func isSame(_ one: [FileItem], _ other: [FileItem]) -> Bool {
        one.count == other.count && zip(one, other).allSatisfy { $0.id == $1.id && $0.entry == $1.entry }
    }

    private var index: Int { panel?.currentPreviewItemIndex ?? 0 }

    private func item(at index: Int) -> Item? {
        guard files.indices.contains(index), let origin else { return nil }
        if let item = items[index] { return item }
        let item = Item(files[index], FilePreview.Source(onMac: files[index], in: origin))
        items[index] = item
        return item
    }

    /// Loads the file in the panel, if it is on a phone.
    private func load() {
        guard let origin, let item = item(at: index), item.source == nil else { return }
        watching += 1
        if item.file.isFolder {
            showCard(item, "")
            return
        }
        preview.show(item.file, in: origin)
        follow(item, watching)
    }

    private func follow(_ item: Item, _ number: Int) {
        guard number == watching else { return }
        let stage = withObservationTracking { preview.stage } onChange: { [weak self] in
            Task { @MainActor in self?.follow(item, number) }
        }
        guard stage.isOver else { return }
        if let file = preview.file {
            show(item, file)
            loaded.append(item)
            if loaded.count > Self.mostLoaded { loaded.removeFirst().source = nil }
        } else if stage == .ready {
            // macOS can't open it, but there is a picture.
            showCard(item, VideoPlayer.canPlay(item.file) ? VideoText.howToPlay : "")
        } else {
            showCard(item, PreviewWording.text(stage, canLoad: false) ?? PreviewWording.text(.nothing, canLoad: false))
        }
    }

    private func show(_ item: Item, _ source: FilePreview.Source) {
        item.source = source
        if panel?.currentPreviewItem === item { panel?.refreshCurrentPreviewItem() }
    }

    /// The panel can only show files, and would say “loading” forever.
    private func showCard(_ item: Item, _ text: String) {
        let card = QuickLookCard(
            picture: preview.picture.map { NSImage(cgImage: $0, size: .zero) }, icon: FileIcons.icon(for: item.file),
            name: item.file.shownName, text: text
        )
        let renderer = ImageRenderer(content: card)
        renderer.scale = 2
        if !text.isEmpty { announce(text) }
        guard let image = renderer.cgImage else { return }
        do {
            // If the app quits, the next start removes it.
            let folder = cards ?? URL(filePath: "\(CopyStarter.passage)/\(UUID().uuidString)", directoryHint: .isDirectory)
            cards = folder
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let url = folder.appending(path: "\(UUID().uuidString).png")
            try NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
            show(item, FilePreview.Source(url: url))
        } catch {
            // The panel goes on saying that it is loading, but the text was spoken, and the
            // inspector has it too.
        }
    }
}

extension QuickLook: @preconcurrency QLPreviewPanelDataSource, @preconcurrency QLPreviewPanelDelegate {
    func numberOfPreviewItems(in _: QLPreviewPanel!) -> Int { files.count }

    func previewPanel(_: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        item(at: index)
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
