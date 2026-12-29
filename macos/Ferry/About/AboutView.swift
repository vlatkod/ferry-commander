// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI
import UniformTypeIdentifiers

enum AboutText {
    static let source = URL(string: "https://github.com/vlatkod/freight-commander")!

    static var title: String {
        String(localized: "About Freight Commander", bundle: #bundle, comment: "Menu command and title of the window with the version and the licences. “Freight Commander” is the app’s name.")
    }

    static var diagnostics: String {
        String(localized: "Export Diagnostics", bundle: #bundle, comment: "Title of the window that shows a report about a problem before the user saves it.")
    }

    /// `nil` only if the app is damaged.
    static var licenses: String? {
        Bundle(for: BrowserModel.self).url(forResource: "Licenses", withExtension: "txt").flatMap { try? String(contentsOf: $0, encoding: .utf8) }
    }
}

/// The version, the source code and the licences (REL-3).
struct AboutView: View {
    let app = Diagnostics.App()

    var body: some View {
        VStack(spacing: 12) {
            Image(nsImage: NSApplication.shared.applicationIconImage)
                .resizable()
                .frame(width: 72, height: 72)
                .accessibilityHidden(true)
            Text(verbatim: "Freight Commander")
                .font(.title.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            Text("Version \(app.version) (\(app.build))", bundle: #bundle, comment: "In the About window. The variables are the version and the build number.")
                .foregroundStyle(.secondary)
                .textSelection(.enabled)
            Text(
                "A free, native way to move files between your Mac and Android devices.", bundle: #bundle,
                comment: "In the About window."
            )
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            Link(destination: AboutText.source) {
                Text("Source Code on GitHub", bundle: #bundle, comment: "Link in the About window. “GitHub” is a name.")
            }
            VStack(alignment: .leading, spacing: 6) {
                Text("Licenses", bundle: #bundle, comment: "Heading in the About window above the licences of the software that Freight Commander contains.")
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                PlainText(text: AboutText.licenses ?? "https://github.com/vlatkod/freight-commander")
            }
        }
        .padding(20)
        .frame(minWidth: 480, minHeight: 420)
    }
}

/// Shows exactly what is saved, so that the user can judge it.
struct DiagnosticsView: View {
    let report: String
    @State private var androidVersion = ""

    private var text: String { Diagnostics.text(report, androidVersion: androidVersion) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(
                "This report helps to find problems. It has no names of files and no serial numbers. Freight Commander never sends it: you decide who gets it.",
                bundle: #bundle, comment: "Above a report about the app and the connected phones. “Freight Commander” is the app’s name."
            )
            .fixedSize(horizontal: false, vertical: true)
            TextField(text: $androidVersion) {
                Text("Android version", bundle: #bundle, comment: "Label of a field for the version of Android on the user’s phone, such as 16. The user finds it in the phone’s settings.")
            }
            .textFieldStyle(.roundedBorder)
            PlainText(text: text)
            HStack {
                Spacer()
                Button {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                } label: {
                    Text("Copy Report", bundle: #bundle, comment: "Button that copies a report as text.")
                }
                Button(action: save) {
                    Text("Save Report…", bundle: #bundle, comment: "Button that saves a report as a file.")
                }
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(minWidth: 480, minHeight: 360)
    }

    private func save() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.plainText]
        panel.nameFieldStringValue = "Freight Commander Diagnostics.txt"
        panel.begin { [text] response in
            guard response == .OK, let url = panel.url else { return }
            do { try Data(text.utf8).write(to: url, options: .atomic) } catch { NSAlert(error: error).runModal() }
        }
    }
}

/// Long English text that can be selected. SwiftUI's `Text` is slow with a hundred thousand
/// characters.
private struct PlainText: NSViewRepresentable {
    let text: String

    func makeNSView(context _: Context) -> NSScrollView {
        let scroll = NSTextView.scrollablePlainDocumentContentTextView()
        scroll.borderType = .bezelBorder
        if let view = scroll.documentView as? NSTextView {
            view.isEditable = false
            view.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
            view.textContainerInset = NSSize(width: 6, height: 6)
            view.baseWritingDirection = .leftToRight
            // Tab moves on to the buttons.
            view.isFieldEditor = false
        }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context _: Context) {
        guard let view = scroll.documentView as? NSTextView, view.string != text else { return }
        view.string = text
    }
}
