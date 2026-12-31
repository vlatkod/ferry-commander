# Hardware tests: results

Some of Freight Commander's plans depend on how real phones behave. These tests measure that.
[hardware-kit.md](hardware-kit.md) says how to run them. The tests come from
[requirements.md](requirements.md#hardware-tests), which also says what happens if one
fails.

**No test has been run on a real phone yet.**

## Results

One row for each phone and run. Write "passed", "failed", "not decided", "not supported"
or "not tested", as in the report. If a test has several answers, write the worst one
that was tested. Leave out anything from a virtual phone: its reports say so in the title
and in every result.

| Phone | Android | Cable, speed | macOS, chip | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | Report |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| (none yet) | | | | | | | | | | | | | | | |

Each phone also gets a section with its complete report:

```
### Model, Android version, date

Paste the report here, without changes. Leave out serial numbers, file names and names
of people if you add something.

What we learned, and what changes because of it:
```

At least one Pixel and one Samsung are needed. Run the tests again when `mtp-rs`, macOS or
Android has changed in a way that matters.

## What the results mean

- **Passed** and **Failed:** measured, with the limits below.
- **Not decided:** measured, but the answer isn't clear, for example because there were too
  few measurements or something else went wrong first.
- **Not supported by the phone:** the phone said that it can't do this.
- **Not tested:** nothing was measured, for example because it was skipped.

A report first lists these conclusions and then everything that was measured, in the order
in which it was measured. So anyone can check a conclusion, or draw another one. The
limits themselves are assumptions.

**If test 1 failed,** that is only the sandbox's fault in one of these cases:

- Test 0 passed in the run without the sandbox, with the same phone and Mac.
- The report begins with a check that says "a build without the sandbox could use the phone,
  this one couldn't". The tool makes that check when the sandboxed build could never use the
  phone, and tries the phone without the sandbox before and after.

Otherwise it can be the phone. One that no longer answers also gives "failed", after 30 tries.

For the button "Fix Connection" (CON-2), test 2 shows which program holds the phone. The
rest has to be [tried by hand](#fix-connection-by-hand).

## Fix Connection by hand

Use the Homebrew version of the Mac app, and nothing else that uses the phone.

**First make sure that no app is importing** from a camera, an iPhone or a memory card. The
button stops the service that does this, for all devices.

If `adb` is running, quit Android Studio and similar apps, and end it with `killall adb`.

1. **Without other apps.** Quit Photos and Image Capture. Unlock the phone, plug it in and
   choose File transfer. Wait 15 seconds. If Freight Commander connects, unplug the phone and try up to
   five times. Note what Freight Commander says when it doesn't connect.
2. **Compare.** If it says that the phone is in use, run this and note the names after
   `pid`. "macOS is using …" is right only if `ptpcamerad` holds the part called MTP:

   ```sh
   ioreg -r -c IOUSBHostDevice -l -w 0 | grep -E 'kUSBString|bInterfaceClass|UsbExclusiveOwner'
   ```

3. **The button.** Run `pgrep -l ptpcamerad`, click "Fix Connection", and run it again at
   once and after 10 seconds. Note whether Freight Commander connects, how long it takes, and whether
   there is a new number. Repeat this five times, unplugging the phone in between.
4. **Afterwards.** Quit Freight Commander. Open Image Capture, then Photos. Note whether each one
   shows the phone, at once or after plugging it in again.
5. **With Photos.** Open Photos, plug the phone in and open Freight Commander. There must be no "Fix
   Connection", only the advice to quit Photos. Quit it. Note whether Freight Commander connects
   by itself. Do the same with Image Capture.
6. **With adb.** Turn on USB debugging and run `adb devices`, which starts `adb` again. Note whether Freight Commander connects,
   and what it says if it doesn't.

## The tests

### 0. Connecting, reading and small copies

**Measures:** Whether the basics work on this phone, which all other tests need, and how fast folders are read.

**How:** Reads the top folder. If you allow it, also counts what is in the folders DCIM/Camera, Download and Pictures, and measures the time. Copies a 3 MB test file to the phone and back, and compares every byte.

**How often:** 3 times.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Can folders be read? | Every try worked | A try failed, or the phone couldn't be opened for another reason than being locked, unplugged or in use | Never |
| Does a small file arrive in both directions? | Every copy was the same as the original | A copy failed or was different | Never |

### 1. USB access from inside the App Sandbox

**Measures:** Whether macOS lets an app with the permissions of the App Store version use the phone.

**How:** The same as test 0, but only in the sandboxed build of this tool, which has exactly the permissions of the App Store version. The tool first checks that the sandbox is really on.

**How often:** 3 times.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Can a sandboxed app read folders? | Every try worked inside the sandbox | A try failed inside the sandbox, or the phone couldn't be opened, as in test 0 | It isn't clear whether the sandbox was on |
| Can a sandboxed app copy a file in both directions? | Every copy was the same as the original | A copy failed or was different | It isn't clear whether the sandbox was on |

### 2. When macOS or another app holds the phone (needs your hands)

**Measures:** Which program takes the phone after it is plugged in, whether Freight Commander notices, and whether the steps that Freight Commander shows free it again.

**How:** You plug the phone in with Photos and Image Capture closed, then with Photos open, then with Image Capture open. For 10 seconds the tool only looks at what macOS says about who uses the phone. Then it tries to connect once a second, up to 30 times. If the phone is still in use, you quit the other apps, and if that doesn't help, plug the phone in again. The tool never stops a program.

**How often:** 2 times for each of the 3 situations.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Is a phone that something else holds reported as "in use"? | Every failed try to connect, while something held the phone, said "in use" | A try said something else | Nothing held the phone while the tool tried to connect |
| Can the program that holds the phone be named? | macOS named it at every failed try | macOS didn't name it at one or more tries | Nothing held the phone while the tool tried to connect |
| Do the steps free the phone (quit the other apps, plug in again)? | They did every time the phone stayed in use | The phone was still in use afterwards | The phone never stayed in use for 30 tries |
| Can the Homebrew version free the phone with one click? | - | - | Always "not tested": this tool never stops a program |

### 3. Files over 4 GB

**Measures:** Whether a file that is larger than 4 GiB arrives complete, and how fast.

**How:** Copies a 4.4 GB test file to the phone and back to the Mac. Compares every byte with the original, which is stricter than opening the file.

**How often:** 2 times in each direction.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| From the Mac to the phone? | Every copy was complete, and the same when it came back | A copy failed | The file that came back was different, which can be the fault of either direction, or the file was smaller than 4 GiB |
| From the phone to the Mac? | Every copy was the same as the original | A copy failed or was different | No file could be sent to the phone first, or it was smaller than 4 GiB |

### 4. Continuing a copy from the phone (needs your hands)

**Measures:** Whether a copy that was interrupted by unplugging goes on where it stopped.

**How:** You unplug the phone when half of the 4.4 GB file has arrived, and plug it in again. The tool copies the file again, notes at which byte it goes on, and compares every byte with the original.

**How often:** 2 times.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Does the copy go on where it stopped? | Every time | It started again, or couldn't be completed | The copy was already complete when the phone was unplugged |
| Is the result the same as the original? | Every time | A result was different | No interrupted copy was completed |

### 5. An interrupted copy to the phone (needs your hands)

**Measures:** What an interrupted copy leaves on the phone, and whether copying again works.

**How:** You unplug the phone when half of the 4.4 GB file has been sent, and plug it in again. The tool looks at what is left in its own folder, copies the file again, and reads it back to compare every byte.

**How often:** 2 times.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Is there never a file that only looks complete, and does copying again work? | Every time | An incomplete file had its final name, or the second copy failed or was different | The copy was already complete when the phone was unplugged |
| Can the copy go on where it stopped? | - | - | Always "not tested": Freight Commander starts such a file again |

### 6. Previews and folders during a copy

**Measures:** How long a preview and a folder take during a copy, and how much they slow it down.

**How:** Reads the 4.4 GB file for 20 seconds without storing it, alternating between nothing else and a preview or a folder every 2 seconds. The previews are of the test pictures, and the folder is the tool's own.

**How often:** 3 rounds with and 3 without, in turn.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Does a preview arrive within 2 seconds? | All did | More than half took longer | There were fewer than 3 measurements, or they are on both sides of the limit |
| Is a folder read within 2 seconds? | All were | More than half took longer | There were fewer than 3 measurements, or they are on both sides of the limit |
| Does the copy slow down by less than 10%? | The middle speeds differ by less than 10% | They differ by 10% or more, and by more than the rounds without requests differ among themselves | The rounds without requests differ by more than 10% among themselves, so the effect can't be told from chance |

### 7. Previews made by the phone

**Measures:** For which kinds of files the phone returns a small preview, how large it is, and how long it takes.

**How:** Sends one small test file of each kind and asks for its preview. If you allow it, also asks for the previews of up to 5 of your newest files of each kind in DCIM/Camera. It only counts them, and measures the time.

**How often:** 3 times for each test file.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| JPEG? | The phone returned a picture every time | The phone returned something that isn't a picture | The phone returned one only sometimes, or the connection broke |
| HEIC? | As for JPEG | As for JPEG | As for JPEG |
| PNG? | As for JPEG | As for JPEG | As for JPEG |
| MP4? | As for JPEG | As for JPEG | As for JPEG |

### 8. Renaming, moving and deleting (needs your hands)

**Measures:** Whether changes work on the internal storage and on an SD card or another second storage, and whether the phone shows them.

**How:** Creates 3 small files in the tool's own folder. Renames one, moves one into another folder and deletes one, and then reads the folders again. Then you look at the folder with the phone's Files app.

**How often:** 3 times for each storage. You look once for each.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Do changes work on the internal storage? | Every change was there when the folder was read again | A change was refused or wasn't there, or the connection broke | Not all 3 rounds were done |
| Does the phone itself show them? | You saw what the tool described | You saw something else | Never |
| Do changes work on the SD card or second storage? | As for the internal storage | As for the internal storage | As for the internal storage |
| Does the phone itself show them there? | As for the internal storage | As for the internal storage | Never |

### 9. Locking the phone during a copy (needs your hands)

**Measures:** What Freight Commander sees when the phone is locked during a copy, compared with unplugging it.

**How:** You lock the phone while the 4.4 GB file is copied to the Mac, and unlock it 20 seconds later. A copy that is complete within 10 seconds of locking shows nothing and doesn't count. The tool notes whether the copy goes on, what the phone answers, and whether macOS still lists it. It compares this with what it saw when you unplugged the phone, in tests 4 and 5 or here.

**How often:** 2 times each.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Can locking be told apart from unplugging? | What the tool saw was different each time | It once looked the same | One of the two was not seen |

### 10. Playing a large video from the phone

**Measures:** Whether the phone delivers data fast enough to play a 4.4 GB video of 80 Mbit/s, which is more than most phones record in 4K at 60 frames per second.

**How:** Reads what a player would read: the beginning, the end, then the first 2 seconds of the video, which is the time to start. Then 30 seconds of the video, and works out whether a player would have had to wait. Then 1 second of it at 5 other places. The test file is no real video, so nothing is played.

**How often:** 3 times alone, and 3 times during a copy.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Would it start within 3 seconds? | Every time | More than half took longer | There were fewer than 3 measurements, or they are on both sides of the limit |
| Would it play without waiting? | Every time | In more than half of the rounds a player would have had to wait | In some rounds, but not in more than half, or there were fewer than 3 |
| Would it go on within 3 seconds after jumping ahead? | Every time | More than half took longer | There were fewer than 3 measurements, or they are on both sides of the limit |
| Would it also start in time and play without waiting during a copy? (Not needed to pass) | Every time | In more than half of the rounds it wouldn't | In some rounds, but not in more than half, or there were fewer than 3 |
| Does a real video play in Freight Commander? | - | - | Always "not tested": the tool plays nothing |

### 11. Two apps and one phone

**Measures:** What happens when a second app tries to connect while the first one is copying.

**How:** While the 4.4 GB file is read and compared, a second copy of this tool tries to connect. It uses the same code as the terminal app and the Mac app. If the sandboxed build exists, it tries too. In the sandboxed build, you start the second one yourself.

**How often:** 3 tries for each kind of second app.

| Question | Passed | Failed | Not decided |
|---|---|---|---|
| Does the second app say "in use"? | At every try | It connected, or said something else | It couldn't be started |
| Does the first app's copy go on undisturbed? | No error, and every byte was right | An error, or a wrong byte | There was no second app |
| Can the second app name the first? | At every try | Not at every try | It never said "in use" |

## Measurements over Wi-Fi

These are for version 1.1. They show how fast the connection is, and what a phone does during a
long copy. Nothing in a release measures anything.

| Phone | Android | Wi-Fi | Plain, MB/s | Encrypted, MB/s | Photos, MB/s | 4.5 GB, MB/s | 20 GB, screen off, battery | The same with a charger |
|---|---|---|---|---|---|---|---|---|
| (none yet) | | | | | | | | |

At least three makers are needed. Write down the model, the Android version and the kind of Wi-Fi
(such as "Wi-Fi 6, 5 GHz, same room"). Leave out serial numbers and names of networks, phones and
Macs, and addresses.

### The network, and the encryption on top

`scripts/measure-connection.sh` compares the plain network with the encrypted connection. The
phone needs USB debugging, and Rust and the Android NDK have to be on the Mac. If the firewall of
macOS asks about the program, allow it and start again. The result also says how long a question and
its answer take, and how much faster small files could be if several were on the way at a time
(WIFI-7). That is the most that the network allows: no storage is involved.

**What it decides:** version 1.1 uses TCP. If the encrypted connection reaches at least 80% of the
plain one, that stays. If it is much slower, first look at the processor of the phone and at how much
is encrypted at once: QUIC encrypts too. Compare it with QUIC if
[changing networks](#changing-networks-needs-your-hands) shows that short interruptions stop a copy
for long. The limit is an assumption.

### Copies with the real apps

Add the phone to the terminal app with `freight pair`, and unplug the cable, because the cable is
preferred. Start one of these, and choose the entry of the terminal app on the phone:

```sh
scripts/measure-copies.sh "Pixel 9 Pro" photos
scripts/measure-copies.sh "Pixel 9 Pro" large
scripts/measure-copies.sh "Pixel 9 Pro" small
```

The files are made for this, with random content. Each run copies them to the phone and back, and
compares them. The time includes connecting. Delete the folder that it names on the phone after each
run.

### Long copies (needs your hands)

`scripts/measure-copies.sh "Pixel 9 Pro" long` copies 20 GB in each direction. Keep the Mac open and on
its charger. Run it four times:

1. On battery, with the screen on.
2. On battery, and turn the screen off after the copy has begun. Don't touch the phone.
3. As in 2, with a charger.
4. As in 2, with battery saver on.

Each time, write down the battery level before and after, whether the phone became hot, and
whether the copy ended by itself, became slow or stopped.

**What it decides:** whether the hint about the charger stays (AND-9), and whether the screen has
to stay on.

### Deleting a large folder (needs your hands)

Copy a folder with at least 2,000 files to the phone, once to the internal storage and once to an SD
card. Delete it in the Mac app over Wi-Fi, and stop after a few seconds. Then delete the rest.

- After "Stop", the dialog closes within about a second, and the folder is still there with fewer files.
- Stopping right at the start works as fast. If the app says that nothing was deleted, all files are there.
- Without stopping, the whole folder is gone, and the app doesn't report an error.
- Meanwhile, another folder of the phone still opens.

### Changing networks (needs your hands)

Copy a large file from the phone with the Mac app. In the middle of the copy:

- turn Wi-Fi off on the phone, wait 20 seconds, and turn it on again
- walk to another access point of the same network
- close the Mac for a minute, and open it again

The copy has to wait and go on by itself, and the file has to be complete.
