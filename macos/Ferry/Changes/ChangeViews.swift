// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Shows the dialogs of `FileChanges`, and what went wrong.
struct ChangeSheet: ViewModifier {
    @Bindable var changes: FileChanges

    func body(content: Content) -> some View {
        content
            .sheet(item: Binding(get: { changes.dialog }, set: { if $0 == nil { changes.cancel() } })) { dialog in
                switch dialog {
                case .name(let name): NameView(dialog: name, changes: changes)
                case .delete(let delete): DeleteView(dialog: delete, changes: changes)
                }
            }
            .alert(
                Text(verbatim: changes.problem?.title ?? ""),
                isPresented: Binding(get: { changes.problem != nil }, set: { if !$0 { changes.problem = nil } })
            ) {
                // The system adds “OK”.
            } message: {
                Text(verbatim: changes.problem?.text ?? "")
            }
    }
}

private struct CancelButton: View {
    let act: () -> Void

    var body: some View {
        Button(action: act) {
            Text("Cancel", bundle: #bundle, comment: "Button that closes a dialog without doing anything.")
        }
        .keyboardShortcut(.cancelAction)
    }
}

struct NameView: View {
    @Bindable var dialog: NameDialog
    let changes: FileChanges

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            title
                .font(.headline)
                .accessibilityAddTraits(.isHeader)
            NameField(text: $dialog.text, selected: dialog.selectedAtFirst)
                .disabled(dialog.isWorking)
            if let problem = dialog.problem {
                // Never by colour alone (A11Y-3).
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                        .accessibilityHidden(true)
                    Text(verbatim: problem)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
            HStack(spacing: 8) {
                if dialog.isWorking { ProgressView().controlSize(.small) }
                Spacer()
                CancelButton(act: changes.cancel)
                Button { Task { await changes.confirm(dialog) } } label: { action }
                    .keyboardShortcut(.defaultAction)
                    .disabled(dialog.isWorking)
            }
        }
        .padding(20)
        .frame(width: 400)
        // Without this, the app can't be quit while the sheet is open.
        .background(SheetWatcher {})
        .onChange(of: dialog.seen.areCurrent) { changes.check() }
    }

    private var title: Text {
        dialog.item == nil
            ? Text("New Folder", bundle: #bundle, comment: "Name of a new folder at first, title of the dialog for it, and command that opens it.")
            : Text("Rename", bundle: #bundle, comment: "Title of the dialog for a new name, and its button.")
    }

    private var action: Text {
        dialog.item == nil
            ? Text("Create", bundle: #bundle, comment: "Button that makes a new folder.")
            : Text("Rename", bundle: #bundle, comment: "Title of the dialog for a new name, and its button.")
    }
}

/// A text field that begins with a part of its text selected, which SwiftUI can do only since
/// macOS 15.
struct NameField: NSViewRepresentable {
    @Binding var text: String
    let selected: Range<String.Index>

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> Field {
        let field = Field(string: text)
        field.selectedAtFirst = NSRange(selected, in: text)
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.delegate = context.coordinator
        field.setAccessibilityLabel(String(localized: "Name", bundle: #bundle, comment: "Column of the file list."))
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateNSView(_ field: Field, context: Context) {
        context.coordinator.changed = { text = $0 }
        if ExactText(field.stringValue) != ExactText(text) { field.stringValue = text }
        let wasEnabled = field.isEnabled
        field.isEnabled = context.environment.isEnabled
        // After a refused name, the user can type at once.
        if !wasEnabled, field.isEnabled { field.window?.makeFirstResponder(field) }
    }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        var changed: (String) -> Void = { _ in }

        func controlTextDidChange(_ note: Notification) {
            if let field = note.object as? NSTextField { changed(field.stringValue) }
        }
    }

    final class Field: NSTextField {
        var selectedAtFirst = NSRange()

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            // The sheet chooses its first field only after this.
            DispatchQueue.main.async { [weak self] in
                guard let self, let window, window.makeFirstResponder(self) else { return }
                currentEditor()?.selectedRange = selectedAtFirst
            }
        }
    }
}

struct DeleteView: View {
    let dialog: DeleteDialog
    let changes: FileChanges

    /// The rest is only counted.
    private static let maxNames = 6

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: dialog.isForever ? "exclamationmark.triangle.fill" : "trash")
                    .font(.system(size: 28))
                    .foregroundStyle(dialog.isForever ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 8) {
                    Text(verbatim: ChangeWording.title(dialog.items, isForever: dialog.isForever))
                        .font(.headline)
                        .lineLimit(4)
                        .accessibilityAddTraits(.isHeader)
                    if dialog.items.count > 1 {
                        names
                    } else if let item = dialog.items.first {
                        folder(of: item)
                    }
                    if dialog.items.contains(where: \.isFolder) {
                        Text("This includes everything inside the folders.", bundle: #bundle, comment: "Warning before folders are deleted.")
                    }
                    Text(verbatim: ChangeWording.text(from: dialog.source))
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 8) {
                if dialog.isWorking {
                    ProgressView().controlSize(.small)
                    Text("\(dialog.done) of \(dialog.items.count)", bundle: #bundle, comment: "Progress while files are deleted. The variables are numbers of files and folders.")
                        .monospacedDigit()
                }
                Spacer()
                if dialog.isWorking {
                    Button(action: changes.cancel) {
                        Text("Stop", bundle: #bundle, comment: "Button that ends deleting. Whatever is deleted already stays deleted.")
                    }
                    .keyboardShortcut(.cancelAction)
                    .disabled(dialog.isStopping)
                } else {
                    CancelButton(act: changes.cancel)
                    delete
                }
            }
        }
        .padding(20)
        .frame(width: 440)
        .background(SheetWatcher {})
        .interactiveDismissDisabled(dialog.isWorking)
        .onChange(of: dialog.seen.areCurrent) { changes.check() }
    }

    private var names: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(dialog.items.prefix(Self.maxNames)) { item in
                VStack(alignment: .leading, spacing: 0) {
                    Text(verbatim: item.shownName)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    folder(of: item).font(.caption)
                }
                .accessibilityElement(children: .combine)
            }
            if dialog.items.count > Self.maxNames {
                Text("and \(dialog.items.count - Self.maxNames) more", bundle: #bundle, comment: "Below a list of files that isn’t complete.")
            }
        }
        .foregroundStyle(.secondary)
    }

    /// Two files with the same name can be in different folders.
    @ViewBuilder
    private func folder(of item: FileItem) -> some View {
        if let folder = dialog.seen.folder(of: item) {
            Text(verbatim: folder)
                .lineLimit(1)
                .truncationMode(.middle)
                .foregroundStyle(.secondary)
                .help(Text(verbatim: folder))
        }
    }

    @ViewBuilder
    private var delete: some View {
        if dialog.isForever {
            // Return alone must not delete anything for good.
            Button(role: .destructive) { confirm() } label: {
                Text("Delete", bundle: #bundle, comment: "Button that deletes files on a phone. They can’t be recovered.")
            }
        } else {
            Button { confirm() } label: {
                Text("Move to Trash", bundle: #bundle, comment: "Button that moves files on the Mac to the Trash.")
            }
            .keyboardShortcut(.defaultAction)
        }
    }

    private func confirm() {
        Task { await changes.confirm(dialog) }
    }
}
