# The Android app in Google Play

What is true about the Android app, for the forms and the text of the store. Compare every line with
[permissions.txt](../../android/app/permissions.txt) and
[privacy.html](../../site/privacy.html) before a version is submitted.

| Field | Value |
|---|---|
| Category | Tools |
| Price | Free, without in-app purchases and ads |
| Privacy policy | `https://vlatkod.github.io/freight-commander/privacy.html` |
| Data safety | No data collected, no data shared. Files go only to a Mac that the person has added, at their request, encrypted with TLS 1.3 |
| Account | None, so there is none to delete |

## Permissions that need a reason

| Permission | Reason |
|---|---|
| All files (`MANAGE_EXTERNAL_STORAGE`) | The app is a file manager: it shows, copies, moves, renames and deletes files of every kind in all folders, on the phone and from the person's Mac. The narrower ways of Android can't show folders like Download, or files that other apps have saved. Whoever refuses can share only photos and videos |
| Photos and videos | For people who don't want to share all files. The app is still useful with a few chosen pictures |
| Places in photos (`ACCESS_MEDIA_LOCATION`) | So that the copy of a photo is complete. The app doesn't read the place |
| Service for connected devices (`FOREGROUND_SERVICE_CONNECTED_DEVICE`) | The person connects the phone to their Mac, and copies files from there while the phone is in a pocket. A notification shows the connection all the time and has a button to end it |
| Camera | Only to scan the code on the Mac. Without it, an address can be typed |

## Text

**Short description**

Your phone's files on your Mac, over Wi-Fi. Free, no account, no ads.

**Full description**

Freight Commander is a file manager for your phone that also works from your Mac.

FROM YOUR MAC
• Browse the files of the phone in a window on the Mac, and copy in both directions
• Import new photos and videos
• See what fills the phone, and delete what you don't need
Your Mac needs the free app Freight Commander for macOS.

ON THE PHONE
• Browse folders, search, and sort
• Copy, move, rename and delete files, and create folders

PRIVATE
• The phone and the Mac talk directly to each other in your own network, encrypted and without a server
• You add each Mac by scanning a code, and can remove it at any time
• Share all files, or only photos and videos
• No account, no ads, no tracking. The source code is public

Mac is a trademark of Apple Inc. Freight Commander is an independent project and isn't affiliated with Apple.
