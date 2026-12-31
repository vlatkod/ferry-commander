// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context

/** Nothing is chosen yet, and what the person who uses this phone has chosen stays. */
fun testChoices(context: Context): Choices {
    context.deleteSharedPreferences("test_settings")
    // Android would make the screen of the test again, and then it would be the one of the app.
    return Choices(context, "test_settings") {}
}

/** As on Android 12 and older, where the app has to remember it. */
fun testLanguage(context: Context): AppLanguage {
    context.deleteSharedPreferences("test_language")
    return AppLanguage(context, isAndroids = false, "test_language")
}
