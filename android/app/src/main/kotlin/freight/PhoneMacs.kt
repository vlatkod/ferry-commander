// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import android.os.Build
import android.os.storage.StorageManager
import android.os.storage.StorageVolume
import android.provider.Settings
import freight.core.ConnectionState
import freight.core.KnownMac
import freight.core.MacAddress
import freight.core.MacCode
import freight.core.MacCopy
import freight.core.Macs
import freight.core.MacsApp
import freight.core.PairingQuestion
import freight.core.PhoneInfo
import freight.core.SharedFiles
import freight.core.StoragePlace
import freight.core.phoneName
import freight.core.readMacAddress
import freight.core.readMacCode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.asExecutor

/** The Macs, with the shared Rust code and what Android has for it. */
/** @param name how the Macs call this phone */
class PhoneMacs(private val context: Context, name: String, private val events: MacEvents) : MacCore {
    private class Scanned(val code: MacCode) : MacTarget {
        override val isCode = true
    }

    private class Typed(val address: MacAddress) : MacTarget {
        override val isCode = false
    }

    private class Asked(private val question: PairingQuestion) : MacQuestion {
        override val digits = question.digits()
        override fun equal() = question.equal()
        override fun decline() = question.decline()
        override fun wait(): KnownMac = question.wait().mac
    }

    private val gallery = Gallery(context)
    private val pictures = SmallPictures(context)

    /** What the core asks for. It decides about every request, so nothing is remembered here. */
    private val app = object : MacsApp {
        override fun shared(): SharedFiles = when (context.fileAccess()) {
            FileAccess.AllFiles -> SharedFiles.ALL_FILES
            FileAccess.Photos -> SharedFiles.PHOTOS
            FileAccess.ChosenPhotos -> SharedFiles.CHOSEN_PHOTOS
            FileAccess.Nothing -> SharedFiles.NOTHING
        }

        override fun storages(): List<StoragePlace> = context.storagePlaces()
        override fun arrived(path: String) = gallery.tell(path)
        override fun picture(path: String, edge: UShort): ByteArray? = pictures.make(path, edge.toInt())
        override fun nearby(mac: String, isNearby: Boolean) = events.nearby(mac, isNearby)
        override fun show(mac: String, state: ConnectionState) = events.show(mac, state)
        override fun copying(mac: String, copy: MacCopy?) = events.copying(mac, copy)
    }

    private val macs = Macs(
        // Which Macs are known belongs to this phone, so it isn't part of a backup.
        context.noBackupFilesDir.path,
        PhoneInfo(name, Build.MANUFACTURER, Build.MODEL),
        MacKey("macs", context.noBackupFilesDir),
        app,
    )
    private val network = MacNetwork(
        context,
        found = { name, address, port -> macs.found(name, address, port.toUShort()) },
        lost = macs::lost,
        changed = macs::networkChanged,
    )

    override fun all() = macs.all()
    override fun readCode(text: String): MacTarget? = readMacCode(text)?.let(::Scanned)
    override fun readAddress(text: String): MacTarget? = readMacAddress(text)?.let(::Typed)
    override fun openPairing() = macs.openPairing()
    override fun closePairing() = macs.closePairing()

    override fun pair(target: MacTarget): MacQuestion {
        network.awaitChoice()
        return when (target) {
            is Scanned -> Asked(macs.pairWithCode(target.code))
            is Typed -> Asked(macs.pairWithAddress(target.address))
            else -> error("not from here")
        }
    }

    override fun look(isShown: Boolean) = macs.look(isShown)
    override fun useNetwork(isOn: Boolean) = network.use(isOn)
    override fun listen(isOn: Boolean) = network.listen(isOn)
    override fun connect(mac: String) = macs.connect(mac)
    override fun disconnect(mac: String) = macs.disconnect(mac)
    override fun disconnectAll() = macs.disconnectAll()
    override fun remove(mac: String) = macs.remove(mac)

    override fun accessChanged() = macs.changed()
    override fun rename(name: String) = macs.rename(name)

    init {
        // A card was put in or taken out. The app needs this for as long as it runs.
        val watcher = object : StorageManager.StorageVolumeCallback() {
            override fun onStateChanged(volume: StorageVolume) = macs.changed()
        }
        context.getSystemService(StorageManager::class.java)
            .registerStorageVolumeCallback(Dispatchers.IO.asExecutor(), watcher)
    }
}

/** The name that the person has given the phone in Android's settings. */
fun Context.ownName(): String =
    phoneName(Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME).orEmpty()).ifEmpty { Build.MODEL }
