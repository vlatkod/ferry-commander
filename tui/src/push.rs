// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `freight push`

use std::path::{Path, PathBuf};

use ferry_core::{
    DevicePath, Error, Leftover, LeftoverKind, MacFolder, Planned, PushBatch, PushError,
    PushPreview, PushReport, PushRequest, PushResult, Shares, Stop, device_name_key,
};

use crate::copy::{self, Foretold, Together};
use crate::failure::{Failure, NOT_SHARED};
use crate::phone::{Connected, Connector, Place};
use crate::progress::{Amount, Meter};
use crate::pull::plan;
use crate::reason::{End, Reason};
use crate::report::{Kind, Outcome, Record, Report};
use crate::wait::{Meant, Phones};
use crate::{CopyOptions, OnTaken, Terminal, wait};

/// One file or folder that the user has named.
struct Source {
    /// As it was typed.
    path: PathBuf,
    /// The folder that it is in, to put in front of names. Empty for the current folder.
    parent: PathBuf,
    /// The name in that folder, or why it can't be copied.
    name: Result<String, Reason>,
}

impl Source {
    fn new(path: &Path) -> Self {
        let mut full = path.to_owned();
        // Such as "." or "..": the folder still has a name.
        if full.file_name().is_none()
            && let Ok(real) = full.canonicalize()
        {
            full = real;
        }
        let parent = full.parent().unwrap_or(Path::new("")).to_owned();
        Self {
            path: path.to_owned(),
            name: Self::find(&full),
            parent,
        }
    }

    fn find(path: &Path) -> Result<String, Reason> {
        std::fs::symlink_metadata(path).map_err(|error| copy::mac_reason(&error))?;
        let name = path.file_name().ok_or_else(|| {
            Reason::new(
                "name_not_allowed",
                "a whole disk can't be copied. Name the folders on it",
            )
        })?;
        name.to_str()
            .map(str::to_owned)
            .ok_or_else(Reason::not_text)
    }

    /// The folder and the name in it. The folder is only open for as long as it is needed:
    /// a terminal can only have 256 open files, unless it is told otherwise.
    fn open(&self) -> Result<(MacFolder, &str), Reason> {
        let name = self.name.as_ref().map_err(Clone::clone)?;
        let parent = if self.parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &self.parent
        };
        let folder = MacFolder::open(parent)
            .map_err(|error| copy::folder_reason(parent, Reason::from(&error)))?;
        Ok((folder, name))
    }

    fn unknown(&self, reason: Reason, result: Outcome) -> Record {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        Record {
            kind: None,
            name: name.to_string_lossy().into_owned(),
            bytes: None,
            source: Some(self.path.to_string_lossy().into_owned()),
            target: None,
            result,
            reason: Some(reason),
            remembered: None,
        }
    }
}

/// Whether the user has named this original, not only a folder that it is in. Then it isn't
/// fine to leave it out because of what it is.
fn is_named(original: &Path) -> bool {
    original.components().count() == 1
}

pub async fn run(
    phones: &Phones,
    sources: &[PathBuf],
    target: &String,
    options: &CopyOptions,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let target = std::slice::from_ref(target);
    let mut connector = Connector::new(phones);
    let result = async {
        let wait = options.common.wait;
        let phone = wait::repeat(phones, Meant::Paths(target), wait, terminal, async || {
            connector.connect(target).await
        });
        let phone = phone.await?;
        // Looked at last, because waiting can take long.
        let sources: Vec<_> = sources.iter().map(|path| Source::new(path)).collect();
        copy(&phone, &sources, options, terminal).await
    };
    let result = result.await;
    connector.close().await;
    result
}

async fn copy(
    phone: &Connected,
    sources: &[Source],
    options: &CopyOptions,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let Some(place) = phone.places.first() else {
        return Ok(());
    };
    let found = sources
        .iter()
        .filter_map(|source| source.name.as_ref().ok());
    let names: Vec<_> = found.map(|name| Some(name.as_str())).collect();
    copy::check_names(&names, options)?;
    if place.storage.shares != Shares::AllFiles {
        return Err(Failure::new(
            NOT_SHARED,
            format!(
                "{} shares only photos and videos, so nothing can be copied to it. Share all files in Freight Commander on the phone, or use a cable.",
                phone.name
            ),
        ));
    }

    let interrupt = terminal.interrupt.clone();
    let mut batch = PushBatch::default();
    let mut report = Report::new(options.common.json, options.dry_run);
    let mut amount = Amount::default();
    let again = again(options);
    if options.dry_run || names.len() > 1 {
        let tell = |record: &Record| {
            if options.dry_run {
                report.add(record, terminal);
            }
        };
        let target = (phone, place);
        let preview = preview(target, sources, options, &mut batch, interrupt.stop(), tell);
        let (together, end) = preview.await?;
        if options.dry_run {
            return report.finish(terminal, &phone.name, again, together.space);
        }
        interrupt.check()?;
        if end.is_none() {
            together.check()?;
        }
        amount = together.amount;
    }

    let total = (names.len() > 1).then_some(amount);
    let mut meter = Meter::new(!terminal.shows_progress, total);
    for source in sources {
        let records = match (report.end(), source.open()) {
            (Some(end), _) => vec![source.unknown(copy::reason_of(end), Outcome::Failed)],
            (None, Err(reason)) => vec![source.unknown(reason, Outcome::Failed)],
            (None, Ok((from, name))) => {
                let request = request(place, (&from, name), options);
                let mut show = copy::show(&mut meter, terminal);
                let push =
                    phone
                        .session
                        .push_next(&mut batch, request, interrupt.stop(), &mut show);
                let result = push.await;
                drop(show);
                meter.clear(terminal.err);
                check_target(result.as_ref().err(), phone, &place.path)?;
                done(source, &place.path, result)
            }
        };
        meter.finish_copy();
        for record in records {
            report.add(&record, terminal);
        }
    }
    report.finish(terminal, &phone.name, again, None)
}

fn request<'a>(
    place: &'a Place,
    (from, name): (&'a MacFolder, &'a str),
    options: &CopyOptions,
) -> PushRequest<'a> {
    PushRequest {
        from,
        name,
        storage: place.storage.id,
        into: &place.path,
        on_conflict: options.on_conflict.into(),
    }
}

/// Looks at all sources before the first one is copied. Returns why nothing can be copied.
async fn preview(
    (phone, place): (&Connected, &Place),
    sources: &[Source],
    options: &CopyOptions,
    batch: &mut PushBatch,
    stop: &Stop,
    mut tell: impl FnMut(&Record),
) -> Result<(Together, Option<End>), Failure> {
    let mut together = Together::default();
    let mut foretold = Foretold::new(device_name_key, options);
    let mut end = None;
    for source in sources {
        // Every other source would fail in the same way, perhaps after a long time.
        let preview = match (end, source.open()) {
            (Some(end), _) => Err(copy::reason_of(end)),
            (None, Err(reason)) => Err(reason),
            (None, Ok((from, name))) => {
                let request = request(place, (&from, name), options);
                let preview = phone.session.preview_push(batch, request, stop).await;
                check_target(preview.as_ref().err(), phone, &place.path)?;
                preview.map_err(|error| Reason::from(&error))
            }
        };
        match &preview {
            Ok(preview) => {
                let sizes = preview.files.iter().filter_map(|file| file.size);
                together.add(preview.space, sizes);
            }
            Err(reason) => end = reason.end,
        }
        for mut record in foretell(source, &place.path, preview) {
            foretold.add(&mut record);
            tell(&record);
        }
    }
    Ok((together, end))
}

/// Before the first file is sent, these are about the target folder. Every other source
/// would fail in the same way.
fn check_target(
    error: Option<&PushError>,
    phone: &Connected,
    into: &DevicePath,
) -> Result<(), Failure> {
    match error {
        Some(PushError::Device(
            error @ (Error::NotFound
            | Error::NotAFolder
            | Error::DuplicateName
            | Error::AccessDenied
            | Error::NotShared),
        )) => Err(Failure::from_core(error, &phone.name, Some(into))),
        _ => Ok(()),
    }
}

/// What the same command does if it is run again.
fn again(options: &CopyOptions) -> &'static str {
    match options.on_conflict {
        OnTaken::Skip => {
            "Run the same command again to copy the rest. It skips finished files, and starts a file that was cut off from the beginning."
        }
        OnTaken::Replace => {
            "Run the same command again to copy the rest. It copies finished files once more."
        }
        OnTaken::KeepBoth => {
            "The same command would copy finished files a second time. To copy the rest, name only what is missing."
        }
    }
}

/// Where the copy of an original goes. `None` if no phone could have that path.
fn target(into: &DevicePath, original: &Path) -> Option<String> {
    let mut names = original.components();
    let path = names.try_fold(into.clone(), |path, name| {
        path.child(name.as_os_str().to_str()?).ok()
    });
    path.map(|path| path.to_string())
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn foretell(
    source: &Source,
    into: &DevicePath,
    preview: Result<PushPreview, Reason>,
) -> Vec<Record> {
    let preview = match preview {
        Ok(preview) => preview,
        Err(reason) => return vec![source.unknown(reason, Outcome::WouldFail)],
    };
    let mut records = Vec::with_capacity(preview.files.len());
    for file in &preview.files {
        let (mut result, reason) = plan(&file.plan);
        if matches!(file.plan, Planned::LeftOut(_)) && is_named(&file.original) {
            result = Outcome::WouldFail;
        }
        let copy = target(into, &file.original);
        records.push(Record {
            kind: Some(Kind::File),
            name: name(&file.original),
            bytes: file.size,
            source: Some(shown(source, &file.original)),
            target: copy,
            result,
            reason,
            remembered: None,
        });
    }
    for folder in &preview.incomplete_folders {
        records.push(incomplete(
            source,
            &folder.folder,
            &folder.reason,
            Outcome::WouldFail,
        ));
    }
    records
}

fn shown(source: &Source, original: &Path) -> String {
    source.parent.join(original).to_string_lossy().into_owned()
}

fn done(source: &Source, into: &DevicePath, result: Result<PushReport, PushError>) -> Vec<Record> {
    let report = match result {
        Ok(report) => report,
        Err(error) => return vec![source.unknown(Reason::from(&error), Outcome::Failed)],
    };
    let mut records = Vec::with_capacity(report.files().len());
    for file in report.files() {
        let mut copy = target(into, &file.original);
        let mut bytes = None;
        let (result, reason) = match &file.result {
            PushResult::Complete(done) => {
                copy = Some(done.path().to_string());
                bytes = Some(done.size());
                (Outcome::Copied, None)
            }
            PushResult::Skipped => (Outcome::Skipped, Some(Reason::skipped())),
            PushResult::LeftOut(reason) if is_named(&file.original) => {
                (Outcome::Failed, Some((*reason).into()))
            }
            PushResult::LeftOut(reason) => (Outcome::LeftOut, Some((*reason).into())),
            PushResult::NotCopied(error) => (Outcome::Failed, Some(error.into())),
            _ => (
                Outcome::Failed,
                Some(Reason::new("unknown", "nobody can tell")),
            ),
        };
        records.push(Record {
            kind: Some(Kind::File),
            name: name(&file.original),
            bytes,
            source: Some(shown(source, &file.original)),
            target: copy,
            result,
            reason,
            remembered: None,
        });
        records.extend(file.leftovers.iter().map(leftover));
    }
    for folder in report.incomplete_folders() {
        records.push(incomplete(
            source,
            &folder.folder,
            &folder.reason,
            Outcome::Failed,
        ));
    }
    records.extend(report.earlier_leftovers().iter().map(leftover));
    records
}

fn incomplete(source: &Source, folder: &Path, reason: &PushError, result: Outcome) -> Record {
    Record {
        kind: Some(Kind::Folder),
        name: name(folder),
        bytes: None,
        source: Some(shown(source, folder)),
        target: None,
        result,
        reason: Some(reason.into()),
        remembered: None,
    }
}

/// Something that this copy or an earlier one has left on the phone. It is never deleted
/// here, because only the user can tell whether it is needed.
fn leftover(left: &Leftover) -> Record {
    let (code, text) = match left.kind {
        LeftoverKind::Unnamed => (
            "new_file",
            "may still be on the phone. It is a complete new file that didn't get its name",
        ),
        LeftoverKind::Replaced => (
            "old_file",
            "may still be on the phone. It is the complete old file that was to be replaced",
        ),
        _ => (
            "unfinished_copy",
            "may still be on the phone. It is an unfinished copy that you can delete",
        ),
    };
    Record {
        kind: Some(Kind::Leftover),
        name: left.path.components().last().unwrap_or("/").into(),
        bytes: None,
        source: None,
        target: Some(left.path.to_string()),
        result: Outcome::LeftBehind,
        reason: Some(Reason::new(code, text)),
        remembered: None,
    }
}
