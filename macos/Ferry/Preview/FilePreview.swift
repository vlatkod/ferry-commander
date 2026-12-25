// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import CoreGraphics
import Foundation
import Observation
import UniformTypeIdentifiers

/// The preview of one file, for the inspector or for Quick Look. Showing another file ends
/// what was going on for the one before (PRE-1).
@MainActor
@Observable
final class FilePreview {
    enum Stage: Equatable {
        /// There is no file, or it is a folder.
        case nothing
        /// Something better may come. `waitsForCopy` if the phone can't answer now.
        case loading(waitsForCopy: Bool)
        case ready
        case unavailable(PreviewLack)
        /// With the reason.
        case failed(String)

        var isOver: Bool { if case .loading = self { false } else { true } }
    }

    /// A file that can be opened as long as this exists.
    struct Source: Sendable {
        let url: URL
        /// The access to the folder on the Mac, or the copy in the cache.
        private let keeper: (any Sendable)?

        init(url: URL, keeper: (any Sendable)? = nil) {
            self.url = url
            self.keeper = keeper
        }

        /// `nil` if it is on a phone, or if the folder isn't open.
        @MainActor
        init?(onMac item: FileItem, in contents: FolderContents) {
            guard let location = contents.location, let url = contents.file(item) else { return nil }
            self.init(url: url, keeper: location)
        }
    }

    private(set) var item: FileItem?
    private(set) var stage = Stage.nothing {
        didSet {
            guard isAsked, stage.isOver else { return }
            isAsked = false
            switch stage {
            case .failed, .unavailable:
                if let text = PreviewWording.text(stage, canLoad: false) { announce(text) }
            case .nothing, .loading, .ready: break
            }
        }
    }
    /// The user has asked for this file, so VoiceOver says if it fails.
    @ObservationIgnored private var isAsked = false
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    /// The best one so far, also if a better one failed.
    private(set) var picture: CGImage?
    private(set) var details = MediaDetails()
    /// The whole file, if it is on the Mac or was loaded.
    private(set) var file: Source?

    @ObservationIgnored private let core: any PhoneCore
    /// Holding an arrow key goes through many files. The phone is only asked about the last.
    @ObservationIgnored private let patience: Duration
    @ObservationIgnored private var wanted = PreviewWanted.best
    @ObservationIgnored private var place: Place?
    @ObservationIgnored private var work: Task<Void, Never>?
    /// Where the file is from, and how often that was forgotten.
    @ObservationIgnored private weak var origin: FolderContents?
    @ObservationIgnored private var revision = 0

    private enum Place {
        case phone(PhoneFolder)
        case mac(Source)
    }

    init(core: any PhoneCore, patience: Duration = .milliseconds(150), announce: @escaping @MainActor (String) -> Void = { _ in }) {
        self.announce = announce
        self.core = core
        self.patience = patience
    }

    deinit { work?.cancel() }

    /// Shows a file of a folder. Nothing happens if it is shown already.
    func show(_ item: FileItem, in contents: FolderContents) {
        if let shown = self.item, shown.id == item.id, shown.entry == item.entry, stage != .nothing,
           origin === contents, revision == contents.timesForgotten { return }
        clear()
        origin = contents
        revision = contents.timesForgotten
        self.item = item
        guard !item.isFolder else { return }
        if let folder = contents.folder {
            place = .phone(folder)
        } else if let source = Source(onMac: item, in: contents) {
            place = .mac(source)
        } else {
            return
        }
        // Videos on a phone have a player of their own.
        let isPlayed = contents.folder != nil && VideoPlayer.canPlay(item)
        begin(isPlayed ? .thumbnail : Self.wanted(for: item.kind.type))
    }

    func clear() {
        work?.cancel()
        work = nil
        place = nil
        item = nil
        stage = .nothing
        picture = nil
        details = MediaDetails()
        file = nil
    }

    /// The user wants the whole file, whatever its size.
    var canLoadFile: Bool {
        if case .unavailable(.tooLarge) = stage, wanted == .best { true } else { false }
    }

    func loadFile() {
        guard canLoadFile else { return }
        isAsked = true
        begin(.file)
    }

    var canTryAgain: Bool { if case .failed = stage { true } else { false } }

    func tryAgain() {
        guard canTryAgain else { return }
        isAsked = true
        begin(wanted)
    }

    private func begin(_ wanted: PreviewWanted) {
        guard let place, let item else { return }
        self.wanted = wanted
        stage = .loading(waitsForCopy: false)
        work?.cancel()
        work = Task { [weak self, core, patience] in
            do {
                try await Task.sleep(for: patience)
                switch place {
                case .mac(let source):
                    await self?.load(source, item)
                case .phone(let folder):
                    try await core.preview(of: item.entry, in: folder, wanted: wanted) { [weak self] in
                        await self?.receive($0, item)
                    }
                    // It ended without a last word, because the app quits.
                    try Task.checkCancellation()
                    if self?.stage.isOver == false { self?.stage = .failed(PreviewWording.text(DeviceError.Disconnected)) }
                }
            } catch {
                guard !Task.isCancelled else { return }
                self?.stage = .failed(PreviewWording.text(error))
            }
        }
    }

    private func load(_ source: Source, _ item: FileItem) async {
        file = source
        let picture = await PreviewDecoder.picture(of: source.url)
        guard !Task.isCancelled else { return }
        self.picture = picture
        stage = picture == nil ? .unavailable(.nothing) : .ready
        let details = await PreviewDecoder.detailsInTurn(of: source.url, item.kind.type)
        guard !Task.isCancelled else { return }
        self.details.add(details)
    }

    private func loadCopy(_ source: Source, _ item: FileItem) async {
        let picture = await PreviewDecoder.picture(of: source.url)
        guard !Task.isCancelled else { return }
        self.picture = picture ?? self.picture
        let details = await PreviewDecoder.details(of: source.url, item.kind.type)
        guard !Task.isCancelled else { return }
        self.details.add(details)
    }

    private func receive(_ snapshot: PreviewSnapshot, _ item: FileItem) async {
        switch snapshot.preview {
        case .thumbnail(let bytes):
            let picture = await PreviewDecoder.picture(from: bytes, isWhole: true)
            guard !Task.isCancelled else { return }
            self.picture = picture ?? self.picture
        case .start(let bytes, let isWhole):
            let picture = await PreviewDecoder.picture(from: bytes, isWhole: isWhole)
            let details = await PreviewDecoder.details(in: bytes)
            guard !Task.isCancelled else { return }
            self.picture = picture ?? self.picture
            self.details.add(details)
        case .file(let copy):
            if let path = copy.path(), file == nil {
                let source = Source(url: URL(filePath: path, directoryHint: .notDirectory), keeper: copy)
                await loadCopy(source, item)
                guard !Task.isCancelled else { return }
                file = source
            }
        case nil:
            break
        }
        guard !Task.isCancelled else { return }
        stage = switch snapshot.state {
        case .loading(let waitsForCopy): .loading(waitsForCopy: waitsForCopy)
        // It has arrived, but macOS can't show it.
        case .ready: picture == nil && file == nil ? .unavailable(.nothing) : .ready
        case .unavailable(let reason): .unavailable(reason)
        case .failed(let reason): .failed(PreviewWording.text(reason))
        }
    }

    /// Whole files are only loaded if macOS can show them.
    static func wanted(for type: UTType) -> PreviewWanted {
        // macOS has no decoder for these.
        let foreign = ["mkv", "webm", "ogg", "ogv", "opus", "wmv", "wma", "flv"].compactMap { UTType(filenameExtension: $0) }
        if foreign.contains(where: type.conforms(to:)) { return .thumbnail }
        let known: [UTType] = [.image, .audiovisualContent, .pdf, .text, .presentation, .spreadsheet, .threeDContent, .font, .epub]
        let office = ["doc", "docx", "xlsx", "pptx", "pages", "numbers", "key"].compactMap { UTType(filenameExtension: $0) }
        return (known + office).contains(where: type.conforms(to:)) ? .best : .thumbnail
    }
}
