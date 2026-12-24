// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit

/// The standard macOS dialog, the same in both versions of the app (ACC-6). In the App
/// Store version, choosing a folder here is what makes macOS give access to it.
struct FolderPanel: FolderChooser {
    func chooseFolder(_ request: FolderChoiceRequest) async -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.message = request.message
        panel.prompt = String(
            localized: "Choose",
            bundle: #bundle,
            comment: "Button in the macOS dialog for choosing a folder."
        )
        if let path = request.wanted?.path {
            panel.directoryURL = URL(filePath: path, directoryHint: .isDirectory)
        }

        return await run(panel) ? panel.url : nil
    }

    func chooseFiles() async -> [URL] {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        // A link is copied as what it is, or not at all, but never as something else.
        panel.resolvesAliases = false
        panel.prompt = String(
            localized: "Copy", bundle: #bundle,
            comment: "Button in the macOS dialog for choosing files. It copies them to the phone."
        )
        return await run(panel) ? panel.urls : []
    }

    private func run(_ panel: NSOpenPanel) async -> Bool {
        let response = if let window = NSApp.keyWindow ?? NSApp.mainWindow {
            await panel.beginSheetModal(for: window)
        } else {
            await panel.begin()
        }
        return response == .OK
    }
}
