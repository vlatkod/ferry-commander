// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// The words for transfers. Names come from phones and disks and are untrusted.
struct TransferWording {
    var format = ItemFormat()

    // MARK: A row in the list

    /// See the other one.
    @MainActor
    func status(_ item: TransferItem, device: String, status: DeviceStatus?) -> String {
        switch item.delivery {
        case .arriving:
            String(localized: "Putting it where you dropped it…", bundle: #bundle, comment: "State of a file that was dragged to the Finder. It was copied from the phone already.")
        case .failed(let problem): text(problem)
        case nil, .over, .canceled: self.status(item.transfer, device: device, status: status)
        }
    }

    func text(_ problem: DeliveryProblem) -> String {
        problem.known.map(text) ?? String(
            localized: "The copy couldn’t be saved where you dropped it. Check the drive, and try again.",
            bundle: #bundle, comment: "Why a file that was dragged to the Finder isn’t there."
        )
    }

    /// `device` is the name of the phone, and `status` what is known about it now.
    func status(_ transfer: Transfer, device: String, status: DeviceStatus?) -> String {
        if transfer.isStopping {
            return String(localized: "Stopping…", bundle: #bundle, comment: "State of a transfer that was just paused or canceled.")
        }
        let done = format.bytes(transfer.bytes)
        let total = format.bytes(transfer.totalBytes)
        switch transfer.state {
        case .queued:
            return String(localized: "Waiting…", bundle: #bundle, comment: "State of a transfer that comes after others.")
        case .asking, .earlierCopyMissing:
            return String(localized: "Waiting for your answer", bundle: #bundle, comment: "State of a transfer that has asked what to do about an existing file.")
        case .running:
            return progress(transfer)
        case .verifying:
            return String(localized: "Checking the copy…", bundle: #bundle, comment: "State of a transfer.")
        case .paused:
            return transfer.totalBytes == 0
                ? String(localized: "Paused", bundle: #bundle, comment: "State of a transfer.")
                : String(localized: "Paused — \(done) of \(total)", bundle: #bundle, comment: "State of a transfer. The variables are sizes.")
        case .interrupted:
            return interrupted(transfer, device: device, status: status)
        case .locked:
            return String(
                localized: "Waiting — unlock \(SafeText.quoted(device)) to continue", bundle: #bundle,
                comment: "State of a transfer. The variable is the name of a phone."
            )
        case .notShared:
            return String(
                localized: "Waiting — share all files on \(SafeText.quoted(device)) to continue", bundle: #bundle,
                comment: "State of a transfer. The person shares only photos with the Mac. The variable is the name of a phone."
            )
        case .failed:
            return failed(transfer)
        case .canceled:
            return String(localized: "Canceled", bundle: #bundle, comment: "State of a transfer.")
        case .done:
            if transfer.isOnlySkipped {
                return String(localized: "Skipped", bundle: #bundle, comment: "State of a transfer: nothing was copied, because the user chose so.")
            }
            return String(localized: "Done — \(total)", bundle: #bundle, comment: "State of a transfer. The variable is a size.")
        }
    }

    private func progress(_ transfer: Transfer) -> String {
        guard transfer.totalFiles > 0 else {
            return String(localized: "Reading the folder…", bundle: #bundle, comment: "State of a transfer that is about to begin.")
        }
        let done = format.bytes(transfer.bytes)
        let total = format.bytes(transfer.totalBytes)
        guard let speed = transfer.speed, let seconds = transfer.secondsLeft else {
            return String(localized: "\(done) of \(total)", bundle: #bundle, comment: "Progress of a transfer. The variables are sizes.")
        }
        return String(
            localized: "\(done) of \(total) · \(format.bytes(speed))/s · \(duration(seconds)) left", bundle: #bundle,
            comment: "Progress of a transfer, such as “1 GB of 4 GB · 35 MB/s · 2 min left”."
        )
    }

    func duration(_ seconds: UInt64) -> String {
        let style = Duration.UnitsFormatStyle(
            allowedUnits: seconds < 60 ? [.seconds] : [.hours, .minutes], width: .abbreviated
        ).locale(format.locale)
        return Duration.seconds(Int64(clamping: seconds)).formatted(style)
    }

    /// Waiting for a phone, which continues by itself.
    private func interrupted(_ transfer: Transfer, device: String, status: DeviceStatus?) -> String {
        if status == .inUse {
            return String(
                localized: "Waiting — \(SafeText.quoted(device)) is in use by another app", bundle: #bundle,
                comment: "State of a transfer. The variable is the name of a phone."
            )
        }
        // Over the cable, phones can't add to a file that was cut off (TRF-7).
        if transfer.isToDevice, transfer.bytes > 0, !transfer.device.isPaired() {
            return String(
                localized: "Interrupted — reconnect to continue. A file that was cut off starts again.", bundle: #bundle,
                comment: "State of a transfer to a phone that was unplugged."
            )
        }
        guard transfer.totalBytes > 0 else {
            return String(
                localized: "Waiting — connect \(SafeText.quoted(device)) to continue", bundle: #bundle,
                comment: "State of a transfer. The variable is the name of a phone."
            )
        }
        return String(
            localized: "Interrupted at \(format.bytes(transfer.bytes)) of \(format.bytes(transfer.totalBytes)) — reconnect to resume",
            bundle: #bundle, comment: "State of a transfer from a phone that was unplugged. The variables are sizes."
        )
    }

    private func failed(_ transfer: Transfer) -> String {
        if let error = transfer.error { return text(error) }
        return String(
            localized: "\(Int(clamping: transfer.failed)) items couldn’t be copied", bundle: #bundle,
            comment: "State of a transfer of a folder. The rest was copied."
        )
    }

    /// Where it goes to. `nil` if it is dragged out, because the Finder doesn't say.
    static func destination(_ transfer: Transfer, device: String) -> String {
        if transfer.isDragged {
            return String(localized: "To the Finder", bundle: #bundle, comment: "Where a transfer goes to, after files were dragged out of the window.")
        }
        let folder = transfer.isToDevice
            ? transfer.deviceFolder.components().last.map(SafeText.shown) ?? device
            : SafeText.shown(PathNames.split(transfer.macFolder).last ?? "/")
        return transfer.moves
            ? String(localized: "Move to \(SafeText.quoted(folder))", bundle: #bundle, comment: "Where a transfer goes to. The original is deleted afterwards. The variable is the name of a folder or phone.")
            : String(localized: "To \(SafeText.quoted(folder))", bundle: #bundle, comment: "Where a transfer goes to. The variable is the name of a folder or phone.")
    }

    // MARK: What happened to the files

    /// Lines about files that need a word, even if everything was copied.
    func notes(_ transfer: Transfer) -> [String] {
        var notes: [String] = []
        if transfer.error == nil, transfer.failed > 0, transfer.state != .failed {
            notes.append(failed(transfer))
        }
        if transfer.skipped > 0, transfer.copied > 0 {
            notes.append(String(localized: "\(Int(clamping: transfer.skipped)) files skipped", bundle: #bundle, comment: "Below a finished transfer. The user chose to skip them."))
        }
        if transfer.leftOut > 0 {
            notes.append(String(localized: "\(Int(clamping: transfer.leftOut)) links or special files left out", bundle: #bundle, comment: "Below a finished transfer. Links to other files are never copied."))
        }
        if transfer.notShared > 0 {
            notes.append(String(localized: "The folder may have other files in it, which the phone doesn’t share", bundle: #bundle, comment: "Below a finished transfer. The person shares only photos with the Mac."))
        }
        if transfer.kept > 0 {
            notes.append(Self.kept(Int(clamping: transfer.kept)))
        }
        if transfer.leftovers > 0 {
            notes.append(String(localized: "\(Int(clamping: transfer.leftovers)) extra files were left behind", bundle: #bundle, comment: "Below a transfer. Freight Commander couldn’t tidy up its own temporary files."))
        }
        return notes
    }

    static func kept(_ count: Int) -> String {
        String(localized: "Copied. \(count) originals stayed where they are.", bundle: #bundle, comment: "Below a finished move. It is no error.")
    }

    static func hasDetails(_ transfer: Transfer) -> Bool {
        transfer.failed > 0 && transfer.error == nil || transfer.kept > 0 || transfer.leftovers > 0
    }

    struct Detail: Equatable {
        let path: String
        let text: String
    }

    func lines(_ details: TransferDetails) -> [Detail] {
        details.failures.map { Detail(path: SafeText.shown($0.path), text: text($0.error)) }
            + details.kept.map { Detail(path: SafeText.shown($0.path), text: Self.text($0.reason)) }
            + details.leftovers.map { Detail(path: SafeText.shown($0.path), text: Self.text($0.kind, isOnDevice: $0.isOnDevice)) }
    }

    /// Why an original is still there. That is the careful choice and no error.
    static func text(_ reason: KeptReason) -> String {
        switch reason {
        case .changed:
            String(localized: "The original was changed after it was copied, so it stayed.", bundle: #bundle, comment: "Why a moved file is still in its old place.")
        case .justChanged:
            String(localized: "The original was changed right before it was copied. It stayed, to be safe.", bundle: #bundle, comment: "Why a moved file is still in its old place.")
        case .copyMissing:
            String(localized: "The copy was moved or changed, so the original stayed.", bundle: #bundle, comment: "Why a moved file is still in its old place.")
        case .notAllowed:
            String(localized: "The original can’t be deleted here, so it stayed.", bundle: #bundle, comment: "Why a moved file is still in its old place.")
        case .notEmpty:
            String(localized: "Something is still in this folder, so it stayed.", bundle: #bundle, comment: "Why a moved folder is still in its old place.")
        case .interrupted:
            String(localized: "The transfer was interrupted. The copy is complete. The original may still be there.", bundle: #bundle, comment: "Why a moved file may still be in its old place.")
        case .notSaved:
            String(localized: "Freight Commander couldn’t save its list of transfers, so the original stayed.", bundle: #bundle, comment: "Why a moved file is still in its old place. “Freight Commander” is the app’s name.")
        case .problem:
            String(localized: "There was a problem before the original was deleted, so it stayed.", bundle: #bundle, comment: "Why a moved file is still in its old place.")
        case .unknown:
            String(localized: "The copy is complete. The phone didn’t say whether it deleted the original.", bundle: #bundle, comment: "Why a moved file may still be in its old place.")
        }
    }

    static func text(_ kind: LeftoverKind, isOnDevice: Bool) -> String {
        switch kind {
        case .incomplete:
            String(localized: "An unfinished copy. You can delete it.", bundle: #bundle, comment: "About a file that a transfer has left behind.")
        case .unnamed:
            String(localized: "The new copy is complete, but may still have a temporary name.", bundle: #bundle, comment: "About a file that a transfer has left behind.")
        case .replaced:
            isOnDevice
                ? String(localized: "The file that was replaced. It is still on the phone, perhaps under another name.", bundle: #bundle, comment: "About a file that a transfer has left behind.")
                : String(localized: "This may be the file that was replaced. Look at it before you delete it.", bundle: #bundle, comment: "About a file that a transfer has left behind on the Mac.")
        }
    }

    // MARK: Errors

    func text(_ error: TransferError) -> String {
        switch error {
        case .originalMissing:
            String(localized: "The original isn’t there any more.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .originalChanged:
            String(localized: "The original changed while it was copied. Try again.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .targetMissing:
            String(localized: "The folder for the copy isn’t there any more.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .noAccess:
            String(localized: "Freight Commander can’t use the folder on your Mac. Connect its drive and try again, or choose the folder again.", bundle: #bundle, comment: "Why something wasn’t copied. “Freight Commander” is the app’s name.")
        case .storageMissing:
            String(localized: "The storage isn’t in the phone any more. Put the card back and try again.", bundle: #bundle, comment: "Why something wasn’t copied, usually because an SD card was taken out.")
        case .notEnoughSpace(let needed, let available):
            String(localized: "Not enough space: \(format.bytes(needed)) needed, \(format.bytes(available)) free.", bundle: #bundle, comment: "Why something wasn’t copied. The variables are sizes.")
        case .full:
            String(localized: "There is no space left. Free up some space and try again.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .nameNotAllowed:
            String(localized: "The name can’t be used there. Rename the original and try again.", bundle: #bundle, comment: "Why something wasn’t copied: some characters aren’t allowed in names on phones or drives.")
        case .nameTaken:
            String(localized: "Something else with this name is in the way, and Freight Commander never replaces it.", bundle: #bundle, comment: "Why something wasn’t copied. “Freight Commander” is the app’s name.")
        case .readOnly:
            String(localized: "Files can’t be saved there, only read.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .unsupported:
            String(localized: "This phone can’t receive files.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .accessDenied:
            String(localized: "The phone doesn’t allow this.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .incompleteFolder:
            String(localized: "Some items in this folder couldn’t be read.", bundle: #bundle, comment: "Why a folder wasn’t copied completely.")
        case .tooDeep:
            String(localized: "There are too many folders inside each other.", bundle: #bundle, comment: "Why a folder wasn’t copied completely.")
        case .wrongSize:
            String(localized: "The copy wasn’t complete, so it was removed. Try again.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .connectionEnds:
            String(localized: "The connection to the phone ended each time. Try another cable or USB port.", bundle: #bundle, comment: "Why something wasn’t copied.")
        case .device(let detail):
            String(localized: "The phone reported a problem: \(SafeText.quoted(detail.text()))", bundle: #bundle, comment: "Why something wasn’t copied. The variable is a technical text in English.")
        case .disk(let detail):
            String(localized: "The Mac reported a problem: \(SafeText.quoted(detail.text()))", bundle: #bundle, comment: "Why something wasn’t copied. The variable is a technical text.")
        case .internal:
            String(localized: "Something went wrong in Freight Commander. Try again.", bundle: #bundle, comment: "Why something wasn’t copied. “Freight Commander” is the app’s name.")
        }
    }

    private static var notCopiedTitle: String {
        String(localized: "Nothing was copied", bundle: #bundle, comment: "Title of a message.")
    }

    static func otherFolder(_ path: String) -> CopyStarter.Problem {
        let name = PathNames.split(path).last ?? "/"
        return CopyStarter.Problem(title: notCopiedTitle, text: String(
            localized: "You chose a different folder. These files need “\(SafeText.quoted(name))”. To use another folder, start a new copy.",
            bundle: #bundle, comment: "Text of the message “Nothing was copied”. The variable is the name of a folder."
        ))
    }

    static func notCopied(_ error: any Error) -> CopyStarter.Problem {
        let text = switch error {
        case let problem as DeliveryProblem:
            TransferWording().text(problem)
        case let problem as FolderProblem:
            problem.explanation
        case QueueAddError.NotConnected:
            String(localized: "The phone can’t be used right now. Connect or unlock it, and try again.", bundle: #bundle, comment: "Text of the message “Nothing was copied”.")
        case QueueAddError.InvalidPath, is DeviceError:
            String(localized: "At least one of the names can’t be used. Rename it, and try again.", bundle: #bundle, comment: "Text of the message “Nothing was copied”.")
        case QueueAddError.NotSaved:
            String(localized: "Freight Commander can’t save its list of transfers. Free up some space on your Mac, and try again.", bundle: #bundle, comment: "Text of the message “Nothing was copied”. “Freight Commander” is the app’s name.")
        case QueueAddError.Stopped:
            String(localized: "The list of transfers isn’t available. Open Transfers in the toolbar to see why.", bundle: #bundle, comment: "Text of the message “Nothing was copied”.")
        case is FolderPathError:
            FolderProblem.notReadable.explanation
        default:
            String(localized: "Something went wrong in Freight Commander. Try again.", bundle: #bundle, comment: "Why something wasn’t copied. “Freight Commander” is the app’s name.")
        }
        return CopyStarter.Problem(title: notCopiedTitle, text: text)
    }

    // MARK: The queue

    struct Banner: Equatable {
        let text: String
        var canTryAgain = false
    }

    /// What is wrong with the list itself.
    @MainActor
    static func banner(_ transfers: TransferList) -> Banner? {
        switch transfers.stage {
        case .opening:
            return nil
        case .unavailable(.InUse):
            return Banner(text: String(
                localized: "Another copy of Freight Commander is open and uses the list of transfers. Quit it, then try again.",
                bundle: #bundle, comment: "Above the list of transfers, which is empty then. “Freight Commander” is the app’s name."
            ), canTryAgain: true)
        case .unavailable(.Newer):
            return Banner(text: String(
                localized: "A newer version of Freight Commander has saved the list of transfers. Update Freight Commander to use it. Nothing was changed.",
                bundle: #bundle, comment: "Above the list of transfers, which is empty then. “Freight Commander” is the app’s name."
            ))
        case .unavailable(.Disk(let detail)):
            return Banner(text: String(
                localized: "The list of transfers can’t be opened: \(SafeText.quoted(detail.text()))",
                bundle: #bundle, comment: "Above the list of transfers, which is empty then. The variable is a technical text."
            ), canTryAgain: true)
        case .unavailable(.Internal), .failed:
            return Banner(text: String(
                localized: "Something went wrong with the transfers. Your files are safe. Try again to continue.",
                bundle: #bundle, comment: "Above the list of transfers, which is empty then."
            ), canTryAgain: true)
        case .open:
            if transfers.isUnsaved {
                return Banner(text: String(
                    localized: "Freight Commander can’t save this list right now. Free up some space on your Mac. Until then, no originals are deleted.",
                    bundle: #bundle, comment: "Above the list of transfers. “Freight Commander” is the app’s name."
                ))
            }
            if let file = transfers.damagedFile {
                return Banner(text: String(
                    localized: "The saved list was damaged. What could be read is here, and paused. The damaged file is \(SafeText.path(file)).",
                    bundle: #bundle, comment: "Above the list of transfers. The variable is the path of a file."
                ))
            }
            return nil
        }
    }

    // MARK: Questions

    static func title(_ conflict: Conflict, all: Bool) -> String {
        let files = conflict.files(all: all)
        if conflict.isEarlierCopyMissing {
            return String(
                localized: "“\(SafeText.quoted(conflict.name))” may have been copied before", bundle: #bundle,
                comment: "Title of a dialog. The variable is the name of a file or folder."
            )
        }
        if files == 1 {
            return String(
                localized: "“\(SafeText.quoted(conflict.firstFile ?? conflict.name))” already exists in “\(SafeText.quoted(conflict.folder))”",
                bundle: #bundle, comment: "Title of the conflict dialog. The variables are the names of a file and a folder."
            )
        }
        return String(
            localized: "\(Int(clamping: files)) files already exist in “\(SafeText.quoted(conflict.folder))”",
            bundle: #bundle, comment: "Title of the conflict dialog. The variable is the name of a folder."
        )
    }

    static func text(_ conflict: Conflict, all: Bool) -> String {
        let files = conflict.files(all: all)
        if conflict.isEarlierCopyMissing {
            return String(
                localized: "The file in the way could be a copy that Freight Commander made earlier, on a drive or in a folder that isn’t there now. So it can’t be replaced. Connect the drive and try again, or choose something else.",
                bundle: #bundle, comment: "Text of a dialog. “Freight Commander” is the app’s name."
            )
        }
        if files == 1 {
            return String(
                localized: "Do you want to replace it with the one you’re copying?", bundle: #bundle,
                comment: "Text of the conflict dialog."
            )
        }
        return String(
            localized: "The first one is “\(SafeText.quoted(conflict.firstFile ?? conflict.name))”. Your answer is for all \(Int(clamping: files)) files.",
            bundle: #bundle, comment: "Text of the conflict dialog, if it is about several files. The first variable is the name of a file."
        )
    }

    // MARK: VoiceOver

    static func announcement(_ news: TransferList.News) -> String? {
        switch news {
        case .started(let item, let count):
            count == 1
                ? String(localized: "Copying “\(SafeText.quoted(item.name))”", bundle: #bundle, comment: "Spoken by VoiceOver when a transfer starts. The variable is the name of a file or folder.")
                : String(localized: "Copying \(count) items", bundle: #bundle, comment: "Spoken by VoiceOver when several transfers start.")
        case .asks(let conflict):
            title(conflict, all: false)
        case .finished(let item, 1, failed: 0, _):
            String(localized: "“\(SafeText.quoted(item.name))” was copied", bundle: #bundle, comment: "Spoken by VoiceOver when a transfer is done. The variable is the name of a file or folder.")
        case .finished(let item, 1, _, _):
            String(localized: "“\(SafeText.quoted(item.name))” couldn’t be copied completely", bundle: #bundle, comment: "Spoken by VoiceOver when a transfer has failed. The variable is the name of a file or folder.")
        case .finished(_, let count, failed: 0, _):
            String(localized: "\(count) items were copied", bundle: #bundle, comment: "Spoken by VoiceOver when several transfers are done.")
        case .finished(_, let count, let failed, _):
            String(localized: "\(failed) of \(count) items couldn’t be copied completely", bundle: #bundle, comment: "Spoken by VoiceOver when several transfers are over.")
        case .canceled, .interrupted, .continued:
            // The user did that, or hears it about the phone.
            nil
        }
    }
}
