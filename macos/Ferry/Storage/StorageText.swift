// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// The words of the view that shows what fills a phone.
enum StorageText {
    static var title: String {
        String(localized: "Storage", bundle: #bundle, comment: "Title of the view that shows what fills a phone, and command in the View menu that opens it.")
    }

    static func open(_ name: String) -> String {
        String(localized: "See what’s using \(SafeText.quoted(name))", bundle: #bundle, comment: "Tooltip of the bar in the sidebar that shows how full a storage is, and action for VoiceOver. The variable is the name of the storage or phone.")
    }

    // MARK: The bar

    static func used(_ storage: DeviceStorage, _ used: UInt64, format: ItemFormat = ItemFormat()) -> String {
        String(localized: "\(format.bytes(used)) of \(format.bytes(storage.capacity)) used", bundle: #bundle, comment: "How full a storage of a phone is. The variables are sizes, such as “113 GB of 256 GB used”.")
    }

    static var free: String {
        String(localized: "Free", bundle: #bundle, comment: "Label for the free part of a bar that shows what fills a phone. A size follows.")
    }

    static var types: String {
        String(localized: "File types", bundle: #bundle, comment: "Spoken by VoiceOver for a group of buttons: Photos, Videos and so on. Each shows only the files of that type.")
    }

    static func name(_ type: FileType) -> String {
        switch type {
        case .photo: String(localized: "Photos", bundle: #bundle, comment: "Type of files on a phone, with their size. Button that shows only these.")
        case .video: String(localized: "Videos", bundle: #bundle, comment: "Type of files on a phone, with their size. Button that shows only these.")
        case .music: String(localized: "Music and audio", bundle: #bundle, comment: "Type of files on a phone, with their size. Button that shows only these.")
        case .document: String(localized: "Documents", bundle: #bundle, comment: "Folder in the sidebar.")
        case .archive: String(localized: "Archives and installers", bundle: #bundle, comment: "Type of files on a phone, with their size. Button that shows only these.")
        case .other: String(localized: "Other files", bundle: #bundle, comment: "Type of files on a phone, with their size. Button that shows only these.")
        }
    }

    static func symbol(_ type: FileType) -> String {
        switch type {
        case .photo: "photo"
        case .video: "film"
        case .music: "music.note"
        case .document: "doc.text"
        case .archive: "archivebox"
        case .other: "doc"
        }
    }

    static var notRead: String {
        String(localized: "Not read yet", bundle: #bundle, comment: "Label for a part of a bar that shows what fills a phone. A size follows.")
    }

    /// What is used and isn't a file. `isOnPhone` is `false` for a card.
    static func rest(isOnPhone: Bool, hasOnlyPhotos: Bool) -> String {
        if hasOnlyPhotos {
            return String(localized: "Everything else", bundle: #bundle, comment: "Label for a part of a bar that shows what fills a phone, if the phone shares only photos and videos. A size follows.")
        }
        return isOnPhone
            ? String(localized: "Apps and system", bundle: #bundle, comment: "Label for a part of a bar that shows what fills a phone. A size follows.")
            : String(localized: "Other data", bundle: #bundle, comment: "Label for a part of a bar that shows what fills an SD card: whatever isn’t a file. A size follows.")
    }

    static var restNote: String {
        String(localized: "Apps and system is space Freight Commander can’t look into. To free it up, use the phone’s own settings.", bundle: #bundle, comment: "Below the bar that shows what fills a phone. “Apps and system” is the label of a part of it. “Freight Commander” is the app’s name.")
    }

    static func onlyPhotos(_ name: String) -> String {
        String(localized: "\(SafeText.quoted(name)) shares only photos and videos, so other files are counted together and nothing can be deleted here.", bundle: #bundle, comment: "Below the bar that shows what fills a phone. The variable is the name of the phone.")
    }

    // MARK: Reading

    static func reading(_ count: UInt64) -> String {
        String(localized: "Reading files: \(Int(clamping: count)) so far", bundle: #bundle, comment: "While the app finds out what fills a phone. The variable is a number of files.")
    }

    static var stopped: String {
        String(localized: "Stopped. The sizes are incomplete.", bundle: #bundle, comment: "After the app was stopped while it found out what fills a phone.")
    }

    static var finished: String {
        String(localized: "All files were read.", bundle: #bundle, comment: "Spoken by VoiceOver once the app knows what fills a phone.")
    }

    static func unreadable(_ count: UInt64) -> String {
        String(localized: "\(Int(clamping: count)) items couldn’t be read, so they aren’t counted.", bundle: #bundle, comment: "Below the bar that shows what fills a phone. The variable is a number of files and folders.")
    }

    // MARK: Filters

    static var filters: String {
        String(localized: "Quick filters", bundle: #bundle, comment: "Spoken by VoiceOver for a group of buttons: Large files, Old files, Downloads, Screenshots.")
    }

    static func name(_ quick: StorageModel.Quick) -> String {
        switch quick {
        case .large: String(localized: "Large files", bundle: #bundle, comment: "Button that shows only these files of a phone.")
        case .old: String(localized: "Old files", bundle: #bundle, comment: "Button that shows only these files of a phone.")
        case .downloads: String(localized: "Downloads", bundle: #bundle, comment: "Folder in the sidebar.")
        case .screenshots: String(localized: "Screenshots", bundle: #bundle, comment: "Folder in the sidebar.")
        }
    }

    static var oldHint: String {
        String(localized: "Not changed for over a year", bundle: #bundle, comment: "What “Old files” means.")
    }

    static var least: String {
        String(localized: "Smallest size to show", bundle: #bundle, comment: "Spoken by VoiceOver for a menu with sizes, such as “100 MB or more”.")
    }

    static func atLeast(_ size: UInt64, format: ItemFormat = ItemFormat()) -> String {
        String(localized: "\(format.bytes(size)) or more", bundle: #bundle, comment: "In a menu that sets which files count as large. The variable is a size, such as 100 MB.")
    }

    static var showAll: String {
        String(localized: "Show All Files", bundle: #bundle, comment: "Button that turns off the filters for the files of a phone.")
    }

    // MARK: The files

    static func showing(_ count: Int, of all: UInt64) -> String {
        String(localized: "Showing \(count) of \(Int(clamping: all))", bundle: #bundle, comment: "Below a list that shows only the largest files. The variables are numbers of files.")
    }

    static func count(_ files: UInt64, _ size: UInt64, format: ItemFormat = ItemFormat()) -> String {
        "\(PaneStatus.text(shown: Int(clamping: files), selected: 0, isReading: false, free: nil))\(also(size, format))"
    }

    /// Kept together, or Arabic turns it round.
    private static func also(_ size: UInt64, _ format: ItemFormat) -> String { " · \u{2068}\(format.bytes(size))\u{2069}" }

    static func selected(_ items: [FileItem], of all: UInt64, format: ItemFormat = ItemFormat()) -> String {
        let size = items.reduce(UInt64(0)) { sum, item in
            if case .file(let size) = item.entry.kind { sum + size } else { sum }
        }
        let count = PaneStatus.text(shown: Int(clamping: all), selected: items.count, isReading: false, free: nil)
        return count + also(size, format)
    }

    static var nothingTitle: String {
        String(localized: "No matching files", bundle: #bundle, comment: "Title in place of a list of files on a phone.")
    }

    static var nothingText: String {
        String(localized: "Try another type or filter.", bundle: #bundle, comment: "Below “No matching files”.")
    }

    // MARK: Little space

    static func low(_ storage: DeviceStorage) -> String {
        String(localized: "\(SafeText.quoted(DeviceWording.name(storage))) is almost full.", bundle: #bundle, comment: "Title of a hint above the files of a phone. The variable is the name of its storage, such as “Internal storage”.")
    }

    static var almostFull: String {
        String(localized: "Almost full", bundle: #bundle, comment: "Below the free space of a phone in the sidebar.")
    }

    static var seeLarge: String {
        String(localized: "See Large Files", bundle: #bundle, comment: "Button in a hint that a phone is almost full. It shows the largest files.")
    }

    static var hideLow: String {
        String(localized: "Hide this hint", bundle: #bundle, comment: "Button that closes the hint that a phone is almost full.")
    }
}
