// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// What the hint about little space is about (STO-6).
struct LowSpace {
    let storage: DeviceStorage
    let see: () -> Void
    let hide: () -> Void
}

/// Above the files of a storage that is almost full.
struct LowSpaceStrip: View {
    let low: LowSpace

    var body: some View {
        // In a narrow pane, the button goes below the text.
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                texts.frame(minWidth: 220, idealWidth: 220, maxWidth: .infinity, alignment: .leading)
                seeButton
                hideButton
            }
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                VStack(alignment: .leading, spacing: 6) {
                    texts
                    seeButton
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                hideButton
            }
        }
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .accessibilityElement(children: .contain)
    }

    private var texts: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: StorageText.low(low.storage)).fontWeight(.medium)
                Text(verbatim: DeviceWording.freeSpace(low.storage)).foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityElement(children: .combine)
        }
    }

    private var seeButton: some View {
        Button(action: low.see) { Text(verbatim: StorageText.seeLarge) }
    }

    private var hideButton: some View {
        Button(action: low.hide) { Image(systemName: "xmark") }
            .buttonStyle(.borderless)
            .help(Text(verbatim: StorageText.hideLow))
            .accessibilityLabel(Text(verbatim: StorageText.hideLow))
    }
}
