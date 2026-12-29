// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Finds out who uses a phone, and takes it back from macOS (TUI-4), by the same rules as
//! "Fix Connection" in the Mac app: only `ptpcamerad` is ever stopped, only after a key was
//! pressed for that, and never while Photos or Image Capture is open.
//!
//! The Mac app asks macOS directly. That needs unsafe code, which this program doesn't have,
//! so it reads what `ioreg` and `ps` print. The name of a phone is in that text and can be
//! anything. So the text only leads to a process number, and `ps` decides what that is.
//!
//! Not verified with a real phone: see "Fix Connection" in `docs/architecture.md`.

use std::process::Command;
use std::thread;
use std::time::Duration;

use rustix::process::{Pid, Signal, getpid, getuid, kill_process};

use crate::text::printable;

const SERVICE: &str = "/usr/libexec/ptpcamerad";

/// The macOS service for cameras.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Service(Pid);

#[cfg(test)]
impl Service {
    pub fn stand_in(number: i32) -> Self {
        Self(Pid::from_raw(number).unwrap())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    Service(Service),
    /// Its name, to show.
    App(String),
    /// This program in another window.
    Ferry,
    Unknown,
}

/// Who uses a phone at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub holder: Holder,
    /// Open apps that may be importing through the service.
    pub importers: Vec<String>,
}

/// A line of `ps`.
struct Process<'a> {
    id: i32,
    user: u32,
    path: &'a str,
}

/// Only looks. `location` is where the phone is plugged in.
pub fn look(location: u64) -> Use {
    let devices = output(
        "/usr/sbin/ioreg",
        &["-r", "-c", "IOUSBHostDevice", "-l", "-w0"],
    );
    let processes = output("/bin/ps", &["-axo", "pid=,uid=,comm="]);
    usage(&devices, location, &processes, getuid().as_raw())
}

fn output(program: &str, args: &[&str]) -> String {
    let output = Command::new(program).args(args).output();
    output.map_or_else(
        |_| String::new(),
        |output| String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// Asks the service to end, never by force. `false` if it isn't there or something else by now.
fn stop(service: Service) -> bool {
    let processes = output("/bin/ps", &["-axo", "pid=,uid=,comm="]);
    let is_still = parse_processes(&processes).any(|process| {
        process.id == service.0.as_raw_nonzero().get() && is_service(&process, getuid().as_raw())
    });
    is_still && kill_process(service.0, Signal::TERM).is_ok()
}

/// Stops the service, and lets `connect` try to open the phone. macOS may start the service
/// again, so there are three tries. `connect` returns whether to stop trying.
pub fn release(location: u64, connect: &mut dyn FnMut() -> bool) -> bool {
    release_with(
        &mut || look(location),
        &mut |service| stop(service),
        connect,
    )
}

fn release_with(
    look: &mut dyn FnMut() -> Use,
    stop: &mut dyn FnMut(Service) -> bool,
    connect: &mut dyn FnMut() -> bool,
) -> bool {
    for _ in 0..3 {
        // Photos may have been opened since the user has seen who has the phone.
        if let Some(service) = look().releasable() {
            stop(service);
            // It may have something to finish.
            for _ in 0..20 {
                if look().holder != Holder::Service(service) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        if connect() {
            return true;
        }
    }
    false
}

fn usage(devices: &str, location: u64, processes: &str, user: u32) -> Use {
    let processes: Vec<_> = parse_processes(processes).collect();
    let holder = owner(devices, location)
        .and_then(|id| processes.iter().find(|process| process.id == id))
        .map_or(Holder::Unknown, |process| holder(process, user));
    let importers = [
        ("Photos", "/Photos.app/Contents/MacOS/Photos"),
        (
            "Image Capture",
            "/Image Capture.app/Contents/MacOS/Image Capture",
        ),
    ];
    let is_open = |end: &str| processes.iter().any(|process| process.path.ends_with(end));
    Use {
        holder,
        importers: (importers.iter())
            .filter(|(_, end)| is_open(end))
            .map(|(name, _)| (*name).to_owned())
            .collect(),
    }
}

fn parse_processes(text: &str) -> impl Iterator<Item = Process<'_>> {
    text.lines().filter_map(|line| {
        let (id, rest) = line.trim_start().split_once(char::is_whitespace)?;
        let (user, path) = rest.trim_start().split_once(char::is_whitespace)?;
        Some(Process {
            id: id.parse().ok()?,
            user: user.parse().ok()?,
            path: path.trim(),
        })
    })
}

/// Nobody can put another program at this path, because it belongs to the protected part of
/// macOS.
fn is_service(process: &Process, user: u32) -> bool {
    process.path == SERVICE && process.user == user
}

fn holder(process: &Process, user: u32) -> Holder {
    if is_service(process, user)
        && let Some(id) = Pid::from_raw(process.id)
    {
        return Holder::Service(Service(id));
    }
    // Until 1.0.0 it was called ferry, and that can still be running.
    if matches!(process.path.rsplit('/').next(), Some("freight" | "ferry")) {
        let is_this = Pid::from_raw(process.id) == Some(getpid());
        return if is_this {
            Holder::Unknown
        } else {
            Holder::Ferry
        };
    }
    // Only an app that is a program of its own can be quit by the user.
    match process.path.split_once(".app/Contents/MacOS/") {
        Some((app, program)) if !program.contains('/') && !app.contains(".app/") => {
            let name = app.rsplit('/').next().unwrap_or(app);
            Holder::App(match name {
                "Freight Commander" => "Freight Commander for Mac".into(),
                // Its name until 1.0.0.
                "Ferry" => "Ferry for Mac".into(),
                name => printable(name),
            })
        }
        _ => Holder::Unknown,
    }
}

/// The process that holds the part of a phone for files, if there is exactly one. Who has the
/// phone open as a whole may not be in the way, so it isn't blamed.
fn owner(devices: &str, location: u64) -> Option<i32> {
    #[derive(Default)]
    struct Part {
        is_for_files: bool,
        owner: Option<i32>,
    }
    // The devices around the current line, by their columns, with whether each is the phone.
    // Its parts are two columns further in. What is deeper belongs to something else.
    let mut around: Vec<(usize, bool)> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut is_device = false;
    let mut is_part = false;
    for line in devices.lines() {
        if let Some((column, class)) = node(line) {
            around.retain(|(other, _)| *other < column);
            is_device = class == "IOUSBHostDevice";
            is_part = class == "IOUSBHostInterface"
                && around.last() == Some(&(column.saturating_sub(2), true));
            if is_device {
                around.push((column, false));
            }
            if is_part {
                parts.push(Part::default());
            }
            continue;
        }
        let Some((key, value)) = property(line) else {
            continue;
        };
        if is_device && key == "locationID" {
            if let Some((_, is_phone)) = around.last_mut() {
                *is_phone = value.parse() == Ok(location);
            }
        } else if is_part && let Some(part) = parts.last_mut() {
            match key {
                "bInterfaceClass" if value == "6" => part.is_for_files = true,
                "kUSBString" if value.to_ascii_uppercase().contains("MTP") => {
                    part.is_for_files = true;
                }
                "UsbExclusiveOwner" => part.owner = process_number(value),
                _ => {}
            }
        }
    }
    let mut owners = (parts.iter())
        .filter(|part| part.is_for_files)
        .filter_map(|part| part.owner);
    let first = owners.next()?;
    owners.all(|other| other == first).then_some(first)
}

/// The column and the class of a line like `| +-o Name@1  <class IOUSBHostDevice, id 0x1, …>`.
fn node(line: &str) -> Option<(usize, &str)> {
    let column = line.find("+-o ")?;
    if !line[..column].chars().all(|c| matches!(c, ' ' | '|')) {
        return None;
    }
    let (_, class) = line.rsplit_once("<class ")?;
    Some((column, class.split([',', '>']).next()?))
}

/// The name and the value of a line like `|   "locationID" = 17825792`.
fn property(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start_matches([' ', '|']);
    let (key, value) = line.strip_prefix('"')?.split_once("\" = ")?;
    Some((key, value))
}

/// The number in `"pid 123, name"`. Parts of macOS itself have none.
fn process_number(value: &str) -> Option<i32> {
    let (number, _) = value.strip_prefix("\"pid ")?.split_once(',')?;
    number.parse().ok().filter(|id| *id > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICES: &str = r#"
+-o USB2.1 Hub@01100000  <class IOUSBHostDevice, id 0x1, registered, matched, active, busy 0 (63 ms), retain 38>
  | {
  |   "locationID" = 17825792
  |   "UsbExclusiveOwner" = "AppleUSB20Hub"
  | }
  |
  +-o AppleUSB20Hub@01100000  <class AppleUSB20Hub, id 0x2, registered, matched, active, busy 0 (41 ms), retain 27>
  | | {
  | |   "locationID" = 17825792
  | | }
  | +-o Pixel 9@01150000  <class IOUSBHostDevice, id 0x3, registered, matched, active, busy 0 (12 ms), retain 18>
  | |   {
  | |     "locationID" = 18153472
  | |     "UsbExclusiveOwner" = "pid 77, adb"
  | |   }
  | |
  |   +-o MTP@0  <class IOUSBHostInterface, id 0x5, registered, matched, active, busy 0, retain 6>
  |   |   {
  |   |     "bInterfaceClass" = 255
  |   |     "kUSBString" = "MTP"
  |   |     "UsbExclusiveOwner" = "pid 501, ptpcamerad"
  |   |   }
  |   +-o ADB@1  <class IOUSBHostInterface, id 0x6, registered, matched, active, busy 0, retain 6>
  |         "bInterfaceClass" = 255
  |         "UsbExclusiveOwner" = "pid 77, adb"
  | +-o MTP@0  <class IOUSBHostInterface, id 0x4, registered, matched, active, busy 0, retain 6>
  | |     "bInterfaceClass" = 6
  | |     "UsbExclusiveOwner" = "pid 99, decoy"
"#;

    fn holder_of(processes: &str) -> Holder {
        usage(DEVICES, 18_153_472, processes, 501).holder
    }

    #[test]
    fn the_holder_is_who_has_the_part_for_files() {
        let service = Holder::Service(Service(Pid::from_raw(501).unwrap()));
        assert_eq!(holder_of("  501   501 /usr/libexec/ptpcamerad\n"), service);
        // Of another user, at another path, or not there any more.
        for other in [
            "501 0 /usr/libexec/ptpcamerad",
            "501 501 /tmp/ptpcamerad",
            "77 501 /x/adb",
        ] {
            assert_eq!(holder_of(other), Holder::Unknown, "{other}");
        }
        assert_eq!(
            holder_of("501 501 /opt/homebrew/bin/freight"),
            Holder::Ferry
        );
        assert_eq!(holder_of("501 501 /opt/homebrew/bin/ferry"), Holder::Ferry);
        let old = "501 501 /Applications/Ferry.app/Contents/MacOS/Ferry";
        assert_eq!(holder_of(old), Holder::App("Ferry for Mac".into()));
        let app = "501 501 /Applications/Freight Commander.app/Contents/MacOS/Freight Commander";
        assert_eq!(
            holder_of(app),
            Holder::App("Freight Commander for Mac".into())
        );
        let helper = "501 501 /A/Chrome.app/Contents/Frameworks/H.app/Contents/MacOS/H";
        assert_eq!(holder_of(helper), Holder::Unknown);
        // The hub has no part for files.
        assert_eq!(owner(DEVICES, 17_825_792), None);
        assert_eq!(owner(DEVICES, 1), None);
    }

    #[test]
    fn nothing_is_released_while_photos_is_open() {
        let service = "501 501 /usr/libexec/ptpcamerad\n";
        let helper =
            "9 501 /System/Applications/Photos.app/Contents/PlugIns/W.appex/Contents/MacOS/W\n";
        let open = "10 501 /System/Applications/Photos.app/Contents/MacOS/Photos\n";
        let usage = |processes: &str| usage(DEVICES, 18_153_472, processes, 501);
        assert!(usage(&format!("{service}{helper}")).releasable().is_some());
        let importing = usage(&format!("{service}{open}"));
        assert_eq!(
            (importing.releasable(), importing.importers.len()),
            (None, 1)
        );
    }

    #[test]
    fn every_try_looks_first_whether_the_service_may_be_stopped() {
        let service = Service::stand_in(501);
        let usage = |importers: &[&str]| Use {
            holder: Holder::Service(service),
            importers: importers.iter().map(|&name| name.into()).collect(),
        };
        let mut stopped = 0;
        let mut stop = |_| {
            stopped += 1;
            true
        };
        // Photos was opened just before the key was pressed.
        let has_worked = release_with(&mut || usage(&["Photos"]), &mut stop, &mut || false);
        assert_eq!((has_worked, stopped), (false, 0));

        // The service ends, but starts again. The second time, the phone is free.
        let free = Use {
            holder: Holder::Unknown,
            importers: vec![],
        };
        let mut looks = [usage(&[]), free.clone(), usage(&[]), free].into_iter();
        let mut stopped = 0;
        let mut stop = |_| {
            stopped += 1;
            true
        };
        let mut tries = 0;
        let mut connect = || {
            tries += 1;
            tries == 2
        };
        assert!(release_with(
            &mut || looks.next().unwrap(),
            &mut stop,
            &mut connect
        ));
        assert_eq!(stopped, 2);
    }

    #[test]
    fn a_name_cannot_pose_as_a_line_of_the_registry() {
        assert_eq!(
            node("  |   \"USB Product Name\" = \"+-o x <class IOUSBHostDevice, id 1>\""),
            None
        );
        assert_eq!(property("  | \"a\" = \"b\" = 1"), Some(("a", "\"b\" = 1")));
        assert_eq!(process_number("\"AppleUSB20Hub\""), None);
        assert_eq!(process_number("\"pid 0, x\""), None);
    }

    #[test]
    fn something_else_with_the_same_number_is_never_stopped() {
        // This test itself, which isn't the service.
        assert!(!stop(Service(getpid())));
    }
}
