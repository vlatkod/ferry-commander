// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `tether push`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tether_core::{
    DeviceManager, DevicePath, Error, Leftover, LeftoverKind, MacFolder, Planned, PushBatch,
    PushError, PushPreview, PushReport, PushRequest, PushResult,
};

use crate::copy::{self, Together};
use crate::failure::Failure;
use crate::phone::{Connected, Connector};
use crate::progress::Meter;
use crate::pull::plan;
use crate::reason::Reason;
use crate::report::{Kind, Outcome, Record, Report};
use crate::{CopyOptions, OnTaken, Terminal, wait};

/// One file or folder that the user has named.
struct Source {
    /// As it was typed.
    path: PathBuf,
    /// The folder that it is in, to put in front of names. Empty for the current folder.
    parent: PathBuf,
    /// That folder and the name in it, or why it can't be copied.
    found: Result<(MacFolder, String), Reason>,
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
            found: Self::find(&full, &parent),
            parent,
        }
    }

    fn find(path: &Path, parent: &Path) -> Result<(MacFolder, String), Reason> {
        std::fs::symlink_metadata(path).map_err(|error| copy::mac_reason(&error))?;
        let name = path.file_name().ok_or_else(|| {
            Reason::new(
                "name_not_allowed",
                "a whole disk can't be copied. Name the folders on it",
            )
        })?;
        let name = name.to_str().ok_or_else(Reason::not_text)?;
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        let folder = MacFolder::open(parent)
            .map_err(|error| copy::folder_reason(parent, Reason::from(&error)))?;
        Ok((folder, name.into()))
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
        }
    }
}

/// Whether the user has named this original, not only a folder that it is in. Then it isn't
/// fine to leave it out because of what it is.
fn is_named(original: &Path) -> bool {
    original.components().count() == 1
}

pub async fn run(
    manager: &Arc<DeviceManager>,
    sources: &[PathBuf],
    target: &String,
    options: &CopyOptions,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let target = std::slice::from_ref(target);
    let mut connector = Connector::new(manager);
    let result = async {
        let wait = options.common.wait;
        let phone = wait::repeat(manager, Some(target), wait, terminal, async || {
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
    let into = &place.path;
    let found = sources
        .iter()
        .filter_map(|source| source.found.as_ref().ok());
    let names: Vec<_> = found.map(|(_, name)| Some(name.as_str())).collect();
    copy::check_names(&names, options)?;

    let interrupt = terminal.interrupt.clone();
    let mut batch = PushBatch::default();
    let mut report = Report::new(options.common.json, options.dry_run);
    let mut together = Together::default();
    if options.dry_run || names.len() > 1 {
        for source in sources {
            let preview = match &source.found {
                Ok((from, name)) => {
                    let request = PushRequest {
                        from,
                        name,
                        storage: place.storage.id,
                        into,
                        on_conflict: options.on_conflict.into(),
                    };
                    let preview = phone
                        .session
                        .preview_push(&mut batch, request, interrupt.stop());
                    let preview = preview.await;
                    check_target(preview.as_ref().err(), phone, into)?;
                    preview.map_err(|error| Reason::from(&error))
                }
                Err(reason) => Err(reason.clone()),
            };
            if let Ok(preview) = &preview {
                let sizes = preview.files.iter().filter_map(|file| file.size);
                together.add(preview.space, sizes);
            }
            if options.dry_run {
                for record in foretold(source, into, preview) {
                    report.add(&record, terminal);
                }
            }
        }
    }
    let again = again(options);
    if options.dry_run {
        return report.finish(terminal, &phone.name, again, together.space);
    }
    together.check()?;

    let total = (names.len() > 1).then_some(together.amount);
    let mut meter = Meter::new(!terminal.shows_progress, total);
    for source in sources {
        let records = match (&source.found, report.end()) {
            (_, Some(end)) => vec![source.unknown(copy::reason_of(end), Outcome::Failed)],
            (Err(reason), None) => vec![source.unknown(reason.clone(), Outcome::Failed)],
            (Ok((from, name)), None) => {
                let request = PushRequest {
                    from,
                    name,
                    storage: place.storage.id,
                    into,
                    on_conflict: options.on_conflict.into(),
                };
                let mut show = copy::show(&mut meter, terminal);
                let push =
                    phone
                        .session
                        .push_next(&mut batch, request, interrupt.stop(), &mut show);
                let result = push.await;
                drop(show);
                meter.clear(terminal.err);
                check_target(result.as_ref().err(), phone, into)?;
                done(source, into, result)
            }
        };
        meter.finish_copy();
        for record in records {
            report.add(&record, terminal);
        }
    }
    report.finish(terminal, &phone.name, again, None)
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
            | Error::AccessDenied),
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

fn foretold(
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
            // Its number is only chosen while copying.
            target: copy.filter(|_| result != Outcome::WouldKeepBoth),
            result,
            reason,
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
    }
}
