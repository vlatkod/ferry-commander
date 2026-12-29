// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The words for a phone that something else uses. They have a string catalog of their own,
/// because the App Store version must not contain them.
enum FixConnectionWording {
    /// `nil` if it isn't known who uses the phone. The usual message fits then.
    @MainActor
    static func message(_ fix: FixConnection, _ id: DeviceId, device: String, stillFails: Bool) -> PaneMessage? {
        guard let use = fix.uses[id] else { return nil }
        // Has the steps, and the result of “Try Again”.
        guard let usual = PaneMessage(.device(.inUse), device: device, stillFails: stillFails) else { return nil }
        var message = usual
        let name = SafeText.quoted(device)
        message.steps = []
        // The usual result speaks of the apps in the steps.
        if message.result != nil {
            message.result = String(
                localized: "The device is still in use.", table: "FixConnection", bundle: #bundle,
                comment: "Appears after “Try Again” if another app still uses the phone. The text above says which app to quit."
            )
        }
        switch use.holder {
        case .service where use.importers.isEmpty:
            message.title = usedByMacOS(name)
            message.text = String(
                localized: "“Fix Connection” stops the macOS service that imports photos, and any import that is running.",
                table: "FixConnection", bundle: #bundle,
                comment: "Says what the button “Fix Connection” will do, before the user clicks it. Use the same words as the button."
            )
            message.result = nil
            message.action = .fixConnection
            message.isActionOff = fix.isNew(id)
        case .service:
            let apps = use.importers.map(SafeText.shown).formatted(.list(type: .and))
            message.title = usedByMacOS(name)
            message.text = String(
                localized: "An import may be running. When it’s finished, quit \(apps). Freight Commander then connects by itself, or offers to fix the connection.",
                table: "FixConnection", bundle: #bundle,
                comment: "Below “macOS is using …”. The variable is “Photos”, “Image Capture”, or both, as in “Photos and Image Capture”. “Freight Commander” is the app’s name."
            )
        case .app(let app):
            let app = SafeText.quoted(app)
            message.title = String(
                localized: "\(name) is in use by \(app)", table: "FixConnection", bundle: #bundle,
                comment: "Title in place of the file list. The first variable is the name of a phone, the second the name of an app."
            )
            message.text = String(
                localized: "Only one app can use the device at a time. Quit \(app), and Freight Commander connects by itself.",
                table: "FixConnection", bundle: #bundle,
                comment: "Below “… is in use by …”. The variable is the name of the other app. “Freight Commander” is the app’s name."
            )
        case .adb:
            message.title = String(
                localized: "\(name) is in use by the Android tool adb", table: "FixConnection", bundle: #bundle,
                comment: "Title in place of the file list. The variable is the name of a phone. “adb” is the name of a tool for developers."
            )
            message.text = String(
                localized: "Quit Android Studio and similar tools. If that doesn’t help, run “killall adb” in Terminal. Freight Commander then connects by itself.",
                table: "FixConnection", bundle: #bundle,
                comment: "Below “… is in use by the Android tool adb”. “killall adb” is a command and stays as it is. “Freight Commander” is the app’s name."
            )
        case .terminalApp:
            message.title = String(
                localized: "\(name) is in use by the terminal app", table: "FixConnection", bundle: #bundle,
                comment: "Title in place of the file list. The variable is the name of a phone. The terminal app is Freight Commander’s own."
            )
            message.text = String(
                localized: "Only one app can use the device at a time. Quit Freight Commander in your terminal, and this app connects by itself.",
                table: "FixConnection", bundle: #bundle,
                comment: "Below “… is in use by the terminal app”. “Freight Commander” is the name of both apps."
            )
        case .unknown(let adbHasDevice):
            message = usual
            guard adbHasDevice else { break }
            message.steps.append(String(
                localized: "If it’s still in use, run “killall adb” in Terminal. The Android tool adb has the device open too.",
                table: "FixConnection", bundle: #bundle,
                comment: "Last step for a phone that another app uses. “killall adb” is a command and stays as it is."
            ))
        }
        if let problem = fix.problems[id] {
            switch use.holder {
            case .service, .unknown:
                message.result = text(problem)
                if message.steps.isEmpty { message.steps = usual.steps }
            case .app, .adb, .terminalApp:
                break
            }
        }
        return message
    }

    private static func usedByMacOS(_ name: String) -> String {
        String(
            localized: "macOS is using \(name)", table: "FixConnection", bundle: #bundle,
            comment: "Title in place of the file list. The variable is the name of a phone."
        )
    }

    /// Also spoken by VoiceOver.
    static func text(_ problem: FixConnection.Problem) -> String {
        switch problem {
        case .notStopped:
            String(
                localized: "The macOS service didn’t stop. Try the steps above instead.", table: "FixConnection", bundle: #bundle,
                comment: "Appears after “Fix Connection” didn’t help. Three steps are shown above it."
            )
        case .takenAgain:
            String(
                localized: "That didn’t help. The device is still in use. Try the steps above instead.",
                table: "FixConnection", bundle: #bundle,
                comment: "Appears after “Fix Connection” didn’t help. The device is a phone. Three steps are shown above it."
            )
        }
    }
}

struct FixConnectionLabel: View {
    var body: some View {
        Text(
            "Fix Connection", tableName: "FixConnection", bundle: #bundle,
            comment: "Button that stops the macOS service that uses a phone, so that Freight Commander can connect to it."
        )
    }
}
