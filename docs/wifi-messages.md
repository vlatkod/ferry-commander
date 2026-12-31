# Messages between Mac and phone

What Freight Commander on a Mac and on an Android phone say to each other over Wi-Fi. Planned
for [version 1.1](requirements.md#version-11-planned), and not released yet.

The code is the crate [`messages/`](../messages), which both sides use. Who may say anything at
all, and how both sides recognise each other, is in
[connection-security.md](connection-security.md).

**Once a version is released, it never changes.** Its bytes are kept in
`messages/tests/version-1.txt`, and a test compares them. For a change, add a new version.

## How it works

1. Encryption comes first.
2. Both sides send a [hello](#hello) and choose a version. It has nothing but the versions of this
   format, so a device that isn't paired may see it. That way, two apps that can't pair with each
   other can say which one needs an update.
3. If both sides know each other's fingerprint, the requests begin. Otherwise only messages of up
   to 64 bytes and those for pairing are accepted.
4. The Mac asks, and the phone answers. The Mac sends its next request only after the answer is
   complete. `Progress`, `CloseList` and `Goodbye` have no answer. The first two come between
   requests like any other, and `Goodbye` at any time.
5. The phone decides for every request whether it is allowed. What it has said about permissions
   only helps the Mac to show what works.

The phone never decides anything about copies: not about names that are taken, not about
repeating, and not about deleting an original.

**Parts instead of whole files.** The Mac reads and sends files in parts of up to 4 MB, and other
requests can come between two parts. So a list or a preview never has to wait for a whole video,
and nothing has to be cancelled in the middle. The Mac has the bytes of a part in memory before it
announces the part, so that a problem with its own file doesn't leave half of one.

**Pages instead of whole folders.** `List` returns the first items, and `More` the next ones.
Between two pages, a copy can go on. The phone sends a page after half a second at the latest,
also if it isn't full or even empty.

- A list has one number from its first page to its last. The phone never uses it for another one
  during this connection.
- The phone keeps up to 8 lists open and closes the one that wasn't used for the longest time, so
  a Mac that reads more than 8 folders at once has to start some again. It keeps fewer if they have more than
  1,000,000 items together. `More` for a list that isn't open fails with
  `Changed`, and `CloseList` is ignored. After `Failed`, the list is closed too.
- Everything that was in the folder the whole time under the same name comes exactly once. If
  something was added, removed or renamed meanwhile, the last page says so. Before the Mac calls a
  copy of the folder complete, it reads such a folder again.
- After 1,000,000 items, the Mac stops and says that there are more.

While a copy is running, or if a preview takes long, the phone can answer a request for a preview
with `Busy`.

**Whether it is still the same file.** Every part that is read begins with the size, the date and
a `revision`, a number that is different once the file is another one. The Mac puts parts together
only if the size, the seconds of the date and the revision are the same. The offset to UTC doesn't
count, because it changes with the time zone of the phone. `Done` after a part says that these were
all the bytes up to the end of the part or of the file, and that the phone has looked at the
revision again after reading them.

`Rename` and `Move` can change the revision, so their answer has the new one. With a revision
in the request, they fail with `Changed` if the file isn't the one that the Mac has seen. That
way, a file that is to be replaced can first get another name and then be deleted, without a
moment in which another file could take its place unnoticed.

A revision stays the same when the devices connect again or the app is updated, so an interrupted
copy can go on. A change right after another one can have the same revision, because storages
don't keep the time exactly. So a part also says whether the file had **just been changed**. If
any part of a file said that, the Mac never deletes the original. With an interrupted copy, the
Mac keeps the revision. If the file has another one later, or had just been changed, it starts
again.

**Numbers.** The phone chooses them. A storage keeps its number for ever. The number of a file or
folder is valid during one connection, also after it was renamed or moved. The phone may forget it
earlier and then answers with `Changed`, and the Mac looks for the path again.

**A connection that is lost.** After every answer the Mac knows what was done. If there was no
answer, it looks again before it repeats something.

| Time | |
|---|---|
| From reading a request until its answer is complete, the phone sends something at least every | 5 seconds |
| The Mac sends `Ping` if it has nothing to ask, every | 10 seconds |
| The connection is lost if not a single byte has arrived for | 30 seconds |
| After `Busy`, the Mac asks again after | 2 seconds, for a small picture 0.2 seconds |
| The Mac ends the connection if a request, or all pages of a folder together, take longer than | 30 minutes |

If the phone has nothing else to send, it sends `Working`, also while the bytes of a `Write` are
still arriving. The 30 seconds count on the phone only while it waits for the Mac: for a request
or for the bytes of a `Write`. While the phone answers, the Mac has nothing to say.

**An incomplete file** that is being sent stays on the phone if the connection is lost, if one side
says `Goodbye`, and after `Cancel` with "keep". The Mac continues it later with `Resume`, or
deletes it. The phone remembers which files a Mac has begun, also after the app was ended, and
what they were like when it wrote to them last. Another file with the same name, or one that was
changed, can't be continued. If there was a problem, such as a full storage, what has arrived stays
too, and the Mac decides whether to delete it.

## The form of a message

A length of 4 bytes, one byte that says which message it is, and its fields without gaps. The
length counts everything after itself. KB and MB mean 1,024 and 1,048,576 bytes here.

| Type | Bytes |
|---|---|
| Number | 1, 2, 4 or 8 bytes, the highest first |
| Yes or no | `00` or `01` |
| Optional field | `00`, or `01` and the field |
| Name | Length in 2 bytes, then UTF-8. Not empty, `.` or `..`, without `/` and the zero byte |
| Text | Length in 2 bytes, then UTF-8 |
| Date | Seconds since 1970 in UTC (8 bytes, signed), then minutes east of UTC (2 bytes, signed). Only the years 1 to 9998 in UTC and up to 18 hours. Anything else is sent as no date |
| List | Number of items in 2 bytes, then the items |
| Folder | Number of the storage (8), optional number of the folder (8). Without it, the top |
| Item | Number of the storage (8), its own number (8) |
| Entry of a folder | Its own number (8), name, `00` for a folder or `01` for a file, size and revision (8 each, only for a file), optional date |
| Storage | Number (8), text with its name, whether it can be taken out, size and free space (8 each), and five times yes or no: files can be sent to it, folders created, items renamed, moved, deleted |
| Bytes of a file or picture | Everything up to the end of the message, at least one byte |

There is exactly one way to write a message. Bytes that are left over, an unknown number or
any other value end the connection.

| Limit | |
|---|---|
| Message, without the 4 bytes of its length | 512 KB |
| Bytes of a file in one message | 256 KB |
| Picture | 500,000 bytes |
| Part of a file in `Read` and `Write` | 1 byte to 4 MB |
| Items in one message | 1,000, or fewer if the names are long |
| Items in one folder | 1,000,000 |
| Storages | 32 |
| Name, text | 1,024 and 256 bytes |

Messages have no lists inside lists, so there is no depth to limit.

## Hello

Both sides send it right after the encryption is ready, without waiting for each other:

- a length of 9
- the four letters `Frgt`
- the oldest and the newest version they understand, with 2 bytes each. The oldest is at least 1.
- whether the phone wants to pair. The Mac always says no.

Both use the newest version that both know. If there is none, the side with the lower number needs
an update, and both say so.

These 9 bytes stay the same for ever. Later versions may add something after them, up to 64 bytes
in total, which older ones ignore.

## Pairing

If the phone wants to pair, only these messages follow, with up to 64 bytes each. Numbers from `60`
to `7f` and from `e0` to `ff` belong to them. How pairing works, and why, is in
[connection-security.md](connection-security.md#decisions).

| Step | Mac | Phone | Message | Fields |
|---|---|---|---|---|
| 1 | | `e0` | `StartWithCode` | the key from the code (16) |
| 1 | | `e1` | `StartWithAddress` | |
| 2 | `60` | | `Commit` | commitment to the Mac's random number (32) |
| 3 | `61` | `e2` | `Number` | own random number (16). First the phone, then the Mac |
| 4 | `62` | `e3` | `Equal` | The person has confirmed the digits |
| 5 | `63` | `e4` | `Name` | up to 60 bytes in UTF-8, so a longer one is cut. Only after both have said `Equal`. The whole name of a phone comes with `Called` as soon as it is connected |
| 6 | `64` | `e5` | `Saved` | This side has saved the other one. Only after its name |
| any | `6f` | `ef` | `No` | why (1). Ends the connection |

| Why | |
|---|---|
| 0 | `NotOpen`: the Mac doesn't show the screen for pairing, or its time is over |
| 1 | `OtherWay`: the Mac shows an address and not a code, or the other way round |
| 2 | `WrongKey`: the key of the code is wrong or was used before |
| 3 | `Busy`: the Mac is pairing with another phone |
| 4 | `Declined`: the person said that the digits are different, or cancelled |
| 5 | `NotSaved`: this side couldn't save the other one |

The phone connects again, without wanting to pair, once both have said `Saved`.

## What the Mac says

| Number | Message | Fields, with the bytes of numbers | Answer |
|---|---|---|---|
| `10` | `Describe` | | `Phone` |
| `11` | `Storages` | | `Storages` |
| `12` | `List` | folder | `Items` |
| `13` | `Child` | folder, number of the item (8) | `Child` |
| `14` | `Read` | item, first byte (8), length (4) | `Reading`, any number of `Data`, then `Done` |
| `15` | `Thumbnail` | item, wanted length of the longer edge in pixels, not 0 (2) | `Picture` or `NoPicture` |
| `16` | `More` | number of the list (4) | `Items` |
| `17` | `CloseList` | number of the list (4) | none |
| `18` | `Digest` | item, first byte (8), byte after the last one (8) | `Digest` |
| `20` | `CreateFolder` | folder, name | `Done` |
| `21` | `Rename` | item, name, optional revision (8) | `Renamed` |
| `22` | `Move` | item, optional number of the new folder (8), optional revision (8) | `Renamed` |
| `23` | `Delete` | item, optional revision (8), whether it goes on (1) | `Done`, or without a revision also `Deleting` |
| `24` | `DeleteEmpty` | item | `Done` |
| `30` | `Send` | folder, name, size (8), optional date | `Done` |
| `31` | `Resume` | item, revision (8), first byte (8), size (8), optional date | `Done` |
| `32` | `Write` | length (4), followed by `Data` with exactly so many bytes | `Done` |
| `33` | `Finish` | | `Created` |
| `34` | `Cancel` | whether to keep what has arrived | `Canceled` |
| `3f` | `Data` | bytes | together with `Write` |
| `40` | `Ping` | | `Done` |
| `41` | `Progress` | whether files are copied, and if so: [direction](#numbers-with-a-meaning) (1), optional name of the current file, files done, files, bytes done, bytes (8 each), optional bytes per second (8), whether every file was copied and checked | none |
| `42` | `Goodbye` | [why](#numbers-with-a-meaning) (1) | none |

Instead of its answer, `Send`, `Resume`, `Write`, `Finish` and `Cancel` can get `NotSent`. That ends
the sending, so the Mac doesn't cancel it too. All other requests with an answer can get `Failed`.

- `CreateFolder`, `Rename`, `Move` and `Send` never replace anything.
- `Delete` removes a folder with everything in it. With a revision, it fails with `Changed` if
  the file isn't exactly the one that was seen or read, or if it is a folder. The Mac always sends
  the revision when it deletes the original of a move. Before it replaces a file, it compares the
  size and the date, as over the cable. `DeleteEmpty` fails if
  anything is in the folder. The phone checks both right when it deletes, so that nothing is lost
  that appeared a moment ago. If only a part of a folder could be deleted, the phone answers with
  `PartlyDeleted`.
- If deleting a folder takes longer than half a second, the phone stops there and answers with
  `Deleting`. It gets a bit further each time. To go on, the Mac sends `Delete` for the same
  folder, without a revision, and says that it goes on. If the person has stopped it, it doesn't.
  Other requests can come in between. The phone never goes on by itself.
- The phone goes on only with the folder with which the last `Delete` on this connection has begun.
  If another folder has its name by now, nothing in that one is deleted, and the answer is
  `PartlyDeleted`, or `Changed` if nothing is gone yet. A `Delete` that doesn't go on always begins
  anew.
- Before the first item of a folder goes, the phone looks at the whole folder: if something in it
  can't be deleted, all of it stays. In a very large folder, that can take several requests. Until
  it is done, `Deleting` says that nothing is gone.
- Only one file is being sent at a time. `Write` can't go beyond its size, and `Finish` comes only
  when nothing is missing.
- `Digest` tells what is in a part of a file without sending it. The part has at least one byte.
  The phone stops after half a second or at the end of the file and says up to where it got, so that
  others get their turn. The Mac then asks for the rest. If the answer is about less than 1 MB, and
  that isn't all that was asked for, the file has changed.
- `Resume` is allowed only for a file that this Mac has begun to send and hasn't finished. The Mac
  compares what is there with its original first, with `Digest`, and sends the revision of what it
  has compared. It goes on where the two begin to differ. On a card that counts dates in steps of
  two seconds, a change by another app right in between can stay unnoticed.
  If the file has another revision by now, or the file is shorter than the first byte that would be sent, the
  phone answers with `NotSent` and `Changed`. A first byte beyond the size ends the connection.
- After `Write`, the phone always waits for all the bytes before it answers.

## What the phone says

| Number | Message | Fields, with the bytes of numbers |
|---|---|---|
| `90` | `Phone` | texts with manufacturer and model |
| `91` | `Storages` | what is [shared](#numbers-with-a-meaning) (1), list of storages |
| `92` | `Items` | list of entries, optional number for `More` (4), whether the folder has changed, how many entries of this page can't be read (4), whether some aren't shared |
| `94` | `Child` | optional entry. Nothing if it is somewhere else now |
| `95` | `Reading` | size (8), optional date, revision (8), whether it had just been changed |
| `96` | `Picture` | bytes |
| `97` | `NoPicture` | |
| `98` | `Digest` | revision (8), byte after the last one in it (8), SHA-256 (32) |
| `a0` | `Done` | |
| `a1` | `Failed` | [problem](#numbers-with-a-meaning) (1) |
| `a2` | `Renamed` | optional revision (8), only for a file |
| `a3` | `Deleting` | whether something is gone (1) |
| `b0` | `Created` | number of the file (8) |
| `b1` | `Canceled` | optional number of the incomplete file (8), if it is still there |
| `b2` | `NotSent` | [problem](#numbers-with-a-meaning) (1), optional number of the incomplete file (8), if it is still there |
| `bf` | `Data` | bytes |
| `c0` | `Working` | |
| `c1` | `Changed` | |
| `c2` | `Goodbye` | [why](#numbers-with-a-meaning) (1) |
| `c3` | `Called` | text with the name of the phone |

`Working`, `Changed`, `Called` and `Goodbye` can come at any time, also between two parts of an answer.
`Working` says that the phone is still there while something takes longer. After `Changed`, the
Mac asks for the storages again, because permissions, a card or the free space have changed.

`Called` is how the person calls the phone. It comes when a Mac connects, and at once when the
name has changed. The Mac shows at most 30 characters, without those that can't be seen or that
change the direction of the text, and takes over one new name per second at most. An empty name
changes nothing. Nobody is recognised by it: only the key counts.

Problems have a number and no text, so that nothing about files gets into a log by accident.

After `Goodbye` with "disconnected" or "removed", the phone doesn't connect again by itself.

## Numbers with a meaning

| Shared | |
|---|---|
| 0 | `Nothing`: nothing |
| 1 | `AllFiles`: all files |
| 2 | `Photos`: all photos and videos |
| 3 | `ChosenPhotos`: the photos and videos that the person has chosen |

| Direction | |
|---|---|
| 0 | `ToMac`: from the phone to the Mac |
| 1 | `ToPhone`: from the Mac to the phone |

| Why the connection ends | |
|---|---|
| 0 | `Stopped`: the person has disconnected |
| 1 | `Removed`: the person has removed the other device |
| 2 | `Ended`: the app ends or the computer sleeps |

| Problem | |
|---|---|
| 0 | `NotFound`: the storage or item isn't there |
| 1 | `WrongKind`: a file instead of a folder, or the other way round |
| 2 | `NotShared`: the person doesn't share this |
| 3 | `Denied`: Android or the storage doesn't allow it |
| 4 | `Changed`: the item has changed, or its number isn't valid any more |
| 5 | `Taken`: the name is taken |
| 6 | `BadName`: the storage can't have this name |
| 7 | `Full`: the storage is full |
| 8 | `FileTooLarge`: the file is too large for this storage |
| 9 | `StorageGone`: the card was taken out, or the storage doesn't answer |
| 10 | `Unsupported`: the phone can't do this |
| 11 | `NotEmpty`: something is in the folder |
| 12 | `PartlyDeleted`: something in the folder is gone, and something is left |
| 13 | `Busy`: not now, because a copy is running, or because a preview takes long |
| 14 | `Other`: anything else |

## Tests

- `cargo test -p ferry-messages` checks every message, every limit and the order, and reads
  200,000 messages with random changes.
- `scripts/fuzz.sh` tries input that reaches as much of the code as possible. The workflow runs it
  for a minute with every change of the crate.
