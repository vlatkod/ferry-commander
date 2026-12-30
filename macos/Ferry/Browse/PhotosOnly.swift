// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The words for a phone that shares only photos and videos (SHR-2, SHR-6). They say what is so
/// and how to change it, and never ask for more.
enum SharingText {
    static func title(_ name: String, _ shares: Shares) -> String {
        switch shares {
        case .allFiles:
            String(
                localized: "\(SafeText.quoted(name)) now shares all files.", bundle: #bundle,
                comment: "Spoken by VoiceOver when a phone shared only photos before. The variable is its name."
            )
        case .photos:
            String(
                localized: "\(SafeText.quoted(name)) shares only photos and videos.", bundle: #bundle,
                comment: "Title of a strip above the files and of a dialog. The variable is the name of a phone."
            )
        case .chosenPhotos:
            String(
                localized: "\(SafeText.quoted(name)) shares only the photos and videos that were chosen on it.", bundle: #bundle,
                comment: "Title of a strip above the files and of a dialog. Somebody has picked single photos on the phone. The variable is its name."
            )
        }
    }

    static var strip: String {
        String(
            localized: "You can view them and copy them to your Mac, but not change anything on the phone.", bundle: #bundle,
            comment: "Follows “… shares only photos and videos.” in the strip above the files."
        )
    }

    /// Below the name of the phone in the sidebar.
    static func short(_ shares: Shares) -> String {
        shares == .chosenPhotos
            ? String(localized: "Chosen photos and videos only", bundle: #bundle, comment: "Below the name of a phone in the sidebar: somebody has picked the photos on the phone that it shares.")
            : String(localized: "Photos and videos only", bundle: #bundle, comment: "Below the name of a phone in the sidebar: it shares nothing else.")
    }

    /// Why a command is dimmed.
    static func readOnly(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) shares only photos and videos. Nothing can be changed on it.", bundle: #bundle,
            comment: "Why a command such as “Delete” is dimmed, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    static var showAll: String {
        String(localized: "Show All Files…", bundle: #bundle, comment: "Button and menu command. It explains what to do on a phone that shares only photos.")
    }

    static var hide: String {
        String(localized: "Hide", bundle: #bundle, comment: "Button that closes the strip about a phone that shares only photos.")
    }

    static var emptyTitle: String {
        String(localized: "Nothing to show here", bundle: #bundle, comment: "Title in place of the file list, for a folder on a phone that shares only photos.")
    }

    static func empty(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) shares only photos and videos. This folder may contain other files.", bundle: #bundle,
            comment: "Below “Nothing to show here”. The variable is the name of a phone."
        )
    }

    static var choice: String {
        String(
            localized: "This was chosen on the phone, so it can only be changed there. To see all files:", bundle: #bundle,
            comment: "Text of the dialog about a phone that shares only photos. Steps follow."
        )
    }

    static var steps: [String] {
        [
            String(localized: "Open Freight Commander on the phone.", bundle: #bundle, comment: "Step 1 of 3 for sharing all files. “Freight Commander” is the app’s name."),
            String(localized: "Where it says that only photos are shared, tap “Change”, and then “Open settings”.", bundle: #bundle, comment: "Step 2 of 3 for sharing all files. “Change” and “Open settings” are buttons on the phone."),
            String(localized: "Allow access to all files there. This list updates by itself.", bundle: #bundle, comment: "Step 3 of 3 for sharing all files. The list is the one in this window."),
        ]
    }

    static var cable: String {
        String(
            localized: "Or connect the phone with a cable. Your Mac then sees all files.", bundle: #bundle,
            comment: "Below the steps for sharing all files on a phone."
        )
    }

    static var selection: String {
        String(
            localized: "Only the photos and videos that were chosen on the phone are counted.", bundle: #bundle,
            comment: "Note in the import dialog. Somebody has picked single photos on the phone."
        )
    }
}

/// Above the files of a phone that shares only photos.
struct SharingStrip: View {
    let name: String
    let shares: Shares
    let showAll: () -> Void
    let hide: () -> Void

    var body: some View {
        // In a narrow pane, the button goes below the text.
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                texts.frame(minWidth: 220, idealWidth: 220, maxWidth: .infinity, alignment: .leading)
                showButton
                hideButton
            }
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                VStack(alignment: .leading, spacing: 6) {
                    texts
                    showButton
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                hideButton
            }
        }
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .accessibilityElement(children: .contain)
    }

    private var texts: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "lock")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: SharingText.title(name, shares)).fontWeight(.medium)
                Text(verbatim: SharingText.strip).foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityElement(children: .combine)
        }
    }

    private var showButton: some View {
        Button(action: showAll) { Text(verbatim: SharingText.showAll) }
    }

    private var hideButton: some View {
        Button(action: hide) { Image(systemName: "xmark") }
            .buttonStyle(.borderless)
            .help(Text(verbatim: SharingText.hide))
            .accessibilityLabel(Text(verbatim: SharingText.hide))
    }
}

/// What to do on the phone. The Mac can't do it, and doesn't ask for it.
struct SharingView: View {
    let name: String
    let shares: Shares
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(verbatim: SharingText.title(name, shares))
                .font(.headline)
                .accessibilityAddTraits(.isHeader)
            Text(verbatim: SharingText.choice)
            VStack(alignment: .leading, spacing: 12) {
                ForEach(Array(SharingText.steps.enumerated()), id: \.offset) { index, step in
                    ConnectStep(number: index + 1, text: Text(verbatim: step))
                }
            }
            Text(verbatim: SharingText.cable)
            HStack {
                Spacer()
                Button(action: close) { WifiText.done }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(20)
        .frame(width: 420)
        // “Done” is for Return, and a button can only have one key.
        .background {
            Button(action: close) { Text(verbatim: "") }
                .keyboardShortcut(.cancelAction)
                .opacity(0)
                .focusable(false)
                .accessibilityHidden(true)
        }
        // This stays open while somebody goes to the phone, and must not keep the app from quitting.
        .background(SheetWatcher {})
    }
}

/// The dialog “Show All Files…”.
struct SharingHelp: Equatable {
    let device: DeviceId
    var shares: Shares
}

extension View {
    /// Dims a control and says why, in a tooltip and to people who use VoiceOver. Without a
    /// reason, `help` is the tooltip.
    func dimmed(_ isDimmed: Bool, because reason: String?, help: String? = nil) -> some View {
        disabled(isDimmed || reason != nil).modifier(OptionalHelp(text: reason ?? help))
    }
}

/// VoiceOver says the tooltip too. An empty one would take away what the control has.
private struct OptionalHelp: ViewModifier {
    let text: String?

    func body(content: Content) -> some View {
        if let text { content.help(Text(verbatim: text)) } else { content }
    }
}
