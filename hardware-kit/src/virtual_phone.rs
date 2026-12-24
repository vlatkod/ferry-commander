// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A phone made of a folder, and somebody who does and answers everything at once. Its
//! results say nothing about real phones, and every report marks them.
//!
//! What it can't show: locking, other apps that hold the phone, previews, and real
//! speeds.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use mtp_rs::virtual_device::{VirtualDeviceConfig, VirtualStorageConfig, force_operation_wedge};
use tempfile::TempDir;
use tether_core::{register_virtual_device, unregister_virtual_device};

use crate::interrupt::Interrupt;
use crate::phone::{Identity, Which};
use crate::report::Facts;
use crate::usb_view::{Holder, UsbView};
use crate::world::{Action, Ask, Reply, Rival, Typed, World};

/// Changes the folder behind the phone.
type Change = Box<dyn FnMut(&Path) + Send>;

/// Changes how the world reacts, for the tests.
#[derive(Default)]
pub struct Script {
    /// These questions get another answer than "yes".
    pub replies: Vec<(Ask, Reply)>,
    /// Skips instead of doing this.
    pub refuses: Vec<Action>,
    /// Presses Ctrl+C when the kit says or asks something with this text.
    pub interrupts_at: Option<&'static str>,
    /// What the second app prints.
    pub rival: Option<String>,
    /// Whether the kit is to think that it is in the sandbox.
    pub sandboxed: Option<bool>,
    /// Called after the phone is plugged in.
    pub on_plug_in: Option<Change>,
}

pub struct VirtualWorld {
    /// The phone's internal storage.
    pub internal: TempDir,
    _card: TempDir,
    pub said: Vec<String>,
    pub script: Script,
    pub config: VirtualDeviceConfig,
    pub interrupt: Interrupt,
    /// Where the phone is plugged in.
    location: Option<u64>,
    typed: Option<Typed>,
    open: Option<&'static str>,
    /// How often the kit waited since something last happened.
    waits: usize,
    /// How often it waited in all.
    all_waits: usize,
    prints: bool,
}

/// Every phone needs its own name, because the tests run at the same time.
static COUNT: AtomicU64 = AtomicU64::new(0);

impl VirtualWorld {
    pub fn new() -> std::io::Result<Self> {
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let internal = tempfile::tempdir()?;
        let card = tempfile::tempdir()?;
        let storage = |name: &str, folder: &TempDir| VirtualStorageConfig {
            description: name.into(),
            capacity: 1_000_000_000,
            backing_dir: folder.path().into(),
            read_only: false,
        };
        let config = VirtualDeviceConfig {
            manufacturer: "Nobody".into(),
            model: format!("Virtual Kit Phone {number}"),
            serial: format!("SERIAL{}X{number}", std::process::id()),
            storages: vec![storage("Internal", &internal), storage("Card", &card)],
            watch_backing_dirs: false,
            event_poll_interval: Duration::ZERO,
            ..Default::default()
        };
        Ok(Self {
            internal,
            _card: card,
            said: Vec::new(),
            script: Script::default(),
            config,
            interrupt: Interrupt::default(),
            location: None,
            typed: None,
            open: None,
            waits: 0,
            all_waits: 0,
            prints: false,
        })
    }

    pub fn which(&self) -> Which {
        Which::Virtual(self.config.model.clone())
    }

    pub fn plug_in(&mut self) {
        self.waits = 0;
        if self.location.is_none() {
            self.location = Some(register_virtual_device(&self.config).location_id);
        }
    }

    pub fn unplug(&mut self) {
        self.waits = 0;
        if let Some(location) = self.location.take() {
            unregister_virtual_device(location);
            // A connection that is open ends with its next request.
            force_operation_wedge(&self.config.serial);
        }
    }

    fn notice(&mut self, text: &str) {
        if self.prints {
            println!("{text}");
        }
        let is_moment = |moment: &str| text.contains(moment);
        if self.script.interrupts_at.is_some_and(is_moment) {
            self.script.interrupts_at = None;
            self.interrupt.press();
        }
        self.said.push(text.to_owned());
    }
}

impl Drop for VirtualWorld {
    fn drop(&mut self) {
        self.unplug();
    }
}

impl World for VirtualWorld {
    fn say(&mut self, text: &str) {
        self.notice(text);
    }

    fn progress(&mut self, _done: u64, _total: u64) {}

    fn ask(&mut self, ask: Ask, text: &str) -> Reply {
        self.notice(text);
        if self.interrupt.is_set() {
            return Reply::Skip;
        }
        let other = self.script.replies.iter().find(|(other, _)| *other == ask);
        match (other, ask) {
            (Some((_, reply)), _) => reply.clone(),
            (None, Ask::Android) => Reply::Text("16".into()),
            (None, Ask::Cable) => Reply::Text("1".into()),
            (None, Ask::SecondApp) => Reply::Text("1n1n1n".into()),
            (None, _) => Reply::Yes,
        }
    }

    fn act(&mut self, action: Action) {
        self.notice(action.text());
        if self.script.refuses.contains(&action) {
            self.typed = Some(Typed::Skip);
            return;
        }
        match action {
            Action::Unplug => self.unplug(),
            Action::PlugIn | Action::PlugInAgain => {
                self.unplug();
                if let Some(change) = &mut self.script.on_plug_in {
                    change(self.internal.path());
                }
                self.plug_in();
            }
            Action::Lock => self.typed = Some(Typed::Return),
            Action::Unlock => {}
            Action::CloseApps | Action::QuitApps => self.open = None,
            Action::OpenPhotos => self.open = Some("Photos"),
            Action::OpenImageCapture => self.open = Some("Image Capture"),
        }
    }

    fn typed(&mut self) -> Option<Typed> {
        self.typed.take()
    }

    fn pause(&mut self, _: Duration) {
        self.waits += 1;
        self.all_waits += 1;
        // Nobody waits for ever for something that doesn't come.
        if self.waits > 1000 {
            self.waits = 0;
            self.typed = Some(Typed::Skip);
        }
    }

    fn usb(&mut self, _: &Identity) -> UsbView {
        let holder = self
            .open
            .filter(|_| self.location.is_some())
            .map(|app| Holder {
                name: app.into(),
                public: app.into(),
            });
        UsbView {
            listed: Some(self.location.is_some()),
            // The virtual phone lets the kit in anyway, so it only holds it to begin with.
            holder: holder.filter(|_| self.waits < 5),
            holds_device: None,
        }
    }

    fn is_open(&mut self, app: &str) -> Option<bool> {
        Some(self.open == Some(app))
    }

    fn rivals(&self) -> Vec<Rival> {
        vec![Rival::Same]
    }

    fn run_rival(&mut self, _: Rival) -> Option<String> {
        Some(self.script.rival.clone().unwrap_or("1y1y1y".into()))
    }

    fn facts(&self) -> Facts {
        Facts {
            sandboxed: self.script.sandboxed.or_else(crate::mac::is_sandboxed),
            ..Facts::default()
        }
    }

    fn private(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Does what the real tool does, but with the virtual phone and nobody at the keyboard.
#[cfg(feature = "virtual-phone")]
pub fn main(cli: crate::Cli) -> std::process::ExitCode {
    use crate::Command;

    let prepare = || -> std::io::Result<_> { Ok((VirtualWorld::new()?, tempfile::tempdir()?)) };
    let (mut world, home) = match prepare() {
        Ok(prepared) => prepared,
        Err(error) => {
            eprintln!("error: could not make the virtual phone: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if !cli.unplugged {
        world.plug_in();
    }
    let (which, interrupt) = (world.which(), world.interrupt.clone());
    match cli.command {
        Some(Command::CanConnect) => crate::can_connect(&which),
        Some(Command::SandboxCheck { program }) => crate::sandbox_check(&which, &program),
        Some(Command::Explain | Command::SecondApp) => {
            eprintln!("error: this doesn't work with a virtual phone");
            return std::process::ExitCode::FAILURE;
        }
        None => {
            println!(
                "{}: nothing here says anything about real phones.\n",
                crate::report::VIRTUAL
            );
            world.prints = true;
            return crate::show(&mut world, |world| {
                let plan = crate::kit::Plan::virtual_phone();
                crate::kit::run(world, plan, &which, &cli.only, home.path(), interrupt)
            });
        }
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests;
