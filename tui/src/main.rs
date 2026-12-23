// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `tether` command.

mod failure;
mod json;
mod ls;
mod phone_path;
mod text;

use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use tether_core::{Device, DeviceManager, DeviceStatus};

use failure::Failure;

/// Move files between Android and Mac over USB.
#[derive(Parser)]
#[command(name = "tether", version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List connected phones with their storages and free space
    Devices {
        #[command(flatten)]
        options: Options,
    },
    /// List a folder on a phone, newest first
    Ls {
        #[arg(
            value_name = "PHONE PATH",
            help = "Phone name or ID, a colon and the path, such as \"Pixel 9 Pro:/Download\". \
                    Add the storage when it isn't the internal one: \"b81c/SD card:/Movies\""
        )]
        path: String,
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Args)]
struct Options {
    /// Print one JSON object per line
    #[arg(long)]
    json: bool,
    /// Wait for the phone to be connected or unlocked
    #[arg(long)]
    wait: bool,
}

/// Where a command writes, and how it passes the time.
struct Terminal<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    /// Called before looking at the phones again.
    pause: &'a mut dyn FnMut(),
}

impl Terminal<'_> {
    /// Writes a result to the standard output.
    fn print(&mut self, text: &str) -> Result<(), Failure> {
        match self.out.write_all(text.as_bytes()) {
            // The reader has what it wanted, as in `tether devices | head -1`.
            Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(Failure::new(
                failure::FAILED,
                format!("could not write the list: {error}"),
            )),
            _ => Ok(()),
        }
    }

    /// Writes a message to the error output. There is nowhere left to report a
    /// failure to do so.
    fn note(&mut self, text: &str) {
        let _ = writeln!(self.err, "{text}");
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    ExitCode::from(run(
        cli.command,
        &mut Terminal {
            out: &mut io::stdout().lock(),
            err: &mut io::stderr(),
            pause: &mut || std::thread::sleep(Duration::from_secs(1)),
        },
    ))
}

/// Runs a command and returns its exit code.
fn run(command: Command, terminal: &mut Terminal) -> u8 {
    let manager = DeviceManager::new();
    let result = futures_executor::block_on(async {
        match command {
            Command::Devices { options } => list_devices(&manager, &options, terminal).await,
            Command::Ls { path, options } => ls::run(&manager, &path, &options, terminal).await,
        }
    });
    match result {
        Ok(()) => 0,
        Err(failure) => {
            terminal.note(&format!("error: {}", failure.message));
            failure.code
        }
    }
}

async fn list_devices(
    manager: &DeviceManager,
    options: &Options,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let devices = repeat_while(terminal, async || {
        let devices = manager.devices().await;
        let wait = options.wait && devices.as_ref().is_ok_and(|found| should_wait(found));
        if wait {
            // Keep locked phones open, because opening them again and again can
            // confuse them.
            for device in devices.iter().flatten() {
                if device.status == DeviceStatus::NotReady {
                    let _ = manager.open(&device.id).await;
                }
            }
        }
        (devices, wait)
    })
    .await
    .map_err(|error| Failure::from_core(&error, "the phone", None))?;
    for device in &devices {
        manager.close(&device.id).await;
    }
    if devices.is_empty() {
        return Err(Failure::no_phone());
    }

    if options.json {
        terminal.print(&devices.iter().map(json::device).collect::<String>())?;
    } else {
        terminal.print(&text::table(&device_rows(&devices)))?;
    }
    for device in &devices {
        if let Some(hint) = hint(device) {
            terminal.note(&hint);
        }
    }
    Ok(())
}

const WAITING: &str =
    "Waiting for a phone. Connect the cable, unlock the phone and choose File transfer.";

/// Tries something until it no longer asks to wait, with a pause in between.
/// Returns the last result.
async fn repeat_while<T>(
    terminal: &mut Terminal<'_>,
    mut attempt: impl AsyncFnMut() -> (T, bool),
) -> T {
    let mut has_waited = false;
    loop {
        let (result, wait) = attempt().await;
        if !wait {
            return result;
        }
        if !has_waited {
            terminal.note(WAITING);
            has_waited = true;
        }
        (terminal.pause)();
    }
}

fn should_wait(devices: &[Device]) -> bool {
    none_usable_yet(devices.iter().map(|device| &device.status))
}

/// Whether no phone can be used yet, but connecting or unlocking one would help.
fn none_usable_yet<'a>(statuses: impl IntoIterator<Item = &'a DeviceStatus>) -> bool {
    let mut is_empty = true;
    let mut can_unlock = false;
    for status in statuses {
        is_empty = false;
        match status {
            DeviceStatus::Ready { .. } => return false,
            DeviceStatus::NotReady => can_unlock = true,
            _ => {}
        }
    }
    is_empty || can_unlock
}

fn device_rows(devices: &[Device]) -> Vec<[String; 5]> {
    let mut rows = vec![["ID", "DEVICE", "STATUS", "STORAGE", "FREE"].map(String::from)];
    for device in devices {
        let row = |status: &str, storage: &str, free: String| {
            [
                device.id.short(),
                name(device.name.as_deref()),
                status.to_owned(),
                text::printable(storage),
                free,
            ]
        };
        match &device.status {
            DeviceStatus::Ready { storages } => {
                rows.extend(
                    storages
                        .iter()
                        .map(|storage| row("ready", &storage.name, text::size(storage.free))),
                );
            }
            DeviceStatus::NotReady => rows.push(row("not ready", "-", "-".into())),
            DeviceStatus::InUse => rows.push(row("in use", "-", "-".into())),
            _ => rows.push(row("unavailable", "-", "-".into())),
        }
    }
    rows
}

fn name(name: Option<&str>) -> String {
    name.map_or_else(|| "Unknown device".to_owned(), text::printable)
}

/// What to do about a phone that can't be used.
fn hint(device: &Device) -> Option<String> {
    let name = name(device.name.as_deref());
    match &device.status {
        DeviceStatus::Ready { .. } => None,
        DeviceStatus::NotReady => Some(format!("{name}: unlock it and choose File transfer.")),
        DeviceStatus::InUse => Some(format!(
            "{name}: another app is using it. Quit Tether for Mac, Photos or Image Capture, then try again."
        )),
        DeviceStatus::Unavailable { detail } => Some(format!(
            "{name}: could not open it ({}). Unplug it and plug it back in.",
            text::printable(detail)
        )),
        _ => Some(format!("{name}: it can't be used right now.")),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use mtp_rs::virtual_device::{
        VirtualDeviceConfig, VirtualStorageConfig, register_virtual_device,
        unregister_virtual_device,
    };

    use super::*;

    /// A virtual phone that is connected until this value is dropped. Tests share
    /// them, and real phones may be connected, so each test uses its own names.
    struct Phone(u64);

    impl Phone {
        fn connect(name: &str, serial: &str, storages: &[(&str, &Path)]) -> Self {
            Self::register(&config(name, serial, storages))
        }

        fn register(config: &VirtualDeviceConfig) -> Self {
            Self(register_virtual_device(config).location_id)
        }
    }

    fn config(name: &str, serial: &str, storages: &[(&str, &Path)]) -> VirtualDeviceConfig {
        VirtualDeviceConfig {
            model: name.into(),
            serial: serial.into(),
            storages: storages
                .iter()
                .map(|(name, folder)| VirtualStorageConfig {
                    description: (*name).into(),
                    capacity: 1_000_000,
                    backing_dir: folder.to_path_buf(),
                    read_only: false,
                })
                .collect(),
            watch_backing_dirs: false,
            ..Default::default()
        }
    }

    impl Drop for Phone {
        fn drop(&mut self) {
            unregister_virtual_device(self.0);
        }
    }

    fn tether_with(args: &[&str], pause: &mut dyn FnMut()) -> (u8, String, String) {
        let cli = Cli::try_parse_from([&["tether"], args].concat()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(
            cli.command,
            &mut Terminal {
                out: &mut out,
                err: &mut err,
                pause,
            },
        );
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (code, text(out), text(err))
    }

    fn tether(args: &[&str]) -> (u8, String, String) {
        tether_with(args, &mut || panic!("waited without --wait"))
    }

    fn file(path: &Path, size: u64, seconds: u64) {
        let file = std::fs::File::create(path).unwrap();
        file.set_len(size).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn ls_prints_the_newest_first_as_text_and_json() {
        let folder = tempfile::tempdir().unwrap();
        file(&folder.path().join("old\u{1b}.pdf"), 156_000, 1_000_000_000);
        file(&folder.path().join("new.zip"), 12, 1_100_000_000);
        let _phone = Phone::connect("Ls Phone", "ls-1", &[("Internal", folder.path())]);

        assert_eq!(
            tether(&["ls", "Ls Phone:/"]),
            (
                0,
                "Nov 09  2004    12B  new.zip\nSep 09  2001   156K  old␛.pdf\n".into(),
                String::new()
            )
        );
        assert_eq!(
            tether(&["ls", "--json", "Ls Phone:/"]).1,
            concat!(
                r#"{"name":"new.zip","type":"file","bytes":12,"modified":"2004-11-09T11:33:20"}"#,
                "\n",
                r#"{"name":"old\u001b.pdf","type":"file","bytes":156000,"modified":"2001-09-09T01:46:40"}"#,
                "\n"
            )
        );
    }

    #[test]
    fn ls_finds_other_storages_and_explains_missing_ones() {
        let internal = tempfile::tempdir().unwrap();
        let card = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(card.path().join("Movies/Holiday")).unwrap();
        let _phone = Phone::connect(
            "Card Phone",
            "card-1",
            &[("Internal", internal.path()), ("SD card", card.path())],
        );

        let (code, out, _) = tether(&["ls", "Card Phone/SD card:/Movies"]);
        assert_eq!(code, 0);
        assert!(out.ends_with("     -  Holiday/\n"), "{out}");

        let (code, out, err) = tether(&["ls", "Card Phone:/Movies"]);
        assert_eq!((code, out.as_str()), (1, ""));
        assert_eq!(err, "error: “/Movies” doesn't exist on Card Phone.\n");

        let (code, _, err) = tether(&["ls", "Card Phone/USB:/"]);
        assert_eq!(code, 1);
        assert!(err.contains("It has: Internal, SD card."), "{err}");
    }

    #[test]
    fn two_phones_with_the_same_name_need_the_id() {
        let folder = tempfile::tempdir().unwrap();
        let storages: &[(&str, &Path)] = &[("Internal", folder.path())];
        let _first = Phone::connect("Twin Phone", "twin-1", storages);
        let _second = Phone::connect("Twin Phone", "twin-2", storages);

        let (code, out, err) = tether(&["ls", "Twin Phone:/"]);
        assert_eq!((code, out.as_str()), (2, ""));
        assert!(err.contains("Use the ID"), "{err}");

        let (_, devices, _) = tether(&["devices"]);
        let row = devices.lines().find(|line| line.contains("Twin")).unwrap();
        let id = row.split(' ').next().unwrap();
        assert_eq!(tether(&["ls", &format!("{id}:/")]).0, 0);
    }

    #[test]
    fn devices_prints_json() {
        let folder = tempfile::tempdir().unwrap();
        let _phone = Phone::connect("Json Phone", "json-1", &[("Internal", folder.path())]);
        let (code, out, _) = tether(&["devices", "--json"]);
        assert_eq!(code, 0);
        let line = out.lines().find(|line| line.contains("Json Phone"));
        let (id, rest) = line.unwrap().split_at(r#"{"id":"0000""#.len());
        assert!(id.starts_with(r#"{"id":""#));
        assert_eq!(
            rest,
            r#","name":"Json Phone","status":"ready","storages":[{"name":"Internal","capacity":1000000,"free":1000000}]}"#
        );
    }

    #[test]
    fn a_missing_phone_is_an_error_unless_told_to_wait() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(tether(&["ls", "Late Phone:/"]).0, 3);

        let mut phone = None;
        let (code, _, err) = tether_with(&["ls", "--wait", "Late Phone:/"], &mut || {
            let storages: &[(&str, &Path)] = &[("Internal", folder.path())];
            phone = Some(Phone::connect("Late Phone", "late-1", storages));
        });
        assert_eq!((code, err), (0, format!("{WAITING}\n")));
    }

    #[test]
    fn a_text_that_is_no_phone_path_is_wrong_use() {
        let (code, _, err) = tether(&["ls", "--wait", "Download"]);
        assert_eq!(code, 2);
        assert!(err.contains("Pixel 9 Pro:/Download"), "{err}");
    }

    #[test]
    fn waiting_stops_once_a_phone_is_ready_or_cannot_become_ready() {
        let ready = DeviceStatus::Ready {
            storages: Vec::new(),
        };
        let (locked, in_use) = (DeviceStatus::NotReady, DeviceStatus::InUse);
        assert!(none_usable_yet([]));
        assert!(none_usable_yet([&locked]));
        assert!(none_usable_yet([&in_use, &locked]));
        assert!(!none_usable_yet([&in_use]));
        assert!(!none_usable_yet([&locked, &ready]));
    }

    #[test]
    fn waiting_continues_until_the_phone_is_unlocked() {
        let mut answers = [failure::NOT_READY, failure::NOT_READY, failure::IN_USE].into_iter();
        let (mut out, mut err, mut pauses) = (Vec::new(), Vec::new(), 0);
        let last = futures_executor::block_on(repeat_while(
            &mut Terminal {
                out: &mut out,
                err: &mut err,
                pause: &mut || pauses += 1,
            },
            async || {
                let failure = Failure::new(answers.next().unwrap(), "");
                let wait = failure.can_wait();
                (failure.code, wait)
            },
        ));
        assert_eq!((last, pauses), (failure::IN_USE, 2));
        assert_eq!(String::from_utf8(err).unwrap(), format!("{WAITING}\n"));
    }

    #[test]
    fn ls_fails_if_the_list_is_incomplete() {
        let folder = tempfile::tempdir().unwrap();
        file(&folder.path().join("good"), 1, 0);
        file(&folder.path().join("bad"), 1, 0);
        let mut config = config("Partial Phone", "partial-1", &[("Internal", folder.path())]);
        config.undescribable_objects = vec!["bad".into()];
        let _phone = Phone::register(&config);

        let (code, out, err) = tether(&["ls", "Partial Phone:/"]);
        assert_eq!(code, 1);
        assert!(
            out.ends_with("  good\n") && out.lines().count() == 1,
            "{out}"
        );
        assert!(err.contains("could not describe 1 more"), "{err}");
    }
}
