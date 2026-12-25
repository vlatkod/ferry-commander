// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The connected phones with their storages, and the folders that most people look for.
struct SidebarView: View {
    let browser: BrowserModel

    var body: some View {
        let devices = browser.devices.devices
        List(selection: Binding(
            get: { browser.place },
            // Clicking the empty area must not close the folder.
            set: { if let place = $0 { browser.go(to: place) } }
        )) {
            Section {
                if devices.isEmpty {
                    Text("Looking for devices…", bundle: #bundle, comment: "In the sidebar while no phone is connected.")
                        .foregroundStyle(.secondary)
                }
                ForEach(devices, id: \.id) { device in
                    DeviceRows(device: device, browser: browser)
                }
            } header: {
                Text("Devices", bundle: #bundle, comment: "Heading in the sidebar above the connected phones.")
            }

            ForEach(devices, id: \.id) { device in
                if let shortcuts = browser.shortcuts.shortcuts[device.id], !shortcuts.isEmpty {
                    Section {
                        ForEach(shortcuts) { shortcut in
                            Label { Text(verbatim: shortcut.kind.name) } icon: { Image(systemName: shortcut.kind.symbol) }
                                .tag(BrowserModel.Place.folder(shortcut.folder))
                        }
                    } header: {
                        if devices.count > 1 {
                            Text(
                                "Favorites on \(SafeText.quoted(browser.devices.name(of: device)))",
                                bundle: #bundle,
                                comment: "Heading in the sidebar above folders such as Camera, if several phones are connected. The variable is the name of a phone."
                            )
                        } else {
                            Text("Favorites", bundle: #bundle, comment: "Heading in the sidebar above folders such as Camera.")
                        }
                    }
                }
            }

            Section {
                ForEach(browser.access.folders) { folder in
                    Label { Text(verbatim: SafeText.shown(folder.name)).lineLimit(1).truncationMode(.middle) } icon: { Image(systemName: "folder") }
                        .help(Text(verbatim: SafeText.path(folder.path)))
                        .tag(BrowserModel.Place.mac(MacFolder(root: folder.id)))
                }
                Button { Task { await browser.pane.chooseFolder() } } label: { ChooseFolderLabel() }
                    .buttonStyle(.borderless)
            } header: {
                Text(verbatim: SidebarText.thisMac)
            }
        }
        .listStyle(.sidebar)
        .safeAreaInset(edge: .bottom) {
            if browser.devices.hasProblem, !devices.isEmpty {
                DiscoveryProblem(tryAgain: browser.devices.tryAgain)
                    .padding(12)
            }
        }
    }
}

enum SidebarText {
    static var thisMac: String {
        String(localized: "This Mac", bundle: #bundle, comment: "Heading in the sidebar above the folders that the user chose. Also below the name of such a folder in the title of the window.")
    }
}

/// A phone and, if it has several, its storages.
private struct DeviceRows: View {
    let device: Device
    let browser: BrowserModel

    var body: some View {
        let storages = browser.devices.storages(of: device.id)
        let name = browser.devices.name(of: device)
        HStack(spacing: 4) {
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: name)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(Text(verbatim: name))
                    if let status = status {
                        Text(verbatim: status)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    if storages.count == 1 { StorageMeter(storage: storages[0]) }
                }
            } icon: {
                Image(systemName: "smartphone")
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 0)
            if browser.devices.canEject(device.id) {
                Button {
                    browser.eject(device.id)
                } label: {
                    Image(systemName: "eject.fill")
                }
                .buttonStyle(.borderless)
                .help(EjectText.text(name))
                .accessibilityLabel(EjectText.text(name))
            }
        }
        .tag(BrowserModel.Place.device(device.id))

        if storages.count > 1 {
            ForEach(storages, id: \.id) { storage in
                StorageRow(storage: storage)
                    .tag(place(storage))
                    .padding(.leading, 16)
            }
        }
    }

    private var status: String? {
        browser.devices.isEjecting(device.id)
            ? EjectText.ejecting
            : DeviceWording.shortStatus(device.status)
    }

    private func place(_ storage: DeviceStorage) -> BrowserModel.Place {
        guard let top = try? DevicePath(text: "/") else { return .device(device.id) }
        return .folder(PhoneFolder(device: device.id, storage: storage.id, path: top))
    }
}

enum EjectText {
    static var ejecting: String {
        String(localized: "Ejecting…", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
    }

    static func text(_ name: String) -> Text {
        Text(
            "Eject \(SafeText.quoted(name))", bundle: #bundle,
            comment: "Button and menu command. Afterwards, the phone can be unplugged. The variable is its name."
        )
    }
}

private struct StorageRow: View {
    let storage: DeviceStorage

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: DeviceWording.name(storage))
                    .lineLimit(1)
                    .truncationMode(.middle)
                StorageMeter(storage: storage)
            }
        } icon: {
            Image(systemName: storage.isRemovable ? "sdcard" : "internaldrive")
        }
        .accessibilityElement(children: .combine)
    }
}

private struct StorageMeter: View {
    let storage: DeviceStorage

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ProgressView(value: used)
                .progressViewStyle(.linear)
                .controlSize(.small)
                .accessibilityHidden(true)
            Text(verbatim: DeviceWording.freeSpace(storage))
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var used: Double {
        guard storage.capacity > 0 else { return 0 }
        return 1 - Double(min(storage.free, storage.capacity)) / Double(storage.capacity)
    }
}

/// macOS itself has a problem, so the list of phones may be wrong.
struct DiscoveryProblem: View {
    let tryAgain: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label {
                Text(
                    "macOS can’t list USB devices right now.", bundle: #bundle,
                    comment: "Shown near the connected phones, or in place of them."
                )
                .fixedSize(horizontal: false, vertical: true)
            } icon: {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                    .accessibilityHidden(true)
            }
            Button(action: tryAgain) { TryAgainLabel() }
        }
        .font(.callout)
    }
}
