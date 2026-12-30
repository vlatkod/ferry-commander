// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Observation

/// Starts copies: with a menu command, by dropping files, and by dragging files to the
/// Finder. Makes sure that Freight Commander may use the folder on the Mac first.
@MainActor
@Observable
final class CopyStarter {
    /// Why nothing was copied.
    struct Problem: Equatable {
        let title: String
        let text: String
    }

    var problem: Problem? { didSet { if problem != nil { onProblem?() } } }
    /// Told when there is something to show in the window.
    @ObservationIgnored var onProblem: (@MainActor () -> Void)?

    @ObservationIgnored private let transfers: TransferList
    @ObservationIgnored private let access: FolderAccess
    @ObservationIgnored private let chooser: any FolderChooser
    @ObservationIgnored let deliveries: Deliveries
    /// What the user has chosen in the settings for names that are taken. `nil` asks.
    @ObservationIgnored var onTaken: @MainActor () -> Answer? = { nil }

    init(
        transfers: TransferList, access: FolderAccess, chooser: any FolderChooser, deliveries: Deliveries = Deliveries()
    ) {
        self.deliveries = deliveries
        self.transfers = transfers
        self.access = access
        self.chooser = chooser
    }

    // MARK: Between panes

    /// The queue copies between a phone and the Mac, and nothing else.
    static func canCopy(from source: FolderPlace, to target: FolderPlace) -> Bool {
        (source.phone == nil) != (target.phone == nil)
    }

    /// Copies items to the folder of another pane. `moves` deletes the originals afterwards,
    /// each only once its copy is checked.
    func copy(_ items: [FileItem], from source: FolderPlace, to target: FolderPlace, moves: Bool) async {
        guard !items.isEmpty else { return }
        do {
            switch (source, target) {
            case (.phone(let folder), .mac(let place)):
                let path = try await access.location(of: place, forWriting: true).withPath { $0 }
                try await transfers.add(new(items, from: folder, into: path, moves: moves))
            case (.mac(let place), .phone(let folder)):
                let path = try await access.location(of: place, forWriting: moves).withPath { $0 }
                try await transfers.add(NewTransfers(
                    device: folder.device, storage: folder.storage, moves: moves,
                    items: items.map {
                        .toDevice(original: PathNames.join(PathNames.split(path) + [$0.entry.name]), folder: folder.path)
                    },
                    onConflict: onTaken()
                ))
            case (.phone, .phone), (.mac, .mac):
                assertionFailure("Ask `canCopy` first")
            }
        } catch {
            problem = Self.problem(error)
        }
    }

    // MARK: To the Mac

    /// Asks for a folder and copies there. `moves` deletes the originals afterwards.
    func copyToMac(_ items: [FileItem], from folder: PhoneFolder, moves: Bool) async {
        guard !items.isEmpty else { return }
        do {
            guard let id = try await access.chooseFolder() else { return }
            let session = try await access.open(id, forWriting: true)
            let path = try await session.location(of: [], for: .contents).withPath { $0 }
            try await transfers.add(new(items, from: folder, into: path, moves: moves))
        } catch {
            problem = Self.problem(error)
        }
    }

    private func new(_ items: [FileItem], from folder: PhoneFolder, into path: String, moves: Bool) throws -> NewTransfers {
        NewTransfers(
            device: folder.device, storage: folder.storage, moves: moves,
            items: try items.map { item in
                // Each can be in a folder of its own, see `StorageModel`.
                .toMac(
                    original: try (item.id.place.phone?.path ?? folder.path).child(name: item.entry.name), kind: item.entry.kind,
                    modified: item.entry.modified, folder: path
                )
            },
            onConflict: onTaken()
        )
    }

    // MARK: To the phone

    func copyFromMac(into folder: PhoneFolder) async {
        await copy(await chooser.chooseFiles(), into: folder)
    }

    /// Copies files to the phone, for example those that were dropped. The originals stay.
    ///
    /// The queue needs the folder that they are in, so that it can still read them after a
    /// restart. A dropped file alone doesn't give access to that, so this may ask for it.
    func copy(_ files: [URL], into folder: PhoneFolder) async {
        var names: [String: [String]] = [:]
        var parents: [String] = []
        for file in files where file.isFileURL {
            var path = PathNames.split(file.path(percentEncoded: false))
            // A whole drive has no folder that it is in.
            guard let name = path.popLast() else { continue }
            let parent = PathNames.join(path)
            if names[parent] == nil { parents.append(parent) }
            names[parent, default: []].append(name)
        }
        do {
            var items: [NewTransfer] = []
            for parent in parents {
                guard let path = try await open(parent, forWriting: false) else { return }
                items += (names[parent] ?? []).map {
                    .toDevice(original: PathNames.join(PathNames.split(path) + [$0]), folder: folder.path)
                }
            }
            guard !items.isEmpty else { return }
            try await transfers.add(
                NewTransfers(
                    device: folder.device, storage: folder.storage, moves: false, items: items, onConflict: onTaken()
                )
            )
        } catch {
            problem = Self.problem(error)
        }
    }

    /// The path of a folder without links in it, or `nil` if the user doesn't give access.
    private func open(_ path: String, forWriting: Bool) async throws -> String? {
        switch await access.requestAccess(toFolderAt: path, forWriting: forWriting) {
        case .granted(let location): return location.withPath { $0 }
        case .cancelled: return nil
        case .unavailable(let problem): throw problem
        case .otherFolder:
            problem = TransferWording.otherFolder(path)
            return nil
        }
    }

    // MARK: Failed transfers

    /// Asks for the folder of a transfer that Freight Commander can't use, and tries again.
    func chooseFolder(for item: TransferItem) async {
        let transfer = item.transfer
        do {
            let path = try await open(transfer.macFolder, forWriting: !transfer.isToDevice || transfer.moves)
            if path != nil { transfers.retryAll(like: item) }
        } catch {
            problem = Self.problem(error)
        }
    }

    // MARK: To the Finder

    /// Copies an item to a place that the Finder names after the files were dropped there.
    ///
    /// The queue can only write to folders that Freight Commander may use, also after a restart. The
    /// Finder gives access to this one file, and only now. So the copy goes to a folder of the
    /// app first, and is moved from there once it is checked. See `Delivery`.
    func deliver(_ item: FileItem, from folder: PhoneFolder, to place: URL) async throws {
        let staging = "\(Self.passage)/\(UUID().uuidString)"
        try await offMain {
            try FileManager.default.createDirectory(atPath: staging, withIntermediateDirectories: true)
        }
        defer {
            // Whatever is left was not wanted, or is on the phone as well.
            Task.detached { try? FileManager.default.removeItem(atPath: staging) }
        }
        let target = PathNames.join(PathNames.split(place.path(percentEncoded: false)))
        let delivery = Delivery()
        transfers.expect(in: staging) { delivery.stop() }
        // Changes nothing if that was said already.
        defer { transfers.arrived(in: staging, .over) }
        do {
            try await transfers.add(new([item], from: folder, into: staging, moves: false))
        } catch {
            problem = Self.problem(error)
            throw error
        }
        let result = await transfers.result(in: staging)
        guard let result, result.state != .canceled else { throw CocoaError(.userCancelled) }
        // Parts of a folder are better than nothing. The list says what is missing.
        do {
            let copied = try await offMain { [deliveries] in
                let names = try FileManager.default.contentsOfDirectory(atPath: staging)
                // A hidden file could be an unfinished copy.
                let name = names.first { result.state == .done || !$0.hasPrefix(".") }
                guard let name else { return false }
                try deliveries.run(delivery, from: "\(staging)/\(name)", to: target)
                return true
            }
            // The list says why there is nothing.
            guard copied else { throw CocoaError(.fileReadUnknown) }
        } catch let error as CocoaError where error.code == .userCancelled {
            transfers.arrived(in: staging, .canceled)
            throw error
        } catch let error as CocoaError where error.code == .fileReadUnknown && result.state == .failed {
            throw error
        } catch {
            let reason = DeliveryProblem(error)
            transfers.arrived(in: staging, .failed(reason))
            problem = Self.problem(reason)
            throw error
        }
    }

    /// Each time the app is opened, it uses another folder in its own one.
    private nonisolated static let launch = UUID().uuidString
    /// For files that are only needed until the app quits.
    nonisolated static let passage = "\(FolderGate.ownFolder)/\(launch)"

    /// Removes what was on its way to the Finder, or in Quick Look, when the app quit.
    nonisolated static func removeAbandonedFiles() {
        let folders = try? FileManager.default.contentsOfDirectory(atPath: FolderGate.ownFolder)
        for folder in folders ?? [] where folder != launch {
            try? FileManager.default.removeItem(atPath: "\(FolderGate.ownFolder)/\(folder)")
        }
    }

    private static func problem(_ error: any Error) -> Problem {
        TransferWording.notCopied(error)
    }
}
