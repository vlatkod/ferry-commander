// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AVFoundation
import Observation

/// Plays one video of a phone, in the inspector or in a window of its own. Both show the same
/// player, so the position stays (STR-7). Nothing starts by itself (STR-6).
@MainActor
@Observable
final class VideoPlayer {
    enum Stage: Equatable {
        case closed
        case opening
        case open
        /// With the reason. The position is kept.
        case failed(String)
        /// macOS can't play it, or the phone can't read parts of files. It has to be copied.
        case needsCopy(String)
    }

    private(set) var item: FileItem?
    private(set) var folder: PhoneFolder?
    private(set) var stage = Stage.closed
    private(set) var player: AVPlayer?
    /// It wants to play, but has to wait for the phone.
    private(set) var isBuffering = false
    /// That takes until a file was sent to the phone.
    private(set) var waitsForCopy = false
    private(set) var details = MediaDetails()

    /// The user wants it to play as soon as it can.
    @ObservationIgnored private var wantsToPlay = false
    /// Speaks a text to people who use VoiceOver.
    @ObservationIgnored private let announce: @MainActor (String) -> Void
    @ObservationIgnored private let core: any PhoneCore
    @ObservationIgnored private var bytes: (any MediaBytes)?
    @ObservationIgnored private var loader: VideoLoader?
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private var watch: Task<Void, Never>?
    @ObservationIgnored private var feeding: Task<Void, Never>?
    @ObservationIgnored private var observers: [NSKeyValueObservation] = []
    /// Where the last video was left.
    @ObservationIgnored private var left: (id: ItemID, entry: FolderEntry, time: CMTime)?

    init(core: any PhoneCore, announce: @escaping @MainActor (String) -> Void = { _ in }) {
        self.core = core
        self.announce = announce
    }

    isolated deinit { close() }

    /// Whether macOS probably has a decoder for it. Only then does Freight Commander offer to play it.
    static func canPlay(_ item: FileItem) -> Bool {
        let type = item.kind.type
        return type.conforms(to: .movie) && FilePreview.wanted(for: type) == .best
    }

    func isShown(_ item: FileItem) -> Bool {
        stage != .closed && self.item?.id == item.id && self.item?.entry == item.entry
    }

    /// Opens a video where it was left. `plays` if the user has asked for that.
    func open(_ item: FileItem, in folder: PhoneFolder, plays: Bool) {
        if isShown(item), stage == .open || stage == .opening {
            if plays {
                wantsToPlay = true
                player?.play()
            }
            return
        }
        close()
        wantsToPlay = plays
        guard case .file(let size) = item.entry.kind else { return }
        self.item = item
        self.folder = folder
        stage = .opening
        work = Task { [weak self, core] in
            do {
                let bytes = try await core.stream(of: item.entry, in: folder)
                guard !Task.isCancelled, let self else { return bytes.close() }
                try await start(bytes, item, size)
            } catch {
                guard !Task.isCancelled else { return }
                self?.fail(error)
            }
        }
    }

    func tryAgain() {
        guard case .failed = stage, let item, let folder else { return }
        // A video that was only opened waits for Play (STR-6).
        open(item, in: folder, plays: wantsToPlay)
    }

    func pause() {
        wantsToPlay = false
        player?.pause()
    }

    /// Also stops reading from the phone.
    func close() {
        release()
        stage = .closed
        item = nil
        folder = nil
        details = MediaDetails()
    }

    /// Lets go of the player and of the phone.
    private func release() {
        if let item, let player, let time = player.currentItem?.currentTime(), time.isNumeric {
            let length = player.currentItem?.duration ?? .indefinite
            // At the end, it begins again.
            let isOver = length.isNumeric && time + CMTime(seconds: 1, preferredTimescale: 600) >= length
            left = isOver ? nil : (item.id, item.entry, time)
        }
        work?.cancel()
        watch?.cancel()
        feeding?.cancel()
        observers = []
        player?.pause()
        player?.replaceCurrentItem(with: nil)
        player = nil
        loader?.stop()
        loader = nil
        bytes?.close()
        bytes = nil
        isBuffering = false
        waitsForCopy = false
    }

    private func start(_ bytes: any MediaBytes, _ item: FileItem, _ size: UInt64) async throws {
        self.bytes = bytes
        let loader = VideoLoader(bytes, size: size, type: item.kind.type) { [weak self] error in
            Task { @MainActor in
                // A later video isn't affected.
                if self?.bytes === bytes { self?.fail(error) }
            }
        }
        self.loader = loader
        lookForCopies()
        feeding = Task { [weak self] in
            while !Task.isCancelled {
                self?.feed(size)
                try? await Task.sleep(for: .milliseconds(500))
            }
        }
        let asset = loader.asset()
        guard try await asset.load(.isPlayable) else { throw CocoaError(.fileReadCorruptFile) }
        try Task.checkCancellation()
        let shown = AVPlayerItem(asset: asset)
        let player = AVPlayer(playerItem: shown)
        if let left, left.id == item.id, left.entry == item.entry {
            await player.seek(to: left.time, toleranceBefore: .zero, toleranceAfter: .zero)
            try Task.checkCancellation()
        }
        self.player = player
        watch?.cancel()
        waitsForCopy = false
        observers = [
            player.observe(\.timeControlStatus) { [weak self] _, _ in Task { @MainActor in self?.statusChanged() } },
            shown.observe(\.status) { [weak self] _, _ in Task { @MainActor in self?.statusChanged() } },
        ]
        stage = .open
        if wantsToPlay { player.play() }
        let details = await PreviewDecoder.details(of: asset)
        if !Task.isCancelled { self.details = details }
    }

    /// Enough for a pause of the phone, and not the whole video for somebody who only looks at
    /// the start.
    private static let enough = 20.0

    /// Twice a second, the player may have some more, unless it has enough.
    private func feed(_ size: UInt64) {
        guard let player, let item = player.currentItem, item.status == .readyToPlay else {
            // It finds out what is in the file.
            loader?.allow(VideoLoader.atOnce)
            return
        }
        let now = player.currentTime()
        let ahead = item.loadedTimeRanges.map(\.timeRangeValue).first { $0.containsTime(now) || $0.end == now }
            .map { ($0.end - now).seconds } ?? 0
        if ahead >= Self.enough, player.timeControlStatus != .waitingToPlayAtSpecifiedRate {
            loader?.allow(0)
        } else {
            // Five seconds of the video each time, which is ten times as fast as it plays.
            let duration = item.duration
            // Some videos don't say how long they are. This is more than phones record.
            let aSecond = duration.isNumeric ? Double(size) / max(duration.seconds, 1) : 20_000_000
            loader?.allow(max(UInt64(aSecond * 5), VideoLoader.atOnce / 4))
        }
    }

    private func statusChanged() {
        guard stage == .open, let player else { return }
        if player.currentItem?.status == .failed {
            fail(player.currentItem?.error ?? CocoaError(.fileReadCorruptFile))
            return
        }
        let waits = player.timeControlStatus == .waitingToPlayAtSpecifiedRate
        guard waits != isBuffering else { return }
        isBuffering = waits
        watch?.cancel()
        waitsForCopy = false
        if waits { lookForCopies() }
    }

    /// Finds out why the phone doesn't answer, for as long as somebody waits for it.
    private func lookForCopies() {
        watch?.cancel()
        watch = Task { [weak self] in
            while !Task.isCancelled, let self, let bytes {
                let waits = bytes.waitsForCopy()
                if waits, !waitsForCopy { announce(VideoText.buffering(waitsForCopy: true)) }
                waitsForCopy = waits
                try? await Task.sleep(for: .milliseconds(500))
            }
        }
    }

    private func fail(_ error: any Error) {
        switch stage {
        case .opening, .open: break
        // The phone reports it, and then the player does.
        case .closed, .failed, .needsCopy: return
        }
        release()
        stage = switch error as? StreamError {
        case .WholeFilesOnly: .needsCopy(PreviewWording.text(.wholeFilesOnly, canLoad: false))
        case .Failed(let reason): .failed(PreviewWording.text(reason))
        case .Closed: .closed
        case nil:
            // Everything else comes from the player.
            error is DeviceError ? .failed(PreviewWording.text(error)) : .needsCopy(VideoText.unsupported)
        }
        switch stage {
        case .failed(let text), .needsCopy(let text): announce(text)
        case .closed, .opening, .open: break
        }
    }
}
