// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! All text of the full-screen interface. In one place, so it can be translated later.
//!
//! Every name that comes from a phone, a disk or another program goes through [`printable`].

use std::path::{Path, PathBuf};

use ferry_core::{
    ChangeError, DevicePath, EntryKind, Error, FileType, HistoryError, ImportError, ImportHistory,
    KeptReason, KnownPhone, NameError, PairingFailure, QueueError, QueueLeftover, SamePhone,
    Shares, Storage, TransferError, TransferState, UsageFile, UsageState,
};

use super::app::{
    Changed, Found, Import, Job, Pairing, Phone, Problem, Progress, Quick, Same, Search, Status,
    Tone, Typed, Usage, What,
};
use super::change::MacError;
use super::pane::Item;
use super::release::{Holder, Use};
use crate::failure::Failure;
use crate::same_phone::describe;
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
    "Left at once. An unfinished copy may stay behind, with a name that starts with “.ferry-”.";
pub const BROKEN: &str = "freight has ended because of a mistake in the program. Finished copies are complete. Transfers are saved.";
pub const NOT_SAVED: &str =
    "The transfers can't be saved right now. Free up some space on this Mac.";
pub const QUEUE_IN_USE: &str =
    "Another freight window is open and does the copying. Use that one, or quit it.";
pub const QUEUE_NEWER: &str =
    "A newer version of freight has saved the transfers. Update it to copy files.";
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
pub const NEEDS_WATCH: &str = "freight can't look for phones, because macOS doesn't start a thread for it. Close some apps and try again.";

pub const HELP_TITLE: &str = "Keys";
pub const HELP: [(&str, &str); 19] = [
    ("↑ ↓ PgUp PgDn", "move"),
    ("Enter", "open a folder, or show info about a file"),
    ("Backspace", "go to the folder around this one"),
    ("Tab", "go to the other pane"),
    ("d", "choose a phone, storage or drive"),
    ("Space  *", "mark one item, or all"),
    ("/  Esc", "show only some names, or all again"),
    ("h  Ctrl-L", "show or hide hidden files, or read again"),
    ("c F5   m F6", "copy or move to the other pane"),
    ("n F7   r F2", "new folder, or rename"),
    ("D or F8", "delete"),
    ("v or F3", "info"),
    ("t", "show the transfers: retry, cancel, clear"),
    ("p", "pause or continue the transfers"),
    ("i", "import photos and videos"),
    ("s", "storage: what fills the phone"),
    ("a", "how to see all files of a phone"),
    ("w", "phones over Wi-Fi: add, remove"),
    ("? F1   q F10", "this help, or quit"),
];
pub const HELP_END: [&str; 2] = [
    "For scripts and VoiceOver, use the commands: freight --help",
    CLOSE,
];

/// The keys and their names, the most important ones first. As many as fit are shown.
pub const KEYS: [(&str, &str); 15] = [
    ("?", "Help"),
    ("Tab", "Pane"),
    ("Space", "Mark"),
    ("c", "Copy"),
    ("m", "Move"),
    ("d", "Places"),
    ("t", "Transfers"),
    ("/", "Filter"),
    ("n", "Folder"),
    ("r", "Rename"),
    ("D", "Delete"),
    ("i", "Import"),
    ("s", "Storage"),
    ("w", "Wi-Fi"),
    ("v", "Info"),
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
        "freight can't use this terminal as a screen ({detail}). The commands still work: freight --help"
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
        format!("freight needs 80 x 24, and it has {width} x {height}."),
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
        Status::Away => "not connected",
        Status::Reconnecting => "reconnecting",
        Status::NotPaired => "not paired any more",
        Status::Blocked => "blocked by the network",
        Status::NotAllowed => "shares no files",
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
            "Or press w to use Wi-Fi.".into(),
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
        Some(Status::Away) => vec![
            format!("{name} is not connected"),
            "Open Freight Commander on it and choose this Mac. Or connect it with a USB cable."
                .into(),
            "This pane opens by itself when the phone is ready.".into(),
        ],
        Some(Status::Reconnecting) => vec![
            format!("The connection to {name} was lost"),
            "freight waits for it. Keep Freight Commander open on the phone.".into(),
        ],
        Some(Status::NotPaired) => vec![
            format!("{name} doesn't know this Mac any more"),
            "Press w to remove it, and to add it again. Or use a USB cable.".into(),
        ],
        Some(Status::Blocked) => vec![
            format!("This network keeps {name} and the Mac apart"),
            "Use another network, or a USB cable.".into(),
            "[Enter] try again".into(),
        ],
        Some(Status::NotAllowed) => vec![
            format!("{name} shares no files"),
            "Allow photos or all files in Freight Commander on the phone.".into(),
            "This pane opens by itself then.".into(),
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
            "freight keeps trying.".into(),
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
        Holder::Ferry => vec![
            format!("freight is using {name} in another window"),
            "Only one of them can use a phone at a time. Wait, or quit the other one.".into(),
            again,
        ],
        Holder::Unknown => vec![
            format!("{name} is in use by another app"),
            "Quit Freight Commander for Mac, Photos and Image Capture. If you use adb, run: adb kill-server"
                .into(),
            again,
        ],
    }
}

// What fills a phone

pub const NO_MAC_PANE: &str =
    "Files are copied to the pane that shows this Mac. Close this page and press d to open one.";
pub const IN_FOLDER: &str = "Folder";
pub const NO_FILES: &str = "No matching files";
pub const FREE: &str = "Free";
pub const USAGE_END_KEY: (&str, &str) = ("Esc", "Close");
pub const DELETE_FILES_TITLE: &str = "Delete from the phone?";
pub const SHARING_TITLE: &str = "Only photos and videos";

pub fn usage_title(phone: &str, storage: &Storage) -> String {
    format!("What fills {phone}: {}", printable(&storage.name))
}

/// How full it is, and how far the reading is.
pub fn usage_state(usage: &Usage) -> (String, String) {
    let storage = &usage.storage;
    let used = storage.capacity.saturating_sub(storage.free);
    let used = format!(
        "{} of {} used, {} free",
        text::size(used),
        text::size(storage.capacity),
        text::size(storage.free)
    );
    let count = plural(count_of(usage.count()), "file", "files");
    let state = match usage.progress() {
        Progress::Reading if usage.is_rereading => "reading again".into(),
        Progress::Reading => format!("reading: {count}"),
        Progress::Waiting => "waits for the transfers".into(),
        Progress::Stopped if usage.is_whole() => "stopped, sizes are old".into(),
        Progress::Stopped => "stopped, sizes are incomplete".into(),
        Progress::Complete => count,
    };
    (used, state)
}

fn count_of(count: u64) -> usize {
    usize::try_from(count).unwrap_or(usize::MAX)
}

pub fn file_type(file_type: FileType) -> &'static str {
    match file_type {
        FileType::Photo => "Photos",
        FileType::Video => "Videos",
        FileType::Music => "Music and audio",
        FileType::Document => "Documents",
        FileType::Archive => "Archives and installers",
        FileType::Other => "Other files",
    }
}

/// The name of what is used and in none of the files.
pub fn usage_rest(usage: &Usage) -> &'static str {
    if !usage.is_whole() {
        "Not read yet"
    } else if usage.has_only_photos() {
        "Everything else"
    } else if usage.storage.removable {
        "Other data"
    } else {
        "Apps and system"
    }
}

pub fn usage_note(usage: &Usage) -> String {
    if let Some(UsageState::Failed(error)) = &usage.state {
        let reason = Failure::from_core(error, "the phone", None).message;
        return format!("! {} Press x to continue.", sentence(&reason));
    }
    if usage.is_given_up() {
        return "! The connection was lost several times. Press x to continue.".into();
    }
    let unreadable = usage.found.as_ref().map_or(0, |found| found.unreadable);
    if unreadable > 0 {
        let items = plural(unreadable, "item", "items");
        format!("! {items} couldn't be read and aren't counted.")
    } else if usage.has_only_photos() {
        let what = shared_photos(usage.storage.shares);
        format!("The phone shares only {what}. Press a to see how to share all files.")
    } else if usage.is_whole() && !usage.storage.removable {
        "freight can't look into apps and system. Use the phone's settings for them.".into()
    } else {
        String::new()
    }
}

pub fn usage_filters(usage: &Usage) -> String {
    let filter = |key: &str, quick: Quick, name: &str| {
        let sign = if usage.quick == Some(quick) { "x" } else { " " };
        format!("[{key}] ({sign}) {name}")
    };
    [
        filter(
            "l",
            Quick::Large,
            &format!("large {}+", text::size(usage.least)),
        ),
        filter("o", Quick::Old, "old"),
        filter("w", Quick::Downloads, "downloads"),
        filter("h", Quick::Screenshots, "screenshots"),
    ]
    .join("  ")
}

/// What the list shows, or what is marked in it.
pub fn usage_sum(usage: &Usage) -> String {
    let marked = usage.marked().map(|file| file.size);
    let (count, size) = marked.fold((0, 0_u64), |(count, sum), size| {
        (count + 1, sum.saturating_add(size))
    });
    if count > 0 {
        let files = plural(count, "file", "files");
        return format!("{files} marked ({})", text::size(size));
    }
    let what = [
        usage.file_type.map(|kind| file_type(kind).to_lowercase()),
        usage.quick.map(|quick| match quick {
            Quick::Large => format!("{} or more", text::size(usage.least)),
            Quick::Old => "not changed for over a year".into(),
            Quick::Downloads => "downloads".into(),
            Quick::Screenshots => "screenshots".into(),
        }),
    ];
    let what: Vec<_> = what.into_iter().flatten().collect();
    let what = if what.is_empty() {
        "All files".into()
    } else {
        sentence(&what.join(", "))
    };
    if usage.is_filtering {
        return format!("{what}: …");
    }
    let all = count_of(usage.all.count);
    let files = plural(all, "file", "files");
    let shown = if usage.files.len() < all {
        format!(", the largest {} are shown", usage.files.len())
    } else {
        String::new()
    };
    format!("{what}: {files} ({}){shown}", text::size(usage.all.size))
}

/// The keys of the page, the most important ones first.
pub fn usage_keys(usage: &Usage) -> Vec<(&'static str, &'static str)> {
    let go_on = match usage.progress() {
        Progress::Reading | Progress::Waiting => "Stop",
        Progress::Stopped => "Continue",
        Progress::Complete => "Read again",
    };
    let mut keys = vec![("Space", "Mark"), ("c", "Copy")];
    keys.push(if usage.has_only_photos() {
        ("a", "All files")
    } else {
        ("D", "Delete")
    });
    keys.extend([("Enter", "Folder"), ("x", go_on)]);
    if usage.quick == Some(Quick::Large) {
        keys.push(("z", "Size"));
    }
    keys.extend([("d", "Next storage"), ("t", "Transfers")]);
    keys
}

pub fn delete_files(files: &[UsageFile]) -> Vec<String> {
    let size = files
        .iter()
        .fold(0_u64, |sum, file| sum.saturating_add(file.size));
    let mut lines = Vec::new();
    // What is deleted is in different folders, so each one is named if there is room.
    for file in files.iter().take(6) {
        let path = file.path.to_string();
        lines.push(format!(
            "{:>5}  {}",
            text::size(file.size),
            draw_path(&path)
        ));
    }
    if files.len() > 6 {
        lines.push(format!(
            "and {}",
            plural(files.len() - 6, "other file", "other files")
        ));
    }
    lines.push(String::new());
    let count = plural(files.len(), "file", "files");
    lines.push(format!("{count}, {} together.", text::size(size)));
    lines.push("! Files deleted from a phone can't be recovered.".into());
    lines.push(String::new());
    lines.push(DELETE_KEYS.into());
    lines
}

fn draw_path(path: &str) -> String {
    super::draw::fit(&printable(path), 58)
}

pub fn deleting_files(count: usize) -> String {
    format!(
        "Deleting {}… [Esc] stops it.",
        plural(count, "file", "files")
    )
}

pub fn files_deleted(done: usize, all: usize, problem: Option<&Problem>) -> (Tone, String) {
    let files = plural(done, "file", "files");
    if problem.is_none() && done < all {
        return (
            Tone::Plain,
            format!("Stopped. Deleted {done} of {all} files from the phone."),
        );
    }
    let Some(problem) = problem else {
        return (Tone::Good, format!("Deleted {files} from the phone."));
    };
    let (name, reason) = (printable(&problem.name), &problem.reason);
    let rest = if all > 1 {
        format!(" ({done} of {all} deleted)")
    } else {
        String::new()
    };
    let text = if problem.is_uncertain {
        format!("“{name}”: {reason}{rest}")
    } else {
        format!("“{name}” wasn't deleted: {reason}{rest}")
    };
    (Tone::Bad, text)
}

pub fn shares_all(phone: &str) -> String {
    format!("{phone} shares all files.")
}

fn shared_photos(shares: Shares) -> &'static str {
    match shares {
        Shares::ChosenPhotos => "some chosen photos and videos",
        _ => "photos and videos",
    }
}

pub fn sharing(phone: &str, shares: Shares) -> Vec<String> {
    vec![
        format!(
            "{} shares only {}. They can be copied to this Mac, but nothing on the phone can be changed.",
            short(phone),
            shared_photos(shares)
        ),
        String::new(),
        "To see all files:".into(),
        "1. Open Freight Commander on the phone.".into(),
        "2. Where it says that only photos are shared, tap “Change”, and then “Open settings”."
            .into(),
        "3. Allow access to all files there. Everything updates by itself.".into(),
        String::new(),
        "Or connect the phone with a cable. Then you see all files.".into(),
        String::new(),
        CLOSE.into(),
    ]
}

// Phones over Wi-Fi

pub const WIFI_TITLE: &str = "Phones over Wi-Fi";
pub const WIFI_KEYS: [&str; 2] = [
    "[Enter] show its files   [a] add a phone   [x] remove",
    "[s] is it a phone you used with a cable?   [Esc] close",
];
pub const PAIR_TITLE: &str = "Add a phone over Wi-Fi";
pub const SCAN: &str = "Scan this code with Freight Commander on your phone.";
pub const NOT_PAIRED: &str = "The phone wasn't added.";
pub const UNPAIR_TITLE: &str = "Remove this phone?";
pub const SAME_TITLE: &str = "Is this the same phone?";
pub const STILL_SAVING: &str = "Your last answer is still being saved. Try again in a moment.";
pub const REMEMBERED: &str = "Your answer is remembered.";

pub fn phone_name(model: Option<&str>) -> String {
    let name = model.map(str::trim).filter(|name| !name.is_empty());
    name.map_or_else(|| UNNAMED.into(), printable)
}

pub fn reconnecting(phone: &str) -> String {
    format!("The connection to {phone} was lost. freight waits for it.")
}

pub fn only_photos(phone: &str) -> String {
    format!(
        "{phone} shares only photos and videos, so nothing on it can be changed. Press a to see how to share all files."
    )
}

/// In the list of phones over Wi-Fi.
pub fn wifi_status(phone: Option<&Phone>) -> &'static str {
    match phone {
        None => "not connected",
        Some(phone) if matches!(phone.status, Status::Ready(_)) => {
            if phone.is_wifi {
                "connected"
            } else {
                "connected with a cable"
            }
        }
        Some(phone) => status(&phone.status),
    }
}

pub fn code_keys(left: &str) -> String {
    format!("Works for {left}   [c] can't scan   [n] new code   [Esc] close")
}

pub fn code_too_large() -> Vec<String> {
    vec![
        "This window is too small for the code. Make it larger.".into(),
        String::new(),
        "[c] type an address instead   [Esc] close".into(),
    ]
}

pub fn pairing(pairing: &Pairing) -> Vec<String> {
    match pairing {
        Pairing::Starting { .. } => vec!["One moment…".into(), String::new(), "[Esc] close".into()],
        Pairing::Offered(offer) => vec![
            "1. Open Freight Commander on your phone.".into(),
            "2. Choose “Scan a Mac”, then “Can’t scan?”.".into(),
            "3. Type this address:".into(),
            String::new(),
            format!("       {}", offer.address),
            String::new(),
            "The phone has to be in the same network as this Mac.".into(),
            String::new(),
            format!(
                "Works for {}   [b] show the code   [Esc] close",
                super::app::time_left(offer.until)
            ),
        ],
        Pairing::Asked { digits, .. } => vec![
            "A phone wants to connect. Does it show the same number?".into(),
            String::new(),
            format!("       {digits}"),
            String::new(),
            "Say no if you aren't adding a phone now. Whoever is added can see that this Mac is on, and gives it access to a phone.".into(),
            String::new(),
            "[y] yes, the same   [n] no".into(),
        ],
        Pairing::Saving { .. } => vec![
            "Now agree on the phone too. Then both devices save each other.".into(),
            String::new(),
            "[Esc] cancel".into(),
        ],
        Pairing::Added { name, mac } => vec![
            format!("{} was added.", short(name)),
            String::new(),
            format!("Next time, open Freight Commander on it and choose “{}”.", printable(mac)),
            String::new(),
            "[Enter] close".into(),
        ],
        Pairing::Failed(reason) => vec![
            format!("! {reason}"),
            String::new(),
            "[n] try again   [Esc] close".into(),
        ],
    }
}

pub fn not_added(reason: PairingFailure) -> String {
    sentence(crate::pair::why(reason))
}

pub fn unpair(name: &str, waiting: usize) -> Vec<String> {
    let mut lines = vec![format!(
        "{} can't connect to this Mac over Wi-Fi any more. Nothing on it is deleted.",
        short(name)
    )];
    if waiting > 0 {
        let transfers = plural(waiting, "transfer", "transfers");
        lines.push(format!("! {transfers} with it will be canceled."));
    }
    lines.push(String::new());
    lines.push("[y] remove   [n] keep".into());
    lines
}

pub fn unpaired(name: &str, is_gone: bool) -> String {
    if is_gone {
        format!("{name} was removed. Remove this Mac on the phone too.")
    } else {
        format!(
            "{name} couldn't be removed, because the list can't be saved. Is another freight open?"
        )
    }
}

pub fn nothing_to_compare(name: &str) -> String {
    format!("No photos were imported with a cable from a phone like {name}.")
}

pub fn history_problem(error: &HistoryError, history: &ImportHistory) -> String {
    sentence(&crate::import::history_problem(error, history))
}

pub fn same(same: &Same) -> Vec<String> {
    let mut lines = Vec::new();
    let is_said = |phone: &KnownPhone| match &same.answer {
        Some(SamePhone::Yes { cable, .. }) if *cable == phone.id => "  (your answer)",
        _ => "",
    };
    let name = short(&same.name);
    if let [one] = same.known.as_slice() {
        lines.push("You have imported photos with a cable from:".into());
        lines.push(format!("  {}{}", describe(one), is_said(one)));
        lines.push(String::new());
        lines.push(format!(
            "Is “{name}” the same phone? Then the photos that you already have aren't copied again."
        ));
    } else {
        lines.push("You have imported photos with a cable from these phones:".into());
        for (index, one) in same.known.iter().take(9).enumerate() {
            let number = index + 1;
            lines.push(format!("  [{number}] {}{}", describe(one), is_said(one)));
        }
        lines.push(String::new());
        lines.push(format!(
            "Is “{name}” one of them? Then the photos that you already have aren't copied again."
        ));
    }
    if same.answer == Some(SamePhone::No) {
        lines.push("Your answer was: another phone.".into());
    }
    lines.push(String::new());
    let yes = if same.known.len() == 1 {
        "[y] the same   "
    } else {
        ""
    };
    let later = if same.answer.is_some() {
        "leave it"
    } else {
        "not sure"
    };
    lines.push(format!("{yes}[n] another phone   [Esc] {later}"));
    lines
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
            1 => " Press t.".to_owned(),
            _ => format!(" ({} have failed) Press t.", items(failed)),
        };
        return Some((Tone::Bad, format!("{reason}{others}")));
    }
    if count(TransferState::Done) == 0 {
        return None;
    }
    let done = || jobs.iter().filter(|job| job.state == TransferState::Done);
    let is_whole = |job: &Job| {
        let outcome = &job.outcome;
        outcome.skipped + outcome.kept + outcome.left_out + outcome.not_shared == 0
    };
    let moved = done().filter(|job| job.moves && is_whole(job)).count();
    // An empty folder has no files, but was copied too.
    let copied = done().filter(|job| job.outcome.copied > 0 || job.outcome.skipped == 0);
    let copied = copied.count() - moved;
    let mut parts = Vec::new();
    for (count, verb) in [(moved, "moved"), (copied, "copied")] {
        if count > 0 {
            parts.push(format!("{} {verb}.", items(count)));
        }
    }
    let (skipped, kept) = (sum(|job| job.outcome.skipped), sum(|job| job.outcome.kept));
    let left_out = sum(|job| job.outcome.left_out);
    if skipped > 0 {
        let files = plural(skipped, "file was", "files were");
        parts.push(format!("{files} skipped, because the name is taken there."));
    }
    if left_out > 0 {
        let one = "link or special file was";
        let links = plural(left_out, one, "links or special files were");
        parts.push(format!("{links} left out."));
    }
    let not_shared = sum(|job| job.outcome.not_shared);
    if not_shared > 0 {
        parts.push(more_there(not_shared));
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

fn more_there(folders: usize) -> String {
    let folders = plural(
        folders,
        "folder may have more in it",
        "folders may have more in them",
    );
    format!("{folders} that the phone doesn't share.")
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
        TransferState::NotShared => "not shared".into(),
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
        TransferError::Internal => "there is a mistake in freight.".into(),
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

pub fn quit(count: usize, is_changing: bool) -> [String; 3] {
    let mut text = Vec::new();
    if is_changing {
        text.push("Files are still being changed. freight stops after the next one.".into());
    }
    if count > 0 {
        text.push(format!(
            "{} unfinished. freight saves the list and offers it next time.",
            plural(count, "transfer is", "transfers are")
        ));
    } else if !is_changing {
        text.push("An import is just being added, and may get lost.".into());
    }
    let title = if count > 0 {
        "Quit during a transfer?"
    } else {
        "Quit now?"
    };
    let keys = "[y] quit   [n] go on".into();
    [title.into(), text.join(" "), keys]
}

/// Text for a dialog. It may take about two lines, or the keys at the end wouldn't fit.
fn short(text: &str) -> String {
    super::draw::fit(&printable(text), 120)
}

// Changing files

pub const NEW_FOLDER: &str = "New folder";
pub const NOTHING_TO_RENAME: &str = "Nothing is selected. Go to a file or folder first.";
pub const CHANGED_MEANWHILE: &str =
    "Something here has changed in the meantime, so nothing was done. Look again.";
pub const STILL_CHANGING: &str = "The last change isn't finished yet. Wait a moment.";
pub const STILL_READING: &str = "The folder is still being read. Wait a moment.";
pub const STILL_ADDING: &str = "Transfers are just being added. Wait a moment.";
pub const NO_SUCH_FOLDER: &str = "There is no such folder on this Mac.";
pub const TYPING_END: &str = "[Enter] confirm   [Esc] cancel";

pub fn in_transfer(name: &str) -> String {
    let name = printable(name);
    format!("“{name}” is part of an unfinished transfer. Press t to see it.")
}

/// The title and the question above a text that the user types.
pub fn typing(what: &Typed, place: impl Fn(&super::pane::Place) -> String) -> (&str, String) {
    match what {
        Typed::NewFolder(folder) => (NEW_FOLDER, format!("Create in {}", short(&place(folder)))),
        Typed::NewName(_, item) => ("Rename", format!("New name for “{}”", short(&item.name))),
        Typed::ImportFolder(_) => ("Import folder", "Folder on this Mac".into()),
    }
}

/// The folder that the user means. `None` if the path isn't complete.
pub fn typed_path(text: &str, home: &Path) -> Option<PathBuf> {
    let path = match text.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) => home.join(rest.strip_prefix('/')?),
        None => PathBuf::from(text),
    };
    path.is_absolute().then_some(path)
}

pub fn name_problem(error: NameError) -> String {
    match error {
        NameError::Empty => "Type a name.".into(),
        NameError::Reserved => "This name has a special meaning. Choose another one.".into(),
        NameError::Forbidden(c) => {
            format!("The name can't contain “{}”.", printable(&c.to_string()))
        }
        NameError::TrailingDotOrSpace => "The name can't end with a dot or a space.".into(),
        NameError::TooLong => "The name is too long.".into(),
        NameError::Taken => "Something here has this name already. Choose another one.".into(),
    }
}

pub fn mac_problem(error: &MacError) -> String {
    match error {
        MacError::Name(error) => name_problem(*error),
        MacError::Gone => "It isn't there any more.".into(),
        MacError::Changed => "It has changed in the meantime. Look at it again first.".into(),
        MacError::NoPermission => "macOS doesn't allow it.".into(),
        MacError::Full => "There is no space left.".into(),
        MacError::NoTrash => {
            "Its drive has no Trash, and freight never deletes files on the Mac for good.".into()
        }
        MacError::Other(detail) => format!("macOS reported a problem ({}).", printable(detail)),
    }
}

pub fn phone_problem(error: &ChangeError) -> String {
    match error {
        ChangeError::Name(error) => name_problem(*error),
        ChangeError::ReadOnly => "This storage can only be read.".into(),
        ChangeError::Unsupported => "This phone doesn't let other devices do this.".into(),
        ChangeError::StorageRoot => "This is a storage, which can't be changed.".into(),
        ChangeError::IntoItself => "A folder can't be moved into itself.".into(),
        ChangeError::IncompleteFolder => {
            "The phone couldn't describe everything here, so the name may be taken.".into()
        }
        ChangeError::Failed(Error::Changed) => mac_problem(&MacError::Changed),
        ChangeError::Failed(error) | ChangeError::Refused(error) => {
            format!("{}.", sentence(&crate::reason::Reason::from(error).text))
        }
        ChangeError::PartlyDeleted(_) => {
            "The phone stopped with an error. Some of what was in the folder may be gone.".into()
        }
        ChangeError::Stopped => "You stopped it. Nothing was changed.".into(),
        ChangeError::StoppedInside => {
            "You stopped deleting. Some of what was in the folder may be gone.".into()
        }
        ChangeError::Unknown(_) => {
            "The phone didn't answer, so nobody knows whether it worked. Look at the folder first."
                .into()
        }
    }
}

/// Makes the first letter large.
pub fn sentence(text: &str) -> String {
    let mut rest = text.chars();
    let first = rest.next();
    first.map_or_else(String::new, |c| c.to_uppercase().chain(rest).collect())
}

pub const STOPPING: &str = "Stopping…";

pub fn changing(what: &What) -> String {
    match what {
        What::Create(_) => "Creating the folder…".into(),
        What::Rename(..) => "Renaming…".into(),
        What::Delete(all) => format!("Deleting {}… [Esc] stops it.", items(all.len())),
    }
}

pub fn changed(changed: &Changed) -> (Tone, String) {
    let is_mac = changed.change.place.device().is_none();
    let count = changed.done;
    if let Some(problem) = &changed.problem {
        let (name, reason) = (printable(&problem.name), &problem.reason);
        let what = match &changed.change.what {
            What::Create(_) => "created",
            What::Rename(..) => "renamed",
            What::Delete(_) => "deleted",
        };
        let rest = match &changed.change.what {
            What::Delete(all) if all.len() > 1 => format!(" ({count} of {} deleted)", all.len()),
            _ => String::new(),
        };
        let text = if problem.is_uncertain {
            // Nobody knows whether it was changed.
            format!("“{name}”: {reason}{rest}")
        } else {
            format!("“{name}” wasn't {what}: {reason}{rest}")
        };
        return (Tone::Bad, text);
    }
    if let What::Delete(all) = &changed.change.what
        && count < all.len()
    {
        let all = items(all.len());
        let text = if is_mac {
            format!("Stopped. Moved {count} of {all} to the Trash.")
        } else {
            format!("Stopped. Deleted {count} of {all} from the phone.")
        };
        return (Tone::Plain, text);
    }
    let text = match &changed.change.what {
        What::Create(name) => format!("Created “{}”.", printable(name)),
        What::Rename(_, name) => format!("Renamed to “{}”.", printable(name)),
        What::Delete(_) if is_mac => format!("Moved {} to the Trash.", items(count)),
        What::Delete(_) => format!("Deleted {} from the phone.", items(count)),
    };
    (Tone::Good, text)
}

pub const DELETE_KEYS: &str = "[y] delete   [n] cancel";

/// The title and the text before something is deleted (TUI-12).
pub fn delete(all: &[Item], place: &str, is_mac: bool) -> (String, Vec<String>) {
    let what = match all {
        [item] => format!("“{}”", short(&item.name)),
        _ => items(all.len()),
    };
    let mut lines = vec![format!("{what} in {}", short(place))];
    if is_mac {
        lines.push("You can put it back from the Trash.".into());
        return ("Move to the Trash?".into(), lines);
    }
    if all.iter().any(Item::is_folder) {
        lines.push("A folder is deleted with everything in it.".into());
    }
    lines.push("! Files deleted from a phone can't be recovered.".into());
    ("Delete from the phone?".into(), lines)
}

// Names that are taken

pub const QUESTION_TITLE: &str = "This name is taken";
pub const ASKED_LATER: &str = "This transfer waits for an answer. Press t, then Enter.";

/// The text about a name that is taken, and the keys.
pub fn question(job: &Job, others: Option<(usize, bool)>, to: &str) -> Vec<String> {
    let outcome = &job.outcome;
    let first = short(outcome.first_conflict.as_deref().unwrap_or(&job.name));
    let is_uncertain = job.state == TransferState::EarlierCopyMissing;
    let mut lines = vec![format!("“{first}” is in {} already.", short(to))];
    if outcome.conflicts > 1 {
        let more = plural(outcome.conflicts - 1, "other name", "other names");
        lines.push(format!(
            "{more} in “{}” are taken too. The answer is for all of them.",
            short(&job.name)
        ));
    }
    if is_uncertain {
        lines.push(
            "It may be a copy that freight has made before, and its drive isn't connected. So it isn't replaced."
                .into(),
        );
    }
    lines.push(String::new());
    if !is_uncertain {
        lines.push("[r] replace: the old file is gone then".into());
    }
    lines.push("[s] skip   [k] keep both, with a number".into());
    lines.push("[x] cancel this transfer   [Esc] later".into());
    if let Some((others, is_for_all)) = others {
        let mark = if is_for_all { "x" } else { " " };
        let others = plural(others, "other name", "other names");
        lines.push(format!(
            "[a] ({mark}) the same answer for {others} in this copy"
        ));
    }
    lines
}

// The list of transfers

pub const TRANSFERS_TITLE: &str = "Transfers";
pub const NO_TRANSFERS: &str = "No transfers yet.";
pub const TRANSFERS_KEYS: [&str; 2] = [
    "[r] retry   [x] cancel, or remove   [Enter] answer",
    "[p] pause or continue all   [c] clear finished   [Esc] close",
];

pub fn transfer_counts(jobs: &[Job]) -> String {
    let count =
        |wanted: fn(TransferState) -> bool| jobs.iter().filter(|job| wanted(job.state)).count();
    format!(
        "{} active · {} failed · {} done",
        count(|state| !state.is_finished()),
        count(|state| state == TransferState::Failed),
        count(|state| state == TransferState::Done),
    )
}

/// Everything about one transfer that isn't in its line.
pub fn transfer_details(job: &Job, to: &str) -> Vec<String> {
    let outcome = &job.outcome;
    let mut lines = vec![format!("To {}", short(to))];
    if let Some(left) = outcome.leftovers.first() {
        let path = match left {
            QueueLeftover::OnDevice { path, .. } => path.to_string(),
            QueueLeftover::OnMac { path } => path.display().to_string(),
        };
        lines.push(format!(
            "A file was left behind and may be needed: {}",
            short(&path)
        ));
    }
    if job.question.is_some() {
        lines.push("? A name is taken. Press Enter to answer.".into());
    }
    if job.state == TransferState::Failed {
        let reason = job.error.as_deref().unwrap_or("something went wrong.");
        lines.push(format!("! {}", sentence(reason)));
        if let Some(first) = outcome.failures.first() {
            let path = short(&first.path);
            let failed = plural(outcome.failed.max(1), "file wasn't", "files weren't");
            lines.push(format!("{failed} copied. The first is “{path}”."));
        }
    }
    if outcome.skipped > 0 {
        let files = plural(outcome.skipped, "file was", "files were");
        lines.push(format!("{files} skipped, because the name is taken there."));
    }
    if outcome.left_out > 0 {
        let one = "link or special file was";
        let left_out = plural(outcome.left_out, one, "links or special files were");
        lines.push(format!("{left_out} left out."));
    }
    if outcome.not_shared > 0 {
        lines.push(more_there(outcome.not_shared));
    }
    if outcome.kept > 0 {
        let one = "original stayed where it was";
        let kept = plural(outcome.kept, one, "originals stayed where they were");
        let first = outcome.kept_originals.first();
        lines.push(first.map_or_else(
            || format!("{kept}."),
            |first| {
                format!(
                    "{kept}. “{}”: {}",
                    short(&first.path),
                    kept_reason(first.reason)
                )
            },
        ));
    }
    lines
}

fn kept_reason(reason: KeptReason) -> &'static str {
    match reason {
        KeptReason::Changed => "it isn't what was copied any more.",
        KeptReason::JustChanged => "it was changed just before it was copied.",
        KeptReason::CopyMissing => "its copy isn't where it was put any more.",
        KeptReason::NotAllowed => "it can't be deleted there.",
        KeptReason::NotEmpty => "something is left in the folder.",
        KeptReason::Interrupted => "the transfer was interrupted, so freight left it alone.",
        KeptReason::NotSaved => "the list of transfers couldn't be saved.",
        KeptReason::Problem => "there was a problem before it was deleted.",
        KeptReason::Unknown => "the phone didn't answer, so it may be gone.",
    }
}

// Importing

pub const IMPORT_TITLE: &str = "Import photos and videos";
pub const NO_READY_PHONE: &str = "No phone is ready. Connect one and unlock it first.";
pub const IMPORT_PHONE_GONE: &str =
    "The phone isn't ready any more, or shares something else. Press s to look again.";

pub const IMPORTING: &str =
    "The photos and videos are in the list of transfers. Press t to see them.";
pub const NOT_NEW: &str = "They were all in the list of transfers already. Nothing was added.";

pub fn import(
    import: &Import,
    phone: &str,
    into: &str,
    can_delete: bool,
    waits: bool,
) -> Vec<String> {
    let mut lines = vec![format!("From   {}", short(phone))];
    let mut can_begin = false;
    match &import.search {
        Search::Running if waits => lines.push("New    waiting for the phone…".into()),
        Search::Running => lines.push("New    looking for photos…".into()),
        Search::Failed(reason) => lines.push(format!("! {reason}")),
        Search::Found(found) => {
            can_begin = found.items > 0;
            lines.extend(found_lines(found));
        }
    }
    if import.is_unsure {
        lines.push(
            "! It isn't known whether this phone was used with a cable. Photos from then can be in the list."
                .into(),
        );
    }
    lines.push(format!("To     {}", short(into)));
    lines.push(String::new());
    let check = |is_on| if is_on { "x" } else { " " };
    lines.push(format!(
        "[f] ({}) one folder for each day",
        check(import.by_day)
    ));
    if can_delete {
        let deletes = check(import.deletes);
        lines.push(format!(
            "[x] ({deletes}) delete from the phone after the import"
        ));
    } else {
        lines.push("The phone shares only photos, so nothing can be deleted there.".into());
    }
    if import.deletes && can_delete {
        lines.push(
            "! Each original is deleted once its copy is checked. It can't be recovered from the phone."
                .into(),
        );
    }
    lines.push(String::new());
    lines.push("[s] next phone, or look again   [o] other folder".into());
    let begin = if can_begin { "[Enter] import   " } else { "" };
    lines.push(format!("{begin}[Esc] close"));
    lines
}

fn found_lines(found: &Found) -> Vec<String> {
    let mut lines = Vec::new();
    if found.items > 0 {
        let photos = plural(found.photos, "photo", "photos");
        let videos = plural(found.videos, "video", "videos");
        let related = found.items.saturating_sub(found.photos + found.videos);
        let related = match related {
            0 => String::new(),
            count => format!(", {}", plural(count, "related file", "related files")),
        };
        let size = text::size(found.bytes);
        lines.push(format!("New    {photos}, {videos}{related} ({size})"));
    } else if found.unreadable == 0 && found.waiting == 0 {
        lines.push(match found.imported {
            0 => "New    no photos or videos were found".into(),
            _ => "New    nothing since the last import".into(),
        });
    } else {
        lines.push("New    nothing".into());
    }
    if found.waiting > 0 {
        let more = plural(found.waiting, "more is", "more are");
        lines.push(format!("       {more} in the list of transfers already"));
    }
    if found.unreadable > 0 {
        let folders = plural(found.unreadable, "folder", "folders");
        lines.push(format!(
            "! {folders} couldn't be read, so there may be more."
        ));
    }
    if found.other_files > 0 {
        let others = plural(found.other_files, "other file isn't", "other files aren't");
        lines.push(format!("       {others} known as a photo or video"));
    }
    if found.is_history_damaged {
        lines.push("! The import history is damaged. Some photos may be imported again.".into());
    }
    lines
}

pub fn import_problem(
    error: &ImportError,
    phone: &str,
    history: &ferry_core::ImportHistory,
) -> String {
    sentence(&crate::import::explain(error, phone, history).message)
}

pub fn no_import_folder(detail: &str) -> String {
    format!(
        "The folder for the photos can't be used ({}).",
        printable(detail)
    )
}
