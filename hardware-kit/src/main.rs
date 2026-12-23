// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Runs the hardware tests on a real phone and writes a report. For development only.
//!
//! [`kit`] runs the tests in [`tests`], [`verdict`] draws the conclusions, and
//! [`report`] writes them down. [`world`] is everything outside: the person and the Mac.
//!
//! Three rules keep a person's own phone safe. Everything is made in one new folder, whose
//! name is noted on the Mac first ([`store`]). Every change goes through the core, and
//! what the core can't do yet is only read ([`phone`]). And only files that the kit made
//! are deleted, one by one.

#[cfg(all(feature = "virtual-phone", not(debug_assertions)))]
compile_error!("the virtual phone must not be in the build that people use with real phones");

mod catalogue;
mod code;
mod interrupt;
mod kit;
mod mac;
mod pattern;
mod phone;
mod report;
mod stats;
mod store;
mod tests;
mod usb_view;
mod verdict;
#[cfg(any(test, feature = "virtual-phone"))]
mod virtual_phone;
mod world;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use futures_executor::block_on;
use tether_core::DeviceManager;

use code::Code;
use interrupt::Interrupt;
use kit::{Finished, Plan};
use mac::Mac;
use phone::Which;
use world::World;

/// Tests how Tether works with your phone, and writes a report.
#[derive(Parser)]
#[command(name = "tether-hardware-kit", version)]
struct Cli {
    /// Run only these tests, such as "1,3"
    #[arg(long, value_delimiter = ',', value_parser = clap::value_parser!(u8).range(0..=11))]
    only: Vec<u8>,
    /// Use a virtual phone and answer every question automatically
    #[cfg(feature = "virtual-phone")]
    #[arg(long = "virtual")]
    is_virtual: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print what each test measures and what its results mean
    Explain,
    /// Try to connect while another copy of this tool uses the phone, for test 11
    SecondApp,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Explain) => {
            print!("{}", catalogue::markdown());
            ExitCode::SUCCESS
        }
        Some(Command::SecondApp) => {
            println!("{}", second_app());
            ExitCode::SUCCESS
        }
        None => {
            #[cfg(feature = "virtual-phone")]
            if cli.is_virtual {
                return virtual_phone::demonstrate(&cli.only);
            }
            run_for_real(&cli.only)
        }
    }
}

const WELCOME: &str = "\
This tool tests how Tether works with your phone, and writes a report.

- It creates one new folder on the phone, works only there, and removes it at the end.
  It never changes or deletes anything that it didn't create, and asks before it writes.
- You can stop at any time with Ctrl+C. If something is left on the phone then, the tool
  tells you and offers to remove it, now or the next time.
- The report has no serial number, no file names and nothing about you. You see it
  before you decide whether to share it. Nothing is sent anywhere.";

fn run_for_real(only: &[u8]) -> ExitCode {
    let Some(home) = std::env::home_dir() else {
        eprintln!("error: could not find your home folder");
        return ExitCode::FAILURE;
    };
    let home: PathBuf = home.join("Tether Hardware Test");
    println!("{WELCOME}\n");
    let interrupt = Interrupt::default();
    let mut world = Mac::new(interrupt.clone());
    show(&mut world, |world| {
        kit::run(world, Plan::real(), &Which::Real, only, &home, interrupt)
    })
}

/// Runs the tests and shows the report.
fn show(
    world: &mut dyn World,
    run: impl FnOnce(&mut dyn World) -> Result<Finished, String>,
) -> ExitCode {
    match run(world) {
        Ok(finished) => {
            let text = finished.report.text();
            world.say(&format!("\n{text}\n{}", finished.report.summary()));
            world.say(&format!(
                "\nThis report is saved in\n\n    {}\n\nRead it before you share it.",
                finished.path.display()
            ));
            if finished.is_clean {
                world.say("Nothing is left on the phone.");
                ExitCode::SUCCESS
            } else {
                world.say("Something is left, see above.");
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            world.say(&message);
            ExitCode::FAILURE
        }
    }
}

/// Tries three times to connect, like an app that is opened while another one uses the
/// phone. Prints two characters for each try: 1 for "in use", 2 for connected and 3 for
/// another error, then y or n for whether macOS names the other app.
fn second_app() -> String {
    let mut out = String::new();
    for number in 0..3 {
        if number > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }
        // A new one each time, as if the app were opened again.
        let manager = DeviceManager::new();
        let Ok(phone) = phone::find(&manager, &Which::Real) else {
            out.push_str("3n");
            continue;
        };
        let holder = usb_view::look(&phone).holder;
        let result = block_on(manager.open(&phone.id))
            .map(drop)
            .map_err(Code::from);
        block_on(manager.close(&phone.id));
        out.push(match result {
            Err(Code::InUse) => '1',
            Ok(()) => '2',
            Err(_) => '3',
        });
        let is_named = holder.is_some_and(|holder| holder.public == "tether-hardware-kit");
        out.push(if is_named { 'y' } else { 'n' });
    }
    out
}
