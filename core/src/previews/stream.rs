// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reads any part of a file for a player, without copying the file.
//!
//! What was read is kept in blocks, so jumping back doesn't ask the device again. They are in
//! one file on the Mac that has no name: it is gone when the player is closed, and also after
//! a crash. If there is no room for it, a few blocks are kept in memory instead.

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use super::board::Stage;
use super::cache::Key;
use super::{
    MIB, News, PreviewError, PreviewLack, PreviewRequest, PreviewSource, PreviewState, Shared,
    Slot, Wanted, worker,
};
use crate::{Error, Session};

/// The smallest part that is ever read.
pub(super) const BLOCK: u64 = MIB / 4;
const BLOCK_LEN: usize = 256 * 1024;
const _: () = assert!(BLOCK_LEN as u64 == BLOCK);

/// How much one answer has at most.
const ANSWER: u64 = MIB;

/// How much is kept on the disk, and how much in memory.
const ON_DISK: u64 = 1024 * MIB;
const IN_MEMORY: u64 = 32 * MIB;

/// Why a part of a file can't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamError {
    /// The device can only read whole files. The file has to be copied.
    #[error("the device can only read whole files")]
    WholeFilesOnly,
    /// The stream was closed, or the app quits.
    #[error("closed")]
    Closed,
    /// Something went wrong. Reading again can help.
    #[error("{0}")]
    Failed(#[from] PreviewError),
}

/// A file on a device that is read in any order. See [`Previews::stream`].
///
/// [`Previews::stream`]: super::Previews::stream
pub struct MediaStream {
    shared: Arc<Shared>,
    session: Arc<Session>,
    source: PreviewSource,
    key: Key,
    parts: Arc<Parts>,
    is_closed: AtomicBool,
    /// Whoever waits right now.
    waiting: Mutex<Vec<Weak<Slot>>>,
}

impl MediaStream {
    pub(super) fn new(shared: Arc<Shared>, session: Arc<Session>, source: PreviewSource) -> Self {
        session.set_playing(true);
        Self {
            key: Key::new(&session, &source),
            parts: Arc::new(Parts::new(source.size, ON_DISK, IN_MEMORY)),
            shared,
            session,
            source,
            is_closed: AtomicBool::new(false),
            waiting: Mutex::default(),
        }
    }

    /// The size of the file.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.source.size
    }

    /// Returns bytes from `from` on: at least one, at most `most`, and nothing only at the
    /// end of the file. Ask again for the rest.
    ///
    /// Dropping the future is safe. If the device wasn't asked until then, it never will be.
    ///
    /// # Errors
    ///
    /// Returns an error if the device can't read parts, is gone or locked, or has another
    /// file there by now.
    pub async fn read(&self, from: u64, most: u32) -> Result<Vec<u8>, StreamError> {
        if from >= self.source.size || most == 0 {
            return Ok(Vec::new());
        }
        // Another part can take the place of this one before it is fetched, but not again and
        // again.
        for _ in 0..4 {
            if self.is_closed.load(Ordering::Acquire) {
                return Err(StreamError::Closed);
            }
            if let Some(bytes) = self.parts.get(from, u64::from(most).min(ANSWER)) {
                return Ok(bytes);
            }
            self.load(from).await?;
        }
        Err(PreviewError::Internal.into())
    }

    /// Whether nothing can be read until a file has been sent to the device, which can take
    /// minutes.
    #[must_use]
    pub fn waits_for_copy(&self) -> bool {
        self.session.traffic.is_held()
    }

    /// Stops reading, and lets go of everything that was read.
    pub fn close(&self) {
        if self.is_closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.session.set_playing(false);
        for slot in self.waiting().drain(..).filter_map(|slot| slot.upgrade()) {
            slot.cancel();
        }
        self.shared.ring(&self.session);
        self.parts.clear();
    }

    async fn load(&self, from: u64) -> Result<(), StreamError> {
        let slot = Arc::new(Slot {
            session: Arc::clone(&self.session),
            source: self.source.clone(),
            wanted: Wanted::File,
            asked: Instant::now(),
            is_cancelled: AtomicBool::new(false),
            news: Mutex::new(News {
                revision: 1,
                preview: None,
                state: None,
                readers: Vec::new(),
            }),
        });
        {
            let mut waiting = self.waiting();
            waiting.retain(|slot| slot.strong_count() > 0);
            waiting.push(Arc::downgrade(&slot));
            // `close` either finds it there, or was faster.
            if self.is_closed.load(Ordering::Acquire) {
                return Err(StreamError::Closed);
            }
        }
        let request = PreviewRequest {
            slot: Arc::clone(&slot),
            shared: Arc::clone(&self.shared),
        };
        let stage = Stage::Part(Arc::clone(&self.parts), from);
        worker::ask(&self.shared, &slot, self.key.clone(), stage);
        let mut revision = 0;
        while let Some(snapshot) = request.next(revision).await {
            revision = snapshot.revision;
            match snapshot.state {
                PreviewState::Loading { .. } => {}
                PreviewState::Ready => return Ok(()),
                PreviewState::Unavailable(PreviewLack::WholeFilesOnly) => {
                    return Err(StreamError::WholeFilesOnly);
                }
                PreviewState::Unavailable(_) => return Err(PreviewError::Internal.into()),
                PreviewState::Failed(error) => return Err(error.into()),
            }
        }
        if self.session.is_open() {
            Err(StreamError::Closed)
        } else {
            Err(PreviewError::Device(Error::Disconnected).into())
        }
    }

    fn waiting(&self) -> MutexGuard<'_, Vec<Weak<Slot>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for MediaStream {
    fn drop(&mut self) {
        self.close();
    }
}

impl fmt::Debug for MediaStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MediaStream")
    }
}

/// What was read of a file.
pub(super) struct Parts {
    size: u64,
    kept: Mutex<Kept>,
    is_closed: AtomicBool,
}

struct Kept {
    /// Created with the first bytes.
    place: Place,
    /// Where each block is, and when it was used last.
    blocks: HashMap<u64, (u64, u64)>,
    /// The next number for a use.
    now: u64,
    /// How many blocks fit on the disk and into memory.
    most: (u64, u64),
    /// How often something was written.
    written: u64,
}

enum Place {
    None,
    /// With the bytes that have to stay free there.
    Disk(File, u64),
    Memory(Vec<u8>),
}

impl Parts {
    pub(super) fn new(size: u64, on_disk: u64, in_memory: u64) -> Self {
        Self {
            size,
            kept: Mutex::new(Kept {
                place: Place::None,
                blocks: HashMap::new(),
                now: 0,
                most: (on_disk / BLOCK, in_memory / BLOCK),
                written: 0,
            }),
            is_closed: AtomicBool::new(false),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The bytes from `from` on that are there without a gap, at most `most`. `None` if the
    /// first one is missing.
    pub(super) fn get(&self, from: u64, most: u64) -> Option<Vec<u8>> {
        let mut kept = self.kept();
        let end = from.saturating_add(most).min(self.size);
        let mut bytes = Vec::new();
        let mut at = from;
        while at < end {
            let block = at / BLOCK;
            let len = end.min((block + 1) * BLOCK) - at;
            let Some(more) = kept.read(block, at % BLOCK, len) else {
                break;
            };
            bytes.extend(more);
            at += len;
        }
        (!bytes.is_empty()).then_some(bytes)
    }

    /// Where to read next, so that the byte at `from` is there: the start and the length.
    /// `None` if it is there already.
    pub(super) fn missing(&self, from: u64, most: u32) -> Option<(u64, u32)> {
        let kept = self.kept();
        let first = from / BLOCK;
        if kept.blocks.contains_key(&first) {
            return None;
        }
        let blocks = (u64::from(most) / BLOCK).max(1);
        let end = (first + 1..first + blocks)
            .find(|block| kept.blocks.contains_key(block))
            .unwrap_or(first + blocks);
        let start = first * BLOCK;
        let len = (end * BLOCK).min(self.size).saturating_sub(start);
        Some((start, u32::try_from(len).unwrap_or(u32::MAX)))
    }

    /// Keeps what was read. Only whole blocks count, and the end of the file. `folder` is
    /// where the file goes. `reserve` bytes stay free there.
    pub(super) fn put(&self, start: u64, bytes: &[u8], new: impl Fn() -> Option<(File, u64)>) {
        let mut kept = self.kept();
        for (index, block) in (start / BLOCK..).zip(bytes.chunks(BLOCK_LEN)) {
            if self.is_closed.load(Ordering::Acquire) {
                break;
            }
            let end = index * BLOCK + block.len() as u64;
            if block.len() as u64 == BLOCK || end == self.size {
                kept.write(index, block, &new);
            }
        }
        drop(kept);
        // `clear` doesn't wait for this.
        if self.is_closed.load(Ordering::Acquire) {
            self.clear();
        }
    }

    /// Doesn't wait, because it is called when the user closes something. If somebody is
    /// writing, they do it afterwards.
    fn clear(&self) {
        self.is_closed.store(true, Ordering::Release);
        if let Ok(mut kept) = self.kept.try_lock() {
            kept.blocks = HashMap::new();
            kept.place = Place::None;
        }
    }
}

impl Kept {
    fn read(&mut self, block: u64, skip: u64, len: u64) -> Option<Vec<u8>> {
        self.now += 1;
        let (slot, used) = self.blocks.get_mut(&block)?;
        *used = self.now;
        let at = *slot * BLOCK + skip;
        let mut bytes = vec![0; usize::try_from(len).ok()?];
        let is_read = match &self.place {
            Place::None => false,
            Place::Disk(file, _) => file.read_exact_at(&mut bytes, at).is_ok(),
            Place::Memory(memory) => {
                let at = usize::try_from(at).ok()?;
                let found = memory.get(at..at + bytes.len());
                found.map(|found| bytes.copy_from_slice(found)).is_some()
            }
        };
        if !is_read {
            // It is read from the device again.
            self.blocks.remove(&block);
            return None;
        }
        Some(bytes)
    }

    fn write(&mut self, block: u64, bytes: &[u8], new: &impl Fn() -> Option<(File, u64)>) {
        if matches!(self.place, Place::None) {
            self.place = new().map_or_else(
                || Place::Memory(Vec::new()),
                |(file, reserve)| Place::Disk(file, reserve),
            );
        }
        self.look_at_disk();
        let slot = self.slot(block);
        let is_written = match &mut self.place {
            Place::Disk(file, _) => file.write_all_at(bytes, slot * BLOCK).is_ok(),
            _ => false,
        };
        if is_written {
            self.keep(block, slot);
            return;
        }
        if matches!(self.place, Place::Disk(..)) {
            // The disk is full. The player goes on without it.
            self.leave_disk();
        }
        let slot = self.slot(block);
        if let Place::Memory(memory) = &mut self.place {
            let at = usize::try_from(slot * BLOCK).unwrap_or(usize::MAX);
            if memory.len() < at + bytes.len() {
                memory.resize(at + bytes.len(), 0);
            }
            memory[at..at + bytes.len()].copy_from_slice(bytes);
            self.keep(block, slot);
        }
    }

    /// Something else may need the room by now, such as a copy that began before.
    fn look_at_disk(&mut self) {
        self.written += 1;
        if let Place::Disk(file, reserve) = &self.place
            && self.written.is_multiple_of(16)
            && rustix::fs::fstatvfs(file)
                .is_ok_and(|disk| disk.f_bavail.saturating_mul(disk.f_frsize) < *reserve)
        {
            self.leave_disk();
        }
    }

    fn leave_disk(&mut self) {
        self.place = Place::Memory(Vec::new());
        self.blocks.clear();
    }

    fn keep(&mut self, block: u64, slot: u64) {
        self.now += 1;
        self.blocks.insert(block, (slot, self.now));
    }

    /// A free place, or that of the block that wasn't used for the longest time.
    fn slot(&mut self, block: u64) -> u64 {
        if let Some((slot, _)) = self.blocks.get(&block) {
            return *slot;
        }
        let most = match self.place {
            Place::Memory(_) => self.most.1,
            _ => self.most.0,
        };
        let count = self.blocks.len() as u64;
        if count < most {
            // Blocks that couldn't be read leave gaps.
            let used: std::collections::HashSet<_> = self.blocks.values().map(|b| b.0).collect();
            return (0..=count)
                .find(|slot| !used.contains(slot))
                .unwrap_or(count);
        }
        let oldest = self.blocks.iter().min_by_key(|(_, (_, used))| *used);
        let Some((&oldest, &(slot, _))) = oldest else {
            return 0;
        };
        self.blocks.remove(&oldest);
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: u32 = 256 * 1024;

    fn block(value: u8) -> Vec<u8> {
        vec![value; BLOCK_LEN]
    }

    fn check(new: impl Fn() -> Option<(File, u64)>, on_disk: u64, in_memory: u64) {
        let parts = Parts::new(10 * BLOCK + 7, on_disk * BLOCK, in_memory * BLOCK);
        assert_eq!(parts.missing(5, 1), Some((0, ONE)));
        // Longer reads stop at what is there, and at the end of the file.
        parts.put(3 * BLOCK, &block(3), &new);
        assert_eq!(parts.missing(BLOCK + 9, u32::MAX), Some((BLOCK, 2 * ONE)));
        assert_eq!(parts.missing(3 * BLOCK + 1, 1), None);
        assert_eq!(parts.missing(10 * BLOCK, u32::MAX), Some((10 * BLOCK, 7)));
        parts.put(10 * BLOCK, &[10; 7], &new);
        assert_eq!(parts.get(10 * BLOCK + 2, 100), Some(vec![10; 5]));
        // An incomplete block is not kept.
        parts.put(5 * BLOCK, &[5; 100], &new);
        assert_eq!(parts.get(5 * BLOCK, 10), None);
        // Over the border of two blocks, up to the first gap.
        parts.put(2 * BLOCK, &block(2), &new);
        let bytes = parts.get(4 * BLOCK - BLOCK - 1, MIB).unwrap();
        assert_eq!(bytes.len() as u64, BLOCK + 1);
        assert_eq!((bytes[0], bytes[1]), (2, 3));
        // There is room for three. The one that wasn't used for the longest time goes.
        parts.put(6 * BLOCK, &block(6), &new);
        assert_eq!(parts.get(10 * BLOCK, 1), None);
        assert_eq!(parts.get(3 * BLOCK, 1), Some(vec![3]));
        assert_eq!(parts.get(6 * BLOCK, 1), Some(vec![6]));
        parts.clear();
        parts.put(0, &block(1), &new);
        assert_eq!(parts.get(0, 1), None);
    }

    #[test]
    fn blocks_are_kept_on_the_disk_or_in_memory() {
        check(|| Some((tempfile::tempfile().ok()?, 0)), 3, 1);
        check(|| None, 1, 3);
    }

    #[test]
    fn a_disk_that_can_not_be_written_is_replaced_by_memory() {
        let file = tempfile::NamedTempFile::new().unwrap();
        check(|| Some((File::open(file.path()).ok()?, 0)), 3, 3);
    }

    #[test]
    fn a_copy_that_needs_the_disk_gets_it_back() {
        let parts = Parts::new(100 * BLOCK, 50 * BLOCK, 3 * BLOCK);
        let file = tempfile::tempfile().unwrap();
        // As if somebody had filled the disk right after the file was made.
        let new = || Some((file.try_clone().ok()?, u64::MAX));
        for number in 0..15 {
            parts.put(number * BLOCK, &block(1), new);
        }
        assert_eq!(parts.get(0, 1), Some(vec![1]));
        parts.put(20 * BLOCK, &block(2), new);
        assert!(matches!(parts.kept().place, Place::Memory(_)));
        assert_eq!(parts.get(0, 1), None);
        assert_eq!(parts.get(20 * BLOCK, 1), Some(vec![2]));
    }
}
