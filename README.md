# Tether Commander

Tether moves files between a Mac and Android devices over USB, using MTP (Media
Transfer Protocol). The plan is a native Mac app and a terminal app, both built
on one Rust core.

**Tether is in development. There is nothing to download yet.** It has not been
tested with enough real phones to trust it with your only copy of a file.

## What works today

`tether` alone opens a full-screen interface in the terminal, with a folder on the Mac on one
side and the phone on the other. You can browse, copy, move, rename and delete files there, and
import new photos. Press `?` to see the keys.

The commands of `tether`, described in [docs/cli.md](docs/cli.md). You have to
[build it](#build-and-run) yourself.

```sh
tether devices                                       # connected phones and free space
tether ls "Pixel 9 Pro:/Download"                    # a folder on a phone
tether pull "Pixel 9 Pro:/DCIM/Camera" ~/Pictures    # copy to the Mac
tether push ~/Music/Album "Pixel 9 Pro:/Music"       # copy to the phone
tether import --to ~/Pictures/Tether                 # copy new photos and videos
```

`pull`, `push` and `import` only copy. They never delete, move or change the originals. A file
gets its name once it is complete, so after unplugging the phone or Control-C, just run
the same command again.

```sh
tether pull --dry-run "4f2a:/DCIM" ~/Pictures        # only say what would happen
tether pull --on-conflict keep-both "4f2a:/DCIM" .   # number files whose name is taken
tether push --wait *.jpg "4f2a:/Pictures"            # wait until the phone is unlocked
tether pull --json "4f2a:/DCIM" . | jq .result       # one JSON object for each file
```

Files whose name is taken are skipped, unless you say otherwise. The exit code tells a
script [what went wrong](docs/cli.md#exit-codes).

The Mac app browses the phone and the Mac, copies, imports photos, renames, deletes, shows
previews and plays videos from the phone. It speaks
eight languages, which native speakers haven't reviewed yet. The
prototype `design/index.html` shows the plan; open it in a browser.

The tests use a virtual phone. How real phones behave is still to be measured
with the [hardware tests](docs/requirements.md#hardware-tests). If you try it
with your phone, please
[send a device report](https://github.com/vlatkod/tether-commander/issues/new?template=device-report.yml),
whether it worked or not.

Everything else described in [docs/requirements.md](docs/requirements.md) is a
goal for version 1.0.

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
git clone https://github.com/vlatkod/tether-commander.git
cd tether-commander
rustup toolchain install
cargo run --locked -p tether-cli -- devices
```

Connect the phone with a cable, unlock it and choose File transfer on it. With no
phone connected, the command says so and exits with code 3.

For the Mac app you need rustup, as above, and Xcode 26.6 or later. Open
`macos/Tether.xcodeproj`, choose the scheme `Tether-Homebrew` or `Tether-AppStore`
and run it. Xcode builds the Rust core by itself, which takes a few minutes the first
time.

## Layout

| Path | Contents |
|---|---|
| `core/` | Rust library for devices and MTP, with no user interface |
| `ffi/` | The interface between the core and the Mac app |
| `tui/` | The `tether` command |
| `macos/` | The Mac app |
| `design/` | Prototypes of both apps, interface text and icon |
| `site/` | Website |
| `docs/` | [Architecture](docs/architecture.md) and [requirements](docs/requirements.md) |

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to build, test and send a change.
Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md). To report
a security problem, read [SECURITY.md](SECURITY.md) and do not open a public
issue.

## Licence

The code is licensed under the [Mozilla Public License 2.0](LICENSE).

The licence does not cover the name "Tether Commander" (or "Tether") or the icon.
If you distribute a fork, give it your own name and icon.
