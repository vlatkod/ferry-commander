// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The sheet for importing photos and videos.
struct ImportView: View {
    @Bindable var model: SmartImport
    let access: FolderAccess
    let close: @MainActor () -> Void
    @State private var picked: KnownPhone.Key?

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            header
            summary
            if case .found(_, let found) = model.stage, found.files > 0 {
                options
            }
            if let problem = model.problem {
                warning(problem)
            }
            // The question has its own.
            if !isAsking { buttons }
        }
        .padding(20)
        .frame(width: 460)
        // Without this, the app can't be quit while the sheet is open.
        .background(SheetWatcher {})
        .interactiveDismissDisabled(model.isAdding)
    }

    private var isAsking: Bool {
        if case .asking = model.stage { true } else { false }
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: "square.and.arrow.down")
                .font(.system(size: 28))
                .foregroundStyle(.tint)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text("Import Photos & Videos", bundle: #bundle, comment: "Title of the dialog for importing from the phone.")
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Text("From \(SafeText.quoted(model.name))", bundle: #bundle, comment: "Below the title of the import dialog. The variable is the name of a phone.")
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
        }
    }

    @ViewBuilder
    private var summary: some View {
        switch model.stage {
        case .finding:
            HStack(spacing: 8) {
                ProgressView()
                    .controlSize(.small)
                Text("Looking for new photos and videos…", bundle: #bundle, comment: "In the import dialog, while the phone is searched.")
            }
            .accessibilityElement(children: .combine)
        case .found(_, let found):
            VStack(alignment: .leading, spacing: 8) {
                Text(verbatim: found.files > 0 ? ImportWording.count(found) : ImportWording.nothing(found, name: model.name))
                    .fontWeight(.semibold)
                    .fixedSize(horizontal: false, vertical: true)
                if model.shares == .chosenPhotos {
                    Text(verbatim: SharingText.selection)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if model.isUnsure, found.files > 0 {
                    Text("Photos you imported by cable can be in this list too.", bundle: #bundle, comment: "In the import dialog, after “Not Sure” whether the phone is the same as one with a cable.")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(ImportWording.notes(found), id: \.self, content: warning)
            }
        case .asking(let phones):
            SamePhoneQuestion(name: model.name, phones: phones, picked: $picked, isSaving: model.isAnswering) { answer in
                Task { await model.answer(answer) }
            }
        case .unusable(let status):
            warning(ImportWording.unusable(status, name: model.name))
        case .failed(let text):
            if let text { warning(text) }
        case .over:
            EmptyView()
        }
    }

    private var options: some View {
        VStack(alignment: .leading, spacing: 8) {
            destination
            Toggle(isOn: $model.byDay) {
                Text("Sort into folders by date", bundle: #bundle, comment: "Checkbox in the import dialog. It makes a folder for each day.")
            }
            if model.canDelete {
                Toggle(isOn: $model.deletesOriginals) {
                    Text("Delete from device after import", bundle: #bundle, comment: "Checkbox in the import dialog.")
                }
            }
            if model.deletesOriginals {
                warning(ImportWording.deleteWarning)
            }
        }
        .disabled(model.isStarting)
    }

    private var destination: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Picker(selection: $model.destination) {
                    if model.destination == nil {
                        Text("No folder chosen", bundle: #bundle, comment: "In the import dialog, in place of the folder to import to.")
                            .tag(ChosenFolder.ID?.none)
                    }
                    ForEach(access.folders) { folder in
                        Text(verbatim: SafeText.shown(folder.name)).tag(ChosenFolder.ID?.some(folder.id))
                    }
                } label: {
                    Text("Save to", bundle: #bundle, comment: "Label of the folder that photos are imported to.")
                }
                Button {
                    Task { await model.chooseDestination() }
                } label: {
                    Text("Choose Folder…", bundle: #bundle, comment: "Button that opens the macOS dialog for choosing a folder.")
                }
            }
            // Two folders can have the same name.
            if let folder = access.folders.first(where: { $0.id == model.destination }) {
                Text(verbatim: SafeText.path(folder.path))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(Text(verbatim: SafeText.path(folder.path)))
            }
        }
    }

    /// Never by colour alone (A11Y-3).
    private func warning(_ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .accessibilityHidden(true)
            Text(verbatim: text)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    private var buttons: some View {
        HStack {
            if case .failed = model.stage {
                Button(action: model.lookAgain) {
                    Text("Look Again", bundle: #bundle, comment: "Button in the import dialog that searches the phone once more.")
                }
            }
            Spacer()
            Button(action: close) {
                Text("Cancel", bundle: #bundle, comment: "Button that closes a dialog without doing anything.")
            }
            .keyboardShortcut(.cancelAction)
            .disabled(model.isAdding)
            if case .found(_, let found) = model.stage, found.files > 0 {
                Button {
                    Task { await model.start() }
                } label: {
                    Text("Import \(Int(clamping: found.files)) items", bundle: #bundle, comment: "Button that starts the import. The variable is the number of files.")
                }
                // While something is to be deleted, Return alone must not start it.
                .keyboardShortcut(model.deletesOriginals ? nil : .defaultAction)
                .disabled(!model.canStart)
            }
        }
    }
}
