// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `tether` command.

mod text;

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tether_core::{Device, DeviceStatus};

/// The command failed for a reason without its own exit code.
const FAILED: u8 = 1;
/// No phone is connected. Wrong options exit with 2, which `clap` takes care of.
const NO_PHONE: u8 = 3;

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
    Devices,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Devices => list_devices(),
    }
}

fn list_devices() -> ExitCode {
    let devices = match futures_executor::block_on(tether_core::devices()) {
        Ok(devices) => devices,
        Err(error) => {
            eprintln!("error: {}", text::printable(&error.to_string()));
            return ExitCode::from(FAILED);
        }
    };
    if devices.is_empty() {
        eprintln!(
            "error: no phone found. Connect the cable, unlock the phone and choose File transfer."
        );
        return ExitCode::from(NO_PHONE);
    }

    match io::stdout().write_all(text::table(&device_rows(&devices)).as_bytes()) {
        Ok(()) => {}
        // The reader has what it wanted, as in `tether devices | head -1`.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
        Err(error) => {
            eprintln!("error: could not write the list: {error}");
            return ExitCode::from(FAILED);
        }
    }

    for device in &devices {
        if let Some(hint) = hint(device) {
            eprintln!("{hint}");
        }
    }
    ExitCode::SUCCESS
}

fn device_rows(devices: &[Device]) -> Vec<[String; 5]> {
    let mut rows = vec![["ID", "DEVICE", "STATUS", "STORAGE", "FREE"].map(String::from)];
    for device in devices {
        let row = |status: &str, storage: &str, free: String| {
            [
                device.id.short(),
                name(device),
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

fn name(device: &Device) -> String {
    device
        .name
        .as_deref()
        .map_or_else(|| "Unknown device".to_owned(), text::printable)
}

/// What to do about a phone that can't be used.
fn hint(device: &Device) -> Option<String> {
    let name = name(device);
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
