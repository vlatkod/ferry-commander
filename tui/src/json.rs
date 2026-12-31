// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `--json` prints: one object per line.
//!
//! The field names are a public promise, described in `docs/cli.md`. Fields can
//! be added within 1.x, but not renamed or removed.

use std::fmt::Write;

use ferry_core::{
    ConnectedBy, DateTime, Device, DeviceStatus, Entry, EntryKind, Shares, SpaceNeeded, Storage,
};
use serde::Serialize;

use crate::report::{Counts, ImportTotals, Kind, Record};
use crate::text;

#[derive(Serialize)]
struct DeviceLine<'a> {
    id: String,
    name: Option<&'a str>,
    status: &'static str,
    connection: Option<&'static str>,
    access: Option<&'static str>,
    storages: Vec<StorageField<'a>>,
}

#[derive(Serialize)]
struct StorageField<'a> {
    name: &'a str,
    capacity: u64,
    free: u64,
    shares: &'static str,
}

#[derive(Serialize)]
struct EntryLine<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    bytes: Option<u64>,
    modified: Option<String>,
}

#[derive(Serialize)]
struct RecordLine<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    kind: Option<&'static str>,
    bytes: Option<u64>,
    source: Option<&'a str>,
    target: Option<&'a str>,
    result: &'static str,
    reason: Option<&'static str>,
    message: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remembered: Option<bool>,
}

#[derive(Serialize)]
struct SummaryLine {
    #[serde(rename = "type")]
    kind: &'static str,
    dry_run: bool,
    copied: usize,
    skipped: usize,
    left_out: usize,
    failed: usize,
    bytes: u64,
    needed: Option<u64>,
    free: Option<u64>,
    #[serde(flatten)]
    import: Option<ImportTotals>,
}

pub fn record(record: &Record) -> String {
    let reason = record.reason.as_ref();
    line(&RecordLine {
        name: &record.name,
        kind: record.kind.map(|kind| match kind {
            Kind::File => "file",
            Kind::Folder => "folder",
            Kind::Leftover => "leftover",
        }),
        bytes: record.bytes,
        source: record.source.as_deref(),
        target: record.target.as_deref(),
        result: record.result.words().0,
        reason: reason.map(|reason| reason.code),
        message: reason.map(|reason| reason.text.as_str()),
        remembered: record.remembered,
    })
}

pub fn summary(
    counts: &Counts,
    dry_run: bool,
    space: Option<&SpaceNeeded>,
    import: Option<ImportTotals>,
) -> String {
    let Counts {
        copied,
        skipped,
        left_out,
        failed,
        bytes,
    } = *counts;
    line(&SummaryLine {
        kind: "summary",
        dry_run,
        copied,
        skipped,
        left_out,
        failed,
        bytes,
        needed: space.map(SpaceNeeded::needed),
        free: space.map(SpaceNeeded::available),
        import,
    })
}

pub fn device(device: &Device) -> String {
    let storages: &[Storage] = match &device.status {
        DeviceStatus::Ready { storages } => storages,
        _ => &[],
    };
    line(&DeviceLine {
        id: device.id.short(),
        name: device.name.as_deref(),
        status: match &device.status {
            DeviceStatus::Ready { .. } => "ready",
            DeviceStatus::NotReady => "not_ready",
            DeviceStatus::InUse => "in_use",
            DeviceStatus::Away => "away",
            DeviceStatus::Reconnecting => "reconnecting",
            DeviceStatus::NotPaired => "not_paired",
            DeviceStatus::NetworkBlocked => "network_blocked",
            DeviceStatus::NotAllowed => "not_allowed",
            _ => "unavailable",
        },
        connection: device.connected_by.map(|way| match way {
            ConnectedBy::Cable => "usb",
            ConnectedBy::Wifi => "wifi",
        }),
        // A phone shares the same of all its storages.
        access: (storages.iter().map(|storage| storage.shares).max()).map(|shares| match shares {
            Shares::AllFiles => "all",
            Shares::Photos | Shares::ChosenPhotos => "photos",
        }),
        storages: storages
            .iter()
            .map(|storage| StorageField {
                name: &storage.name,
                capacity: storage.capacity,
                free: storage.free,
                shares: match storage.shares {
                    Shares::AllFiles => "all_files",
                    Shares::Photos => "photos",
                    Shares::ChosenPhotos => "chosen_photos",
                },
            })
            .collect(),
    })
}

pub fn entry(entry: &Entry) -> String {
    let (kind, bytes) = match entry.kind {
        EntryKind::File { size } => ("file", Some(size)),
        EntryKind::Folder => ("folder", None),
    };
    line(&EntryLine {
        name: &entry.name,
        kind,
        bytes,
        modified: entry.modified.as_ref().map(date),
    })
}

/// ISO 8601, with an offset only if the phone gives one.
fn date(date: &DateTime) -> String {
    let mut text = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        date.year, date.month, date.day, date.hour, date.minute, date.second
    );
    if let Some(minutes) = date.utc_offset_minutes {
        let sign = if minutes < 0 { '-' } else { '+' };
        let minutes = minutes.unsigned_abs();
        // Writing to a string can't fail.
        let _ = write!(text, "{sign}{:02}:{:02}", minutes / 60, minutes % 60);
    }
    text
}

fn line(value: &impl Serialize) -> String {
    // These types have no maps or custom code, the only ways this can fail.
    let json = serde_json::to_string(value).unwrap_or_default();
    // JSON allows some characters that a terminal would act on. They can only be
    // inside strings, where the escaped form means the same.
    let mut line = String::with_capacity(json.len() + 1);
    for c in json.chars() {
        if text::is_unsafe(c) {
            let _ = write!(line, "\\u{:04x}", u32::from(c));
        } else {
            line.push(c);
        }
    }
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_escaped_without_losing_anything() {
        let name = "\"\\ \x1b[2J \u{9b}2J \u{202e}gpj \x7f 写真";
        let line = line(&name);
        assert!(!line.trim_end().chars().any(text::is_unsafe), "{line}");
        assert_eq!(serde_json::from_str::<String>(&line).unwrap(), name);
    }
}
