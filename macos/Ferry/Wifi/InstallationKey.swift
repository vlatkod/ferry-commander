// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import CryptoKit
import CryptoTokenKit
import Foundation

/// The key by which paired phones recognise this Mac. In a Mac with a Secure Enclave, its private
/// part never leaves that chip, and what is stored is of no use on any other Mac.
final class InstallationKey: MacKey {
    private enum Kind {
        case secureEnclave(SecureEnclave.P256.Signing.PrivateKey)
        /// Only for Macs without a Secure Enclave.
        case software(P256.Signing.PrivateKey)

        /// The byte before the key in what is stored.
        static let secureEnclaveMark: UInt8 = 1
        static let softwareMark: UInt8 = 2

        /// Checks that nothing has changed since `store` before the Secure Enclave gets it.
        /// CryptoKit ends the whole app for some damaged keys, and macOS never answers for others.
        init(stored: Data) throws(KeyProblem) {
            let parts = stored.dropFirst(SHA256.byteCount)
            guard Data(stored.prefix(SHA256.byteCount)) == Data(SHA256.hash(data: parts)) else { throw .Damaged }
            let key = Data(parts.dropFirst())
            do {
                switch parts.first {
                case Self.secureEnclaveMark:
                    self = .secureEnclave(try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: key))
                case Self.softwareMark:
                    self = .software(try P256.Signing.PrivateKey(rawRepresentation: key))
                default:
                    throw KeyProblem.Damaged
                }
            } catch {
                throw Self.problem(error)
            }
        }

        /// Tells what will never work from what may work later.
        static func problem(_ error: any Error) -> KeyProblem {
            if let problem = error as? KeyProblem { return problem }
            // The last one is `invalidatedDeviceKey`, which older versions of Xcode don't know.
            let never = [TKError.Code.corruptedData.rawValue, TKError.Code.badParameter.rawValue,
                         TKError.Code.objectNotFound.rawValue, -10]
            let code = (error as NSError).domain == TKErrorDomain ? (error as NSError).code : 0
            if error is CryptoKitError || never.contains(code) {
                return .Damaged
            }
            return .Unavailable(detail: Detail(text: "\(error)"))
        }

        private static func store(_ mark: UInt8, _ key: Data) -> Data {
            let parts = Data([mark]) + key
            return Data(SHA256.hash(data: parts)) + parts
        }

        static func make(inSecureEnclave: Bool) throws(KeyProblem) -> Data {
            guard inSecureEnclave else {
                return store(softwareMark, P256.Signing.PrivateKey().rawRepresentation)
            }
            do {
                // It can be used as soon as the Mac was unlocked once, without asking the person.
                return store(secureEnclaveMark, try SecureEnclave.P256.Signing.PrivateKey().dataRepresentation)
            } catch {
                // There is no key yet that could be damaged.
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

    /// Makes a new key in place of the stored one, which is gone then. Every phone has to be paired
    /// again, so only the person can decide this. It is the way out if the old key can't be used
    /// any more, for example because everything was moved to a new Mac.
    init(replacingTheOneIn storage: some KeyStorage, hasSecureEnclave: Bool = SecureEnclave.isAvailable)
        throws(KeyProblem)
    {
        try storage.replace(with: Kind.make(inSecureEnclave: hasSecureEnclave))
        guard let stored = try storage.load() else { throw .Damaged }
        kind = try Kind(stored: stored)
    }

    /// For the tests.
    static func problem(_ error: any Error) -> KeyProblem { Kind.problem(error) }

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
            throw Kind.problem(error)
        }
    }
}
