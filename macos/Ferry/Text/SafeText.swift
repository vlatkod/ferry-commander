// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// Makes text from a phone safe to show and to speak. Names can hold anything: line
/// breaks, invisible characters, or marks that turn the text around them, so that
/// “exe.jpg” is really a program.
///
/// Only for showing. Everything that goes back to the phone needs the original.
enum SafeText {
    /// The text on one line, with dangerous characters replaced by visible ones. The
    /// terminal app does the same.
    static func shown(_ text: String) -> String {
        if !text.isEmpty, text.utf8.allSatisfy({ $0 > 0x20 && $0 < 0x7F }) { return text }
        // Nothing would be left to see or click.
        if text.unicodeScalars.allSatisfy({ $0.properties.isWhitespace || $0.properties.isDefaultIgnorableCodePoint }) {
            return text.isEmpty ? "␣" : String(repeating: "␣", count: min(text.unicodeScalars.count, 8))
        }
        var shown = String.UnicodeScalarView()
        for scalar in text.unicodeScalars {
            shown.append(replacement(for: scalar) ?? scalar)
        }
        return String(shown)
    }

    /// The same, for a name inside a sentence: an Arabic name must not reorder the words
    /// around it.
    static func quoted(_ text: String) -> String {
        "\u{2068}\(shown(text))\u{2069}"
    }

    /// A path. In Arabic, the slash at its start would move to the other end.
    static func path(_ text: String) -> String {
        "\u{2066}\(shown(text))\u{2069}"
    }

    private static func replacement(for scalar: Unicode.Scalar) -> Unicode.Scalar? {
        switch scalar.value {
        case 0...0x1F: Unicode.Scalar(0x2400 + scalar.value)
        case 0x7F: "\u{2421}"
        case 0x80...0x9F, 0x2028...0x202E, 0x2066...0x2069: "\u{FFFD}"
        // Nobody would see them, so two different names could look the same. The joiners
        // U+200C and U+200D stay: Persian and some emoji are written with them.
        case 0x061C, 0x200B, 0x200E, 0x200F, 0x2060, 0xFEFF: "\u{FFFD}"
        default: nil
        }
    }
}
