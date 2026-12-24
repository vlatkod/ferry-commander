// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import os
import Testing

/// The last step of files that were dragged to the Finder. `copy` is for another disk, and
/// works on the same one too, so no other disk is necessary here.
@Suite(.timeLimit(.minutes(1)))
struct DeliveryTests {
    private let files: TemporaryFolder
    private let source: String
    private let place: String

    init() throws {
        files = try TemporaryFolder()
        source = "\(files.path)/source"
        place = "\(files.path)/place"
    }

    private func write(_ text: String, to path: String) throws { try Data(text.utf8).write(to: URL(filePath: path)) }
    private func read(_ path: String) throws -> String { try String(contentsOf: URL(filePath: path), encoding: .utf8) }
    private func exists(_ path: String) -> Bool { FileManager.default.fileExists(atPath: path) }

    @Test("On the same disk, the file only gets another name")
    func sameDisk() throws {
        try write("photo", to: source)
        try Delivery { _ in Issue.record("it was copied") }.move(source, to: place)
        #expect(try read(place) == "photo" && !exists(source))
    }

    @Test("On another disk, nothing has the final name until everything is there")
    func otherDisk() throws {
        try files.makeFolder("source/inner")
        try write("one", to: "\(source)/1")
        try write("two", to: "\(source)/inner/2")
        let parts = OSAllocatedUnfairLock(initialState: Set<String>())
        try Delivery { [place] part in
            #expect(!FileManager.default.fileExists(atPath: place))
            parts.withLock { _ = $0.insert(part) }
        }.copy(source, to: place)
        #expect(try read("\(place)/1") == "one" && read("\(place)/inner/2") == "two")
        let part = try #require(parts.withLock { $0.first })
        #expect(!exists((part as NSString).deletingLastPathComponent))
    }

    @Test("Stopping in the middle leaves nothing behind")
    func stopping() throws {
        try Data(count: 50_000_000).write(to: URL(filePath: source))
        let parts = OSAllocatedUnfairLock(initialState: Set<String>())
        let me = OSAllocatedUnfairLock<Delivery?>(initialState: nil)
        let delivery = Delivery { part in
            parts.withLock { _ = $0.insert(part) }
            me.withLock { $0 }?.stop()
        }
        me.withLock { $0 = delivery }
        #expect(throws: CocoaError(.userCancelled)) { try delivery.copy(source, to: place) }
        let part = try #require(parts.withLock { $0.first })
        #expect(!exists(place) && !exists((part as NSString).deletingLastPathComponent))
        me.withLock { $0 = nil }
    }

    @Test("Nothing that is there already is replaced", arguments: [false, true])
    func taken(isOtherDisk: Bool) throws {
        try write("photo", to: source)
        try write("mine", to: place)
        let delivery = Delivery()
        let error = #expect(throws: POSIXError.self) {
            try isOtherDisk ? delivery.copy(source, to: place) : delivery.move(source, to: place)
        }
        #expect(error.map { DeliveryProblem($0).known } == .nameTaken)
        #expect(try read(place) == "mine" && read(source) == "photo")
    }

    @Test("A full or locked disk is recognized, whoever reports it")
    func reasons() {
        #expect(DeliveryProblem(POSIXError(.ENOSPC)).known == .full)
        #expect(DeliveryProblem(CocoaError(.fileWriteOutOfSpace)).known == .full)
        #expect(DeliveryProblem(POSIXError(.EROFS)).known == .readOnly)
        #expect(DeliveryProblem(CocoaError(.fileWriteVolumeReadOnly)).known == .readOnly)
        #expect(DeliveryProblem(CocoaError(.fileWriteUnknown)).known == nil)
    }

    @Test("Before quitting, all deliveries are stopped and over, and no new one begins")
    func ending() async throws {
        let steps = OSAllocatedUnfairLock(initialState: [String]())
        let (begun, begin) = AsyncStream<Void>.makeStream()
        let deliveries = Deliveries { delivery, _, _ in
            begin.finish()
            while !delivery.isStopped { usleep(100) }
            steps.withLock { $0.append("tidied up") }
        }
        let running = Task { try await offMain { try deliveries.run(Delivery(), from: "", to: "") } }
        for await _ in begun {}
        await deliveries.end()
        steps.withLock { $0.append("over") }
        _ = await running.result
        #expect(steps.withLock { $0 } == ["tidied up", "over"])
        await #expect(throws: CocoaError(.userCancelled)) {
            try await offMain { try deliveries.run(Delivery(), from: "", to: "") }
        }
        #expect(steps.withLock { $0.count } == 2)
    }
}
