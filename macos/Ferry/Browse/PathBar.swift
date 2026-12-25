// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The folders on the way to the one that is shown. Clicking one opens it.
struct PathBar: NSViewRepresentable {
    let names: [String]
    let symbol: String
    let open: (Int) -> Void

    func makeCoordinator() -> PathBarController {
        PathBarController()
    }

    func makeNSView(context: Context) -> NSPathControl {
        context.coordinator.control
    }

    func updateNSView(_: NSPathControl, context: Context) {
        context.coordinator.show(names, symbol: symbol, open: open)
    }
}

@MainActor
final class PathBarController: NSObject {
    let control = NSPathControl()
    private var names: [String] = []
    private var symbol = ""
    private var open: ((Int) -> Void)?

    override init() {
        super.init()
        control.pathStyle = .standard
        control.isEditable = false
        control.focusRingType = .default
        control.backgroundColor = .clear
        control.target = self
        control.action = #selector(clicked)
        // It shortens its items when there is no room, instead of widening the window.
        control.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        control.setContentHuggingPriority(.defaultLow, for: .horizontal)
        control.setAccessibilityLabel(String(
            localized: "Path", bundle: #bundle, comment: "Spoken by VoiceOver for the row of folders above the file list."
        ))
    }

    func show(_ names: [String], symbol: String, open: @escaping (Int) -> Void) {
        self.open = open
        guard names != self.names || symbol != self.symbol || control.pathItems.isEmpty else { return }
        self.names = names
        self.symbol = symbol
        control.pathItems = names.enumerated().map { index, name in
            let item = NSPathControlItem()
            item.title = name
            item.image = index == 0
                ? NSImage(systemSymbolName: symbol, accessibilityDescription: nil)?
                    .withSymbolConfiguration(.init(pointSize: 12, weight: .regular))
                : NSWorkspace.shared.icon(for: .folder)
            return item
        }
    }

    @objc private func clicked() {
        guard let item = control.clickedPathItem,
              let index = control.pathItems.firstIndex(where: { $0 === item || $0.isEqual(item) })
        else { return }
        open?(index)
    }
}
