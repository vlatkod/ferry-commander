// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import UniformTypeIdentifiers

enum PreviewWording {
    static var loading: String {
        String(localized: "Loading preview…", bundle: #bundle, comment: "In the inspector, while the preview of a file is loaded.")
    }

    static var waiting: String {
        String(localized: "The preview waits until the current file is copied to the phone.", bundle: #bundle, comment: "In the inspector, while the phone can’t answer.")
    }

    static func text(_ reason: PreviewLack, canLoad: Bool, format: ItemFormat = ItemFormat()) -> String {
        switch reason {
        case .nothing:
            String(localized: "No preview available", bundle: #bundle, comment: "In the inspector, for a file that can’t be shown.")
        case .tooLarge(let limit) where canLoad:
            String(localized: "Files over \(format.bytes(limit)) aren’t loaded by themselves.", bundle: #bundle, comment: "In the inspector, above the button “Load Preview”. The variable is a size such as “25 MB”.")
        case .tooLarge:
            String(localized: "This file is too large for a preview.", bundle: #bundle, comment: "In the inspector.")
        case .wholeFilesOnly:
            String(localized: "This phone can’t show parts of a file. Copy it to the Mac to see it.", bundle: #bundle, comment: "In the inspector, for a file on a phone that has no preview.")
        }
    }

    static func text(_ error: any Error) -> String {
        switch error {
        case DeviceError.Changed, PreviewError.Device(reason: .Changed):
            String(localized: "This file has changed. Refresh the folder and try again.", bundle: #bundle, comment: "Why the preview of a file failed. “Refresh” is a command in the View menu.")
        case PreviewError.Device(let reason):
            ChangeWording.text(reason, name: "")
        case PreviewError.NoSpace:
            String(localized: "There isn’t enough free space on the Mac for the preview.", bundle: #bundle, comment: "Why the preview of a file failed.")
        case PreviewError.Disk:
            String(localized: "The preview couldn’t be saved on the Mac.", bundle: #bundle, comment: "Why the preview of a file failed.")
        case PreviewError.Internal:
            ChangeWording.text(DeviceError.Internal, name: "")
        default:
            ChangeWording.text(error, name: "")
        }
    }

    /// The text below a picture, or instead of it. `nil` if there is nothing to say.
    static func text(_ stage: FilePreview.Stage, canLoad: Bool, format: ItemFormat = ItemFormat()) -> String? {
        switch stage {
        case .nothing, .ready: nil
        case .loading(waitsForCopy: true): waiting
        case .loading: loading
        case .unavailable(let reason): text(reason, canLoad: canLoad, format: format)
        case .failed(let reason): reason
        }
    }

    // MARK: Details

    struct Row: Equatable, Identifiable {
        let name: String
        let value: String
        var id: String { name }
    }

    static func general(_ item: FileItem, place: String, format: ItemFormat = ItemFormat()) -> [Row] {
        var rows = [Row(name: FileTable.Column.kind.title, value: item.kind.name)]
        if !item.isFolder {
            rows.append(Row(name: FileTable.Column.size.title, value: format.size(item.entry.kind)))
        }
        rows.append(Row(name: FileTable.Column.date.title, value: format.date(item.entry.modified)))
        rows.append(Row(name: String(localized: "Where", bundle: #bundle, comment: "Detail of a file: the folder that it is in."), value: place))
        return rows
    }

    static func media(_ details: MediaDetails, format: ItemFormat = ItemFormat()) -> [Row] {
        var rows: [Row] = []
        if let width = details.width, let height = details.height {
            rows.append(Row(
                name: String(localized: "Dimensions", bundle: #bundle, comment: "Detail of a photo or video."),
                value: "\(width.formatted(.number.grouping(.never).locale(format.locale))) × \(height.formatted(.number.grouping(.never).locale(format.locale)))"
            ))
        }
        // A file can claim any length.
        if let seconds = details.duration, seconds < 1_000_000 {
            let pattern: Duration.TimeFormatStyle.Pattern = seconds < 3600 ? .minuteSecond : .hourMinuteSecond
            rows.append(Row(
                name: String(localized: "Duration", bundle: #bundle, comment: "Detail of a video or a piece of music."),
                value: Duration.seconds(seconds).formatted(.time(pattern: pattern).locale(format.locale))
            ))
        }
        if let camera = details.camera {
            rows.append(Row(name: String(localized: "Taken with", bundle: #bundle, comment: "Detail of a photo, before the name of the camera."), value: camera))
        }
        if let exposure = exposure(details, format) {
            rows.append(Row(name: String(localized: "Exposure", bundle: #bundle, comment: "Detail of a photo: time, aperture and ISO, such as “1/120 s · f/1.8 · ISO 50”."), value: exposure))
        }
        return rows
    }

    private static func exposure(_ details: MediaDetails, _ format: ItemFormat) -> String? {
        var parts: [String] = []
        if let time = details.exposure, time < 100_000 {
            let isShort = time < 0.3 && time > 0.000_001
            let number = isShort ? "1/\(Int((1 / time).rounded()))" : time.formatted(.number.precision(.fractionLength(0...1)).locale(format.locale))
            parts.append("\(number) s")
        }
        if let aperture = details.aperture, aperture < 1000 {
            parts.append("f/\(aperture.formatted(.number.precision(.fractionLength(0...1)).locale(format.locale)))")
        }
        if let sensitivity = details.sensitivity { parts.append("ISO \(sensitivity.formatted(.number.grouping(.never).locale(format.locale)))") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    // MARK: Several items

    static func title(count: Int) -> String {
        String(localized: "\(count) items selected", bundle: #bundle, comment: "Title in the inspector when several files are selected.")
    }

    /// Nobody knows how much is in a folder without reading it.
    static func size(_ items: [FileItem], format: ItemFormat = ItemFormat()) -> String {
        var total: UInt64 = 0
        var folders = 0
        for item in items {
            switch item.entry.kind {
            case .folder: folders += 1
            case .file(let size): total = total.addingReportingOverflow(size).overflow ? .max : total + size
            }
        }
        if folders == items.count { return ItemFormat.nothing }
        guard folders > 0 else { return format.bytes(total) }
        return String(localized: "\(format.bytes(total)) without the folders", bundle: #bundle, comment: "Size of several selected items in the inspector. The variable is a size such as “12 MB”.")
    }

    /// The most frequent kinds first.
    static func kinds(_ items: [FileItem], atMost limit: Int = 6) -> [Row] {
        let counts = Dictionary(grouping: items, by: \.kind.name).mapValues(\.count)
        let sorted = counts.sorted { ($1.value, $0.key) < ($0.value, $1.key) }
        var rows = sorted.prefix(sorted.count > limit ? limit - 1 : limit).map { Row(name: $0.key, value: $0.value.formatted()) }
        let rest = sorted.dropFirst(rows.count).reduce(0) { $0 + $1.value }
        if rest > 0 {
            rows.append(Row(name: String(localized: "Other kinds", bundle: #bundle, comment: "In the inspector, below the most frequent kinds of the selected files."), value: rest.formatted()))
        }
        return rows
    }
}
