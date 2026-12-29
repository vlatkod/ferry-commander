// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Lists the chosen folders. Each can be removed (ACC-5).
struct FolderAccessSection: View {
    let access: FolderAccess
    @State private var problem: FolderProblem?

    var body: some View {
        Section {
            if access.folders.isEmpty {
                Text(
                    "No folders chosen yet",
                    bundle: #bundle,
                    comment: "Shown in Settings instead of the list of folders that Freight Commander may use."
                )
                .foregroundStyle(.secondary)
            }
            ForEach(access.folders) { folder in
                FolderAccessRow(
                    folder: folder,
                    chooseAgain: { choose(replacing: folder.id) },
                    remove: { access.remove(folder.id) }
                )
            }
            Button {
                choose()
            } label: {
                ChooseFolderLabel()
            }
        } header: {
            Text("Folder access", bundle: #bundle, comment: "Heading in Settings above the folders that Freight Commander may use.")
        } footer: {
            Text(
                "Freight Commander only opens the folders you choose, and the folders inside them.",
                bundle: #bundle,
                comment: "Note in Settings below the folders that Freight Commander may use. “Freight Commander” is the app’s name."
            )
            .foregroundStyle(.secondary)
        }
        .alert(
            Text(
                "Freight Commander can’t use this folder",
                bundle: #bundle,
                comment: "Title of the message after choosing a folder that can’t be used. “Freight Commander” is the app’s name."
            ),
            isPresented: Binding(get: { problem != nil }, set: { if !$0 { problem = nil } }),
            presenting: problem
        ) { _ in
            // The system adds “OK”.
        } message: { problem in
            Text(verbatim: problem.explanation)
        }
    }

    private func choose(replacing id: ChosenFolder.ID? = nil) {
        Task {
            do throws(FolderProblem) {
                try await access.chooseFolder(replacing: id)
            } catch {
                problem = error
            }
        }
    }
}

struct ChooseFolderLabel: View {
    var body: some View {
        Text("Choose Folder…", bundle: #bundle, comment: "Button that opens the macOS dialog for choosing a folder.")
    }
}

private struct FolderAccessRow: View {
    let folder: ChosenFolder
    let chooseAgain: () -> Void
    let remove: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: isUnavailable ? "exclamationmark.triangle" : "folder")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: SafeText.shown(folder.name))
                    .lineLimit(1)
                Text(verbatim: SafeText.path(folder.path))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(Text(verbatim: SafeText.path(folder.path)))
                if let note {
                    Text(verbatim: note)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer()
            if isUnavailable {
                Button(action: chooseAgain) {
                    Text(
                        "Choose Again…",
                        bundle: #bundle,
                        comment: "Button next to a folder that can’t be used any more. It opens the macOS dialog for choosing a folder."
                    )
                }
                .accessibilityLabel(Text(
                    "Choose \(SafeText.quoted(folder.name)) again",
                    bundle: #bundle,
                    comment: "Spoken by VoiceOver for the button “Choose Again…”. The variable is the name of a folder."
                ))
            }
            Button(action: remove) {
                Text("Remove", bundle: #bundle, comment: "Button that takes a folder off the list. The folder itself stays.")
            }
            .accessibilityLabel(Text(
                "Remove access to \(SafeText.quoted(folder.name))",
                bundle: #bundle,
                comment: "Spoken by VoiceOver for the button “Remove”. The variable is the name of a folder."
            ))
        }
    }

    private var isUnavailable: Bool {
        if case .unavailable = folder.status { true } else { false }
    }

    private var note: String? {
        switch folder.status {
        case .checking, .available: nil
        case .readOnly: FolderProblem.readOnly.explanation
        case let .unavailable(problem): problem.explanation
        }
    }
}
