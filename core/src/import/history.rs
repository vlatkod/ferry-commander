// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The file that remembers every imported photo.
//!
//! The terminal app and the Homebrew version of the Mac app use the same file, also at the
//! same time. Each line stands for one photo. Lines are only ever added, so the file is
//! as large as the number of photos needs, and one app can go on reading where it stopped
//! when the other one has added something.
//!
//! A line looks like `1 0123456789abcdef {…}`:
//!
//! - The first number is the oldest format that a reader has to know. A newer version of an
//!   app can add fields or other kinds of lines without changing it. Older versions then
//!   ignore them and leave them as they are. It goes up only if ignoring something would be
//!   wrong. An app that finds a higher number than it knows touches nothing.
//! - The second one is a checksum of the rest, including the first number. How it is
//!   calculated must never change.
//!
//! There is a second kind of line, `{"paired":…,"answer":…}`. It says whether a phone that was
//! paired over Wi-Fi is one that was connected with a cable. The last one about a phone counts.
//! It only links the two: each photo stays remembered for the connection it came from, so the
//! answer can be changed without losing anything. Version 1.0 ignores these lines.
//!
//! Whoever reads or writes holds a lock on the file. It is only held for a moment.
//!
//! - A line that was cut off by a crash is ignored, and removed before the next one is
//!   added. Nobody was told that this photo is remembered.
//! - Other damaged lines are ignored too. Their photos are offered again. Before the next
//!   line is added, the readable ones go to a new file, and the damaged one gets another name.
//!
//! The file holds names and serial numbers, so only the user can read it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs::{DirBuilder, File, TryLockError};
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use crate::device::stable_hash;
use crate::mac_folder::flush;
use crate::steps::step;
use crate::{DateTime, DeviceId, Storage};

/// The oldest format that readers of this version's lines have to know. See above.
const FORMAT: u32 = 1;

/// In the folder "Application Support" of the user, and on purpose not in the one of the Mac
/// app: Homebrew removes that with `brew uninstall --zap`, although the terminal app may
/// still need the history.
const FOLDER: &str = "cc.alwayscompile.ferrycommander-import-history";
const NAME: &str = "imported.jsonl";

/// Longer than any line that this version writes, in bytes.
const MAX_LINE: u64 = 1024 * 1024;

/// A bad end is only taken for a line that was cut off if it isn't longer than this.
/// Anything else is kept.
const MAX_CUT_OFF: u64 = 8 * 1024;

/// The lock is held for milliseconds. An app that was halted in just that moment must not
/// block the others for ever.
const LOCK_LIMIT: Duration = Duration::from_secs(10);
const LOCK_RETRY: Duration = Duration::from_millis(5);

const PRIVATE: Mode = Mode::from_raw_mode(0o600);

/// Why the import history can't be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HistoryError {
    /// Another app holds it for much longer than it should. Trying again may work.
    #[error("in use")]
    InUse,
    /// A newer version of an app has added something that this version can't understand. It
    /// has to be updated.
    #[error("saved by a newer version")]
    Newer,
    /// The file can't be read or written, for example because the disk is full.
    #[error("disk error: {detail}")]
    Disk {
        /// Technical detail for logs. It holds no names.
        detail: String,
    },
}

impl From<std::io::Error> for HistoryError {
    fn from(error: std::io::Error) -> Self {
        Self::Disk {
            detail: error.kind().to_string(),
        }
    }
}

impl From<Errno> for HistoryError {
    fn from(error: Errno) -> Self {
        std::io::Error::from(error).into()
    }
}

/// Remembers which photos were imported.
///
/// All apps that are given the same folder share it. They can use it at the same time.
pub struct ImportHistory {
    folder: PathBuf,
    known: Mutex<Known>,
}

impl fmt::Debug for ImportHistory {
    /// Leaves out what is in it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportHistory").finish_non_exhaustive()
    }
}

/// A storage of a phone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    device: String,
    /// The number of a storage changes, so it is recognised by what it is.
    storage: (String, bool, u64),
    /// If two phones have the same ID but another model, they are different ones. `None` if
    /// the phone didn't say.
    model: Option<String>,
}

impl Place {
    pub(crate) fn new(device: &DeviceId, model: Option<&String>, storage: &Storage) -> Self {
        Self {
            device: device.key().into(),
            storage: (storage.name.clone(), storage.removable, storage.capacity),
            model: model.cloned(),
        }
    }

    /// Whether it can be the same one.
    pub(crate) fn is(&self, other: &Self) -> bool {
        let models = self.model.as_ref().zip(other.model.as_ref());
        (&self.device, &self.storage) == (&other.device, &other.storage)
            && models.is_none_or(|(a, b)| a == b)
    }
}

/// One version of a photo on a storage.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Photo {
    path: String,
    size: u64,
    modified: String,
}

impl Photo {
    /// `None` without a date. The next photo with this name could have the same size, as
    /// all RAW files of some cameras do.
    pub(crate) fn new(path: String, size: u64, modified: Option<DateTime>) -> Option<Self> {
        let DateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
            utc_offset_minutes: offset,
        } = modified?;
        let offset = offset.map_or(String::new(), |offset| format!("{offset:+}"));
        Some(Self {
            path,
            size,
            modified: format!(
                "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{offset}"
            ),
        })
    }
}

/// The opposite of what [`Photo::new`] writes.
fn read_date(text: &str) -> Option<DateTime> {
    let (shown, offset) = text.split_at_checked(19)?;
    let part = |from: usize| shown.get(from..from + 2)?.parse().ok();
    let offset = match offset {
        "" => None,
        offset => Some(offset.parse().ok()?),
    };
    Some(DateTime::new(
        (shown.get(..4)?.parse().ok()?, part(5)?, part(8)?),
        (part(11)?, part(14)?, part(17)?),
        offset,
    ))
}

/// Whether a phone that was paired over Wi-Fi is one that was connected with a cable before. Only
/// its owner can say that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamePhone {
    /// It is this one.
    Yes {
        /// The ID of the phone over the cable.
        cable: DeviceId,
        /// Its model name there.
        model: Option<String>,
    },
    /// It is none of them. Nobody asks again.
    No,
    /// Nobody has answered yet, or the answer was taken back.
    Unknown,
}

/// A phone that photos were imported from over the cable, to ask whether it is the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct KnownPhone {
    /// Its ID over the cable.
    pub id: DeviceId,
    /// Its model name. This is untrusted text.
    pub model: Option<String>,
    /// How many photos and videos of it are remembered.
    pub photos: usize,
    /// When the last one was imported. `None` if that was with version 1.0, which didn't note it.
    pub last_import: Option<SystemTime>,
    /// The date of the newest photo among them, for phones without `last_import`.
    pub newest_photo: Option<DateTime>,
}

#[cfg(feature = "stand-ins")]
impl KnownPhone {
    /// A phone that nothing was imported from, with an ID from
    /// [`DeviceId::stand_in`].
    #[must_use]
    pub fn stand_in(id: DeviceId, model: &str, photos: usize) -> Self {
        Self {
            id,
            model: Some(model.to_owned()),
            photos,
            last_import: None,
            newest_photo: None,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Word {
    Same,
    Different,
    Open,
}

/// The line with an answer. It must never look like a [`Line`].
#[derive(Serialize, Deserialize)]
struct AnswerLine {
    paired: String,
    answer: Word,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cable_model: Option<String>,
}

impl AnswerLine {
    fn new(paired: &str, answer: &SamePhone) -> Self {
        let (word, cable, cable_model) = match answer {
            SamePhone::Yes { cable, model } => {
                (Word::Same, Some(cable.key().into()), model.clone())
            }
            SamePhone::No => (Word::Different, None, None),
            SamePhone::Unknown => (Word::Open, None, None),
        };
        Self {
            paired: paired.into(),
            answer: word,
            cable,
            cable_model,
        }
    }

    /// `None` if it makes no sense.
    fn split(self) -> Option<(String, SamePhone)> {
        let answer = match self.answer {
            Word::Same => SamePhone::Yes {
                cable: Some(DeviceId::new(self.cable?)).filter(is_cable)?,
                model: self.cable_model,
            },
            Word::Different => SamePhone::No,
            Word::Open => SamePhone::Unknown,
        };
        let is_paired = DeviceId::new(self.paired.clone()).is_paired();
        is_paired.then_some((self.paired, answer))
    }

    fn text(&self) -> Result<String, HistoryError> {
        let json = serde_json::to_string(self).map_err(std::io::Error::from)?;
        Ok(line(FORMAT, &json))
    }
}

/// Whether a phone that has this name over the cable can be this model.
///
/// Many makers use the model for both. All phones of Samsung are called `SAMSUNG_Android` over the
/// cable, so a name with "Android" in it says nothing about the model.
fn can_be_model(cable: &str, model: &str) -> bool {
    let plain = |name: &str| -> String {
        let letters = name.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let (cable, model) = (plain(cable), plain(model));
    cable.is_empty() || cable == model || cable.contains("android")
}

/// Whether this ID belongs to a phone over the cable, and not only to a USB port.
fn is_cable(id: &DeviceId) -> bool {
    id.is_lasting() && !id.is_paired()
}

/// What a line says. Unknown fields are ignored.
#[derive(Serialize, Deserialize)]
struct Line {
    device: String,
    model: Option<String>,
    storage: String,
    removable: bool,
    capacity: u64,
    path: String,
    size: u64,
    modified: String,
    /// When it was imported, in seconds since 1970. Since version 1.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    imported: Option<u64>,
}

impl Line {
    fn new(place: &Place, photo: &Photo, imported: Option<u64>) -> Self {
        let (storage, removable, capacity) = place.storage.clone();
        let Photo {
            path,
            size,
            modified,
        } = photo.clone();
        Self {
            device: place.device.clone(),
            model: place.model.clone(),
            storage,
            removable,
            capacity,
            path,
            size,
            modified,
            imported,
        }
    }

    fn split(self) -> (Place, Photo) {
        let place = Place {
            device: self.device,
            storage: (self.storage, self.removable, self.capacity),
            model: self.model,
        };
        let photo = Photo {
            path: self.path,
            size: self.size,
            modified: self.modified,
        };
        (place, photo)
    }

    fn text(&self) -> Result<String, HistoryError> {
        let json = serde_json::to_string(self).map_err(std::io::Error::from)?;
        Ok(line(FORMAT, &json))
    }
}

fn line(format: u32, json: &str) -> String {
    let hash = stable_hash(&format!("{format} {json}"));
    format!("{format} {hash:016x} {json}\n")
}

enum Found {
    Photo(Line),
    Answer(String, SamePhone),
    /// Something that a newer version has added, and that this one may ignore.
    Other,
    Newer,
    Bad,
}

/// Reads a line with its line break.
fn read_line(line: &[u8]) -> Found {
    let parts = || {
        let line = std::str::from_utf8(line).ok()?.strip_suffix('\n')?;
        let (format, rest) = line.split_once(' ')?;
        let (hash, json) = rest.split_once(' ')?;
        let is_whole = hash == format!("{:016x}", stable_hash(&format!("{format} {json}")));
        is_whole.then_some((format.parse::<u32>().ok()?, json))
    };
    match parts() {
        None => Found::Bad,
        Some((format, _)) if format > FORMAT => Found::Newer,
        Some((_, json)) => serde_json::from_str(json).map_or_else(
            |_| {
                let answer = serde_json::from_str::<AnswerLine>(json).ok();
                let answer = answer.and_then(AnswerLine::split);
                answer.map_or(Found::Other, |(paired, answer)| {
                    Found::Answer(paired, answer)
                })
            },
            Found::Photo,
        ),
    }
}

/// The photos of one storage.
#[derive(Default)]
struct Photos {
    /// By path, with the size and the date.
    paths: HashMap<String, Vec<(u64, String)>>,
    last_import: Option<u64>,
}

impl Photos {
    fn versions(&self, photo: &Photo) -> impl Iterator<Item = &str> {
        let versions = self.paths.get(&photo.path).into_iter().flatten();
        let versions = versions.filter(|(size, _)| *size == photo.size);
        versions.map(|(_, modified)| &**modified)
    }

    fn contains(&self, photo: &Photo) -> bool {
        self.versions(photo).any(|date| date == photo.modified)
    }

    /// Like [`contains`](Self::contains), for a photo that another connection has reported.
    fn can_contain(&self, photo: &Photo, is_on_card: bool) -> bool {
        let Some(wanted) = read_date(&photo.modified) else {
            return false;
        };
        let mut dates = self.versions(photo).filter_map(read_date);
        dates.any(|date| date.can_be(wanted, is_on_card))
    }

    fn insert(&mut self, photo: Photo) {
        if !self.contains(&photo) {
            let versions = self.paths.entry(photo.path).or_default();
            versions.push((photo.size, photo.modified));
        }
    }

    fn iter(&self) -> impl Iterator<Item = Photo> + '_ {
        self.paths.iter().flat_map(|(path, versions)| {
            versions.iter().map(|(size, modified)| Photo {
                path: path.clone(),
                size: *size,
                modified: modified.clone(),
            })
        })
    }
}

/// What was read so far.
#[derive(Default)]
struct Known {
    /// The number of the file. If there is another one, everything is read again.
    file: Option<(u64, u64)>,
    /// The end of the last line that makes sense.
    len: u64,
    photos: HashMap<Place, Photos>,
    /// By the ID of the paired phone, also if the answer was taken back.
    answers: BTreeMap<String, SamePhone>,
    is_damaged: bool,
}

impl Known {
    /// Whether there is a line for exactly this photo.
    fn contains(&self, place: &Place, photo: &Photo) -> bool {
        let mut same = self.photos.iter().filter(|(known, _)| known.is(place));
        same.any(|(_, photos)| photos.contains(photo))
    }

    /// Whether this photo was imported, over whichever connection of the phone.
    fn is_imported(&self, place: &Place, photo: &Photo) -> bool {
        let is_card = place.storage.1;
        let mut linked = self.photos.iter().filter(|(known, _)| {
            // The name and the size of a storage can be reported differently.
            known.storage.1 == is_card && self.are_linked(known, place)
        });
        self.contains(place, photo) || linked.any(|(_, photos)| photos.can_contain(photo, is_card))
    }

    /// Whether these are one phone, and at least one of them was reached over Wi-Fi. Over the
    /// cable, everything has to be equal.
    fn are_linked(&self, a: &Place, b: &Place) -> bool {
        let is_wifi = |place: &Place| DeviceId::new(place.device.clone()).is_paired();
        if !is_wifi(a) && !is_wifi(b) {
            return false;
        }
        let ((a, model_a), (b, model_b)) = (self.phone_of(a), self.phone_of(b));
        a == b && model_a.zip(model_b).is_none_or(|(a, b)| a == b)
    }

    /// The phone that this is, as its owner says, and its model if that matters.
    fn phone_of<'a>(&'a self, place: &'a Place) -> (&'a str, Option<&'a String>) {
        match self.answers.get(&place.device) {
            Some(SamePhone::Yes { cable, model }) => (cable.key(), model.as_ref()),
            // Its random ID says enough.
            _ if DeviceId::new(place.device.clone()).is_paired() => (&place.device, None),
            _ => (&place.device, place.model.as_ref()),
        }
    }

    /// The phones that can be this model and that photos were imported from over the cable, the
    /// latest first.
    fn phones(&self, model: &str) -> Vec<KnownPhone> {
        // Two models with the same serial number are two phones.
        let mut phones: BTreeMap<(&str, Option<&str>), KnownPhone> = BTreeMap::new();
        for (place, photos) in &self.photos {
            let id = DeviceId::new(place.device.clone());
            let is_model = place
                .model
                .as_deref()
                .is_none_or(|name| can_be_model(name, model));
            if !is_model || !is_cable(&id) {
                continue;
            }
            let key = (&*place.device, place.model.as_deref());
            let phone = phones.entry(key).or_insert(KnownPhone {
                id,
                model: place.model.clone(),
                photos: 0,
                last_import: None,
                newest_photo: None,
            });
            let last = photos.last_import.map(Duration::from_secs);
            let last = last.and_then(|last| UNIX_EPOCH.checked_add(last));
            phone.last_import = phone.last_import.max(last);
            for (_, modified) in photos.paths.values().flatten() {
                phone.photos += 1;
                phone.newest_photo = phone.newest_photo.max(read_date(modified));
            }
        }
        let mut phones: Vec<_> = phones.into_values().collect();
        phones.sort_by_key(|phone| std::cmp::Reverse((phone.last_import, phone.newest_photo)));
        phones
    }

    /// Reads what was added since the last time. Changes nothing in the file.
    fn update(&mut self, file: &File) -> Result<(), HistoryError> {
        let stat = rustix::fs::fstat(file)?;
        let number = identity(&stat);
        let size = u64::try_from(stat.st_size).unwrap_or(0);
        if self.file != Some(number) || size < self.len {
            *self = Self {
                file: Some(number),
                ..Self::default()
            };
        }
        let mut bad = (0, 0);
        // One that a crash has cut off has no end.
        let mut is_whole = false;
        let mut position = self.len;
        read_lines(file, self.len, |line| {
            position += line.len() as u64;
            let found = read_line(line);
            // Only the end can be missing after a crash, but not the middle. This comes first,
            // because an answer that follows counts.
            if !matches!(found, Found::Bad) && std::mem::take(&mut bad) != (0, 0) {
                self.note_damage();
            }
            match found {
                Found::Newer => return Err(HistoryError::Newer),
                Found::Bad => {
                    bad = (bad.0 + 1, bad.1 + line.len() as u64);
                    is_whole |= line.ends_with(b"\n");
                    return Ok(());
                }
                Found::Photo(line) => {
                    let imported = line.imported;
                    let (place, photo) = line.split();
                    let photos = self.photos.entry(place).or_default();
                    photos.last_import = photos.last_import.max(imported);
                    photos.insert(photo);
                }
                Found::Answer(paired, answer) => {
                    self.answers.insert(paired, answer);
                }
                Found::Other => {}
            }
            self.len = position;
            Ok(())
        })?;
        if bad.0 > 1 || bad.1 > MAX_CUT_OFF || is_whole && bad.0 > 0 {
            self.note_damage();
        }
        Ok(())
    }

    /// Something can't be read. It could have been a line that took an answer back, so a phone
    /// counts as another one until its owner is asked again. Otherwise photos could be hidden.
    fn note_damage(&mut self) {
        self.is_damaged = true;
        for answer in self.answers.values_mut() {
            if matches!(answer, SamePhone::Yes { .. }) {
                *answer = SamePhone::Unknown;
            }
        }
    }
}

fn read_lines(
    file: &File,
    from: u64,
    mut read: impl FnMut(&[u8]) -> Result<(), HistoryError>,
) -> Result<(), HistoryError> {
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    reader.seek(SeekFrom::Start(from))?;
    let mut line = Vec::new();
    loop {
        line.clear();
        // A line that is too long is read in pieces, and none of them makes sense.
        let mut piece = (&mut reader).take(MAX_LINE);
        if piece.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        read(&line)?;
    }
}

#[allow(
    clippy::unnecessary_cast,
    clippy::cast_sign_loss,
    reason = "the types depend on the system"
)]
fn identity(stat: &rustix::fs::Stat) -> (u64, u64) {
    (stat.st_dev as u64, stat.st_ino as u64)
}

impl ImportHistory {
    /// The history that belongs to this folder "Application Support". Nothing is read or
    /// created yet.
    ///
    /// The terminal app and the Homebrew version of the Mac app give
    /// `~/Library/Application Support` and so share one. In the sandbox of the App Store
    /// version, that folder is inside its container, so it has a history of its own.
    #[must_use]
    pub fn new(application_support: &Path) -> Self {
        Self {
            folder: application_support.join(FOLDER),
            known: Mutex::default(),
        }
    }

    /// Where the file is, or would be.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.folder.join(NAME)
    }

    /// Which of these photos were imported, and whether the file is damaged. Changes
    /// nothing on the disk.
    pub(crate) fn contains(
        &self,
        photos: &[(&Place, Option<Photo>)],
    ) -> Result<(Vec<bool>, bool), HistoryError> {
        self.read(|known| {
            let photos = photos.iter().map(|(place, photo)| {
                let photo = photo.as_ref();
                photo.is_some_and(|photo| known.is_imported(place, photo))
            });
            (photos.collect(), known.is_damaged)
        })
    }

    /// Finds out whether photos can be remembered, before one is copied.
    pub(crate) fn check_writable(&self) -> Result<(), HistoryError> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((file, _)) = self.open(true)? else {
            return Err(Errno::NOENT.into());
        };
        known.update(&file)
    }

    /// Remembers a photo. **Only for one whose copy was checked.** It is on the disk when
    /// this returns.
    pub(crate) fn add(&self, place: &Place, photo: &Photo) -> Result<(), HistoryError> {
        self.add_all(&[(place, photo)])
    }

    /// Like [`add`](Self::add), but waits only once for the disk. After an error, none of
    /// them counts as remembered.
    pub(crate) fn add_all(&self, photos: &[(&Place, &Photo)]) -> Result<(), HistoryError> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.ok().map(|now| now.as_secs());
        self.append(|known| {
            // Only what this very connection has brought counts here. So nothing is missing if
            // the answer about the same phone is taken back.
            let is_new = |(place, photo): &&(&Place, &Photo)| !known.contains(place, photo);
            let new: HashSet<_> = photos.iter().filter(is_new).copied().collect();
            let lines = new.into_iter();
            lines
                .map(|(place, photo)| Line::new(place, photo, now).text())
                .collect()
        })
    }

    /// What is known about whether paired phones are ones that were connected with a cable.
    ///
    /// # Errors
    ///
    /// Returns an error if the history can't be read.
    pub fn same_phones(&self) -> Result<Vec<(DeviceId, SamePhone)>, HistoryError> {
        self.read(|known| {
            let answers = known.answers.iter();
            let answers = answers.filter(|(_, answer)| **answer != SamePhone::Unknown);
            let answers = answers.map(|(id, answer)| (DeviceId::new(id.clone()), answer.clone()));
            answers.collect()
        })
    }

    /// The phones that can be this model and that photos were imported from over the cable, the
    /// one with the last import first. Empty if the model isn't known.
    ///
    /// # Errors
    ///
    /// Returns an error if the history can't be read.
    pub fn known_phones(&self, model: Option<&str>) -> Result<Vec<KnownPhone>, HistoryError> {
        self.read(|known| model.map_or(Vec::new(), |model| known.phones(model)))
    }

    /// Remembers what the owner of a paired phone has said. It is on the disk when this returns.
    /// An app with a [`Queue`](crate::Queue) uses
    /// [`Queue::set_same_phone`](crate::Queue::set_same_phone) instead.
    ///
    /// Nothing happens if the first ID isn't one from pairing, or if the phone with the cable has
    /// no lasting ID.
    ///
    /// # Errors
    ///
    /// Returns an error if it couldn't be saved. The earlier answer counts then.
    pub fn set_same_phone(
        &self,
        paired: &DeviceId,
        answer: &SamePhone,
    ) -> Result<(), HistoryError> {
        let is_possible = match answer {
            SamePhone::Yes { cable, .. } => is_cable(cable),
            SamePhone::No | SamePhone::Unknown => true,
        };
        if !paired.is_paired() || !is_possible {
            return Ok(());
        }
        self.append(|known| {
            let before = known.answers.get(paired.key());
            if before.unwrap_or(&SamePhone::Unknown) == answer {
                return Ok(String::new());
            }
            AnswerLine::new(paired.key(), answer).text()
        })
    }

    /// Reads what is new in the file, and then something of it.
    fn read<T>(&self, what: impl FnOnce(&Known) -> T) -> Result<T, HistoryError> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        match self.open(false)? {
            Some((file, _)) => known.update(&file)?,
            None => *known = Known::default(),
        }
        Ok(what(&known))
    }

    /// Adds lines. After an error, none of them counts.
    fn append(
        &self,
        lines: impl FnOnce(&Known) -> Result<String, HistoryError>,
    ) -> Result<(), HistoryError> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((mut file, folder)) = self.open(true)? else {
            return Err(Errno::NOENT.into());
        };
        known.update(&file)?;
        let lines = lines(&known)?;
        if lines.is_empty() {
            return Ok(());
        }
        crate::steps::queue_disk()?;
        if known.is_damaged {
            file = repair(&file, &folder, &known)?;
            known.update(&file)?;
        }
        // What follows was cut off by a crash.
        file.set_len(known.len)?;
        step("about to remember a photo");
        let added = file.write_all_at(lines.as_bytes(), known.len);
        let added = added.map_err(HistoryError::from);
        if let Err(error) = added.and_then(|()| Ok(flush(&file)?)) {
            // So that nothing counts that was reported as failed.
            let _ = file.set_len(known.len);
            return Err(error);
        }
        if known.len == 0 {
            // The name of a new file.
            flush(&folder)?;
        }
        step("a photo is remembered");
        // It is saved. If it can't be read now, it is read the next time.
        let _ = known.update(&file);
        Ok(())
    }

    /// Opens and locks the file, and opens its folder. `None` if there is none and nothing
    /// is to be written.
    fn open(&self, writes: bool) -> Result<Option<(File, File)>, HistoryError> {
        let mut flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        flags |= if writes {
            OFlags::RDWR | OFlags::CREATE
        } else {
            OFlags::RDONLY
        };
        let begin = Instant::now();
        loop {
            let opened = self.open_folder(writes).and_then(|folder| {
                let file = rustix::fs::openat(&folder, NAME, flags, PRIVATE)?;
                Ok((folder, File::from(file)))
            });
            let (folder, file) = match opened {
                Ok(opened) => opened,
                Err(Errno::NOENT) if !writes => return Ok(None),
                // On APFS also if another app creates the file at this very moment.
                Err(Errno::NOENT) if begin.elapsed() <= LOCK_LIMIT => {
                    thread::sleep(LOCK_RETRY);
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let stat = rustix::fs::fstat(&file)?;
            if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
                return Err(Errno::INVAL.into());
            }
            step("the history is open");
            match file.try_lock() {
                Ok(()) => {
                    // Another app may have replaced a damaged file meanwhile.
                    let named = rustix::fs::statat(&folder, NAME, AtFlags::SYMLINK_NOFOLLOW);
                    if named.is_ok_and(|named| identity(&named) == identity(&stat)) {
                        if writes && !(Mode::from_raw_mode(stat.st_mode) - PRIVATE).is_empty() {
                            // Restored from a backup, for example.
                            rustix::fs::fchmod(&file, PRIVATE)?;
                        }
                        return Ok(Some((file, folder)));
                    }
                }
                Err(TryLockError::WouldBlock) => {}
                // Without a lock, two apps could overwrite each other's lines.
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
            if begin.elapsed() > LOCK_LIMIT {
                return Err(HistoryError::InUse);
            }
            thread::sleep(LOCK_RETRY);
        }
    }

    fn open_folder(&self, writes: bool) -> Result<File, Errno> {
        if writes {
            let mut builder = DirBuilder::new();
            let created = builder.recursive(true).mode(0o700).create(&self.folder);
            created.map_err(|error| Errno::from_io_error(&error).unwrap_or(Errno::IO))?;
        }
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        rustix::fs::openat(CWD, &self.folder, flags, Mode::empty()).map(File::from)
    }
}

/// Puts everything readable from a damaged file into a new one, and keeps the damaged one
/// under another name. Both are complete at every moment. The new one is locked too.
///
/// What is `known` was readable once, so it is added if its line isn't readable any more.
fn repair(damaged: &File, folder: &File, known: &Known) -> Result<File, HistoryError> {
    let new = format!("{NAME}.new");
    // Left over from a crash. Whoever holds the lock may delete it.
    match rustix::fs::unlinkat(folder, &*new, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => {}
        Err(error) => return Err(error.into()),
    }
    let flags = OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file = File::from(rustix::fs::openat(folder, &*new, flags, PRIVATE)?);
    file.lock()?;
    let mut writer = BufWriter::new(&file);
    read_lines(damaged, 0, |line| {
        if !matches!(read_line(line), Found::Bad) {
            writer.write_all(line)?;
        }
        Ok(())
    })?;
    writer.flush()?;
    let mut readable = Known::default();
    readable.update(&file)?;
    for (place, photos) in &known.photos {
        for photo in photos.iter() {
            if !readable.contains(place, &photo) {
                let line = Line::new(place, &photo, photos.last_import);
                writer.write_all(line.text()?.as_bytes())?;
            }
        }
    }
    for (paired, answer) in &known.answers {
        if readable.answers.get(paired) != Some(answer) {
            writer.write_all(AnswerLine::new(paired, answer).text()?.as_bytes())?;
        }
    }
    writer.flush()?;
    drop(writer);
    flush(&file)?;
    step("a new history is there");
    for number in 1.. {
        let aside = format!("{NAME}.damaged-{number}");
        match rustix::fs::linkat(folder, NAME, folder, &*aside, AtFlags::empty()) {
            Ok(()) => break,
            Err(Errno::EXIST) if number < 1000 => {}
            Err(error) => return Err(error.into()),
        }
    }
    step("the damaged history has another name");
    rustix::fs::renameat(folder, &*new, folder, NAME)?;
    flush(folder)?;
    Ok(file)
}

#[cfg(test)]
mod tests;
