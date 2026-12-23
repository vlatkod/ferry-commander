// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `tether ls`

use std::time::{SystemTime, UNIX_EPOCH};

use tether_core::{DeviceId, DeviceManager, Entry, EntryKind, Storage};

use crate::failure::{FAILED, Failure, WRONG_USE};
use crate::phone_path::{self, Phone, Problem};
use crate::text::{self, printable};
use crate::{Options, Terminal, WAITING, json};

pub async fn run(
    manager: &DeviceManager,
    phone_path: &str,
    options: &Options,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let mut opened = None;
    let mut has_waited = false;
    let result = loop {
        match read(manager, phone_path, &mut opened).await {
            Err(failure) if options.wait && failure.can_wait() => {
                if !has_waited {
                    terminal.note(WAITING);
                    has_waited = true;
                }
                (terminal.pause)();
            }
            result => break result,
        }
    };
    if let Some(id) = opened {
        manager.close(&id).await;
    }

    let (mut entries, unreadable) = result?;
    entries.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.name.cmp(&b.name))
    });
    let lines: String = if options.json {
        entries.iter().map(json::entry).collect()
    } else {
        let year = current_year();
        entries.iter().map(|entry| line(entry, year)).collect()
    };
    terminal.print(&lines)?;

    if unreadable > 0 {
        return Err(Failure::new(
            FAILED,
            format!("the list is incomplete. The phone could not describe {unreadable} more."),
        ));
    }
    Ok(())
}

/// Reads the whole folder, and counts the items that couldn't be read. Stores
/// the phone in `opened`, so that it stays open while waiting for it.
async fn read(
    manager: &DeviceManager,
    phone_path: &str,
    opened: &mut Option<DeviceId>,
) -> Result<(Vec<Entry>, usize), Failure> {
    let phones = manager
        .discover()
        .await
        .map_err(|error| Failure::from_core(&error, "the phone", None))?;
    let names: Vec<_> = phones.iter().map(Phone::from).collect();
    let target = phone_path::resolve(phone_path, &names).map_err(|problem| match problem {
        Problem::NoSuchPhone(_) if phones.is_empty() => Failure::no_phone(),
        problem => explain(&problem),
    })?;
    let phone = &phones[target.phone];
    let name = crate::name(phone.name.as_deref());
    let failure = |error| Failure::from_core(&error, &name, Some(&target.path));

    let session = manager.open(&phone.id).await.map_err(failure)?;
    *opened = Some(phone.id.clone());
    let storages = session.storages().await.map_err(failure)?;
    let storage = phone_path::storage(&storages, target.storage.as_deref())
        .map_err(|matching| explain_storage(&name, &target, &storages, matching))?;

    let mut listing = session
        .list(storage.id, &target.path)
        .await
        .map_err(failure)?;
    let mut entries = Vec::new();
    while let Some(page) = listing.next_page().await.map_err(failure)? {
        entries.extend(page);
    }
    Ok((entries, listing.unreadable()))
}

fn explain(problem: &Problem) -> Failure {
    match problem {
        Problem::Invalid => Failure::new(
            WRONG_USE,
            "that is not a phone path. Write it like \"Pixel 9 Pro:/Download\", with the full path.",
        ),
        Problem::NoSuchPhone(name) => Failure::new(
            crate::failure::NO_PHONE,
            format!(
                "“{}” is not connected. Run `tether devices` to see the names and IDs.",
                printable(name)
            ),
        ),
        Problem::SharedName(name) => Failure::new(
            WRONG_USE,
            format!(
                "more than one connected phone is called “{}”. Use the ID from `tether devices` instead.",
                printable(name)
            ),
        ),
        Problem::SharedId(id) => Failure::new(
            WRONG_USE,
            format!(
                "more than one connected phone has the ID {}. Use the name instead, or unplug one.",
                printable(id)
            ),
        ),
    }
}

fn explain_storage(
    phone: &str,
    target: &phone_path::Target,
    storages: &[Storage],
    matching: usize,
) -> Failure {
    let wanted = printable(target.storage.as_deref().unwrap_or_default());
    if matching > 1 {
        return Failure::new(
            FAILED,
            format!("{phone} has {matching} storages called “{wanted}”."),
        );
    }
    let names: Vec<_> = storages.iter().map(|s| printable(&s.name)).collect();
    Failure::new(
        FAILED,
        format!(
            "{phone} has no storage called “{wanted}”. It has: {}.",
            names.join(", ")
        ),
    )
}

fn line(entry: &Entry, year: u16) -> String {
    let date = entry
        .modified
        .as_ref()
        .map_or_else(|| "-".to_owned(), |date| text::date(date, year));
    let (size, slash) = match entry.kind {
        EntryKind::File { size } => (text::size(size), ""),
        EntryKind::Folder => ("-".to_owned(), "/"),
        _ => ("-".to_owned(), ""),
    };
    format!("{date:<12}  {size:>5}  {}{slash}\n", printable(&entry.name))
}

/// The year in UTC, which is close enough to choose a date format.
fn current_year() -> u16 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    year(seconds / 86_400)
}

/// The year that contains the given day, counted from 1 January 1970.
fn year(mut day: u64) -> u16 {
    let mut year = 1970;
    loop {
        let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = if is_leap { 366 } else { 365 };
        if day < days {
            return year;
        }
        day -= days;
        year += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn years_start_on_the_right_day() {
        // Reference days from `date -u -r <seconds>`.
        for (day, expected) in [(0, 1970), (20_818, 2026), (20_819, 2027), (21_184, 2028)] {
            assert_eq!(year(day), expected, "{day}");
        }
    }
}
