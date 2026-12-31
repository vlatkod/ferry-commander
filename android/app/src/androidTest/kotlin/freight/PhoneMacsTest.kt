// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import freight.core.ConnectionState
import freight.core.MacCopy
import freight.core.KeyProblem
import freight.core.PairingProblem
import java.io.File
import java.security.KeyFactory
import java.security.KeyStore
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.X509EncodedKeySpec
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** The key in the real Keystore, and the shared code as the app uses it. */
@RunWith(AndroidJUnit4::class)
class PhoneMacsTest {
    private val context: Context = InstrumentationRegistry.getInstrumentation().targetContext

    private val folder = File(context.cacheDir, "key").apply { mkdirs() }

    private fun deleteTheKey() = KeyStore.getInstance("AndroidKeyStore").run {
        load(null)
        deleteEntry("test")
    }

    @After
    fun clean() {
        deleteTheKey()
        folder.deleteRecursively()
    }

    /** The Keystore says the same if it can't look at the moment. */
    @Test
    fun aKeyThatSeemsToBeGoneIsNotReplaced() {
        MacKey("test", folder).publicInfo()
        deleteTheKey()
        assertThrows(KeyProblem.Unavailable::class.java) { MacKey("test", folder).publicInfo() }
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        assertFalse(store.containsAlias("test"))
    }

    @Test
    fun theKeySignsAndStaysTheSame() {
        val info = MacKey("test", folder).publicInfo()
        // After the next start of the app.
        val key = MacKey("test", folder)
        assertArrayEquals(info, key.publicInfo())
        val public = KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(info)) as ECPublicKey
        assertEquals(256, public.params.order.bitLength())
        val message = "what the Mac wants to be signed".toByteArray()
        val isRight = Signature.getInstance("SHA256withECDSA").run {
            initVerify(public)
            update(message)
            verify(key.sign(message))
        }
        assertTrue(isRight)
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        assertNull("it can't be copied", store.getKey("test", null).encoded)
    }

    @Test
    fun theSharedCodeUsesTheKeyOfThisPhone() {
        val nobody = object : MacEvents {
            override fun nearby(mac: String, isNearby: Boolean) = Unit
            override fun show(mac: String, state: ConnectionState) = Unit
            override fun copying(mac: String, copy: MacCopy?) = Unit
        }
        val macs = PhoneMacs(context, context.ownName(), nobody)
        assertNull(macs.readCode("https://example.org"))
        assertNull(macs.readAddress("192.168.1.20"))
        // Never outside the own network. The key is checked before that.
        val far = checkNotNull(macs.readAddress("8.8.8.8:443"))
        assertFalse(far.isCode)
        assertThrows(PairingProblem.Cancelled::class.java) { macs.pair(far) }
        macs.openPairing()
        assertThrows(PairingProblem.Elsewhere::class.java) { macs.pair(far) }
        macs.closePairing()
        macs.useNetwork(true)
        macs.listen(true)
        macs.look(true)
        macs.look(false)
        macs.listen(false)
        macs.useNetwork(false)
        assertNotNull(macs.all())
        // Backups never contain this folder.
        assertTrue(context.noBackupFilesDir.path.startsWith(File(context.dataDir, "no_backup").path))
    }
}
