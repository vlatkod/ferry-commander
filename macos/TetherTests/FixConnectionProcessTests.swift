// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Testing

/// Stops real processes, but only ones that the test started itself. `sleep` stands in for
/// the service: it is a part of macOS and signed by Apple too.
@Suite(.timeLimit(.minutes(1)))
struct FixConnectionProcessTests {
    private static let path = "/bin/sleep"
    private let sleep = StoppableService(path: path, signingIdentifier: "com.apple.sleep")

    /// Starts a process, and ends it whatever happens.
    private func withSleep(_ test: (Process) async throws -> Void) async throws {
        let process = Process()
        process.executableURL = URL(filePath: Self.path)
        process.arguments = ["300"]
        try process.run()
        defer {
            process.terminate()
            process.waitUntilExit()
        }
        try await test(process)
    }

    @Test("The right process ends by a normal request to do so")
    func stops() async throws {
        try await withSleep { process in
            let found = try #require(sleep.process(process.processIdentifier))
            #expect(found.id == process.processIdentifier)
            #expect(sleep.stop(found))
            process.waitUntilExit()
            #expect(process.terminationReason == .uncaughtSignal && process.terminationStatus == SIGTERM)
            // Its number proves nothing from here on.
            #expect(sleep.process(found.id) == nil && !sleep.stop(found))
        }
    }

    @Test("Another process that got the same number is left alone")
    func reusedNumber() async throws {
        try await withSleep { process in
            let found = try #require(sleep.process(process.processIdentifier))
            let earlier = ServiceProcess(id: UInt32(found.id), version: 1)
            #expect(earlier != found && !sleep.stop(earlier))
            #expect(process.isRunning && sleep.process(found.id) == found)
        }
    }

    @Test("A process with another path, signature or user isn't the service")
    func impostors() async throws {
        try await withSleep { process in
            let id = process.processIdentifier
            #expect(StoppableService(path: "/usr/bin/sleep", signingIdentifier: "com.apple.sleep").process(id) == nil)
            #expect(StoppableService(path: Self.path, signingIdentifier: "com.apple.ptpcamerad").process(id) == nil)
            #expect(StoppableService.camera.process(id) == nil)
        }
        // The first process belongs to the system.
        #expect(StoppableService(path: "/sbin/launchd", signingIdentifier: "com.apple.xpc.launchd").process(1) == nil)
    }

    @Test("The service is where this version of macOS has it, signed as expected")
    func cameraService() throws {
        let service = StoppableService.camera
        var code: SecStaticCode?
        var requirement: SecRequirement?
        SecStaticCodeCreateWithPath(URL(filePath: service.path) as CFURL, [], &code)
        SecRequirementCreateWithString(
            "anchor apple and identifier \"\(service.signingIdentifier)\"" as CFString, [], &requirement
        )
        #expect(SecStaticCodeCheckValidity(try #require(code), [], requirement) == errSecSuccess)
    }
}
