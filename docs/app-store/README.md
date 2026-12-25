# App Store listing

Drafts for App Store Connect. Nothing here has been submitted.

| File | Goes to |
|---|---|
| `listing/*.md` | The fields of the same name, one file for each language |
| [review-notes.md](review-notes.md) | App Review Information, Notes |
| [demo-video.md](demo-video.md) | What the video for App Review shows, and which screenshots to take |

`scripts/check-listing.py` checks the lengths Apple allows. `scripts/check.sh` runs it.

## Before submitting

- [ ] The name is decided. "Tether Commander" is a placeholder until then. The name is in every
      file here.
- [ ] Every sentence is true for the submitted version. The hardware checklist in
      [releasing.md](../releasing.md#hardware-checklist) is done.
- [ ] Native speakers have read the translations. They were written together with the
      interface texts and use the same words.
- [ ] The website is live, because the listing links to it.
- [ ] The video is online, and its address is in the review notes.
- [ ] The screenshots show the submitted version.

## The same in every language

| Field | Value |
|---|---|
| Bundle identifier | `io.github.vlatkod.tether` |
| Category | Utilities, as in `macos/Config/App.xcconfig`. Second: Productivity |
| Price | Free, without in-app purchases |
| Privacy Policy URL | `https://vlatkod.github.io/tether-commander/privacy.html` |
| Support URL | `https://vlatkod.github.io/tether-commander/support.html` |
| Marketing URL | `https://vlatkod.github.io/tether-commander/` |
| App Privacy | Data Not Collected. The app sends nothing, and diagnostics are only saved to a file |
| Encryption | None of its own (`ITSAppUsesNonExemptEncryption` is `NO`) |
| Sign-in | Not required |
| Copyright | `2026 Vlatko Dimov and contributors`. Apple adds the © |

The files are named after the languages of the app. In App Store Connect, `en` is English
(U.S.), `es` is Spanish (Spain), and `pt-BR` is Portuguese (Brazil).

## Other companies' names

Apple's guideline 2.3.10 allows names of other mobile platforms only when the app really works
with them. Tether does, and says so in the review notes. So "Android" is in the subtitle and the
description, but no logo or picture of Android is used. The keywords contain no names of other
apps or companies (guideline 2.3.7).
