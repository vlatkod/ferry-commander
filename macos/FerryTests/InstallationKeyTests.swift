// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import CryptoKit
import CryptoTokenKit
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

        func replace(with key: Data) throws(KeyProblem) {
            if let problem { throw problem }
            self.key = key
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
    }

    /// The check comes before anything looks at the key. Never try this with the Secure Enclave: if
    /// the check were broken, damaged keys could end the service of macOS that all apps share.
    @Test
    func everyDamageIsNoticed() throws {
        let storage = Storage()
        _ = try InstallationKey(from: storage, hasSecureEnclave: false)
        let stored = try #require(storage.key)
        var damaged = stored.indices.map { place in
            var key = stored
            key[place] ^= 1
            return key
        }
        damaged += (0..<stored.count).map { stored.prefix($0) } + [stored + [0]]
        for key in damaged {
            storage.key = key
            #expect(throws: KeyProblem.Damaged) { try InstallationKey(from: storage) }
            #expect(storage.key == key)
        }
    }

    @Test
    func onlyThePersonReplacesAKey() throws {
        let storage = Storage()
        let old = try InstallationKey(from: storage, hasSecureEnclave: false)
        storage.key = Data("damaged".utf8)
        let new = try InstallationKey(replacingTheOneIn: storage, hasSecureEnclave: false)
        #expect(new.publicInfo() != old.publicInfo())
        #expect(try InstallationKey(from: storage).publicInfo() == new.publicInfo())
    }

    @Test
    func whatMayWorkLaterIsNotCalledDamaged() {
        func isDamaged(_ code: TKError.Code) -> Bool { InstallationKey.problem(TKError(code)) == .Damaged }
        #expect(isDamaged(.corruptedData) && isDamaged(.objectNotFound))
        #expect(InstallationKey.problem(NSError(domain: TKErrorDomain, code: -10)) == .Damaged)
        #expect(!isDamaged(.communicationError) && !isDamaged(.authenticationFailed))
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
