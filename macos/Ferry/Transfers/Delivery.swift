// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os

/// Why a checked copy couldn't be put where the user has dropped it.
struct DeliveryProblem: Error, Equatable {
    /// If it is one that transfers have as well.
    let known: TransferError?

    init(_ error: any Error) {
        known = switch error {
        case POSIXError.ENOSPC, POSIXError.EDQUOT, CocoaError.fileWriteOutOfSpace: .full
        case POSIXError.EEXIST, POSIXError.ENOTEMPTY: .nameTaken
        case POSIXError.EROFS, CocoaError.fileWriteVolumeReadOnly: .readOnly
        default: nil
        }
    }
}

/// The last step of a file that was dragged to the Finder: from the folder of the app to the
/// place that the user has chosen.
///
/// On the same disk, that is only another name. Any other disk needs a copy. The sandbox
/// gives access to the final place and to nothing next to it, so the copy grows in the folder
/// that macOS has on each disk for replacing files. Only when it is complete and on the disk
/// does it get its final name. So a crash can't leave a part of it under that name.
final class Delivery: Sendable {
    private let stopped = OSAllocatedUnfairLock(initialState: false)
    private let whileCopying: @Sendable (String) -> Void

    /// `whileCopying` gets the path of the growing copy, again and again. For tests.
    init(whileCopying: @escaping @Sendable (String) -> Void = { _ in }) {
        self.whileCopying = whileCopying
    }

    var isStopped: Bool { stopped.withLock { $0 } }

    /// Ends the copying soon. What was copied so far is removed.
    func stop() { stopped.withLock { $0 = true } }

    /// Never replaces anything. This may take long, so it needs a thread of its own.
    func move(_ source: String, to place: String) throws {
        try check()
        if renamex_np(source, place, UInt32(RENAME_EXCL)) == 0 { return }
        guard errno == EXDEV else { throw Self.lastError() }
        try copy(source, to: place)
    }

    /// For another disk. The source stays.
    func copy(_ source: String, to place: String) throws {
        let folder = try FileManager.default.url(
            for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: URL(filePath: place), create: true
        )
        defer { try? FileManager.default.removeItem(at: folder) }
        let part = "\(folder.path(percentEncoded: false))/copy"
        try fill(part, from: source)
        try flush(part)
        try check()
        try Self.rename(part, to: place)
    }

    private func check() throws {
        if isStopped { throw CocoaError(.userCancelled) }
    }

    private func fill(_ part: String, from source: String) throws {
        let state = copyfile_state_alloc()
        defer { copyfile_state_free(state) }
        let context = Context(delivery: self, part: part)
        let callback: copyfile_callback_t = { _, stage, _, _, _, context in
            guard let context else { return COPYFILE_QUIT }
            let copying = Unmanaged<Context>.fromOpaque(context).takeUnretainedValue()
            copying.delivery.whileCopying(copying.part)
            return copying.delivery.isStopped || stage == COPYFILE_ERR ? COPYFILE_QUIT : COPYFILE_CONTINUE
        }
        copyfile_state_set(state, UInt32(COPYFILE_STATE_STATUS_CB), unsafeBitCast(callback, to: UnsafeRawPointer.self))
        copyfile_state_set(state, UInt32(COPYFILE_STATE_STATUS_CTX), Unmanaged.passUnretained(context).toOpaque())
        let flags = COPYFILE_ALL | COPYFILE_RECURSIVE | COPYFILE_NOFOLLOW_SRC | COPYFILE_EXCL
        let result = withExtendedLifetime(context) { copyfile(source, part, state, copyfile_flags_t(flags)) }
        guard result != 0 else { return }
        let error = Self.lastError()
        try check()
        throw error
    }

    private final class Context {
        let delivery: Delivery
        let part: String
        init(delivery: Delivery, part: String) {
            self.delivery = delivery
            self.part = part
        }
    }

    /// Writes everything to the disk. Otherwise the final name could be there after a power
    /// failure, and the contents not.
    private func flush(_ part: String) throws {
        let inside = FileManager.default.enumerator(atPath: part)
        while let name = inside?.nextObject() as? String {
            try check()
            try Self.flush("\(part)/\(name)", withDrive: false)
        }
        // The drive has a memory of its own, which is emptied for all files at once.
        try Self.flush(part, withDrive: true)
    }

    private static func flush(_ path: String, withDrive: Bool) throws {
        let file = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        guard file >= 0 else { throw lastError() }
        defer { close(file) }
        // Not every drive knows the first one.
        if withDrive, fcntl(file, F_FULLFSYNC) == 0 { return }
        guard fsync(file) == 0 else { throw lastError() }
    }

    private static func rename(_ part: String, to place: String) throws {
        if renamex_np(part, place, UInt32(RENAME_EXCL)) == 0 { return }
        guard errno == ENOTSUP || errno == EINVAL else { throw lastError() }
        // exFAT can't do that in one step. There, something empty reserves the name first, so
        // that only this can be replaced. The core does the same.
        var isFolder: ObjCBool = false
        _ = FileManager.default.fileExists(atPath: part, isDirectory: &isFolder)
        if isFolder.boolValue {
            guard mkdir(place, 0o777) == 0 else { throw lastError() }
        } else {
            let reserved = open(place, O_WRONLY | O_CREAT | O_EXCL, 0o666)
            guard reserved >= 0 else { throw lastError() }
            close(reserved)
        }
        guard Darwin.rename(part, place) == 0 else {
            let error = lastError()
            _ = isFolder.boolValue ? rmdir(place) : unlink(place)
            throw error
        }
    }

    private static func lastError() -> POSIXError {
        POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
}

/// All that are being moved right now. The app must not quit in the middle.
final class Deliveries: Sendable {
    private struct State {
        var running: [ObjectIdentifier: Delivery] = [:]
        var isClosed = false
        var waiting: [CheckedContinuation<Void, Never>] = []
    }

    private let state = OSAllocatedUnfairLock(initialState: State())
    private let move: @Sendable (Delivery, String, String) throws -> Void

    init(move: @escaping @Sendable (Delivery, String, String) throws -> Void = { try $0.move($1, to: $2) }) {
        self.move = move
    }

    /// Returns once it is over. This may take long, so it needs a thread of its own.
    func run(_ delivery: Delivery, from source: String, to place: String) throws {
        let isWanted = state.withLock { state in
            if !state.isClosed { state.running[ObjectIdentifier(delivery)] = delivery }
            return !state.isClosed
        }
        guard isWanted else { throw CocoaError(.userCancelled) }
        defer {
            let waiting = state.withLock { state in
                state.running[ObjectIdentifier(delivery)] = nil
                guard state.running.isEmpty else { return [CheckedContinuation<Void, Never>]() }
                defer { state.waiting = [] }
                return state.waiting
            }
            waiting.forEach { $0.resume() }
        }
        try move(delivery, source, place)
    }

    /// Stops all of them, because the user wants to quit. Returns when nothing is left of
    /// them. Nothing new can begin.
    ///
    /// Needs no turn of the main actor, see `Quitting`.
    func end() async {
        let running = state.withLock { state in
            state.isClosed = true
            return Array(state.running.values)
        }
        running.forEach { $0.stop() }
        await withCheckedContinuation { continuation in
            let isOver = state.withLock { state in
                if !state.running.isEmpty { state.waiting.append(continuation) }
                return state.running.isEmpty
            }
            if isOver { continuation.resume() }
        }
    }
}
