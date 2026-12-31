# Releasing

One version tag releases all downloads from the same commit, all with the same version:

| Download | Goes to |
|---|---|
| Mac app, Homebrew version | `Freight-Commander-1.2.3.dmg` in the GitHub Release, and the cask `freight-commander` in the tap |
| Terminal app, with shell completions and manual pages | `freight-cli-1.2.3.zip` in the GitHub Release, and the formula `freight-cli` in the tap |
| Android app | `Freight-Commander-1.2.3.apk` in the GitHub Release. The same app as a bundle for Google Play is an artifact of the run, and is uploaded by hand |
| Mac app, App Store version | App Store Connect. Submitting it for review is done by hand |

Everything runs in [release.yml](../.github/workflows/release.yml), with the scripts in
`scripts/release/`. Both programs for the Mac run on Apple silicon and Intel.

**The Android app was never signed with a real key.** Only the [dry run](#dry-run) was tried.
Make a [release candidate](#candidates) first.

## Set up once

Only the owner of the project does this. Send certificates, keys and passwords to nobody,
and never commit them. The only exception is the key for Android, if Google Play signs with it
([below](#5-android)).

Do it in this order, because nothing protects the secrets before step 2.

### 1. Repository

1. Make the repository public. For private ones, GitHub offers no approvals on the free
   plan, so the workflow does nothing in a private repository.
2. Turn the workflows on.
3. Under Settings, Rules, add a **tag ruleset** for `v*` that restricts creating, updating
   and deleting tags. Only you may bypass it.
4. Under Settings, General, Releases, turn on **release immutability**. GitHub then refuses
   to change a published release and its tag, and people can check where a file comes from.

### 2. Environment

Under Settings, Environments, create one called exactly `release`:

- **Required reviewers:** you. Leave "Prevent self-review" off, or you can't approve your
  own releases.
- **Deployment branches and tags:** "Selected branches and tags", with one rule of the kind
  **tag** and the pattern `v*`. No branches.
- Turn off "Allow administrators to bypass configured protection rules".

The workflow checks the first two and stops if they are missing.

### 3. Homebrew tap

1. Check that Homebrew's main list still has no cask `freight-commander` and no formula `freight-cli`.
2. Create the public repository `vlatkod/homebrew-tap` with a README, so that it has a
   branch. The workflow creates `Casks/freight-commander.rb` and `Formula/freight-cli.rb`.

### 4. Apple

This needs a paid membership in the Apple Developer Program.

1. **Certificates.** Create them in Xcode under Settings, Accounts, Manage Certificates, or
   on [developer.apple.com](https://developer.apple.com/account/resources/certificates):
   "Developer ID Application", "Apple Distribution" and "Mac Installer Distribution".
   Choose the G2 intermediary for the first if you are asked.
2. **App ID** `cc.alwayscompile.ferrycommander`, under Identifiers. It needs no capabilities.
3. **Provisioning profile** of the kind "Mac App Store Connect", for this App ID and the
   "Apple Distribution" certificate.
4. **App record** in App Store Connect: a new macOS app with this bundle identifier. The
   first version also needs the listing before it can be submitted. Drafts are in
   [app-store](app-store/README.md).
5. **API key** in App Store Connect, under Users and Access, Integrations, App Store
   Connect API: a **team key** with the role **Developer**. Keys of a single person can't
   notarise. The key can be downloaded only once.

### 5. Android

Two things can never be changed once somebody has installed the app: its ID and its key.

1. **Make the key** on your own computer. `keytool` comes with every JDK. It asks for a new
   password; make it a long one. The name can be read by everybody who has the app.

   ```sh
   keytool -genkeypair -keystore freight.p12 -storetype pkcs12 -alias freight \
     -keyalg RSA -keysize 4096 -validity 20000 -dname "CN=Freight Commander"
   ```

   **Keep the file and the password in two safe places.** Whoever has both can publish
   updates in your name. Without them, nobody gets an update any more: everybody would have
   to remove the app and install another one.
2. **Write down the certificate.** This prints its checksum in the form that is needed. Put
   it into `android/gradle.properties` as `freight.certificate`. It is no secret. The release
   stops if it was signed with another key.

   ```sh
   keytool -exportcert -keystore freight.p12 -alias freight -file freight.cer
   shasum -a 256 freight.cer
   ```

3. **On Google Play**, if the app is also for that store, create the app, but release nothing
   yet. By default Google makes a key of its own. Then the app from the store and the one from
   GitHub have different keys, and nobody can change from one to the other without removing it.
   To use your own, open the page about Play app signing, choose **Change key**, and give
   Google a copy of the key in the way that is described there. This is
   [possible only until the first release](https://support.google.com/googleplay/android-developer/answer/9842756)
   in open testing or production. If you would rather give Google no copy, leave the
   app out of the store, or accept two different apps.
4. **Set the ID** as `freight.applicationId` in the same file. If the app is also for a
   store, upload a first build there **before** the ID is public, because it belongs to
   whoever uploads it first. A test track that is not open is enough. That build is made and
   signed on your own computer, without writing the ID into the repository. Make it from
   **`main` as it is on GitHub**, in a folder without changes: the build number is the number of
   commits, stores never take a lower one again, and other branches can have more commits.

   ```sh
   git fetch origin && git worktree add ../freight-first origin/main && cd ../freight-first
   export ANDROID_HOME=~/Library/Android/sdk APPLICATION_ID=…
   scripts/release/build-android.sh
   KEYSTORE=/path/to/freight.p12 UNSIGNED="$PWD/build/release/android/unsigned" \
     scripts/release/sign-android.sh
   ```

The bundle for Google Play is signed with the same key. Google recommends another one for
uploads, so that the real key is needed less often. The scripts don't support that yet.

The release stops while the ID or the checksum is missing. Until then, builds have an ID that
begins with `org.example`.

### 6. Secrets

Add these **to the environment `release`**, not to the repository. Secrets of the repository
need no approval.

| Name | Contains |
|---|---|
| `DEVELOPER_ID_CERTIFICATE` | The certificate "Developer ID Application" with its private key, as a `.p12` file in Base64 |
| `DEVELOPER_ID_CERTIFICATE_PASSWORD` | The password of that file |
| `APP_STORE_CERTIFICATES` | The certificates "Apple Distribution" and "3rd Party Mac Developer Installer" (that is "Mac Installer Distribution") with their private keys, both in **one** `.p12` file in Base64 |
| `APP_STORE_CERTIFICATES_PASSWORD` | The password of that file |
| `APP_STORE_PROVISIONING_PROFILE` | The `.provisionprofile` file in Base64 |
| `APP_STORE_CONNECT_KEY` | The text of the `.p8` file, with the lines `BEGIN` and `END` |
| `APP_STORE_CONNECT_KEY_ID` | The key ID, from the list of keys |
| `APP_STORE_CONNECT_ISSUER_ID` | The issuer ID, above that list |
| `ANDROID_KEYSTORE` | The file `freight.p12` in Base64 |
| `ANDROID_KEYSTORE_PASSWORD` | Its password |
| `HOMEBREW_TAP_TOKEN` | A [fine-grained token](https://github.com/settings/personal-access-tokens) with access to **only** `vlatkod/homebrew-tap` and the permission Contents: read and write |

To make a `.p12` file, open Keychain Access, choose My Certificates, select the certificate
(for the App Store, both), and export it with a long new password. Then copy it as Base64
and paste it into GitHub:

```sh
base64 -i certificate.p12 | pbcopy
```

Delete the files that you have exported from the keychain afterwards, and keep the certificates
with their keys in a safe place. **Don't delete `freight.p12`:** that file is the key itself.

If a key could have leaked, revoke it at Apple or GitHub first, and then replace it. **The key
for Android can't be revoked.** Change the password and the secret at once if only those have
leaked. If somebody can have the key itself, warn people on the page of the releases, because
an app from another place could pass as an update of this one. Apps from Google Play still come only
from your account, so protect that. A new key means a new app, which people have to
install again.

The token, the certificates and the profile expire. Renew them before that. Released
versions keep working.

## Make a release

1. **Set the version** in a pull request:
   - `version` in `Cargo.toml`, such as `1.2.3`, or `1.2.3-rc.1` for a candidate
   - `MARKETING_VERSION` in `macos/Config/Shared.xcconfig`, always without `-rc.1`
   - Run `cargo check --workspace`, which updates `Cargo.lock`, and commit that too
   - For a version without a suffix, write what is new for people in
     `docs/release-notes/1.2.3.md`. It becomes the text of the GitHub Release. The workflow
     stops without it. A candidate can do without

   Nothing about the new version may reach `main` before this, because the website is published
   from there. While `main` has another version than the latest release, it waits for the release.
2. Run the [dry run](#dry-run) and merge the pull request.
3. Do the [hardware checklist](#hardware-checklist) with a build of that commit.
4. **Tag** the commit on `main`:

   ```sh
   git fetch origin
   git tag -a v1.2.3 -m "Freight Commander 1.2.3" origin/main
   git push origin v1.2.3
   ```

5. The workflow checks the tag, runs all tests and builds everything. That needs no secrets.
6. **Approve.** GitHub asks you when that is done. Open the run, compare the tag and the
   commit, choose "Review deployments" and approve `release`. **By approving, you confirm
   that the hardware checklist was done for this version** (CI-7). GitHub can't test with a
   phone.
7. The workflow signs, notarises, publishes, updates the tap and starts the website. The
   GitHub Release appears only when the downloads for the Mac and for Android are signed. Apple
   usually needs a few minutes for each of the three files, but it can take longer.
8. **Look at the result:** install both with one Homebrew command,
   `brew install vlatkod/tap/freight-commander vlatkod/tap/freight-cli`. In App Store Connect, wait until the
   build is processed and submit it for review. Install the Android app over an older
   version. For Google Play, download the artifact `google-play` of the run and upload the
   bundle there.
9. **Keep the crash symbols.** Without them, crash reports of this version can't be read, and
   they can't be made again. App Store Connect doesn't get them, and GitHub deletes them after
   90 days. Download the artifacts `symbols` and `symbols-android` of the run, and keep them together with the version
   for as long as people use it, for example next to your certificates. The number of the run
   is in its address:

   ```sh
   gh run download 1234567890 --repo vlatkod/freight-commander --name symbols --name symbols-android --dir symbols-1.2.3
   ```

For the first release in the App Store or in Google Play, also add its address to `site/config.js`.

The build number of the Mac app and the Android app is the number of commits, so it grows by
itself.

### Candidates

A tag such as `v1.2.3-rc.1` (also `alpha` and `beta`) is signed, notarised and published as
a pre-release. The tap, the website and the App Store are left alone. Use one to try a
download on another Mac before everybody gets it.

### Hardware checklist

Use the downloads of a candidate, or a build of the same commit. The
[hardware kit](hardware-kit.md) measures some of this. Copy the list into the pull request
that sets the version, and note phones, Android versions and Macs.

- [ ] **Phones:** a Pixel, a Samsung and one of another brand, one of them with an older
      Android. One with an SD card. Two at once.
- [ ] **Macs:** Apple silicon and Intel, macOS 14 and the current macOS.
- [ ] **Connection:** a USB 2 and a USB 3 cable, a hub, a cable that only charges. With
      Photos open, and with Image Capture open. "Fix Connection" in the Homebrew version.
- [ ] **Files, in both directions:** an empty one, one over 4 GB, a folder with 10,000 files,
      long names, emoji, Arabic and Japanese, names that differ only in upper and lower case.
- [ ] **Interruptions:** unplug, lock, sleep, quit, crash and a full disk, at the beginning,
      middle and end of a file.
- [ ] **Data safety:** after each of these, at least one complete copy of every file exists.
- [ ] **Folder access** in both versions: allowed, removed, folder moved or deleted, drive
      away, and after a restart of the app.
- [ ] **Terminal app:** in Terminal and in another terminal app, in tmux and over SSH.
- [ ] **A clean Mac**, on which Freight Commander never ran: download both files from a candidate with a
      browser. The app opens after the usual question. `./freight --version` runs too. Do the
      second while online: the proof of notarisation can't be attached to a plain program, so
      macOS asks Apple.
- [ ] **The App Store version** connects a phone inside its sandbox.

Leave out what doesn't exist yet, and say so.

## If something fails

Open the run and choose **Re-run failed jobs**, up to 30 days after the tag was pushed. Jobs
with secrets ask for approval again. This is safe at every stage, because nothing public is
ever replaced:

| It failed | What happens the next time |
|---|---|
| Before the approval | Nothing was signed or published. Tests and build run again |
| While signing or notarising | Both files are signed and sent to Apple again |
| While uploading to the GitHub Release | The release was still a draft that only you can see. Its files are replaced, then it is published |
| After the release was published | It stays as it is, also if everything runs again and the new files differ |
| While updating the tap | A file that is right already is left alone. The other one is updated |
| While uploading to the App Store | If App Store Connect has this build, nothing is uploaded. Otherwise it is. The job ends only when the build is listed there, which can take half an hour |
| While starting the website | Run the job again, or the workflow Pages on `main` |

The job for the tap waits for the release and fails together with it. That is normal.

An old release that is run again after a newer one came out never becomes the latest, and
never changes the tap or the App Store.

**If the code has to change,** or Apple refuses a build for good, release a new version.
Don't move a tag. The workflow stops if the tag no longer points to the commit it began with:
before it publishes, before it changes the tap and before it uploads to the App Store. If
nothing was published, delete the draft.

**If a published version is harmful,** release a corrected one as soon as possible. Until
then, revert the last commits in the tap by hand and mark the older GitHub Release as the
latest.

**If Apple refuses the app** in the App Store, the Homebrew version and the terminal app are
still released. The two don't depend on each other.

## Dry run

This builds and packs everything for the Mac as a release does, without keys and without
uploading anything:

```sh
scripts/release/dry-run.sh
```

The Android app needs the Android SDK and a JDK:

```sh
scripts/release/dry-run.sh android
```

It is signed with a key that is thrown away. It can be tried on a phone, but never updated.

The results are in `build/release/`. They are signed for no other Mac. It needs about 3 GB
and takes several minutes the first time.

On GitHub, "Run workflow" in the workflow Release checks, tests, builds and packs `main`,
without secrets and on the same kinds of machines. Do that before the first tag.

## How the keys are protected

- The secrets are in the environment, so no job gets them before you approve, and none that
  was not started by a tag `v…`. Pull requests never get them.
- The jobs that build run code of many other projects. They have no secrets. The jobs with
  secrets run only scripts of this repository and tools of the machine. They compile nothing
  and never start what was built. They unpack the build outside the folder with the scripts,
  and `release.py unpack` takes only files with expected names, and no links.
- Each step gets only the secrets it needs. The certificates are in a keychain with a random
  password, which is deleted also after a failure, like the whole machine.
- The token of the tap can't change this repository, and the job that publishes the release
  has no secret.
- `SIGN=release` works only on GitHub, so no script touches the keychains of your Mac.
- The key for Android is only a file in a folder that nobody else can read, and is deleted as
  soon as both files are signed. Before that, and again afterwards, the app is checked: its ID,
  version and whole manifest, in the app and in the bundle, and that nothing but the expected
  code is in there. The secrets are kept from the programs that read the files.
- The job that publishes takes only the files that the signing jobs have made, and not those
  that another job could have uploaded with the same name.

## Build the Android app again

Whoever wants to check that the published app was made from this code can build it from the
same tag with `scripts/release/build-android.sh`, with the versions of the tools that the
repository names, on Linux with x86-64 as GitHub does. All commits are needed, because they
are counted. The published file has a signature on top, so compare what is in both, for example
with `diffoscope`, or use `apksigcopier`, which puts the published signature on your own build.
