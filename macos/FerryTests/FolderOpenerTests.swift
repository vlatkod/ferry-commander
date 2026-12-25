// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

/// Each way in which a remembered folder can fail.
struct FolderOpenerTests {
    private let files: TemporaryFolder
    private let system = FakeFolderSystem()
    private let opener: FolderOpener
    private let record: FolderRecord

    init() throws {
        files = try TemporaryFolder()
        opener = FolderOpener(system: system)
        record = try opener.makeRecord(for: URL(filePath: files.makeFolder("Photos")))
    }

    private func expect(_ problem: FolderProblem, sourceLocation: SourceLocation = #_sourceLocation) {
        #expect(throws: problem, sourceLocation: sourceLocation) { try opener.open(record) }
        #expect(system.now.openScopes == 0, "Every start needs its stop", sourceLocation: sourceLocation)
    }

    @Test("Opens an unchanged folder")
    func unchanged() throws {
        let opened = try opener.open(record)

        #expect(opened.record == record)
        #expect(opened.session.isWritable)
    }

    @Test("Moved, renamed or in the Trash", arguments: [".Trash", ".Trashes"])
    func moved(trash: String) throws {
        try files.move("Photos", to: "Pictures")
        system.change { [path = files.path] in $0.redirect = "\(path)/Pictures" }
        expect(.moved(to: "\(files.path)/Pictures"))

        try files.makeFolder(trash)
        try files.move("Pictures", to: "\(trash)/Pictures")
        system.change { [path = files.path] in $0.redirect = "\(path)/\(trash)/Pictures" }
        expect(.inTrash)
    }

    @Test("Another folder in the same place is not used")
    func replaced() throws {
        try files.move("Photos", to: "Old photos")
        try files.makeFolder("Photos")

        expect(.replaced)
    }

    @Test("File numbers are ignored where they change, as on exFAT")
    func changingFileNumbers() throws {
        system.change { $0.hasPersistentFileNumbers = false }
        let record = try opener.makeRecord(for: URL(filePath: "\(files.path)/Photos"))
        try files.move("Photos", to: "Old photos")
        try files.makeFolder("Photos")

        #expect(throws: Never.self) { try opener.open(record) }
    }

    @Test("Deleted, or a file in its place")
    func deleted() throws {
        try files.delete("Photos")
        expect(.missing)
        system.change { $0.error = .fileNoSuchFile }
        expect(.missing)

        system.change { $0.error = nil }
        try Data().write(to: URL(filePath: "\(files.path)/Photos"))
        expect(.missing)
    }

    @Test("An unplugged drive is not a deleted folder, and works again when it is back")
    func unpluggedDrive() throws {
        system.change {
            $0.mountPoints = []
            $0.error = .fileNoSuchFile
        }
        expect(.driveNotConnected(name: "USB"))

        system.change {
            $0.mountPoints = [MountPoint(path: "/private", isLocal: true)]
            $0.error = nil
        }
        #expect(throws: Never.self) { try opener.open(record) }
    }

    @Test("Another drive with the same name and folders is not used")
    func otherDrive() {
        system.change { $0.volume.identifier = "usb-2" }

        expect(.driveNotConnected(name: "USB"))
    }

    @Test("A drive without an identifier is recognised by where it is connected")
    func driveWithoutIdentifier() {
        let share = Volume(name: "Share", mountPath: "/Volumes/Share", identifier: nil, isLocal: false)

        #expect(share.isSame(as: share))
        #expect(!share.isSame(as: Volume(name: "Share", mountPath: "/Volumes/Share-1", identifier: nil, isLocal: false)))
        #expect(!share.isSame(as: Volume(name: "Share", mountPath: "/Volumes/Share", identifier: "usb", isLocal: false)))
    }

    @Test("A drive that returns under another name is still the same")
    func otherMountPath() throws {
        // The temporary folder plays the drive, first as “Drive” and then as “Drive 1”.
        try files.makeFolder("Drive/Photos")
        system.change { [path = files.path] in $0.volume.mountPath = "\(path)/Drive" }
        let record = try opener.makeRecord(for: URL(filePath: "\(files.path)/Drive/Photos"))

        try files.move("Drive", to: "Drive 1")
        system.change { [path = files.path] in
            $0.volume.mountPath = "\(path)/Drive 1"
            $0.redirect = "\(path)/Drive 1/Photos"
        }

        #expect(try opener.open(record).record.path == "\(files.path)/Drive 1/Photos")
    }

    @Test("Damaged bookmark, and access refused by macOS")
    func refused() {
        system.change { $0.error = .fileReadCorruptFile }
        expect(.unreadableBookmark)
        system.change { $0.error = .fileReadNoPermission }
        expect(.noAccess)
        system.change {
            $0.error = nil
            $0.refusesAccess = true
        }
        expect(.noAccess)
    }

    @Test("An error of the drive is not a lost permission")
    func driveError() throws {
        system.change { $0.error = .fileReadUnknown }
        expect(.notReadable)

        // A link to itself fails with neither “missing” nor “not permitted”.
        try files.makeLink("loop", to: "loop")
        system.change { [path = files.path] in
            $0.error = nil
            $0.redirect = "\(path)/loop"
        }
        expect(.notReadable)
        #expect(!FolderProblem.notReadable.isLasting)
    }

    @Test("The startup disk is never “not connected”, even with a new identifier")
    func startupDisk() throws {
        system.change {
            $0.volume.mountPath = "/"
            $0.mountPoints = []
        }
        let record = try opener.makeRecord(for: URL(filePath: "\(files.path)/Photos"))

        system.change { $0.volume.identifier = "new Mac" }
        #expect(throws: FolderProblem.replaced) { try opener.open(record) }
        system.change { $0.error = .fileNoSuchFile }
        #expect(throws: FolderProblem.missing) { try opener.open(record) }
    }

    @Test("Another drive in the place of one that is connected elsewhere")
    func swappedDrives() {
        system.change {
            $0.otherVolumes["/Volumes/USB 1"] = $0.volume
            $0.mountPoints.append(MountPoint(path: "/Volumes/USB 1", isLocal: true))
            $0.volume.identifier = "usb-2"
        }

        expect(.replaced)
    }

    @Test("A deleted local folder is found out without asking network drives")
    func hungNetworkDrive() {
        system.change {
            $0.error = .fileNoSuchFile
            $0.mountPoints = [
                MountPoint(path: "/Volumes/Share", isLocal: false),
                MountPoint(path: "/Volumes/Other", isLocal: true),
                MountPoint(path: "/private", isLocal: true),
            ]
            $0.volumesAsked = []
        }

        expect(.missing)
        #expect(system.now.volumesAsked == ["/private"])

        // Without the drive in its old place, only other local drives are asked.
        system.change {
            $0.mountPoints.removeLast()
            $0.otherVolumes["/Volumes/Other"] = Volume(
                name: "Other", mountPath: "/Volumes/Other", identifier: "usb-2", isLocal: true
            )
            $0.volumesAsked = []
        }
        expect(.driveNotConnected(name: "USB"))
        #expect(system.now.volumesAsked == ["/Volumes/Other"])
    }

    @Test("macOS lists the startup disk among the mounted drives")
    func realMountPoints() {
        #expect(MacFolderSystem().mountPoints().contains(MountPoint(path: "/", isLocal: true)))
    }

    @Test("A stale bookmark is renewed while access is active")
    func stale() throws {
        system.change { $0.isStale = true }

        let renewed = try opener.open(record).record

        #expect(renewed.bookmark != record.bookmark)
        #expect(!system.now.renewedWithoutAccess)
    }

    @Test("A stale bookmark that can't be renewed still opens the folder")
    func staleWithoutRenewal() throws {
        system.change {
            $0.isStale = true
            $0.refusesBookmarks = true
        }

        #expect(try opener.open(record).record == record)
    }

    @Test("A read-only folder opens for reading")
    func readOnly() throws {
        #expect(chmod(record.path, 0o555) == 0)
        defer { chmod(record.path, 0o755) }

        #expect(try !opener.open(record).session.isWritable)
    }
}
