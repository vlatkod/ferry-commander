// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

extension FolderChoiceRequest {
    /// The explanation in the open dialog.
    var message: String {
        guard let wanted else {
            return String(
                localized: "Freight Commander can open and save files in the folder you choose, and in the folders inside it.",
                bundle: #bundle,
                comment: "Explanation in the macOS dialog for choosing a folder. “Freight Commander” is the app’s name."
            )
        }
        let name = (wanted.path as NSString).lastPathComponent
        let need = if wanted.forWriting {
            String(
                localized: "To save here, Freight Commander needs access to “\(SafeText.quoted(name))”.",
                bundle: #bundle,
                comment: "Explanation in the macOS dialog for choosing a folder. “Freight Commander” is the app’s name. The variable is the name of a folder."
            )
        } else {
            String(
                localized: "Freight Commander can’t open “\(SafeText.quoted(name))” yet.",
                bundle: #bundle,
                comment: "Explanation in the macOS dialog for choosing a folder. “Freight Commander” is the app’s name. The variable is the name of a folder."
            )
        }
        // A folder that was never chosen needs no further reason.
        return wanted.problem == .notChosen ? need : "\(wanted.problem.explanation) \(need)"
    }
}

extension FolderProblem {
    /// Says what happened and what to do about it.
    var explanation: String {
        switch self {
        case .notChosen:
            String(
                localized: "macOS only lets Freight Commander open the folders you choose.",
                bundle: #bundle,
                comment: "Why a folder can’t be opened. “Freight Commander” is the app’s name."
            )
        case .moved:
            String(
                localized: "This folder was moved or renamed. Choose it again to keep using it.",
                bundle: #bundle,
                comment: "Why a folder can’t be used."
            )
        case .inTrash:
            String(
                localized: "This folder is in the Trash. Put it back, or choose another one.",
                bundle: #bundle,
                comment: "Why a folder can’t be used. “Put it back” means taking it out of the Trash."
            )
        case .missing:
            String(
                localized: "This folder no longer exists. Choose another one.",
                bundle: #bundle,
                comment: "Why a folder can’t be used."
            )
        case .replaced:
            String(
                localized: "A different folder is now in this place. Choose it again if you want to use it.",
                bundle: #bundle,
                comment: "Why a folder can’t be used: it was deleted or moved, and another folder has its name."
            )
        case let .driveNotConnected(name):
            String(
                localized: "“\(SafeText.quoted(name))” is not connected. Connect it, or choose another folder.",
                bundle: #bundle,
                comment: "Why a folder can’t be used. The variable is the name of an external drive or a network drive."
            )
        case .unreadableBookmark:
            String(
                localized: "Freight Commander lost its access to this folder. Choose it again.",
                bundle: #bundle,
                comment: "Why a folder can’t be used: the saved permission is damaged. “Freight Commander” is the app’s name."
            )
        case .noAccess:
            String(
                localized: "macOS doesn’t let Freight Commander open this folder. Choose it again, or choose another one.",
                bundle: #bundle,
                comment: "Why a folder can’t be used. “Freight Commander” is the app’s name."
            )
        case .notReadable:
            String(
                localized: "This folder can’t be read right now. Try again later, or choose another one.",
                bundle: #bundle,
                comment: "Why a folder can’t be used: its drive reported an error or did not answer."
            )
        case .readOnly:
            String(
                localized: "You can copy files from this folder, but not save files in it.",
                bundle: #bundle,
                comment: "Shown for a folder that can only be read."
            )
        }
    }
}
