// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Observation

/// Finds out which shortcuts each phone has.
@MainActor
@Observable
final class ShortcutFinder {
    /// Only for phones that are ready.
    private(set) var shortcuts: [DeviceId: [Shortcut]] = [:]

    @ObservationIgnored private let devices: DeviceList
    /// The searches that are done or underway, with the connection they are for.
    @ObservationIgnored private var searches: [DeviceId: Search] = [:]

    private struct Search {
        let connections: UInt64
        let storages: [StorageId]
        let shares: Shares?
        let task: Task<Void, Never>
    }

    init(devices: DeviceList) {
        self.devices = devices
    }

    /// Call this after every change of the devices.
    func devicesChanged() {
        for id in Array(searches.keys) where !devices.isReady(id) { drop(id) }
        for device in devices.devices {
            guard case .ready(let storages) = device.status else { continue }
            let ids = storages.map(\.id)
            if let search = searches[device.id] {
                if search.connections == device.connections, search.storages == ids {
                    if search.shares == device.status.shares { continue }
                    // The same folders are there, but others may be seen now.
                    search.task.cancel()
                } else {
                    // The folders may be on another phone, or on a card that was taken out.
                    drop(device.id)
                }
            }
            search(device, ids)
        }
    }

    /// Looks again, because folders may have come or gone. The old ones stay meanwhile.
    func refresh(_ id: DeviceId) {
        guard let device = devices[id], devices.isReady(id) else { return }
        searches[id]?.task.cancel()
        search(device, devices.storages(of: id).map(\.id))
    }

    private func drop(_ id: DeviceId) {
        searches.removeValue(forKey: id)?.task.cancel()
        shortcuts[id] = nil
    }

    private func search(_ device: Device, _ storages: [StorageId]) {
        let task = Task { [weak self, core = devices.core] in
            let found = await Self.find(on: device.id, storages, core)
            guard !Task.isCancelled else { return }
            self?.shortcuts[device.id] = found
        }
        searches[device.id] = Search(
            connections: device.connections, storages: storages, shares: device.status.shares, task: task
        )
    }

    private static func find(on device: DeviceId, _ storages: [StorageId], _ core: any PhoneCore) async -> [Shortcut] {
        var found: [Shortcut.Kind: PhoneFolder] = [:]
        for storage in storages {
            let tree = FolderTree(device: device, storage: storage, core: core)
            for kind in Shortcut.Kind.allCases where found[kind] == nil {
                for place in kind.places where found[kind] == nil {
                    found[kind] = await tree.folder(at: place)
                }
            }
        }
        return Shortcut.Kind.allCases.compactMap { kind in
            found[kind].map { Shortcut(kind: kind, folder: $0) }
        }
    }
}

/// Looks for folders on a storage, and reads each one on the way only once.
private actor FolderTree {
    private let device: DeviceId
    private let storage: StorageId
    private let core: any PhoneCore
    private var folders: [[String]: Set<ExactText>] = [:]

    init(device: DeviceId, storage: StorageId, core: any PhoneCore) {
        self.device = device
        self.storage = storage
        self.core = core
    }

    func folder(at place: [String]) async -> PhoneFolder? {
        guard var path = try? DevicePath(text: "/") else { return nil }
        for (depth, name) in place.enumerated() {
            let inside = await folders(in: Array(place.prefix(depth)), at: path)
            guard inside.contains(ExactText(name)), let next = try? path.child(name: name) else { return nil }
            path = next
        }
        return PhoneFolder(device: device, storage: storage, path: path)
    }

    private func folders(in place: [String], at path: DevicePath) async -> Set<ExactText> {
        if let known = folders[place] { return known }
        let names = FolderNames()
        // A folder that can't be read has no shortcuts, and is no problem to tell about.
        try? await core.read(PhoneFolder(device: device, storage: storage, path: path)) { page in
            await names.add(page.entries)
            return true
        }
        let found = await names.names
        folders[place] = found
        return found
    }
}

private actor FolderNames {
    private(set) var names: Set<ExactText> = []

    func add(_ entries: [FolderEntry]) {
        for entry in entries where entry.kind == .folder { names.insert(ExactText(entry.name)) }
    }
}
