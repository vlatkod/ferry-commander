// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `freight pull`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferry_core::{
    DeviceManager, DevicePath, FileResult, MacFolder, Planned, PullError, PullPreview, PullReport,
    PullRequest, mac_name_key,
};

use crate::copy::{self, Foretold, Together};
use crate::failure::{FAILED, Failure};
use crate::phone::{Connected, Connector, Place};
use crate::progress::Meter;
use crate::reason::Reason;
use crate::report::{Kind, Outcome, Record, Report};
use crate::text::printable;
use crate::wait::Meant;
use crate::{CopyOptions, OnTaken, Terminal, wait};

pub async fn run(
    manager: &Arc<DeviceManager>,
    sources: &[String],
    target: &Path,
    options: &CopyOptions,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let into = open_target(target)?;
    let mut connector = Connector::new(manager);
    let result = async {
        let wait = options.common.wait;
        let phone = wait::repeat(manager, Meant::Paths(sources), wait, terminal, async || {
            connector.connect(sources).await
        });
        let phone = phone.await?;
        copy(&phone, (&into, target), options, terminal).await
    };
    let result = result.await;
    connector.close().await;
    result
}

pub fn open_target(path: &Path) -> Result<MacFolder, Failure> {
    MacFolder::open(path).map_err(|error| {
        let reason = copy::folder_reason(path, Reason::from(&error));
        let hint = if reason.code == "not_found" {
            " Create the folder first, for example with “mkdir -p”."
        } else {
            ""
        };
        Failure::new(
            FAILED,
            format!(
                "“{}” can't be used: {}.{hint} Nothing was copied.",
                printable(&path.to_string_lossy()),
                reason.text
            ),
        )
    })
}

async fn copy(
    phone: &Connected,
    (into, target): (&MacFolder, &Path),
    options: &CopyOptions,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let places = &phone.places;
    let names: Vec<_> = places
        .iter()
        .map(|place| place.path.components().last())
        .collect();
    copy::check_names(&names, options)?;

    let interrupt = terminal.interrupt.clone();
    let mut report = Report::new(options.common.json, options.dry_run);
    let mut together = Together::default();
    let mut foretold = Foretold::new(mac_name_key, options);
    let mut end = None;
    if options.dry_run || places.len() > 1 {
        for place in places {
            // Every other source would fail in the same way, perhaps after a long time.
            let preview = if let Some(end) = end {
                Err(copy::reason_of(end))
            } else {
                let request = request(place, into, options);
                let preview = phone.session.preview_pull(request, interrupt.stop()).await;
                preview.map_err(|error| Reason::from(&error))
            };
            match &preview {
                Ok(preview) => {
                    let sizes = preview.files.iter().map(|file| file.size);
                    together.add(preview.space, sizes);
                }
                Err(reason) => end = reason.end,
            }
            if options.dry_run {
                for mut record in foretell(place, target, preview) {
                    foretold.add(&mut record);
                    report.add(&record, terminal);
                }
            }
        }
    }
    let again = again(options);
    if options.dry_run {
        return report.finish(terminal, &phone.name, again, together.space);
    }
    interrupt.check()?;
    if end.is_none() {
        together.check()?;
    }

    let total = (places.len() > 1).then_some(together.amount);
    let mut meter = Meter::new(!terminal.shows_progress, total);
    for place in places {
        let result = if let Some(end) = report.end() {
            vec![unknown(place, copy::reason_of(end), Outcome::Failed)]
        } else {
            let mut show = copy::show(&mut meter, terminal);
            let pull =
                phone
                    .session
                    .pull(request(place, into, options), interrupt.stop(), &mut show);
            let result = pull.await;
            drop(show);
            done(place, target, result)
        };
        meter.clear(terminal.err);
        meter.finish_copy();
        for record in result {
            report.add(&record, terminal);
        }
    }
    report.finish(terminal, &phone.name, again, None)
}

fn request<'a>(place: &'a Place, into: &'a MacFolder, options: &CopyOptions) -> PullRequest<'a> {
    PullRequest {
        storage: place.storage.id,
        path: &place.path,
        into,
        on_conflict: options.on_conflict.into(),
    }
}

/// What the same command does if it is run again.
fn again(options: &CopyOptions) -> &'static str {
    match options.on_conflict {
        OnTaken::Skip => {
            "Run the same command again to copy the rest. It skips finished files, and continues a file that was cut off."
        }
        OnTaken::Replace => {
            "Run the same command again to copy the rest. It continues a file that was cut off, but copies finished files once more."
        }
        OnTaken::KeepBoth => {
            "The same command would copy finished files a second time. To copy the rest, name only what is missing."
        }
    }
}

/// Results for a whole source.
fn unknown(place: &Place, reason: Reason, result: Outcome) -> Record {
    let path = place.path.to_string();
    Record {
        kind: None,
        name: place.path.components().last().unwrap_or("/").into(),
        bytes: None,
        source: Some(path),
        target: None,
        result,
        reason: Some(reason),
        remembered: None,
    }
}

/// The path of an original and that of its copy. A name can be one that no path can hold.
fn paths(
    place: &Place,
    target: &Path,
    folder: &DevicePath,
    name: &str,
    copy: &str,
) -> (String, Option<String>) {
    let source = match folder.child(name) {
        Ok(path) => path.to_string(),
        Err(_) => format!("{folder}/{name}"),
    };
    let is_plain = folder.child(copy).is_ok();
    // A folder is copied under its own name.
    let above = place.path.components().count().saturating_sub(1);
    let mut path: PathBuf = target.into();
    path.extend(folder.components().skip(above));
    path.push(copy);
    (
        source,
        is_plain.then(|| path.to_string_lossy().into_owned()),
    )
}

fn foretell(place: &Place, target: &Path, preview: Result<PullPreview, Reason>) -> Vec<Record> {
    let preview = match preview {
        Ok(preview) => preview,
        Err(reason) => return vec![unknown(place, reason, Outcome::WouldFail)],
    };
    let mut records = Vec::with_capacity(preview.files.len());
    for file in preview.files {
        let (source, copy) = paths(place, target, &file.folder, &file.name, &file.name);
        let (result, reason) = plan(&file.plan);
        records.push(Record {
            kind: Some(Kind::File),
            bytes: Some(file.size),
            source: Some(source),
            target: copy,
            name: file.name,
            result,
            reason,
            remembered: None,
        });
    }
    let folders = preview.incomplete_folders;
    let folders = folders
        .iter()
        .map(|folder| (&folder.folder, &folder.reason));
    records.extend(incomplete(folders, Outcome::WouldFail));
    records.extend(not_shared(&preview.not_shared, Outcome::WouldLeaveOut));
    records
}

/// What a dry run says about one file.
pub fn plan<E>(plan: &Planned<E>) -> (Outcome, Option<Reason>)
where
    for<'a> Reason: From<&'a E>,
{
    match plan {
        Planned::Copy => (Outcome::WouldCopy, None),
        Planned::Replace => (Outcome::WouldReplace, None),
        Planned::KeepBoth => (Outcome::WouldKeepBoth, None),
        Planned::Skip => (Outcome::WouldSkip, Some(Reason::skipped())),
        Planned::LeftOut(reason) => (Outcome::WouldLeaveOut, Some((*reason).into())),
        Planned::Fail(error) => (Outcome::WouldFail, Some(error.into())),
        _ => (
            Outcome::WouldFail,
            Some(Reason::new("unknown", "nobody can tell")),
        ),
    }
}

fn done(place: &Place, target: &Path, result: Result<PullReport, PullError>) -> Vec<Record> {
    let report = match result {
        Ok(report) => report,
        Err(error) => return vec![unknown(place, Reason::from(&error), Outcome::Failed)],
    };
    let mut records = Vec::with_capacity(report.files().len());
    for file in report.files() {
        let mut copy = file.name.as_str();
        let mut bytes = None;
        let (result, reason) = match &file.result {
            FileResult::Complete(done) => {
                copy = done.name();
                bytes = Some(done.size());
                (Outcome::Copied, None)
            }
            FileResult::Skipped => (Outcome::Skipped, Some(Reason::skipped())),
            FileResult::NotCopied(error) => (Outcome::Failed, Some(error.into())),
            _ => (
                Outcome::Failed,
                Some(Reason::new("unknown", "nobody can tell")),
            ),
        };
        let (source, copy) = paths(place, target, &file.folder, &file.name, copy);
        records.push(Record {
            kind: Some(Kind::File),
            name: file.name.clone(),
            bytes,
            source: Some(source),
            target: copy,
            result,
            reason,
            remembered: None,
        });
    }
    let folders = report.incomplete_folders().iter();
    let folders = folders.map(|folder| (&folder.folder, &folder.reason));
    records.extend(incomplete(folders, Outcome::Failed));
    records.extend(not_shared(report.not_shared(), Outcome::LeftOut));
    records
}

/// Folders that have more in them than the phone shares.
fn not_shared(folders: &[DevicePath], result: Outcome) -> impl Iterator<Item = Record> {
    folders.iter().map(move |folder| Record {
        kind: Some(Kind::Folder),
        name: folder.components().last().unwrap_or("/").into(),
        bytes: None,
        source: Some(folder.to_string()),
        target: None,
        result,
        reason: Some(Reason::new(
            "not_shared",
            "it may have more in it that the phone doesn't share",
        )),
        remembered: None,
    })
}

pub fn incomplete<'a>(
    folders: impl Iterator<Item = (&'a DevicePath, &'a PullError)>,
    result: Outcome,
) -> impl Iterator<Item = Record> {
    folders.map(move |(folder, reason)| Record {
        kind: Some(Kind::Folder),
        name: folder.components().last().unwrap_or("/").into(),
        bytes: None,
        source: Some(folder.to_string()),
        target: None,
        result,
        reason: Some(reason.into()),
        remembered: None,
    })
}
