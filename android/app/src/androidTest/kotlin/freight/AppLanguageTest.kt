// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.LocaleManager
import android.content.Context
import android.content.res.Resources
import android.os.Build
import android.os.LocaleList
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import androidx.test.platform.app.InstrumentationRegistry
import freight.commander.R
import java.util.Locale
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class AppLanguageTest {
    private val app = ApplicationProvider.getApplicationContext<Context>()
    private val before = Locale.getDefault()
    private fun onMain(work: () -> Unit) = InstrumentationRegistry.getInstrumentation().runOnMainSync(work)

    private fun waitFor(what: () -> Boolean) {
        repeat(100) { if (!what()) Thread.sleep(50) }
        assertTrue(what())
    }

    @After
    fun undo() {
        onMain { testLanguage(app).apply(app.resources) }
        Locale.setDefault(before)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            app.getSystemService(LocaleManager::class.java).applicationLocales = LocaleList.getEmptyLocaleList()
            // Everything that Android still has to say about it.
            InstrumentationRegistry.getInstrumentation().waitForIdleSync()
        }
    }

    @Test
    fun olderPhonesLeaveTheLanguageToTheApp() {
        val language = testLanguage(app)
        assertNull(language.chosen)
        assertNull("the one of the phone stays", language.configuration())
        val ownText = app.getString(R.string.settings)
        onMain { assertTrue("the screen is made again", language.choose("de")) }
        assertEquals("de", language.chosen)
        // Also outside of the screens, such as in the notification.
        assertEquals("Einstellungen", app.getString(R.string.settings))
        assertEquals("de", Locale.getDefault().language)
        val own = checkNotNull(language.configuration())
        assertEquals("de", own.locales[0].language)
        assertEquals("the size of the text is the one of the phone", 0f, own.fontScale)
        onMain { language.choose(null) }
        assertNull(language.chosen)
        assertEquals(ownText, app.getString(R.string.settings))
    }

    @Test
    @SdkSuppress(minSdkVersion = Build.VERSION_CODES.TIRAMISU)
    fun aChoiceSurvivesTheUpdateToAndroid13() {
        onMain { testLanguage(app).choose("es") }
        val language = AppLanguage(app, isAndroids = true, "test_language")
        language.handOver()
        assertEquals("es", language.chosen)
        // Only once. Later, Android's own settings count.
        language.choose(null)
        language.handOver()
        assertNull(language.chosen)
    }

    @Test
    @SdkSuppress(minSdkVersion = Build.VERSION_CODES.TIRAMISU)
    fun newerPhonesKnowItThemselves() {
        val language = AppLanguage(app)
        assertFalse(language.choose("es"))
        val manager = app.getSystemService(LocaleManager::class.java)
        assertEquals("es", manager.applicationLocales.toLanguageTags())
        // As if it were chosen in Android's settings, which can add a country.
        manager.applicationLocales = LocaleList.forLanguageTags("de-AT")
        assertEquals("de", language.chosen)
        language.choose(null)
        assertNull(language.chosen)
        assertTrue(manager.applicationLocales.isEmpty)
        // Android tells the app a moment later, which must not happen in another test.
        waitFor { app.resources.configuration.locales == Resources.getSystem().configuration.locales }
    }
}
