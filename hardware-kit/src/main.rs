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
mod witness;
mod world;

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use futures_executor::block_on;

use code::Code;
use interrupt::Interrupt;
use kit::{Finished, Plan, short};
use mac::Mac;
use phone::Which;
use world::World;

/// Tests how Freight Commander works with your phone, and writes a report.
#[derive(Parser)]
#[command(name = "ferry-hardware-kit", version)]
struct Cli {
    /// Run only these tests, such as "1,3"
    #[arg(long, value_delimiter = ',', value_parser = clap::value_parser!(u8).range(0..=11))]
    only: Vec<u8>,
    /// Use a virtual phone and answer every question automatically
    #[cfg(feature = "virtual-phone")]
    #[arg(long = "virtual")]
    is_virtual: bool,
    /// Leave the virtual phone unplugged
    #[cfg(feature = "virtual-phone")]
    #[arg(long, requires = "is_virtual")]
    unplugged: bool,
    /// Use a file of 2 GB instead of 4.4 GB. Needs less space, but test 3 then can't
    /// say whether files over 4 GB work
    #[arg(long)]
    small_files: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print what each test measures and what its results mean
    Explain,
    /// Try to connect while another copy of this tool uses the phone, for test 11
    SecondApp,
    /// Try to use the phone and print whether that works, for `sandbox-check`
    CanConnect,
    /// Find out whether the sandbox is why the sandboxed build couldn't use the phone,
    /// and print a report about that
    SandboxCheck {
        /// The sandboxed build
        program: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    #[cfg(feature = "virtual-phone")]
    if cli.is_virtual {
        return virtual_phone::main(cli);
    }
    match cli.command {
        Some(Command::Explain) => {
            print!("{}", catalogue::markdown());
            ExitCode::SUCCESS
        }
        Some(Command::SecondApp) => {
            println!("{}", second_app());
            ExitCode::SUCCESS
        }
        Some(Command::CanConnect) => {
            can_connect(&Which::Real);
            ExitCode::SUCCESS
        }
        Some(Command::SandboxCheck { program }) => {
            sandbox_check(&Which::Real, &program);
            ExitCode::SUCCESS
        }
        None => run_for_real(&cli.only, cli.small_files),
    }
}

/// How long to wait before each try to connect.
const WAIT: Duration = Duration::from_secs(1);

fn can_connect(which: &Which) {
    println!("{}", witness::answer(which, WAIT, mac::is_sandboxed()));
}

fn sandbox_check(which: &Which, program: &Path) {
    let ask = || usb_view::output(program, &["can-connect"]);
    let say = |text: &str| eprintln!("{text}");
    let report = witness::check(which, WAIT, mac::facts(), mac::private(), ask, say);
    print!("{}", report.text());
}

const WELCOME: &str = "\
This tool tests how Freight Commander works with your phone, and writes a report.

- It creates one new folder on the phone, works only there, and removes it at the end.
  It never changes or deletes anything that it didn't create, and asks before it writes.
- You can stop at any time with Ctrl+C. If something is left on the phone then, the tool
  tells you and offers to remove it, now or the next time.
- The report has no serial number, no file names and nothing about you. You see it
  before you decide whether to share it. Nothing is sent anywhere.";

fn run_for_real(only: &[u8], small_files: bool) -> ExitCode {
    let Some(home) = std::env::home_dir() else {
        eprintln!("error: could not find your home folder");
        return ExitCode::FAILURE;
    };
    let home: PathBuf = home.join("Freight Commander Hardware Test");
    println!("{WELCOME}\n");
    let plan = if small_files {
        println!(
            "With files of 2 GB, test 3 can't say whether files over 4 GB work, and test 9 may be too \
             short on a fast phone.\n"
        );
        Plan::small_files()
    } else {
        Plan::real()
    };
    let interrupt = Interrupt::default();
    let mut world = Mac::new(interrupt.clone());
    show(&mut world, |world| {
        kit::run(world, plan, &Which::Real, only, &home, interrupt)
    })
}

/// Tells `start.sh` that the phone could never be used.
const NO_PHONE: u8 = 3;

/// Runs the tests and shows the report.
fn show(
    world: &mut dyn World,
    run: impl FnOnce(&mut dyn World) -> Result<Finished, String>,
) -> ExitCode {
    match run(world) {
        Ok(finished) => {
            let text = finished.report.text();
            world.say(&format!("\n{text}\n{}", finished.report.summary()));
            let saved = copy_for_the_person(&text).unwrap_or_else(|| short(&finished.path));
            world.say(&end_text(&finished, &saved));
            if !finished.has_used_phone && !finished.report.ended_early {
                ExitCode::from(NO_PHONE)
            } else if finished.is_clean {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            world.say(&message);
            ExitCode::FAILURE
        }
    }
}

/// What to do with the report, and what stays where.
fn end_text(finished: &Finished, saved: &str) -> String {
    // The shell only knows ~ outside of the quotes.
    let quoted = match saved.strip_prefix("~/") {
        Some(rest) => format!("~/\"{rest}\""),
        None => format!("\"{saved}\""),
    };
    let left = match (finished.is_clean, finished.has_seen_others) {
        _ if !finished.has_used_phone => "The phone could never be used in this run.",
        (true, false) => "Nothing is left on the phone.",
        (true, true) => {
            "This run left nothing on the phone, but folders of other runs may still be there. See above."
        }
        (false, _) => "Something is left, see above.",
    };
    let folder = finished.path.parent().map_or_else(String::new, short);
    format!(
        "\nThis report is saved in\n\n    {saved}\n\nThis opens it:\n\n    open -e {quoted}\n\nRead it \
         before you share it, and copy it from there. The text in this window can have your name in \
         it.\n\nReports and the list of unfinished runs stay on the Mac, in {folder}. \
         docs/hardware-kit.md says what you can delete.\n\n{left}"
    )
}

/// Inside the sandbox, reports end up where nobody finds them. So `start.sh` opens a file
/// in a better place, and says here what it is called.
fn copy_for_the_person(text: &str) -> Option<String> {
    let name = std::env::var("FERRY_KIT_COPY").ok()?;
    let file = File::options().write(true).open("/dev/fd/3").ok()?;
    store::write_or_empty(file, |file| file.write_all(text.as_bytes())).ok()?;
    Some(name)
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
        let manager = phone::manager(&Which::Real);
        let Ok(phone) = phone::find(&manager, &Which::Real) else {
            out.push_str("3n");
            continue;
        };
        let holder = usb_view::look(&phone).holder;
        let result = phone::try_to_use(&manager, &phone.id).map(drop);
        block_on(manager.close(&phone.id));
        out.push(match result {
            Err(Code::InUse) => '1',
            Ok(()) => '2',
            Err(_) => '3',
        });
        let is_named = holder.is_some_and(|holder| holder.public == "ferry-hardware-kit");
        out.push(if is_named { 'y' } else { 'n' });
    }
    out
}
