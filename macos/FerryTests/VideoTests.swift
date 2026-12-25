// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AVFoundation
import os
import Testing

/// A file on a phone that only exists in memory.
final class StandInMedia: MediaBytes {
    struct State {
        var reads: [Range<UInt64>] = []
        var error: StreamError?
        var isHeld = false
        var opened = 0
        var closed = 0
    }

    let data: Data
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(_ data: Data) { self.data = data }

    var current: State { state.withLock { $0 } }
    func change(_ change: @Sendable (inout State) -> Void) { state.withLock(change) }
    func opened() { change { $0.opened += 1 } }

    func read(from: UInt64, most: UInt32) async throws -> Data {
        while current.isHeld { try await Task.sleep(for: .milliseconds(10)) }
        if let error = current.error { throw error }
        // Less than what was asked for, like a phone.
        let end = min(from + UInt64(min(most, 200_000)), UInt64(data.count))
        change { $0.reads.append(from..<end) }
        return data[Int(from)..<Int(end)]
    }

    func waitsForCopy() -> Bool { current.isHeld }
    func close() { change { $0.closed += 1 } }
}

/// Playing videos with the real player of macOS, without a window or a sound.
@MainActor
@Suite(.serialized, .timeLimit(.minutes(1)))
struct VideoTests {
    let core = StandInCore()
    let files: TemporaryFolder

    init() throws { files = try TemporaryFolder() }

    /// A video of noise, so that it is large enough to be read in several parts.
    static func movie(seconds: Int, in folder: TemporaryFolder) async throws -> Data {
        let url = URL(filePath: "\(folder.path)/\(UUID().uuidString).mp4")
        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 320, AVVideoHeightKey: 240,
            AVVideoCompressionPropertiesKey: [AVVideoAverageBitRateKey: 2_000_000, AVVideoMaxKeyFrameIntervalKey: 10],
        ])
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: nil)
        writer.add(input)
        #expect(writer.startWriting())
        writer.startSession(atSourceTime: .zero)
        for frame in 0..<seconds * 10 {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(5)) }
            var made: CVPixelBuffer?
            CVPixelBufferCreate(nil, 320, 240, kCVPixelFormatType_32BGRA, nil, &made)
            let buffer = try #require(made)
            CVPixelBufferLockBaseAddress(buffer, [])
            arc4random_buf(CVPixelBufferGetBaseAddress(buffer), CVPixelBufferGetDataSize(buffer))
            CVPixelBufferUnlockBaseAddress(buffer, [])
            #expect(adaptor.append(buffer, withPresentationTime: CMTime(value: CMTimeValue(frame), timescale: 10)))
        }
        input.markAsFinished()
        await writer.finishWriting()
        #expect(writer.status == .completed)
        return try Data(contentsOf: url)
    }

    private func open(_ media: StandInMedia, name: String = "a.mp4") -> (VideoPlayer, FileItem, PhoneFolder) {
        core.media[name] = media
        return (VideoPlayer(core: core), items([file(name, size: UInt64(media.data.count))])[0], phoneFolder)
    }

    private var phoneFolder: PhoneFolder { folder("/") }

    private func seek(_ video: VideoPlayer, to seconds: Double) async throws {
        let player = try #require(video.player)
        let time = CMTime(seconds: seconds, preferredTimescale: 600)
        #expect(await player.seek(to: time, toleranceBefore: .zero, toleranceAfter: .zero))
        #expect(abs(player.currentTime().seconds - seconds) < 0.2)
    }

    @Test("A video plays, jumps ahead and back, and keeps its position")
    func plays() async throws {
        let media = StandInMedia(try await Self.movie(seconds: 20, in: files))
        let (video, item, folder) = open(media)
        #expect(core.media["a.mp4"]?.current.opened == 0)
        video.open(item, in: folder, plays: false)
        #expect(video.stage == .opening)
        try await waitUntil { video.stage == .open && video.details.duration == 20 }
        // Nothing plays by itself.
        #expect(video.player?.rate == 0 && video.details.width == 320 && video.details.height == 240)
        video.player?.isMuted = true

        video.open(item, in: folder, plays: true)
        try await waitUntil { (video.player?.currentTime().seconds ?? 0) > 0.3 }
        #expect(media.current.opened == 1)
        try await seek(video, to: 15)
        try await seek(video, to: 2)
        video.pause()

        // Closing stops reading, and it goes on there later.
        let left = try #require(video.player?.currentTime().seconds)
        video.close()
        #expect(media.current.closed == 1 && video.player == nil && video.stage == .closed)
        let reads = media.current.reads.count
        try await Task.sleep(for: .milliseconds(200))
        #expect(media.current.reads.count == reads)
        video.open(item, in: folder, plays: false)
        try await waitUntil { video.stage == .open }
        #expect(abs((video.player?.currentTime().seconds ?? 0) - left) < 0.2)
        video.close()
    }

    @Test("A phone that is gone or locked stops the video, and it goes on at the same place")
    func problems() async throws {
        let media = StandInMedia(try await Self.movie(seconds: 20, in: files))
        let (video, item, folder) = open(media)
        video.open(item, in: folder, plays: false)
        try await waitUntil { video.stage == .open }
        try await seek(video, to: 7)
        media.change { $0.error = .Failed(reason: .Device(reason: .Disconnected)) }
        // The part of the video around that may be there already.
        let other = VideoPlayer(core: core)
        other.open(item, in: folder, plays: true)
        try await waitUntil { if case .failed = other.stage { true } else { false } }
        #expect(other.player == nil && media.current.closed >= 1)
        media.change { $0.error = nil }
        other.tryAgain()
        try await waitUntil { other.stage == .open }
        other.close()

        video.close()
        core.media["a.mp4"] = nil
        video.open(item, in: folder, plays: false)
        try await waitUntil { if case .failed = video.stage { true } else { false } }
        core.media["a.mp4"] = media
        video.tryAgain()
        try await waitUntil { video.stage == .open }
        #expect(abs((video.player?.currentTime().seconds ?? 0) - 7) < 0.2)
        // Nobody has pressed Play (STR-6).
        #expect(video.player?.rate == 0)
        video.close()
    }

    @Test("Only the next part of a long video is read, also after a jump")
    func readsAhead() async throws {
        let media = StandInMedia(try await Self.movie(seconds: 180, in: files))
        let (video, item, folder) = open(media)
        video.open(item, in: folder, plays: false)
        try await waitUntil { video.stage == .open && video.details.duration == 180 }
        try await Task.sleep(for: .seconds(2))
        let read = { Set(media.current.reads.flatMap { ($0.lowerBound / 1000)...($0.upperBound / 1000) }).count * 1000 }
        #expect(read() < media.data.count / 3)
        for seconds in [170.0, 60, 120, 1] { try await seek(video, to: seconds) }
        // The rest comes while it plays.
        video.player?.isMuted = true
        try await seek(video, to: 90)
        video.open(item, in: folder, plays: true)
        try await waitUntil { (video.player?.currentTime().seconds ?? 0) > 91 }
        video.close()
    }

    @Test("What can't be played has to be copied")
    func needsCopy() async throws {
        let (video, item, folder) = open(StandInMedia(Data(repeating: 7, count: 300_000)))
        video.open(item, in: folder, plays: true)
        try await waitUntil { video.stage == .needsCopy(VideoText.unsupported) }
        let whole = StandInMedia(Data(repeating: 7, count: 300_000))
        whole.change { $0.error = .WholeFilesOnly }
        let (other, _, _) = open(whole)
        other.open(item, in: folder, plays: true)
        try await waitUntil { other.stage == .needsCopy(PreviewWording.text(.wholeFilesOnly, canLoad: false)) }
        for (name, canPlay) in ["a.mp4": true, "a.mov": true, "a.mkv": false, "a.webm": false, "a.jpg": false, "a.mp3": false] {
            #expect(VideoPlayer.canPlay(items([file(name)])[0]) == canPlay, "\(name)")
        }
    }

    @Test("A video that has to wait says so")
    func buffering() async throws {
        let media = StandInMedia(try await Self.movie(seconds: 20, in: files))
        core.media["a.mp4"] = media
        var spoken: [String] = []
        let video = VideoPlayer(core: core) { spoken.append($0) }
        let (_, item, folder) = open(media)
        media.change { $0.isHeld = true }
        video.open(item, in: folder, plays: true)
        try await Task.sleep(for: .milliseconds(100))
        #expect(video.stage == .opening && video.waitsForCopy)
        #expect(spoken == [VideoText.buffering(waitsForCopy: true)])
        // Whoever has changed their mind until then doesn't hear it suddenly.
        video.pause()
        media.change { $0.isHeld = false }
        try await waitUntil { video.stage == .open && video.details.duration == 20 }
        #expect(video.player?.rate == 0 && !video.waitsForCopy)
        video.close()
        // Closing it while it opens leaves nothing behind.
        media.change { $0.isHeld = true }
        video.open(item, in: folder, plays: true)
        try await waitUntil { media.current.opened == 2 }
        try await Task.sleep(for: .milliseconds(50))
        video.close()
        #expect(media.current.closed == 2)
    }

    @Test("Another file ends the video, and a closed window goes back to the inspector")
    func selection() async throws {
        let media = StandInMedia(try await Self.movie(seconds: 3, in: files))
        core.media["a.mp4"] = media
        let browser = BrowserModel(core: core, defaults: files.defaults) { _ in }
        let item = items([file("a.mp4", size: UInt64(media.data.count))])[0]
        browser.video.open(item, in: phoneFolder, plays: false)
        try await waitUntil { browser.video.stage == .open }
        browser.updatePreview()
        #expect(browser.video.stage == .closed && media.current.closed == 1)

        // Closing the main window also ends it, although the app goes on.
        let window = StandInWindow(browser)
        browser.video.open(item, in: phoneFolder, plays: false)
        try await waitUntil { browser.video.stage == .open }
        window.close()
        #expect(browser.video.stage == .closed && media.current.closed == 2)
    }
}
