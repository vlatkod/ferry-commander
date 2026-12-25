// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Observation
import SwiftUI

/// The larger player. macOS would open a window of SwiftUI again at the next start, without a
/// phone or a video.
@MainActor
@Observable
final class VideoWindow: NSObject, NSWindowDelegate {
    private(set) var isOpen = false
    @ObservationIgnored private var window: NSWindow?
    /// Told after the user has closed it.
    @ObservationIgnored var closed: () -> Void = {}

    func open(_ title: String, _ content: some View) {
        let window = self.window ?? make()
        window.title = title
        window.contentView = NSHostingView(rootView: content)
        isOpen = true
        window.makeKeyAndOrderFront(nil)
    }

    var isInFront: Bool { window?.isKeyWindow == true }

    func close() { window?.close() }

    private func make() -> NSWindow {
        let window = EscapableWindow(
            contentRect: NSRect(x: 0, y: 0, width: 800, height: 450),
            styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: true
        )
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.contentMinSize = NSSize(width: 480, height: 270)
        window.delegate = self
        window.center()
        self.window = window
        return window
    }

    func windowWillClose(_: Notification) {
        guard isOpen else { return }
        isOpen = false
        window?.contentView = nil
        closed()
    }
}

/// Esc closes it, like Quick Look.
private final class EscapableWindow: NSWindow {
    override func cancelOperation(_: Any?) { close() }
}
