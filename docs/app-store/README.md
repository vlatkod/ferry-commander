# App Store listing

Drafts for App Store Connect. Nothing here has been submitted.

| File | Goes to |
|---|---|
| `listing/*.md` | The fields of the same name, one file for each language |
| [review-notes.md](review-notes.md) | App Review Information, Notes |
| [demo-video.md](demo-video.md) | What the video for App Review shows, and which screenshots to take |
| [fastlane.md](fastlane.md) | How to upload all of this instead of copying it by hand |

`scripts/check-listing.py` checks the lengths Apple allows. `scripts/check.sh` runs it.

## Before submitting

- [ ] The trademark registers have been searched for "Freight Commander".
- [ ] Every sentence is true for the submitted version. The hardware checklist in
      [releasing.md](../releasing.md#hardware-checklist) is done.
- [ ] Native speakers have read the translations. They were written together with the
      interface texts and use the same words.
- [ ] The website is live, because the listing links to it.
- [ ] The review notes offer a video, or have the address of one that is online.
- [ ] The screenshots show the submitted version.

## The same in every language

| Field | Value |
|---|---|
| Bundle identifier | `cc.alwayscompile.ferrycommander` |
| Category | Utilities, as in `macos/Config/App.xcconfig`. Second: Productivity |
| Price | Free, without in-app purchases |
| Privacy Policy URL | `https://vlatkod.github.io/freight-commander/privacy.html` |
| Support URL | `https://vlatkod.github.io/freight-commander/support.html` |
| Marketing URL | `https://vlatkod.github.io/freight-commander/` |
| App Privacy | Data Not Collected. Files go only to the user's own devices, and diagnostics are only saved to a file |
| Encryption | Up to 1.0: none of its own. From 1.1: connections over Wi-Fi use TLS 1.3 from a library in the app. App Store Connect asks about it for each build, and the owner answers there |
| Sign-in | Not required |
| Copyright | `2026 Vlatko Dimov and contributors`. Apple adds the © |

The files are named after the languages of the app. In App Store Connect, `en` is English
(U.S.), `es` is Spanish (Spain), and `pt-BR` is Portuguese (Brazil).

## Other companies' names

Apple's guideline 2.3.10 forbids names of other mobile platforms in the listing "unless there is
specific, approved interactive functionality". Freight Commander exchanges files with Android phones, and the
review notes say so, but **Apple can still refuse the word**. The subtitle is the riskiest place.
If that happens, use these instead:

| Language | Subtitle without "Android" |
|---|---|
| `en` | Phone files on your Mac |
| `de` | Handy-Dateien auf dem Mac |
| `es` | Archivos del móvil en tu Mac |
| `fr` | Fichiers mobiles sur votre Mac |
| `pt-BR` | Arquivos do celular no Mac |
| `ja` | スマホのファイルを Mac で |
| `zh-Hans` | 在 Mac 上管理手机文件 |
| `ar` | ملفات الهاتف على الـ Mac |

No logo or picture of Android is used, and the keywords contain no names of other platforms, apps
or companies (guideline 2.3.7).
