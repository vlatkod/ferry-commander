// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// Explains how to connect a phone while none is available (CON-1).
struct WaitingView: View {
    static var title: String {
        String(
            localized: "Connect your Android device",
            bundle: #bundle,
            comment: "Title of the screen shown while no phone is connected."
        )
    }

    var body: some View {
        VStack(spacing: 16) {
            ConnectIllustration()

            Text(verbatim: Self.title)
            .font(.title.weight(.semibold))
            .multilineTextAlignment(.center)
            .accessibilityAddTraits(.isHeader)

            ConnectSteps()
        }
        // Without this, long steps are cut off instead of wrapping.
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: 480)
        .padding(.vertical, 32)
        .padding(.horizontal, 24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// How to connect a phone, here and in the welcome.
struct ConnectSteps: View {
    var body: some View {
        VStack(spacing: 16) {
            VStack(alignment: .leading, spacing: 12) {
                ConnectStep(
                    number: 1,
                    text: Text(
                        "Connect it to this Mac with a USB cable.",
                        bundle: #bundle,
                        comment: "Step 1 of 3 for connecting a phone. “It” is the Android device."
                    )
                )
                ConnectStep(
                    number: 2,
                    text: Text(
                        "Unlock the device.",
                        bundle: #bundle,
                        comment: "Step 2 of 3 for connecting a phone."
                    )
                )
                ConnectStep(
                    number: 3,
                    text: Text(
                        "Tap the USB notification and choose File transfer.",
                        bundle: #bundle,
                        comment: "Step 3 of 3 for connecting a phone. “File transfer” is an option on the phone: use Android’s own wording."
                    )
                )
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Label {
                Text(
                    "Tether connects over USB. Wi‑Fi transfers are coming in a future update.",
                    bundle: #bundle,
                    comment: "Note below the steps for connecting a phone. “Tether” is the app’s name."
                )
            } icon: {
                Image(systemName: "info.circle")
                    .accessibilityHidden(true)
            }
            .foregroundStyle(.secondary)
        }
    }
}

/// One of several things to do, with its number.
struct ConnectStep: View {
    let number: Int
    let text: Text

    var body: some View {
        HStack(spacing: 12) {
            Text(number, format: .number)
                .fontWeight(.semibold)
                .frame(width: 28, height: 28)
                .background(.quaternary, in: .circle)
            text
        }
        .accessibilityElement(children: .combine)
    }
}

#Preview {
    WaitingView()
        .frame(width: 640, height: 480)
}
