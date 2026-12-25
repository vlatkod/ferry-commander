// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AVKit
import SwiftUI

enum VideoText {
    static var unsupported: String {
        String(localized: "macOS can’t play this video. Copy it to the Mac to open it with another app.", bundle: #bundle, comment: "Instead of a video that is on the phone.")
    }

    static var play: String {
        String(localized: "Play", bundle: #bundle, comment: "Button that plays a video.")
    }

    /// In the panel of Quick Look.
    static var howToPlay: String {
        String(localized: "To play this video, close this and select only the video. Then press Space.", bundle: #bundle, comment: "In Quick Look, below the picture of a video that is on the phone.")
    }

    static func buffering(waitsForCopy: Bool) -> String {
        waitsForCopy
            ? String(localized: "The video goes on after the current file is copied to the phone.", bundle: #bundle, comment: "While a video has to wait.")
            : String(localized: "Buffering…", bundle: #bundle, comment: "While a video waits for more data from the phone.")
    }
}

/// A video of a phone in the inspector: a picture with a button, and then the player.
struct InspectorVideo<Poster: View>: View {
    let browser: BrowserModel
    let item: FileItem
    let folder: PhoneFolder
    @ViewBuilder let poster: Poster

    private var video: VideoPlayer { browser.video }

    var body: some View {
        if browser.videoWindow.isOpen, video.isShown(item) {
            poster
            Text("This video is open in its own window.", bundle: #bundle, comment: "In the inspector.")
                .font(.callout)
                .foregroundStyle(.secondary)
        } else if video.isShown(item) {
            VideoStage(browser: browser, isLarge: false)
                .aspectRatio(16 / 9, contentMode: .fit)
                .clipShape(.rect(cornerRadius: 6))
        } else {
            poster.overlay {
                Button {
                    browser.playInInspector(item, in: folder)
                } label: {
                    Image(systemName: "play.fill")
                        .font(.title)
                        .frame(width: 52, height: 52)
                        .background(.regularMaterial, in: .circle)
                        .contentShape(.circle)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Text(verbatim: VideoText.play))
                .help(Text(verbatim: VideoText.play))
            }
        }
    }
}

/// The player, or what there is to say instead.
struct VideoStage: View {
    let browser: BrowserModel
    let isLarge: Bool

    private var video: VideoPlayer { browser.video }

    var body: some View {
        ZStack {
            Color.black
            switch video.stage {
            case .closed:
                EmptyView()
            case .opening:
                if video.waitsForCopy { waiting } else { ProgressView().controlSize(.small) }
            case .open:
                if let player = video.player { PlayerView(player: player, isLarge: isLarge) }
                if video.isBuffering { waiting }
            case .failed(let text):
                message(text) { Button(action: video.tryAgain) { TryAgainLabel() } }
            case .needsCopy(let text):
                message(text) { CopyVideoButton(browser: browser, item: video.item, folder: video.folder) }
            }
        }
        // The controls of macOS are made for this.
        .environment(\.colorScheme, .dark)
    }

    private var waiting: some View {
        Label {
            Text(verbatim: VideoText.buffering(waitsForCopy: video.waitsForCopy))
        } icon: {
            ProgressView().controlSize(.small)
        }
        .padding(10)
        .background(.regularMaterial, in: .rect(cornerRadius: 8))
        .padding(12)
        .allowsHitTesting(false)
    }

    private func message(_ text: String, @ViewBuilder button: () -> some View) -> some View {
        VStack(spacing: 12) {
            Text(verbatim: text)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            button()
        }
        .padding(16)
    }
}

struct CopyVideoButton: View {
    let browser: BrowserModel
    let item: FileItem?
    let folder: PhoneFolder?

    var body: some View {
        if let item, let folder {
            Button {
                Task { await browser.copies.copyToMac([item], from: folder, moves: false) }
            } label: {
                Text(verbatim: CopyText.copyToMac)
            }
        }
    }
}

/// Has the keyboard as soon as its window opens, so that Space plays and pauses.
private final class KeyPlayerView: AVPlayerView {
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        window?.makeFirstResponder(self)
    }
}

/// The player of macOS, with its own controls. These run left to right in every language.
private struct PlayerView: NSViewRepresentable {
    let player: AVPlayer
    let isLarge: Bool

    func makeNSView(context _: Context) -> AVPlayerView {
        let view = isLarge ? KeyPlayerView() : AVPlayerView()
        view.controlsStyle = isLarge ? .floating : .inline
        view.showsFullScreenToggleButton = isLarge
        // Other apps don't have to know what is played.
        view.updatesNowPlayingInfoCenter = false
        view.player = player
        return view
    }

    func updateNSView(_ view: AVPlayerView, context _: Context) {
        if view.player !== player { view.player = player }
    }

    static func dismantleNSView(_ view: AVPlayerView, coordinator _: ()) {
        view.player = nil
    }
}
