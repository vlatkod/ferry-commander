// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `freight import`

use std::collections::{HashMap, HashSet};
use std::path::Path;

use ferry_core::{
    Error, HistoryError, ImportError, ImportHistory, ImportItem, ImportPlan, ImportReport,
    ImportResult, ImportTarget, MacFolder, PullError, mac_name_key,
};

use crate::failure::{self, FAILED, Failure};
use crate::phone::{Connected, Connector};
use crate::progress::Meter;
use crate::reason::{Reason, no_space};
use crate::report::{ImportTotals, Kind, Outcome, Record, Report};
use crate::same_phone::{self, Said};
use crate::text::{self, printable};
use crate::wait::{Meant, Phones};
use crate::{ImportOptions, Terminal, copy, pull, wait};

/// `support` is the folder "Application Support" of the user, where the history is.
pub async fn run(
    phones: &Phones,
    support: Option<&Path>,
    options: &ImportOptions,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let into = pull::open_target(&options.to)?;
    // Without the history, everything would be copied again.
    let support = support.ok_or_else(|| {
        Failure::new(
            FAILED,
            "your home folder can't be found, so there is no place for the import history. Nothing was copied.",
        )
    })?;
    let history = ImportHistory::new(support);
    let mut connector = Connector::new(phones);
    let result = async {
        let wait = options.common.wait;
        let phone = options.phone.as_deref();
        let meant = phone.map_or(Meant::Only, Meant::Phone);
        let phone = wait::repeat(phones, meant, wait, terminal, async || {
            connector.connect_only(phone).await
        });
        let phone = phone.await?;
        import(&phone, &history, &into, options, terminal).await
    };
    let result = result.await;
    connector.close().await;
    result
}

async fn import(
    phone: &Connected,
    history: &ImportHistory,
    into: &MacFolder,
    options: &ImportOptions,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let interrupt = terminal.interrupt.clone();
    let model = phone.model.as_deref();
    let find = async || {
        let plan = history.find_new(&phone.session, model, interrupt.stop());
        let plan = plan.await;
        interrupt.check()?;
        plan.map_err(|error| explain(&error, &phone.name, history))
    };
    let mut plan = find().await?;
    // Asked before anything is copied, and before the count, because the answer changes it.
    if is_answered(phone, &plan, history, options, terminal)? {
        plan = find().await?;
    }

    if plan.is_history_damaged() {
        terminal.note(
            "note: parts of the import history are damaged. Photos that were imported before may be imported again.",
        );
    }
    let json = options.common.json;
    let items = plan.items();
    let is_complete = plan.incomplete_folders().is_empty();
    if !json {
        if !items.is_empty() {
            let count = items.len();
            let what = if count == 1 { "item" } else { "items" };
            let size = text::size(plan.bytes());
            terminal.note(&format!("{count} new {what} ({size}) on {}.", phone.name));
        } else if is_complete {
            // With a folder that couldn't be read, there may be more.
            terminal.note(&if plan.imported() > 0 {
                "Nothing new since the last import.".to_owned()
            } else {
                format!("No photos or videos found on {}.", phone.name)
            });
            return Ok(());
        }
    }

    let target = ImportTarget {
        into,
        by_day: options.by_day,
    };
    let mut report = Report::new(json, options.dry_run);
    report.set_import(ImportTotals {
        photos: plan.photos(),
        videos: plan.videos(),
        already_imported: plan.imported(),
        other_files: plan.other_files(),
        history_damaged: plan.is_history_damaged(),
    });
    let folders = plan.incomplete_folders().iter();
    let folders = folders.map(|folder| (&folder.folder, &folder.reason));

    if options.dry_run {
        let space = plan.space(target);
        let space = space.map_err(|error| explain(&error.into(), &phone.name, history))?;
        for record in foretell(&plan, options) {
            report.add(&record, terminal);
        }
        for record in pull::incomplete(folders, Outcome::WouldFail) {
            report.add(&record, terminal);
        }
        return report.finish(terminal, &phone.name, AGAIN, Some(space));
    }

    let mut meter = Meter::new(!terminal.shows_progress, None);
    let result = {
        let mut show = copy::show(&mut meter, terminal);
        let import = phone
            .session
            .import(&plan, target, history, interrupt.stop(), &mut show);
        import.await
    };
    meter.clear(terminal.err);
    let done = result.map_err(|error| {
        let mut failure = explain(&error, &phone.name, history);
        if failure.code == FAILED {
            failure.message.push_str(" Nothing was imported.");
        }
        failure
    })?;

    record(&done, &plan, &options.to, &mut report, terminal);
    for record in pull::incomplete(folders, Outcome::Failed) {
        report.add(&record, terminal);
    }
    let result = report.finish(terminal, &phone.name, AGAIN, None);
    match (result, done.ended) {
        (Err(failure), _) if failure.code == failure::STOPPED => Err(failure),
        // What `finish` can't know about.
        (
            _,
            Some(
                error @ (ImportError::History(_)
                | ImportError::Copy(PullError::Device(Error::InUse))),
            ),
        ) => Err(explain(&error, &phone.name, history)),
        (result, _) => result,
    }
}

/// Finds out whether this is a phone that was used with a cable, if that matters and isn't known.
/// Returns whether something has changed.
fn is_answered(
    phone: &Connected,
    plan: &ImportPlan,
    history: &ImportHistory,
    options: &ImportOptions,
    terminal: &mut Terminal<'_>,
) -> Result<bool, Failure> {
    let on_history = |error| explain_history(&error, history);
    let known = plan.could_be();
    let said = if let Some(choice) = &options.same_phone {
        let model = phone.model.as_deref();
        same_phone::chosen(choice, &phone.session, model, history).map_err(on_history)??
    } else if known.is_empty() {
        Said::Nothing
    } else if options.dry_run {
        // It writes nothing, so it can't remember an answer.
        terminal.note(NOT_COMPARED);
        Said::Nothing
    } else if let Some(mut person) = terminal.person.take().filter(|_| !options.common.json) {
        let said = same_phone::ask(&mut *person, &phone.name, known, terminal)?;
        if matches!(said, Said::Nothing) {
            terminal.note(NOT_COMPARED);
        }
        said
    } else {
        return Err(same_phone::unanswered(known));
    };
    let (Said::Answer(answer), Some(paired)) = (said, phone.session.paired_id()) else {
        return Ok(false);
    };
    history
        .set_same_phone(paired, &answer)
        .map_err(on_history)?;
    Ok(true)
}

/// SAME-4
const NOT_COMPARED: &str = "note: it isn't known whether you have used this phone with a cable. Photos that were imported with a cable can be offered again.";

const AGAIN: &str = "Run the same command again to copy the rest. It skips imported files, and continues a file that was cut off.";

/// One line for each file in the plan, also for those that had no turn.
fn record(
    done: &ImportReport,
    plan: &ImportPlan,
    to: &Path,
    report: &mut Report,
    terminal: &mut Terminal<'_>,
) {
    for file in &done.files {
        let mut record = line(&file.item, Outcome::Failed);
        match &file.result {
            ImportResult::Copied {
                copy,
                is_remembered,
            } => {
                record.result = Outcome::Copied;
                record.target = Some(shown_path(&to.join(copy)));
                record.remembered = Some(*is_remembered);
            }
            ImportResult::NotCopied(error) => {
                record.reason = Some(error.into());
                record.remembered = Some(false);
            }
            _ => {
                record.reason = Some(Reason::new("unknown", "nobody can tell"));
                record.remembered = Some(false);
            }
        }
        report.add(&record, terminal);
        if record.result == Outcome::Copied && record.remembered == Some(false) {
            let why = if file.item.modified.is_none() {
                "the phone gives no date for it"
            } else {
                "it couldn't be noted in the import history"
            };
            let source = printable(&file.item.path.to_string());
            terminal.note(&format!(
                "note: {source}: it will be offered again next time, because {why}."
            ));
        }
    }
    let untried = plan.items().get(done.files.len()..).unwrap_or_default();
    let reason = match &done.ended {
        Some(ImportError::Copy(error)) => Reason::from(error),
        Some(ImportError::History(_)) => {
            Reason::new("history_unavailable", "the import history can't be used")
        }
        None => Reason::new("unknown", "nobody can tell"),
    };
    for item in untried {
        let mut record = line(item, Outcome::Failed);
        record.reason = Some(reason.clone());
        record.remembered = Some(false);
        report.add_untried(&record, terminal);
    }
}

/// What a dry run says about each file.
fn foretell(plan: &ImportPlan, options: &ImportOptions) -> Vec<Record> {
    // Names that earlier files of this import will have.
    let mut taken = HashSet::new();
    // For each day, whether something that isn't a folder has the name of its folder.
    let mut blocked = HashMap::new();
    let records = plan.items().iter().map(|item| {
        let mut record = line(item, Outcome::WouldCopy);
        let mut target = options.to.clone();
        if let Some(day) = item.day.as_deref().filter(|_| options.by_day) {
            target.push(day);
            // A link counts too: the copy doesn't follow it.
            let is_blocked = *blocked.entry(day).or_insert_with(|| {
                let found = target.symlink_metadata();
                found.is_ok_and(|found| !found.is_dir())
            });
            if is_blocked {
                record.result = Outcome::WouldFail;
                record.reason = Some(Reason::in_the_way());
                return record;
            }
        }
        target.push(&record.name);
        let is_new = taken.insert(mac_name_key(&target.to_string_lossy()));
        if is_new && target.symlink_metadata().is_err() {
            record.target = Some(shown_path(&target));
        } else {
            // The number in its name is only chosen while copying.
            record.result = Outcome::WouldKeepBoth;
        }
        record
    });
    records.collect()
}

fn line(item: &ImportItem, result: Outcome) -> Record {
    Record {
        kind: Some(Kind::File),
        name: item.path.components().last().unwrap_or("/").into(),
        bytes: Some(item.size),
        source: Some(item.path.to_string()),
        target: None,
        result,
        reason: None,
        remembered: None,
    }
}

fn shown_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn explain(error: &ImportError, phone: &str, history: &ImportHistory) -> Failure {
    let error = match error {
        ImportError::History(error) => return explain_history(error, history),
        ImportError::Copy(error) => error,
    };
    match error {
        PullError::Device(error) => Failure::from_core(error, phone, None),
        PullError::Stopped => Failure::stopped(),
        PullError::NotEnoughSpace { needed, available } => {
            Failure::new(FAILED, format!("{}.", no_space(*needed, *available)))
        }
        other => Failure::new(FAILED, format!("{}.", Reason::from(other).text)),
    }
}

/// Not the code for a phone in use: it is a file on the Mac.
fn explain_history(error: &HistoryError, history: &ImportHistory) -> Failure {
    Failure::new(FAILED, history_problem(error, history))
}

/// One or two sentences.
pub fn history_problem(error: &HistoryError, history: &ImportHistory) -> String {
    match error {
        HistoryError::InUse => {
            "the import history is in use by another app or another freight command. Try again in a moment."
                .into()
        }
        HistoryError::Newer => {
            "the import history was saved by a newer version of Freight Commander. Update freight, then try again."
                .into()
        }
        HistoryError::Disk { detail } => format!(
            "the import history can't be used ({}). It is at “{}”.",
            printable(detail),
            printable(&history.path().to_string_lossy())
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_with_the_history_is_explained_and_is_not_a_busy_phone() {
        let history = ImportHistory::new(Path::new("/nowhere"));
        let disk = HistoryError::Disk {
            detail: "full\u{1b}".into(),
        };
        for (error, words) in [
            (HistoryError::InUse, "in use"),
            (HistoryError::Newer, "Update freight"),
            (disk, "full␛"),
        ] {
            let failure = explain(&error.into(), "Pixel", &history);
            assert_eq!(failure.code, FAILED);
            assert!(failure.message.contains(words), "{}", failure.message);
        }
    }
}
