// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// Text that is compared by its bytes. Swift takes two ways of writing an accented letter
/// as equal, but a phone can have a file for each.
struct ExactText: Hashable, Sendable {
    private(set) var text: String

    init(_ text: String) {
        self.text = text
        // `hash` needs the bytes in one piece. They nearly always are already.
        self.text.makeContiguousUTF8()
    }

    static func == (one: Self, other: Self) -> Bool {
        one.text.utf8.elementsEqual(other.text.utf8)
    }

    func hash(into hasher: inout Hasher) {
        text.utf8.withContiguousStorageIfAvailable { hasher.combine(bytes: UnsafeRawBufferPointer($0)) }
    }
}
