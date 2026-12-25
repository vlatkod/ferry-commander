// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Asks what to do about files that exist already (SCR-9). “Replace” is never the default.
struct ConflictView: View {
    let conflict: Conflict
    let transfers: TransferList
    @State private var coversAll = false

    private var all: Bool { coversAll && !conflict.others.isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: conflict.isEarlierCopyMissing ? "externaldrive.badge.questionmark" : "doc.on.doc")
                    .font(.system(size: 28))
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 6) {
                    Text(verbatim: TransferWording.title(conflict, all: all))
                        .font(.headline)
                        .lineLimit(6)
                        .accessibilityAddTraits(.isHeader)
                    Text(verbatim: TransferWording.text(conflict, all: all))
                        .lineLimit(8)
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            if !conflict.others.isEmpty {
                Toggle(isOn: $coversAll) {
                    Text(
                        "Apply to all \(Int(clamping: conflict.files(all: true))) files", bundle: #bundle,
                        comment: "Checkbox in the conflict dialog. The answer is then for all files that were copied together and exist already."
                    )
                }
            }
            // One below the other if they don't fit, for large text and long languages.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    cancelAll
                    Spacer(minLength: 24)
                    answers
                }
                VStack(alignment: .trailing, spacing: 8) {
                    answers
                    cancelAll
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .padding(20)
        .frame(width: 520)
        .background(SheetWatcher { transfers.questions.shown(conflict) })
        // An answer to one question must not be ready for the next one.
        .onChange(of: conflict.first.question) { coversAll = false }
    }

    private var cancelAll: some View {
        Button { transfers.cancelOperation(conflict) } label: {
            Text("Cancel All", bundle: #bundle, comment: "Button in the conflict dialog. It ends everything that was started together.")
        }
        .keyboardShortcut(.cancelAction)
    }

    @ViewBuilder
    private var answers: some View {
        if conflict.isEarlierCopyMissing {
            Button { transfers.tryAgain(conflict, all: all) } label: { TryAgainLabel() }
        } else {
            Button(role: .destructive) { transfers.answer(conflict, .replace, all: all) } label: {
                Text("Replace", bundle: #bundle, comment: "Button in the conflict dialog. The file that is there is gone afterwards.")
            }
        }
        Button { transfers.answer(conflict, .skip, all: all) } label: {
            Text("Skip", bundle: #bundle, comment: "Button in the conflict dialog. The file isn’t copied.")
        }
        Button { transfers.answer(conflict, .keepBoth, all: all) } label: {
            Text("Keep Both", bundle: #bundle, comment: "Button in the conflict dialog. The copy gets another name.")
        }
        .keyboardShortcut(.defaultAction)
    }
}
