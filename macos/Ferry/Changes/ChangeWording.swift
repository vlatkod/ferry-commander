// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// The words for new folders, renaming and deleting. Names are untrusted.
enum ChangeWording {
    // MARK: What happened

    static func created(_ name: String) -> String {
        String(localized: "Created “\(SafeText.quoted(name))”", bundle: #bundle, comment: "Spoken by VoiceOver after a folder was made. The variable is its name.")
    }

    static func renamed(_ name: String) -> String {
        String(localized: "Renamed to “\(SafeText.quoted(name))”", bundle: #bundle, comment: "Spoken by VoiceOver after an item got another name. The variable is the new name.")
    }

    static func deleted(_ count: Int, isForever: Bool) -> String {
        isForever
            ? String(localized: "Deleted \(count) items", bundle: #bundle, comment: "Spoken by VoiceOver after files or folders were deleted from a phone.")
            : String(localized: "Moved \(count) items to the Trash", bundle: #bundle, comment: "Spoken by VoiceOver after files or folders on the Mac were deleted.")
    }

    static var folderNotCreated: String {
        String(localized: "The folder wasn’t created", bundle: #bundle, comment: "Title of a message.")
    }

    static var notRenamed: String {
        String(localized: "Nothing was renamed", bundle: #bundle, comment: "Title of a message.")
    }

    static var uncertain: String {
        String(localized: "This may not have worked", bundle: #bundle, comment: "Title of a message. The phone didn’t answer after a folder was made or something was renamed.")
    }

    static var nothingDeleted: String {
        String(localized: "Nothing was deleted", bundle: #bundle, comment: "Title of a message.")
    }

    static var nothingInTrash: String {
        String(localized: "Nothing was moved to the Trash", bundle: #bundle, comment: "Title of a message.")
    }

    static var listChanged: String {
        String(
            localized: "The list of files changed while Freight Commander was asking. Look at it again, then repeat this.", bundle: #bundle,
            comment: "Text of a message such as “Nothing was deleted”. “Freight Commander” is the app’s name."
        )
    }

    /// `done` of `count` items are gone, and the one with this name isn't.
    static func notDeleted(_ name: String, _ error: any Error, done: Int, of count: Int, isForever: Bool) -> CopyStarter.Problem {
        let reason = text(error, name: name)
        let title = mayHaveChanged(error)
            ? String(localized: "“\(SafeText.quoted(name))” may not be deleted completely", bundle: #bundle, comment: "Title of a message. The variable is the name of a file or folder.")
            : isForever
            ? String(localized: "“\(SafeText.quoted(name))” couldn’t be deleted", bundle: #bundle, comment: "Title of a message. The variable is the name of a file or folder.")
            : String(localized: "“\(SafeText.quoted(name))” couldn’t be moved to the Trash", bundle: #bundle, comment: "Title of a message. The variable is the name of a file or folder.")
        guard count > 1 else { return CopyStarter.Problem(title: title, text: reason) }
        let sum = isForever
            ? String(localized: "Deleted: \(done) of \(count).", bundle: #bundle, comment: "In a message, after an item couldn’t be deleted. The variables are numbers of files and folders.")
            : String(localized: "Moved to the Trash: \(done) of \(count).", bundle: #bundle, comment: "In a message, after an item couldn’t be deleted. The variables are numbers of files and folders.")
        return CopyStarter.Problem(title: title, text: "\(reason)\n\n\(sum)")
    }

    // MARK: The dialogs

    /// “New Folder”, or with a number if there is one already.
    static func newFolderName(besides others: [String]) -> String {
        let base = String(localized: "New Folder", bundle: #bundle, comment: "Name of a new folder at first, title of the dialog for it, and command that opens it.")
        // Phones and most Macs don't tell upper and lower case apart.
        let taken = Set(others.map { $0.lowercased() })
        if !taken.contains(base.lowercased()) { return base }
        let number = (2...).first { !taken.contains("\(base) \($0)".lowercased()) } ?? 2
        return "\(base) \(number)"
    }

    static func title(_ delete: [FileItem], isForever: Bool) -> String {
        guard delete.count == 1 else {
            return isForever
                ? String(localized: "Delete \(delete.count) items?", bundle: #bundle, comment: "Title of a question. The variable is the number of files and folders on a phone.")
                : String(localized: "Move \(delete.count) items to the Trash?", bundle: #bundle, comment: "Title of a question. The variable is the number of files and folders.")
        }
        let name = SafeText.quoted(delete[0].entry.name)
        return isForever
            ? String(localized: "Delete “\(name)”?", bundle: #bundle, comment: "Title of a question. The variable is the name of a file or folder on a phone.")
            : String(localized: "Move “\(name)” to the Trash?", bundle: #bundle, comment: "Title of a question. The variable is the name of a file or folder.")
    }

    static func text(from source: (device: String, storage: String)?) -> String {
        guard let source else {
            return String(localized: "You can put items back from the Trash.", bundle: #bundle, comment: "Text of a question before files on the Mac are moved to the Trash.")
        }
        return String(
            localized: "Files deleted from “\(SafeText.quoted(source.storage))” on \(SafeText.quoted(source.device)) can’t be recovered.", bundle: #bundle,
            comment: "Warning before files on a phone are deleted. The first variable is the name of its storage, such as “Internal storage” or “SD card”, the second the name of the phone."
        )
    }

    // MARK: Reasons

    /// Whether something may be different now, although it failed.
    static func mayHaveChanged(_ error: any Error) -> Bool {
        switch error {
        case ChangeError.PartlyDeleted, ChangeError.StoppedInside, ChangeError.Unknown: true
        default: false
        }
    }

    /// Whether there is no point in going on with the next item.
    static func endsAll(_ error: any Error) -> Bool {
        switch error {
        case is SourceGone, ChangeError.ReadOnly, ChangeError.Unsupported, ChangeError.Stopped, ChangeError.StoppedInside, ChangeError.Unknown, is CancellationError, is FolderProblem,
             MacChangeError.noTrash:
            true
        case ChangeError.Failed(let reason), ChangeError.Refused(let reason), ChangeError.PartlyDeleted(let reason):
            isAboutPhone(reason)
        case let reason as DeviceError:
            isAboutPhone(reason)
        default:
            false
        }
    }

    private static func isAboutPhone(_ error: DeviceError) -> Bool {
        switch error {
        case .Disconnected, .NotReady, .InUse, .Discovery, .Internal, .Away, .Reconnecting, .NotPaired, .NetworkBlocked, .NotAllowed:
            true
        case .NotFound, .NotAFolder, .DuplicateName, .InvalidPath, .AccessDenied, .NotShared, .Changed, .Device: false
        }
    }

    /// Why it failed, and what to do about it. `name` is the new one, or that of the item.
    static func text(_ error: any Error, name: String) -> String {
        switch error {
        case let error as NameError: text(error, name: name)
        case let error as ChangeError: text(error, name: name)
        case let error as MacChangeError: text(error, name: name)
        case let error as DeviceError: text(error)
        case let problem as FolderProblem: problem.explanation
        case is SourceGone:
            String(localized: "The phone or its card isn’t there like before, so Freight Commander stopped.", bundle: #bundle, comment: "Why some files on a phone weren’t deleted. “Freight Commander” is the app’s name.")
        case FolderPathError.invalidName: text(NameError.Reserved, name: name)
        case is FolderPathError: FolderProblem.notReadable.explanation
        case is CancellationError: text(DeviceError.Disconnected)
        default: TransferWording().text(.internal)
        }
    }

    static func text(_ error: NameError, name: String) -> String {
        switch error {
        case .Empty:
            String(localized: "Enter a name.", bundle: #bundle, comment: "Why a name for a file or folder is refused.")
        case .Reserved:
            String(localized: "This name has a special meaning. Choose a different one.", bundle: #bundle, comment: "Why a name for a file or folder is refused: it is “.” or “..”.")
        case .Forbidden(let character):
            String(localized: "Names can’t contain “\(SafeText.quoted(character))”. Remove it and try again.", bundle: #bundle, comment: "Why a name for a file or folder is refused. The variable is a character, such as a slash.")
        case .TrailingDotOrSpace:
            String(localized: "Names can’t end with a dot or a space. Remove it and try again.", bundle: #bundle, comment: "Why a name for a file or folder is refused.")
        case .TooLong:
            String(localized: "This name is too long. Choose a shorter one.", bundle: #bundle, comment: "Why a name for a file or folder is refused.")
        case .Taken:
            String(localized: "An item named “\(SafeText.quoted(name))” already exists here. Choose a different name.", bundle: #bundle, comment: "Why a name for a file or folder is refused. The variable is the name.")
        }
    }

    private static func text(_ error: ChangeError, name: String) -> String {
        switch error {
        case .Name(let reason):
            text(reason, name: name)
        case .ReadOnly:
            String(localized: "This storage can only be read, so nothing on it can be changed.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .Unsupported:
            String(localized: "This phone doesn’t let other devices do this.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .StorageRoot:
            String(localized: "This is a storage and not a folder, so it can’t be changed.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .IntoItself:
            String(localized: "A folder can’t be moved into itself.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .IncompleteFolder:
            String(localized: "The phone couldn’t describe everything in this folder, so this name may be taken. Refresh the folder and try again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed. “Refresh” is a command in the View menu.")
        case .Failed(let reason), .Refused(let reason):
            text(reason)
        case .PartlyDeleted:
            String(localized: "The phone stopped with an error. Some of what was in the folder may be gone.", bundle: #bundle, comment: "Why a folder on a phone wasn’t deleted completely.")
        case .Stopped:
            nothingDeleted
        case .StoppedInside:
            String(localized: "You stopped deleting. Some of what was in the folder may be gone.", bundle: #bundle, comment: "Why a folder on a phone wasn’t deleted completely.")
        case .Unknown:
            String(localized: "The phone didn’t answer, so Freight Commander doesn’t know whether this worked. Look at the folder before you try again.", bundle: #bundle, comment: "Why something on a phone may not have been changed. “Freight Commander” is the app’s name.")
        }
    }

    private static func text(_ error: DeviceError) -> String {
        switch error {
        case .Disconnected:
            String(localized: "The phone was disconnected. Connect it and try again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .NotReady:
            String(localized: "The phone is locked, or it doesn’t share its files. Unlock it and try again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .InUse:
            String(localized: "Another app is using the phone. Quit it and try again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .NotFound:
            String(localized: "It isn’t there any more.", bundle: #bundle, comment: "Why a file or folder couldn’t be changed.")
        case .NotAFolder:
            String(localized: "There is a file in place of the folder now.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .DuplicateName:
            String(localized: "Several items here have the same name, so Freight Commander can’t tell which one you mean. Rename one of them on the phone first.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed. “Freight Commander” is the app’s name.")
        case .InvalidPath:
            String(localized: "The phone uses a name here that Freight Commander can’t work with.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed. “Freight Commander” is the app’s name.")
        case .AccessDenied:
            TransferWording().text(.accessDenied)
        case .NotShared:
            String(localized: "The phone doesn’t share this with the Mac.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed. The person shares only photos with the Mac.")
        case .Changed:
            String(localized: "Something in this folder changed at the same moment. Try again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .Away:
            String(localized: "The phone isn’t connected. Open Freight Commander on it, tap the name of this Mac, and try again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed. “Freight Commander” is the app’s name.")
        case .Reconnecting:
            String(localized: "The Wi‑Fi connection dropped. Try again in a moment.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .NotPaired:
            String(localized: "This Mac was removed on the phone. Add the phone again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .NetworkBlocked:
            String(localized: "This network keeps your Mac and the phone apart. Use a cable, or another Wi‑Fi network.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .NotAllowed:
            String(localized: "The app on the phone has no access to the files. Allow it there, and try again.", bundle: #bundle, comment: "Why something on a phone couldn’t be changed.")
        case .Discovery(let detail), .Device(let detail):
            TransferWording().text(.device(detail: detail))
        case .Internal:
            TransferWording().text(.internal)
        }
    }

    private static func text(_ error: MacChangeError, name: String) -> String {
        switch error {
        case .name(let reason):
            text(reason, name: name)
        case .gone:
            text(DeviceError.NotFound)
        case .noPermission:
            String(localized: "macOS doesn’t allow this. Check in the Finder whether it is locked, or belongs to someone else.", bundle: #bundle, comment: "Why a file or folder on the Mac couldn’t be changed.")
        case .full:
            TransferWording().text(.full)
        case .noTrash:
            String(localized: "This drive has no Trash, and Freight Commander never deletes files on your Mac for good. Use the Finder instead.", bundle: #bundle, comment: "Why a file on an external or network drive wasn’t deleted. “Freight Commander” is the app’s name.")
        case .other(let text):
            String(localized: "The Mac reported a problem: \(SafeText.quoted(text))", bundle: #bundle, comment: "Why something wasn’t copied. The variable is a technical text.")
        }
    }
}
