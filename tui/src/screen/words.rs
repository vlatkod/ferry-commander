// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! All text of the full-screen interface. In one place, so it can be translated later.
//!
//! Every name that comes from a phone, a disk or another program goes through [`printable`].

use std::path::Path;

use tether_core::{DevicePath, EntryKind, QueueError, Storage, TransferError, TransferState};

use super::app::{Job, Status, Tone};
use super::pane::Item;
use super::release::{Holder, Use};
use crate::text::{self, printable};

pub const WELCOME: &str = "Mark files with Space, then press c to copy them to the other pane.";
pub const UNNAMED: &str = "Android device";
pub const PHONE: &str = "Phone";
pub const HOME: &str = "Mac: home folder";
pub const WHOLE_MAC: &str = "Mac: all folders and drives";
pub const TRYING_AGAIN: &str =
    "The phone is checked again. This pane opens by itself once it is ready.";
pub const RELEASING: &str = "Asking macOS to let go of the phone…";
pub const UNUSABLE_NAME: &str = "This name can't be used.";
pub const STORAGE_GONE: &str = "This storage isn't in the phone any more.";
pub const ONE_PHONE_ONE_MAC: &str =
    "Files can be copied between a phone and this Mac. Press d to choose another place.";
pub const OTHER_PANE_UNUSABLE: &str = "The phone in the other pane can't be used right now.";
pub const OTHER_PANE_UNREADABLE: &str = "The folder in the other pane can't be read.";
pub const NOTHING_CHOSEN: &str = "Nothing is selected. Go to a file, or mark files with Space.";
pub const NO_LINKS: &str = "Links can't be copied. Go to the file itself.";
pub const PAUSED: &str = "Transfers are paused. Press p to continue.";
pub const RESUMED: &str = "Transfers continue.";
pub const NOTHING_TO_PAUSE: &str = "There are no transfers to pause.";
pub const ENDING: &str =
    "Ending, as soon as the phone has finished its request. Press q to leave at once.";
pub const LEFT_AT_ONCE: &str =
    "Left at once. An unfinished copy may stay behind, with a name that starts with “.tether-”.";
pub const BROKEN: &str = "tether has ended because of a mistake in the program. Finished copies are complete. Transfers are saved.";
pub const NOT_SAVED: &str =
    "The transfers can't be saved right now. Free up some space on this Mac.";
pub const QUEUE_IN_USE: &str =
    "Another tether window is open and does the copying. Use that one, or quit it.";
pub const QUEUE_NEWER: &str =
    "A newer version of tether has saved the transfers. Update tether to copy files.";
pub const NO_HOME: &str = "Your home folder can't be found, so transfers can't be saved.";
pub const NOT_ADDED: &str = "The transfer couldn't be saved, so nothing is copied.";
pub const NO_ACCESS: &str = "macOS doesn't let this terminal read the folder. Allow it in System Settings, under Privacy & Security > Files & Folders, then press Ctrl-L.";

pub const EMPTY: &str = "(empty folder)";
pub const ONLY_HIDDEN: &str = "Only hidden files are here. Press h to show them.";
pub const READING: &str = "Reading…";
pub const READ_AGAIN: &str = "[Ctrl-L] try again";
pub const UP: &str = "UP";
pub const FOLDER: &str = "DIR";
pub const LINK: &str = "LINK";
pub const COLUMNS: [&str; 3] = ["Name", "Size", "Changed"];
pub const INFO_TITLE: &str = "Info";
pub const NOTICE_TITLE: &str = "Please note";
pub const NO_PERMISSION: &str = "You don't have permission to read this folder.";
pub const PLACES_TITLE: &str = "Show in this pane";
pub const PLACES_END: &str = "[Enter] open   [Esc] close";
pub const CLOSE: &str = "Press any key to close.";
pub const FILTER_END: &str = "Enter keeps it, Esc shows all names";
pub const IDLE: &str = "Nothing is being copied.";
pub const NEEDS_WATCH: &str = "tether can't look for phones, because macOS doesn't start a thread for it. Close some apps and try again.";

pub const HELP_TITLE: &str = "Keys";
pub const HELP: [(&str, &str); 15] = [
    ("↑ ↓ PgUp PgDn", "move"),
    ("Enter", "open a folder, or show info about a file"),
    ("Backspace", "go to the folder around this one"),
    ("Tab", "go to the other pane"),
    ("d", "choose a phone, storage or drive"),
    ("Space  *", "mark one item, or all"),
    ("/", "show only names that contain a text"),
    ("Esc", "show all names again"),
    ("h", "show or hide hidden files"),
    ("Ctrl-L", "read the folders again"),
    ("c or F5", "copy to the other pane"),
    ("m or F6", "move to the other pane"),
    ("v or F3", "info"),
    ("p", "pause or continue the transfers"),
    ("q or F10", "quit"),
];
pub const HELP_END: [&str; 2] = [
    "For scripts and VoiceOver, use the commands: tether --help",
    CLOSE,
];

/// The key, its name, and whether it is left out in a small window.
pub const KEYS: [(&str, &str, bool); 9] = [
    ("?", "Help", false),
    ("Tab", "Pane", false),
    ("Space", "Mark", false),
    ("c", "Copy", false),
    ("m", "Move", false),
    ("d", "Places", false),
    ("/", "Filter", false),
    ("v", "Info", true),
    ("h", "Hidden", true),
];
pub const QUIT_KEY: (&str, &str) = ("q", "Quit");

pub fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn items(count: usize) -> String {
    plural(count, "item", "items")
}

pub fn no_screen(detail: &str) -> String {
    format!(
        "tether can't use this terminal as a screen ({detail}). The commands still work: tether --help"
    )
}

/// Why nothing can be copied.
pub fn no_queue(error: &QueueError) -> String {
    match error {
        QueueError::InUse => QUEUE_IN_USE.into(),
        QueueError::Newer => QUEUE_NEWER.into(),
        QueueError::Disk { detail } => {
            format!("The list of transfers can't be opened, so nothing can be copied ({detail}).")
        }
    }
}

/// The list of transfers couldn't be read completely.
pub fn damaged(kept: &Path) -> String {
    let kept = printable(&kept.display().to_string());
    format!(
        "The list of transfers from last time was damaged, and some may be missing. What could be read is paused. The damaged file is kept: {kept}"
    )
}

pub fn too_small(width: u16, height: u16) -> [String; 3] {
    [
        "This window is too small.".into(),
        format!("tether needs 80 x 24, and it has {width} x {height}."),
        "Make it larger, or press q to quit. Transfers go on.".into(),
    ]
}

pub fn mac_path(path: &Path, home: &Path) -> String {
    let text = match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    };
    printable(&text)
}

pub fn phone_path(phone: &str, storage: Option<&str>, path: &DevicePath) -> String {
    let storage = storage.map_or_else(String::new, |name| format!("/{name}"));
    printable(&format!("{phone}{storage}:{path}"))
}

pub fn storage(phone: &str, storage: &Storage) -> String {
    let free = text::size(storage.free);
    format!("{phone}: {} ({free} free)", printable(&storage.name))
}

pub fn unready_phone(phone: &str, status: &Status) -> String {
    format!("{phone} ({})", self::status(status))
}

pub fn status(status: &Status) -> &'static str {
    match status {
        Status::Ready(_) => "ready",
        Status::Locked => "locked",
        Status::InUse => "in use",
        Status::Connecting => "connecting",
        Status::Broken(_) => "can't be opened",
    }
}

pub fn hidden_files(are_shown: bool) -> &'static str {
    if are_shown {
        "Hidden files are shown."
    } else {
        "Hidden files aren't shown."
    }
}

// Phones

pub fn ready(phone: &str) -> String {
    format!("{phone} is ready.")
}

pub fn gone(phone: &str) -> String {
    format!("{phone} was disconnected.")
}

pub fn still_held(phone: &str) -> String {
    format!("{phone} is still in use. Unplug it, wait a moment, and plug it in again.")
}

/// What a pane says in place of files. The first line is the title.
pub fn problem(name: &str, status: Option<&Status>, usage: Option<&Use>) -> Vec<String> {
    let mut lines = match status {
        None => vec![
            format!("{name} is not connected"),
            "1. Connect the phone with a USB cable.".into(),
            "2. Unlock it.".into(),
            "3. Choose “File transfer” in its USB notification.".into(),
            "This pane opens by itself when the phone is ready.".into(),
        ],
        Some(Status::Locked) => vec![
            format!("Unlock {name} to continue"),
            "If it is unlocked, choose “File transfer” in its USB notification.".into(),
            "This pane opens by itself then.".into(),
        ],
        Some(Status::InUse) => in_use(name, usage),
        Some(Status::Broken(detail)) => vec![
            format!("{name} can't be opened"),
            "Unplug it, and plug it in again.".into(),
            format!("({detail})"),
            "[Enter] try again".into(),
        ],
        Some(Status::Connecting | Status::Ready(_)) => vec![format!("Connecting to {name}…")],
    };
    lines.push("[d] choose another place".into());
    lines
}

pub fn no_phone(has_usb_problem: bool) -> Vec<String> {
    if has_usb_problem {
        return vec![
            "macOS can't list USB devices right now".into(),
            "tether keeps trying.".into(),
            "[d] choose another place".into(),
        ];
    }
    let mut lines = problem("The phone", None, None);
    "No phone is connected".clone_into(&mut lines[0]);
    lines
}

fn in_use(name: &str, usage: Option<&Use>) -> Vec<String> {
    let again = "[Enter] try again".to_owned();
    let Some(usage) = usage else {
        return vec![
            format!("{name} is in use by another app"),
            "Only one app can use a phone at a time.".into(),
            again,
        ];
    };
    match &usage.holder {
        Holder::Service(_) if usage.importers.is_empty() => vec![
            format!("macOS is using {name}"),
            "Its service for cameras, ptpcamerad, has the phone.".into(),
            "[x] release the phone. An import in another app would be cut off.".into(),
            again,
        ],
        Holder::Service(_) => vec![
            format!("macOS is using {name}"),
            format!(
                "{} is open. When nothing is being imported, quit it.",
                usage.importers.join(" and ")
            ),
            again,
        ],
        Holder::App(app) => vec![
            format!("{app} is using {name}"),
            format!(
                "Only one app can use a phone at a time. Quit {app}, or eject the phone there."
            ),
            again,
        ],
        Holder::Tether => vec![
            format!("tether is using {name} in another window"),
            "Only one of them can use a phone at a time. Wait, or quit the other one.".into(),
            again,
        ],
        Holder::Unknown => vec![
            format!("{name} is in use by another app"),
            "Quit Tether for Mac, Photos and Image Capture. If you use adb, run: adb kill-server"
                .into(),
            again,
        ],
    }
}

// Transfers

pub fn added(count: usize, moves: bool, to: &str) -> String {
    let verb = if moves { "Moving" } else { "Copying" };
    format!("{verb} {} to {to}", items(count))
}

pub fn left_over(count: usize) -> String {
    let transfers = plural(count, "transfer", "transfers");
    format!("{transfers} from last time can continue. Press p.")
}

/// How everything that was started together has ended.
pub fn over(jobs: &[&Job]) -> Option<(Tone, String)> {
    let count = |state| jobs.iter().filter(|job| job.state == state).count();
    let sum = |number: fn(&Job) -> usize| jobs.iter().map(|job| number(job)).sum::<usize>();
    let failed = count(TransferState::Failed);
    if failed > 0 {
        let reason = jobs.iter().find_map(|job| {
            let reason = job.error.as_deref()?;
            Some(format!("“{}” wasn't copied completely: {reason}", job.name))
        });
        let reason = reason.unwrap_or_else(|| "Some files weren't copied.".into());
        let others = match failed {
            1 => String::new(),
            _ => format!(" ({} have failed)", items(failed)),
        };
        return Some((Tone::Bad, format!("{reason}{others}")));
    }
    if count(TransferState::Done) == 0 {
        return None;
    }
    let done = || jobs.iter().filter(|job| job.state == TransferState::Done);
    let is_whole = |job: &Job| job.skipped + job.kept + job.left_out == 0;
    let moved = done().filter(|job| job.moves && is_whole(job)).count();
    // An empty folder has no files, but was copied too.
    let copied = done().filter(|job| job.copied > 0 || job.skipped == 0);
    let copied = copied.count() - moved;
    let mut parts = Vec::new();
    for (count, verb) in [(moved, "moved"), (copied, "copied")] {
        if count > 0 {
            parts.push(format!("{} {verb}.", items(count)));
        }
    }
    let (skipped, kept) = (sum(|job| job.skipped), sum(|job| job.kept));
    let left_out = sum(|job| job.left_out);
    if skipped > 0 {
        let files = plural(skipped, "file was", "files were");
        parts.push(format!("{files} skipped, because the name is taken there."));
    }
    if left_out > 0 {
        let one = "link or special file was";
        let links = plural(left_out, one, "links or special files were");
        parts.push(format!("{links} left out."));
    }
    if kept > 0 {
        let one = "original stayed where it was";
        let originals = plural(kept, one, "originals stayed where they were");
        parts.push(format!("{originals}."));
    }
    let is_complete = done().all(|job| is_whole(job));
    let tone = if is_complete { Tone::Good } else { Tone::Plain };
    Some((tone, parts.join(" ")))
}

/// The state of a transfer in a word or two.
pub fn state(job: &Job) -> String {
    if job.is_stopping {
        return "stopping".into();
    }
    match job.state {
        TransferState::Queued => "waiting".into(),
        TransferState::Asking | TransferState::EarlierCopyMissing => "has a question".into(),
        TransferState::Running => job.speed.map_or_else(
            || "copying".into(),
            |speed| format!("{}/s", text::size(speed)),
        ),
        TransferState::Verifying => "checking".into(),
        TransferState::Paused => "paused".into(),
        TransferState::Interrupted => "no phone".into(),
        TransferState::Locked => "locked".into(),
        TransferState::Failed => "failed".into(),
        TransferState::Canceled => "canceled".into(),
        TransferState::Done => "done".into(),
    }
}

/// Why something wasn't copied, to follow a colon.
pub fn reason(error: &TransferError) -> String {
    match error {
        TransferError::OriginalMissing => "the original is gone.".into(),
        TransferError::OriginalChanged => "the original changed meanwhile.".into(),
        TransferError::TargetMissing => "the folder for the copy is gone.".into(),
        TransferError::NoAccess => "macOS doesn't allow access to the folder.".into(),
        TransferError::StorageMissing => "its storage isn't in the phone any more.".into(),
        TransferError::NotEnoughSpace { needed, available } => {
            format!("{}.", crate::reason::no_space(*needed, *available))
        }
        TransferError::Full => "there is no space left.".into(),
        TransferError::NameNotAllowed => "its name can't be stored there.".into(),
        TransferError::NameTaken => "something else has its name there.".into(),
        TransferError::ReadOnly => "the storage can only be read.".into(),
        TransferError::Unsupported => "the phone can't receive files safely.".into(),
        TransferError::AccessDenied => "the phone doesn't allow it.".into(),
        TransferError::IncompleteFolder => "a folder couldn't be read completely.".into(),
        TransferError::TooDeep => "there are too many folders inside each other.".into(),
        TransferError::WrongSize => "the copy didn't have the right size.".into(),
        TransferError::ConnectionEnds => "the connection ended each time.".into(),
        TransferError::Device { detail } => {
            format!("the phone reported a problem ({}).", printable(detail))
        }
        TransferError::Disk { detail } => {
            format!("there was a problem on the Mac ({}).", printable(detail))
        }
        TransferError::Internal => "there is a mistake in tether.".into(),
    }
}

pub fn strip_title(active: usize, is_paused: bool, failed: usize) -> String {
    let mut parts = Vec::new();
    if active > 0 {
        let hint = if is_paused {
            ", paused: press p to continue"
        } else {
            ""
        };
        parts.push(format!("{active} active{hint}"));
    }
    if failed > 0 {
        parts.push(format!("! {failed} failed"));
    }
    if parts.is_empty() {
        "Transfers: none".into()
    } else {
        format!("Transfers: {}", parts.join(" · "))
    }
}

pub fn more(count: usize) -> String {
    format!("and {count} more")
}

pub fn foot(count: usize, marked: usize, size: u64, free: Option<u64>) -> String {
    let mut parts = vec![items(count)];
    if marked > 0 {
        parts.push(format!("{marked} marked ({})", text::size(size)));
    }
    if let Some(free) = free {
        parts.push(format!("{} free", text::size(free)));
    }
    parts.join(" · ")
}

pub fn no_matches(filter: &str) -> String {
    format!(
        "No names contain “{}”. Press Esc to show all.",
        printable(filter)
    )
}

/// A folder on a phone that can't be read. The reason has no control characters.
pub fn unreadable_folder(reason: &str) -> String {
    format!("This folder can't be read: {reason}.")
}

/// The lines of the info about an item, with their names.
pub fn info(item: &Item, place: &str) -> Vec<(&'static str, String)> {
    let kind = match item.kind {
        _ if item.is_link => "Link",
        EntryKind::Folder => "Folder",
        EntryKind::File { .. } => "File",
    };
    let mut lines = vec![
        ("Name", printable(&item.name)),
        ("Kind", kind.into()),
        ("Where", place.to_owned()),
    ];
    if let EntryKind::File { size } = item.kind {
        lines.push(("Size", format!("{} ({size} bytes)", text::size(size))));
    }
    let changed = item.modified.map_or_else(
        || "unknown".into(),
        |d| {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                d.year, d.month, d.day, d.hour, d.minute, d.second
            )
        },
    );
    lines.push(("Changed", changed));
    lines
}

pub fn unreadable(count: usize) -> String {
    format!("! {} can't be shown", items(count))
}

pub fn quit(count: usize) -> [String; 3] {
    [
        "Quit during a transfer?".into(),
        format!(
            "{} unfinished. tether saves the list and offers it next time.",
            plural(count, "transfer is", "transfers are")
        ),
        "[y] quit   [n] keep copying".into(),
    ]
}
