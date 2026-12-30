// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Does what users do in random order, and then looks for the contents of every file.
//!
//! All originals have different contents but the same size and date, so nothing but the
//! guard tells them apart. No original and no copy may be replaced, and what a user has put
//! into a target only after a "Replace" that covers it. A copy that the user has moved in a
//! way that nobody can follow may only be replaced after a question about it. One that was
//! both edited and moved counts like any other file.
//!
//! The numbers are the same in each run of the tests. `RUNS` in the environment asks for
//! more than usual, and `FIRST` says where to begin.

use std::iter;
use std::sync::atomic::AtomicBool;

use super::*;

/// Few names, so that they are taken all the time.
const FILE_NAMES: [&str; 3] = ["a.jpg", "A.jpg", "b.jpg"];

/// The targets on the Mac. The second one is on a drive that can be unplugged.
const TARGETS: [&str; 2] = ["T", "U"];
const UNPLUGGED: &str = "U-unplugged";

/// Numbers that look random, by Steele and Vigna's `SplitMix64`.
pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub(super) fn below(&mut self, end: usize) -> usize {
        usize::try_from(self.next() % end as u64).unwrap()
    }

    pub(super) fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    pub(super) fn pick<T: Clone>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())].clone())
    }
}

/// Makes two phones work at the same time: one that wants to use a folder waits until the
/// other one has done some work, if there is any.
#[derive(Default)]
struct Overlap {
    is_wanted: AtomicBool,
    is_waiting: AtomicBool,
    count: AtomicUsize,
}

impl Overlap {
    fn meet(&self) {
        let count = self.count.fetch_add(1, Ordering::SeqCst);
        let is_wanted = || self.is_wanted.load(Ordering::SeqCst);
        if !is_wanted() || self.is_waiting.swap(true, Ordering::SeqCst) {
            return;
        }
        let start = Instant::now();
        while is_wanted()
            && self.count.load(Ordering::SeqCst) < count + 6
            && start.elapsed() < Duration::from_millis(20)
        {
            thread::yield_now();
        }
        self.is_waiting.store(false, Ordering::SeqCst);
    }
}

struct Run {
    world: World,
    overlap: Arc<Overlap>,
    queue: Option<Queue>,
    random: Random,
    /// Contents that have to be somewhere.
    expected: Vec<Vec<u8>>,
    /// The same for what the user has put into the target, as long as nobody has said that
    /// it may be replaced.
    loose: Vec<Vec<u8>>,
    /// The same for copies that the user has moved, as long as nobody has said it after a
    /// question.
    moved: Vec<Vec<u8>>,
    /// What was moved, once for each time. After a crash, the original can be there too.
    moves: Vec<Vec<u8>>,
    /// What the user has made out of copies.
    edited: Vec<Vec<u8>>,
    /// Copies that can still be recognised by their number, until they are edited.
    renamed: Vec<Vec<u8>>,
    /// Every question that the user has seen, with what was loose or moved then.
    questions: Vec<(TransferId, QuestionId, Vec<Vec<u8>>)>,
    /// The transfers with a "Replace" that was given in advance.
    advance: Vec<TransferId>,
    /// The crash happens after so many steps. 0 is never.
    steps_left: Arc<AtomicUsize>,
    /// Files, objects and folders made so far.
    count: u64,
    /// After this, a new "Replace" says that the user knows better than the queue.
    was_damaged: bool,
    log: Vec<String>,
}

impl Run {
    fn new(seed: u64) -> Self {
        let mut world = World::with_phones(2);
        let overlap = Arc::new(Overlap::default());
        let shared = Arc::clone(&overlap);
        world.on_access = Some(Arc::new(move || shared.meet()));
        let steps_left = Arc::new(AtomicUsize::new(0));
        let phones = world.phones.clone();
        let (left, is_dead) = (Arc::clone(&steps_left), Arc::clone(&world.hooks.is_full));
        world.hooks.on_step = Some(Arc::new(move |_| {
            let less = |left: usize| left.checked_sub(1);
            if left.try_update(Ordering::SeqCst, Ordering::SeqCst, less) == Ok(1) {
                // From now on, nothing is noted and no phone does anything.
                is_dead.store(true, Ordering::SeqCst);
                for phone in &phones {
                    phone.state().broken = true;
                }
            }
        }));
        let queue = world.open();
        // As long as this one waits, no copy may be forgotten.
        let waiting = Route::ToDevice {
            original: world.mac("none"),
            into: device_path("/"),
        };
        let device = DeviceId::new("nobody".into());
        let operation = NewOperation {
            device,
            ..copy_all(vec![waiting])
        };
        queue.add(operation).unwrap();
        for target in TARGETS {
            fs::create_dir(world.mac(target)).unwrap();
        }
        Self {
            world,
            overlap,
            queue: Some(queue),
            random: Random(seed),
            expected: Vec::new(),
            loose: Vec::new(),
            moved: Vec::new(),
            moves: Vec::new(),
            edited: Vec::new(),
            renamed: Vec::new(),
            questions: Vec::new(),
            advance: Vec::new(),
            steps_left,
            count: 100,
            was_damaged: false,
            log: Vec::new(),
        }
    }

    fn queue(&self) -> &Queue {
        self.queue.as_ref().unwrap()
    }

    fn new_contents(&mut self) -> Vec<u8> {
        self.count += 1;
        let number = self.count.to_le_bytes();
        number.iter().copied().cycle().take(1600).collect()
    }

    /// Waits until everything that can happen now is over.
    fn settle(&mut self) {
        let queue = self.queue();
        queue
            .0
            .board()
            .update_devices(self.world.devices().as_ref());
        queue.0.alarm.ring();
        queue.wait_until_idle();
        self.look_at_questions();
        let paused = self.transfers(|state| state == TransferState::Paused);
        self.advance.retain(|id| paused.contains(id));
    }

    /// The user only changes files when nothing runs, so these are still what each new
    /// question is about.
    fn look_at_questions(&mut self) {
        let snapshot = self.queue().wait_for(|_| true);
        for transfer in &snapshot.transfers {
            if let Some(question) = transfer.question
                && !self
                    .questions
                    .iter()
                    .any(|(_, known, _)| *known == question)
            {
                let seen = [&self.loose[..], &self.moved].concat();
                self.questions.push((transfer.id, question, seen));
            }
        }
    }

    /// Says "Replace" to a question, which only counts if it is still open.
    fn replace(&mut self, (id, question, seen): (TransferId, QuestionId, Vec<Vec<u8>>)) {
        // It isn't an answer while an earlier copy is missing.
        let asking = self.transfers(|state| state == TransferState::Asking);
        let is_open = asking.contains(&id) && self.queue().0.board().question(id) == Some(question);
        self.log
            .push(format!("replace {id:?} {question:?}, open: {is_open}"));
        if is_open {
            self.loose.retain(|contents| !seen.contains(contents));
            self.moved.retain(|contents| !seen.contains(contents));
        }
        self.queue().decide(&[(id, question)], OnConflict::Replace);
    }

    /// Transfers may look for the first time now. What they find may be replaced if the
    /// user has said so in advance.
    fn allow_advance(&mut self) {
        if !self.advance.is_empty() {
            self.loose.clear();
        }
    }

    fn transfers(&self, is_wanted: impl Fn(TransferState) -> bool) -> Vec<TransferId> {
        let snapshot = self.queue().wait_for(|_| true);
        let transfers = snapshot.transfers.iter().skip(1);
        let wanted = transfers.filter(|transfer| is_wanted(transfer.state));
        wanted.map(|transfer| transfer.id).collect()
    }

    /// The contents of all files.
    fn files(&self) -> Vec<Vec<u8>> {
        let mut files: Vec<_> = self.world.mac_files().into_values().collect();
        for phone in &self.world.phones {
            files.extend(phone_files(&phone.state()).into_values());
        }
        files
    }

    /// Without unfinished copies. A crash can leave one, which may have everything but isn't
    /// a copy.
    fn finished_files(&self) -> Vec<Vec<u8>> {
        let files = self.world.mac_files().into_iter();
        let finished = files.filter(|(path, _)| !path.contains("/.ferry-"));
        let mut files: Vec<_> = finished.map(|(_, contents)| contents).collect();
        for phone in &self.world.phones {
            files.extend(phone_files(&phone.state()).into_values());
        }
        files
    }

    fn check(&self, seed: u64) {
        let files = self.files();
        for expected in self.expected.iter().chain(&self.loose).chain(&self.moved) {
            assert!(
                files.contains(expected),
                "run {seed} lost file {} after {:#?}",
                u64::from_le_bytes(expected[..8].try_into().unwrap()),
                self.log
            );
        }
    }

    /// A new file or folder on a phone or the Mac, and its transfer to a target that others
    /// use too. `place` is its folder on the Mac and its name.
    fn new_item(&mut self, phone: usize, to_device: bool, place: Option<(&str, &str)>) -> Route {
        let into = place.map_or_else(|| TARGETS[self.random.below(2)], |(into, _)| into);
        let own_name = place.map(|(_, name)| name);
        self.count += 1;
        let number = self.count;
        let is_folder = own_name.is_none() && self.random.chance(35);
        let folders: &[&str] = if is_folder { &["D", "D/E"] } else { &[""] };
        let mut parent = 1_000_000 + 10 * number;
        let mut path = format!("from-{number}");
        if !to_device {
            let mut state = self.world.phones[phone].state();
            let item = fake_folder(parent, &path);
            state.folders.get_mut(&Some(1)).unwrap().push(item);
        }
        let mut name = "";
        for folder in folders {
            if let Some(folder) = folder.rsplit('/').next().filter(|name| !name.is_empty()) {
                path = format!("{path}/{folder}");
                if !to_device {
                    let mut state = self.world.phones[phone].state();
                    let item = fake_folder(parent + 1, folder);
                    state.folders.entry(Some(parent)).or_default().push(item);
                }
                parent += 1;
            }
            let contents = self.new_contents();
            self.expected.push(contents.clone());
            let random = self.random.pick(&FILE_NAMES).unwrap();
            name = own_name.unwrap_or(random);
            if to_device {
                self.world.write(&format!("{path}/{name}"), &contents);
            } else {
                let mut state = self.world.phones[phone].state();
                let object = 2_000_000 + self.count;
                state.put(Some(parent), object, name, Some(DATE), &contents);
            }
        }
        let name = if is_folder { "D" } else { name };
        if to_device {
            return self.world.to_device(&format!("from-{number}/{name}"));
        }
        Route::ToMac {
            original: device_path(&format!("/DCIM/from-{number}/{name}")),
            kind: if is_folder {
                EntryKind::Folder
            } else {
                EntryKind::File { size: 1600 }
            },
            modified: (!is_folder).then_some(DATE),
            into: self.world.mac(into),
        }
    }

    fn add(&mut self) {
        let phone = self.random.below(2);
        let to_device = self.random.chance(40);
        let pauses = self.random.chance(40);
        self.add_to(phone, to_device, pauses);
    }

    /// Both phones continue at the same time after a restart.
    fn continue_both(&mut self) {
        self.settle();
        for phone in [0, 0, 1, 1] {
            self.add_to(phone, false, true);
        }
        self.restart(false);
        self.overlap.is_wanted.store(true, Ordering::SeqCst);
        self.resume();
        self.settle();
        self.overlap.is_wanted.store(false, Ordering::SeqCst);
    }

    fn resume(&mut self) {
        let ids = self.transfers(|state| state == TransferState::Paused);
        self.log.push("resume".into());
        self.allow_advance();
        self.queue().resume(&ids);
    }

    fn add_to(&mut self, phone: usize, to_device: bool, pauses: bool) {
        let count = 1 + self.random.below(2);
        let items = (0..count).map(|_| self.new_item(phone, to_device, None));
        let items = items.collect();
        let mut on_conflict = [None, Some(OnConflict::Replace)][self.random.below(2)];
        if self.was_damaged {
            on_conflict = None;
        }
        self.log
            .push(format!("add {phone} {on_conflict:?} {items:?}"));
        let operation = NewOperation {
            device: id(phone),
            moves: self.random.chance(80),
            on_conflict,
            ..copy_all(items)
        };
        if on_conflict.is_some() {
            // It begins at once.
            self.loose.clear();
        }
        if self.queue().add(operation) == Err(AddError::NotSaved) {
            // The crash came first.
            assert_eq!(self.steps_left.load(Ordering::SeqCst), 0);
            return;
        }
        if on_conflict.is_some() {
            let ids = self.transfers(|_| true);
            self.advance.extend(&ids[ids.len() - count..]);
        }
        // Then it waits until something else has happened.
        if pauses {
            let ids = self.transfers(|_| true);
            self.queue().pause(&ids[ids.len() - count..]);
            self.log.push("which is paused".into());
        }
    }

    fn answer(&mut self) {
        self.look_at_questions();
        for (id, question, seen) in self.questions.clone() {
            if self.queue().0.board().question(id) != Some(question) {
                continue;
            }
            let missing = self.transfers(|state| state == TransferState::EarlierCopyMissing);
            let answer = match self.random.below(10) {
                0 => OnConflict::Skip,
                1 => OnConflict::KeepBoth,
                2 | 3 => continue,
                _ if missing.contains(&id) => {
                    self.log.push(format!("retry {id:?}"));
                    self.queue().retry(&[id]);
                    continue;
                }
                _ if self.was_damaged => OnConflict::Skip,
                _ => {
                    self.replace((id, question, seen));
                    continue;
                }
            };
            self.log.push(format!("answer {id:?} {answer:?}"));
            self.queue().decide(&[(id, question)], answer);
        }
    }

    /// The user clicks twice, or on a list that is out of date.
    fn answer_twice(&mut self) {
        self.settle();
        if self.was_damaged {
            return;
        }
        // Often it is about something that the user has put there.
        if self.random.chance(70) {
            let contents = self.new_contents();
            let name = format!("own-{}.jpg", self.count);
            fs::write(self.world.mac("T").join(&name), &contents).unwrap();
            self.loose.push(contents);
            let phone = self.random.below(2);
            let item = self.new_item(phone, false, Some(("T", &name)));
            self.log.push(format!("add {phone} {item:?}"));
            let operation = NewOperation {
                device: id(phone),
                ..copy_all(vec![item])
            };
            self.queue().add(operation).unwrap();
            self.settle();
        }
        let questions = self.questions.clone();
        let board = |id| self.queue().0.board().question(id);
        let open = questions
            .iter()
            .filter(|(id, number, _)| board(*id) == Some(*number));
        let open: Vec<_> = open.cloned().collect();
        let Some(question) = self.random.pick(&open) else {
            return;
        };
        // Meanwhile the user has worked on some files.
        if self.random.chance(60) {
            for (name, old) in self.target_files() {
                if self.loose.contains(&old) {
                    self.change_file(&name, &old, false);
                }
            }
        }
        self.replace(question.clone());
        self.settle();
        self.replace(question);
        if let Some(question) = self.random.pick(&questions) {
            self.replace(question);
        }
    }

    fn restart(&mut self, damages: bool) {
        self.log.push(format!("restart, damaged: {damages}"));
        // Some of them go on, others are paused.
        self.queue.take().unwrap().end();
        if damages {
            let text = fs::read_to_string(self.world.queue_file()).unwrap();
            let is_file = |line: &str| line.get(17..).is_some_and(|r| r.starts_with(r#"{"File":"#));
            if text.lines().any(is_file) {
                super::replace::damage(&self.world, |record| record.starts_with(r#"{"File":"#));
                self.was_damaged = true;
            }
        }
        self.allow_advance();
        self.queue = Some(self.world.open());
    }

    /// The app is killed while both phones are busy, and nothing that happens after that
    /// moment is noted.
    fn crash(&mut self) {
        self.settle();
        // A note about the first look can be lost too.
        let steps = 1 + self.random.below(60);
        self.log.push(format!("crash after {steps} steps"));
        self.steps_left.store(steps, Ordering::SeqCst);
        for phone in 0..2 {
            let to_device = self.random.chance(30);
            self.add_to(phone, to_device, false);
        }
        self.resume();
        let looks = self.advance.clone();
        self.settle();
        self.queue.take().unwrap().end();
        self.steps_left.store(0, Ordering::SeqCst);
        self.world.hooks.is_full.store(false, Ordering::SeqCst);
        self.advance = looks;
        self.allow_advance();
        for phone in 0..2 {
            if self.world.phones[phone].state().broken {
                self.reconnect(phone);
            }
        }
        self.queue = Some(self.world.open());
    }

    /// The phone is unplugged and comes back with new numbers.
    fn reconnect(&mut self, phone: usize) {
        self.log.push(format!("reconnect {phone}"));
        self.count += 1;
        let world = &self.world;
        let state = || world.phones[phone].state();
        state().broken = true;
        world.source.remove(&id(phone));
        block_on(async {
            if let (Some(session), _) = world.manager.opened(&id(phone)).await {
                let _ = session.storages().await;
            }
        });
        {
            let mut state = state();
            state.storage = Some(crate::StorageId(self.count));
            let state = &mut *state;
            for item in state.folders.values_mut().flatten() {
                if let Item::Known(id, entry) = item
                    && entry.kind != EntryKind::Folder
                {
                    self.count += 1;
                    let contents = state.contents.remove(&id.0).unwrap();
                    id.0 = 3_000_000 + self.count;
                    state.contents.insert(id.0, contents);
                }
            }
        }
        world.connect(phone);
    }

    fn is_unplugged(&self) -> bool {
        self.world.mac(UNPLUGGED).exists()
    }

    /// Unplugs the drive with the second target, or connects it again.
    fn switch_drive(&mut self) {
        let is_unplugged = self.is_unplugged();
        self.log
            .push(format!("switch the drive, was unplugged: {is_unplugged}"));
        let [plugged, unplugged] = [TARGETS[1], UNPLUGGED].map(|name| self.world.mac(name));
        if is_unplugged {
            fs::rename(unplugged, plugged).unwrap();
        } else {
            fs::rename(plugged, unplugged).unwrap();
        }
    }

    /// The files in the targets on the Mac that are there.
    fn target_files(&self) -> Vec<(String, Vec<u8>)> {
        let mut files = BTreeMap::new();
        for target in TARGETS {
            let folder = self.world.mac(target);
            if folder.exists() {
                read_folder(&folder, &format!("{target}/"), &mut files);
            }
        }
        files.into_iter().collect()
    }

    /// The copies out of these files that a user would move.
    fn copies(&self, files: &[(String, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
        let is_copy = |(path, contents): &&(String, Vec<u8>)| {
            let name = path.rsplit('/').next().unwrap();
            let is_known = self.expected.contains(contents) || self.moved.contains(contents);
            is_known && !name.starts_with('.')
        };
        files.iter().filter(is_copy).cloned().collect()
    }

    /// The user has given a copy another place.
    fn note_moved(&mut self, contents: &Vec<u8>, can_be_followed: bool) {
        if !can_be_followed {
            self.moves.push(contents.clone());
        }
        let count = |files: &[Vec<u8>]| files.iter().filter(|file| *file == contents).count();
        // Another one that wasn't moved still has to stay.
        let copies = count(&self.finished_files());
        let is_last = copies <= count(&self.moves).max(1);
        let index = self
            .expected
            .iter()
            .position(|expected| expected == contents);
        let Some(index) = index.filter(|_| is_last) else {
            return;
        };
        // Whatever was edited has neither the number nor the size and date of the copy.
        if self.edited.contains(contents) {
            self.loose.push(self.expected.swap_remove(index));
        } else if can_be_followed {
            self.renamed.push(contents.clone());
        } else {
            self.moved.push(self.expected.swap_remove(index));
        }
    }

    /// Adds another file that is to replace what has this name, without a question.
    fn replace_unseen(&mut self, phone: usize, to_device: bool, place: (&str, &str)) {
        if self.was_damaged {
            return;
        }
        let item = self.new_item(phone, to_device, Some(place));
        self.log.push(format!("add {phone} replacing {item:?}"));
        let operation = NewOperation {
            device: id(phone),
            on_conflict: Some(OnConflict::Replace),
            ..copy_all(vec![item])
        };
        self.loose.clear();
        self.queue().add(operation).unwrap();
        self.settle();
    }

    /// The user moves a copy on the Mac, also to another drive.
    fn move_copy(&mut self) {
        self.settle();
        let files = self.target_files();
        let mut copies = self.copies(&files);
        // Often it is on the drive that can be unplugged.
        let is_on_drive = |(path, _): &(String, _)| path.starts_with(TARGETS[1]);
        if copies.iter().any(is_on_drive) && self.random.chance(60) {
            copies.retain(is_on_drive);
        }
        let Some((old, contents)) = self.random.pick(&copies) else {
            return;
        };
        let into = TARGETS[self.random.below(if self.is_unplugged() { 1 } else { 2 })];
        let old_name = old.rsplit('/').next().unwrap();
        let name = if self.random.chance(50) {
            old_name
        } else {
            self.random.pick(&FILE_NAMES).unwrap()
        };
        let new = format!("{into}/{name}");
        if files
            .iter()
            .any(|(path, _)| path.eq_ignore_ascii_case(&new))
        {
            return;
        }
        let can_be_followed = self.random.chance(30);
        self.log.push(format!(
            "move {old} to {new}, can be followed: {can_be_followed}"
        ));
        let [from, to] = [&old, &new].map(|path| self.world.mac(path));
        if can_be_followed {
            fs::rename(&from, &to).unwrap();
        } else {
            let time = fs::metadata(&from).unwrap().modified().unwrap();
            fs::write(&to, &contents).unwrap();
            let file = fs::File::options().write(true).open(&to).unwrap();
            file.set_modified(time).unwrap();
            fs::remove_file(&from).unwrap();
        }
        self.note_moved(&contents, can_be_followed);
        if self.random.chance(40) {
            self.log.push(format!("create {old}"));
            let contents = self.new_contents();
            fs::write(from, &contents).unwrap();
            self.loose.push(contents);
        }
        if into == TARGETS[0] && !self.is_unplugged() && self.random.chance(50) {
            self.switch_drive();
        }
        if self.random.chance(60) {
            let phone = self.random.below(2);
            self.replace_unseen(phone, false, (into, name));
            if self.is_unplugged() && self.random.chance(60) {
                self.switch_drive();
                self.answer();
            }
        }
    }

    /// The user renames a copy on a phone, and maybe something else gets its old name.
    fn rename_on_phone(&mut self) {
        self.settle();
        let phone = self.random.below(2);
        let files = phone_files(&self.world.phones[phone].state());
        let folder = "/DCIM/Camera/";
        let is_there = |(path, _): &(String, Vec<u8>)| {
            path.strip_prefix(folder)
                .is_some_and(|name| !name.contains('/'))
        };
        let files: Vec<_> = files.into_iter().filter(is_there).collect();
        let Some((old, contents)) = self.random.pick(&self.copies(&files)) else {
            return;
        };
        let new = self.random.pick(&["a.jpg", "b.jpg", "c.jpg"]).unwrap();
        let path = format!("{folder}{new}");
        if files.iter().any(|(old, _)| old.eq_ignore_ascii_case(&path)) {
            return;
        }
        let old = old.strip_prefix(folder).unwrap();
        self.log.push(format!("rename {old} to {new} on {phone}"));
        {
            let mut state = self.world.phones[phone].state();
            for item in state.folders.get_mut(&CAMERA).unwrap() {
                if let Item::Known(_, entry) = item
                    && entry.name == old
                {
                    entry.name = new.into();
                }
            }
        }
        self.note_moved(&contents, false);
        if self.random.chance(50) {
            self.log.push(format!("create {old} on {phone}"));
            let contents = self.new_contents();
            let mut state = self.world.phones[phone].state();
            state.put(CAMERA, 2_000_000 + self.count, old, Some(DATE), &contents);
            drop(state);
            self.loose.push(contents);
        }
        if self.random.chance(60) {
            self.replace_unseen(phone, true, (TARGETS[0], new));
        }
    }

    /// Changes, deletes or adds a file there.
    fn use_folder(&mut self) {
        let files = self.target_files();
        let name = self.random.pick(&FILE_NAMES).unwrap();
        let name = format!("{}/{name}", TARGETS[0]);
        let is_free = !files
            .iter()
            .any(|(other, _)| other.eq_ignore_ascii_case(&name));
        if is_free && self.random.chance(60) {
            self.log.push(format!("create {name}"));
            let contents = self.new_contents();
            fs::write(self.world.mac(&name), &contents).unwrap();
            self.loose.push(contents);
        } else if let Some((name, old)) = self.random.pick(&files) {
            let deletes = self.random.chance(30);
            self.change_file(&name, &old, deletes);
        }
    }

    fn change_file(&mut self, name: &str, old: &Vec<u8>, deletes: bool) {
        let folder = self.world.mac("");
        // After a crash, the original can be there too.
        let count = |files: &[Vec<u8>]| files.iter().filter(|file| *file == old).count();
        let is_only_one = if name.contains("/.ferry-") {
            count(&self.files()) == 1
        } else {
            count(&self.finished_files()) == 1
        };
        let index = self.expected.iter().position(|expected| expected == old);
        let index = index.filter(|_| is_only_one);
        self.loose.retain(|loose| loose != old);
        if is_only_one {
            self.moved.retain(|moved| moved != old);
        }
        if deletes {
            self.log.push(format!("delete {name}"));
            fs::remove_file(folder.join(name)).unwrap();
            index.map(|index| self.expected.swap_remove(index));
            return;
        }
        self.log.push(format!("edit {name}"));
        let contents = self.new_contents();
        fs::write(folder.join("new"), &contents).unwrap();
        fs::rename(folder.join("new"), folder.join(name)).unwrap();
        match index {
            Some(index) if self.renamed.contains(old) => {
                self.expected.swap_remove(index);
                self.loose.push(contents);
            }
            Some(index) => {
                self.edited.push(contents.clone());
                self.expected[index] = contents;
            }
            None => self.loose.push(contents),
        }
    }

    fn act(&mut self) {
        match self.random.below(125) {
            0..30 => self.add(),
            30..42 => self.answer(),
            42..50 => self.answer_twice(),
            50..55 => self.crash(),
            55..60 => self.resume(),
            60..65 => self.continue_both(),
            65..73 => {
                let ids = self.transfers(TransferState::is_finished);
                self.log.push("clear".into());
                self.queue().clear(&ids);
            }
            73..80 => self.restart(false),
            80..82 => self.restart(true),
            100..115 => self.move_copy(),
            115..121 => self.rename_on_phone(),
            action => {
                // The user doesn't touch what is just being copied.
                self.settle();
                match action {
                    82..87 => {
                        let phone = self.random.below(2);
                        self.reconnect(phone);
                    }
                    87..92 => {
                        self.log.push("reconnect the drive".into());
                        self.world.hooks.drives.fetch_add(1000, Ordering::Release);
                    }
                    92..100 => self.use_folder(),
                    _ => self.switch_drive(),
                }
            }
        }
    }
}

/// Returns how many transfers were done.
fn run(seed: u64) -> usize {
    let mut run = Run::new(seed);
    for _ in 0..25 {
        run.act();
        if run.random.chance(50) {
            run.settle();
            run.check(seed);
        }
    }
    // Everything that waits gets its chance to do harm.
    run.settle();
    if run.is_unplugged() {
        run.switch_drive();
    }
    for _ in 0..3 {
        run.resume();
        run.settle();
        run.answer();
        run.settle();
    }
    let done = run.transfers(|state| state == TransferState::Done);
    run.queue.take().unwrap().end();
    run.check(seed);
    done.len()
}

#[test]
fn no_file_is_lost_whatever_the_user_does() {
    let number = |name| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let first = number("FIRST").unwrap_or(0);
    let seeds = first..first + number("RUNS").unwrap_or(60);
    let next = Mutex::new(seeds);
    let take = || next.lock().unwrap().next();
    // The first loss ends its thread, and the others go on with the rest.
    let work = || iter::from_fn(take).map(run).sum::<usize>();
    let done: usize = thread::scope(|scope| {
        let threads = [(); 4].map(|()| scope.spawn(work));
        threads.map(|thread| thread.join().unwrap()).iter().sum()
    });
    assert!(done > 0, "nothing was copied");
}
