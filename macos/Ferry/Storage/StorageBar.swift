// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import SwiftUI

/// A part of the bar. Every part also has a symbol and a label below, because colours alone say
/// nothing to many people (STO-8).
struct StoragePart: Identifiable, Equatable {
    enum Kind: Hashable {
        case files(FileType)
        case rest, notRead, free
    }

    let kind: Kind
    let name: String
    let size: UInt64

    var id: Kind { kind }

    var symbol: String {
        switch kind {
        case .files(let type): StorageText.symbol(type)
        case .rest: "gearshape"
        case .notRead: "ellipsis"
        case .free: "circle.dashed"
        }
    }

    @MainActor
    static func all(of model: StorageModel) -> [StoragePart] {
        let isComplete = model.progress == .complete
        let rest = StoragePart(
            kind: isComplete ? .rest : .notRead,
            name: isComplete
                ? StorageText.rest(isOnPhone: !model.storage.isRemovable, hasOnlyPhotos: model.hasOnlyPhotos)
                : StorageText.notRead,
            size: model.rest
        )
        let free = StoragePart(kind: .free, name: StorageText.free, size: min(model.storage.free, model.storage.capacity))
        return model.types.map { StoragePart(kind: .files($0.fileType), name: StorageText.name($0.fileType), size: $0.size) } + [rest, free]
    }
}

struct StorageBar: View {
    let parts: [StoragePart]
    let format: ItemFormat

    /// Smaller parts couldn't be seen at all.
    private static let least: CGFloat = 2
    private static let gap: CGFloat = 1

    var body: some View {
        GeometryReader { area in
            HStack(spacing: Self.gap) {
                ForEach(shown) { part in
                    PartFill(kind: part.kind).frame(width: width(part, in: area.size.width))
                }
            }
        }
        .frame(height: 20)
        .clipShape(.rect(cornerRadius: 5))
        .overlay { RoundedRectangle(cornerRadius: 5).strokeBorder(.separator) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: shown.map { "\($0.name) \(format.bytes($0.size))" }.joined(separator: ", ")))
    }

    private var shown: [StoragePart] { parts.filter { $0.size > 0 } }

    private func width(_ part: StoragePart, in all: CGFloat) -> CGFloat {
        let sum = shown.reduce(0.0) { $0 + Double($1.size) }
        let count = CGFloat(shown.count)
        // Every part gets the least, and the rest of the bar is shared by size.
        let left = max(0, all - (count - 1) * Self.gap - count * Self.least)
        return Self.least + left * CGFloat(Double(part.size) / max(sum, 1))
    }
}

/// The colour of a part. What isn't read yet is hatched (STO-3).
struct PartFill: View {
    let kind: StoragePart.Kind

    var body: some View {
        if kind == .notRead {
            Canvas { context, size in
                context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(.free))
                var lines = Path()
                for start in stride(from: -size.height, to: size.width, by: 6) {
                    lines.move(to: CGPoint(x: start, y: size.height))
                    lines.addLine(to: CGPoint(x: start + size.height, y: 0))
                }
                context.stroke(lines, with: .color(.rest), lineWidth: 2)
            }
        } else {
            Rectangle().fill(color)
        }
    }

    private var color: Color {
        switch kind {
        case .files(.photo): .part(0x257DE0, dark: 0x338CED, strong: 0x2376D3)
        case .files(.video): .part(0xF47230, dark: 0xE76624, strong: 0xBE5925)
        case .files(.music): .part(0x00B894, dark: 0x00A888, strong: 0x00866C)
        case .files(.document): .part(0xF2A600, dark: 0xD28E05, strong: 0x9D6C00)
        case .files(.archive): .part(0xEE7FAC, dark: 0xE24D8B, strong: 0xAB5B7C)
        case .files(.other): .part(0x008A17, dark: 0x0AAC23, strong: 0x008A17)
        case .rest, .notRead: .rest
        case .free: .free
        }
    }
}

extension Color {
    fileprivate static let rest = part(0x8E8E95, dark: 0x85858C, strong: 0x5C5C62, strongDark: 0xA5A5AB)
    fileprivate static let free = part(0xE3E3E8, dark: 0x3A3A3F, strong: 0x949497, strongDark: 0x69696D)

    /// They belong to the bar, not to the user's accent colour.
    ///
    /// The strong ones are for “Increase contrast” in the settings of macOS.
    fileprivate static func part(_ light: UInt32, dark: UInt32, strong: UInt32, strongDark: UInt32? = nil) -> Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            let all: [NSAppearance.Name] = [.aqua, .darkAqua, .accessibilityHighContrastAqua, .accessibilityHighContrastDarkAqua]
            let value = switch appearance.bestMatch(from: all) {
            case .darkAqua: dark
            case .accessibilityHighContrastAqua: strong
            case .accessibilityHighContrastDarkAqua: strongDark ?? dark
            default: light
            }
            func share(_ shift: UInt32) -> CGFloat { CGFloat(value >> shift & 0xFF) / 255 }
            return NSColor(srgbRed: share(16), green: share(8), blue: share(0), alpha: 1)
        })
    }
}
