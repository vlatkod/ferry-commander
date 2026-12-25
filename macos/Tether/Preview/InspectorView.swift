// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Tells what is selected (SCR-10).
struct InspectorView: View {
    let browser: BrowserModel
    let preview: FilePreview

    static let narrowest: CGFloat = 240

    /// What the preview has to follow.
    private struct Shown: Equatable {
        let ids: [ItemID]
        let entries: [FolderEntry]
        let revision: Int
        /// A folder on the Mac can only be used once it was read.
        let isOpen: Bool
        let isVisible: Bool
    }

    private var items: [FileItem] { browser.pane.contents?.selectedItems ?? [] }

    private var shown: Shown {
        // Comparing thousands of names each time would be slow, and only one has a preview.
        let few = items.count == 1 ? items : []
        let contents = browser.pane.contents
        return Shown(
            ids: few.map(\.id), entries: few.map(\.entry), revision: contents?.timesForgotten ?? 0,
            isOpen: contents?.location != nil, isVisible: browser.preferences.showsInspector
        )
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if items.count == 1, let item = items.first {
                    single(item)
                } else if items.count > 1 {
                    several
                } else {
                    Text("Select a file to see its details.", bundle: #bundle, comment: "In the inspector, while nothing is selected.")
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, minHeight: 160)
                        .multilineTextAlignment(.center)
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(PreviewText.inspector)
        .onChange(of: shown, initial: true) { browser.updatePreview() }
        .onDisappear { browser.inspectorClosed() }
    }

    @ViewBuilder
    private func single(_ item: FileItem) -> some View {
        if let folder = browser.pane.contents?.folder, item.kind.type.conforms(to: .movie) {
            if VideoPlayer.canPlay(item) {
                InspectorVideo(browser: browser, item: item, folder: folder) {
                    PreviewStage(preview: preview, item: item, isVideo: true)
                }
            } else {
                PreviewStage(preview: preview, item: item, isVideo: true)
                Text(verbatim: VideoText.unsupported)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                CopyVideoButton(browser: browser, item: item, folder: folder)
            }
        } else {
            PreviewStage(preview: preview, item: item)
        }
        Text(verbatim: item.shownName)
            .font(.headline)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
        DetailRows(
            title: Text("General", bundle: #bundle, comment: "Heading in Settings, and in the inspector above the kind, size and date of a file."),
            rows: PreviewWording.general(item, place: browser.pane.pathNames.map { "\u{2068}\($0)\u{2069}" }.joined(separator: " › "))
        )
        let media = PreviewWording.media(browser.video.isShown(item) ? browser.video.details : preview.details)
        if !media.isEmpty, preview.item?.id == item.id {
            DetailRows(
                title: Text("Media", bundle: #bundle, comment: "Heading in the inspector above details of a photo or video, such as the camera."),
                rows: media
            )
        }
    }

    @ViewBuilder
    private var several: some View {
        Image(systemName: "doc.on.doc")
            .font(.system(size: 48, weight: .light))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, minHeight: 120)
            .accessibilityHidden(true)
        VStack(alignment: .leading, spacing: 4) {
            Text(verbatim: PreviewWording.title(count: items.count)).font(.headline)
            Text(verbatim: PreviewWording.size(items)).foregroundStyle(.secondary)
        }
        DetailRows(
            title: Text("Kinds", bundle: #bundle, comment: "Heading in the inspector above how many of the selected files are of which kind."),
            rows: PreviewWording.kinds(items)
        )
    }
}

/// The picture, and what there is to say about it.
private struct PreviewStage: View {
    let preview: FilePreview
    let item: FileItem
    /// A video can be fine without a picture.
    var isVideo = false

    /// The view is a moment ahead of the preview when the selection changes.
    private var isCurrent: Bool { preview.item?.id == item.id }

    var body: some View {
        VStack(spacing: 8) {
            ZStack {
                if isCurrent, let picture = preview.picture {
                    Image(decorative: picture, scale: 1)
                        .resizable()
                        .scaledToFit()
                        .clipShape(.rect(cornerRadius: 6))
                } else {
                    Image(nsImage: FileIcons.icon(for: item))
                        .resizable()
                        .scaledToFit()
                        .frame(width: 96, height: 96)
                }
                if isCurrent, case .loading = preview.stage {
                    ProgressView()
                        .controlSize(.small)
                        .padding(8)
                        .background(.regularMaterial, in: .circle)
                }
            }
            .frame(maxWidth: .infinity, minHeight: 168, maxHeight: 280)
            .accessibilityHidden(true)
            if isCurrent, !(isVideo && preview.stage == .unavailable(.nothing)),
               let text = PreviewWording.text(preview.stage, canLoad: preview.canLoadFile) {
                Text(verbatim: text)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if isCurrent, preview.canLoadFile {
                Button(action: preview.loadFile) {
                    Text("Load Preview", bundle: #bundle, comment: "Button in the inspector that loads a large file from the phone to show it.")
                }
            } else if isCurrent, preview.canTryAgain {
                Button(action: preview.tryAgain) { TryAgainLabel() }
            }
        }
        .frame(maxWidth: .infinity)
    }
}

private struct DetailRows: View {
    let title: Text
    let rows: [PreviewWording.Row]

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            title
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            ForEach(rows) { row in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(verbatim: row.name).foregroundStyle(.secondary)
                    Spacer(minLength: 8)
                    Text(verbatim: row.value)
                        .multilineTextAlignment(.trailing)
                        .textSelection(.enabled)
                }
                .font(.callout)
                .accessibilityElement(children: .combine)
            }
        }
    }
}

@MainActor
enum PreviewText {
    static var inspector: Text { Text("Inspector", bundle: #bundle, comment: "Name of the part of the window with details about the selected file, and button that shows it.") }
    static var quickLook: Text { Text("Quick Look", bundle: #bundle, comment: "Command that shows the selected file in a panel, as in the Finder.") }
}
