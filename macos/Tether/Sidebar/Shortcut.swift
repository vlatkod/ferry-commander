// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// A folder that many phones have, for the sidebar (SCR-2).
struct Shortcut: Hashable, Identifiable, Sendable {
    enum Kind: CaseIterable, Sendable {
        case camera, screenshots, downloads, whatsApp, music, movies, documents

        /// Where it can be. The first one that exists is used.
        ///
        /// Folder names on Android aren't translated. Which phones use which one is an
        /// assumption, to be checked on real ones.
        var places: [[String]] {
            switch self {
            case .camera: [["DCIM", "Camera"]]
            case .screenshots: [["Pictures", "Screenshots"], ["DCIM", "Screenshots"]]
            case .downloads: [["Download"]]
            case .whatsApp: [["Android", "media", "com.whatsapp", "WhatsApp", "Media"], ["WhatsApp", "Media"]]
            case .music: [["Music"]]
            case .movies: [["Movies"]]
            case .documents: [["Documents"]]
            }
        }

        var symbol: String {
            switch self {
            case .camera: "camera"
            case .screenshots: "camera.viewfinder"
            case .downloads: "arrow.down.circle"
            case .whatsApp: "bubble.left.and.bubble.right"
            case .music: "music.note"
            case .movies: "film"
            case .documents: "doc"
            }
        }

        var name: String {
            switch self {
            case .camera: String(localized: "Camera", bundle: #bundle, comment: "Folder with photos in the sidebar.")
            case .screenshots: String(localized: "Screenshots", bundle: #bundle, comment: "Folder in the sidebar.")
            case .downloads: String(localized: "Downloads", bundle: #bundle, comment: "Folder in the sidebar.")
            case .whatsApp: String(localized: "WhatsApp Media", bundle: #bundle, comment: "Folder with pictures and videos from WhatsApp in the sidebar.")
            case .music: String(localized: "Music", bundle: #bundle, comment: "Folder in the sidebar.")
            case .movies: String(localized: "Movies", bundle: #bundle, comment: "Folder in the sidebar.")
            case .documents: String(localized: "Documents", bundle: #bundle, comment: "Folder in the sidebar.")
            }
        }
    }

    let kind: Kind
    let folder: PhoneFolder

    var id: PhoneFolder { folder }
}
