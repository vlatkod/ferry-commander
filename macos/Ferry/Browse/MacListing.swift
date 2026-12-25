// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation

/// What is in a folder on the Mac, in the same form as the folders of a phone.
struct MacListing: Sendable {
    /// Keeps the access open for as long as the folder is shown.
    let location: FolderLocation
    private(set) var entries: [FolderEntry] = []
    /// Items that are there but couldn't be described.
    private(set) var unreadable: UInt64 = 0
    /// The free space on its disk, if that is known.
    private(set) var free: UInt64?

    @MainActor
    static func read(_ folder: MacFolder, _ access: FolderAccess) async throws(FolderProblem) -> MacListing {
        let location = try await access.location(of: folder, forWriting: false)
        return try await offMain { () throws(FolderProblem) in try MacListing(location) }
    }

    /// Can block on a slow drive.
    private init(_ location: FolderLocation) throws(FolderProblem) {
        self.location = location
        // The location has no links in it. If there is one by now, it may lead anywhere.
        let folder = location.withPath { open($0, O_RDONLY | O_DIRECTORY | O_NOFOLLOW_ANY | O_CLOEXEC) }
        guard folder >= 0 else { throw Self.problem(errno) }
        guard let stream = fdopendir(folder) else {
            close(folder)
            throw .notReadable
        }
        defer { closedir(stream) }

        while true {
            errno = 0
            guard let found = readdir(stream) else {
                // An incomplete list must not look like a complete one.
                guard errno == 0 else { throw Self.problem(errno) }
                break
            }
            let bytes = withUnsafeBytes(of: &found.pointee.d_name) { Array($0.prefix(Int(found.pointee.d_namlen))) }
            guard bytes != Array(".".utf8), bytes != Array("..".utf8) else { continue }
            var info = stat()
            // Without valid text, there is no name to find the file again.
            let name = String(decoding: bytes, as: UTF8.self)
            guard name.utf8.elementsEqual(bytes),
                  fstatat(folder, name, &info, AT_SYMLINK_NOFOLLOW) == 0
            else {
                unreadable += 1
                continue
            }
            // A link counts as a file. Opening it could lead out of the chosen folder.
            let isFolder = info.st_mode & S_IFMT == S_IFDIR
            entries.append(FolderEntry(
                name: name, kind: isFolder ? .folder : .file(size: UInt64(clamping: info.st_size)),
                modified: Self.date(info.st_mtimespec.tv_sec)
            ))
        }
        var disk = statfs()
        if fstatfs(folder, &disk) == 0 { free = disk.f_bavail.multipliedReportingOverflow(by: UInt64(disk.f_bsize)).partialValue }
    }

    private static func problem(_ code: Int32) -> FolderProblem {
        switch code {
        case ENOENT, ENOTDIR: .missing
        case ELOOP: .replaced
        case EPERM, EACCES: .noAccess
        default: .notReadable
        }
    }

    /// In the time zone of the Mac, because the list shows dates as they are.
    private static func date(_ seconds: time_t) -> DeviceDate? {
        var seconds = seconds
        var parts = tm()
        guard localtime_r(&seconds, &parts) != nil, let year = UInt16(exactly: Int(parts.tm_year) + 1900), year < 10_000
        else { return nil }
        return DeviceDate(
            year: year, month: UInt8(parts.tm_mon + 1), day: UInt8(parts.tm_mday), hour: UInt8(parts.tm_hour),
            minute: UInt8(parts.tm_min), second: UInt8(min(parts.tm_sec, 59)), utcOffsetMinutes: nil
        )
    }
}
