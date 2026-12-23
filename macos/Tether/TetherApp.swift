// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

@main
struct TetherApp: App {
    @State private var access = FolderAccess(store: FolderStore(defaults: .standard), chooser: FolderPanel())

    var body: some Scene {
        Window(Text(verbatim: "Tether"), id: "main") {
            WaitingView()
                .frame(minWidth: 640, minHeight: 480)
        }
        .defaultSize(width: 960, height: 640)
        .windowResizability(.contentMinSize)

        Settings {
            SettingsView(access: access)
        }
    }
}
