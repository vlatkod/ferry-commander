// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Says that the app is still busy, and offers to quit anyway.
///
/// It isn't run as a modal alert, because the app has to go on and quit by itself.
@MainActor
final class QuitAlert: NSObject {
    let alert = NSAlert()
    private let quitAnyway: () -> Void

    init(quitAnyway: @escaping () -> Void) {
        self.quitAnyway = quitAnyway
        super.init()
        alert.messageText = String(
            localized: "Finishing work on your device…", bundle: #bundle,
            comment: "Title of a message while the app waits for a phone before it quits."
        )
        alert.informativeText = String(
            localized: "Freight Commander will quit by itself when this is done. If you quit now, a change on the device may be left unfinished.",
            bundle: #bundle,
            comment: "Text of a message while the app waits for a phone before it quits. “Freight Commander” is the app’s name."
        )
        let button = alert.addButton(withTitle: String(
            localized: "Quit Anyway", bundle: #bundle,
            comment: "Button that quits the app although it is still busy with a phone."
        ))
        button.target = self
        button.action = #selector(quit)
        button.hasDestructiveAction = true
        // Return must not do this by accident.
        button.keyEquivalent = ""

        let spinner = NSProgressIndicator(frame: NSRect(x: 0, y: 0, width: 16, height: 16))
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.startAnimation(nil)
        alert.accessoryView = spinner
        alert.layout()
    }

    func show() {
        NSApp.activate()
        alert.window.center()
        alert.window.level = .modalPanel
        alert.window.makeKeyAndOrderFront(nil)
    }

    func close() {
        alert.window.orderOut(nil)
    }

    @objc private func quit() {
        quitAnyway()
    }
}
