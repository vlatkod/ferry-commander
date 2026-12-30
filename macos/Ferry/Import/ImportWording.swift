// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// The words for importing.
@MainActor
enum ImportWording {
    static var deleteWarning: String {
        String(
            localized: "Originals are removed only after each copy is verified. They can’t be recovered on the device.",
            bundle: #bundle, comment: "Warning in the import dialog, while the originals are to be deleted."
        )
    }

    static var otherFolder: String {
        String(
            localized: "Nothing was copied yet, because you chose a different folder. To save there, import again.",
            bundle: #bundle, comment: "In the import dialog, after the folder to save to couldn’t be used."
        )
    }

    static func photos(_ count: UInt64) -> String {
        String(localized: "\(Int(clamping: count)) photos", bundle: #bundle, comment: "In the import dialog, how many new photos there are.")
    }

    static func videos(_ count: UInt64) -> String {
        String(localized: "\(Int(clamping: count)) videos", bundle: #bundle, comment: "In the import dialog, how many new videos there are.")
    }

    static func related(_ count: UInt64) -> String {
        String(localized: "\(Int(clamping: count)) related files", bundle: #bundle, comment: "In the import dialog: files that belong to photos by their names, and come along.")
    }

    /// How much there is, such as “12 photos · 3 videos · 1.2 GB”.
    static func count(_ summary: ImportSummary, format: ItemFormat = ItemFormat()) -> String {
        let related = summary.files - min(summary.files, summary.photos + summary.videos)
        var parts = [photos(summary.photos), videos(summary.videos)]
        if related > 0 { parts.append(self.related(related)) }
        parts.append(format.bytes(summary.bytes))
        return parts.joined(separator: " · ")
    }

    /// What there is to say when there is nothing to import. Someone may wipe the phone after
    /// reading it, so “everything” is only said if nothing at all was left out.
    static func nothing(_ summary: ImportSummary, name: String) -> String {
        if summary.incompleteFolders > 0 {
            return String(
                localized: "No new photos or videos in the folders that could be read.", bundle: #bundle,
                comment: "In the import dialog, when some folders on the phone couldn’t be read."
            )
        }
        if summary.waiting > 0 {
            return String(localized: "Nothing else to import.", bundle: #bundle, comment: "In the import dialog, when all new files are in the list of transfers already.")
        }
        if summary.imported == 0 {
            return String(localized: "No photos or videos found on \(SafeText.quoted(name)).", bundle: #bundle, comment: "In the import dialog. The variable is the name of a phone.")
        }
        if summary.otherFiles > 0 {
            return String(localized: "Nothing new since the last import.", bundle: #bundle, comment: "In the import dialog, when there is nothing new, but some files were never imported.")
        }
        return String(localized: "Everything on this device is already imported.", bundle: #bundle, comment: "In the import dialog, when there is nothing new.")
    }

    /// Lines that need a word, whatever was found.
    static func notes(_ summary: ImportSummary) -> [String] {
        var notes: [String] = []
        if summary.incompleteFolders > 0 {
            notes.append(String(
                localized: "Some folders couldn’t be read, so there may be more new photos and videos.", bundle: #bundle,
                comment: "Warning in the import dialog."
            ))
        }
        if summary.waiting > 0 {
            notes.append(String(
                localized: "\(Int(clamping: summary.waiting)) files are waiting in Transfers already, and aren’t counted here.",
                bundle: #bundle, comment: "In the import dialog."
            ))
        }
        if summary.otherFiles > 0 {
            notes.append(String(
                localized: "\(Int(clamping: summary.otherFiles)) other files in the camera folder aren’t recognized as photos or videos, and stay on the device.",
                bundle: #bundle, comment: "In the import dialog, about files that are not imported."
            ))
        }
        if summary.isHistoryDamaged {
            notes.append(String(
                localized: "Part of the list of imported files is damaged. Some files may be imported again.", bundle: #bundle,
                comment: "Warning in the import dialog."
            ))
        }
        return notes
    }

    /// What VoiceOver says when the search has ended.
    static func spoken(_ summary: ImportSummary, name: String) -> String {
        ([summary.files > 0 ? count(summary) : nothing(summary, name: name)] + notes(summary)).joined(separator: " ")
    }

    static func unusable(_ status: DeviceStatus?, name: String) -> String {
        switch status {
        case nil: DeviceWording.disconnected(name)
        case .notReady: DeviceWording.unlock(name)
        case .inUse: DeviceWording.inUse(name)
        case .closed: DeviceWording.ejected(name)
        case .unavailable: DeviceWording.cannotOpen(name)
        case .away: DeviceWording.away(name)
        case .reconnecting: DeviceWording.reconnecting(name)
        case .notPaired: DeviceWording.notPaired(name)
        case .networkBlocked: DeviceWording.networkBlocked(name)
        case .notAllowed: DeviceWording.notAllowed(name)
        case .connecting?, .ready?: DeviceWording.shortStatus(.connecting) ?? name
        }
    }

    /// Why nothing was counted or started. `nil` if there is nothing to say: the search was
    /// stopped, for example because the app quits.
    static func problem(_ error: any Error, name: String) -> String? {
        switch error {
        case let error as ImportFindError:
            problem(error, name: name)
        case let problem as FolderProblem:
            problem.explanation
        case is QueueAddError:
            TransferWording.notCopied(error).text
        default:
            TransferWording().text(TransferError.internal)
        }
    }

    private static func problem(_ error: ImportFindError, name: String) -> String? {
        switch error {
        case .Stopped:
            nil
        case .Device(let reason):
            problem(reason, name: name)
        case .HistoryInUse:
            String(
                localized: "Another app is using the list of imported files. Try again in a moment.", bundle: #bundle,
                comment: "In the import dialog."
            )
        case .HistoryNewer:
            String(
                localized: "A newer version of Freight Commander has saved the list of imported files. Update Freight Commander to import.",
                bundle: #bundle, comment: "In the import dialog. “Freight Commander” is the app’s name."
            )
        case .HistoryDisk(let detail):
            String(
                localized: "Freight Commander can’t read or save the list of imported files: \(SafeText.quoted(detail.text()))",
                bundle: #bundle, comment: "In the import dialog. “Freight Commander” is the app’s name. The variable is a technical text."
            )
        case .Folder:
            FolderProblem.notReadable.explanation
        case .Internal:
            TransferWording().text(TransferError.internal)
        }
    }

    private static func problem(_ reason: DeviceError, name: String) -> String {
        switch reason {
        case .NotReady: DeviceWording.unlock(name)
        case .Disconnected: DeviceWording.disconnected(name)
        case .InUse: DeviceWording.inUse(name)
        case .Away: DeviceWording.away(name)
        case .Reconnecting: DeviceWording.reconnecting(name)
        case .NotPaired: DeviceWording.notPaired(name)
        case .NetworkBlocked: DeviceWording.networkBlocked(name)
        case .NotAllowed: DeviceWording.notAllowed(name)
        case .Device(let detail): TransferWording().text(TransferError.device(detail: detail))
        case .Discovery, .NotFound, .NotAFolder, .DuplicateName, .InvalidPath, .AccessDenied, .NotShared, .Changed, .Internal:
            String(
                localized: "The photos on the phone couldn’t be read. Try again.", bundle: #bundle,
                comment: "In the import dialog."
            )
        }
    }
}
