// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// One file pane: the path, the files or what is in their place, and a line about them.
struct PaneView: View {
    let pane: PaneModel
    let devices: DeviceList
    let preferences: BrowsePreferences
    let copies: CopyStarter
    #if HOMEBREW
        let fix: FixConnection
    #endif

    var body: some View {
        let screen = pane.screen
        VStack(spacing: 0) {
            if !pane.pathNames.isEmpty {
                PathBar(names: pane.pathNames, symbol: "smartphone", open: pane.openAncestor)
                    .padding(.horizontal, 8)
                    .frame(minHeight: 28)
                Divider()
            }
            if let notice = pane.notice {
                NoticeBar(notice: notice, tryAgain: pane.refresh)
                Divider()
            }
            content(screen)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            if let contents = pane.contents, let storage = pane.storage {
                Divider()
                PaneStatusBar(contents: contents, free: storage.free)
            }
        }
    }

    @ViewBuilder
    private func content(_ screen: PaneModel.Screen) -> some View {
        if let message = message(screen) {
            PaneMessageView(message: message, isWaiting: isChecking) { act(message.action) }
                .contentShape(.rect)
                .dropDestination(for: URL.self) { files, _ in
                    guard let folder = pane.folderForCopies else { return false }
                    Task { await copies.copy(files, into: folder) }
                    return true
                }
        } else if let contents = pane.contents {
            FileView(
                contents: contents,
                title: pane.pathNames.last ?? "",
                viewMode: preferences.viewMode,
                actions: actions(contents.folder)
            )
            .overlay {
                if contents.shown.isEmpty, !contents.isSettled { LoadingView() }
            }
        } else {
            LoadingView()
        }
    }

    private func actions(_ folder: PhoneFolder) -> FileActions {
        FileActions(
            open: { pane.open($0) }, sort: { pane.sort = $0 },
            copyToMac: { items, moves in Task { await copies.copyToMac(items, from: folder, moves: moves) } },
            copyHere: { files, item in
                guard let target = item.map({ folder.folder($0) }) ?? folder else { return }
                Task { await copies.copy(files, into: target) }
            },
            deliver: { item, place in try await copies.deliver(item, from: folder, to: place) }
        )
    }

    func message(_ screen: PaneModel.Screen) -> PaneMessage? {
        let name = pane.deviceName ?? ""
        #if HOMEBREW
            if screen == .device(.inUse), let device = pane.device,
               let message = FixConnectionWording.message(fix, device, device: name, stillFails: stillFails) {
                return message
            }
        #endif
        return PaneMessage(screen, device: name, stillFails: stillFails)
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
            if case .device = pane.screen { devices.tryAgain() } else { pane.refresh() }
        case .clearSearch:
            pane.query = ""
        #if HOMEBREW
            case .fixConnection:
                if let device = pane.device { Task { await fix.fix(device) } }
        #endif
        case nil:
            break
        }
    }
}

/// Appears only if loading takes a while, so that quick folders don't flicker.
private struct LoadingView: View {
    @State private var isShown = false

    var body: some View {
        ProgressView {
            Text("Loading…", bundle: #bundle, comment: "Shown in place of the file list until the first items appear.")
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
    let free: UInt64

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
