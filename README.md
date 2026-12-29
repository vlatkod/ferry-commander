# Freight Commander

Freight Commander moves files between a Mac and Android devices over USB, using MTP (Media
Transfer Protocol). There is a native Mac app and a terminal app, both built
on one Rust core.

## Install

You need macOS 14 or later. This installs both apps:

```sh
brew install vlatkod/tap/freight-commander vlatkod/tap/freight-cli
```

For only one of them, leave out the other name. Without Homebrew, download them from the
[latest release](https://github.com/vlatkod/freight-commander/releases/latest). The disk image
contains only the Mac app, and the terminal app is a separate file.

**Freight Commander has not been tested with many phones yet.** Until you know how yours behaves, copy files
that you can't replace instead of moving them.

## What works today

`freight` alone opens a full-screen interface in the terminal, with a folder on the Mac on one
side and the phone on the other. You can browse, copy, move, rename and delete files there, and
import new photos. Press `?` to see the keys.

These are the commands of `freight`, described in [docs/cli.md](docs/cli.md).

```sh
freight devices                                       # connected phones and free space
freight ls "Pixel 9 Pro:/Download"                    # a folder on a phone
freight pull "Pixel 9 Pro:/DCIM/Camera" ~/Pictures    # copy to the Mac
freight push ~/Music/Album "Pixel 9 Pro:/Music"       # copy to the phone
freight import --to ~/Pictures/Phone                  # copy new photos and videos
```

`pull`, `push` and `import` only copy. They never delete, move or change the originals. A file
gets its name once it is complete, so after unplugging the phone or Control-C, just run
the same command again.

```sh
freight pull --dry-run "4f2a:/DCIM" ~/Pictures        # only say what would happen
freight pull --on-conflict keep-both "4f2a:/DCIM" .   # number files whose name is taken
freight push --wait *.jpg "4f2a:/Pictures"            # wait until the phone is unlocked
freight pull --json "4f2a:/DCIM" . | jq .result       # one JSON object for each file
```

Files whose name is taken are skipped, unless you say otherwise. The exit code tells a
script [what went wrong](docs/cli.md#exit-codes).

The Mac app browses the phone and the Mac, copies, imports photos, renames, deletes, shows
previews and plays videos from the phone. It speaks
eight languages, which native speakers haven't reviewed yet.

The tests use a virtual phone. How real phones behave is still to be measured
with the [hardware tests](docs/requirements.md#hardware-tests). If you try it
with your phone, please
[send a device report](https://github.com/vlatkod/freight-commander/issues/new?template=device-report.yml),
whether it worked or not.

Everything else described in [docs/requirements.md](docs/requirements.md) is a
goal.

## Build and run

You need a Mac with the Xcode Command Line Tools and
[rustup](https://rustup.rs). No Apple developer account, signing key or paid
service is needed.

If the Command Line Tools are not installed yet, run this first. It only opens an
installer window, so wait for the installation to finish before you go on. Skip
this step if you already have the tools.

```sh
xcode-select --install
```

Then fetch the code, install the Rust version named in `rust-toolchain.toml` and
run the command:

```sh
git clone https://github.com/vlatkod/freight-commander.git
cd freight-commander
rustup toolchain install
cargo run --locked -p ferry-cli -- devices
```

Connect the phone with a cable, unlock it and choose File transfer on it. With no
phone connected, the command says so and exits with code 3.

For the Mac app you need rustup, as above, and Xcode 26.6 or later. Open
`macos/Ferry.xcodeproj`, choose the scheme `Ferry-Homebrew` or `Ferry-AppStore`
and run it. Xcode builds the Rust core by itself, which takes a few minutes the first
time.

## Layout

| Path | Contents |
|---|---|
| `core/` | Rust library for devices and MTP, with no user interface |
| `ffi/` | The interface between the core and the Mac app |
| `tui/` | The `freight` command |
| `macos/` | The Mac app |
| `android/` | The beginning of an app for Android, planned for version 1.1 |
| `design/` | Prototypes of the apps, also of what is planned, with interface text and icon |
| `site/` | Website |
| `docs/` | [Architecture](docs/architecture.md) and [requirements](docs/requirements.md) |

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to build, test and send a change.
Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md). To report
a security problem, read [SECURITY.md](SECURITY.md) and do not open a public
issue.

## Licence

The code is licensed under the [Mozilla Public License 2.0](LICENSE).

The licence does not cover the name "Freight Commander" (or "Freight") or the icon.
If you distribute a fork, give it your own name and icon.
