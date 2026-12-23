// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Everything outside the kit apart from the phone's files: the person, their hands,
//! the clock and the Mac. Tests replace it.

use std::time::Duration;

use crate::phone::Identity;
use crate::report::Facts;
use crate::usb_view::UsbView;

/// Something that only a person can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Unplug,
    PlugIn,
    Lock,
    Unlock,
    CloseApps,
    OpenPhotos,
    OpenImageCapture,
    QuitApps,
    PlugInAgain,
}

impl Action {
    pub fn text(self) -> &'static str {
        match self {
            Self::Unplug => "NOW unplug the cable from the phone.",
            Self::PlugIn => {
                "Plug the phone in again, unlock it, and choose \"File transfer\" on it if it asks or only charges."
            }
            Self::Lock => {
                "NOW lock the phone with its side button, leave the cable in, then press Return here."
            }
            Self::Unlock => "Unlock the phone.",
            Self::CloseApps => {
                "Quit Photos and Image Capture if they are open (Command-Q in each of them)."
            }
            Self::OpenPhotos => "Open Photos, and leave it open. Quit Image Capture.",
            Self::OpenImageCapture => "Open Image Capture, and leave it open. Quit Photos.",
            Self::QuitApps => {
                "Quit Photos, Image Capture and every other app that could use the phone. If an Android tool holds it, also run \"adb kill-server\" in a second Terminal window."
            }
            Self::PlugInAgain => {
                "Unplug the phone, wait 5 seconds, plug it in again, unlock it, and choose \"File transfer\"."
            }
        }
    }
}

/// Everything that the kit asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Whether to begin a test that needs hands.
    Ready(u8),
    MayWrite,
    MayUseCard,
    MayCount,
    MayPreview,
    SeesChanges,
    /// Whether to delete what a run left on the phone.
    Remove,
    /// Whether to stop looking for a folder that isn't on this phone.
    Forget,
    Android,
    Cable,
    SecondApp,
}

impl Ask {
    pub fn is_yes_or_no(self) -> bool {
        !matches!(self, Self::Android | Self::Cable | Self::SecondApp)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Yes,
    No,
    /// Also if Ctrl+C was pressed or nobody can answer.
    Skip,
    Text(String),
}

/// What was typed while the kit waits for something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// Only Return.
    Return,
    Skip,
}

/// The second app in test 11.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rival {
    /// Another copy of this tool.
    Same,
    /// The sandboxed build, started by a tool that isn't sandboxed.
    Sandboxed,
    /// Started by the person, because a sandboxed tool can only start sandboxed ones.
    ByHand,
}

impl Rival {
    pub fn text(self) -> &'static str {
        match self {
            Self::Same => "this tool, started twice",
            Self::Sandboxed => "the sandboxed build as the second app",
            Self::ByHand => "the build without a sandbox as the second app",
        }
    }
}

pub trait World: Send {
    fn say(&mut self, text: &str);

    /// Shows how far a copy is.
    fn progress(&mut self, done: u64, total: u64);

    /// Asks and waits for the answer.
    fn ask(&mut self, ask: Ask, text: &str) -> Reply;

    /// Tells the person what to do. Doesn't wait for it.
    fn act(&mut self, action: Action);

    /// What was typed since the last call.
    fn typed(&mut self) -> Option<Typed>;

    fn pause(&mut self, time: Duration);

    /// What macOS says about the phone. Only looks.
    fn usb(&mut self, phone: &Identity) -> UsbView;

    /// Whether an app is open. `None` if macOS doesn't say.
    fn is_open(&mut self, app: &str) -> Option<bool>;

    /// The second apps that can be tried.
    fn rivals(&self) -> Vec<Rival>;

    /// Lets the second app try to connect. Returns what it prints, see
    /// [`second_app`](crate::second_app). `None` if it can't be started.
    fn run_rival(&mut self, rival: Rival) -> Option<String>;

    /// What is known about the Mac.
    fn facts(&self) -> Facts;

    /// Words that say who the person is.
    fn private(&self) -> Vec<String>;
}
