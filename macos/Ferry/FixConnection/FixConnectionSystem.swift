// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import AppKit
import IOKit
import IOKit.usb

/// Who uses a phone, as far as macOS tells for certain.
enum PhoneHolder: Equatable, Sendable {
    /// The macOS service for cameras, which can be stopped.
    case service(ServiceProcess)
    /// An app with windows, which only the user quits.
    case app(name: String)
    /// Android's developer tool.
    case adb
    /// Freight Commander in a terminal.
    case terminalApp
    /// Something else, or macOS doesn't say. `adb` may be in the way if it has the phone
    /// open as a whole.
    case unknown(adbHasDevice: Bool)
}

/// What macOS says about a phone at one moment.
struct PhoneUse: Equatable, Sendable {
    var holder: PhoneHolder
    /// Open apps that may be importing from a phone or camera through the service.
    var importers: [String] = []
}

/// What `FixConnection` needs from macOS. Tests bring their own, so that they never stop
/// anything on the Mac they run on.
protocol FixConnectionSystem: Sendable {
    /// Only looks. It opens and changes nothing.
    func use(ofPhoneAt location: UInt64) async -> PhoneUse
    /// Returns `false` if the service couldn't be asked to end.
    func stop(_ process: ServiceProcess) async -> Bool
}

struct MacSystem: FixConnectionSystem {
    func use(ofPhoneAt location: UInt64) async -> PhoneUse {
        PhoneUse(holder: USBOwners(ofDeviceAt: location).holder(Self.program), importers: Self.importers())
    }

    func stop(_ process: ServiceProcess) async -> Bool {
        StoppableService.camera.stop(process)
    }

    /// Photos and Image Capture. They use phones through the service, so they never hold one
    /// themselves. A mistake here would allow stopping the service during an import.
    static let importerIdentifiers = ["com.apple.Photos", "com.apple.Image_Capture"]

    private static func importers() -> [String] {
        importerIdentifiers.compactMap {
            NSRunningApplication.runningApplications(withBundleIdentifier: $0).first?.localizedName
        }
    }

    /// `nil` if it isn't certain what this process is.
    static func program(_ id: pid_t) -> PhoneHolder? {
        // Freight Commander itself isn't “another app”. Tests can't show this: they run in a tool without
        // windows, which isn't named anyway.
        guard id != getpid() else { return nil }
        if StoppableService.canStop, let process = StoppableService.camera.process(id) { return .service(process) }
        var buffer = [UInt8](repeating: 0, count: 4 * Int(MAXPATHLEN))
        let length = proc_pidpath(id, &buffer, UInt32(buffer.count))
        let path = String(bytes: buffer.prefix(Int(max(0, length))), encoding: .utf8)
        switch path?.split(separator: "/").last {
        case "adb": return .adb
        // Until 1.0.0 it was called ferry.
        case "freight", "ferry": return .terminalApp
        default: break
        }
        // Helpers without windows can't be quit by the user, so naming them doesn't help.
        guard let app = NSRunningApplication(processIdentifier: id), app.activationPolicy == .regular,
              let name = app.localizedName
        else { return nil }
        return .app(name: name)
    }
}

/// Who has a USB device open, from the I/O Registry.
///
/// Not verified on hardware: that phones show their part for files with USB class 6 or a
/// name with “MTP”, and that macOS tells who holds it. Otherwise the holder stays unknown.
struct USBOwners: Equatable {
    struct Part: Equatable {
        var usbClass: Int?
        var name: String?
        var owner: String?
    }

    /// Who has the device open as a whole. That doesn't have to be in the way.
    var device: String?
    var parts: [Part] = []

    /// `program` finds out what a process is.
    func holder(_ program: (pid_t) -> PhoneHolder?) -> PhoneHolder {
        let owners = parts
            .filter { $0.usbClass == 6 || $0.name?.localizedCaseInsensitiveContains("MTP") == true }
            .compactMap(\.owner)
        // Several would leave it open which one is in the way.
        if Set(owners).count == 1, let id = Self.process(owners[0]), let holder = program(id) { return holder }
        return .unknown(adbHasDevice: device.flatMap(Self.process).flatMap(program) == .adb)
    }

    /// The process number in “pid 123, name”. Parts of macOS itself have none.
    static func process(_ owner: String) -> pid_t? {
        guard owner.hasPrefix("pid "), let number = owner.dropFirst(4).split(separator: ",").first else { return nil }
        return pid_t(number).flatMap { $0 > 0 ? $0 : nil }
    }
}

extension USBOwners {
    /// Empty if there is no such device.
    init(ofDeviceAt location: UInt64) {
        self.init()
        var devices = io_iterator_t()
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOUSBHostDevice"), &devices)
            == KERN_SUCCESS
        else { return }
        Self.forEach(devices) { device in
            guard Self.property("locationID", of: device) as? UInt64 == location else { return }
            self.device = Self.property(kUSBHostPropertyExclusiveOwner, of: device) as? String
            var children = io_iterator_t()
            guard IORegistryEntryGetChildIterator(device, kIOServicePlane, &children) == KERN_SUCCESS else { return }
            Self.forEach(children) { child in
                guard IOObjectConformsTo(child, "IOUSBHostInterface") != 0 else { return }
                parts.append(Part(
                    usbClass: Self.property("bInterfaceClass", of: child) as? Int,
                    name: Self.property("kUSBString", of: child) as? String,
                    owner: Self.property(kUSBHostPropertyExclusiveOwner, of: child) as? String
                ))
            }
        }
    }

    private static func forEach(_ iterator: io_iterator_t, _ visit: (io_registry_entry_t) -> Void) {
        defer { IOObjectRelease(iterator) }
        while case let entry = IOIteratorNext(iterator), entry != 0 {
            visit(entry)
            IOObjectRelease(entry)
        }
    }

    private static func property(_ name: String, of entry: io_registry_entry_t) -> Any? {
        IORegistryEntryCreateCFProperty(entry, name as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
    }
}
