// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The symbol in the menu bar. It shows how far everything is, and whether something is wrong.
struct MenuBarLabel: View {
    let transfers: TransferList

    var body: some View {
        let totals = transfers.totals
        let needsLook = totals.failed + totals.asking > 0 || TransferWording.banner(transfers) != nil
        HStack {
            Image(nsImage: Self.symbol(totals, needsLook: needsLook))
            if let text = Self.progress(totals) { Text(verbatim: text).monospacedDigit() }
        }
    }

    /// The menu bar takes only an image and a title, and no other accessibility than that of the
    /// image. So VoiceOver gets all that it says from there.
    static func symbol(_ totals: TransferTotals, needsLook: Bool) -> NSImage {
        let summary = TransfersText.summary(totals, needsLook: needsLook)
        let text = summary.isEmpty ? "Freight Commander" : "Freight Commander, \(summary)"
        if needsLook, let symbol = NSImage(systemSymbolName: "exclamationmark.arrow.triangle.2.circlepath", accessibilityDescription: text) {
            return symbol
        }
        let symbol = NSImage(resource: .menuBarSymbol).copy() as! NSImage
        symbol.accessibilityDescription = text
        return symbol
    }

    /// Never 100 %, because something is still to be done.
    static func progress(_ totals: TransferTotals, locale: Locale = .current) -> String? {
        guard totals.working > 0, let progress = totals.progress else { return nil }
        return min(progress, 0.99).formatted(.percent.precision(.fractionLength(0)).rounded(rule: .down).locale(locale))
    }
}

/// What opens below the symbol (SCR-12). It works without the main window.
struct MenuBarView: View {
    let browser: BrowserModel
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openSettings) private var openSettings

    static let mostTransfers = 3

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            heading(Text("Devices", bundle: #bundle, comment: "Heading in the sidebar above the connected phones."))
            devices
            Divider()
            transfers
            Divider()
            VStack(alignment: .leading, spacing: 2) {
                command(BrowserText.importPhotos, act: browser.showImportInWindow)
                    .disabled(browser.importSource == nil)
                command(WifiText.add, act: browser.showAddPhoneFromMenuBar)
                command(Text("Show All Transfers", bundle: #bundle, comment: "Command of the menu bar item."), act: browser.showTransfers)
                command(Text("Open Freight Commander Window", bundle: #bundle, comment: "Command of the menu bar item. “Freight Commander” is the app’s name."), act: browser.showWindow)
                command(Text("Settings…", bundle: #bundle, comment: "Command of the menu bar item.")) {
                    NSApp?.activate()
                    openSettings()
                }
            }
        }
        .padding(12)
        .frame(width: 320)
    }

    // MARK: Devices

    @ViewBuilder
    private var devices: some View {
        let list = browser.devices
        if list.devices.isEmpty, list.away.isEmpty {
            Text("No device connected", bundle: #bundle, comment: "In the menu bar item, in place of the names of phones.")
                .foregroundStyle(.secondary)
        }
        ForEach(list.devices + list.away, id: \.id) { device in
            let name = list.name(of: device)
            HStack(spacing: 8) {
                Image(systemName: "smartphone")
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: name).lineLimit(1).truncationMode(.middle)
                    ForEach(Self.lines(device, isEjecting: list.isEjecting(device.id)), id: \.self) { line in
                        Text(verbatim: line).font(.callout).foregroundStyle(.secondary)
                            .lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    }
                }
                .accessibilityElement(children: .combine)
                Spacer(minLength: 4)
                if list.canEject(device.id) {
                    Button {
                        dismiss()
                        browser.ejectFromMenuBar(device.id)
                    } label: {
                        Image(systemName: device.isOverWifi ? "xmark.circle.fill" : "eject.fill")
                    }
                    .buttonStyle(.borderless)
                    .help(EjectText.text(name, isOverWifi: device.isOverWifi))
                    .accessibilityLabel(EjectText.text(name, isOverWifi: device.isOverWifi))
                }
            }
        }
    }

    static func lines(_ device: Device, isEjecting: Bool) -> [String] {
        if isEjecting { return [EjectText.ejecting(isOverWifi: device.isOverWifi)] }
        if case .ready(let storages) = device.status {
            return (device.isOverWifi ? [WifiText.viaWifi] : []) + storages.map { DeviceWording.freeSpace($0) }
        }
        return DeviceWording.shortStatus(device.status).map { [$0] } ?? []
    }

    // MARK: Transfers

    @ViewBuilder
    private var transfers: some View {
        let list = browser.transfers
        let totals = list.totals
        HStack {
            heading(TransfersText.title)
            Spacer()
            TransfersText.pauseButton(list)
                .controlSize(.small)
        }
        if let banner = TransferWording.banner(list) {
            Text(verbatim: banner.text).font(.callout).fixedSize(horizontal: false, vertical: true)
        }
        if totals.unfinished == 0 {
            Text("No transfers in progress", bundle: #bundle, comment: "In the menu bar item, in place of the names of files.")
                .foregroundStyle(.secondary)
        } else {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: TransfersText.inProgress(totals.unfinished)).font(.callout)
                if let progress = totals.progress {
                    ProgressView(value: progress)
                        .accessibilityLabel(Text("Overall progress", bundle: #bundle, comment: "Spoken by VoiceOver for a bar in the menu bar item."))
                }
            }
            let shown = list.mostImportant(Self.mostTransfers)
            ForEach(shown) { MenuBarTransfer(item: $0, actions: browser.transferActions) }
            if totals.unfinished > shown.count {
                Text("and \(totals.unfinished - shown.count) more", bundle: #bundle, comment: "Below a list of files that isn’t complete.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        if totals.failed > 0 {
            Label {
                Text(verbatim: Self.failed(totals.failed))
            } icon: {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange).accessibilityHidden(true)
            }
            .font(.callout)
        }
    }

    static func failed(_ count: Int) -> String {
        String(localized: "\(count) transfers have failed", bundle: #bundle, comment: "In the menu bar item.")
    }

    // MARK: Parts

    private func heading(_ text: Text) -> some View {
        text.font(.headline).accessibilityAddTraits(.isHeader)
    }

    private func command(_ label: Text, act: @escaping () -> Void) -> some View {
        MenuBarCommand(label: label) {
            dismiss()
            act()
        }
    }
}

private struct MenuBarCommand: View {
    let label: Text
    let act: () -> Void
    @FocusState private var isFocused: Bool

    var body: some View {
        Button(action: act) {
            label.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
        }
        .buttonStyle(MenuBarCommandStyle(isFocused: isFocused))
        .focused($isFocused)
    }
}

/// Looks like a command in a menu.
private struct MenuBarCommandStyle: ButtonStyle {
    let isFocused: Bool

    func makeBody(configuration: Configuration) -> some View { Row(configuration: configuration, isFocused: isFocused) }

    private struct Row: View {
        let configuration: Configuration
        let isFocused: Bool
        @Environment(\.isEnabled) private var isEnabled
        @State private var isHovered = false

        var body: some View {
            configuration.label
                .padding(.horizontal, 6)
                .padding(.vertical, 4)
                .foregroundStyle(isEnabled ? .primary : .tertiary)
                .background(.quaternary.opacity(isEnabled && (isHovered || isFocused || configuration.isPressed) ? 1 : 0), in: RoundedRectangle(cornerRadius: 5))
                .onHover { isHovered = $0 }
        }
    }
}

/// Only this view reads the item, so only this row is drawn again.
private struct MenuBarTransfer: View {
    let item: TransferItem
    let actions: TransferActions

    var body: some View {
        let transfer = item.transfer
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: item.name).lineLimit(1).truncationMode(.middle)
            if transfer.totalBytes > 0 {
                ProgressView(value: min(1, Double(transfer.bytes) / Double(transfer.totalBytes)))
                    .controlSize(.small)
                    .accessibilityHidden(true)
            }
            Text(verbatim: TransferWording().status(item, device: actions.name(of: transfer), status: actions.devices.status(of: transfer.device)))
                .font(.callout)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .lineLimit(2)
        }
        .accessibilityElement(children: .combine)
    }
}
