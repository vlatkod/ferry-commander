# Testing Freight Commander with your phone

You need a Mac, an Android phone and a cable that can carry data. You don't have to
know how to program. What you find out decides how Freight Commander is built, also when
something doesn't work.

**Your files are safe.** The tool makes one new folder on the phone, called
`Freight-Hardware-Test-` and a random number, and asks you first. It works only in there,
and removes the folder at the end. It never changes or deletes anything it didn't make.
If you allow it, it also counts the files in three common folders. Nothing is sent
anywhere.

## Prepare

1. Free up space: 5.5 GB on the phone and 6.5 GB on the Mac. With 3 GB on the phone and
   4 GB on the Mac, use [small files](#with-less-space). At the end, only about 1 GB of that
   stays in use on the Mac, until you [clean up](#clean-up).
2. Open the app Terminal and run `xcode-select --install`. If it says that the tools are
   installed already, that's fine. If not, they need another 2 GB on the Mac.
3. Install Rust: follow the steps on [rustup.rs](https://rustup.rs), then close Terminal
   and open it again. The first run below downloads about 140 MB more, and says so.
4. Get Freight Commander's code and go to its folder:

   ```sh
   git clone https://github.com/vlatkod/freight-commander.git
   cd freight-commander
   ```

5. Quit Freight Commander, Photos, Image Capture and Android tools such as Android Studio.
6. Connect the phone, unlock it, and choose "File transfer" on it.

## Run the tests

There are two runs. Follow the steps on the screen, and answer with `y`, `n` or `s` to skip.

```sh
hardware-kit/start.sh sandboxed
hardware-kit/start.sh
```

The first one has the same limits as an app from the App Store. It runs tests 0, 1, 2 and
11. For test 11, it asks you to open a second Terminal window.

If the first run can't use the phone for 2 minutes, it stops waiting. The tool then tries
the phone without the limits, and once more with them. You only have to leave the phone
connected and unlocked. This shows whether the limits are the reason, which would be an
important result, so please share that report too. If it says "not decided", unlock the phone,
quit the apps named above and start the first run again.

The second one runs all tests. It asks you to unplug and lock the phone, to open and quit
Photos and Image Capture, and to look at a folder on the phone. When it says "Reading the
large file several times", it needs you no more, and you can leave. **Leave the lid of the
Mac open:** the tool keeps the Mac awake, but not with a closed lid.

- **Skip** anything you don't want to do. The report then says "not tested", which is fine.
- **To run only some tests**, add their numbers: `hardware-kit/start.sh --only 3,4`
- **To stop**, press Ctrl+C once and wait a moment. The tool says what is left on the phone
  and offers to remove it.
- **If the Mac or the tool stopped suddenly**, start the tool again in the same way. It then
  offers to remove what is left. The two runs above keep separate lists, so each one only
  removes what it made itself. If one finds a folder of the other, it says which command to
  use.
- **If the phone stays "in use"**, the tool says by what, if macOS tells. For the Android tool
  `adb`, run `killall adb` in a second Terminal window. Unplugging the phone and
  plugging it in again also helps often.
- **If the phone no longer answers**, unplug it and plug it in again. If nothing else
  helps, press Ctrl+C three times.

### With less space

```sh
hardware-kit/start.sh --small-files
```

This uses a file of 2 GB instead of 4.4 GB, also after `sandboxed`. It answers everything
except whether files over 4 GB work (test 3), which then says "not decided". On a very fast
phone, the copy in test 9 can end too soon after locking, which is "not decided" too.

## Share the report

Both runs save their reports in the folder `Freight Commander Hardware Test` in your home folder. At the
end, the tool shows a command that opens the new one. This opens the folder:

```sh
open ~/"Freight Commander Hardware Test"
```

The report has the phone's model, the Android version you typed, the kind of cable, the
version of macOS and the Mac's chip. It has no serial number, no file names and no names of
people. Read it anyway, and then paste it into a
[device report](https://github.com/vlatkod/freight-commander/issues/new?template=device-report.yml),
which is public. Copy it from the file and not from the Terminal window, because the text
around it there can have your name in it.

[hardware-tests.md](hardware-tests.md) explains what each test measures and what
"passed", "failed" and "not decided" mean.

## Clean up

Only do this when the tool has said that nothing is left on the phone. Otherwise it forgets
what it has to remove. These folders stay on the Mac, and you can move them to the Trash:

- `freight-commander`, the code and the tool, in the folder where you ran `git clone`
- `Freight Commander Hardware Test` in your home folder, with the reports
- `~/Library/Containers/cc.alwayscompile.ferrycommander.hardware-test`, where macOS keeps the
  files of the first run. In the Finder, choose Go > Go to Folder and paste this.

To remove Rust, run `rustup self uninstall`.

## What this can't show

- **The real App Store version.** The first run shows that macOS lets an app with these
  permissions use the phone. It is signed for your Mac only. Only a build that was signed
  by Apple and installed from TestFlight or the App Store shows that this still works
  there, and only Apple's review decides whether the permissions are accepted.
- **Freeing a phone with one click.** The tool never stops another program. It only
  writes down which one holds the phone.
- **Playing a video.** The tool plays nothing. It measures whether the phone would
  be fast enough for one.
- **The finished apps.** The tool uses the same code to talk to the phone, but not their
  windows.
