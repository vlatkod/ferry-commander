// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// The notices in the window, for users who don't allow notifications.
struct NoticeBanners: View {
    let notices: Notices
    let showTransfers: () -> Void

    var body: some View {
        VStack(spacing: 8) {
            ForEach(notices.banners) { notice in
                NoticeBanner(notice: notice, close: { notices.close(notice.id) }, showTransfers: {
                    notices.close(notice.id)
                    showTransfers()
                })
            }
        }
        .frame(width: 340)
        .padding(12)
    }
}

private struct NoticeBanner: View {
    let notice: Notice
    let close: () -> Void
    let showTransfers: () -> Void
    @State private var isHovered = false

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: symbol)
                .foregroundStyle(notice.kind == .finished ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(verbatim: notice.title).font(.headline)
                    Text(verbatim: notice.text)
                        .font(.callout)
                        .lineLimit(6)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
                Button(action: showTransfers) {
                    Text("Show Transfers", bundle: #bundle, comment: "Button that opens the list of transfers.")
                }
                .controlSize(.small)
            }
            Spacer(minLength: 0)
            Button(action: close) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .help(closeText)
                .accessibilityLabel(closeText)
        }
        .padding(12)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
        .overlay { RoundedRectangle(cornerRadius: 10).strokeBorder(.separator) }
        .onHover { isHovered = $0 }
        // Only good news goes by itself, and not while somebody reads it.
        .task(id: isHovered) {
            guard notice.kind == .finished, !isHovered, (try? await Task.sleep(for: .seconds(7))) != nil else { return }
            close()
        }
    }

    private var closeText: Text {
        Text("Close", bundle: #bundle, comment: "Button that closes a message.")
    }

    private var symbol: String {
        switch notice.kind {
        case .finished: "checkmark.circle"
        case .incomplete: "exclamationmark.triangle.fill"
        case .interrupted: "pause.circle.fill"
        }
    }
}
