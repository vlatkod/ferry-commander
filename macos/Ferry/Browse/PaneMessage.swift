// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// What a pane says in place of the files.
struct PaneMessage: Equatable {
    enum Action: Equatable {
        case tryAgain, clearSearch, chooseFolder, addPhone, showAllFiles
        #if HOMEBREW
            case fixConnection
        #endif
    }

    /// How the user can get files into an empty folder.
    enum Filling {
        case drag, dragOrF5
    }

    var symbol: String
    var title: String
    var text: String?
    /// Things to do, in this order.
    var steps: [String] = []
    /// What the last “Try Again” came to.
    var result: String?
    var action: Action?
    /// The button is there, but can't be used yet.
    var isActionOff = false
    /// The app is working on it.
    var isBusy = false
}

extension PaneMessage {
    /// `nil` for the screens that need no message. `stillFails` is `true` after the user
    /// tried again in vain. `filling` is `nil` if the folder accepts no files. `shares` is what
    /// the phone shares.
    init?(
        _ screen: PaneModel.Screen, device: String, stillFails: Bool = false, filling: Filling? = nil, shares: Shares = .allFiles
    ) {
        switch screen {
        case .waiting, .files:
            return nil
        case .disconnected:
            self.init(symbol: "cable.connector.slash", title: DeviceWording.disconnected(device), text: String(
                localized: "Connect it again to continue in the same folder.", bundle: #bundle,
                comment: "Below “… was disconnected”. “It” is the phone."
            ))
        case .device(let status):
            guard let message = PaneMessage(status, device: device, stillFails: stillFails) else { return nil }
            self = message
        case .emptyFolder(let hasHidden) where shares != .allFiles:
            let texts = [SharingText.empty(device), Self.emptyFolder(hasHidden, nil)].compactMap(\.self)
            self.init(
                symbol: "lock", title: SharingText.emptyTitle, text: texts.joined(separator: "\n"), action: .showAllFiles
            )
        case .emptyFolder(let hasHidden):
            self.init(
                symbol: "folder",
                title: String(localized: "This folder is empty", bundle: #bundle, comment: "Title in place of the file list."),
                text: Self.emptyFolder(hasHidden, filling)
            )
        case .noResults(let query):
            self.init(
                symbol: "magnifyingglass",
                title: String(
                    localized: "No results for “\(SafeText.quoted(query))”", bundle: #bundle,
                    comment: "Title in place of the file list. The variable is what the user searched for."
                ),
                text: String(
                    localized: "Search looks in the current folder. Try a shorter name.", bundle: #bundle,
                    comment: "Below “No results for …”."
                ),
                action: .clearSearch
            )
        case .failed(let error):
            self.init(symbol: "exclamationmark.triangle", title: Self.title(error), text: Self.text(error), action: .tryAgain)
        case .storageMissing:
            self.init(
                symbol: "sdcard",
                title: String(localized: "This storage was removed", bundle: #bundle, comment: "Title in place of the file list, when an SD card was taken out of the phone."),
                text: String(
                    localized: "Put it back, or choose another place in the sidebar.", bundle: #bundle,
                    comment: "Below “This storage was removed”. “It” is an SD card."
                )
            )
        case .macFolder(.notChosen):
            self.init(
                symbol: "folder",
                title: String(localized: "Choose a folder on your Mac", bundle: #bundle, comment: "Title in place of the file list, until the user has chosen a folder."),
                text: FolderProblem.notChosen.explanation,
                action: .chooseFolder
            )
        case .macFolder(let problem):
            self.init(
                symbol: "exclamationmark.triangle",
                title: Self.cannotOpen,
                text: problem.explanation,
                // The others can end without a new choice, for example with the drive back.
                action: problem.isLasting ? .chooseFolder : .tryAgain
            )
        }
    }

    private static func emptyFolder(_ hasHidden: Bool, _ filling: Filling?) -> String? {
        let hidden = hasHidden ? String(
            localized: "It has hidden files. To see them, choose “Show Hidden Files” in the View menu.",
            bundle: #bundle, comment: "Below “This folder is empty”. Use the same words as the menu command."
        ) : nil
        let hint: String? = switch filling {
        case .dragOrF5: String(
                localized: "Drag files here, or copy them from the other pane with F5.", bundle: #bundle,
                comment: "Below “This folder is empty”, if there are two panes. F5 is a key."
            )
        case .drag: String(
                localized: "Drag files here to copy them.", bundle: #bundle,
                comment: "Below “This folder is empty”, for a folder on a phone."
            )
        case nil: nil
        }
        let texts = [hidden, hint].compactMap(\.self)
        return texts.isEmpty ? nil : texts.joined(separator: "\n")
    }

    private init?(_ status: DeviceStatus, device: String, stillFails: Bool) {
        switch status {
        case .ready:
            return nil
        case .connecting:
            self.init(
                symbol: "cable.connector",
                title: String(
                    localized: "Connecting to \(SafeText.quoted(device))…", bundle: #bundle,
                    comment: "Title in place of the file list. The variable is the name of a phone."
                ),
                isBusy: true
            )
        case .notReady:
            self.init(
                symbol: "lock",
                title: DeviceWording.unlock(device),
                text: String(
                    localized: "Android hides its files while the device is locked. If it’s already unlocked, tap the USB notification and choose File transfer.",
                    bundle: #bundle,
                    comment: "Below “Unlock … to continue”. “File transfer” is an option on the phone: use Android’s own wording."
                ),
                action: .tryAgain
            )
        case .inUse:
            // The core can't tell which app it is. It may be Photos, but also Freight Commander in a
            // terminal, or a part of macOS (CON-2, CON-7).
            self.init(
                symbol: "lock.laptopcomputer",
                title: DeviceWording.inUse(device),
                text: String(
                    localized: "Only one app can use the device at a time. Freight Commander connects by itself once it’s free.", bundle: #bundle,
                    comment: "Below “… is in use by another app”. “Freight Commander” is the app’s name."
                ),
                steps: [
                    String(
                        localized: "Quit Photos, Image Capture, and Freight Commander in your terminal.", bundle: #bundle,
                        comment: "Step 1 of 3 for a phone that another app uses. Photos and Image Capture are Apple’s apps."
                    ),
                    String(
                        localized: "Unplug the USB cable, then plug it back in.", bundle: #bundle,
                        comment: "Step 2 of 3 for a phone that another app uses."
                    ),
                    String(
                        localized: "Unlock the device and choose File transfer.", bundle: #bundle,
                        comment: "Step 3 of 3 for a phone that another app uses. “File transfer” is an option on the phone: use Android’s own wording."
                    ),
                ],
                result: stillFails
                    ? String(
                        localized: "It’s still in use. Check that these apps are closed, then try again.", bundle: #bundle,
                        comment: "Appears after “Try Again” if another app still uses the phone."
                    )
                    : nil,
                action: .tryAgain
            )
        case .unavailable:
            self.init(
                symbol: "exclamationmark.triangle",
                title: DeviceWording.cannotOpen(device),
                text: String(
                    localized: "Unplug the device, then plug it back in. If that doesn’t help, restart it.", bundle: #bundle,
                    comment: "Below “Freight Commander can’t open …”. The device is a phone."
                ),
                action: .tryAgain
            )
        case .away:
            self.init(
                symbol: "wifi.slash",
                title: DeviceWording.away(device),
                text: String(
                    localized: "Your Mac can’t wake the phone, so start the connection there.", bundle: #bundle,
                    comment: "Below “… isn’t connected”, for a phone that was added over Wi-Fi."
                ),
                steps: [
                    String(
                        localized: "Open Freight Commander on \(SafeText.quoted(device)).", bundle: #bundle,
                        comment: "Step 1 of 2 for connecting a known phone over Wi-Fi. “Freight Commander” is the app’s name. The variable is the name of the phone."
                    ),
                    String(
                        localized: "Tap the name of this Mac.", bundle: #bundle,
                        comment: "Step 2 of 2 for connecting a known phone over Wi-Fi."
                    ),
                ]
            )
        case .reconnecting:
            self.init(
                symbol: "wifi",
                title: DeviceWording.reconnecting(device),
                text: String(
                    localized: "The Wi‑Fi connection dropped. Keep Freight Commander open on the phone. A cable works too.", bundle: #bundle,
                    comment: "Below “Reconnecting to …”. “Freight Commander” is the app’s name."
                ),
                isBusy: true
            )
        case .notPaired:
            self.init(
                symbol: "wifi.exclamationmark",
                title: DeviceWording.notPaired(device),
                text: String(
                    localized: "This Mac was removed on the phone. Show a new code and scan it there.", bundle: #bundle,
                    comment: "Below “… has to be added again”."
                ),
                action: .addPhone
            )
        case .networkBlocked:
            self.init(
                symbol: "wifi.exclamationmark",
                title: DeviceWording.networkBlocked(device),
                text: String(
                    localized: "Use a cable, or connect both to another Wi‑Fi network.", bundle: #bundle,
                    comment: "Below “This network keeps your Mac and … apart”."
                ),
                action: .tryAgain
            )
        case .notAllowed:
            self.init(
                symbol: "lock",
                title: DeviceWording.notAllowed(device),
                text: String(
                    localized: "Open Freight Commander on the phone and give it access to your files.", bundle: #bundle,
                    comment: "Below “… shares no files”. “Freight Commander” is the app’s name."
                ),
                action: .tryAgain
            )
        case .closed:
            self.init(
                symbol: "eject",
                title: DeviceWording.ejected(device),
                text: String(
                    localized: "You can unplug it now. To use it again, plug it back in.", bundle: #bundle,
                    comment: "Below “… was ejected”. “It” is the phone."
                )
            )
        }
    }

    private static var cannotOpen: String {
        String(localized: "Freight Commander can’t open this folder", bundle: #bundle, comment: "Title in place of the file list. “Freight Commander” is the app’s name.")
    }

    private static func title(_ error: DeviceError) -> String {
        switch error {
        case .NotFound, .NotAFolder:
            String(localized: "This folder no longer exists", bundle: #bundle, comment: "Title in place of the file list.")
        case .AccessDenied:
            String(localized: "Android doesn’t give access to this folder", bundle: #bundle, comment: "Title in place of the file list.")
        case .NotShared:
            String(localized: "The phone doesn’t share this folder", bundle: #bundle, comment: "Title in place of the file list. The person shares only photos with the Mac.")
        case .DuplicateName, .InvalidPath:
            cannotOpen
        case .Discovery, .Disconnected, .NotReady, .InUse, .Changed, .Device, .Internal, .Away, .Reconnecting, .NotPaired,
             .NetworkBlocked, .NotAllowed:
            String(localized: "The folder couldn’t be loaded", bundle: #bundle, comment: "Title in place of the file list.")
        }
    }

    private static func text(_ error: DeviceError) -> String? {
        switch error {
        case .DuplicateName:
            String(
                localized: "Several items have the same name, so it isn’t clear which one is meant. Rename one of them on the device.",
                bundle: #bundle, comment: "Below “Freight Commander can’t open this folder”. The device is a phone."
            )
        case .Changed:
            String(
                localized: "Its contents changed while Freight Commander was reading them.", bundle: #bundle,
                comment: "Below “The folder couldn’t be loaded”. “Freight Commander” is the app’s name."
            )
        case .Discovery, .Disconnected, .NotReady, .InUse, .Device:
            String(
                localized: "The device didn’t answer. Check that it’s unlocked and that the cable is connected.", bundle: #bundle,
                comment: "Below “The folder couldn’t be loaded”. The device is a phone."
            )
        case .Away, .Reconnecting, .NotPaired, .NetworkBlocked, .NotAllowed:
            ChangeWording.text(error, name: "")
        case .NotFound, .NotAFolder, .AccessDenied, .NotShared, .InvalidPath, .Internal:
            nil
        }
    }
}

extension PaneModel.Notice {
    func text(locale: Locale = .autoupdatingCurrent) -> String {
        switch self {
        case .interrupted:
            String(
                localized: "Loading was interrupted, so items may be missing or out of date.", bundle: #bundle,
                comment: "Shown above the file list."
            )
        case .unreadable(let count):
            String(
                localized: "\(count) items couldn’t be read and are missing here.", bundle: #bundle, locale: locale,
                comment: "Shown above the file list. The phone listed these items but gave no details about them."
            )
        }
    }
}

/// The line below the files.
enum PaneStatus {
    /// Spoken by VoiceOver for one of two panes.
    static func name(isFirst: Bool, isActive: Bool) -> String {
        switch (isFirst, isActive) {
        case (true, true): String(localized: "First pane, active", bundle: #bundle, comment: "Spoken by VoiceOver for one of the two halves of the window. Commands are about the active one.")
        case (true, false): String(localized: "First pane", bundle: #bundle, comment: "Spoken by VoiceOver for one of the two halves of the window.")
        case (false, true): String(localized: "Second pane, active", bundle: #bundle, comment: "Spoken by VoiceOver for one of the two halves of the window. Commands are about the active one.")
        case (false, false): String(localized: "Second pane", bundle: #bundle, comment: "Spoken by VoiceOver for one of the two halves of the window.")
        }
    }

    static func text(shown: Int, selected: Int, isReading: Bool, free: UInt64?, format: ItemFormat = ItemFormat()) -> String {
        let items = if selected > 0 {
            String(
                localized: "\(selected) of \(shown) selected", bundle: #bundle, locale: format.locale,
                comment: "Below the file list. The first variable is how many items are selected, the second how many there are."
            )
        } else if isReading {
            String(
                localized: "Loading… \(shown) items so far", bundle: #bundle, locale: format.locale,
                comment: "Below the file list while more items appear."
            )
        } else {
            String(localized: "\(shown) items", bundle: #bundle, locale: format.locale, comment: "Below the file list. The number of files and folders in it.")
        }
        guard let free else { return items }
        return String(
            localized: "\(items) · \(format.bytes(free)) available", bundle: #bundle,
            comment: "Below the file list. The first variable is a text such as “12 items”, the second the free space, such as “143 GB”."
        )
    }
}
