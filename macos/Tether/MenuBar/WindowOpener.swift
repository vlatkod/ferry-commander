// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Hands the action that opens the main window to the parts of the app that aren't views. The
/// menus exist from the start and also while no window is open.
struct WindowOpener: Commands {
    let browser: BrowserModel
    @Environment(\.openWindow) private var openWindow

    static let mainWindow = "main"

    var body: some Commands {
        let _ = browser.openWindow = { [openWindow] in openWindow(id: Self.mainWindow) }
        EmptyCommands()
    }
}
