// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import dnssd

/// Announces this Mac in the network. The usual way would tell the name of the Mac, so each
/// address gets a random host name of its own, and is announced only in its own network.
final class Bonjour: @unchecked Sendable {
    /// Everything below is only used on this queue, where macOS also calls back.
    private let queue = DispatchQueue(label: "bonjour")
    private var entries: [WifiAnnouncement] = []
    private var running: [DNSServiceRef] = []
    private var isDenied = false
    private var isRestarting = false
    /// Told whether macOS keeps the app out of the local network.
    private let onDenied: @Sendable (Bool) -> Void

    init(onDenied: @escaping @Sendable (Bool) -> Void) {
        self.onDenied = onDenied
        // macOS doesn't say that the person has allowed it in the System Settings meanwhile.
        NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: nil
        ) { [weak self] _ in self?.tryAgain() }
    }

    private func tryAgain() {
        queue.async { [self] in if isDenied { restart() } }
    }

    private func note(isDenied: Bool) {
        self.isDenied = isDenied
        onDenied(isDenied)
    }

    /// Announces exactly these from now on. Nothing from before is announced once this returns.
    func announce(_ entries: [WifiAnnouncement]) {
        queue.sync {
            self.entries = entries
            restart()
        }
    }

    private func restart() {
        running.forEach(DNSServiceRefDeallocate)
        running = []
        entries.forEach(start)
    }

    private func start(_ entry: WifiAnnouncement) {
        // Interface 0 would mean every network.
        guard entry.interface != 0, entry.address.count == 4 else { return }
        let me = Unmanaged.passUnretained(self).toOpaque()
        let host = "\(entry.host).local."
        var connection: DNSServiceRef?
        guard check(DNSServiceCreateConnection(&connection)), let connection else { return }
        running.append(connection)
        var record: DNSRecordRef?
        let registered = entry.address.withUnsafeBytes { address in
            DNSServiceRegisterRecord(
                connection, &record, DNSServiceFlags(kDNSServiceFlagsUnique), entry.interface, host,
                UInt16(kDNSServiceType_A), UInt16(kDNSServiceClass_IN), 4, address.baseAddress, 120,
                { _, _, _, error, me in Bonjour.ended(error, me) }, me
            )
        }
        guard check(registered), check(DNSServiceSetDispatchQueue(connection, queue)) else { return }
        var service: DNSServiceRef?
        // Nothing but the port: no text, and no other name if this one is taken.
        let error = DNSServiceRegister(
            &service, DNSServiceFlags(kDNSServiceFlagsNoAutoRename), entry.interface, entry.name, entry.service, "local.",
            host, entry.port.bigEndian, 0, nil, { _, _, error, _, _, _, me in Bonjour.ended(error, me) }, me
        )
        guard check(error), let service else { return }
        running.append(service)
        _ = check(DNSServiceSetDispatchQueue(service, queue))
    }

    private static func ended(_ error: DNSServiceErrorType, _ me: UnsafeMutableRawPointer?) {
        guard let me else { return }
        let bonjour = Unmanaged<Bonjour>.fromOpaque(me).takeUnretainedValue()
        if bonjour.check(error) { bonjour.note(isDenied: false) }
    }

    /// Returns whether it worked.
    private func check(_ error: DNSServiceErrorType) -> Bool {
        switch Int(error) {
        case kDNSServiceErr_NoError:
            return true
        case kDNSServiceErr_PolicyDenied:
            note(isDenied: true)
        case kDNSServiceErr_ServiceNotRunning:
            // The service of macOS was restarted, and has forgotten everything.
            // Each entry notices that.
            guard !isRestarting else { break }
            isRestarting = true
            queue.asyncAfter(deadline: .now() + 5) { [weak self] in
                guard let self else { return }
                isRestarting = false
                restart()
            }
        default:
            // The phone can still scan a code, which has the address.
            break
        }
        return false
    }
}
