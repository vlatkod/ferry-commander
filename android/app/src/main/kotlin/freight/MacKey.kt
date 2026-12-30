// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import freight.core.KeyProblem
import freight.core.PhoneKey
import java.io.File
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.UnrecoverableKeyException
import java.security.spec.ECGenParameterSpec

/**
 * The key by which the Macs recognise this phone. Android's Keystore has made it and never gives it
 * away, so it can't be copied to another phone.
 */
class MacKey(private val name: String, private val folder: File) : PhoneKey {
    private val store by lazy { KeyStore.getInstance(STORE).apply { load(null) } }

    @Synchronized
    override fun publicInfo(): ByteArray = guarded {
        // The Keystore also says that there is none if it just can't look. A new key would replace
        // the old one then, and no Mac would know this phone any more. So a file says that a key was
        // made, and no key is used before that is written.
        val wasMade = File(folder, "$name.key")
        if (!store.containsAlias(name)) {
            if (wasMade.exists()) throw KeyProblem.Unavailable()
            make()
        }
        wasMade.createNewFile()
        store.getCertificate(name)?.publicKey?.encoded ?: throw KeyProblem.Unavailable()
    }

    override fun sign(message: ByteArray): ByteArray = guarded {
        val key = store.getKey(name, null) as? PrivateKey ?: throw KeyProblem.Damaged()
        Signature.getInstance("SHA256withECDSA").run {
            initSign(key)
            update(message)
            sign()
        }
    }

    private fun make() {
        val settings = KeyGenParameterSpec.Builder(name, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .build()
        KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, STORE).run {
            initialize(settings)
            generateKeyPair()
        }
    }

    /** The core only wants to know whether trying again can help. */
    private inline fun <T> guarded(work: () -> T): T = try {
        work()
    } catch (problem: KeyProblem) {
        throw problem
    } catch (_: KeyPermanentlyInvalidatedException) {
        throw KeyProblem.Damaged()
    } catch (_: UnrecoverableKeyException) {
        throw KeyProblem.Damaged()
    } catch (_: Exception) {
        // The Keystore throws whatever its version and its maker like.
        throw KeyProblem.Unavailable()
    }

    private companion object {
        const val STORE = "AndroidKeyStore"
    }
}
