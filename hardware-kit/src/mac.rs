// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The real world: a terminal and a Mac.

use std::fs::File;
use std::io::{IsTerminal, Read, Write, stderr, stdin, stdout};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use rustix::termios::{
    LocalModes, OptionalActions, SpecialCodeIndex, Termios, tcgetattr, tcsetattr,
};

use crate::interrupt::Interrupt;
use crate::phone::Identity;
use crate::report::Facts;
use crate::usb_view::{self, UsbView, output};
use crate::world::{Action, Ask, Reply, Rival, Typed, World};

const CTRL_C: u8 = 3;

pub struct Mac {
    lines: Receiver<Line>,
    _terminal: Option<Restore>,
}

enum Line {
    Text(String),
    Interrupted,
}

/// Gives the terminal back its settings.
struct Restore(Termios);

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = tcsetattr(stdin(), OptionalActions::Now, &self.0);
    }
}

/// Lets Ctrl+C arrive as typed text instead of ending the program in the middle of a
/// request to the phone. Everything else about typing stays the same. Returns the
/// settings from before, or `None` if this isn't a terminal.
fn catch_ctrl_c(terminal: impl AsFd) -> Option<Termios> {
    let before = tcgetattr(&terminal).ok()?;
    let mut settings = before.clone();
    settings.local_modes.remove(LocalModes::ISIG);
    // A line ends here too, so that nobody has to press Return after Ctrl+C.
    settings.special_codes[SpecialCodeIndex::VEOL] = CTRL_C;
    tcsetattr(&terminal, OptionalActions::Now, &settings).ok()?;
    Some(before)
}

impl Mac {
    pub fn new(interrupt: Interrupt) -> Self {
        let before = catch_ctrl_c(stdin());
        let (sender, lines) = channel();
        let restore = before.clone().map(Restore);
        std::thread::spawn(move || {
            read_lines(&mut stdin().lock(), &sender, || {
                let count = interrupt.press();
                say(match count {
                    1 => "\nStopping. The phone finishes its current request first.",
                    2 => {
                        "\nStill waiting for the phone. Press Ctrl+C once more to leave at once. \
                          What is left on the phone can be removed the next time you start this tool."
                    }
                    _ => {
                        drop(before.clone().map(Restore));
                        std::process::exit(130);
                    }
                });
            });
        });
        Self {
            lines,
            _terminal: restore,
        }
    }

    fn next(&self, wait: Option<Duration>) -> Result<Line, RecvTimeoutError> {
        match wait {
            Some(wait) => self.lines.recv_timeout(wait),
            None => self
                .lines
                .recv()
                .map_err(|_| RecvTimeoutError::Disconnected),
        }
    }
}

/// Reads until nothing more can come.
fn read_lines(input: &mut impl Read, lines: &Sender<Line>, mut interrupted: impl FnMut()) {
    let mut buffer = [0; 1024];
    let mut text = Vec::new();
    while let Ok(count @ 1..) = input.read(&mut buffer) {
        for byte in &buffer[..count] {
            let line = match *byte {
                CTRL_C => {
                    text.clear();
                    interrupted();
                    Line::Interrupted
                }
                b'\n' => {
                    let line = String::from_utf8_lossy(&text).trim().to_owned();
                    text.clear();
                    Line::Text(line)
                }
                byte => {
                    text.push(byte);
                    continue;
                }
            };
            if lines.send(line).is_err() {
                return;
            }
        }
    }
}

/// There is nowhere to report a failure to print.
fn say(text: &str) {
    let _ = writeln!(stdout().lock(), "{text}");
}

fn is_skip(text: &str) -> bool {
    ["s", "skip"].contains(&text.to_lowercase().as_str())
}

impl World for Mac {
    fn say(&mut self, text: &str) {
        say(text);
    }

    fn progress(&mut self, done: u64, total: u64) {
        if stderr().is_terminal() && total > 50_000_000 {
            let _ = write!(stderr(), "\r  {:3}%  ", done.saturating_mul(100) / total);
            if done >= total {
                let _ = writeln!(stderr());
            }
        }
    }

    fn ask(&mut self, ask: Ask, text: &str) -> Reply {
        // What was typed before the question isn't an answer to it.
        while self.lines.try_recv().is_ok() {}
        loop {
            say(&format!("\n{text}"));
            say(if ask.is_yes_or_no() {
                "Type y for yes, n for no or s to skip, then press Return."
            } else {
                "Type your answer or s to skip, then press Return."
            });
            let Ok(Line::Text(line)) = self.next(None) else {
                return Reply::Skip;
            };
            if is_skip(&line) {
                return Reply::Skip;
            }
            match line.to_lowercase().as_str() {
                "" => {}
                "y" | "yes" if ask.is_yes_or_no() => return Reply::Yes,
                "n" | "no" if ask.is_yes_or_no() => return Reply::No,
                _ if ask.is_yes_or_no() => {}
                _ => return Reply::Text(line),
            }
        }
    }

    fn act(&mut self, action: Action) {
        // The bell, because the person may be looking at the phone.
        say(&format!(
            "\n\x07>>> {} (Or type s and Return to skip.)",
            action.text()
        ));
    }

    fn typed(&mut self) -> Option<Typed> {
        match self.next(Some(Duration::ZERO)) {
            Ok(Line::Text(line)) if is_skip(&line) => Some(Typed::Skip),
            Ok(Line::Text(_)) => Some(Typed::Return),
            Err(RecvTimeoutError::Timeout) => None,
            // Nobody can answer any more.
            Ok(Line::Interrupted) | Err(RecvTimeoutError::Disconnected) => Some(Typed::Skip),
        }
    }

    fn pause(&mut self, time: Duration) {
        std::thread::sleep(time);
    }

    fn usb(&mut self, phone: &Identity) -> UsbView {
        usb_view::look(phone)
    }

    fn is_open(&mut self, app: &str) -> Option<bool> {
        usb_view::is_open(app)
    }

    fn rivals(&self) -> Vec<Rival> {
        if is_sandboxed() != Some(false) {
            return vec![Rival::ByHand];
        }
        let sandboxed = sandboxed_build().map(|_| Rival::Sandboxed);
        [Rival::Same].into_iter().chain(sandboxed).collect()
    }

    fn run_rival(&mut self, rival: Rival) -> Option<String> {
        let program = match rival {
            Rival::Same => std::env::current_exe().ok()?,
            Rival::Sandboxed => sandboxed_build()?,
            Rival::ByHand => return None,
        };
        let output = Command::new(program)
            .arg("second-app")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        Some(text.lines().last()?.trim().to_owned())
    }

    fn facts(&self) -> Facts {
        facts()
    }

    fn private(&self) -> Vec<String> {
        private()
    }
}

/// What is known about this Mac.
pub fn facts() -> Facts {
    let line =
        |program, arguments: &[&str]| output(program, arguments).map(|text| text.trim().to_owned());
    Facts {
        macos: line("/usr/bin/sw_vers", &["-productVersion"]),
        chip: line("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]),
        sandboxed: is_sandboxed(),
        ..Facts::default()
    }
}

/// Words that say who the person is.
pub fn private() -> Vec<String> {
    let names = ["USER", "LOGNAME"].map(|name| std::env::var(name).ok());
    // Inside the sandbox, the home folder has another name.
    let home = std::env::home_dir();
    let home = home.as_deref().and_then(Path::file_name);
    let home = home.and_then(|name| name.to_str()).map(Into::into);
    names
        .into_iter()
        .chain([home])
        .flatten()
        .filter(|name| name != "Data")
        .collect()
}

/// The sandboxed build, if `start.sh` has made it.
fn sandboxed_build() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?;
    let app =
        "build/hardware-kit/Freight Commander Hardware Test.app/Contents/MacOS/ferry-hardware-kit";
    Some(root.join(app)).filter(|path| path.is_file())
}

/// Whether the App Sandbox is on. `None` if the signs contradict each other.
///
/// macOS sets the variable, but anybody can. So this also tries to create a file where
/// a sandboxed app isn't allowed to.
pub fn is_sandboxed() -> Option<bool> {
    let says_so = std::env::var_os("APP_SANDBOX_CONTAINER_ID").is_some();
    let probe = PathBuf::from(format!("/private/tmp/freight-kit-{}", std::process::id()));
    let is_free = match File::create_new(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => false,
        // Not a Mac, or the file is there already.
        Err(_) if !says_so => true,
        Err(_) => return None,
    };
    (says_so != is_free).then_some(says_so)
}

#[cfg(test)]
mod tests {
    use rustix::fs::{Mode, OFlags};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

    use super::*;

    #[test]
    fn ctrl_c_arrives_at_once_and_ends_nothing() {
        let person = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&person).unwrap();
        unlockpt(&person).unwrap();
        let name = ptsname(&person, Vec::new()).unwrap();
        let flags = OFlags::RDWR | OFlags::NOCTTY;
        let terminal = rustix::fs::open(name, flags, Mode::empty()).unwrap();
        let before = catch_ctrl_c(&terminal).unwrap();

        // No Return after it.
        File::from(person.try_clone().unwrap())
            .write_all(b"no\nab\x03")
            .unwrap();
        let (sender, lines) = channel();
        let mut terminal = File::from(terminal);
        let mut input = terminal.try_clone().unwrap();
        // On its own thread, because this would wait for ever if it didn't work.
        std::thread::spawn(move || {
            let mut presses = 0;
            read_lines(&mut input, &sender, || presses += 1);
        });
        let next = || lines.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(matches!(next(), Line::Text(text) if text == "no"));
        assert!(matches!(next(), Line::Interrupted));

        tcsetattr(&terminal, OptionalActions::Now, &before).unwrap();
        let settings = tcgetattr(&terminal).unwrap();
        assert!(settings.local_modes.contains(LocalModes::ISIG));
        terminal.flush().unwrap();
    }

    #[test]
    fn this_test_is_not_sandboxed() {
        assert_eq!(is_sandboxed(), Some(false));
    }
}
