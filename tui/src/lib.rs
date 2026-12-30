// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `freight` command. `main.rs` only calls [`main`].

mod ask;
mod copy;
mod failure;
#[cfg(test)]
mod generated;
mod import;
mod interrupt;
mod json;
mod ls;
mod pair;
mod phone;
mod phone_path;
mod progress;
mod pull;
mod push;
mod reason;
mod report;
mod same_phone;
mod screen;
mod text;
mod wait;
mod wifi;

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum, ValueHint};
use ferry_core::{ConnectedBy, Device, DeviceManager, DeviceStatus, Progress, Shares};

use failure::Failure;
use interrupt::Interrupt;
use wait::{Meant, Phones};
use wifi::Wifi;

pub use wifi::Announce;

/// Move files between Android and Mac, over USB or Wi-Fi.
///
/// Without a command, freight opens a full-screen interface. The commands do the same for
/// scripts and for screen readers.
#[derive(Parser)]
#[command(name = "freight", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

const NO_SCREEN: &str = "The full-screen interface needs a terminal. Here, name a command.";

const PHONE_PATHS: &str = "\
A phone path is the phone's name or ID, a colon and the full path: \"Pixel 9 Pro:/Download\".
For another storage than the internal one, add its name: \"b81c/SD card:/Movies\".
`freight devices` shows the names and IDs.";

const PULL_HELP: &str = "\
Examples:
  freight pull \"Pixel 9 Pro:/DCIM/Camera\" ~/Pictures
      Copies the folder Camera with everything in it to ~/Pictures/Camera
  freight pull \"4f2a:/Download/a.pdf\" \"4f2a:/Download/b.pdf\" .
      Copies two files to the current folder
  freight pull --dry-run \"4f2a:/DCIM\" ~/Pictures
      Only says what would happen

Only copies: nothing is ever deleted or changed on the phone. Files get their names once
they are complete. After an interruption, run the same command again.

Exit codes:
    0  Everything was copied or skipped
    1  Something was not copied
    2  Wrong command or option
    3  No phone found, or it was disconnected
    4  Phone locked or not ready
    5  Phone in use by another app
  130  Stopped with Control-C";

const PUSH_HELP: &str = "\
Examples:
  freight push ~/Music/Album \"Pixel 9 Pro:/Music\"
      Copies the folder Album with everything in it to /Music/Album on the phone
  freight push *.jpg \"4f2a:/Pictures\"
      Copies all these photos
  freight push -- -draft.txt \"4f2a:/Download\"
      After --, a name can begin with -

Only copies: nothing is ever deleted or changed on the Mac. Files get their names once
they are complete. Links inside of folders are left out. After an interruption, run the
same command again.

Exit codes:
    0  Everything was copied or skipped
    1  Something was not copied
    2  Wrong command or option
    3  No phone found, or it was disconnected
    4  Phone locked or not ready
    5  Phone in use by another app
  130  Stopped with Control-C";

const IMPORT_HELP: &str = "\
Examples:
  freight import --to ~/Pictures/Phone --by-day
      Copies the new photos and videos, into a folder for each day
  freight import --to ~/Pictures/Phone --dry-run
      Only says what would be copied
  freight import --to ~/Pictures/Phone --phone \"Pixel 9 Pro\"
      Takes them from this phone, if several are connected

Copies what is in the camera folder (DCIM) of the connected phone and wasn't imported
before. With more than one phone connected, name one with --phone. Nothing is ever
deleted or changed on the phone, and no file on the Mac is replaced: if a name is taken,
the copy gets a number.

A phone over Wi-Fi looks like another one than the same phone with a cable. If photos were
imported from such a phone with a cable, freight asks whether it is the same, and remembers
the answer. A script has to add --same-phone.

The terminal app and the Homebrew version of Freight Commander for Mac share one import
history, so a photo isn't offered twice. The App Store version keeps its own.

Exit codes:
    0  Everything new was imported, or there was nothing new
    1  Something was not imported, or the import history can't be used
    2  Wrong command or option, or it isn't clear which phone is meant
    3  No phone found, or it was disconnected
    4  Phone locked or not ready
    5  Phone in use by another app
  130  Stopped with Control-C";

const PAIR_HELP: &str = "\
Shows a code. Scan it with Freight Commander on the phone, then compare the six digits on
both screens. This is needed once for each phone. After that, open Freight Commander on
the phone and choose this Mac, and use the other commands as with a cable.

Both devices have to be in the same network. The connection is encrypted, and nobody else
can use the code. To remove a phone, run freight without a command and press w. Freight
Commander for Mac has a list of its own.

Exit codes:
    0  The phone was added
    1  This Mac can't listen, or can't save the phone
    2  Wrong option, or no terminal
    5  Another freight is using Wi-Fi
    6  The phone wasn't added
  130  Stopped with Control-C";

#[derive(Subcommand)]
enum Command {
    /// List connected phones with their storages and free space
    Devices {
        #[command(flatten)]
        options: Options,
    },
    /// List a folder on a phone, newest first
    #[command(after_help = PHONE_PATHS)]
    Ls {
        /// The folder on the phone
        #[arg(value_name = "PHONE PATH", value_hint = ValueHint::Other)]
        path: String,
        #[command(flatten)]
        options: Options,
    },
    /// Copy files and folders from a phone to the Mac
    #[command(after_help = format!("{PHONE_PATHS}\n\n{PULL_HELP}"))]
    Pull {
        /// Files and folders on the phone
        #[arg(value_name = "PHONE PATH", required = true, value_hint = ValueHint::Other)]
        sources: Vec<String>,
        /// The folder on the Mac to copy them into. It must exist
        #[arg(value_name = "MAC FOLDER", value_hint = ValueHint::DirPath)]
        target: PathBuf,
        #[command(flatten)]
        options: CopyOptions,
    },
    /// Copy files and folders from the Mac to a phone
    #[command(after_help = format!("{PHONE_PATHS}\n\n{PUSH_HELP}"))]
    Push {
        /// Files and folders on the Mac
        #[arg(value_name = "MAC FILE", required = true)]
        sources: Vec<PathBuf>,
        /// The folder on the phone to copy them into. It must exist
        #[arg(value_name = "PHONE PATH", value_hint = ValueHint::Other)]
        target: String,
        #[command(flatten)]
        options: CopyOptions,
    },
    /// Copy photos and videos that haven't been imported yet
    #[command(after_help = IMPORT_HELP)]
    Import {
        #[command(flatten)]
        options: ImportOptions,
    },
    /// Add a phone over Wi-Fi
    #[command(after_help = PAIR_HELP)]
    Pair {
        /// Show an address to type instead of a code to scan
        #[arg(long)]
        address: bool,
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

#[derive(Args)]
struct CopyOptions {
    /// What to do with a file whose name is taken at the target
    #[arg(long, value_enum, value_name = "CHOICE", default_value_t = OnTaken::Skip)]
    on_conflict: OnTaken,
    /// Only say what would happen, and change nothing
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    common: Options,
}

#[derive(Args)]
struct ImportOptions {
    /// The folder on the Mac to copy them into. It must exist
    #[arg(long, value_name = "MAC FOLDER", value_hint = ValueHint::DirPath)]
    to: PathBuf,
    /// The phone to import from, by its name or ID. Needed if several are connected
    #[arg(long, value_name = "NAME OR ID", value_hint = ValueHint::Other)]
    phone: Option<String>,
    /// Make one folder per day
    #[arg(long)]
    by_day: bool,
    /// Whether this phone over Wi-Fi is the one that you used with a cable: yes, no, or its ID.
    /// The answer is remembered
    #[arg(long, value_name = "ANSWER", conflicts_with = "dry_run", value_hint = ValueHint::Other)]
    same_phone: Option<same_phone::Choice>,
    /// Only say what would be copied, and change nothing
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    common: Options,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum OnTaken {
    /// Leave the file out
    Skip,
    /// Replace the old file once the new one is complete. The old one is gone then
    Replace,
    /// Keep the old file, and give the copy a number
    KeepBoth,
}

/// Where a command writes, and how it is stopped.
struct Terminal<'a> {
    out: &'a mut dyn Write,
    err: &'a mut (dyn Write + Send),
    interrupt: Interrupt,
    /// The error output is a real terminal.
    shows_progress: bool,
    /// Whoever can answer a question. Nobody, if a script has started this.
    person: Option<Box<dyn ask::Person>>,
    /// For tests. Hears about the progress even if it isn't shown.
    on_progress: &'a mut (dyn FnMut(Progress) + Send),
}

impl Terminal<'_> {
    /// Writes a result to the standard output.
    fn print(&mut self, text: &str) -> Result<(), Failure> {
        match self
            .out
            .write_all(text.as_bytes())
            .and_then(|()| self.out.flush())
        {
            // The reader has what it wanted, as in `freight devices | head -1`.
            Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(Failure::new(
                failure::FAILED,
                format!("could not write the results: {error}"),
            )),
            _ => Ok(()),
        }
    }

    /// Writes a question, which the answer follows in the same line.
    fn ask(&mut self, text: &str) {
        let _ = write!(self.err, "{text}");
        let _ = self.err.flush();
    }

    /// Writes a message to the error output. There is nowhere left to report a
    /// failure to do so.
    fn note(&mut self, text: &str) {
        let _ = writeln!(self.err, "{text}");
    }
}

/// What to say to somebody who uses the name of the command until 1.0.0. Homebrew still
/// installs it as a link. It goes to the error output, so it doesn't disturb scripts.
fn old_name(program: Option<&OsStr>) -> Option<&'static str> {
    (Path::new(program?).file_name()? == "ferry").then_some(
        "`ferry` is now called `freight`. The old name will stop working in a later version.",
    )
}

/// Runs the command that the program was started with.
pub fn main() -> ExitCode {
    if let Some(notice) = old_name(std::env::args_os().next().as_deref()) {
        eprintln!("{notice}");
    }
    let support = application_support();
    let mut hooks = Hooks {
        on_progress: &mut |_| {},
        on_key: &mut |_| {},
        trash: None,
        announce: None,
    };
    main_with(DeviceManager::new(), support.as_deref(), &mut hooks)
}

/// The folder "Application Support" of the user, which Freight Commander for Mac uses too.
fn application_support() -> Option<PathBuf> {
    let home = std::env::home_dir().filter(|home| home.is_absolute());
    home.map(|home| home.join("Library/Application Support"))
}

/// What tests want to hear about.
#[doc(hidden)]
pub struct Hooks<'a> {
    /// The progress of a copy with a command.
    pub on_progress: &'a mut (dyn FnMut(Progress) + Send),
    /// A character that was typed in the full-screen interface.
    pub on_key: &'a mut dyn FnMut(char),
    /// Takes the place of the Trash, because tests must never use the real one.
    pub trash: Option<fn(&Path) -> io::Result<()>>,
    /// Hears what would be announced in the network, because tests must never do that.
    pub announce: Option<Announce>,
}

/// For tests: the whole program, with other phones, and another place for the import history
/// and the transfers.
#[doc(hidden)]
pub fn main_with(
    manager: DeviceManager,
    application_support: Option<&Path>,
    hooks: &mut Hooks,
) -> ExitCode {
    let mut err = io::stderr();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return wrong_use(&error),
    };
    let announce = hooks.announce.take();
    let wifi = Wifi::new(
        application_support,
        announce.unwrap_or_else(wifi::announce_for_real),
    );
    let manager = wifi.join(manager);
    let Some(command) = cli.command else {
        if screen::is_possible() {
            return screen::run(manager, wifi, application_support, hooks);
        }
        let help = Cli::command().render_help();
        let _ = write!(err, "{help}\n{NO_SCREEN}\n");
        return ExitCode::from(failure::WRONG_USE);
    };
    let interrupt = Interrupt::default();
    // Without it, Control-C still ends the program, only less gently.
    let _ = interrupt.listen();
    let is_dumb = std::env::var_os("TERM").is_none_or(|term| term == "dumb");
    let person = ask::Keyboard::new().filter(|_| !is_dumb);
    let phones = Phones {
        manager: Arc::new(manager),
        wifi: RefCell::new(wifi),
    };
    ExitCode::from(run(
        &phones,
        application_support,
        command,
        &mut Terminal {
            out: &mut io::stdout().lock(),
            shows_progress: err.is_terminal() && !is_dumb,
            err: &mut err,
            interrupt,
            person: person.map(|person| Box::new(person) as Box<dyn ask::Person>),
            on_progress: hooks.on_progress,
        },
    ))
}

/// Prints the help, or what is wrong with the arguments.
fn wrong_use(error: &clap::Error) -> ExitCode {
    // It repeats arguments, which can be names from a phone.
    let text = text::printable_lines(&error.render().to_string());
    if error.use_stderr() {
        let _ = write!(io::stderr(), "{text}");
        ExitCode::from(failure::WRONG_USE)
    } else {
        let _ = write!(io::stdout(), "{text}");
        ExitCode::SUCCESS
    }
}

/// Runs a command and returns its exit code.
fn run(phones: &Phones, support: Option<&Path>, command: Command, terminal: &mut Terminal) -> u8 {
    phones
        .wifi
        .borrow()
        .follow_answers(&phones.manager, support);
    let result = futures_executor::block_on(async {
        match command {
            Command::Devices { options } => list_devices(phones, &options, terminal).await,
            Command::Ls { path, options } => ls::run(phones, &path, &options, terminal).await,
            Command::Pull {
                sources,
                target,
                options,
            } => pull::run(phones, &sources, &target, &options, terminal).await,
            Command::Push {
                sources,
                target,
                options,
            } => push::run(phones, &sources, &target, &options, terminal).await,
            Command::Import { options } => import::run(phones, support, &options, terminal).await,
            Command::Pair { address } => {
                let size = crossterm::terminal::size().ok();
                pair::run(&mut phones.wifi.borrow_mut(), address, size, terminal)
            }
        }
    });
    match result {
        Ok(()) => 0,
        Err(failure) => {
            let start = if failure.code == failure::STOPPED {
                ""
            } else {
                "error: "
            };
            terminal.note(&format!("{start}{}", failure.message));
            failure.code
        }
    }
}

async fn list_devices(
    phones: &Phones,
    options: &Options,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let devices = wait::repeat(phones, Meant::All, options.wait, terminal, async || {
        let devices = phones.manager.devices().await;
        let devices = devices.map_err(|error| Failure::from_core(&error, "the phone", None))?;
        let statuses = devices.iter().map(|device| &device.status);
        if devices.is_empty() || (options.wait && wait::none_usable_yet(statuses)) {
            return Err(Failure::no_phone());
        }
        Ok(devices)
    });
    let mut devices = devices.await?;
    if phones.wifi.borrow().is_busy() {
        let away = devices
            .iter_mut()
            .filter(|device| device.connected_by.is_none());
        away.for_each(|device| device.status = DeviceStatus::InUse);
    }
    for device in &devices {
        phones.manager.close(&device.id).await;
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
    if devices.iter().all(|device| device.connected_by.is_none()) {
        return Err(Failure::new(failure::NO_PHONE, "no phone is connected."));
    }
    Ok(())
}

fn device_rows(devices: &[Device]) -> Vec<[String; 6]> {
    let mut rows =
        vec![["ID", "DEVICE", "STATUS", "STORAGE", "FREE", "CONNECTION"].map(String::from)];
    for device in devices {
        let row = |status: &str, storage: &str, free: String| {
            [
                device.id.short(),
                name(device.name.as_deref()),
                status.to_owned(),
                text::printable(storage),
                free,
                match device.connected_by {
                    Some(ConnectedBy::Cable) => "usb".into(),
                    Some(ConnectedBy::Wifi) => "wifi".into(),
                    None => "-".into(),
                },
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
            DeviceStatus::Away => rows.push(row("away", "-", "-".into())),
            DeviceStatus::Reconnecting => rows.push(row("reconnecting", "-", "-".into())),
            DeviceStatus::NotPaired => rows.push(row("not paired", "-", "-".into())),
            DeviceStatus::NetworkBlocked => rows.push(row("blocked", "-", "-".into())),
            DeviceStatus::NotAllowed => rows.push(row("not allowed", "-", "-".into())),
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
        DeviceStatus::Ready { storages } => {
            let what = match storages.iter().map(|storage| storage.shares).max()? {
                Shares::AllFiles => return None,
                Shares::Photos => "only its photos and videos",
                Shares::ChosenPhotos => "only some chosen photos and videos",
            };
            Some(format!(
                "{name}: it shares {what}, and nothing on it can be changed."
            ))
        }
        DeviceStatus::NotReady => Some(format!("{name}: unlock it and choose File transfer.")),
        DeviceStatus::InUse if device.connected_by.is_none() => Some(format!(
            "{name}: another freight is using Wi-Fi. Wait until it is done, or quit it."
        )),
        DeviceStatus::InUse => Some(format!(
            "{name}: another app is using it. Quit Freight Commander for Mac, Photos or Image Capture, then try again."
        )),
        DeviceStatus::Away => Some(format!(
            "{name}: open Freight Commander on it and connect, or use a cable."
        )),
        DeviceStatus::Reconnecting => {
            Some(format!("{name}: the connection was lost. Wait a moment."))
        }
        DeviceStatus::NotPaired => Some(format!(
            "{name}: it doesn't know this Mac any more. Run `freight pair` to add it again."
        )),
        DeviceStatus::NetworkBlocked => Some(format!(
            "{name}: this network keeps devices apart. Use a cable or another network."
        )),
        DeviceStatus::NotAllowed => Some(format!(
            "{name}: Freight Commander on the phone may not use any files. Allow it there."
        )),
        DeviceStatus::Unavailable { detail } => Some(format!(
            "{name}: could not open it ({}). Unplug it and plug it back in.",
            text::printable(detail)
        )),
        _ => Some(format!("{name}: it can't be used right now.")),
    }
}

#[cfg(test)]
#[path = "../../core/tests/network/mod.rs"]
mod network;

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use ferry_core::{Error, register_virtual_device, unregister_virtual_device};
    use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig};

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

    /// Calls something as soon as a certain text is written.
    struct Watched<'a> {
        text: Vec<u8>,
        on_waiting: Option<&'a mut (dyn FnMut(&Interrupt) + Send)>,
        interrupt: Interrupt,
    }

    impl Write for Watched<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.text.extend_from_slice(bytes);
            if self
                .text
                .ends_with(format!("{}\n", wait::WAITING).as_bytes())
                && let Some(on_waiting) = self.on_waiting.take()
            {
                on_waiting(&self.interrupt);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Returns the exit code, the output and the error output.
    fn ferry_with(
        manager: DeviceManager,
        args: &[&str],
        on_waiting: &mut (dyn FnMut(&Interrupt) + Send),
    ) -> (u8, String, String) {
        // Never the history of whoever runs the tests.
        let support = tempfile::tempdir().unwrap();
        let phones = phones(manager, support.path());
        ferry_for(&phones, support.path(), args, on_waiting)
    }

    fn phones(manager: DeviceManager, support: &Path) -> Phones {
        Phones {
            manager: Arc::new(manager),
            wifi: RefCell::new(Wifi::new(Some(support), Arc::new(|_| {}))),
        }
    }

    fn ferry_for(
        phones: &Phones,
        support: &Path,
        args: &[&str],
        on_waiting: &mut (dyn FnMut(&Interrupt) + Send),
    ) -> (u8, String, String) {
        let cli = Cli::try_parse_from([&["freight"], args].concat()).unwrap();
        let interrupt = Interrupt::default();
        let mut out = Vec::new();
        let mut err = Watched {
            text: Vec::new(),
            on_waiting: Some(on_waiting),
            interrupt: interrupt.clone(),
        };
        let code = run(
            phones,
            Some(support),
            cli.command.unwrap(),
            &mut Terminal {
                out: &mut out,
                err: &mut err,
                interrupt,
                shows_progress: false,
                person: None,
                on_progress: &mut |_| {},
            },
        );
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (code, text(out), text(err.text))
    }

    #[test]
    fn tells_who_uses_the_old_name() {
        for old in ["ferry", "/opt/homebrew/bin/ferry"] {
            assert!(
                old_name(Some(OsStr::new(old)))
                    .unwrap()
                    .contains("`freight`")
            );
        }
        for new in ["freight", "/tmp/ferry/freight", ""] {
            assert_eq!(old_name(Some(OsStr::new(new))), None);
        }
        assert_eq!(old_name(None), None);
    }

    fn ferry(args: &[&str]) -> (u8, String, String) {
        ferry_with(DeviceManager::for_virtual_phones(), args, &mut |_| {
            panic!("waited without --wait")
        })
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
            ferry(&["ls", "Ls Phone:/"]),
            (
                0,
                "Nov 09  2004    12B  new.zip\nSep 09  2001   156K  old␛.pdf\n".into(),
                String::new()
            )
        );
        assert_eq!(
            ferry(&["ls", "--json", "Ls Phone:/"]).1,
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

        let (code, out, _) = ferry(&["ls", "Card Phone/SD card:/Movies"]);
        assert_eq!(code, 0);
        assert!(out.ends_with("     -  Holiday/\n"), "{out}");

        let (code, out, err) = ferry(&["ls", "Card Phone:/Movies"]);
        assert_eq!((code, out.as_str()), (1, ""));
        assert_eq!(err, "error: “/Movies” doesn't exist on Card Phone.\n");

        let (code, _, err) = ferry(&["ls", "Card Phone/USB:/"]);
        assert_eq!(code, 1);
        assert!(err.contains("It has: Internal, SD card."), "{err}");
    }

    #[test]
    fn two_phones_with_the_same_name_need_the_id() {
        let folder = tempfile::tempdir().unwrap();
        let storages: &[(&str, &Path)] = &[("Internal", folder.path())];
        let _first = Phone::connect("Twin Phone", "twin-1", storages);
        let _second = Phone::connect("Twin Phone", "twin-2", storages);

        let (code, out, err) = ferry(&["ls", "Twin Phone:/"]);
        assert_eq!((code, out.as_str()), (2, ""));
        assert!(err.contains("Use the ID"), "{err}");

        let (_, devices, _) = ferry(&["devices"]);
        let row = devices.lines().find(|line| line.contains("Twin")).unwrap();
        let id = row.split(' ').next().unwrap();
        assert_eq!(ferry(&["ls", &format!("{id}:/")]).0, 0);
    }

    #[test]
    fn devices_prints_json() {
        let folder = tempfile::tempdir().unwrap();
        let _phone = Phone::connect("Json Phone", "json-1", &[("Internal", folder.path())]);
        let (code, out, _) = ferry(&["devices", "--json"]);
        assert_eq!(code, 0);
        let line = out.lines().find(|line| line.contains("Json Phone"));
        let (id, rest) = line.unwrap().split_at(r#"{"id":"0000""#.len());
        assert!(id.starts_with(r#"{"id":""#));
        assert_eq!(
            rest,
            r#","name":"Json Phone","status":"ready","connection":"usb","access":"all","storages":[{"name":"Internal","capacity":1000000,"free":1000000,"shares":"all_files"}]}"#
        );
    }

    #[test]
    fn ls_shows_a_folder_over_an_encrypted_connection() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("Trip")).unwrap();
        file(&folder.path().join("Trip/new.zip"), 12, 1_100_000_000);
        let phone = network::WifiPhone::new(1, folder.path());
        let phones = ferry_core::WifiPhones::new([phone.paired("Over Wi-Fi")]);
        let connected = phone.connect(&phones);
        let ls = || {
            let manager = DeviceManager::for_virtual_phones().with_wifi(phones.clone());
            ferry_with(manager, &["ls", "--json", "Over Wi-Fi:/Trip"], &mut |_| {
                panic!("waited without --wait")
            })
        };
        // The connection is still there after the first command.
        for _ in 0..2 {
            let (code, out, err) = ls();
            assert_eq!((code, err.as_str()), (0, ""));
            assert!(out.starts_with(r#"{"name":"new.zip","type":"file","bytes":12,"#));
        }
        connected.cut();
        assert_ne!(ls().0, 0);
    }

    #[test]
    fn a_missing_phone_is_an_error_unless_told_to_wait() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(ferry(&["ls", "Late Phone:/"]).0, 3);

        let mac = tempfile::tempdir().unwrap();
        let mac = mac.path().to_str().unwrap();
        // `import` names the phone here, because other tests have phones too.
        // `tests/program.rs` waits without a name.
        for args in [
            &["ls", "--wait", "Late Phone:/"][..],
            &["pull", "--wait", "Late Phone:/", mac],
            &["import", "--wait", "--phone", "Late Phone", "--to", mac],
        ] {
            let mut phone = None;
            let (code, _, err) = ferry_with(DeviceManager::for_virtual_phones(), args, &mut |_| {
                let storages: &[(&str, &Path)] = &[("Internal", folder.path())];
                phone = Some(Phone::connect("Late Phone", "late-1", storages));
            });
            assert_eq!(code, 0, "{err}");
            assert!(err.starts_with(&format!("{}\n", wait::WAITING)), "{err}");
        }
    }

    #[test]
    fn a_phone_that_cannot_be_used_has_its_own_exit_codes() {
        for (error, code, help) in [
            (Error::NotReady, 4, "Unlock it"),
            (Error::InUse, 5, "Quit Freight Commander for Mac"),
        ] {
            for args in [
                vec!["ls", "Pixel:/"],
                vec!["pull", "Pixel:/", "/"],
                vec!["push", "/etc/hosts", "Pixel:/"],
                vec!["pull", "--dry-run", "Pixel:/", "/"],
                vec!["import", "--to", "/"],
                vec!["import", "--to", "/", "--dry-run"],
                vec!["import", "--to", "/", "--phone", "Pixel"],
            ] {
                let phone = DeviceManager::stand_in("Pixel", error.clone());
                let (found, out, err) = ferry_with(phone, &args, &mut |_| panic!("waited"));
                assert_eq!((found, out.as_str()), (code, ""), "{err}");
                assert!(err.contains(help), "{err}");
            }
        }
    }

    #[test]
    fn only_a_locked_phone_is_waited_for() {
        let args = ["pull", "--wait", "Pixel:/", "/"];
        let phone = DeviceManager::stand_in("Pixel", Error::InUse);
        assert_eq!(ferry_with(phone, &args, &mut |_| panic!("waited")).0, 5);

        let phone = DeviceManager::stand_in("Pixel", Error::NotReady);
        let mut press = |interrupt: &Interrupt| {
            interrupt.press();
        };
        assert_eq!(ferry_with(phone, &args, &mut press).0, 130);

        for args in [
            &["import", "--wait", "--to", "/"][..],
            &["import", "--wait", "--to", "/", "--phone", "Pixel"],
        ] {
            let phone = DeviceManager::stand_in("Pixel", Error::NotReady);
            let mut press = |interrupt: &Interrupt| {
                interrupt.press();
            };
            assert_eq!(ferry_with(phone, args, &mut press).0, 130);
        }
    }

    #[test]
    fn control_c_ends_the_waiting() {
        let (code, out, err) = ferry_with(
            DeviceManager::for_virtual_phones(),
            &["ls", "--wait", "Never:/"],
            &mut |interrupt| {
                // Only once the program waits.
                let interrupt = interrupt.clone();
                std::thread::spawn(move || interrupt.press());
            },
        );
        assert_eq!((code, out.as_str()), (130, ""));
        assert_eq!(err, format!("{}\nStopped.\n", wait::WAITING));
    }

    #[test]
    fn the_help_can_be_shown() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_text_that_is_no_phone_path_is_wrong_use() {
        let (code, _, err) = ferry(&["ls", "--wait", "Download"]);
        assert_eq!(code, 2);
        assert!(err.contains("Pixel 9 Pro:/Download"), "{err}");
    }

    #[test]
    fn ls_fails_if_the_list_is_incomplete() {
        let folder = tempfile::tempdir().unwrap();
        file(&folder.path().join("good"), 1, 0);
        file(&folder.path().join("bad"), 1, 0);
        let mut config = config("Partial Phone", "partial-1", &[("Internal", folder.path())]);
        config.undescribable_objects = vec!["bad".into()];
        let _phone = Phone::register(&config);

        let (code, out, err) = ferry(&["ls", "Partial Phone:/"]);
        assert_eq!(code, 1);
        assert!(
            out.ends_with("  good\n") && out.lines().count() == 1,
            "{out}"
        );
        assert!(err.contains("could not describe 1 more"), "{err}");
    }
}
