// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import Observation
import SwiftUI

/// A window besides the main one: the larger player, or the welcome. macOS would open one of
/// SwiftUI again at the next start.
@MainActor
@Observable
final class ExtraWindow: NSObject, NSWindowDelegate {
    private(set) var isOpen = false
    @ObservationIgnored private var window: NSWindow?
    private let size: NSSize
    /// `nil` if the size is fixed.
    private let least: NSSize?
    /// Told after the user has closed it.
    @ObservationIgnored var closed: () -> Void = {}

    init(_ size: NSSize, least: NSSize? = nil) {
        self.size = size
        self.least = least
    }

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
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: least == nil ? [.titled, .closable] : [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: true
        )
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        if let least { window.contentMinSize = least }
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
