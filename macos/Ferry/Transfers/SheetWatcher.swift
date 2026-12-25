// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import SwiftUI

/// Tells when a question can be seen. SwiftUI only knows when its view was made: if the
/// window shows another sheet, for example a dialog for choosing a folder, this one waits
/// behind it.
struct SheetWatcher: NSViewRepresentable {
    /// Called again and again while the window is on the screen.
    let onShown: @MainActor () -> Void

    func makeNSView(context _: Context) -> SheetWatcherView { SheetWatcherView() }

    func updateNSView(_ view: SheetWatcherView, context _: Context) {
        view.onShown = onShown
        view.look()
    }
}

final class SheetWatcherView: NSView {
    var onShown: (@MainActor () -> Void)?

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        NotificationCenter.default.removeObserver(self)
        guard let window else { return }
        // The user must be able to quit without an answer. The question comes back next time.
        // By default, macOS refuses that as long as there is a sheet, and doesn't say why.
        window.preventsApplicationTerminationWhenModal = false
        // The first one comes after every event while the window is on the screen.
        for name in [NSWindow.didUpdateNotification, NSWindow.didBecomeKeyNotification, NSWindow.didChangeOcclusionStateNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(look), name: name, object: window)
        }
        look()
    }

    @objc func look() {
        if window?.isVisible == true { onShown?() }
    }
}
