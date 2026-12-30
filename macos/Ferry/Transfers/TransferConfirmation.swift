// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// Asks before the user ends transfers by quitting or by ejecting a phone. The safe button is
/// the default.
@MainActor
enum TransferConfirmation {
    /// `dragged` of the `count` transfers go to the Finder, which doesn't wait for the next time.
    static func quit(_ count: Int, dragged: Int) -> NSAlert {
        let others = String(
            localized: "Unfinished transfers will stop (\(count - dragged)). Freight Commander saves the list and continues next time you open it.",
            bundle: #bundle, comment: "Text of a message before the app quits. “Freight Commander” is the app’s name. The variable is the number of transfers."
        )
        let ends = String(
            localized: "Items you dragged to the Finder will be canceled (\(dragged)). The originals stay on the phone.",
            bundle: #bundle, comment: "Text of a message before the app quits. The variable is the number of files and folders."
        )
        return alert(
            title: String(localized: "Quit Freight Commander during a transfer?", bundle: #bundle, comment: "Title of a message. “Freight Commander” is the app’s name."),
            text: [count > dragged ? others : nil, dragged > 0 ? ends : nil].compactMap(\.self).joined(separator: "\n\n"),
            action: String(localized: "Quit Anyway", bundle: #bundle, comment: "Button that quits the app although it is still busy with a phone.")
        )
    }

    static func eject(_ device: String, _ count: Int, isOverWifi: Bool) -> NSAlert {
        alert(
            title: isOverWifi
                ? String(localized: "Disconnect \(SafeText.quoted(device)) during a transfer?", bundle: #bundle, comment: "Title of a message. The variable is the name of a phone that is connected over Wi-Fi.")
                : String(localized: "Eject \(SafeText.quoted(device)) during a transfer?", bundle: #bundle, comment: "Title of a message. The variable is the name of a phone."),
            text: String(
                localized: "Unfinished transfers will be canceled (\(count)). The originals stay where they are.",
                bundle: #bundle, comment: "Text of a message before a phone is ejected. The variable is the number of transfers."
            ),
            action: isOverWifi
                ? String(localized: "Disconnect Anyway", bundle: #bundle, comment: "Button that disconnects a phone over Wi-Fi and cancels its transfers.")
                : String(localized: "Eject Anyway", bundle: #bundle, comment: "Button that ejects a phone and cancels its transfers.")
        )
    }

    private static func alert(title: String, text: String, action: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = text
        let keep = alert.addButton(withTitle: String(
            localized: "Keep Transferring", bundle: #bundle, comment: "Button that closes a message and changes nothing."
        ))
        keep.keyEquivalent = "\r"
        let go = alert.addButton(withTitle: action)
        go.hasDestructiveAction = true
        go.keyEquivalent = ""
        return alert
    }

    /// Whether the user wants to go on although it ends transfers.
    static func isConfirmed(_ response: NSApplication.ModalResponse) -> Bool {
        response == .alertSecondButtonReturn
    }
}

/// Keeps the Mac from going to sleep while something is copied (TRF-9).
@MainActor
final class KeepAwake {
    private var activity: (any NSObjectProtocol)?

    func set(_ isWorking: Bool) {
        if isWorking, activity == nil {
            activity = ProcessInfo.processInfo.beginActivity(
                options: [.userInitiated, .idleSystemSleepDisabled], reason: "Copying files"
            )
        } else if !isWorking, let activity {
            ProcessInfo.processInfo.endActivity(activity)
            self.activity = nil
        }
    }
}
