// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// A folder on a connected phone.
struct PhoneFolder: Hashable, Sendable {
    let device: DeviceId
    let storage: StorageId
    let path: DevicePath

    /// `nil` never happens, because every storage has a top.
    init?(top storage: StorageId, of device: DeviceId) {
        guard let path = try? DevicePath(text: "/") else { return nil }
        self.init(device: device, storage: storage, path: path)
    }

    init(device: DeviceId, storage: StorageId, path: DevicePath) {
        (self.device, self.storage, self.path) = (device, storage, path)
    }

    var isTop: Bool { path.components().isEmpty }

    /// The folder that this one is in, or `nil` for the top of the storage.
    var parent: PhoneFolder? {
        let names = path.components()
        guard !names.isEmpty else { return nil }
        return ancestor(depth: names.count - 1)
    }

    /// The folder this many levels below the top, on the way to this one.
    func ancestor(depth: Int) -> PhoneFolder? {
        let names = path.components().prefix(depth)
        guard var path = try? DevicePath(text: "/") else { return nil }
        for name in names {
            guard let next = try? path.child(name: name) else { return nil }
            path = next
        }
        return PhoneFolder(device: device, storage: storage, path: path)
    }

    /// `nil` if the item is a file, or has a name that can't be part of a path.
    func folder(_ item: FileItem) -> PhoneFolder? {
        guard item.isFolder, let path = try? path.child(name: item.entry.name) else { return nil }
        return PhoneFolder(device: device, storage: storage, path: path)
    }

    static func == (one: Self, other: Self) -> Bool {
        // The items of a folder share these objects, which saves asking the core.
        (one.path === other.path || one.path == other.path)
            && (one.storage === other.storage || one.storage == other.storage)
            && (one.device === other.device || one.device == other.device)
    }
}
