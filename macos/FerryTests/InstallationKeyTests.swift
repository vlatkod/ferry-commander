// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import CryptoKit
import Foundation
import Testing

struct InstallationKeyTests {
    /// Keeps the key in the memory. The tests never touch the Keychain of the person.
    private final class Storage: KeyStorage {
        var key: Data?
        var problem: KeyProblem?
        /// Somebody else is faster with this one.
        var other: Data?

        func load() throws(KeyProblem) -> Data? {
            if let problem { throw problem }
            return key
        }

        func storeFirst(_ key: Data) throws(KeyProblem) {
            if self.key == nil { self.key = other ?? key }
        }
    }

    @Test(arguments: [false, true])
    func theSameKeyIsThereAfterTheNextStart(hasSecureEnclave: Bool) throws {
        // Macs of the CI may have none.
        guard !hasSecureEnclave || SecureEnclave.isAvailable else { return }
        let storage = Storage()
        let first = try InstallationKey(from: storage, hasSecureEnclave: hasSecureEnclave)
        let stored = storage.key
        let second = try InstallationKey(from: storage, hasSecureEnclave: hasSecureEnclave)
        #expect(first.publicInfo() == second.publicInfo())
        #expect(storage.key == stored)
        // The core accepts it, and it is a real key.
        _ = try CoreKey(key: second)
        let message = Data("message".utf8)
        let signature = try P256.Signing.ECDSASignature(derRepresentation: second.sign(message: message))
        let key = try P256.Signing.PublicKey(derRepresentation: first.publicInfo())
        #expect(key.isValidSignature(signature, for: message))
    }

    @Test
    func aKeyThatCannotBeReadIsNeverReplaced() throws {
        let storage = Storage()
        _ = try InstallationKey(from: storage, hasSecureEnclave: false)
        let stored = try #require(storage.key)
        let locked = KeyProblem.Unavailable(detail: Detail(text: "locked"))
        storage.problem = locked
        #expect(throws: locked) { try InstallationKey(from: storage) }
        storage.problem = nil
        #expect(storage.key == stored)
        // Damaged, of an unknown kind, or nothing at all.
        for damaged in [stored.dropLast(), Data([9]) + stored.dropFirst(), Data()] {
            storage.key = Data(damaged)
            #expect(throws: KeyProblem.Damaged) { try InstallationKey(from: storage) }
            #expect(storage.key == Data(damaged))
        }
    }

    /// The Secure Enclave opens some of these without a word.
    @Test(.enabled(if: SecureEnclave.isAvailable))
    func aDamagedKeyOfTheSecureEnclaveIsNoticed() throws {
        let storage = Storage()
        _ = try InstallationKey(from: storage)
        storage.key![storage.key!.count / 2] ^= 1
        #expect(throws: KeyProblem.self) {
            try CoreKey(key: InstallationKey(from: storage))
        }
    }

    @Test
    func theFasterOneWins() throws {
        let other = Storage()
        let faster = try InstallationKey(from: other, hasSecureEnclave: false)
        let storage = Storage()
        storage.other = other.key
        let key = try InstallationKey(from: storage, hasSecureEnclave: false)
        #expect(key.publicInfo() == faster.publicInfo())
    }
}
