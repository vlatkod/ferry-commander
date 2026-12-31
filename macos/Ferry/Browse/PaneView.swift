// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// What a pane knows about the one next to it.
@MainActor
struct PaneNeighbor {
    /// The keyboard and the commands are about this pane, not about the other one.
    let isActive: Bool
    let isFirst: Bool
    /// Items can be copied from this pane to the other one.
    let canCopy: Bool
    /// Items can be copied from the other pane to this one.
    let canReceive: Bool
    /// Why items can't be copied to the other pane, or not moved, if a phone shares too little.
    var whyNotCopy: String?
    var whyNotMove: String?
    let copy: (_ items: [FileItem], _ moves: Bool) -> Void
    /// Makes this pane the active one.
    let activate: () -> Void
}

/// One file pane: the path, the files or what is in their place, and a line about them.
struct PaneView: View {
    let pane: PaneModel
    let devices: DeviceList
    let preferences: BrowsePreferences
    let copies: CopyStarter
    let changes: FileChanges
    #if HOMEBREW
        let fix: FixConnection
    #endif
    /// `nil` if this is the only pane.
    var neighbor: PaneNeighbor?
    var focus = ListFocus()
    /// Opens the window for adding a phone over Wi-Fi.
    var addPhone: () -> Void = {}
    /// Explains how to share all files.
    var showAllFiles: () -> Void = {}
    /// `nil` if the user has closed the strip.
    var hideStrip: (() -> Void)?
    /// `nil` if there is enough space, or the user has closed the hint.
    var lowSpace: LowSpace?

    var body: some View {
        let screen = pane.screen
        VStack(spacing: 0) {
            if let neighbor { ActiveMark(isActive: neighbor.isActive) }
            // Next to another one, it stays when it is empty, so that the lists begin at the
            // same height.
            if !pane.pathNames.isEmpty || neighbor != nil {
                PathBar(names: pane.pathNames, symbol: pane.isOnMac ? "folder" : "smartphone") {
                    neighbor?.activate()
                    pane.openAncestor($0)
                }
                .padding(.horizontal, 8)
                .frame(minHeight: 28)
                Divider()
            }
            if let notice = pane.notice {
                NoticeBar(notice: notice, tryAgain: pane.tryAgain)
                Divider()
            }
            if let lowSpace {
                LowSpaceStrip(low: lowSpace)
                Divider()
            }
            if pane.shares != .allFiles, let hideStrip, let name = pane.deviceName {
                SharingStrip(name: name, shares: pane.shares, showAll: showAllFiles, hide: hideStrip)
                Divider()
            }
            content(screen)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            if let contents = pane.contents, pane.isOnMac ? !contents.isUnavailable : pane.storage != nil {
                Divider()
                PaneStatusBar(contents: contents, free: pane.free)
            }
        }
    }

    @ViewBuilder
    private func content(_ screen: PaneModel.Screen) -> some View {
        if let message = message(screen) {
            let canAct = message.action != nil && !message.isActionOff && !isChecking
            PaneArea(
                label: message.title, focus: focus, actions: actions,
                act: canAct ? { act(message.action) } : nil,
                content: PaneMessageView(message: message, isWaiting: isChecking) { act(message.action) }
            )
        } else if screen == .waiting {
            PaneArea(
                label: WaitingView.title, focus: focus, actions: actions,
                act: devices.hasProblem ? { devices.tryAgain() } : nil, content: waiting
            )
        } else if let contents = pane.contents {
            FileView(
                contents: contents,
                title: pane.pathNames.last ?? "",
                viewMode: preferences.viewMode,
                actions: actions,
                focus: focus,
                autosaveName: neighbor?.isFirst == true ? "files.leading" : "files"
            )
            .overlay {
                if contents.shown.isEmpty, !contents.isSettled { LoadingView() }
            }
        } else {
            PaneArea(label: LoadingView.title, focus: focus, actions: actions, act: nil, content: LoadingView())
        }
    }

    private var waiting: some View {
        // Scrolls only if large text or a small window needs it.
        ViewThatFits(in: .vertical) {
            waitingTexts
            ScrollView { waitingTexts }
        }
    }

    private var waitingTexts: some View {
        VStack(spacing: 0) {
            WaitingView(addPhone: addPhone)
            if devices.hasProblem {
                DiscoveryProblem(tryAgain: devices.tryAgain)
                    .padding(.bottom, 24)
            }
        }
    }

    /// What can be done with the files, or with the folder while it is empty.
    var actions: FileActions {
        var actions = FileActions(open: { pane.open($0) }, sort: { pane.sort = $0 })
        // Only what can be seen can be copied, and only a folder that was read gets files.
        guard let contents = pane.contents, let place = pane.placeForCopies else { return actions }
        func target(_ item: FileItem?) -> FolderPlace? { item.map { place.folder($0) } ?? place }
        let whyReadOnly = pane.whyReadOnly
        if whyReadOnly != nil { actions.showAllFiles = showAllFiles }
        actions.whyReadOnly = whyReadOnly
        if let neighbor, neighbor.canCopy || neighbor.whyNotCopy != nil {
            actions.copyToOther = neighbor.copy
            actions.whyNotCopy = neighbor.whyNotCopy
            actions.whyNotMove = neighbor.whyNotMove
        }
        actions.accepts = { whyReadOnly == nil && CopyStarter.canCopy(from: $0, to: place) }
        actions.copyItemsHere = { items, source, item in
            guard let target = target(item) else { return }
            Task { await copies.copy(items, from: source, to: target, moves: false) }
        }
        actions.isOnMac = pane.isOnMac
        actions.makeFolder = { changes.askForFolder(in: pane) }
        actions.rename = { changes.askForName(of: $0, in: pane) }
        actions.delete = { changes.askToDelete($0, in: pane) }
        switch place {
        case .phone(let folder):
            actions.copyToMac = { items, moves in Task { await copies.copyToMac(items, from: folder, moves: moves) } }
            if whyReadOnly == nil {
                actions.copyHere = { files, item in
                    guard let target = target(item)?.phone else { return }
                    Task { await copies.copy(files, into: target) }
                }
            }
            actions.deliver = { item, place in try await copies.deliver(item, from: folder, to: place) }
        case .mac:
            // The queue can't copy from the Mac to the Mac, and the Finder can.
            actions.fileOnMac = { [weak contents] in contents?.file($0) }
        }
        return actions
    }

    func message(_ screen: PaneModel.Screen) -> PaneMessage? {
        let name = pane.deviceName ?? ""
        #if HOMEBREW
            if screen == .device(.inUse), let device = pane.device,
               let message = FixConnectionWording.message(fix, device, device: name, stillFails: stillFails) {
                return message
            }
        #endif
        return PaneMessage(screen, device: name, stillFails: stillFails, filling: filling, shares: pane.shares)
    }

    /// How files get into this folder. Nothing can be dropped on a folder on the Mac but the
    /// files of a phone in the other pane.
    private var filling: PaneMessage.Filling? {
        if neighbor?.canReceive == true { return .dragOrF5 }
        return pane.isOnMac ? nil : .drag
    }

    private var stillFails: Bool { pane.device.map(devices.stillFails) ?? false }
    private var isChecking: Bool {
        guard let device = pane.device else { return false }
        #if HOMEBREW
            if fix.isFixing(device) { return true }
        #endif
        return devices.isChecking(device)
    }

    /// What the button of a message does.
    func act(_ action: PaneMessage.Action?) {
        switch action {
        case .tryAgain:
            if case .device = pane.screen { devices.tryAgain() } else { pane.tryAgain() }
        case .chooseFolder:
            Task { await pane.chooseFolder(replacing: true) }
        case .clearSearch:
            pane.query = ""
        case .addPhone:
            addPhone()
        case .showAllFiles:
            showAllFiles()
        #if HOMEBREW
            case .fixConnection:
                if let device = pane.device { Task { await fix.fix(device) } }
        #endif
        case nil:
            break
        }
    }
}

/// A line at the top of the active one of two panes.
private struct ActiveMark: View {
    let isActive: Bool

    var body: some View {
        Rectangle()
            .fill(isActive ? AnyShapeStyle(.tint) : AnyShapeStyle(.clear))
            .frame(height: 3)
            // The pane itself says it.
            .accessibilityHidden(true)
    }
}

/// Appears only if loading takes a while, so that quick folders don't flicker.
private struct LoadingView: View {
    @State private var isShown = false

    static var title: String {
        String(localized: "Loading…", bundle: #bundle, comment: "Shown in place of the file list until the first items appear.")
    }

    var body: some View {
        ProgressView {
            Text(verbatim: Self.title)
        }
        .controlSize(.small)
        .opacity(isShown ? 1 : 0)
        .task {
            try? await Task.sleep(for: .milliseconds(400))
            isShown = !Task.isCancelled
        }
    }
}

struct NoticeBar: View {
    let notice: PaneModel.Notice
    let tryAgain: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .accessibilityHidden(true)
            Text(verbatim: notice.text())
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            Button(action: tryAgain) { TryAgainLabel() }
        }
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .accessibilityElement(children: .contain)
    }
}

struct TryAgainLabel: View {
    var body: some View {
        Text("Try Again", bundle: #bundle, comment: "Button after something didn’t work, such as reading a folder on a phone.")
    }
}

private struct PaneStatusBar: View {
    let contents: FolderContents
    let free: UInt64?

    var body: some View {
        HStack(spacing: 8) {
            if contents.reading == .underway {
                ProgressView()
                    .controlSize(.mini)
                    .accessibilityHidden(true)
            }
            Text(verbatim: PaneStatus.text(
                shown: contents.shown.count,
                selected: contents.selectedItems.count,
                isReading: contents.reading == .underway,
                free: free
            ))
            .monospacedDigit()
            .lineLimit(1)
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, minHeight: 28)
    }
}
