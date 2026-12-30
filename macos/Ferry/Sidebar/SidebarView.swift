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
                if devices.isEmpty, browser.devices.away.isEmpty {
                    Text("Looking for devices…", bundle: #bundle, comment: "In the sidebar while no phone is connected.")
                        .foregroundStyle(.secondary)
                }
                ForEach(devices, id: \.id) { device in
                    DeviceRows(device: device, browser: browser)
                }
                ForEach(browser.devices.away, id: \.id) { AwayRow(name: browser.devices.name(of: $0)).tag(BrowserModel.Place.device($0.id)) }
                Button(action: browser.showAddPhone) { WifiText.add }
                    .buttonStyle(.borderless)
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
                Button { Task { await browser.chooseFolder() } } label: { ChooseFolderLabel() }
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
                    if storages.count == 1 { StorageMeter(storage: storages[0]) { open(storages[0]) } }
                }
            } icon: {
                Image(systemName: "smartphone")
            }
            .accessibilityElement(children: .combine)
            .modifier(StorageAction(name: storages.count == 1 ? name : nil) { open(storages[0]) })
            Spacer(minLength: 0)
            if browser.devices.canEject(device.id) {
                Button {
                    browser.eject(device.id)
                } label: {
                    Image(systemName: device.isOverWifi ? "xmark.circle.fill" : "eject.fill")
                }
                .buttonStyle(.borderless)
                .help(EjectText.text(name, isOverWifi: device.isOverWifi))
                .accessibilityLabel(EjectText.text(name, isOverWifi: device.isOverWifi))
            }
        }
        .tag(BrowserModel.Place.device(device.id))

        if let shares = browser.devices.shares(of: device.id), shares != .allFiles {
            Button { browser.showSharingHelp(device.id) } label: {
                Label { Text(verbatim: SharingText.short(shares)) } icon: { Image(systemName: "lock") }
                    .font(.caption)
            }
            .buttonStyle(.borderless)
            .help(Text(verbatim: SharingText.title(name, shares)))
            .accessibilityHint(Text(verbatim: SharingText.showAll))
            .padding(.leading, 16)
        }

        if storages.count > 1 {
            ForEach(storages, id: \.id) { storage in
                StorageRow(storage: storage) { open(storage) }
                    .tag(place(storage))
                    .padding(.leading, 16)
            }
        }
    }

    private func open(_ storage: DeviceStorage) {
        browser.showStorage(storage, of: device.id, quick: storage.isLow ? .large : nil)
    }

    private var status: String? {
        browser.devices.isEjecting(device.id)
            ? EjectText.ejecting(isOverWifi: device.isOverWifi)
            : DeviceWording.shortStatus(device.status) ?? (device.isOverWifi ? WifiText.viaWifi : nil)
    }

    private func place(_ storage: DeviceStorage) -> BrowserModel.Place {
        PhoneFolder(top: storage.id, of: device.id).map { .folder($0) } ?? .device(device.id)
    }
}

/// A phone that was added over Wi-Fi and isn't connected.
private struct AwayRow: View {
    let name: String

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: name).lineLimit(1).truncationMode(.middle).help(Text(verbatim: name))
                Text(verbatim: WifiText.openToConnect).font(.caption).fixedSize(horizontal: false, vertical: true)
            }
        } icon: {
            Image(systemName: "smartphone")
        }
        .foregroundStyle(.secondary)
        .accessibilityElement(children: .combine)
    }
}

enum EjectText {
    /// Nothing can be unplugged without a cable, so a phone over Wi-Fi is only disconnected.
    static func ejecting(isOverWifi: Bool) -> String {
        if isOverWifi {
            return String(localized: "Disconnecting…", bundle: #bundle, comment: "State of a phone over Wi-Fi, below its name in the sidebar.")
        }
        return String(localized: "Ejecting…", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
    }

    static func text(_ name: String, isOverWifi: Bool) -> Text {
        isOverWifi ? Text(
            "Disconnect \(SafeText.quoted(name))", bundle: #bundle,
            comment: "Button and menu command that end the connection over Wi-Fi. The variable is the name of the phone."
        ) : Text(
            "Eject \(SafeText.quoted(name))", bundle: #bundle,
            comment: "Button and menu command. Afterwards, the phone can be unplugged. The variable is its name."
        )
    }
}

private struct StorageRow: View {
    let storage: DeviceStorage
    let open: () -> Void

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: DeviceWording.name(storage))
                    .lineLimit(1)
                    .truncationMode(.middle)
                StorageMeter(storage: storage, open: open)
            }
        } icon: {
            Image(systemName: storage.isRemovable ? "sdcard" : "internaldrive")
        }
        .accessibilityElement(children: .combine)
        .modifier(StorageAction(name: DeviceWording.name(storage), open: open))
    }
}

/// VoiceOver reads the row as one, so the click on the meter is an action of that.
private struct StorageAction: ViewModifier {
    /// `nil` without an action.
    let name: String?
    let open: () -> Void

    func body(content: Content) -> some View {
        if let name {
            content.accessibilityAction(named: Text(verbatim: StorageText.open(name)), open)
        } else {
            content
        }
    }
}

/// How full a storage is. A click shows with what.
private struct StorageMeter: View {
    let storage: DeviceStorage
    let open: () -> Void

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
            if storage.isLow {
                Label { Text(verbatim: StorageText.almostFull) } icon: { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange).accessibilityHidden(true) }
                    .font(.caption)
            }
        }
        .contentShape(.rect)
        .onTapGesture(perform: open)
        .help(Text(verbatim: storage.isLow ? StorageText.seeLarge : StorageText.open(DeviceWording.name(storage))))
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
                Text(verbatim: DeviceWording.cannotList)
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
