// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// The words for devices and storages. Names come from the phone and are untrusted.
enum DeviceWording {
    static func name(_ device: Device) -> String {
        name(device.name)
    }

    static func name(_ name: String?) -> String {
        guard let name, isReadable(name) else { return unnamed }
        return SafeText.shown(name)
    }

    static var unnamed: String {
        String(
            localized: "Android device", bundle: #bundle,
            comment: "Name of a phone or tablet that doesn’t tell its name."
        )
    }

    static func name(_ storage: DeviceStorage) -> String {
        if isReadable(storage.name) { return SafeText.shown(storage.name) }
        return storage.isRemovable
            ? String(localized: "SD card", bundle: #bundle, comment: "Name of a storage of a phone that has no name of its own.")
            : String(localized: "Internal storage", bundle: #bundle, comment: "Name of a storage of a phone that has no name of its own.")
    }

    static func freeSpace(_ storage: DeviceStorage, format: ItemFormat = ItemFormat()) -> String {
        String(
            localized: "\(format.bytes(storage.free)) of \(format.bytes(storage.capacity)) free",
            bundle: #bundle,
            comment: "Free space on a storage of a phone, below its name in the sidebar. The variables are sizes, such as “143 GB of 256 GB free”."
        )
    }

    /// One line below the name in the sidebar, while the files can't be used.
    static func shortStatus(_ status: DeviceStatus) -> String? {
        switch status {
        case .ready:
            nil
        case .connecting:
            String(localized: "Connecting…", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
        case .notReady:
            String(localized: "Locked — unlock to continue", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
        case .inUse:
            String(localized: "In use by another app", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
        case .unavailable:
            String(localized: "Can’t be opened", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
        case .away:
            WifiText.openToConnect
        case .reconnecting:
            String(localized: "Reconnecting over Wi‑Fi…", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
        case .notPaired:
            String(localized: "Has to be added again", bundle: #bundle, comment: "State of a phone that was removed from the app on the phone, below its name in the sidebar.")
        case .networkBlocked:
            String(localized: "Can’t be reached in this network", bundle: #bundle, comment: "State of a phone, below its name in the sidebar.")
        case .notAllowed:
            String(localized: "Shares no files", bundle: #bundle, comment: "State of a phone, below its name in the sidebar. The user of the phone hasn’t allowed the app to use files.")
        case .closed:
            String(localized: "Ejected", bundle: #bundle, comment: "State of a phone that can be unplugged now, below its name in the sidebar.")
        }
    }

    /// What VoiceOver says when the devices change (A11Y-2). `shared` is what each phone has shared
    /// when it was ready last.
    static func news(
        from old: [Device], to new: [Device], shared: [DeviceId: Shares] = [:], name: (Device) -> String
    ) -> [String] {
        let gone = old.filter { device in !new.contains { $0.id == device.id } }
            // Whoever ejected it knows, and unplugs it now.
            .filter { $0.status != .closed }
            .map { disconnected(name($0)) }
        return gone + new.flatMap { device in
            let before = old.first { $0.id == device.id }?.status
            var news: [String] = []
            if !isSameState(before, device.status) {
                news = [announcement(device.status, name: name(device))].compactMap(\.self)
            }
            // A phone that is back and shares as little as before says that again.
            let was = before?.shares ?? shared[device.id] ?? .allFiles
            if let shares = device.status.shares, was != shares || before?.shares == nil && shares != .allFiles {
                news.append(SharingText.title(name(device), shares))
            }
            return news
        }
    }

    static var cannotList: String {
        String(
            localized: "macOS can’t list USB devices right now.", bundle: #bundle,
            comment: "Shown near the connected phones, or in place of them."
        )
    }

    static func disconnected(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) was disconnected", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    static func ejected(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) was ejected", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    static func unlock(_ name: String) -> String {
        String(
            localized: "Unlock \(SafeText.quoted(name)) to continue", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    static func inUse(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) is in use by another app", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    static func cannotOpen(_ name: String) -> String {
        String(
            localized: "Freight Commander can’t open \(SafeText.quoted(name))", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone. “Freight Commander” is the app’s name."
        )
    }

    static func away(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) isn’t connected", bundle: #bundle,
            comment: "Title in place of the file list. The variable is the name of a phone that was added over Wi-Fi."
        )
    }

    static func reconnecting(_ name: String) -> String {
        String(
            localized: "Reconnecting to \(SafeText.quoted(name))…", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    static func notPaired(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) has to be added again", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. This Mac was removed in the app on the phone. The variable is the name of the phone."
        )
    }

    static func networkBlocked(_ name: String) -> String {
        String(
            localized: "This network keeps your Mac and \(SafeText.quoted(name)) apart", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    static func notAllowed(_ name: String) -> String {
        String(
            localized: "\(SafeText.quoted(name)) shares no files", bundle: #bundle,
            comment: "Title in place of the file list, also spoken by VoiceOver. The variable is the name of a phone."
        )
    }

    private static func announcement(_ status: DeviceStatus, name: String) -> String? {
        switch status {
        case .connecting:
            nil
        case .ready:
            String(
                localized: "\(SafeText.quoted(name)) is connected", bundle: #bundle,
                comment: "Spoken by VoiceOver when a phone can be used. The variable is its name."
            )
        case .notReady: unlock(name)
        case .inUse: inUse(name)
        case .unavailable: cannotOpen(name)
        case .closed: ejected(name)
        case .away: away(name)
        case .reconnecting: reconnecting(name)
        case .notPaired: notPaired(name)
        case .networkBlocked: networkBlocked(name)
        case .notAllowed: notAllowed(name)
        }
    }

    /// Free space changes all the time and is no news.
    private static func isSameState(_ one: DeviceStatus?, _ other: DeviceStatus) -> Bool {
        if case .ready = one, case .ready = other { return true }
        if case .unavailable = one, case .unavailable = other { return true }
        return one == other
    }

    private static func isReadable(_ name: String) -> Bool {
        name.unicodeScalars.contains { !$0.properties.isWhitespace && !$0.properties.isDefaultIgnorableCodePoint }
    }
}

extension DeviceStatus {
    /// Which files a phone shares that can be used.
    var shares: Shares? {
        guard case .ready(let storages) = self else { return nil }
        // They are the same for every storage.
        return storages.first?.shares
    }
}
