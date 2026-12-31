// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.LocaleManager
import android.content.Context
import android.content.res.Configuration
import android.content.res.Resources
import android.os.Build
import android.os.LocaleList
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import java.util.Locale

/** The languages of the app, by the names that they have themselves. */
val Languages = listOf("en" to "English", "de" to "Deutsch", "es" to "Español", "ja" to "日本語", "ar" to "العربية")

/**
 * The language of the app. From Android 13 on, it is the one in Android's own settings, and Android
 * does everything. Before that, the app has to remember it and to use it for all its texts.
 */
class AppLanguage(
    private val context: Context,
    private val isAndroids: Boolean = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU,
    name: String = "language",
) {
    private val values by lazy { context.getSharedPreferences(name, Context.MODE_PRIVATE) }

    /** Counts the choices, for what isn't made again by itself. */
    var changes by mutableIntStateOf(0)
        private set

    /** One of [Languages], or nothing if it is the language of the phone. */
    val chosen: String?
        get() {
            val tag = if (isAndroids && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                // It can have a country too.
                context.getSystemService(LocaleManager::class.java).applicationLocales.takeIf { !it.isEmpty }?.get(0)?.language
            } else {
                values.getString("tag", null)
            }
            return tag?.takeIf { it in Languages.map(Pair<String, String>::first) }
        }

    /** Returns whether the screen has to be made again. Android does that itself if it knows of it. */
    fun choose(tag: String?): Boolean {
        if (isAndroids && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.getSystemService(LocaleManager::class.java).applicationLocales = LocaleList.forLanguageTags(tag.orEmpty())
            return false
        }
        values.edit { putString("tag", tag) }
        apply(context.resources)
        changes += 1
        return true
    }

    /** The phone has got Android 13 since the choice. From now on, Android remembers it. */
    fun handOver() {
        if (!isAndroids) return
        val tag = values.getString("tag", null) ?: return
        if (chosen == null) choose(tag)
        values.edit { remove("tag") }
    }

    /**
     * What an activity has to use instead of the language of the phone. Nothing if that is right, or
     * if Android knows it.
     */
    fun configuration(): Configuration? {
        if (isAndroids) return null
        val tag = chosen ?: return null
        return Configuration().apply {
            // Otherwise the size of the text would be the usual one again.
            fontScale = 0f
            setLocales(LocaleList(Locale.forLanguageTag(tag)))
        }
    }

    /**
     * For the texts outside of an activity, such as in the notification. All of them have the same
     * resources. Android sets the language of the phone again whenever anything changes, such as
     * its direction, so call this then too.
     */
    fun apply(resources: Resources) {
        if (isAndroids) return
        val phones = Resources.getSystem().configuration.locales
        val locales = chosen?.let { LocaleList(Locale.forLanguageTag(it)) } ?: phones
        if (resources.configuration.locales == locales) return
        // For numbers and the order of names.
        LocaleList.setDefault(locales)
        val configuration = Configuration(resources.configuration).apply { setLocales(locales) }
        @Suppress("DEPRECATION")
        resources.updateConfiguration(configuration, resources.displayMetrics)
    }
}
