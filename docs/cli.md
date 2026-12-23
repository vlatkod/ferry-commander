# Commands for scripts

`tether` followed by a command does one job and exits. Results go to the standard
output. Messages and errors go to the error output.

| Command | Does |
| --- | --- |
| `tether devices` | Lists connected phones with a short ID, status, storages and free space |
| `tether ls "Pixel 9 Pro:/Download"` | Lists a folder, newest first |

Both accept these options:

| Option | Does |
| --- | --- |
| `--json` | Prints one JSON object per line, described [below](#json-output) |
| `--wait` | Waits for a phone to be connected or unlocked. Without it, commands never wait. |

`tether devices --wait` ends as soon as one phone is ready. `tether ls --wait`
waits for the phone in the path. Neither waits for another app to let go of a
phone.

## Phone paths

A phone path is the phone's name or ID, a colon and the full path:

```sh
tether ls "Pixel 9 Pro:/Download"
tether ls "4f2a:/Download"
```

Without a storage name, the path is on the internal storage. For another storage,
add its name, as shown by `tether devices`:

```sh
tether ls "b81c/SD card:/Movies"
```

- Names must match exactly, including upper and lower case. An accented letter can be
  stored in two ways that look the same, so if a name isn't found, copy it from
  `tether ls`.
- If two connected phones have the same name, the command stops and asks for the
  ID. An ID always wins over a name.
- Folder names may contain `:`. The first `:/` after the name of a connected phone
  separates the phone from the path.
- `.` and `..` are not allowed in a path.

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

### `tether devices --json`

One object for each phone:

```json
{"id":"b81c","name":"Galaxy Tab S10 FE","status":"ready","storages":[{"name":"Internal storage","capacity":128000000000,"free":89000000000}]}
```

| Field | Meaning |
| --- | --- |
| `id` | Short ID. It stays the same when the phone is reconnected, unless the phone has no serial number of its own. |
| `name` | Model name, or `null` if the phone reports none |
| `status` | `ready`, `not_ready` (locked, or File transfer isn't selected), `in_use` (by another app) or `unavailable` |
| `storages` | Empty unless the phone is ready |
| `storages[].name` | Name to use in phone paths |
| `storages[].capacity` | Total size in bytes |
| `storages[].free` | Free space in bytes |

### `tether ls --json`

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

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Everything worked |
| 1 | Some files failed, or the command failed for a reason not listed here, such as a folder that doesn't exist |
| 2 | Wrong command or option, or a phone path that is invalid or matches several phones |
| 3 | No phone found, or not the one in the path |
| 4 | Phone locked or not ready |
| 5 | Phone in use by another app |

`tether devices` succeeds if any phone is connected, even one that isn't ready.
