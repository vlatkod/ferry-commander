// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `freight ls`

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ferry_core::{DeviceManager, Entry, EntryKind};

use crate::failure::{FAILED, Failure};
use crate::interrupt::Interrupt;
use crate::phone::Connector;
use crate::text::{self, printable};
use crate::wait::Meant;
use crate::{Options, Terminal, json, wait};

pub async fn run(
    manager: &Arc<DeviceManager>,
    path: &String,
    options: &Options,
    terminal: &mut Terminal<'_>,
) -> Result<(), Failure> {
    let paths = std::slice::from_ref(path);
    let mut connector = Connector::new(manager);
    let interrupt = terminal.interrupt.clone();
    let result = wait::repeat(
        manager,
        Meant::Paths(paths),
        options.wait,
        terminal,
        async || read(&mut connector, paths, &interrupt).await,
    )
    .await;
    connector.close().await;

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

/// Reads the whole folder, and counts the items that couldn't be read.
async fn read(
    connector: &mut Connector,
    paths: &[String],
    interrupt: &Interrupt,
) -> Result<(Vec<Entry>, usize), Failure> {
    let phone = connector.connect(paths).await?;
    let mut entries = Vec::new();
    let mut unreadable = 0;
    for place in &phone.places {
        let failure = |error| Failure::from_core(&error, &phone.name, Some(&place.path));
        let listing = phone.session.list(place.storage.id, &place.path).await;
        let mut listing = listing.map_err(failure)?;
        while let Some(page) = listing.next_page().await.map_err(failure)? {
            interrupt.check()?;
            entries.extend(page);
        }
        unreadable += listing.unreadable();
    }
    Ok((entries, unreadable))
}

fn line(entry: &Entry, year: u16) -> String {
    let date = entry
        .modified
        .as_ref()
        .map_or_else(|| "-".to_owned(), |date| text::date(date, year));
    let (size, slash) = match entry.kind {
        EntryKind::File { size } => (text::size(size), ""),
        EntryKind::Folder => ("-".to_owned(), "/"),
    };
    format!("{date:<12}  {size:>5}  {}{slash}\n", printable(&entry.name))
}

/// The year in UTC, which is close enough to choose a date format.
pub fn current_year() -> u16 {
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
