# Messages between Mac and phone

What Freight Commander on a Mac and on an Android phone say to each other over Wi-Fi. Planned
for [version 1.1](requirements.md#version-11-planned), and not released yet.

The code is the crate [`messages/`](../messages), which both sides use. Who may say anything at
all, and how both sides recognise each other, is in
[connection-security.md](connection-security.md).

**Once a version is released, it never changes.** Its bytes are kept in
`messages/tests/version-1.txt`, and a test compares them. For a change, add a new version.

## How it works

1. Encryption and fingerprints come first. Until both sides know each other, only messages of up
   to 64 bytes are accepted, and those for pairing.
2. Both sides send a [hello](#hello) and choose a version.
3. The Mac asks, and the phone answers. The Mac sends its next request only after the answer is
   complete.
4. The phone decides for every request whether it is allowed. What it has said about permissions
   only helps the Mac to show what works.

The phone never decides anything about copies: not about names that are taken, not about
repeating, and not about deleting an original.

**Parts instead of whole files.** The Mac reads and sends files in parts of up to 4 MB, and other
requests can come between two parts. So a list or a preview never has to wait for a whole video,
and nothing has to be cancelled in the middle.

**Whether it is still the same file.** Every part that is read begins with the size, the date and
a `revision`, a number that is different once the file is another one. The Mac puts parts together
only if all three are the same.

**A connection that is lost.** After every answer the Mac knows what was done. If there was no
answer, it looks again before it repeats something.

## The form of a message

A length of 4 bytes, one byte that says which message it is, and its fields without gaps. The
length counts everything after itself.

| Type | Bytes |
|---|---|
| Number | 1, 2, 4 or 8 bytes, the highest first |
| Yes or no | `00` or `01` |
| Optional field | `00`, or `01` and the field |
| Name | Length in 2 bytes, then UTF-8. Not empty, `.` or `..`, without `/` and the zero byte |
| Text | Length in 2 bytes, then UTF-8 |
| Date | Seconds since 1970 in UTC (8 bytes, signed), then minutes east of UTC (2 bytes, signed) |
| List | Number of items in 2 bytes, then the items |
| Bytes of a file or picture | Everything up to the end of the message |

There is exactly one way to write a message. Bytes that are left over, an unknown number or
any other value end the connection.

| Limit | |
|---|---|
| Message | 512 KB |
| Bytes of a file in one message | 256 KB |
| Picture | 500,000 bytes |
| Part of a file | 4 MB |
| Items in one message | 1,000 |
| Items in one folder | 1,000,000 |
| Storages | 32 |
| Name, text | 1,024 and 256 bytes |

Messages have no lists inside lists, so there is no depth to limit.

## Hello

Both sides send it first, without waiting for each other: a length of 8, the four letters `Frgt`,
the oldest and the newest version they understand, with 2 bytes each. Both use the newest version
that both know. If there is none, the side with the lower number needs an update, and both say so.

The first 8 bytes stay the same for ever. Later versions may add something after them, up to 64
bytes in total, which older ones ignore.

Numbers from `60` to `7f` and from `e0` to `ff` are reserved for pairing.

## What the Mac says

| Number | Message | Fields | Answer |
|---|---|---|---|
| `10` | `Describe` | | `Phone` |
| `11` | `Storages` | | `Storages` |
| `12` | `List` | folder | any number of `Items`, then `End` |
| `13` | `Child` | folder, item | `Child` |
| `14` | `Read` | file, first byte, length | `Reading`, any number of `Data`, then `Done` |
| `15` | `Thumbnail` | file, wanted length of the longer edge | `Picture` or `NoPicture` |
| `20` | `CreateFolder` | folder, name | `Done` |
| `21` | `Rename` | item, name | `Done` |
| `22` | `Move` | item, number of the folder | `Done` |
| `23` | `Delete` | item | `Done` |
| `24` | `DeleteCopied` | file, revision | `Done` |
| `25` | `DeleteEmpty` | folder | `Done` |
| `30` | `Send` | folder, name, size, date | `Done` |
| `31` | `Resume` | file, first byte, size, date | `Done` |
| `32` | `Write` | length, followed by `Data` with exactly so many bytes | `Done` |
| `33` | `Finish` | | `Created` |
| `34` | `Cancel` | | `Canceled` |
| `3f` | `Data` | bytes | together with `Write` |
| `40` | `Ping` | | `Done` |
| `41` | `Progress` | what the phone can show about the copies | none |
| `42` | `Goodbye` | | none |

A folder is the number of its storage and an optional number, where none means the top. An item is
the number of its storage and its own number. The numbers come from the phone and are valid only
during one connection.

Instead of its answer, every request can get `Failed`, and `Send`, `Resume`, `Write`, `Finish` and
`Cancel` get `NotSent`. That ends the sending, so the Mac doesn't cancel it too.

- `CreateFolder`, `Rename`, `Move` and `Send` never replace anything.
- `Delete` removes a folder with everything in it, and is only for a person who asked for that.
  Moving uses the two others: `DeleteCopied` fails if the file isn't exactly the one that was read,
  and `DeleteEmpty` if anything is in the folder. The phone checks both right when it deletes, so
  that nothing is lost that appeared a moment ago.
- Only one file is being sent at a time. `Write` can't go beyond its size, and `Finish` comes only
  when nothing is missing.
- `Resume` is allowed only for a file that this Mac has begun to send and hasn't finished. The Mac
  compares what is there with its original first.
- After `Write`, the phone always waits for all the bytes before it answers.

## What the phone says

| Number | Message | Fields |
|---|---|---|
| `90` | `Phone` | manufacturer, model |
| `91` | `Storages` | what is shared (nothing, all files, photos, chosen photos), and the storages |
| `92` | `Items` | some items of the folder, at least one |
| `93` | `End` | whether there are items that can't be read, and some that aren't shared |
| `94` | `Child` | the item, or nothing if it is somewhere else now |
| `95` | `Reading` | size, date, revision, and whether it had just been changed |
| `96` | `Picture` | bytes |
| `97` | `NoPicture` | |
| `a0` | `Done` | |
| `a1` | `Failed` | why |
| `b0` | `Created` | number of the file |
| `b1` | `Canceled` | number of the incomplete file, if it is still there |
| `b2` | `NotSent` | why, and the number of the incomplete file, if it is still there |
| `bf` | `Data` | bytes |
| `c0` | `Working` | |
| `c1` | `Changed` | |
| `c2` | `Goodbye` | why: disconnected by the person, Mac removed, app ended |

`Working`, `Changed` and `Goodbye` can come at any time, also between two parts of an answer.
`Working` says that the phone is still there while something takes longer. After `Changed`, the
Mac asks for the storages again, because permissions, a card or the free space have changed.

Problems have a number and no text, so that nothing about files gets into a log by accident.

## Tests

- `cargo test -p ferry-messages` checks every message, every limit and the order, and reads
  200,000 messages with random changes.
- `scripts/fuzz.sh` tries input that reaches as much of the code as possible. The workflow runs it
  for a minute with every change of the crate.
