// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Looks for photos and videos that weren't imported yet. Only reads.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use jiff::Timestamp;
use jiff::civil;
use jiff::tz::Offset;

use super::{
    HistoryError, ImportError, ImportHistory, ImportItem, ImportKind, ImportPlan, KnownPhone,
    Photo, Place,
};
use crate::pull::MAX_DEPTH;
use crate::{
    DateTime, DeviceId, DevicePath, Entry, EntryKind, IncompleteFolder, PullError, Session, Stop,
    StorageId,
};

/// All cameras put their photos here, usually into a folder such as `Camera` or `100ANDRO`.
const CAMERA: &str = "DCIM";

const PHOTOS: &[&str] = &[
    "3fr", "arw", "avif", "bmp", "cr2", "cr3", "crw", "dng", "gif", "gpr", "heic", "heif", "hif",
    "iiq", "insp", "jfif", "jp2", "jpe", "jpeg", "jpg", "jxl", "mpo", "nef", "nrw", "orf", "pef",
    "png", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "tif", "tiff", "webp", "x3f",
];

const VIDEOS: &[&str] = &[
    "3g2", "3gp", "3gpp", "avi", "insv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts",
    "qt", "ts", "webm", "wmv",
];

/// A photo and its RAW version are written one after the other. If their dates are further
/// apart than this many seconds, only their names are the same.
const TOGETHER: i64 = 60 * 60;

impl ImportHistory {
    /// Finds the photos and videos in the camera folder of a phone that aren't in this
    /// history. An app with a [`Queue`](crate::Queue) uses
    /// [`Queue::find_new_photos`](crate::Queue::find_new_photos) instead.
    ///
    /// The camera folder is `DCIM` with everything in it, on every storage. Hidden files and
    /// folders are left out: they hold small previews, videos that are still being recorded,
    /// and what the user has deleted. A file that belongs to a photo by its name comes along.
    ///
    /// Only a photo with the same path, size and date as an imported one, on the same phone
    /// and storage, counts as imported. If its owner has said that a paired phone is one with a
    /// cable, the photos of both count, see [`SamePhone`](crate::SamePhone).
    ///
    /// `model` is [`Device::name`](crate::Device::name). Nothing is changed, on the phone or
    /// on the Mac. Reading the history blocks the thread for a moment.
    ///
    /// # Errors
    ///
    /// Returns an error if the history can't be read, the phone can't be used any more, or it
    /// was stopped. For folders that can't be read, see
    /// [`ImportPlan::incomplete_folders`].
    pub async fn find_new(
        &self,
        session: &Arc<Session>,
        model: Option<&str>,
        stop: &Stop,
    ) -> Result<ImportPlan, ImportError> {
        // Reading the phone can take a while, so a problem here comes first.
        self.contains(&[])?;
        let mut plan = ImportPlan {
            device: session.device().clone(),
            own: session.own_id().clone(),
            model: model.map(Into::into),
            could_be: Vec::new(),
            storages: session.storages().await?,
            items: Vec::new(),
            incomplete_folders: Vec::new(),
            imported: 0,
            waiting: 0,
            others: 0,
            is_history_damaged: false,
        };
        let mut found = Vec::new();
        for storage in &plan.storages {
            let mut search = Search {
                session,
                storage: storage.id,
                stop,
                problems: &mut plan.incomplete_folders,
                others: &mut plan.others,
            };
            let mut items = search.run().await?;
            items.sort_by(|a, b| a.0.cmp(&b.0));
            let place = Place::new(&plan.own, plan.model.as_ref(), storage);
            found.push((place, items));
        }

        let photos = found.iter().flat_map(|(place, items)| {
            let items = items.iter();
            items.map(move |(_, item)| (place, item.photo()))
        });
        let (is_known, is_damaged) = self.contains(&photos.collect::<Vec<_>>())?;
        let items = found.into_iter().flat_map(|(_, items)| items);
        for ((_, item), is_known) in items.zip(is_known) {
            if is_known {
                plan.imported += 1;
            } else {
                plan.items.push(item);
            }
        }
        plan.is_history_damaged = is_damaged;
        plan.could_be = self.could_be(&plan.own, model)?;
        Ok(plan)
    }
}

impl ImportHistory {
    /// The phones that a paired one could be. Empty if its owner has said something about it.
    fn could_be(
        &self,
        own: &DeviceId,
        model: Option<&str>,
    ) -> Result<Vec<KnownPhone>, HistoryError> {
        let is_answered = |(id, _): &(DeviceId, _)| id == own;
        if !own.is_paired() || self.same_phones()?.iter().any(is_answered) {
            return Ok(Vec::new());
        }
        self.known_phones(model)
    }
}

impl ImportItem {
    /// `None` without a date.
    pub(crate) fn photo(&self) -> Option<Photo> {
        Photo::new(self.path.to_string(), self.size, self.modified)
    }
}

/// Puts the oldest first, and what belongs together next to each other.
type Order = (Option<Timestamp>, String, String, Reverse<bool>, String);

struct Search<'a> {
    session: &'a Arc<Session>,
    storage: StorageId,
    stop: &'a Stop,
    problems: &'a mut Vec<IncompleteFolder>,
    others: &'a mut usize,
}

impl Search<'_> {
    async fn run(&mut self) -> Result<Vec<(Order, ImportItem)>, ImportError> {
        let top = DevicePath::top();
        let is_camera = |entry: &Entry| {
            entry.kind == EntryKind::Folder && entry.name.eq_ignore_ascii_case(CAMERA)
        };
        let mut cameras = self.read(&top).await?;
        cameras.retain(is_camera);
        let mut waiting = self.children(&top, cameras);
        let mut found = Vec::new();
        while let Some(folder) = waiting.pop() {
            if folder.components().count() > MAX_DEPTH {
                self.note(&folder, PullError::TooDeep);
                continue;
            }
            let entries = self.read(&folder).await?;
            let entries = entries.into_iter();
            let entries = entries.filter(|entry| !entry.name.starts_with('.'));
            let is_folder = |entry: &Entry| entry.kind == EntryKind::Folder;
            let (folders, files) = entries.partition(is_folder);
            waiting.extend(self.children(&folder, folders));
            self.add_files(&folder, files, &mut found);
        }
        Ok(found)
    }

    fn note(&mut self, folder: &DevicePath, reason: PullError) {
        let folder = folder.clone();
        self.problems.push(IncompleteFolder { folder, reason });
    }

    fn children(&mut self, folder: &DevicePath, entries: Vec<Entry>) -> Vec<DevicePath> {
        let children = entries.into_iter().filter_map(|entry| {
            let child = folder.child(&entry.name);
            if child.is_err() {
                self.note(folder, PullError::NameNotAllowed);
            }
            child.ok()
        });
        children.collect()
    }

    /// Reads a folder as far as possible, and notes if something is missing.
    async fn read(&mut self, folder: &DevicePath) -> Result<Vec<Entry>, ImportError> {
        let mut entries = Vec::new();
        let read = async {
            let mut listing = self.session.list(self.storage, folder).await?;
            while let Some(page) = listing.next_page().await? {
                entries.extend(page);
                if self.stop.is_stopped() {
                    return Err(PullError::Stopped);
                }
            }
            match listing.unreadable() {
                0 => Ok(()),
                count => Err(PullError::Unreadable { count }),
            }
        };
        match read.await {
            Ok(()) => {}
            Err(error) if error.ends_everything() => return Err(error.into()),
            Err(error) => {
                // A phone that is locked, gone or hanging can answer like this too. Then
                // every other folder would fail, and nothing would seem to be new.
                self.session.storages().await?;
                self.note(folder, error);
            }
        }
        Ok(entries)
    }

    /// Adds the photos and videos among the files of a folder, and what belongs to them.
    fn add_files(
        &mut self,
        folder: &DevicePath,
        files: Vec<Entry>,
        found: &mut Vec<(Order, ImportItem)>,
    ) {
        let mut groups: HashMap<String, Vec<Entry>> = HashMap::new();
        for file in files {
            groups.entry(stem(&file.name)).or_default().push(file);
        }
        for (stem, files) in groups {
            let media = files.iter().filter(|file| media_kind(&file.name).is_some());
            let dates: Vec<_> = media.map(|file| file.modified.and_then(time)).collect();
            if dates.is_empty() {
                *self.others += files.len();
                continue;
            }
            let dates: Vec<_> = dates.into_iter().flatten().collect();
            for file in files {
                let EntryKind::File { size } = file.kind else {
                    continue;
                };
                let Ok(path) = folder.child(&file.name) else {
                    self.note(folder, PullError::NameNotAllowed);
                    continue;
                };
                let media = media_kind(&file.name);
                let date = start(&dates, file.modified.and_then(time), media.is_some());
                let order = (
                    date,
                    folder.to_string(),
                    stem.clone(),
                    Reverse(media.is_some()),
                    file.name,
                );
                let item = ImportItem {
                    storage: self.storage,
                    path,
                    kind: media.unwrap_or(ImportKind::Related),
                    size,
                    modified: file.modified,
                    day: date.map(|date| Offset::UTC.to_datetime(date).date().to_string()),
                };
                found.push((order, item));
            }
        }
    }
}

/// When the photo was taken that a file belongs to. `dates` are those of the photos and
/// videos with its name, and `own` is that of the file itself.
///
/// So a photo from just before midnight and its RAW version get into one folder, but a photo
/// from last year and a new video that happens to have the same name don't.
fn start(dates: &[Timestamp], own: Option<Timestamp>, is_media: bool) -> Option<Timestamp> {
    let mut dates = dates.iter().copied();
    if is_media {
        let own = own?;
        let is_near = |date: &Timestamp| (0..=TOGETHER).contains(&seconds(*date, own));
        return dates.filter(is_near).min();
    }
    // Something about a photo can be written much later.
    let before = dates
        .clone()
        .filter(|date| own.is_none_or(|own| *date <= own));
    before.max().or_else(|| dates.by_ref().min()).or(own)
}

fn seconds(from: Timestamp, to: Timestamp) -> i64 {
    to.as_second() - from.as_second()
}

/// The clock time that a phone shows, only for comparing. `None` if there is no such date.
fn time(date: DateTime) -> Option<Timestamp> {
    let date = civil::DateTime::new(
        i16::try_from(date.year).ok()?,
        i8::try_from(date.month).ok()?,
        i8::try_from(date.day).ok()?,
        i8::try_from(date.hour).ok()?,
        i8::try_from(date.minute).ok()?,
        i8::try_from(date.second).ok()?,
        0,
    );
    Offset::UTC.to_timestamp(date.ok()?).ok()
}

/// The name without its extension, and the extension.
fn split(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, extension),
        _ => (name, ""),
    }
}

pub(crate) fn media_kind(name: &str) -> Option<ImportKind> {
    let extension = split(name).1.to_ascii_lowercase();
    if PHOTOS.contains(&&*extension) {
        Some(ImportKind::Photo)
    } else if VIDEOS.contains(&&*extension) {
        Some(ImportKind::Video)
    } else {
        None
    }
}

/// What files that belong together have in common. Upper and lower case make no difference.
fn stem(name: &str) -> String {
    let mut stem = split(name).0;
    // Some apps call it `IMG_1.dng.xmp`.
    if media_kind(stem).is_some() {
        stem = split(stem).0;
    }
    let mut stem = stem.to_lowercase();
    // Pixel phones write `PXL_1.RAW-01.COVER.jpg` and `PXL_1.RAW-02.ORIGINAL.dng`. Not
    // verified with a real one.
    if let Some(end) = stem.find(".raw-").filter(|end| *end > 0) {
        stem.truncate(end);
    }
    stem
}

#[cfg(test)]
mod tests {
    use futures_executor::block_on;

    use super::*;
    use crate::DeviceManager;
    use crate::Error;
    use crate::fake::{FakePhone, STORAGE};

    /// Some phones answer like this while they are locked. Then nothing would seem to be new.
    #[test]
    fn a_phone_that_was_locked_meanwhile_is_not_one_without_photos() {
        let phone = FakePhone::default();
        let manager = DeviceManager::with_transport(Box::new(vec![phone.clone()]));
        let session = block_on(manager.open(&FakePhone::id())).unwrap();
        let detail = "general error".into();
        phone.state().list_error = Some(Error::Device { detail });
        phone.state().refuses = true;
        let (mut problems, mut others) = (Vec::new(), 0);
        let mut search = Search {
            session: &session,
            storage: STORAGE,
            stop: &Stop::new(),
            problems: &mut problems,
            others: &mut others,
        };
        let error = block_on(search.run()).unwrap_err();
        assert_eq!(error, ImportError::from(Error::NotReady));
    }

    #[test]
    fn related_files_are_matched_by_name() {
        for name in [
            "IMG_1.jpg",
            "img_1.DNG",
            "IMG_1.xmp",
            "IMG_1.jpg.xmp",
            "IMG_1.RAW-01.COVER.jpg",
            "IMG_1.RAW-02.ORIGINAL.dng",
        ] {
            assert_eq!(stem(name), "img_1", "{name}");
        }
        // Some apps write the date like this.
        for name in ["2026.07.01 12.30.05.jpg", "IMG_10.jpg", "IMG_1~2.jpg"] {
            assert_ne!(stem(name), stem("2026.07.01 12.31.00.jpg"));
            assert_ne!(stem(name), "img_1");
        }
        assert_eq!(media_kind(".jpg"), None);
        assert_eq!(media_kind("a.JPG"), Some(ImportKind::Photo));
        assert_eq!(media_kind("jpg"), None);
    }

    #[test]
    fn only_photos_from_the_same_time_share_a_day() {
        let at = |seconds| Timestamp::from_second(seconds).unwrap();
        let midnight = 20_000 * 86_400;
        let dates = [at(midnight - 1), at(midnight + 2), at(midnight + 90_000)];
        let start = |own, is_media| start(&dates, Some(at(own)), is_media);
        assert_eq!(start(midnight + 2, true), Some(dates[0]));
        assert_eq!(start(midnight + 90_000, true), Some(dates[2]));
        assert_eq!(start(midnight + 80_000, false), Some(dates[1]));
        assert_eq!(start(midnight - 50, false), Some(dates[0]));
        assert_eq!(super::start(&dates, None, true), None);
        assert_eq!(super::start(&[], None, false), None);
    }
}
