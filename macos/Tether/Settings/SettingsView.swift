// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

struct SettingsView: View {
    let access: FolderAccess

    var body: some View {
        Form {
            FolderAccessSection(access: access)
        }
        .formStyle(.grouped)
        .frame(width: 520)
        .frame(minHeight: 240)
        .keepsFoldersCurrent(access)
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
