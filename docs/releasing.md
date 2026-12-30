# Releasing

One version tag releases all three downloads from the same commit:

| Download | Goes to |
|---|---|
| Mac app, Homebrew version | `Freight-Commander-1.2.3.dmg` in the GitHub Release, and the cask `freight-commander` in the tap |
| Terminal app, with shell completions and manual pages | `freight-cli-1.2.3.zip` in the GitHub Release, and the formula `freight-cli` in the tap |
| Mac app, App Store version | App Store Connect. Submitting it for review is done by hand |

Everything runs in [release.yml](../.github/workflows/release.yml), with the scripts in
`scripts/release/`. Both programs run on Apple silicon and Intel.

**This has never run with a real certificate.** Only the [dry run](#dry-run) and the build on
GitHub were tried. Make a [release candidate](#candidates) first.

## Set up once

Only the owner of the project does this. Send certificates, keys and passwords to nobody,
and never commit them.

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

### 5. Secrets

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
| `HOMEBREW_TAP_TOKEN` | A [fine-grained token](https://github.com/settings/personal-access-tokens) with access to **only** `vlatkod/homebrew-tap` and the permission Contents: read and write |

To make a `.p12` file, open Keychain Access, choose My Certificates, select the certificate
(for the App Store, both), and export it with a long new password. Then copy it as Base64
and paste it into GitHub:

```sh
base64 -i certificate.p12 | pbcopy
```

Delete the exported files afterwards, and keep the certificates with their keys in a safe
place. If a key could have leaked, revoke it at Apple or GitHub first, and then replace it.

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
7. The workflow signs, notarises, publishes, updates the tap and starts the website. Apple
   usually needs a few minutes for each of the three files, but it can take longer.
8. **Look at the result:** install both with one Homebrew command,
   `brew install vlatkod/tap/freight-commander vlatkod/tap/freight-cli`. In App Store Connect, wait until the
   build is processed and submit it for review.
9. **Keep the crash symbols.** Without them, crash reports of this version can't be read, and
   they can't be made again. App Store Connect doesn't get them, and GitHub deletes them after
   90 days. Download the artifact `symbols` of the run, and keep it together with the version
   for as long as people use it, for example next to your certificates. The number of the run
   is in its address:

   ```sh
   gh run download 1234567890 --repo vlatkod/freight-commander --name symbols --dir symbols-1.2.3
   ```

For the first release in the App Store or in Google Play, also add its address to `site/config.js`.

The build number of the Mac app is the number of commits, so it grows by itself.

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

This builds and packs all three on your Mac as a release does, without keys and without
uploading anything:

```sh
scripts/release/dry-run.sh
```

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
