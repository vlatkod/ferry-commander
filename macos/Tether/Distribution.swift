// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

/// Where this copy of the app comes from.
///
/// The build setting is read only here. Everything else that differs between the
/// two versions asks `Distribution.current`.
enum Distribution {
    /// Runs in the App Sandbox, so it can't stop other apps.
    case appStore
    /// Runs outside the App Sandbox.
    case homebrew

    #if APP_STORE
        static let current = Distribution.appStore
    #elseif HOMEBREW
        static let current = Distribution.homebrew
    #else
        #error("Build with AppStore.xcconfig or Homebrew.xcconfig")
    #endif
}
