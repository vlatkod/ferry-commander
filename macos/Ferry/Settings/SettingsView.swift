// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

struct SettingsView: View {
    let access: FolderAccess
    @Bindable var preferences: BrowsePreferences
    @Bindable var language: AppLanguage
    let openOnConnect: OpenOnConnect
    let wifi: WifiPhoneList
    let samePhones: SamePhones
    let addPhone: () -> Void

    var body: some View {
        Form {
            Section {
                LanguagePicker(language: language)
                Picker(selection: $preferences.appearance) {
                    Text("System", bundle: #bundle, comment: "In Settings: use the language or the appearance of macOS.")
                        .tag(BrowsePreferences.Appearance.system)
                    Text("Light", bundle: #bundle, comment: "In Settings: the light appearance.")
                        .tag(BrowsePreferences.Appearance.light)
                    Text("Dark", bundle: #bundle, comment: "In Settings: the dark appearance.")
                        .tag(BrowsePreferences.Appearance.dark)
                } label: {
                    Text("Appearance", bundle: #bundle, comment: "Setting: light or dark.")
                }
                Picker(selection: importFolder) {
                    Text("None", bundle: #bundle, comment: "In Settings: no folder for imported photos is chosen.").tag(UUID?.none)
                    ForEach(access.folders) { folder in
                        Text(verbatim: SafeText.shown(folder.name)).tag(Optional(folder.id))
                    }
                } label: {
                    Text("Import destination", bundle: #bundle, comment: "Setting: the folder for imported photos.")
                    // Two folders can have the same name. Below, the list says if one can't be used.
                    if let folder = access.folders.first(where: { $0.id == preferences.importFolder }) {
                        Text(verbatim: SafeText.path(folder.path))
                    }
                }
                Picker(selection: $preferences.onTaken) {
                    ForEach(BrowsePreferences.OnTaken.allCases, id: \.self) { choice in
                        Text(verbatim: SettingsText.name(choice)).tag(choice)
                    }
                } label: {
                    Text("When a file already exists", bundle: #bundle, comment: "Setting with the choices Ask every time, Keep Both, Skip and Replace.")
                }
                Toggle(isOn: $preferences.showsHidden) {
                    Text("Show hidden files", bundle: #bundle, comment: "Setting.")
                    Text("Includes files that start with a dot, such as .thumbnails.", bundle: #bundle, comment: "Below the setting “Show hidden files”. “.thumbnails” is a name.")
                }
                OpenOnConnectToggle(openOnConnect: openOnConnect)
            } header: {
                Text("General", bundle: #bundle, comment: "Heading in Settings, and in the inspector above the kind, size and date of a file.")
            }
            FolderAccessSection(access: access)
            WifiPhoneSection(list: wifi, samePhones: samePhones, add: addPhone)
            Section {
            } footer: {
                Text("Freight Commander is free — no account, no ads, no subscription.", bundle: #bundle, comment: "At the end of Settings. “Freight Commander” is the app’s name.")
                    .foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .frame(width: 520)
        .frame(minHeight: 480)
        .keepsFoldersCurrent(access)
    }

    /// The folder may not be on the list any more. Then none is chosen.
    private var importFolder: Binding<UUID?> {
        Binding(
            get: { access.folders.first { $0.id == preferences.importFolder }?.id },
            set: { preferences.importFolder = $0 }
        )
    }
}

enum SettingsText {
    static func name(_ choice: BrowsePreferences.OnTaken) -> String {
        switch choice {
        case .ask: String(localized: "Ask every time", bundle: #bundle, comment: "In Settings: what to do when a file already exists.")
        case .keepBoth: String(localized: "Keep Both", bundle: #bundle, comment: "Button in the conflict dialog. The copy gets another name.")
        case .skip: String(localized: "Skip", bundle: #bundle, comment: "Button in the conflict dialog. The file isn’t copied.")
        case .replace: String(localized: "Replace", bundle: #bundle, comment: "Button in the conflict dialog. The file that is there is gone afterwards.")
        }
    }
}

struct LanguagePicker: View {
    @Bindable var language: AppLanguage

    var body: some View {
        Picker(selection: $language.chosen) {
            Text("System", bundle: #bundle, comment: "In Settings: use the language or the appearance of macOS.").tag(String?.none)
            Divider()
            ForEach(language.available, id: \.self) { Text(verbatim: AppLanguage.name($0)).tag(Optional($0)) }
        } label: {
            Text("Language", bundle: #bundle, comment: "Setting: the language of the app.")
            if language.needsRestart {
                Text("Quit Freight Commander and open it again to see the change.", bundle: #bundle, comment: "Below the setting “Language”. “Freight Commander” is the app’s name.")
            }
        }
    }
}

struct OpenOnConnectToggle: View {
    let openOnConnect: OpenOnConnect

    var body: some View {
        Toggle(isOn: Binding(get: { openOnConnect.isOn }, set: { new in Task { await openOnConnect.set(new) } })) {
            Text("Open Freight Commander when an Android device is connected", bundle: #bundle, comment: "Setting. “Freight Commander” is the app’s name.")
            Text("Freight Commander then starts when you log in, and waits in the menu bar.", bundle: #bundle, comment: "Below the setting “Open Freight Commander when an Android device is connected”.")
        }
        .disabled(openOnConnect.isChanging)
        .onAppear { openOnConnect.refresh() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in openOnConnect.refresh() }
        if openOnConnect.needsApproval {
            LabeledContent {
                Button(action: openOnConnect.openSettings) {
                    Text("Open System Settings…", bundle: #bundle, comment: "Button that opens the list of login items in the System Settings of macOS.")
                }
            } label: {
                Text(verbatim: OpenOnConnect.allowText)
            }
        } else if openOnConnect.hasFailed {
            Text(verbatim: OpenOnConnect.failedText)
        }
    }
}

extension View {
    /// Checks the chosen folders when the view appears, when a drive comes or goes, and
    /// when the user returns from another app, where they may have moved a folder.
    func keepsFoldersCurrent(_ access: FolderAccess) -> some View {
        modifier(FolderRefresher(access: access))
    }
}

private struct FolderRefresher: ViewModifier {
    let access: FolderAccess
    @State private var changes = 0

    func body(content: Content) -> some View {
        let drives = NSWorkspace.shared.notificationCenter
        content
            .task(id: changes) { await access.refresh() }
            .onReceive(drives.publisher(for: NSWorkspace.didMountNotification)) { _ in changes += 1 }
            .onReceive(drives.publisher(for: NSWorkspace.didUnmountNotification)) { _ in changes += 1 }
            .onReceive(drives.publisher(for: NSWorkspace.didRenameVolumeNotification)) { _ in changes += 1 }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                changes += 1
            }
    }
}
