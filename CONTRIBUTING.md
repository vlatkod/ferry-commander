# Contributing to Tether

Thank you for helping. Tether is at an early stage: see the
[README](README.md#what-works-today) for what works and
[architecture.md](docs/architecture.md) for what is planned.

## Data safety comes first

Losing a user's file is the worst thing this app can do. The
[rules that protect files](docs/requirements.md#rules-that-protect-files-trf)
and the rest of [requirements.md](docs/requirements.md) win over speed,
convenience and tidy code. A change that touches copying, moving, renaming,
replacing or deleting needs a test that fails when the protection is broken.

## Ways to help

- **Try your phone.** Run the [hardware tests](docs/hardware-kit.md), or send a
  [device report](https://github.com/vlatkod/tether-commander/issues/new?template=device-report.yml).
  No programming needed.
- **Fix or build something.** Look through the
  [open issues](https://github.com/vlatkod/tether-commander/issues). Comment on
  one before you start, so two people don't do the same work. Open an issue
  before a large change.
- **Report a security problem** privately, as described in
  [SECURITY.md](SECURITY.md).

## Set up

You need the Xcode Command Line Tools, [rustup](https://rustup.rs) and, to run the
dependency check, cargo-deny 0.22. Fork the repository on GitHub, clone your
fork, and run these in its folder:

```sh
rustup toolchain install
cargo install --locked cargo-deny@0.22.3
```

The first installs the Rust version named in `rust-toolchain.toml`. The second
compiles cargo-deny, the version CI uses, which takes a few minutes.

The Mac app also needs Xcode 26.6 or later, but no Apple account. Xcode builds the
Rust core before the app, so there is no extra step. The first time takes a few
minutes and downloads the crates.

## Check your change

Run all of these before opening a pull request. CI runs them too.

```sh
cargo fmt --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace
cargo check --locked --workspace
cargo deny --config deny.toml --locked check
```

`cargo fmt` without `--check` fixes the formatting. `cargo check` matters because
the tests turn on the virtual phone, and this builds without it, as released.

If you changed something in `macos/`, `ffi/` or `core/`, also test one version of the Mac app and
build the other:

```sh
xcodebuild test -project macos/Tether.xcodeproj -scheme Tether-AppStore \
  -destination 'platform=macOS' -derivedDataPath build CODE_SIGNING_ALLOWED=NO
xcodebuild build -project macos/Tether.xcodeproj -scheme Tether-Homebrew \
  -configuration Release-Homebrew -destination 'generic/platform=macOS' \
  -derivedDataPath build CODE_SIGNING_ALLOWED=NO
```

The results go to `build/`, which Git ignores and you can delete at any time. CI
also treats Swift warnings as errors: add `SWIFT_TREAT_WARNINGS_AS_ERRORS=YES` to
do the same.

## Testing without a phone

`cargo test` needs no hardware. The core tests use the virtual device in
`mtp-rs`, which runs the whole MTP exchange against a folder on your computer.
[core/tests/devices.rs](core/tests/devices.rs) shows how to set one up:

```sh
cargo test --locked -p tether-core --test devices
```

The virtual device cannot show how real phones connect, lock or how fast they
are. If your change depends on that, mark the assumption in a comment and say in
the pull request that it is not verified on hardware.

[docs/hardware-kit.md](docs/hardware-kit.md) says how to run the hardware tests on a real
phone. This runs the same tool with a virtual one, also inside the App Sandbox:

```sh
hardware-kit/start.sh check
```

It lists the USB devices of your Mac, like the tests with the virtual device, but works only
with the virtual phone. You can leave a real one connected.

## The Mac app

Open `macos/Tether.xcodeproj`, choose the scheme `Tether-AppStore` or
`Tether-Homebrew`, and run it. Xcode signs it for your Mac only.

- **Files:** put app code in `macos/Tether/` and tests in `macos/TetherTests/`.
  Xcode picks up new files by itself, so `project.pbxproj` does not change.
- **Build settings** belong in the `.xcconfig` files in `macos/Config/`, not in the
  project. If Xcode writes one into `project.pbxproj`, move it.
- **The Rust core:** use the types in `macos/Tether/Core/`, and not the generated ones
  called `Core…`. The generated code is in `build/core/`. To see it, or to find out why
  it can't be built, run `macos/build-core.sh app`.
- **The two versions:** code asks `Distribution.current` which one it is part of.
  [architecture.md](docs/architecture.md#the-two-mac-app-versions) lists the
  differences.
- **Permissions:** `macos/Config/AppStore.entitlements` holds only what
  [requirements.md](docs/requirements.md) lists. Explain any addition in the pull
  request.
- **Tests** use Swift Testing. They compile the app's files themselves instead of
  starting the app, so no window opens. They therefore need no `import Tether`, and
  can't use `TetherApp.swift`. `Bundle.main` is then Apple's test tool, not Tether:
  text and other resources looked up there are not found, and text silently falls
  back to its key. Pass `bundle: #bundle`, which is right in the app and in tests.
  Pass in a settings store too: `UserDefaults.standard` would keep values between
  test runs.
- **Tests with a phone:** [CoreTests.swift](macos/TetherTests/CoreTests.swift) shows how
  to connect a virtual one. Only the tests have it. The app must build without it.
  [StandInCore.swift](macos/TetherTests/StandInCore.swift) replaces the whole core, for
  states such as "locked" that the virtual one doesn't have.
- **Text:** write English text in the code with `bundle: #bundle` and a `comment`
  for translators, as in `Text("Unlock the device.", bundle: #bundle, comment: "…")`.
  Xcode adds it to `macos/Tether/Localizable.xcstrings` when it builds. `xcodebuild`
  does not, so after the test command above, run this. CI fails if the catalog is
  out of date.

  ```sh
  xcrun xcstringstool sync macos/Tether/Localizable.xcstrings --stringsdata \
    build/Build/Intermediates.noindex/Tether.build/Debug-AppStore/Tether.build/Objects-normal/"$(uname -m)"/*.stringsdata
  ```

  If the catalog has a merge conflict, keep the entries of both sides, then build
  and run the command. It does not bring back lost plural forms or translations.

## The interface between Rust and Swift

`ffi/` turns the core into Swift with [UniFFI](https://mozilla.github.io/uniffi-rs/).
The comment at the top of [ffi/src/lib.rs](ffi/src/lib.rs) says how to add something,
and [architecture.md](docs/architecture.md#from-rust-to-swift) why it is built this way.
Keep it small, and leave decisions to the core. `cargo test -p tether-ffi` tests it
without Xcode.

## Code

- The core returns typed states and errors and has no display text. All wording
  belongs to the apps. `mtp-rs` types stay inside the core.
- No `unsafe` code.
- Names and other text from a phone are untrusted. Make control characters
  visible before printing them.
- Start each source file with the short MPL notice. Copy it from an existing
  file.
- Write user-facing text in plain English, following the wording in the
  prototypes in `design/`.
- Explain in comments why the code does something, not what it does.
- Avoid new dependencies. If one is needed, explain why in the pull request. Its
  licence must allow App Store distribution, which `cargo deny` checks against
  [deny.toml](deny.toml). `mtp-rs` stays pinned to an exact version.

## Pull requests

1. Make a branch for one change.
2. Keep your email private if you like: every commit shows it. GitHub gives you a
   `noreply` address under Settings, Emails.
3. Open the pull request and fill in the template. Mention the requirement IDs it
   affects, such as `TRF-4`.
4. CI must pass, and a maintainer reviews the change before merging it. If you
   hear nothing, leave a comment.

Never include serial numbers, private file names or other personal data in code,
tests, logs, issues or pull requests.

## Licence of contributions

Contributions come in under the same licence as the project, the
[Mozilla Public License 2.0](LICENSE). By opening a pull request you agree to
this and confirm that you have the right to submit the work.

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).
