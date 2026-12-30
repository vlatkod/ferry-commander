// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// What fills a storage of a phone, and its largest files (STO-1 to STO-8). It takes the place of
/// the panes.
struct StorageView: View {
    @Bindable var model: StorageModel
    let browser: BrowserModel
    var format = ItemFormat()
    @FocusState private var focus: Part?

    private enum Part { case list, message }

    var body: some View {
        content
            // Also from the buttons and the message.
            .onExitCommand(perform: browser.leaveStorage)
            // The pane that had the keyboard is gone, and VoiceOver follows the keyboard.
            .onAppear { takeFocus() }
            .onChange(of: model.problem == nil) { if !browser.isSearching { takeFocus() } }
    }

    private func takeFocus() {
        // After the new view is there.
        Task { focus = model.problem == nil ? .list : .message }
    }

    @ViewBuilder
    private var content: some View {
        if let problem = model.problem {
            message(problem)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .focusable()
                .focusEffectDisabled()
                .focused($focus, equals: .message)
        } else {
            VStack(spacing: 0) {
                // With large text, it can be higher than the window.
                ViewThatFits(in: .vertical) {
                    summary
                    ScrollView { summary }
                }
                Divider()
                list.frame(minHeight: 100, maxHeight: .infinity)
                Divider()
                StorageActions(model: model, browser: browser, format: format)
                    .layoutPriority(1)
            }
        }
    }

    @ViewBuilder
    private func message(_ screen: PaneModel.Screen) -> some View {
        let device = model.device
        if let message = PaneMessage(screen, device: model.name, stillFails: browser.devices.stillFails(device)) {
            let isChecking = browser.devices.isChecking(device)
            PaneMessageView(message: message, isWaiting: isChecking) {
                if message.action == .addPhone { browser.showAddPhone() } else { browser.devices.tryAgain() }
            }
        }
    }

    // MARK: Above the files

    private var summary: some View {
        VStack(alignment: .leading, spacing: 12) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline) {
                    heading
                    Spacer(minLength: 16)
                    reading
                }
                VStack(alignment: .leading, spacing: 8) {
                    heading
                    reading
                }
            }
            StorageBar(parts: StoragePart.all(of: model), format: format)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 170), spacing: 8, alignment: .topLeading)], alignment: .leading, spacing: 6) {
                ForEach(StoragePart.all(of: model)) { PartLabel(part: $0, model: model, format: format) }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(Text(verbatim: StorageText.types))
            notes
            filters
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var heading: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: StorageText.used(model.storage, model.used, format: format))
                .font(.title3.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            if storages.count > 1 {
                Picker(selection: Binding(get: { model.storage.id }, set: { id in
                    if let other = storages.first(where: { $0.id == id }) { browser.showStorage(other, of: model.device) }
                })) {
                    ForEach(storages, id: \.id) { Text(verbatim: DeviceWording.name($0)).tag($0.id) }
                } label: {
                    Text(verbatim: StorageText.title)
                }
                .labelsHidden()
                .fixedSize()
            }
        }
    }

    private var storages: [DeviceStorage] { browser.devices.storages(of: model.device) }

    private var reading: some View {
        HStack(spacing: 8) {
            switch model.progress {
            case .reading:
                ProgressView().controlSize(.small).accessibilityHidden(true)
                Text(verbatim: StorageText.reading(model.count))
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            case .stopped:
                Text(verbatim: StorageText.stopped).foregroundStyle(.secondary)
            case .complete:
                EmptyView()
            }
            // One button, so that it keeps the focus of the keyboard and VoiceOver.
            Button {
                switch model.progress {
                case .reading: model.stop()
                case .stopped: model.resume()
                case .complete: model.readAgain()
                }
            } label: {
                switch model.progress {
                case .reading: Text("Stop", bundle: #bundle, comment: "Button that ends deleting. Whatever is deleted already stays deleted.")
                case .stopped: Text("Continue", bundle: #bundle, comment: "Button that continues a transfer.")
                case .complete: Text("Read Again", bundle: #bundle, comment: "Button that finds out once more what fills a phone.")
                }
            }
        }
        .controlSize(.small)
    }

    @ViewBuilder
    private var notes: some View {
        VStack(alignment: .leading, spacing: 4) {
            if model.hasOnlyPhotos {
                Text(verbatim: StorageText.onlyPhotos(model.name))
                Button { browser.showSharingHelp(model.device) } label: { Text(verbatim: SharingText.showAll) }
                    .controlSize(.small)
            } else if model.progress == .complete, !model.storage.isRemovable {
                Text(verbatim: StorageText.restNote)
            }
            if let count = model.usage?.unreadable, count > 0 { Text(verbatim: StorageText.unreadable(count)) }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var filters: some View {
        VStack(alignment: .leading, spacing: 6) {
            // Side by side if there is room.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { quickButtons }
                VStack(alignment: .leading, spacing: 6) { quickButtons }
            }
            // On a line of its own. Otherwise the buttons above could change places while one of
            // them is used.
            if model.type != nil || model.quick != nil {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { filterDetails }
                    VStack(alignment: .leading, spacing: 6) { filterDetails }
                }
            }
        }
        .controlSize(.small)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text(verbatim: StorageText.filters))
    }

    @ViewBuilder
    private var quickButtons: some View {
        ForEach(StorageModel.Quick.allCases, id: \.self) { quick in
            Toggle(isOn: Binding(get: { model.quick == quick }, set: { model.quick = $0 ? quick : nil })) {
                // Not only another colour.
                if model.quick == quick {
                    Label { Text(verbatim: StorageText.name(quick)) } icon: { Image(systemName: "checkmark").accessibilityHidden(true) }
                } else {
                    Text(verbatim: StorageText.name(quick))
                }
            }
            .toggleStyle(.button)
            .help(Text(verbatim: quick == .old ? StorageText.oldHint : StorageText.name(quick)))
        }
    }

    @ViewBuilder
    private var filterDetails: some View {
        if model.quick == .large {
            Picker(selection: $model.least) {
                ForEach(StorageModel.sizes, id: \.self) { Text(verbatim: StorageText.atLeast($0, format: format)).tag($0) }
            } label: {
                Text(verbatim: StorageText.least)
            }
            .labelsHidden()
            .fixedSize()
        }
        if model.quick == .old { Text(verbatim: StorageText.oldHint).font(.callout).foregroundStyle(.secondary) }
        Button(action: model.showAll) { Text(verbatim: StorageText.showAll) }
    }

    // MARK: The files

    private var list: some View {
        Table(model.files, selection: $model.selection) {
            TableColumn(Text("Name", bundle: #bundle, comment: "Column of the file list.")) { item in
                Label {
                    Text(verbatim: item.shownName).lineLimit(1).truncationMode(.middle)
                } icon: {
                    Image(nsImage: NSWorkspace.shared.icon(for: item.kind.type)).resizable().scaledToFit().frame(width: 16, height: 16).accessibilityHidden(true)
                }
                .help(Text(verbatim: item.shownName))
            }
            .width(min: 100, ideal: 120)
            TableColumn(Text("Folder", bundle: #bundle, comment: "Kind of an item in the file list.")) { item in
                let place = model.place(of: item)
                Text(verbatim: place).lineLimit(1).truncationMode(.middle).help(Text(verbatim: place)).foregroundStyle(.secondary)
            }
            .width(min: 70, ideal: 90)
            TableColumn(Text("Date Modified", bundle: #bundle, comment: "Column of the file list.")) { item in
                Text(verbatim: format.date(item.entry.modified)).lineLimit(1).monospacedDigit().foregroundStyle(.secondary)
            }
            .width(min: 70, ideal: 80)
            TableColumn(Text("Size", bundle: #bundle, comment: "Column of the file list.")) { item in
                Text(verbatim: format.size(item.entry.kind))
                    .lineLimit(1).monospacedDigit()
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            .width(min: 60, ideal: 64)
        }
        .contextMenu(forSelectionType: ItemID.self) { ids in
            // A click elsewhere is about that row, and the selection stays as it is.
            if !ids.isEmpty { StorageMenu(items: model.usable(ids), model: model, browser: browser) }
        } primaryAction: { ids in
            let items = model.usable(ids)
            if items.count == 1 { browser.showInFolder(items[0]) }
        }
        .onDeleteCommand(perform: browser.deleteSelection)
        .focused($focus, equals: .list)
        .overlay { if model.files.isEmpty { empty } }
        .accessibilityLabel(Text(verbatim: listName))
    }

    private var listName: String {
        let names = [model.type.map(StorageText.name), model.quick.map(StorageText.name)].compactMap(\.self)
        return names.isEmpty ? StorageText.title : names.joined(separator: ", ")
    }

    @ViewBuilder
    private var empty: some View {
        if model.progress == .reading {
            ProgressView()
        } else {
            VStack(spacing: 6) {
                Text(verbatim: StorageText.nothingTitle).font(.headline)
                Text(verbatim: StorageText.nothingText).foregroundStyle(.secondary)
            }
            .multilineTextAlignment(.center)
            .padding()
        }
    }
}

/// The colour, symbol, name and size of a part of the bar. Types are buttons that show only
/// their files.
private struct PartLabel: View {
    let part: StoragePart
    let model: StorageModel
    let format: ItemFormat

    var body: some View {
        if case .files(let type) = part.kind {
            Toggle(isOn: Binding(get: { model.type == type }, set: { model.type = $0 ? type : nil })) { label }
                .toggleStyle(PartStyle())
        } else {
            label.padding(4).accessibilityElement(children: .combine)
        }
    }

    private var label: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            PartFill(kind: part.kind)
                .frame(width: 10, height: 10)
                .clipShape(.rect(cornerRadius: 2))
                .overlay { RoundedRectangle(cornerRadius: 2).strokeBorder(.separator) }
                .accessibilityHidden(true)
            Image(systemName: part.symbol).frame(width: 18).foregroundStyle(.secondary).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) {
                Text(verbatim: part.name)
                Text(verbatim: format.bytes(part.size)).font(.callout).monospacedDigit().foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}

private struct PartStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button { configuration.isOn.toggle() } label: {
            HStack(spacing: 4) {
                configuration.label
                Spacer(minLength: 0)
                if configuration.isOn { Image(systemName: "checkmark").accessibilityHidden(true) }
            }
            .padding(4)
            .contentShape(.rect)
            .background { if configuration.isOn { RoundedRectangle(cornerRadius: 5).fill(.quaternary) } }
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(configuration.isOn ? .isSelected : [])
    }
}

private struct ShowInFolderLabel: View {
    var body: some View {
        Text("Show in Folder", bundle: #bundle, comment: "Button and command. It opens the folder on the phone that a file is in.")
    }
}

/// The commands for these files.
private struct StorageMenu: View {
    let items: [FileItem]
    let model: StorageModel
    let browser: BrowserModel

    var body: some View {
        Button { browser.showInFolder(items[0]) } label: { ShowInFolderLabel() }
            .disabled(items.count != 1)
        Divider()
        Button { browser.copyToMac(items, from: model) } label: { Text(verbatim: CopyText.copyToMac) }
            .disabled(items.isEmpty)
        Divider()
        Button { browser.askToDelete(items, in: model) } label: { Text(verbatim: ChangeText.delete(onMac: false)) }
            .dimmed(items.isEmpty, because: model.whyReadOnly)
    }
}

/// Below the files.
private struct StorageActions: View {
    let model: StorageModel
    let browser: BrowserModel
    let format: ItemFormat

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                status
                Spacer(minLength: 8)
                buttons
            }
            VStack(alignment: .leading, spacing: 6) {
                status
                HStack(spacing: 8) { buttons }
            }
            VStack(alignment: .leading, spacing: 6) {
                status
                buttons
            }
        }
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
    }

    private var status: some View {
        HStack(spacing: 8) {
            Text(verbatim: text).font(.callout).monospacedDigit().foregroundStyle(.secondary)
            if model.hasMore, model.selected.isEmpty {
                Button(action: model.showMore) {
                    Text("Show More", bundle: #bundle, comment: "Button below a list that shows only the largest files. It shows more of them.")
                }
            }
        }
    }

    private var text: String {
        if !model.selected.isEmpty { return StorageText.selected(model.selected, of: model.matching.count, format: format) }
        if model.hasMore { return StorageText.showing(model.files.count, of: model.matching.count) }
        return StorageText.count(model.matching.count, model.matching.size, format: format)
    }

    @ViewBuilder
    private var buttons: some View {
        let items = model.usable
        Button { browser.showInFolder(items[0]) } label: { ShowInFolderLabel() }
            .disabled(items.count != 1)
        Button { browser.copySelection(moves: false) } label: { Text(verbatim: CopyText.copyToMac) }
            .disabled(items.isEmpty)
        Button(role: .destructive) { browser.askToDelete(items, in: model) } label: { Text(verbatim: ChangeText.delete(onMac: false)) }
            .dimmed(items.isEmpty, because: model.whyReadOnly)
    }
}
