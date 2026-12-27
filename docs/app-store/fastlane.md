# Upload the listing with fastlane

[fastlane](https://docs.fastlane.tools) copies the texts of this folder and the screenshots to App
Store Connect. That is all it does here. Contributors never need it.

- **It never submits anything for review**, and never builds, signs or uploads the app.
  [release.yml](../../.github/workflows/release.yml) does that, see [releasing.md](../releasing.md).
- **It runs only on the Mac of the owner, never in GitHub Actions.** It brings many Ruby packages,
  and the jobs with the signing keys run no code of other projects.

The texts were first uploaded on 27 December 2026. **Screenshots have not been uploaded yet.**
Only their check was tried.

## What is public and what isn't

| Public, in Git | Only on your Mac |
|---|---|
| `Gemfile`, `Gemfile.lock`, `fastlane/Fastfile`, `fastlane/Appfile` | `fastlane/.env`: the key's numbers, where its file is, and your contact for App Review |
| `fastlane/.env.example`, with names and no values | The `.p8` file, **outside of this folder**. The lanes refuse one inside |
| The texts in this folder | `fastlane/screenshots/` |

fastlane prints your contact and the numbers of the key in the terminal. Don't paste its output
into an issue.

## Set up once

1. Install Ruby and Bundler, then the versions in `Gemfile.lock`:

   ```sh
   bundle install
   ```

2. Copy the example and fill it in:

   ```sh
   cp fastlane/.env.example fastlane/.env
   chmod 600 fastlane/.env
   ```

   The key is a team key of App Store Connect with the role **App Manager**. One with the role
   Admin works too, but can do much more than this needs.

   **Use another key than the one in GitHub's environment `release`.** That one needs only the
   role Developer, and either can then be revoked without the other. Team keys can't be limited
   to one app: each reaches all apps of the team.

3. Create the app in App Store Connect by hand, with a macOS version. See step 4 of
   [releasing.md](../releasing.md#4-apple).

## Upload

Each of these can be run again. A dry run needs no key.

| Command | What it does |
|---|---|
| `bundle exec fastlane mac metadata dry_run:true` | Checks the texts and writes them to `build/app-store-metadata`, to look at |
| `bundle exec fastlane mac check` | Only looks: whether the key works, and whether the app and a version that can be edited are there |
| `bundle exec fastlane mac metadata` | **Overwrites** the texts, addresses, categories, contact and notes for App Review of that version |
| `bundle exec fastlane mac screenshots dry_run:true` | Checks number, size and transparency of the screenshots |
| `bundle exec fastlane mac screenshots` | **Replaces** all screenshots of that version |

`metadata` leaves a phased release and a reset of the ratings as they are. It prints "Error
fetching app store review detail - No data" the first time, which only means that there was no
contact before.

Change texts here and not in App Store Connect, or the next upload undoes it.

The screenshots are PNG files in `fastlane/screenshots/`, with one folder for each language:
`ar-SA`, `de-DE`, `en-US`, `es-ES`, `fr-FR`, `ja`, `pt-BR` and `zh-Hans`. Apple shows them in
the order of their names, such as `1-panes.png`. [demo-video.md](demo-video.md#screenshots) says
which to take. Git ignores them, so keep a copy.

These are still done by hand in App Store Connect: price, App Privacy, age rating, "What's New" of
an update, choosing the build, and submitting.
