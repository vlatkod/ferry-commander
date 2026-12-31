// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// Stands in for the part of the core that finds out what fills a storage.
@MainActor
final class StandInReader: StorageReader {
    let storage: StorageId
    let device: DeviceId
    private(set) var all: [UsageFile]
    private(set) var reads = 0
    private(set) var pauses = 0
    private(set) var filters: [UsageFilter] = []
    private(set) var forgotten: [String] = []
    var readError: DeviceError?
    nonisolated private let snapshots = AsyncStream.makeStream(of: UsageSnapshot.self)

    init(storage: StorageId, device: DeviceId, files: [UsageFile]) {
        (self.storage, self.device, all) = (storage, device, files)
        send(.paused)
    }

    /// Everything that there is was found.
    func send(_ state: UsageState, unreadable: UInt64 = 0) {
        let types = FileType.allCases.map { type in
            let files = all.filter { $0.fileType == type }
            return UsageAmount(fileType: type, count: UInt64(files.count), size: files.reduce(0) { $0 + $1.size })
        }
        snapshots.continuation.yield(UsageSnapshot(
            state: state, types: types, size: types.reduce(0) { $0 + $1.size }, unreadable: unreadable
        ))
    }

    func find(_ files: [UsageFile]) { all += files }

    nonisolated func read() async throws { try await begin() }

    private func begin() throws {
        reads += 1
        if let readError { throw readError }
    }

    nonisolated func pause() { MainActor.assumeIsolated { pauses += 1 } }

    nonisolated func next() async -> UsageSnapshot? {
        for await snapshot in snapshots.stream { return snapshot }
        return nil
    }

    nonisolated func cancel() { snapshots.continuation.finish() }

    nonisolated func files(_ filter: UsageFilter, most: Int) async -> UsageFiles { await found(filter, most) }

    private func found(_ filter: UsageFilter, _ most: Int) -> UsageFiles {
        filters.append(filter)
        let fitting = all.filter {
            (filter.fileType == nil || $0.fileType == filter.fileType) && $0.size >= filter.atLeast
                && (filter.name.isEmpty || $0.path.text().contains(filter.name))
        }.sorted { $0.size > $1.size }
        return UsageFiles(
            files: Array(fitting.prefix(most)), count: UInt64(fitting.count), size: fitting.reduce(0) { $0 + $1.size }
        )
    }

    nonisolated func forget(_ paths: [DevicePath]) async { await drop(paths.map { $0.text() }) }

    private func drop(_ paths: [String]) {
        forgotten += paths
        all.removeAll { paths.contains($0.path.text()) }
    }
}

func usageFile(_ path: String, _ size: UInt64, _ type: FileType = .video) -> UsageFile {
    // Only a mistake in a test could make this fail.
    UsageFile(path: try! DevicePath(text: path), size: size, modified: nil, fileType: type)
}
