// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

enum NoticeWording {
    /// `nil` if there is nothing to tell. `device` is the name of the phone.
    @MainActor
    static func notice(_ news: TransferList.News, device: String) -> Notice? {
        let wording = TransferWording()
        switch news {
        case .started, .asks, .canceled, .continued:
            return nil
        case .interrupted(let item, let count):
            let what = count == 1
                ? String(localized: "“\(SafeText.quoted(item.name))” isn’t copied completely.", bundle: #bundle, comment: "Text of a notification “Transfer interrupted”. The variable is the name of a file or folder.")
                : String(localized: "\(count) items aren’t copied yet.", bundle: #bundle, comment: "Text of a notification “Transfer interrupted”.")
            let next = String(localized: "This continues as soon as Tether can use \(SafeText.quoted(device)) again.", bundle: #bundle, comment: "Text of a notification “Transfer interrupted”. The variable is the name of a phone that was unplugged, or is used by another app. “Tether” is the app’s name.")
            return Notice(
                id: item.group, kind: .interrupted,
                title: String(localized: "Transfer interrupted", bundle: #bundle, comment: "Title of a notification: a phone was unplugged."),
                text: "\(what)\n\(next)"
            )
        case .finished(let item, let count, let failed):
            let transfer = item.transfer
            // The user has just chosen that.
            if count == 1, failed == 0, transfer.copied == 0, transfer.skipped > 0 { return nil }
            var lines = [TransferWording.announcement(news) ?? ""]
            if count == 1 {
                lines += failed > 0 ? [wording.status(item, device: device, status: nil)] : wording.notes(transfer)
            }
            return Notice(
                id: item.group, kind: failed > 0 ? .incomplete : .finished,
                title: failed > 0
                    ? String(localized: "Transfer incomplete", bundle: #bundle, comment: "Title of a notification: some or all files couldn’t be copied.")
                    : String(localized: "Transfer complete", bundle: #bundle, comment: "Title of a notification: everything was copied."),
                text: lines.joined(separator: "\n")
            )
        }
    }
}
