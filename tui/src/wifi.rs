// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phones over Wi-Fi, for the commands and for the full-screen interface: where they are kept, and
//! who listens for them. The core decides who may connect, see [`PhoneDesk`].
//!
//! Nothing is open in the network before somebody has added a phone, or adds one, and a command
//! listens only if it is about a phone that isn't there with a cable.

use std::fmt::Write as _;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

use ferry_core::{
    Announcement, DeskApp, DeviceId, DeviceManager, ImportHistory, PairingNews, PhoneDesk,
    PhoneRecord, SamePhone, WifiPhones, WifiProblem,
};
use ferry_link::{
    Fingerprint, KeyError, KeyFile, PrivateKey, SoftwareKey, clock, leave_out_of_backups,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use crate::failure::{FAILED, Failure, IN_USE};
use crate::text::printable;

/// The folder in "Application Support" with everything that belongs to the terminal app alone.
pub const FOLDER: &str = "cc.alwayscompile.ferrycommander-terminal";

const LIST: &str = "paired-phones.json";
const KEY: &str = "wifi-key";
const LOCK: &str = "wifi-lock";

/// The version of the list. A higher one can't be understood.
const VERSION: u32 = 1;

/// Much more than anybody's phones need.
const MAX_LIST: u64 = 1024 * 1024;

/// Announces entries in the network, in place of the ones before.
pub type Announce = Arc<dyn Fn(&[Announcement]) + Send + Sync>;

/// The way to announce something for real.
pub fn announce_for_real() -> Announce {
    #[cfg(target_os = "macos")]
    {
        let service = ferry_core::DnsSd::default();
        Arc::new(move |entries| service.announce(entries))
    }
    #[cfg(not(target_os = "macos"))]
    Arc::new(|_| {})
}

/// Why phones over Wi-Fi can't be used.
#[derive(Debug, PartialEq, Eq)]
pub enum WifiError {
    /// Another `freight` listens. Two would take the phones from each other.
    InUse,
    NoHome,
    /// The list was written by a newer version.
    Newer,
    /// The list can't be understood. It is still there.
    Damaged(PathBuf),
    /// Others can change the list, so it could let anybody in.
    NotSafe(PathBuf),
    Disk(String),
    Key(KeyError, PathBuf),
    /// The system has no port or thread left.
    System,
}

impl From<io::Error> for WifiError {
    fn from(error: io::Error) -> Self {
        Self::Disk(printable(&error.to_string()))
    }
}

impl WifiError {
    /// One or two sentences.
    pub fn text(&self) -> String {
        let shown = |path: &Path| printable(&path.to_string_lossy());
        match self {
            Self::InUse => {
                "another freight is using Wi-Fi. Wait until it is done, or quit it. Then try again."
                    .into()
            }
            Self::NoHome => {
                "your home folder can't be found, so there is no place for phones over Wi-Fi.".into()
            }
            Self::Newer => {
                "a newer version of freight has saved the phones over Wi-Fi. Update freight, then try again."
                    .into()
            }
            Self::Damaged(path) => format!(
                "the list of phones over Wi-Fi is damaged. Delete “{}”, then add the phones again with `freight pair`.",
                shown(path)
            ),
            Self::NotSafe(path) => format!(
                "other users can change the list of phones over Wi-Fi, so it isn't used. Delete “{}”, then add the phones again with `freight pair`.",
                shown(path)
            ),
            Self::Disk(detail) => format!("the phones over Wi-Fi can't be read or saved ({detail})."),
            Self::Key(KeyError::Unavailable(detail), _) => {
                format!("the key for Wi-Fi can't be read or saved ({}).", printable(detail))
            }
            Self::Key(error, path) => format!(
                "{error}. Delete “{}”, then add the phones again with `freight pair`.",
                shown(path)
            ),
            Self::System => "macOS doesn't let freight listen for phones. Close some apps and try again.".into(),
        }
    }

    pub fn failure(&self) -> Failure {
        let code = if *self == Self::InUse { IN_USE } else { FAILED };
        Failure::new(code, self.text())
    }
}

#[derive(Serialize, Deserialize)]
struct SavedList {
    version: u32,
    phones: Vec<SavedPhone>,
}

/// Only the version, because everything else can be different in a newer one.
#[derive(Deserialize)]
struct SavedVersion {
    version: u32,
}

#[derive(Serialize, Deserialize)]
struct SavedPhone {
    number: String,
    fingerprint: String,
    name: Option<String>,
}

fn to_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a string can't fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn from_hex<const LENGTH: usize>(text: &str) -> Option<[u8; LENGTH]> {
    if text.len() != LENGTH * 2 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; LENGTH];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

/// The list of paired phones, in a file that only this user can read: it has their names. Only
/// whoever has the lock changes it.
struct List(PathBuf);

impl List {
    fn read(&self) -> Result<Vec<PhoneRecord>, WifiError> {
        // Without `NONBLOCK`, a pipe with this name would stop the program here.
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        let flags = i32::try_from(flags.bits()).unwrap_or_default();
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(&self.0);
        let file = match file {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            file => file?,
        };
        let info = file.metadata()?;
        let is_own = info.uid() == rustix::process::geteuid().as_raw();
        if !info.is_file() || !is_own || info.mode() & 0o022 != 0 {
            return Err(WifiError::NotSafe(self.0.clone()));
        }
        let mut text = String::new();
        let damaged = || WifiError::Damaged(self.0.clone());
        match file.take(MAX_LIST).read_to_string(&mut text) {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => return Err(damaged()),
            read => read?,
        };
        let version: SavedVersion = serde_json::from_str(&text).map_err(|_| damaged())?;
        if version.version > VERSION {
            return Err(WifiError::Newer);
        }
        let list: SavedList = serde_json::from_str(&text).map_err(|_| damaged())?;
        let phones = list.phones.into_iter().map(|phone| {
            Some(PhoneRecord {
                number: from_hex(&phone.number)?,
                fingerprint: Fingerprint::new(from_hex(&phone.fingerprint)?),
                name: phone.name,
            })
        });
        phones.collect::<Option<_>>().ok_or_else(damaged)
    }

    /// The old list stays until the new one is complete.
    fn write(&self, phones: &[PhoneRecord]) -> Result<(), WifiError> {
        let phones = phones.iter().map(|phone| SavedPhone {
            number: to_hex(&phone.number),
            fingerprint: to_hex(phone.fingerprint.as_bytes()),
            name: phone.name.clone(),
        });
        let list = SavedList {
            version: VERSION,
            phones: phones.collect(),
        };
        let text = serde_json::to_string_pretty(&list).map_err(io::Error::from)?;
        let new = self.0.with_extension("json.new");
        // Left from a crash. Nobody else writes, because of the lock.
        match std::fs::remove_file(&new) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(text.as_bytes())?;
        // A backup must not bring back a phone that was removed.
        leave_out_of_backups(&file)?;
        file.sync_all()?;
        std::fs::rename(&new, &self.0)?;
        if let Some(folder) = self.0.parent() {
            File::open(folder)?.sync_all()?;
        }
        Ok(())
    }

    fn change(&self, change: impl FnOnce(&mut Vec<PhoneRecord>)) -> bool {
        let changed = self.read().and_then(|mut phones| {
            change(&mut phones);
            self.write(&phones)
        });
        changed.is_ok()
    }
}

/// What the core needs of this app.
struct App {
    list: List,
    /// While this is there, no other `freight` listens. A phone that is just being added can come
    /// later than the end, and must not change the list any more then.
    lock: Mutex<Option<Lock>>,
    announce: Announce,
    saved: Arc<dyn Fn() + Send + Sync>,
    news: Mutex<Option<Sender<(u64, PairingNews)>>>,
}

impl App {
    fn change(&self, change: impl FnOnce(&mut Vec<PhoneRecord>)) -> bool {
        let lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        lock.is_some() && self.list.change(change)
    }

    /// Lets another `freight` listen, once nothing is being written any more.
    fn release(&self) {
        let mut lock = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        *lock = None;
    }
}

impl DeskApp for App {
    fn announce(&self, entries: &[Announcement]) {
        (self.announce)(entries);
    }

    fn save(&self, phone: &PhoneRecord) -> bool {
        let is_saved = self.change(|phones| {
            match phones.iter_mut().find(|one| one.number == phone.number) {
                // It can be the same phone with a new name.
                Some(old) => *old = phone.clone(),
                None => phones.push(phone.clone()),
            }
        });
        if is_saved {
            (self.saved)();
        }
        is_saved
    }

    fn forget(&self, number: &[u8; 16]) -> bool {
        self.change(|phones| phones.retain(|one| one.number != *number))
    }

    fn show(&self, attempt: u64, news: PairingNews) {
        let listener = self.news.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(listener) = &*listener {
            let _ = listener.send((attempt, news));
        }
    }
}

struct Running {
    desk: PhoneDesk,
    app: Arc<App>,
}

/// The phones over Wi-Fi. There is one for the whole program.
pub struct Wifi {
    folder: Option<PathBuf>,
    phones: WifiPhones,
    announce: Announce,
    saved: Arc<dyn Fn() + Send + Sync>,
    /// As they were last read.
    known: Vec<PhoneRecord>,
    /// Why the list can't be used.
    pub problem: Option<WifiError>,
    running: Option<Running>,
    is_busy: bool,
}

impl Wifi {
    /// Reads which phones there are. Nothing is opened in the network yet.
    pub fn new(support: Option<&Path>, announce: Announce) -> Self {
        let mut this = Self {
            folder: support.map(|support| support.join(FOLDER)),
            phones: WifiPhones::default(),
            announce,
            saved: Arc::new(|| {}),
            known: Vec::new(),
            problem: None,
            running: None,
            is_busy: false,
        };
        if let Some(folder) = &this.folder {
            match List(folder.join(LIST)).read() {
                Ok(known) => this.known = known,
                Err(error) => this.problem = Some(error),
            }
        }
        for phone in &this.known {
            this.phones.add(phone.for_list());
        }
        this
    }

    /// Finds these phones with a manager too. Call this once.
    pub fn join(&self, manager: DeviceManager) -> DeviceManager {
        manager.with_wifi(self.phones.clone())
    }

    /// Follows what their owner has said about paired phones that also come with a cable. The queue
    /// of the full-screen interface does this by itself.
    pub fn follow_answers(&self, manager: &DeviceManager, support: Option<&Path>) {
        let Some(support) = support.filter(|_| !self.known.is_empty()) else {
            return;
        };
        // Without the history, they are different phones, and nothing gets lost.
        let answers = ImportHistory::new(support)
            .same_phones()
            .unwrap_or_default();
        for (paired, answer) in answers {
            if let SamePhone::Yes { cable, .. } = answer {
                manager.treat_as_one(&paired, &cable);
            }
        }
    }

    pub fn known(&self) -> &[PhoneRecord] {
        &self.known
    }

    pub fn is_connected(&self, id: &DeviceId) -> bool {
        self.phones.is_connected(id)
    }

    /// Whether another `freight` was listening at the last try.
    pub fn is_busy(&self) -> bool {
        self.is_busy
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Lets the paired phones connect from now on, until this is dropped.
    pub fn start(&mut self) -> Result<(), WifiError> {
        if self.running.is_some() {
            return Ok(());
        }
        let folder = self.folder.clone().ok_or(WifiError::NoHome)?;
        // The folder can be there already, with the transfers.
        let mut maker = DirBuilder::new();
        maker.recursive(true).mode(0o700).create(&folder)?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(folder.join(LOCK))?;
        let lock = Lock(lock);
        match lock.0.try_lock() {
            Err(TryLockError::WouldBlock) => {
                self.is_busy = true;
                return Err(WifiError::InUse);
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
            Ok(()) => self.is_busy = false,
        }
        // Whoever had the lock before can have changed the list.
        let list = List(folder.join(LIST));
        let known = list.read()?;
        for old in &self.known {
            if !known.iter().any(|phone| phone.number == old.number) {
                self.phones.remove(&old.id());
            }
        }
        self.known.clone_from(&known);
        self.problem = None;
        let path = folder.join(KEY);
        let key = SoftwareKey::load_or_make(&KeyFile::new(&path));
        let key: Arc<dyn PrivateKey> = key.map_err(|error| WifiError::Key(error, path))?;
        let app = Arc::new(App {
            list,
            lock: Mutex::new(Some(lock)),
            announce: Arc::clone(&self.announce),
            saved: Arc::clone(&self.saved),
            news: Mutex::default(),
        });
        let desk = PhoneDesk::new(self.phones.clone(), known, app.clone());
        let started = desk.start(&key, &mac_name());
        started.map_err(|_: WifiProblem| WifiError::System)?;
        self.running = Some(Running { desk, app });
        Ok(())
    }

    /// Where phones are added, after [`start`](Self::start).
    pub fn desk(&self) -> Option<&PhoneDesk> {
        self.running.as_ref().map(|running| &running.desk)
    }

    /// Tells this from now on what happens while a phone is added.
    pub fn tell(&self, listener: Sender<(u64, PairingNews)>) {
        if let Some(running) = &self.running {
            let news = running.app.news.lock();
            *news.unwrap_or_else(PoisonError::into_inner) = Some(listener);
        }
    }

    /// Forgets a phone, and ends its connection. Returns whether it is gone for good.
    pub fn remove(&mut self, number: &[u8; 16]) -> bool {
        let is_gone = self.desk().is_some_and(|desk| desk.remove(number));
        self.reload();
        is_gone
    }

    /// Calls this from the next start on, whenever a phone or its new name was saved. Then it is
    /// time to [`reload`](Self::reload).
    pub fn when_saved(&mut self, saved: impl Fn() + Send + Sync + 'static) {
        self.saved = Arc::new(saved);
    }

    /// Reads the list again after it was changed.
    pub fn reload(&mut self) {
        if let Some(running) = &self.running
            && let Ok(known) = running.app.list.read()
        {
            self.known = known;
        }
    }
}

/// Held by the one `freight` that phones can connect to.
struct Lock(File);

/// Closing the file isn't enough: a program that is being started at that moment has a copy of it
/// for a short time, which would keep the lock.
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl Drop for Wifi {
    /// The phones go on looking for this Mac by themselves.
    fn drop(&mut self) {
        if let Some(running) = &self.running {
            running.desk.shut_down();
            running.app.release();
        }
    }
}

/// Notices that the Mac was asleep, which ends adding a phone.
pub struct Sleep(Duration, Instant);

impl Sleep {
    pub fn begin() -> Self {
        Self(clock::now(), Instant::now())
    }

    /// `Instant` stands still during sleep, and the clock of the connection doesn't.
    pub fn has_been(&self) -> bool {
        let all = clock::now().saturating_sub(self.0);
        all > self.1.elapsed() + Duration::from_secs(2)
    }
}

/// What phones call this Mac. Freight Commander for Mac is another entry in their list, so this one
/// says what it is.
pub fn mac_name() -> String {
    let name = Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output();
    let name = name.ok().filter(|output| output.status.success());
    let name = name.and_then(|output| String::from_utf8(output.stdout).ok());
    let name = name.map(|name| name.trim().to_owned());
    let name = name.filter(|name| !name.is_empty());
    let name = name.unwrap_or_else(|| "Mac".into());
    // A phone gets 60 bytes at most, and the end must not be cut off.
    let name = &name[..name.floor_char_boundary(48)];
    format!("{} (Terminal)", name.trim_end())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn record(number: u8, name: Option<&str>) -> PhoneRecord {
        PhoneRecord {
            number: [number; 16],
            fingerprint: Fingerprint::new([number + 1; 32]),
            name: name.map(str::to_owned),
        }
    }

    #[test]
    fn the_list_is_read_as_it_was_written_and_only_this_user_can_read_it() {
        let folder = tempfile::tempdir().unwrap();
        let list = List(folder.path().join(LIST));
        assert_eq!(list.read(), Ok(Vec::new()));
        let phones = [record(1, Some("Pixel \u{1b}\"9")), record(0xfe, None)];
        // Left by a crash, and readable for everybody.
        std::fs::write(folder.path().join("paired-phones.json.new"), "x").unwrap();
        list.write(&phones).unwrap();
        assert_eq!(list.read(), Ok(phones.to_vec()));
        let mode = std::fs::metadata(&list.0).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        #[cfg(target_os = "macos")]
        {
            let name = c"com.apple.metadata:com_apple_backup_excludeItem";
            let mut mark = [0; 200];
            assert!(rustix::fs::getxattr(&list.0, name, &mut mark).unwrap() > 0);
        }
    }

    #[test]
    fn a_list_that_cannot_be_trusted_lets_nobody_in() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(LIST);
        let list = List(path.clone());
        list.write(&[record(1, None)]).unwrap();
        let good = std::fs::read_to_string(&path).unwrap();
        let damaged = Err(WifiError::Damaged(path.clone()));
        let short = good.replace(&"01".repeat(16), &"01".repeat(15));
        let sign = good.replace(&"01".repeat(16), &"+1".repeat(16));
        for text in ["", "{", "[]", &good[..good.len() - 3], &short, &sign] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(list.read(), damaged, "{text}");
        }
        std::fs::write(&path, b"\xff").unwrap();
        assert_eq!(list.read(), damaged);
        std::fs::write(&path, r#"{"version":2,"phones":"other"}"#).unwrap();
        assert_eq!(list.read(), Err(WifiError::Newer));

        std::fs::write(&path, &good).unwrap();
        let everybody = std::fs::Permissions::from_mode(0o666);
        std::fs::set_permissions(&path, everybody).unwrap();
        assert_eq!(list.read(), Err(WifiError::NotSafe(path.clone())));
        let elsewhere = folder.path().join("elsewhere");
        std::fs::rename(&path, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert!(list.read().is_err());
    }

    #[test]
    fn only_one_listens_and_nothing_does_without_a_reason() {
        let support = tempfile::tempdir().unwrap();
        let new = || Wifi::new(Some(support.path()), Arc::new(|_| {}));
        let mut first = new();
        // Reading leaves nothing behind.
        assert!(!support.path().join(FOLDER).exists());
        first.start().unwrap();
        assert_eq!(first.desk().unwrap().port(), None);
        let mut second = new();
        assert_eq!(second.start(), Err(WifiError::InUse));
        assert!(second.is_busy());
        drop(first);
        second.start().unwrap();
        assert!(!second.is_busy());
        assert_eq!(
            Wifi::new(None, Arc::new(|_| {})).start(),
            Err(WifiError::NoHome)
        );
    }

    #[test]
    fn a_program_that_is_being_started_does_not_keep_the_lock() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let lock = Lock(file.reopen().unwrap());
        lock.0.try_lock().unwrap();
        let copy = lock.0.try_clone().unwrap();
        let other = file.reopen().unwrap();
        assert!(other.try_lock().is_err());
        drop(lock);
        other.try_lock().unwrap();
        drop(copy);
    }

    #[test]
    fn a_phone_that_another_window_has_removed_is_gone() {
        let support = tempfile::tempdir().unwrap();
        let new = || Wifi::new(Some(support.path()), Arc::new(|_| {}));
        let folder = support.path().join(FOLDER);
        std::fs::create_dir(&folder).unwrap();
        let phones = [record(1, Some("One")), record(3, Some("Two"))];
        List(folder.join(LIST)).write(&phones).unwrap();
        let mut old = new();
        assert_eq!(old.known(), phones);
        let mut other = new();
        other.start().unwrap();
        assert!(other.remove(&[1; 16]));
        assert_eq!(other.known(), &phones[1..]);
        // As if a phone were still being added when it ends.
        let late = Arc::clone(&other.running.as_ref().unwrap().app);
        drop(other);
        assert!(!late.save(&phones[0]) && !late.forget(&[3; 16]));
        old.start().unwrap();
        assert_eq!(old.known(), &phones[1..]);
    }
}
