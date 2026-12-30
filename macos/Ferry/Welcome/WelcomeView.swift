// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Explains the app when it is opened for the first time (SCR-1). Nothing in it is necessary,
/// so it can be closed at any time.
struct WelcomeView: View {
    let access: FolderAccess
    let language: AppLanguage
    let openOnConnect: OpenOnConnect
    let close: () -> Void
    @State var page = Page.language
    @AccessibilityFocusState private var isOnHeading: Bool

    enum Page: Int, CaseIterable {
        case language, free, folders, connecting
    }

    static var title: String {
        String(localized: "Welcome to Freight Commander", bundle: #bundle, comment: "Title of the window that is shown at the first start. “Freight Commander” is the app’s name.")
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 16) { content }
                    .padding(24)
                    .frame(maxWidth: .infinity)
            }
            // Another page starts at its top.
            .id(page)
            Divider()
            HStack {
                Text(
                    "Step \(page.rawValue + 1) of \(Page.allCases.count)", bundle: #bundle,
                    comment: "At the bottom of the welcome window. The variables are numbers."
                )
                .foregroundStyle(.secondary)
                Spacer()
                if let back = Page(rawValue: page.rawValue - 1) {
                    Button { page = back } label: { BrowserText.back }
                }
                // One button, so that it keeps the keyboard on the last page.
                let next = Page(rawValue: page.rawValue + 1)
                Button {
                    if let next { page = next } else { close() }
                } label: {
                    if next != nil {
                        Text("Continue", bundle: #bundle, comment: "Button in the welcome window that goes to the next page.")
                    } else {
                        Text("Get Started", bundle: #bundle, comment: "Button that closes the welcome window.")
                    }
                }
                .keyboardShortcut(.defaultAction)
            }
            .padding(16)
        }
        .frame(width: 560, height: 520)
        // VoiceOver would say nothing about the new page.
        .onChange(of: page) { Task { isOnHeading = true } }
        .keepsFoldersCurrent(access)
    }

    @ViewBuilder
    private var content: some View {
        switch page {
        case .language:
            Image(nsImage: NSApplication.shared.applicationIconImage)
                .resizable()
                .frame(width: 96, height: 96)
                .accessibilityHidden(true)
            heading(Text(verbatim: Self.title))
            Text("Move files between your Mac and Android devices.", bundle: #bundle, comment: "First sentence of the welcome window.")
                .multilineTextAlignment(.center)
            LanguagePicker(language: language)
                .frame(maxWidth: 360)
            Text("You can change this anytime in Settings.", bundle: #bundle, comment: "In the welcome window, below the choice of the language.")
                .foregroundStyle(.secondary)
        case .free:
            heading(Text("Free, and staying that way", bundle: #bundle, comment: "Heading in the welcome window. It is about the price."))
            VStack(alignment: .leading, spacing: 12) {
                point(Text("No price, no subscription, no in-app purchases.", bundle: #bundle, comment: "In the welcome window."))
                point(Text("No account, no ads, no tracking.", bundle: #bundle, comment: "In the welcome window."))
                point(Text("Files go straight between your phone and your Mac. Nothing is uploaded.", bundle: #bundle, comment: "In the welcome window."))
            }
            .frame(maxWidth: 420, alignment: .leading)
        case .folders:
            heading(Text("Choose your Mac folders", bundle: #bundle, comment: "Heading in the welcome window."))
            Text(
                "macOS only lets Freight Commander open folders you choose. Pick the ones you want to copy to and from, or skip this and decide later.",
                bundle: #bundle, comment: "In the welcome window. “Freight Commander” is the app’s name."
            )
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            Form { FolderAccessSection(access: access) }
                .formStyle(.grouped)
                .scrollDisabled(true)
                .fixedSize(horizontal: false, vertical: true)
        case .connecting:
            heading(Text("Connect your Android device", bundle: #bundle, comment: "Title of the screen shown while no phone is connected."))
            Text("This takes a few seconds.", bundle: #bundle, comment: "In the welcome window, above the steps for connecting a phone.")
            ConnectSteps()
                .frame(maxWidth: 440)
            Form { OpenOnConnectToggle(openOnConnect: openOnConnect) }
                .formStyle(.grouped)
                .scrollDisabled(true)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func heading(_ text: Text) -> some View {
        text
            .font(.title.weight(.semibold))
            .multilineTextAlignment(.center)
            .accessibilityAddTraits(.isHeader)
            .accessibilityFocused($isOnHeading)
    }

    private func point(_ text: Text) -> some View {
        Label {
            text.fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: "checkmark").foregroundStyle(.tint).accessibilityHidden(true)
        }
    }
}
