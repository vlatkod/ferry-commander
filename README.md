# Tether Commander

Tether moves files between a Mac and Android devices over USB, using MTP (Media
Transfer Protocol). The plan is a native Mac app and a terminal app, both built
on one Rust core.

**Tether is in development. There is nothing to download yet**, and it cannot
copy files yet.

## What works today

Two commands, described in [docs/cli.md](docs/cli.md). You have to build them
yourself.

- `tether devices` lists the connected phones with their storages and free space.
- `tether ls "Pixel 9 Pro:/Download"` lists a folder on a phone.

The tests use a virtual phone. How real phones behave is still to be measured
with the [hardware tests](docs/requirements.md#hardware-tests). If you try it
with your phone, please
[send a device report](https://github.com/vlatkod/tether-commander/issues/new?template=device-report.yml),
whether it worked or not.

Everything else described in [docs/requirements.md](docs/requirements.md) is a
goal for version 1.0. That includes the Mac app, which is so far only a
prototype: open `design/index.html` in a browser.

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

## Layout

| Path | Contents |
|---|---|
| `core/` | Rust library for devices and MTP, with no user interface |
| `tui/` | The `tether` command |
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
