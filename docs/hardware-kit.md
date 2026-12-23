# Testing Tether with your phone

You need a Mac, an Android phone and a cable that can carry data. You don't have to
know how to program. What you find out decides how Tether is built, also when
something doesn't work.

**Your files are safe.** The tool makes one new folder on the phone, called
`Tether-Hardware-Test-` and a random number, and asks you first. It works only in there,
and removes the folder at the end. It never changes or deletes anything it didn't make.
If you allow it, it also counts the files in three common folders. Nothing is sent
anywhere.

## Prepare

1. Free up 6 GB on the phone and 8 GB on the Mac. With less, the tests of large files
   are left out.
2. Open the app Terminal and run `xcode-select --install`. If it says that the tools are
   installed already, that's fine.
3. Install Rust: follow the steps on [rustup.rs](https://rustup.rs), then close Terminal
   and open it again.
4. Get Tether's code and go to its folder:

   ```sh
   git clone https://github.com/vlatkod/tether-commander.git
   cd tether-commander
   ```

5. Quit Tether, Photos, Image Capture and Android tools such as Android Studio.
6. Connect the phone, unlock it, and choose "File transfer" on it.

## Run the tests

There are two runs. Follow the steps on the screen, and answer with `y`, `n` or `s` to skip.

```sh
hardware-kit/start.sh sandboxed
hardware-kit/start.sh
```

The first one has the same limits as an app from the App Store. It runs tests 0, 1, 2 and
11. For test 11, it asks you to open a second Terminal window.

The second one runs all tests. It asks you to unplug and lock the phone, to open and quit
Photos and Image Capture, and to look at a folder on the phone. The tests that need your
hands come first, except for test 8, which asks you to look at the phone, and one large
copy in between. When it says "Reading the large file several times", you can leave.

- **Skip** anything you don't want to do. The report then says "not tested", which is fine.
- **To run only some tests**, add their numbers: `hardware-kit/start.sh --only 3,4`
- **To stop**, press Ctrl+C once and wait a moment. The tool says what is left on the phone
  and offers to remove it. If the Mac or the tool stops suddenly, start the tool again: it
  offers it then.
- **If the phone no longer answers**, unplug it and plug it in again. If nothing else
  helps, press Ctrl+C three times.

## Share the report

At the end, the report is on the screen, and the tool says where it is saved. It has the
phone's model, the Android version you typed, the kind of cable, the version of macOS and
the Mac's chip. It has no serial number, no file names and no names of people. Read it
anyway, and then paste it into a
[device report](https://github.com/vlatkod/tether-commander/issues/new?template=device-report.yml),
which is public.

[hardware-tests.md](hardware-tests.md) explains what each test measures and what
"passed", "failed" and "not decided" mean.

## What this can't show

- **The real App Store version.** The sandboxed run shows that macOS lets an app with these
  permissions use the phone. It is signed for your Mac only. Only a build that was signed
  by Apple and installed from TestFlight or the App Store shows that this still works
  there, and only Apple's review decides whether the permissions are accepted.
- **Freeing a phone with one click.** The tool never stops another program. It only
  writes down which one holds the phone.
- **Playing a video.** Tether has no player yet. The tool measures whether the phone would
  be fast enough for one.
- **The finished apps.** The tool uses the same code to talk to the phone, but not their
  windows.
