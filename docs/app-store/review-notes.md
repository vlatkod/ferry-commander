# Notes for App Review

Copy the text below the line into Notes. The field takes 4,000 bytes.

---

Freight Commander copies files between this Mac and an Android phone, over a USB cable with MTP (Media Transfer Protocol), or over the local network with our own Android app. No account or sign-in is needed.

HARDWARE
Copying needs an Android phone and a USB cable. Without a phone, the rest of the app can still be reviewed, see below. If you would like to see it working with a phone, please tell us and we will send a video.

WITH AN ANDROID PHONE
1. Quit Photos and Image Capture. Only one app at a time can use the phone.
2. Connect the phone with a USB cable that carries data, and unlock it.
3. On the phone, tap the USB notification and choose File transfer.
4. The phone appears in the sidebar by itself. Open a folder and drag a file to the Finder, or drag a file from the Finder into the folder. For the second, the app may first ask you to choose the folder the file is in, because the sandbox only lets it use folders the user has chosen.

WITHOUT A CABLE
1. Install Freight Commander for Android on the phone. The website says where to get it.
2. On the Mac, choose File > Add over Wi-Fi and allow the local network. The app shows a code.
3. On the phone, allow access to files, open Macs, tap Scan a Mac, scan the code and tap Give access. Then choose Allow on the Mac.

WITHOUT AN ANDROID PHONE
1. The welcome window opens at the first start. Choose a folder there, or skip it.
2. Without a phone, the main window shows the steps for connecting one. This is the expected state, not an error.
3. Under "This Mac" in the sidebar, click "Choose Folder…" if you skipped it before, then select the folder. Files there can be previewed, renamed and moved to the Trash.
4. Settings has the language, the folder access and "Open Freight Commander when an Android device is connected".

WHY THE APP ASKS FOR EACH PERMISSION
- com.apple.security.device.usb: to talk to the phone over USB. This is what the app is for.
- com.apple.security.files.user-selected.read-write: to read and save files in folders the user chooses in the standard macOS dialog. The app remembers these folders, and each can be removed in Settings.
- com.apple.security.network.server and .client: only for the phones that the user has added, in the local network. The server part waits for them, because the phone starts the connection. The client part is needed to stop that: the app connects to itself once, so that it stops waiting. The app never connects to a server on the internet.
- Local network: to be found by the user's phone.
- Notifications (optional): to say that a copy has finished or needs attention.
- Login item (optional, off until the user turns it on): Freight Commander then starts at login and waits in the menu bar, so that it can open when a phone is connected.

OTHER NOTES
- Closing the window doesn't quit the app, so that copies can continue. It stays in the menu bar. To quit, open the window from there and press Command-Q.
- The connection over the network uses TLS 1.3 from the open-source library rustls. The app collects no data.
- "Android" is mentioned because the app exchanges files with Android phones. It isn't affiliated with Google.
- The source code is public: https://github.com/vlatkod/freight-commander
