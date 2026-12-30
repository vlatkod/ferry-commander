# Commands for scripts

`freight` alone opens the full-screen interface. Press `?` there to see its keys. Without a
terminal, it prints the help and exits with code 2.

`freight` followed by a command does one job and exits. Results go to the standard
output. Messages and errors go to the error output.

| Command | Does |
| --- | --- |
| `freight devices` | Lists connected phones with a short ID, status, storages and free space |
| `freight ls "Pixel 9 Pro:/Download"` | Lists a folder, newest first |
| `freight pull "Pixel 9 Pro:/DCIM/Camera" ~/Pictures` | [Copies to the Mac](#copying) |
| `freight push ~/Music/Album "Pixel 9 Pro:/Music"` | [Copies to the phone](#copying) |
| `freight import --to ~/Pictures/Phone` | [Copies the photos and videos that haven't been imported yet](#importing) |
| `freight pair` | [Adds a phone over Wi-Fi](#phones-over-wi-fi) |

All of them except `pair` accept these options:

| Option | Does |
| --- | --- |
| `--json` | Prints one JSON object per line, described [below](#json-output) |
| `--wait` | Waits for a phone to be connected or unlocked. Without it, commands never wait. |

The Homebrew formula also installs completions for zsh, bash and fish, and the manual pages
(`man freight`, `man freight-pull`). They are made from the commands themselves and are in
[`tui/generated/`](../tui/generated). After changing a command, write them again:

```sh
UPDATE_GENERATED=1 cargo test -p ferry-cli --lib generated
```

`freight devices --wait` ends as soon as one phone is ready, and `freight import --wait`
waits for the phone that it imports from: the one named with `--phone`, or else the one
that is connected. The other commands wait
for the phone in the path, and leave other phones alone. None of them waits for another
app to let go of a phone. `pull`, `push` and `import` only wait before they begin: if the
phone is unplugged during a copy, they end.

## Phones over Wi-Fi

Wi-Fi needs Freight Commander on the phone. A phone is added once with
`freight pair`. Then every command can use it like one with a cable.

```sh
freight pair
freight pair --address
```

`pair` shows a code to scan with the phone, or with `--address` an address to type there. If the
window is too small for the code, it shows the address too. Then both sides show a number, and the command asks whether
they are the same. Only a person can answer that, so without a terminal it ends at once with code 2.
If the phone wasn't added, the exit code is 6.

- **On the phone,** the terminal app is an entry of its own, called like this Mac with "(Terminal)".
  Freight Commander for Mac has another one: a phone is added to each of them.
- **To connect,** open Freight Commander on the phone and choose that entry. A command waits up to 10
  seconds for a phone that was added, and `freight devices` 4 seconds. With `--wait`, they wait as
  long as it takes.
- **A cable comes first.** If the phone that a command needs has a cable, nothing listens in the
  network. Nothing ever does before a phone was added, or after the command has ended.
- **One at a time:** only one `freight` can use Wi-Fi. Another one ends with code 5 if it needs a
  phone over Wi-Fi. `freight devices --wait` waits for that too.
- **If several phones were added** and none has a cable, `import` needs `--phone`. With `--wait` and
  without `--phone`, it waits for a cable.
- **A phone can share only its photos.** Then copying to it ends with code 7, and copying a folder
  from it can miss other files. The command says so.
- **To remove a phone,** open the full-screen interface and press `w`.

The phones are in `paired-phones.json` in the folder
`~/Library/Application Support/cc.alwayscompile.ferrycommander-terminal`, next to the key of the
terminal app, `wifi-key`. Only you can read both. The key never leaves this Mac: don't copy it.

## Phone paths

A phone path is the phone's name or ID, a colon and the full path:

```sh
freight ls "Pixel 9 Pro:/Download"
freight ls "4f2a:/Download"
```

Without a storage name, the path is on the internal storage. For another storage,
add its name, as shown by `freight devices`:

```sh
freight ls "b81c/SD card:/Movies"
```

- Names must match exactly, including upper and lower case. An accented letter can be
  stored in two ways that look the same, so if a name isn't found, copy it from
  `freight ls`.
- If two connected phones have the same name, the command stops and asks for the
  ID. An ID always wins over a name.
- Folder names may contain `:`. The first `:/` after the name of a connected phone
  separates the phone from the path.
- `.` and `..` are not allowed in a path.

## Copying

```sh
freight pull "Pixel 9 Pro:/DCIM/Camera" ~/Pictures
freight push *.jpg "4f2a:/Pictures"
```

`pull` and `push` take one or more files and folders, and last the folder to copy them
into. **They only copy.** Nothing is ever deleted, moved or changed where it comes from.

| Option | Does |
| --- | --- |
| `--on-conflict skip` | Leaves a file out if its name is taken at the target. This is what happens without the option |
| `--on-conflict replace` | Replaces the file there once the new one is complete. The old one is gone then |
| `--on-conflict keep-both` | Gives the copy a number, such as `photo 2.jpg` |
| `--dry-run` | Says what would happen, with taken names, names that can't be used and free space. Nothing is written, on the Mac or on the phone |

- **The target folder** must exist. A folder is copied with everything in it, under its
  own name, with or without a slash at the end. So the first example makes or fills
  `~/Pictures/Camera`. If a folder is there already, the files go into it.
- **`"4f2a:/"`** copies everything on the storage straight into the target folder.
- **Taken names** are never asked about. The name alone counts: a file with the same name
  is skipped even if it is a different one. Only a file is ever replaced, never a folder
  or a link.
- **Sources with the same name**, such as `A/x.jpg` and `B/x.jpg`, are refused, except
  with `keep-both`. So are other names that a disk or phone could take for each other, for
  example because they differ only in upper and lower case.
- **All phone paths** of one command must be on the same phone.
- **Names that begin with `-`** go after `--`, or are written like `./-photo.jpg`.
- **Links** on the Mac are never followed. Inside a folder they are left out. If you name
  one yourself, the command fails with code 1, because the link wasn't copied.
- **`.DS_Store` and files starting with `._`** are left out on the way to the phone.
- **Files from the phone** get the mark that browsers give to downloads. So macOS checks a
  program before it opens it for the first time. To remove the mark from a file that you
  trust, use `xattr -d com.apple.quarantine <file>`.

If there isn't enough space for all sources together, nothing is copied. If a file fails,
the others are still copied, and the exit code is 1. A dry run ends with the same code as
the copy would, but some problems only show while copying. With `keep-both`, the numbers in new
names are only chosen then, so a dry run with several sources can differ: a numbered copy can
take the name of a later source, and a source folder with the same name as an earlier source
file is not listed itself. For `pull`, it takes names in one
folder for the same if a usual Mac disk does, such as `Straße` and `STRASSE`. A disk that
tells them apart, such as a case-sensitive one, gets both.

To keep the Mac awake during a long copy, use `caffeinate -i freight pull …`.

### Interruptions

A file only gets its name when it is complete. Until then it has a hidden name that
starts with `.ferry-`. So whatever happens, no incomplete file looks complete.

After an interruption, run the same command again. It skips the files that are finished.
A file that was cut off continues on the Mac, and starts from the beginning on the phone.
With `replace`, finished files are copied once more. With `keep-both`, they would be
copied a second time, so name only what is missing.

**Control-C** lets the phone finish its current request, which takes about two seconds,
then cleans up. The exit code is 130. A second Control-C leaves at once. An unfinished
copy may then stay on the phone, with a name that starts with `.ferry-`. If that was in the
moment when `push` replaced a file, the complete old file may be left with a name like
`photo.ferry-old.jpg`. Some phones have to be unplugged before they answer again. A shell script goes on with its next command after code 130, so check for it:

```sh
for folder in DCIM Download; do
  freight pull "4f2a:/$folder" ~/Phone || exit
done
```

If something may be left on the phone, the command says what it is. It never deletes that
by itself, not even later.

### Several commands at once

Each command copies by itself. Nothing goes on in the background when it has ended, and
no list of unfinished copies is kept for the next one.

- **For the same phone**, the second command ends with code 5, because only one program
  can use a phone at a time. Give all files to one command, or run one after the other.
- **For different phones**, both run. If they copy to the same Mac folder, each name is
  still only given once. Only with `replace` can one replace what the other has just
  copied, as it would if they ran one after the other.

### Results

Each file has one line on the standard output:

```
copied  /DCIM/Camera/a.jpg -> /Users/me/Pictures/Camera/a.jpg
skipped  /DCIM/Camera/b.jpg: the name is taken
```

Failed files, the summary and the progress go to the error output. The progress appears
only in a terminal. The lines of a source are written when all of it is done, not one by
one.

If the reader of the output goes away, as in `freight pull … | head`, the copy goes on.

## Importing

```sh
freight import --to ~/Pictures/Phone
freight import --to ~/Pictures/Phone --by-day --dry-run
```

`import` copies the photos and videos in the camera folder of the phone that weren't
imported before. Running it again copies only what is new. **It only copies:** nothing is
ever deleted or changed on the phone, and no command does that.

| Option | Does |
| --- | --- |
| `--to <Mac folder>` | Where the copies go. The folder must exist. Needed |
| `--phone <name or ID>` | The phone to import from, as shown by `freight devices` |
| `--by-day` | Makes a folder in it for each day, such as `2026-07-01` |
| `--dry-run` | Says what would be copied, and the free space. Nothing is written, not even the history |
| `--same-phone yes`, `no` or `<ID>` | Says whether a phone over Wi-Fi is one that you imported from with a cable, [below](#the-same-phone) |

- **Which phone:** if only one is connected, `--phone` isn't needed. With more than one, the
  command ends with code 2 without it, also if only one of them can be used. Names and IDs
  match as in [phone paths](#phone-paths), without a storage: the camera folders of all
  storages are searched.
- **The camera folder** is `DCIM` with everything in it, on every storage. Hidden files are
  left out. A file that belongs to a photo by its name, such as `IMG_1.xmp`, comes along.
- **Nothing on the Mac is replaced.** If a name is taken, the copy gets a number, such as
  `photo 2.jpg`. A dry run says `would_keep_both` for that.
- **A photo counts as imported** only if its copy is complete and checked, and the history
  has noted it. A file that failed or was stopped is offered again next time. So is a file
  for which the phone gives no date: the command says so.
- **The same photo** is one with the same path, size and date on the same phone and storage.
  A photo that was renamed, moved or edited on the phone is copied again.

The command first says how many new items there are and their size. If there isn't enough
space for all of them, nothing is copied. If a file fails, the others are still copied, and
the exit code is 1. If a folder of the camera folder couldn't be read, the exit code is 1
too: there may be more photos in it.

Lines, messages, [interruptions](#interruptions) and Control-C are like those of
[`pull`](#copying). The lines are written when the import has ended.

### The same phone

A phone has one ID over the cable and another one over Wi-Fi, and Android lets no app find out that
both are the same phone. So before the first import over Wi-Fi, if photos came with a cable from a
phone of the same model, `import` asks. With "yes", photos that you already have aren't copied again.

- In a terminal, it asks. Return means that you aren't sure: the import goes on, may copy photos
  again, and asks again next time.
- In a script, it ends with code 2 before anything is copied. Give the answer with `--same-phone yes`
  or `no`. If several phones could be meant, give the ID that the message names in place of `yes`.
- The answer is remembered, so the option is needed only once. Giving it again is no mistake, and
  another answer replaces the old one. It can't be used with `--dry-run`, which changes nothing.
- After "yes", the phone has the ID of the cable, whichever way it is connected.

### The import history

The terminal app and the Homebrew version of Freight Commander for Mac share one history, so a photo
isn't offered twice. The App Store version keeps its own. It is the file
`~/Library/Application Support/cc.alwayscompile.ferrycommander-import-history/imported.jsonl`.
To forget all imports, delete that folder. The next import then copies everything again.

If parts of the file are damaged, the command says so, and may copy some photos again. If
a newer version of Freight Commander has written something that this one can't understand, nothing is
imported until `freight` is updated.

## Folder listings

```
Dec 19 08:20   156K  Train tickets Vienna–Munich.pdf
Aug 12  2025      -  Holiday/
```

Each line has the date, size and name. Files from another year show the year instead
of the time. Folders end with `/`. Hidden files are included.

Characters that could control the terminal are replaced by visible symbols. Use
`--json` if you need the exact names.

## JSON output

These field names are a promise: within 1.x, fields may be added, but not renamed or
removed. Ignore fields you don't know. Names and values stay in English.

Characters that could control the terminal are written as `\u` escapes, so every
name can be read back exactly.

### `freight devices --json`

One object for each phone:

```json
{"id":"b81c","name":"Galaxy Tab S10 FE","status":"ready","connection":"usb","access":"all","storages":[{"name":"Internal storage","capacity":128000000000,"free":89000000000,"shares":"all_files"}]}
```

| Field | Meaning |
| --- | --- |
| `id` | Short ID. It stays the same when the phone is reconnected, unless the phone has no serial number of its own. |
| `name` | Model name, or `null` if the phone reports none |
| `status` | `ready`, `not_ready` (locked, or File transfer isn't selected), `in_use` (by another app) or `unavailable`. Only for phones over Wi-Fi: `away` (its app isn't connected), `reconnecting`, `not_paired` (it doesn't know this Mac any more), `network_blocked` and `not_allowed` (its app may not use any files). A phone over Wi-Fi is also `in_use` while another `freight` uses Wi-Fi. More may be added |
| `connection` | `usb` or `wifi`, or `null` if it isn't connected. More values may be added |
| `access` | `all`, or `photos` if the phone shares only photos and videos, or some of them. `null` unless the phone is ready |
| `storages` | Empty unless the phone is ready |
| `storages[].name` | Name to use in phone paths |
| `storages[].capacity` | Total size in bytes |
| `storages[].free` | Free space in bytes |
| `storages[].shares` | `all_files`, `photos` or `chosen_photos`. With less than all files, nothing on the phone can be changed |

### `freight ls --json`

One object for each file or folder:

```json
{"name":"photos-export.zip","type":"file","bytes":812000000,"modified":"2026-12-16T22:11:00"}
```

| Field | Meaning |
| --- | --- |
| `name` | Name without the path |
| `type` | `file` or `folder`. More types may be added. |
| `bytes` | Size in bytes, or `null` for a folder |
| `modified` | Date in ISO 8601, or `null` if unknown. Most phones report their local time without a UTC offset. |

### `freight pull --json` and `freight push --json`

One object for each file, also with `--dry-run`:

```json
{"name":"a.jpg","type":"file","bytes":4200000,"source":"/DCIM/a.jpg","target":"/Users/me/Pictures/a.jpg","result":"copied","reason":null,"message":null}
```

| Field | Meaning |
| --- | --- |
| `name` | Name of the original without the path, as in `freight ls` |
| `type` | `file`, `folder`, `leftover` or `null` if nobody could look at it. More types may be added. A folder is only listed if something in it is missing |
| `bytes` | Size in bytes, or `null` if it wasn't looked at. That includes skipped files, except in a dry run |
| `source` | The original: a path on the phone without the name of the phone, or a path on the Mac as it was given. `null` for a `leftover` |
| `target` | The copy, or the file that has its name. `null` if there is none or its name isn't known yet |
| `result` | See below |
| `reason` | Why it wasn't copied, as a word from the list below, or `null` |
| `message` | The same as an English sentence for people. The wording can change |

| `result` | In a dry run | Meaning |
| --- | --- | --- |
| `copied` | `would_copy` | Copied, and the size was checked |
| `copied` | `would_replace` | The same, in place of another file |
| `copied` | `would_keep_both` | The same, with a number in its name |
| `skipped` | `would_skip` | The name is taken |
| `left_out` | `would_leave_out` | Never copied because of what it is, or a folder that may have more in it than the phone shares |
| `failed` | `would_fail` | Not copied, or a folder that wasn't copied completely |
| `left_behind` | | Not a result, but a file that may still be on the phone. It has the type `leftover` |

| `reason` | Meaning |
| --- | --- |
| `name_taken` | Something at the target has the name |
| `name_not_allowed` | The target can't store the name, or it isn't valid text |
| `duplicate_name` | Several items on the phone have the same name |
| `not_found`, `not_a_folder` | It doesn't exist, or its path leads through a file |
| `changed` | It changed while it was copied |
| `wrong_size` | Not all of it arrived |
| `not_enough_space`, `disk_full` | There was too little space at the start, or it ran out |
| `access_denied`, `read_only` | The phone or macOS refuses |
| `not_shared` | The phone doesn't share it, or it may have more in it than the phone shares |
| `unreadable` | The phone couldn't describe everything in a folder |
| `unsupported` | The phone can't rename files, so copies wouldn't be safe |
| `too_deep` | Too many folders inside each other |
| `disconnected`, `not_ready`, `in_use` | The phone couldn't be used any more |
| `not_paired`, `not_allowed` | The same for a phone over Wi-Fi: it doesn't know this Mac any more, or its app may not use any files |
| `history_unavailable` | Only `import`: not copied, because the history couldn't be written |
| `stopped` | Control-C |
| `device_error`, `disk_error` | Any other problem with the phone or the Mac |
| `link`, `special_file`, `mac_only` | Left out because of what it is |
| `unfinished_copy` | An unfinished copy: left out, or left behind |
| `new_file`, `old_file` | Left behind: a complete new file without its name, or the complete old file that was to be replaced |
| `unknown` | None of these |

More results and reasons may be added within 1.x. Treat an unknown result as failed.

### `freight import --json`

One object for each file, in the same form as for `pull`, also with `--dry-run`. `source`
is the path on the phone, without the name of the storage. In a dry run, `target` is `null`
for `would_keep_both`. After an import, each file has one more field:

| Field | Meaning |
| --- | --- |
| `remembered` | `true` if the file won't be offered again. `false` if it will be: it wasn't copied, the phone gives no date for it, or the history couldn't be written. Not there in a dry run, or for a folder |

A folder that couldn't be read has a line with the type `folder`. The summary has the
fields of [`pull`](#freight-pull---json-and-freight-push---json), and these:

| Field | Meaning |
| --- | --- |
| `photos`, `videos` | How many new photos and videos were found. Related files are in neither, so the lines can be more |
| `already_imported` | Files that were found and are imported already |
| `other_files` | Files that were left out because nothing shows that they are photos or videos |
| `history_damaged` | `true` if parts of the history couldn't be read |

The summary is also there if nothing is new.

The last line of `pull`, `push` and `import` sums up. If it is missing, the output is incomplete:

```json
{"type":"summary","dry_run":false,"copied":1,"skipped":0,"left_out":0,"failed":0,"bytes":4200000,"needed":null,"free":null}
```

| Field | Meaning |
| --- | --- |
| `copied`, `skipped`, `left_out`, `failed` | Number of lines with these results. In a dry run, what would happen |
| `bytes` | Size of the copied files |
| `needed`, `free` | In a dry run, the space needed and free at the target, in bytes. `null` otherwise |

If the command can't begin, for example because there is no phone, the standard output
stays empty. The error output and the exit code say why.

Only a Mac path that isn't valid text can't be read back exactly. It has `\ufffd` in
place of what isn't text. Such a file is never copied.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Everything worked, including skipped files |
| 1 | Some files failed, or the command failed for a reason not listed here, such as a folder that doesn't exist or an import history that can't be used, also while another app holds it |
| 2 | Wrong command or option, a phone path that is invalid or matches several phones, or `import` with several phones connected and none or several of them meant. Also `import` if it isn't known whether a phone over Wi-Fi is [the same](#the-same-phone), and `pair` without a terminal |
| 3 | No phone found, or not the one in the path, or it was unplugged, or a phone over Wi-Fi didn't connect |
| 4 | Phone locked or not ready |
| 5 | Phone in use by another app or another `freight` command |
| 6 | `pair`: the phone wasn't added |
| 7 | The phone doesn't allow this, for example because it shares only its photos |
| 130 | Stopped with Control-C |

`freight devices` succeeds if any phone is connected, even one that isn't ready. It
ends with code 3 if all it can list are phones over Wi-Fi that aren't connected.
