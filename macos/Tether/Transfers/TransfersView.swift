// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// What the popover needs.
@MainActor
struct TransferActions {
    let transfers: TransferList
    let devices: DeviceList
    let copies: CopyStarter

    func name(of transfer: Transfer) -> String {
        devices.lastName(of: transfer.device, saved: transfer.deviceName)
    }
}

/// The button in the toolbar. It shows how far everything is, and whether something is wrong.
struct TransfersButton: View {
    let actions: TransferActions
    @Binding var isOpen: Bool

    var body: some View {
        let transfers = actions.transfers
        let totals = transfers.totals
        let needsLook = totals.failed + totals.asking > 0 || TransferWording.banner(transfers) != nil
        Button { isOpen.toggle() } label: {
            Label {
                TransfersText.title
            } icon: {
                Image(systemName: needsLook ? "exclamationmark.arrow.triangle.2.circlepath" : "arrow.up.arrow.down.circle")
                    .overlay(alignment: .bottom) {
                        if let progress = totals.progress {
                            ProgressView(value: progress)
                                .progressViewStyle(.linear)
                                .controlSize(.mini)
                                .frame(width: 22)
                                .offset(y: 9)
                        }
                    }
            }
        }
        .help(TransfersText.title)
        .accessibilityLabel(TransfersText.title)
        .accessibilityValue(Text(verbatim: TransfersText.summary(totals, needsLook: needsLook)))
        .popover(isPresented: $isOpen, arrowEdge: .bottom) {
            TransfersView(actions: actions)
        }
    }
}

@MainActor
enum TransfersText {
    static var title: Text {
        Text("Transfers", bundle: #bundle, comment: "Button in the toolbar, menu command, and title of the list of files that are copied.")
    }

    static func summary(_ totals: TransferTotals, needsLook: Bool) -> String {
        let count = totals.unfinished == 0 ? "" : inProgress(totals.unfinished)
        guard needsLook else { return count }
        let look = String(localized: "Needs attention", bundle: #bundle, comment: "Spoken by VoiceOver for the button “Transfers”, if something has failed or has to be answered.")
        return count.isEmpty ? look : "\(look), \(count)"
    }

    @ViewBuilder
    static func pauseButton(_ transfers: TransferList) -> some View {
        if transfers.totals.pausable > 0 {
            Button(action: transfers.pauseAll) {
                Text("Pause All", bundle: #bundle, comment: "Button above the list of transfers.")
            }
        } else if transfers.totals.paused > 0 {
            Button(action: transfers.resumeAll) {
                Text("Resume All", bundle: #bundle, comment: "Button above the list of transfers.")
            }
        }
    }

    static func inProgress(_ count: Int) -> String {
        String(localized: "\(count) transfers in progress", bundle: #bundle, comment: "Number of files and folders that are copied or wait for that.")
    }
}

/// All transfers, the newest first (SCR-8).
struct TransfersView: View {
    let actions: TransferActions

    var body: some View {
        let transfers = actions.transfers
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    TransfersText.title
                        .font(.headline)
                        .accessibilityAddTraits(.isHeader)
                    if transfers.totals.unfinished > 0 {
                        Text(verbatim: TransfersText.inProgress(transfers.totals.unfinished))
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer()
                buttons
            }
            .padding(12)
            Divider()
            if let banner = TransferWording.banner(transfers) {
                TransferBanner(banner: banner, tryAgain: transfers.start)
                Divider()
            }
            if transfers.items.isEmpty {
                empty
            } else {
                List(transfers.items) { item in
                    TransferRow(item: item, actions: actions)
                }
                .listStyle(.plain)
            }
        }
        .frame(width: 460, height: 420)
    }

    @ViewBuilder
    private var buttons: some View {
        let transfers = actions.transfers
        TransfersText.pauseButton(transfers)
        Button(action: transfers.clearCompleted) {
            Text("Clear Completed", bundle: #bundle, comment: "Button that takes finished transfers off the list.")
        }
        .disabled(transfers.totals.clearable == 0)
    }

    private var empty: some View {
        VStack(spacing: 6) {
            Text("No transfers yet", bundle: #bundle, comment: "Shown in place of the list of transfers.")
                .font(.headline)
            Text("Copies you start will appear here.", bundle: #bundle, comment: "Below “No transfers yet”.")
                .foregroundStyle(.secondary)
        }
        .multilineTextAlignment(.center)
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct TransferBanner: View {
    let banner: TransferWording.Banner
    let tryAgain: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .accessibilityHidden(true)
            Text(verbatim: banner.text)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            Spacer(minLength: 8)
            if banner.canTryAgain { Button(action: tryAgain) { TryAgainLabel() } }
        }
        .controlSize(.small)
        .padding(12)
    }
}

/// One transfer. Only this view reads the item, so only this row is drawn again.
struct TransferRow: View {
    let item: TransferItem
    let actions: TransferActions
    @State private var details: [TransferWording.Detail]?

    /// More would only make the row endless. The first ones usually say what is wrong.
    private static let shownDetails = 10

    var body: some View {
        let transfer = item.transfer
        let wording = TransferWording()
        let device = actions.name(of: transfer)
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: symbol(transfer))
                    .foregroundStyle(transfer.state == .failed ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
                    .frame(width: 20)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: item.name)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(Text(verbatim: item.name))
                    if !transfer.isFinished, transfer.totalBytes > 0 {
                        ProgressView(value: min(1, Double(transfer.bytes) / Double(transfer.totalBytes)))
                            .controlSize(.small)
                            .accessibilityHidden(true)
                    }
                    Text(verbatim: wording.status(item, device: device, status: actions.devices.status(of: transfer.device)))
                        .monospacedDigit()
                        .font(.callout)
                        .foregroundStyle(transfer.state == .failed ? .primary : .secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(verbatim: TransferWording.destination(transfer, device: device))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    ForEach(wording.notes(transfer), id: \.self) { note in
                        Text(verbatim: note)
                            .font(.callout)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .accessibilityElement(children: .combine)
                Spacer(minLength: 4)
                buttons(transfer)
            }
            if TransferWording.hasDetails(transfer) { detailList(wording, transfer) }
        }
        .padding(.vertical, 4)
    }

    /// Which way it goes, or how it ended. Never told by the colour alone (A11Y-3).
    private func symbol(_ transfer: Transfer) -> String {
        switch transfer.state {
        case .done: "checkmark.circle"
        case .failed: "exclamationmark.triangle.fill"
        case .canceled: "xmark.circle"
        case .asking, .earlierCopyMissing: "questionmark.circle"
        default: transfer.isToDevice ? "arrow.up.circle" : "arrow.down.circle"
        }
    }

    @ViewBuilder
    private func buttons(_ transfer: Transfer) -> some View {
        let transfers = actions.transfers
        HStack(spacing: 6) {
            if transfer.needsFolder {
                Button { Task { await actions.copies.chooseFolder(for: item) } } label: {
                    Text("Choose Folder…", bundle: #bundle, comment: "Button that opens the macOS dialog for choosing a folder.")
                }
            }
            if transfer.canPause {
                RowButton(symbol: "pause.fill", name: item.name, title: .pause) { transfers.pause([item]) }
            } else if transfer.state == .paused {
                RowButton(symbol: "play.fill", name: item.name, title: .resume) { transfers.resume([item]) }
            } else if transfer.canRetry {
                RowButton(symbol: "arrow.clockwise", name: item.name, title: .retry) { transfers.retry([item]) }
            }
            if transfer.isFinished {
                RowButton(symbol: "xmark", name: item.name, title: .remove) { transfers.clear([item]) }
            } else {
                RowButton(symbol: "xmark", name: item.name, title: .cancel) { transfers.cancel([item]) }
            }
        }
        .controlSize(.small)
    }

    @ViewBuilder
    private func detailList(_ wording: TransferWording, _ transfer: Transfer) -> some View {
        // Not a `DisclosureGroup`: a list would make rows of their own out of the lines.
        Button {
            details = details == nil ? actions.transfers.details(item).map(wording.lines) ?? [] : nil
        } label: {
            Label {
                Text("Details", bundle: #bundle, comment: "Opens a list of the files that weren’t copied or moved completely.")
            } icon: {
                Image(systemName: details == nil ? "chevron.forward" : "chevron.down")
                    .imageScale(.small)
            }
            .font(.callout)
        }
        .buttonStyle(.plain)
        .accessibilityValue(details == nil
            ? Text("Collapsed", bundle: #bundle, comment: "Spoken by VoiceOver for the button “Details”.")
            : Text("Expanded", bundle: #bundle, comment: "Spoken by VoiceOver for the button “Details”. It means that the details are shown."))
        .padding(.leading, 30)
        // The lines are from one moment. After “Retry” they would be wrong.
        .onChange(of: count(transfer)) { details = nil }
        if let details {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(details.prefix(Self.shownDetails).enumerated()), id: \.offset) { _, line in
                    VStack(alignment: .leading, spacing: 1) {
                        Text(verbatim: line.path)
                            .lineLimit(2)
                            .truncationMode(.middle)
                            .help(Text(verbatim: line.path))
                        Text(verbatim: line.text)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .accessibilityElement(children: .combine)
                }
                let more = count(transfer) - min(details.count, Self.shownDetails)
                if more > 0 {
                    Text("and \(more) more", bundle: #bundle, comment: "Below a list of files that isn’t complete.")
                        .foregroundStyle(.secondary)
                }
            }
            .font(.callout)
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
            .padding(.leading, 30)
        }
    }

    private func count(_ transfer: Transfer) -> Int {
        Int(clamping: transfer.failed) + Int(clamping: transfer.kept) + Int(clamping: transfer.leftovers)
    }
}

private struct RowButton: View {
    enum Title { case pause, resume, retry, cancel, remove }

    let symbol: String
    let name: String
    let title: Title
    let action: () -> Void

    var body: some View {
        Button(action: action) { Image(systemName: symbol).frame(width: 14) }
            .buttonStyle(.borderless)
            .help(text)
            .accessibilityLabel(text)
            // The name tells the same buttons of many rows apart.
            .accessibilityValue(Text(verbatim: name))
    }

    private var text: Text {
        switch title {
        case .pause: Text("Pause", bundle: #bundle, comment: "Button of a transfer.")
        case .resume: Text("Resume", bundle: #bundle, comment: "Button of a transfer that was paused.")
        case .retry: Text("Retry", bundle: #bundle, comment: "Button of a transfer that has failed.")
        case .cancel: Text("Cancel", bundle: #bundle, comment: "Button that ends a transfer.")
        case .remove: Text("Remove from List", bundle: #bundle, comment: "Button of a finished transfer. The files stay.")
        }
    }
}
