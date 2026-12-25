# Notes for App Review

Copy the text below the line into Notes, and replace the address of the video. The field takes
4,000 bytes.

---

Tether Commander copies files between this Mac and an Android phone over a USB cable, with MTP (Media Transfer Protocol). No account or sign-in is needed.

VIDEO WITH A REAL PHONE
[VIDEO ADDRESS]
It shows connecting, copying in both directions, importing photos and unplugging during a copy.

WITH AN ANDROID PHONE
1. Quit Photos and Image Capture. Only one app at a time can use the phone.
2. Connect the phone with a USB cable that carries data, and unlock it.
3. On the phone, tap the USB notification and choose File transfer.
4. The phone appears in the sidebar by itself. Open a folder and drag a file to the Finder, or drag a file from the Finder into the folder.

WITHOUT AN ANDROID PHONE
1. The welcome window opens at the first start. Choose a folder there, or skip it.
2. Without a phone, the main window shows the steps for connecting one. This is the expected state, not an error.
3. Select a folder under "This Mac" in the sidebar. Files there can be previewed, renamed and moved to the Trash.
4. Settings has the language, the folder access and "Open Tether when an Android device is connected".

WHY THE APP ASKS FOR EACH PERMISSION
- com.apple.security.device.usb: to talk to the phone over USB. This is what the app is for.
- com.apple.security.files.user-selected.read-write: to read and save files in folders the user chooses in the standard macOS dialog. The app remembers these folders, and each can be removed in Settings.
- Notifications (optional): to say that a copy has finished or needs attention.
- Login item (optional, off until the user turns it on): Tether then starts at login and waits in the menu bar, so that it can open when a phone is connected.

OTHER NOTES
- Closing the window doesn't quit the app, so that copies can continue. It stays in the menu bar. Quit with Command-Q.
- The app makes no network connections and collects no data.
- "Android" is mentioned because the app exchanges files with Android phones. It isn't affiliated with Google.
- The source code is public: https://github.com/vlatkod/tether-commander
- A separate version outside the App Store has one more feature, "Fix Connection", which stops a macOS service that holds the phone. The submitted version doesn't contain it.
