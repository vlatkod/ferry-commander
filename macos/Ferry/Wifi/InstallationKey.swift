// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import CryptoKit
import Foundation

/// The key by which paired phones recognise this Mac. In a Mac with a Secure Enclave, its private
/// part never leaves that chip, and what is stored is of no use on any other Mac.
final class InstallationKey: MacKey {
    private enum Kind {
        case secureEnclave(SecureEnclave.P256.Signing.PrivateKey)
        /// Only for Macs without a Secure Enclave.
        case software(P256.Signing.PrivateKey)

        /// The first byte of what is stored.
        static let secureEnclaveMark: UInt8 = 1
        static let softwareMark: UInt8 = 2

        init(stored: Data) throws(KeyProblem) {
            let key = Data(stored.dropFirst())
            do {
                switch stored.first {
                case Self.secureEnclaveMark:
                    self = .secureEnclave(try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: key))
                case Self.softwareMark:
                    self = .software(try P256.Signing.PrivateKey(rawRepresentation: key))
                default:
                    throw KeyProblem.Damaged
                }
            } catch {
                throw .Damaged
            }
        }

        static func make(inSecureEnclave: Bool) throws(KeyProblem) -> Data {
            guard inSecureEnclave else {
                return Data([softwareMark]) + P256.Signing.PrivateKey().rawRepresentation
            }
            do {
                // It can be used as soon as the Mac was unlocked once, without asking the person.
                return Data([secureEnclaveMark]) + (try SecureEnclave.P256.Signing.PrivateKey()).dataRepresentation
            } catch {
                throw .Unavailable(detail: Detail(text: "\(error)"))
            }
        }
    }

    private let kind: Kind

    /// Loads the key, or makes one if there never was any. If the stored one can't be used now,
    /// this throws and leaves it as it is: with a new one, no phone would know this Mac any more.
    ///
    /// Blocks, so don't call it on the main thread. macOS can ask the person first.
    init(from storage: some KeyStorage, hasSecureEnclave: Bool = SecureEnclave.isAvailable) throws(KeyProblem) {
        if let stored = try storage.load() {
            kind = try Kind(stored: stored)
            return
        }
        try storage.storeFirst(Kind.make(inSecureEnclave: hasSecureEnclave))
        // Another copy of the app may have been faster. And a key that can't be read again would
        // be gone with the next start.
        guard let stored = try storage.load() else { throw .Damaged }
        kind = try Kind(stored: stored)
    }

    func publicInfo() -> Data {
        switch kind {
        case .secureEnclave(let key): key.publicKey.derRepresentation
        case .software(let key): key.publicKey.derRepresentation
        }
    }

    func sign(message: Data) throws -> Data {
        do {
            return switch kind {
            case .secureEnclave(let key): try key.signature(for: message).derRepresentation
            case .software(let key): try key.signature(for: message).derRepresentation
            }
        } catch {
            throw KeyProblem.Unavailable(detail: Detail(text: "\(error)"))
        }
    }
}
