// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import Foundation
import Security

/// Where `InstallationKey` is kept. Tests bring their own.
protocol KeyStorage {
    /// `nil` only if there never was a key. Everything else that goes wrong has to be thrown.
    func load() throws(KeyProblem) -> Data?

    /// Stores the first key. Never replaces one that is there.
    func storeFirst(_ key: Data) throws(KeyProblem)

    /// Stores a key also if there is one. The old one is gone then.
    func replace(with key: Data) throws(KeyProblem)
}

/// The Keychain of macOS. The key stays on this Mac: it isn't synchronised, and neither is it of
/// use anywhere else, see `InstallationKey`.
///
/// There are two. The newer one, called data protection keychain, belongs to the app alone, but
/// only apps with a provisioning profile may use it. That is the App Store version. The Homebrew
/// version has none, so its key is in the login keychain. There, macOS asks the person if another
/// program wants to read it. Each version looks only in its own, so they never share a key.
struct Keychain: KeyStorage {
    private static let service = "Freight Commander"
    private static let account = "key-of-this-mac"

    /// Asked of the app itself. Looking for a key in the wrong keychain gives no error: it just
    /// isn't found, and a second one would be made.
    private let isProtected: Bool = {
        guard let app = SecTaskCreateFromSelf(nil) else { return false }
        return SecTaskCopyValueForEntitlement(app, "com.apple.application-identifier" as CFString, nil) != nil
    }()

    private var query: [CFString: Any] {
        [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: Self.service,
            kSecAttrAccount: Self.account,
            kSecUseDataProtectionKeychain: isProtected,
        ]
    }

    func load() throws(KeyProblem) -> Data? {
        var query = query
        query[kSecReturnData] = true
        var found: CFTypeRef?
        switch SecItemCopyMatching(query as CFDictionary, &found) {
        case errSecSuccess:
            guard let key = found as? Data else { throw .Damaged }
            return key
        case errSecItemNotFound:
            return nil
        case let status:
            throw Self.problem(status)
        }
    }

    func storeFirst(_ key: Data) throws(KeyProblem) {
        var item = query
        item[kSecValueData] = key
        item[kSecAttrLabel] = Self.service
        item[kSecAttrSynchronizable] = false
        if isProtected {
            // Not before the Mac was unlocked for the first time, and never in a backup for
            // another one.
            item[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        }
        let status = SecItemAdd(item as CFDictionary, nil)
        guard status == errSecSuccess || status == errSecDuplicateItem else { throw Self.problem(status) }
    }

    func replace(with key: Data) throws(KeyProblem) {
        switch SecItemUpdate(query as CFDictionary, [kSecValueData: key] as CFDictionary) {
        case errSecSuccess:
            return
        case errSecItemNotFound:
            try storeFirst(key)
        case let status:
            throw Self.problem(status)
        }
    }

    private static func problem(_ status: OSStatus) -> KeyProblem {
        let text = SecCopyErrorMessageString(status, nil) as String? ?? ""
        return .Unavailable(detail: Detail(text: "\(status) \(text)"))
    }
}
