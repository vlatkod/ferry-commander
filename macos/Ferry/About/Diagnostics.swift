// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// What helps to find a mistake, for the user to send (REL-2). It is in English for whoever
/// reads the report.
///
/// Nothing here may tell who the user is or what they have: no names of files, folders,
/// storages or drives, no serial numbers, and no texts from the phone or from macOS except for
/// the model. So this only takes numbers, and names of cases in the code.
@MainActor
enum Diagnostics {
    struct App {
        var version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
        var build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "?"
        var source = Distribution.current == .appStore ? "App Store" : "Homebrew"
        var language = Bundle.main.preferredLocalizations.first ?? "?"
        var system = ProcessInfo.processInfo.operatingSystemVersionString
        #if arch(arm64)
            var processor = "Apple silicon"
        #else
            var processor = "Intel"
        #endif
    }

    static func text(
        app: App = App(), devices: [Device], listError: DeviceError?, folderErrors: [any Error], transfers: TransferList
    ) -> String {
        var lines = [
            "Freight Commander \(app.version) (\(app.build)), \(app.source), language: \(app.language)",
            "macOS \(app.system), \(app.processor)",
            "",
            "Devices: \(devices.count)",
        ]
        for device in devices {
            // Over a cable, this is the model. Over Wi-Fi, a person has chosen the name.
            let name = device.isOverWifi ? "phone over Wi-Fi" : device.name.map(SafeText.shown) ?? "no model name"
            lines.append("- \(name): \(code(device.status)), connections: \(device.connections)")
            if case .ready(let storages) = device.status {
                for storage in storages {
                    let size = Double(storage.capacity) / 1_000_000_000
                    lines.append("  storage: \(storage.isRemovable ? "removable" : "internal"), \(Int(size.rounded())) GB")
                }
            }
        }
        if let listError { lines.append("Listing devices: \(code(listError))") }
        lines += folderErrors.map { "Reading a folder: \(code($0))" }

        lines += ["", "Transfers: \(transfers.items.count), list: \(code(transfers.stage))"]
        lines += counted(transfers.items.map { "\($0.transfer.isToDevice ? "to" : "from") device, \($0.transfer.moves ? "move" : "copy"), \(state($0))" })
        let details = transfers.items.compactMap(transfers.details)
        lines += counted(details.flatMap(\.failures).map { "not copied: \(code($0.error))" })
        lines += counted(details.flatMap(\.kept).map { "original kept: \(code($0.reason))" })
        lines += counted(details.flatMap(\.leftovers).map { "left over: \(code($0.kind))" })
        return lines.joined(separator: "\n") + "\n"
    }

    private static func state(_ item: TransferItem) -> String {
        // A dragged file can fail after the queue is done with it.
        if case .failed(let problem) = item.delivery { return "failed on the way to its place: \(problem.known.map { code($0) } ?? "other")" }
        return code(item.transfer.state) + (item.transfer.error.map { ": \(code($0))" } ?? "")
    }

    /// Android doesn't tell its version over USB, so the user can add it.
    static func text(_ report: String, androidVersion: String) -> String {
        let version = androidVersion.trimmingCharacters(in: .whitespacesAndNewlines)
        return report + "\nAndroid version: \(version.isEmpty ? "not given" : version)\n"
    }

    private static func counted(_ texts: [String]) -> [String] {
        Dictionary(grouping: texts, by: \.self).map { "- \($0.value.count) × \($0.key)" }.sorted()
    }

    /// Only the name of the case, because what is inside can hold anything. An error inside of
    /// an error counts too.
    static func code(_ value: Any) -> String {
        let mirror = Mirror(reflecting: value)
        guard mirror.displayStyle == .enum else { return "?" }
        guard let (label, inside) = mirror.children.first else { return "\(value)" }
        let parts = Mirror(reflecting: inside)
        let reasons = [inside] + parts.children.map(\.value)
        let reason = reasons.first { $0 is any Error && Mirror(reflecting: $0).displayStyle == .enum }
        return (label ?? "?") + (reason.map { "(\(code($0)))" } ?? "")
    }
}
