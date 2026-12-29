// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Darwin
import Foundation
import Security

/// A program of macOS that Freight Commander may stop, and how to recognise it. Its name alone proves
/// nothing: any program can have it.
struct StoppableService: Sendable {
    /// In a folder that only macOS updates can change.
    let path: String
    let signingIdentifier: String

    /// The service that opens cameras and phones for Photos, Image Capture and other apps.
    /// macOS starts it when it is needed.
    ///
    /// Not verified on hardware: that it is the one that holds phones.
    static let camera = StoppableService(path: "/usr/libexec/ptpcamerad", signingIdentifier: "com.apple.ptpcamerad")

    /// The process with this number, if it is this service and belongs to this user.
    func process(_ id: pid_t) -> ServiceProcess? {
        guard var token = Self.token(of: id), Self.path(of: &token) == path,
              // macOS doesn't even give out the token of another user's process, so tests can't
              // reach this check of the user. The fields of a token are, in this order: audit user, effective user and
              // group, real user and group, process, session, and version of the process.
              token.val.1 == geteuid(), token.val.3 == getuid(),
              isSigned(token)
        else { return nil }
        return ServiceProcess(token: token)
    }

    /// Asks the service to end, as macOS itself does (SIGTERM). It is never forced to.
    /// Returns `false` if that wasn't possible.
    ///
    /// The process is checked once more. Unlike its number, its token is never used again,
    /// so the signal can't reach another process that got the same number.
    func stop(_ process: ServiceProcess) -> Bool {
        guard let signal = Self.signalWithToken, self.process(process.id) == process else { return false }
        var token = process.token
        return signal(&token, SIGTERM) == 0
    }

    /// Whether this version of macOS can send a signal to a token.
    static var canStop: Bool { signalWithToken != nil }

    private typealias SignalWithToken = @convention(c) (UnsafeMutablePointer<audit_token_t>, CInt) -> CInt

    /// `proc_signal_with_audittoken` came with macOS 14.4. Its header doesn't say so, and the
    /// app wouldn't start on older versions if it used the function directly.
    private static let signalWithToken: SignalWithToken? = {
        let everywhere = UnsafeMutableRawPointer(bitPattern: -2) // RTLD_DEFAULT
        return dlsym(everywhere, "proc_signal_with_audittoken").map { unsafeBitCast($0, to: SignalWithToken.self) }
    }()

    /// `nil` if the process is gone or belongs to another user.
    private static func token(of id: pid_t) -> audit_token_t? {
        var task = mach_port_name_t()
        // This gives no control over the process, only information about it.
        guard task_name_for_pid(mach_task_self_, id, &task) == KERN_SUCCESS else { return nil }
        defer { mach_port_deallocate(mach_task_self_, task) }
        var token = audit_token_t()
        var count = mach_msg_type_number_t(MemoryLayout<audit_token_t>.size / MemoryLayout<integer_t>.size)
        let result = withUnsafeMutablePointer(to: &token) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(task, task_flavor_t(TASK_AUDIT_TOKEN), $0, &count)
            }
        }
        return result == KERN_SUCCESS ? token : nil
    }

    private static func path(of token: inout audit_token_t) -> String? {
        var buffer = [UInt8](repeating: 0, count: 4 * Int(MAXPATHLEN))
        let length = proc_pidpath_audittoken(&token, &buffer, UInt32(buffer.count))
        return length > 0 ? String(bytes: buffer.prefix(Int(length)), encoding: .utf8) : nil
    }

    /// Whether the running code is this program, signed by Apple as a part of macOS.
    private func isSigned(_ token: audit_token_t) -> Bool {
        let attributes = [kSecGuestAttributeAudit: withUnsafeBytes(of: token) { Data($0) }] as CFDictionary
        var code: SecCode?
        var requirement: SecRequirement?
        let text = "anchor apple and identifier \"\(signingIdentifier)\"" as CFString
        guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &code) == errSecSuccess, let code,
              SecRequirementCreateWithString(text, [], &requirement) == errSecSuccess, let requirement
        else { return false }
        return SecCodeCheckValidity(code, [], requirement) == errSecSuccess
    }
}

/// One run of a service. Another process never equals it, even with the same number.
struct ServiceProcess: Equatable, Sendable {
    fileprivate let token: audit_token_t

    var id: pid_t { pid_t(bitPattern: token.val.5) }

    /// Process number, and the version that tells apart processes with the same number.
    private var instance: [UInt32] { [token.val.5, token.val.7] }

    static func == (one: Self, other: Self) -> Bool { one.instance == other.instance }

    /// For tests, which can't choose the token of a process.
    init(id: UInt32, version: UInt32) {
        token = audit_token_t(val: (0, 0, 0, 0, 0, id, 0, version))
    }

    fileprivate init(token: audit_token_t) {
        self.token = token
    }
}
