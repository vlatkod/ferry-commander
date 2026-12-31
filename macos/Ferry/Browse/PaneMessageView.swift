// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Says why there are no files to see, and what to do about it.
struct PaneMessageView: View {
    let message: PaneMessage
    /// The user tried again, and the result isn't known yet.
    let isWaiting: Bool
    let act: () -> Void

    var body: some View {
        // Scrolls only if large text or a small window needs it.
        ViewThatFits(in: .vertical) {
            texts
            ScrollView { texts }
        }
    }

    private var texts: some View {
        VStack(spacing: 12) {
            if message.isBusy {
                ProgressView()
                    .accessibilityHidden(true)
            } else {
                Image(systemName: message.symbol)
                    .font(.system(size: 40, weight: .light))
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
            Text(verbatim: message.title)
                .font(.title2.weight(.semibold))
                // A phone or a search can have a very long name.
                .lineLimit(4)
                .accessibilityAddTraits(.isHeader)
            if let text = message.text {
                Text(verbatim: text)
                    .foregroundStyle(.secondary)
            }
            if !message.steps.isEmpty {
                VStack(alignment: .leading, spacing: 12) {
                    ForEach(Array(message.steps.enumerated()), id: \.element) { index, step in
                        ConnectStep(number: index + 1, text: Text(verbatim: step))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .multilineTextAlignment(.leading)
                .padding(.vertical, 4)
            }
            if let result = message.result {
                Label { Text(verbatim: result) } icon: { Image(systemName: "exclamationmark.triangle").accessibilityHidden(true) }
                    .font(.callout)
            }
            if let action = message.action {
                Button(action: act) {
                    switch action {
                    case .tryAgain:
                        TryAgainLabel()
                    case .clearSearch:
                        Text("Clear Search", bundle: #bundle, comment: "Button that empties the search field, so that all files are shown again.")
                    case .addPhone:
                        WifiText.showCode
                    case .showAllFiles:
                        Text(verbatim: SharingText.showAll)
                    case .chooseFolder:
                        ChooseFolderLabel()
                    #if HOMEBREW
                        case .fixConnection:
                            FixConnectionLabel()
                    #endif
                    }
                }
                .disabled(isWaiting || message.isActionOff)
                .overlay(alignment: .trailing) {
                    if isWaiting {
                        ProgressView()
                            .controlSize(.small)
                            .offset(x: 28)
                            .accessibilityHidden(true)
                    }
                }
                // Another button and not the same with another text, so it doesn't keep the
                // keyboard focus, or a click that has begun.
                .id(action)
            }
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: 420)
        .padding(24)
        .frame(maxWidth: .infinity)
    }
}
