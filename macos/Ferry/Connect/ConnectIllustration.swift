// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// A Mac and a phone joined by a cable. It is decoration: the text next to it
/// says the same.
struct ConnectIllustration: View {
    var body: some View {
        ZStack {
            Mac().stroke(.secondary, style: StrokeStyle(lineWidth: 3, lineCap: .round))
            Cable().stroke(.secondary, style: StrokeStyle(lineWidth: 3, lineCap: .round, dash: [1, 7]))
            Phone().stroke(.tint, lineWidth: 3)
        }
        .frame(width: 160, height: 120)
        .accessibilityHidden(true)
    }
}

// The shapes use the coordinates of the 160 by 120 drawing in the prototype.

private struct Mac: Shape {
    func path(in _: CGRect) -> Path {
        Path { path in
            path.addRoundedRect(in: CGRect(x: 6, y: 18, width: 92, height: 62), cornerSize: CGSize(width: 6, height: 6))
            path.move(to: CGPoint(x: 2, y: 88))
            path.addLine(to: CGPoint(x: 102, y: 88))
        }
    }
}

private struct Cable: Shape {
    func path(in _: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: 135, y: 94))
            path.addLine(to: CGPoint(x: 135, y: 104))
            path.addCurve(
                to: CGPoint(x: 121, y: 116),
                control1: CGPoint(x: 135, y: 112),
                control2: CGPoint(x: 129, y: 116)
            )
            path.addLine(to: CGPoint(x: 60, y: 116))
            path.addCurve(
                to: CGPoint(x: 48, y: 104),
                control1: CGPoint(x: 52, y: 116),
                control2: CGPoint(x: 48, y: 112)
            )
            path.addLine(to: CGPoint(x: 48, y: 88))
        }
    }
}

private struct Phone: Shape {
    func path(in _: CGRect) -> Path {
        Path { path in
            path.addRoundedRect(in: CGRect(x: 116, y: 22, width: 38, height: 72), cornerSize: CGSize(width: 8, height: 8))
            path.addEllipse(in: CGRect(x: 134, y: 29, width: 2, height: 2))
        }
    }
}
