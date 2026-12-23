// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A run from start to finish, and what the tests share.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_executor::block_on;
use tether_core::{
    DeviceManager, DevicePath, Entry, EntryKind, FileResult, MacFolder, OnConflict, Progress,
    PullRequest, PushRequest, PushResult, Session, Storage,
};

use crate::catalogue::TESTS;
use crate::code::Code;
use crate::interrupt::Interrupt;
use crate::pattern;
use crate::phone::{Identity, NotOne, Reader, Which, find};
use crate::report::Report;
use crate::store::{BIG, FOLDER, MOVED, OpenError, Run, Store, is_ours};
use crate::tests;
use crate::verdict::{Outcome, Sign, Verdict};
use crate::world::{Action, Ask, Reply, Typed, World};

/// Sizes and patience. The virtual phone gets small ones.
#[derive(Debug, Clone)]
pub struct Plan {
    pub small: u64,
    pub big: u64,
    /// Space that must stay free on the phone and on the Mac.
    pub spare: u64,
    pub rounds: usize,
    /// Rounds of tests that need hands.
    pub hand_rounds: usize,
    /// How much of a copy is done when the phone is to be unplugged or locked.
    pub unplug_at: f64,
    pub lock_at: f64,
    pub lock_for: Duration,
    /// How long one round of test 6 lasts, and how often it asks for something.
    pub copy_for: Duration,
    pub ask_every: Duration,
    /// How long to look at a phone that was plugged in before connecting to it.
    pub look_for: Duration,
    /// How often to try to connect, once a second.
    pub tries: usize,
    /// The bytes in one second of the video in test 10.
    pub video_second: u64,
}

impl Plan {
    pub fn real() -> Self {
        Self {
            small: 3_000_000,
            big: 4_400_000_000,
            spare: 1_000_000_000,
            rounds: 3,
            hand_rounds: 2,
            unplug_at: 0.5,
            lock_at: 0.1,
            lock_for: Duration::from_secs(20),
            copy_for: Duration::from_secs(20),
            ask_every: Duration::from_secs(2),
            look_for: Duration::from_secs(10),
            tries: 30,
            video_second: 10_000_000,
        }
    }

    /// Large enough for more than one part, in which `mtp-rs` reads files.
    #[cfg(any(test, feature = "virtual-phone"))]
    pub fn virtual_phone() -> Self {
        Self {
            small: 100_000,
            big: 20_000_000,
            spare: 1_000_000,
            // The first progress report comes after the first bytes, and there may be no
            // other one before the end.
            unplug_at: 0.0,
            lock_at: 0.0,
            lock_for: Duration::ZERO,
            copy_for: Duration::from_millis(50),
            ask_every: Duration::ZERO,
            tries: 3,
            video_second: 100_000,
            ..Self::real()
        }
    }
}

/// Why a test ended before its end.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Skipped,
    Interrupted,
    /// Something that isn't the subject of the test didn't work.
    Broken(Code),
    /// Anything else, for example missing space.
    Because(Verdict),
}

impl<T: Into<Code>> From<T> for End {
    fn from(code: T) -> Self {
        Self::Broken(code.into())
    }
}

impl End {
    fn verdict(&self) -> Verdict {
        match self {
            Self::Skipped => Verdict::not_tested("you skipped it"),
            Self::Interrupted => Verdict::not_tested("the run was ended early"),
            Self::Broken(Code::Unsupported) => Verdict::new(
                Outcome::NotSupported,
                "the phone doesn't support what the test needs",
            ),
            Self::Broken(code) => {
                Verdict::not_decided(format!("something else went wrong first: {code}"))
            }
            Self::Because(verdict) => verdict.clone(),
        }
    }
}

/// How a copy went.
#[derive(Debug)]
pub struct Moved {
    pub result: Result<(), Code>,
    pub time: Duration,
    /// Bytes that were done when progress was first reported.
    pub begun_at: u64,
    /// Bytes that were done when it was last reported before the end.
    pub reached: u64,
}

/// Looks on while a copy runs, and stops it by returning `true`. Gets the part that is
/// done, from 0 to 1.
pub type During<'a> = dyn FnMut(&mut dyn World, f64) -> bool + Send + 'a;

pub struct Kit<'a> {
    pub world: &'a mut dyn World,
    pub plan: Plan,
    pub interrupt: Interrupt,
    pub manager: DeviceManager,
    pub phone: Identity,
    pub report: Report,
    /// What was seen when the phone was unplugged during a copy.
    pub unplugged: Vec<Sign>,
    store: Store,
    /// Set as soon as something may have been made on the phone.
    run: Option<Run>,
    may_write: bool,
    /// Why the kit's folder couldn't be created.
    no_folder: Option<Code>,
    /// Earlier runs were dealt with.
    has_offered: bool,
    /// The large file is complete on the phone.
    has_big: bool,
}

/// The order puts tests that need hands first, so that the person can leave.
const ORDER: [u8; 11] = [2, 0, 7, 8, 3, 4, 5, 9, 11, 6, 10];

/// What a run leaves behind.
pub struct Finished {
    pub report: Report,
    pub path: PathBuf,
    /// Whether nothing is left on the phone and in the Mac's folder for copies.
    pub is_clean: bool,
}

/// Runs the chosen tests. Without a phone, it returns why.
pub fn run(
    world: &mut dyn World,
    plan: Plan,
    which: &Which,
    chosen: &[u8],
    home: &Path,
    interrupt: Interrupt,
) -> Result<Finished, String> {
    let store = Store::open(home).map_err(|error| match error {
        OpenError::AlreadyRunning => "This tool is already running.".to_owned(),
        OpenError::Io(error) => format!("Could not use the folder {}: {error}", home.display()),
    })?;
    // Without the list, nobody would know what is left on a phone.
    store.unfinished().map_err(|error| {
        format!(
            "Could not read the list of earlier runs in {}: {error}",
            home.display()
        )
    })?;
    let manager = DeviceManager::new();
    let phone = wait_for_phone(world, &manager, which, &interrupt)?;

    let mut private = world.private();
    private.extend(phone.serial.clone());
    let mut facts = world.facts();
    facts.speed = phone.speed;
    let mut kit = Kit {
        world,
        plan,
        interrupt,
        manager,
        report: Report::new(facts, phone.is_virtual(), private),
        phone,
        unplugged: Vec::new(),
        store,
        run: None,
        may_write: false,
        no_folder: None,
        has_offered: false,
        has_big: false,
    };
    kit.run_tests(chosen);
    let is_clean = kit.finish();
    kit.report.ended_early |= kit.interrupt.is_set();
    let text = kit.report.text();
    let path = kit
        .store
        .save_report(&text, kit.report.is_virtual)
        .map_err(|error| format!("Could not save the report: {error}\n\n{text}"))?;
    Ok(Finished {
        report: kit.report,
        path,
        is_clean,
    })
}

const CONNECT: &str =
    "Connect the phone with its cable, unlock it, and choose \"File transfer\" on it if it asks.";

fn wait_for_phone(
    world: &mut dyn World,
    manager: &DeviceManager,
    which: &Which,
    interrupt: &Interrupt,
) -> Result<Identity, String> {
    let mut told = None;
    loop {
        let problem = match find(manager, which) {
            Ok(phone) => return Ok(phone),
            Err(problem) => problem,
        };
        let text = match &problem {
            NotOne::None => format!("{CONNECT} (Or type s and Return to stop.)"),
            NotOne::Several => "Several phones are connected. Unplug all but one.".into(),
            NotOne::Problem(code) => format!("macOS can't list the USB devices: {code}"),
        };
        if told.as_ref() != Some(&problem) {
            world.say(&text);
            told = Some(problem);
        }
        if world.typed() == Some(Typed::Skip) || interrupt.is_set() {
            return Err("No phone was tested.".into());
        }
        // Looking also opens USB devices that don't say what they are, so not too often.
        world.pause(Duration::from_secs(2));
    }
}

impl Kit<'_> {
    fn run_tests(&mut self, chosen: &[u8]) {
        for number in ORDER {
            // Test 1 is test 0 inside the sandbox.
            let wanted = |number| chosen.is_empty() || chosen.contains(&number);
            let numbers: &[u8] = if number == 0 { &[0, 1] } else { &[number] };
            if !numbers.iter().any(|number| wanted(*number)) {
                for number in numbers {
                    let reason = Verdict::not_tested("it wasn't chosen for this run");
                    self.report.explain(*number, reason);
                }
                continue;
            }
            if self.interrupt.is_set() {
                self.report.explain(number, End::Interrupted.verdict());
                self.report.explain(1, End::Interrupted.verdict());
                continue;
            }
            let test = TESTS.iter().find(|test| test.number == number);
            let title = test.map_or("", |test| test.title);
            self.world.say(&format!("\n== Test {number}: {title}"));
            let result = self.run_test(number, test.is_some_and(|test| test.needs_hands));
            let end = match result {
                Ok(()) => continue,
                // Ctrl+C also makes copies stop and questions return.
                Err(_) if self.interrupt.is_set() => End::Interrupted,
                Err(end) => end,
            };
            let verdict = end.verdict();
            self.world
                .say(&format!("{}: {}.", verdict.outcome.text(), verdict.because));
            for number in numbers {
                self.report.explain(*number, verdict.clone());
            }
        }
    }

    fn run_test(&mut self, number: u8, needs_hands: bool) -> Result<(), End> {
        if number != 2 {
            // Test 2 is about whether this works.
            self.connect()?;
            self.learn_facts();
            self.offer_earlier_runs();
            self.check()?;
        }
        if needs_hands {
            let text = "This test needs your hands on the phone. Begin?";
            if self.world.ask(Ask::Ready(number), text) != Reply::Yes {
                return Err(End::Skipped);
            }
        }
        match number {
            0 => tests::basics(self),
            2 => tests::held(self),
            3 => tests::big_files(self),
            4 => tests::continuing(self),
            5 => tests::interrupted_push(self),
            6 => tests::browsing(self),
            7 => tests::thumbnails(self),
            8 => tests::changes(self),
            9 => tests::locking(self),
            10 => tests::video(self),
            _ => tests::two_apps(self),
        }
    }

    /// Ends the test after Ctrl+C.
    pub fn check(&self) -> Result<(), End> {
        if self.interrupt.is_set() {
            return Err(End::Interrupted);
        }
        Ok(())
    }

    // The connection

    /// Tries once to open the phone and to read its storages.
    pub fn try_open(&self) -> Result<Arc<Session>, Code> {
        block_on(async {
            let session = self.manager.open(&self.phone.id).await?;
            session.storages().await?;
            Ok(session)
        })
    }

    /// Waits until the phone can be used, however long that takes.
    pub fn connect(&mut self) -> Result<Arc<Session>, End> {
        let mut told = None;
        loop {
            let code = match self.try_open() {
                Ok(session) => return Ok(session),
                Err(code) => code,
            };
            if told.as_ref() != Some(&code) {
                let hint = match &code {
                    Code::Gone => CONNECT.into(),
                    Code::NotReady => {
                        "Unlock the phone and choose \"File transfer\" on it.".to_owned()
                    }
                    Code::InUse => {
                        "Something else uses the phone. Quit Tether, Photos, Image Capture and Android tools."
                            .into()
                    }
                    code => format!("The phone can't be used: {code}. Unplug it and plug it in again."),
                };
                self.world
                    .say(&format!("{hint} (Or type s and Return to skip.)"));
                told = Some(code);
            }
            self.wait_a_little()?;
        }
    }

    /// Waits before looking again, unless the person has had enough.
    fn wait_a_little(&mut self) -> Result<(), End> {
        self.check()?;
        if self.world.typed() == Some(Typed::Skip) {
            return Err(End::Skipped);
        }
        self.world.pause(Duration::from_secs(1));
        Ok(())
    }

    /// Waits until something has happened. If the Mac can't tell, the person does, with
    /// Return.
    pub fn wait_until(
        &mut self,
        mut has_happened: impl FnMut(&mut Self) -> Option<bool>,
    ) -> Result<(), End> {
        let mut told = false;
        loop {
            self.check()?;
            let happened = has_happened(self);
            if happened == Some(true) {
                return Ok(());
            }
            if happened.is_none() && !told {
                self.world.say("Press Return when you have done it.");
                told = true;
            }
            match self.world.typed() {
                Some(Typed::Skip) => return Err(End::Skipped),
                Some(Typed::Return) if happened.is_none() => return Ok(()),
                Some(Typed::Return) => self.world.say("The Mac doesn't see that yet."),
                None => {}
            }
            self.world.pause(Duration::from_millis(500));
        }
    }

    pub fn is_listed(&mut self) -> Option<bool> {
        self.world.usb(&self.phone).listed
    }

    /// Lets go of the phone and connects without the core, for reading only.
    pub fn reader(&mut self) -> Result<Reader, End> {
        self.connect()?;
        block_on(self.manager.close(&self.phone.id));
        // A phone may need a moment before it can be opened again. Not verified on hardware.
        self.world.pause(Duration::from_secs(1));
        Ok(Reader::open(&self.phone)?)
    }

    /// What the phone says about itself, once.
    fn learn_facts(&mut self) {
        if self.report.facts.model.is_some() {
            return;
        }
        self.report.facts.model = Some(self.phone.name.clone());
        if let Ok(reader) = self.reader() {
            let (maker, model) = reader.model();
            reader.close();
            self.report.facts.maker = Some(maker).filter(|maker| !maker.is_empty());
            if !model.is_empty() {
                self.report.facts.model = Some(model);
            }
        }
        let text = "Which Android version does the phone have? It is in the phone's settings \
                    under \"About phone\". Type only the number, such as 16.";
        if let Reply::Text(version) = self.world.ask(Ask::Android, text) {
            // Nothing else than a number, because this is published.
            let is_version = version.len() <= 8
                && version.starts_with(|c: char| c.is_ascii_digit())
                && version.chars().all(|c| c.is_ascii_digit() || c == '.');
            if is_version {
                self.report.facts.android = Some(version);
            } else {
                self.world
                    .say("That isn't a version number, so it is left out.");
            }
        }
        let text = "Which cable is it?\n  1  The one that came with the phone\n  2  Another one\n  \
                    3  One with an adapter or a hub in between";
        if let Reply::Text(cable) = self.world.ask(Ask::Cable, text) {
            self.report.facts.cable = match cable.as_str() {
                "1" => Some("came with the phone".into()),
                "2" => Some("another one".into()),
                "3" => Some("with an adapter or a hub".into()),
                _ => None,
            };
        }
    }

    // The kit's own folder

    /// The folder for test files on the phone. Asks and creates it the first time.
    pub fn folder(&mut self) -> Result<DevicePath, End> {
        if let Some(run) = &self.run {
            if !self.may_write {
                return Err(refused());
            }
            if let Some(code) = &self.no_folder {
                return Err(code.clone().into());
            }
            return Ok(DevicePath::new(&format!("/{}", run.folder()))?);
        }
        let run = Run::new(&self.phone.name);
        let text = format!(
            "The next tests write to the phone. They create one new folder on it:\n\n    {}\n\n\
             Everything they do happens in that folder. Nothing else on the phone is changed, \
             and the folder is removed at the end. The test files need up to {:.1} GB there. \
             May the tool do that?",
            run.folder(),
            crate::stats::megabytes(self.plan.big) / 1000.0
        );
        let may_write = self.world.ask(Ask::MayWrite, &text) == Reply::Yes;
        if !may_write {
            self.check()?;
            // Nothing is made, so there is nothing to remember. Only don't ask again.
            self.run = Some(run);
            return Err(refused());
        }
        let session = self.connect()?;
        let internal = internal(&session)?;
        self.store.begin(&run)?;
        let name = run.folder();
        self.run = Some(run);
        self.may_write = true;
        let top = DevicePath::new("/")?;
        if let Err(error) = block_on(session.create_folder(internal.id, &top, &name)) {
            let code = Code::from(error);
            self.no_folder = Some(code.clone());
            return Err(code.into());
        }
        Ok(top.child(&name)?)
    }

    /// The run's folder for copies on the Mac.
    pub fn work(&self) -> Result<PathBuf, End> {
        Ok(self.store.work(self.run.as_ref().ok_or(Code::Mac)?))
    }

    /// The name of the kit's folder on the phone, for [`Reader::files`].
    pub fn folder_name(&self) -> Result<String, End> {
        Ok(self.run.as_ref().ok_or(Code::Mac)?.folder())
    }

    // Copying

    /// Copies a file from the kit's folder on the phone to the Mac.
    pub fn pull(&mut self, name: &str, during: &mut During) -> Result<Moved, End> {
        let session = self.connect()?;
        let path = self.folder()?.child(name)?;
        let storage = internal(&session)?.id;
        let into = MacFolder::open(&self.work()?).map_err(|error| Code::from(&error))?;
        let request = PullRequest {
            storage,
            path: &path,
            into: &into,
            on_conflict: OnConflict::Skip,
        };
        let stop = self.interrupt.for_copy();
        let mut watch = Watch::new(self.world, during);
        let mut progress = |now: Progress| {
            if watch.note(now) {
                stop.stop();
            }
        };
        let report = block_on(session.pull(request, &stop, &mut progress));
        Ok(watch.end(match &report {
            Ok(report) => match report.files().first().map(|file| &file.result) {
                Some(FileResult::Complete(_)) => Ok(()),
                Some(FileResult::NotCopied(error)) => Err(error.into()),
                Some(_) => Err(Code::NameTaken),
                None => Err(Code::NotFound),
            },
            Err(error) => Err(error.into()),
        }))
    }

    /// Copies a file from the Mac to the kit's folder on the phone.
    pub fn push(&mut self, name: &str, during: &mut During) -> Result<Moved, End> {
        let session = self.connect()?;
        let into = self.folder()?;
        let storage = internal(&session)?.id;
        self.push_to(&session, storage, &into, name, during)
    }

    pub fn push_to(
        &mut self,
        session: &Arc<Session>,
        storage: tether_core::StorageId,
        into: &DevicePath,
        name: &str,
        during: &mut During,
    ) -> Result<Moved, End> {
        let from = MacFolder::open(&self.work()?).map_err(|error| Code::from(&error))?;
        let request = PushRequest {
            from: &from,
            name,
            storage,
            into,
            on_conflict: OnConflict::Skip,
        };
        let stop = self.interrupt.for_copy();
        let mut watch = Watch::new(self.world, during);
        let mut progress = |now: Progress| {
            if watch.note(now) {
                stop.stop();
            }
        };
        let report = block_on(session.push(request, &stop, &mut progress));
        Ok(watch.end(match &report {
            Ok(report) => match report.files().first().map(|file| &file.result) {
                Some(PushResult::Complete(_)) => Ok(()),
                Some(PushResult::NotCopied(error)) => Err(error.into()),
                Some(_) => Err(Code::NameTaken),
                None => Err(Code::Mac),
            },
            Err(error) => Err(error.into()),
        }))
    }

    /// Creates a test file in the Mac's folder for copies.
    pub fn create(&mut self, name: &str, size: u64) -> Result<(), End> {
        let path = self.work()?.join(name);
        let _ = fs::remove_file(&path);
        pattern::create(&path, size, || self.interrupt.is_set())?;
        self.check()
    }

    /// Whether a copy on the Mac is a complete test file. Removes it.
    pub fn check_and_remove(&mut self, name: &str, size: u64) -> Result<bool, End> {
        let path = self.work()?.join(name);
        let result = pattern::check(&path, size, || self.interrupt.is_set())?;
        fs::remove_file(&path)?;
        result.ok_or(End::Interrupted)
    }

    /// Deletes a file that the kit made from its folder on the phone.
    pub fn delete(&mut self, name: &str) -> Result<(), End> {
        if name == BIG {
            self.has_big = false;
        }
        let session = self.connect()?;
        let path = self.folder()?.child(name)?;
        let storage = internal(&session)?.id;
        match block_on(session.delete(storage, &path)).map_err(Code::from) {
            Ok(()) | Err(Code::NotFound) => Ok(()),
            Err(code) => Err(code.into()),
        }
    }

    /// Makes sure that there is space for the large file on both sides.
    pub fn check_space(&mut self) -> Result<(), End> {
        self.folder()?;
        let needed = self.plan.big + self.plan.spare;
        let on_phone = internal(&self.connect()?)?.free;
        let on_phone = on_phone + if self.has_big { self.plan.big } else { 0 };
        let disk = rustix::fs::statvfs(self.work()?).map_err(|_| Code::Mac)?;
        let on_mac = disk.f_bavail.saturating_mul(disk.f_frsize);
        for (free, place) in [(on_phone, "phone"), (on_mac, "Mac")] {
            if free < needed {
                return Err(End::Because(Verdict::not_tested(format!(
                    "the {place} has too little free space, the test needs {:.1} GB",
                    crate::stats::megabytes(needed) / 1000.0
                ))));
            }
        }
        Ok(())
    }

    /// Makes sure that the large file is on the phone.
    pub fn need_big(&mut self) -> Result<(), End> {
        self.check_space()?;
        if self.has_big {
            return Ok(());
        }
        self.world.say("Sending the large test file to the phone.");
        self.push_big(&mut |_, _| false)?.result?;
        Ok(())
    }

    /// Sends the large file. The original is removed again if that worked.
    pub fn push_big(&mut self, during: &mut During) -> Result<Moved, End> {
        let original = self.work()?.join(BIG);
        // After an interrupted copy, it is still there.
        if !fs::metadata(&original).is_ok_and(|file| file.len() == self.plan.big) {
            self.create(BIG, self.plan.big)?;
        }
        let moved = self.push(BIG, during)?;
        if moved.result.is_ok() {
            self.has_big = true;
            fs::remove_file(original)?;
        }
        Ok(moved)
    }

    // Cleaning up

    /// Offers to remove what earlier runs have left on this phone.
    fn offer_earlier_runs(&mut self) {
        if std::mem::replace(&mut self.has_offered, true) {
            return;
        }
        let current = self.run.clone();
        let earlier = self.store.unfinished().unwrap_or_default();
        for run in earlier
            .into_iter()
            .filter(|run| Some(run) != current.as_ref())
        {
            if self.interrupt.is_set() {
                return;
            }
            self.world.say(&format!(
                "\nAn earlier run on \"{}\" was interrupted.",
                printable(&run.phone)
            ));
            self.offer_to_remove(&run);
        }
        // Found by its name only, so it could be anybody's.
        let unknown = self
            .connect()
            .ok()
            .and_then(|session| unknown_folders(&session, &self.store));
        if let Some(count @ 1..) = unknown.filter(|_| current.is_none()) {
            self.world.say(&format!(
                "There are {count} other folders on the phone whose names begin with {FOLDER}. This \
                 Mac has no record of them, so the tool leaves them alone. You can delete them on \
                 the phone."
            ));
        }
    }

    /// Says what a run left, asks, and removes exactly that.
    fn offer_to_remove(&mut self, run: &Run) -> bool {
        let Ok(session) = self.connect() else {
            return false;
        };
        let left = match block_on(left_on_phone(&session, run)) {
            Ok(left) => left,
            Err(code) => {
                self.world
                    .say(&format!("Could not look at the phone: {code}."));
                return false;
            }
        };
        if left.folders == 0 {
            if run.phone != self.phone.name {
                self.world.say("Its folder isn't on this phone.");
                let text = "Should the tool stop looking for it? Say no if you will connect that phone later.";
                if self.world.ask(Ask::Forget, text) != Reply::Yes {
                    return false;
                }
            }
            return self.forget(run);
        }
        let text = format!(
            "The folder {} is still on the phone, with {} test files ({:.1} MB). Remove it?",
            run.folder(),
            left.files,
            crate::stats::megabytes(left.bytes)
        );
        if self.world.ask(Ask::Remove, &text) != Reply::Yes {
            self.world.say(
                "It stays. The tool offers to remove it the next time, or you can delete it on the phone.",
            );
            return false;
        }
        self.remove(run)
    }

    /// Removes a run's folders. Returns whether nothing is left.
    fn remove(&mut self, run: &Run) -> bool {
        let removed = match self.connect() {
            Ok(session) => {
                let interrupt = self.interrupt.clone();
                block_on(remove_from_phone(&session, run, &interrupt))
            }
            Err(End::Broken(code)) => Err(code),
            Err(_) => Err(Code::Stopped),
        };
        match removed {
            Ok(0) => {
                self.world.say("The test files are gone from the phone.");
                self.forget(run)
            }
            Ok(foreign) => {
                self.world.say(&format!(
                    "The folder {} stays on the phone, because {foreign} things in it are not from this tool.",
                    run.folder()
                ));
                false
            }
            Err(code) => {
                self.world.say(&format!(
                    "The folder {} is still on the phone: {code}. The tool offers to remove it the next time.",
                    run.folder()
                ));
                false
            }
        }
    }

    fn forget(&mut self, run: &Run) -> bool {
        // The folder on the Mac is only forgotten once it is gone, too.
        let is_gone = matches!(self.store.clear_work(run), Ok(true));
        if !is_gone {
            let folder = self.store.work(run);
            self.world.say(&format!(
                "Some files stay on the Mac, in {}.",
                folder.display()
            ));
        }
        self.store.end(run).is_ok() && is_gone
    }

    fn finish(&mut self) -> bool {
        let Some(run) = self.run.clone().filter(|_| self.may_write) else {
            return true;
        };
        let was_interrupted = self.interrupt.is_set();
        self.report.ended_early |= was_interrupted;
        // The next Ctrl+C ends the cleaning up.
        self.interrupt.clear();
        if was_interrupted {
            self.offer_to_remove(&run)
        } else {
            self.world.say("\nRemoving the test files.");
            self.remove(&run)
        }
    }

    /// Tells the person to plug the phone in, and waits for it.
    pub fn plug_in(&mut self) -> Result<Arc<Session>, End> {
        self.world.act(Action::PlugIn);
        self.connect()
    }
}

fn refused() -> End {
    End::Because(Verdict::not_tested(
        "you didn't let the tool write to the phone",
    ))
}

/// The person's file names never get here, but the phone's name could be anything.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect()
}

pub fn internal(session: &Arc<Session>) -> Result<Storage, End> {
    let storages = block_on(session.storages())?;
    Ok(Storage::internal(&storages).ok_or(Code::NotReady)?.clone())
}

/// Reads a folder. An item that the phone can't describe is an error, because it would
/// be missing.
pub async fn list(
    session: &Arc<Session>,
    storage: tether_core::StorageId,
    path: &DevicePath,
) -> Result<Vec<Entry>, Code> {
    let mut listing = session.list(storage, path).await?;
    let mut entries = Vec::new();
    while let Some(page) = listing.next_page().await? {
        entries.extend(page);
    }
    if listing.unreadable() > 0 {
        return Err(Code::Other("the phone can't describe every file".into()));
    }
    Ok(entries)
}

/// Notes the progress of a copy.
struct Watch<'a, 'b> {
    world: &'a mut dyn World,
    during: &'a mut During<'b>,
    start: Instant,
    begun_at: Option<u64>,
    reached: u64,
}

impl<'a, 'b> Watch<'a, 'b> {
    fn new(world: &'a mut dyn World, during: &'a mut During<'b>) -> Self {
        Self {
            world,
            during,
            start: Instant::now(),
            begun_at: None,
            reached: 0,
        }
    }

    /// Returns whether the copy is to be stopped.
    fn note(&mut self, now: Progress) -> bool {
        // Once a file is done, it counts as complete even if it failed.
        if now.files > 0 {
            return false;
        }
        self.begun_at.get_or_insert(now.bytes);
        self.reached = now.bytes;
        self.world.progress(now.bytes, now.total_bytes);
        let part = crate::stats::megabytes(now.bytes) / crate::stats::megabytes(now.total_bytes);
        (self.during)(self.world, part)
    }

    fn end(self, result: Result<(), Code>) -> Moved {
        Moved {
            result,
            time: self.start.elapsed(),
            begun_at: self.begun_at.unwrap_or(0),
            reached: self.reached,
        }
    }
}

struct Left {
    folders: usize,
    files: usize,
    bytes: u64,
}

/// Finds the folders of a run, on every storage.
async fn folders_of(
    session: &Arc<Session>,
    run: &Run,
) -> Result<Vec<(tether_core::StorageId, DevicePath)>, Code> {
    let top = DevicePath::new("/")?;
    let mut folders = Vec::new();
    for storage in session.storages().await? {
        // Something else at the top that the phone can't describe doesn't matter.
        let mut listing = session.list(storage.id, &top).await?;
        while let Some(page) = listing.next_page().await? {
            for entry in page {
                if entry.kind == EntryKind::Folder && entry.name == run.folder() {
                    folders.push((storage.id, top.child(&entry.name)?));
                }
            }
        }
    }
    Ok(folders)
}

async fn left_on_phone(session: &Arc<Session>, run: &Run) -> Result<Left, Code> {
    let folders = folders_of(session, run).await?;
    let mut left = Left {
        folders: folders.len(),
        files: 0,
        bytes: 0,
    };
    for (storage, folder) in folders {
        for entry in list(session, storage, &folder).await? {
            if let EntryKind::File { size } = entry.kind {
                left.files += 1;
                left.bytes += size;
            }
        }
    }
    Ok(left)
}

/// Deletes what the kit made in a run's folders, one by one, and then the folders if
/// nothing else is in them. Returns how many things are not the kit's.
///
/// A folder is only deleted when it is empty, because deleting one deletes everything in
/// it.
async fn remove_from_phone(
    session: &Arc<Session>,
    run: &Run,
    interrupt: &Interrupt,
) -> Result<usize, Code> {
    let mut foreign = 0;
    for (storage, folder) in folders_of(session, run).await? {
        let moved = folder.child(MOVED)?;
        for path in [&moved, &folder] {
            let entries = match list(session, storage, path).await {
                Err(Code::NotFound) if path == &moved => continue,
                entries => entries?,
            };
            let mut others = 0;
            for entry in entries {
                if interrupt.is_set() {
                    return Err(Code::Stopped);
                }
                if matches!(entry.kind, EntryKind::File { .. }) && is_ours(&entry.name) {
                    session.delete(storage, &path.child(&entry.name)?).await?;
                } else {
                    others += 1;
                }
            }
            // Read again, because something can have been added in the meantime.
            if others == 0 && list(session, storage, path).await?.is_empty() {
                session.delete(storage, path).await?;
            } else {
                foreign += others.max(1);
            }
        }
    }
    Ok(foreign)
}

/// Folders that look like the kit's but aren't in the list.
fn unknown_folders(session: &Arc<Session>, store: &Store) -> Option<usize> {
    let known: Vec<_> = store.unfinished().ok()?.iter().map(Run::folder).collect();
    let top = DevicePath::new("/").ok()?;
    let storage = internal(session).ok()?.id;
    let entries = block_on(list(session, storage, &top)).ok()?;
    let looks_like =
        |entry: &&Entry| entry.name.starts_with(FOLDER) && !known.contains(&entry.name);
    Some(entries.iter().filter(looks_like).count())
}
