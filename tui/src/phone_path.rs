// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phone paths such as `Pixel 9 Pro:/Download` or `b81c/SD card:/Movies`.
//!
//! Phone and storage names can contain `/` and `:`, and so can folders. The text
//! alone is therefore not enough: it is compared with the connected phones.

use tether_core::{Device, DevicePath, Error, FoundDevice, Storage};

/// Where a phone path leads.
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    /// Position of the phone in the list it was looked up in.
    pub phone: usize,
    /// The storage name, or `None` for the internal storage.
    pub storage: Option<String>,
    pub path: DevicePath,
}

/// Why a phone path leads nowhere.
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    /// It doesn't have the form of a phone path.
    Invalid,
    /// No connected phone has this name or ID.
    NoSuchPhone(String),
    /// Several connected phones have this name.
    SharedName(String),
    /// Several connected phones have this short ID.
    SharedId(String),
}

/// What identifies a connected phone in a phone path.
pub struct Phone {
    pub id: String,
    pub name: Option<String>,
}

impl From<&FoundDevice> for Phone {
    fn from(device: &FoundDevice) -> Self {
        Self {
            id: device.id.short(),
            name: device.name.clone(),
        }
    }
}

impl From<&Device> for Phone {
    fn from(device: &Device) -> Self {
        Self {
            id: device.id.short(),
            name: device.name.clone(),
        }
    }
}

/// Finds the phone, storage and folder that `text` means.
///
/// An ID wins over a name, so a phone can always be reached by its ID. After
/// that, the first `:/` that follows a connected phone counts, so later ones can
/// be part of the path.
pub fn resolve(text: &str, phones: &[Phone]) -> Result<Target, Problem> {
    let splits: Vec<_> = text
        .match_indices(":/")
        .map(|(at, _)| (&text[..at], &text[at + 1..]))
        .collect();
    let Some((first, _)) = splits.first() else {
        return Err(Problem::Invalid);
    };

    for (head, path) in &splits {
        if let Some(found) = find(head, phones, is_id, Problem::SharedId)? {
            return target(found, path);
        }
    }
    for (head, path) in &splits {
        if let Some(found) = find(head, phones, is_name, Problem::SharedName)? {
            return target(found, path);
        }
    }
    Err(Problem::NoSuchPhone((*first).to_owned()))
}

/// Finds the one phone with this ID or name, by the same rules as in a phone path.
pub fn phone(text: &str, phones: &[Phone]) -> Result<usize, Problem> {
    type Rule = (fn(&Phone, &str) -> bool, fn(String) -> Problem);
    let rules: [Rule; 2] = [(is_id, Problem::SharedId), (is_name, Problem::SharedName)];
    for (matches, shared) in rules {
        let mut found = phones.iter().enumerate();
        let mut found = found.by_ref().filter(|(_, phone)| matches(phone, text));
        match (found.next(), found.next()) {
            (Some((index, _)), None) => return Ok(index),
            (Some(_), Some(_)) => return Err(shared(text.to_owned())),
            _ => {}
        }
    }
    Err(Problem::NoSuchPhone(text.to_owned()))
}

fn is_id(phone: &Phone, text: &str) -> bool {
    phone.id == text
}

fn is_name(phone: &Phone, text: &str) -> bool {
    let name = phone.name.as_deref().map(str::trim);
    name.is_some_and(|name| !name.is_empty() && name == text.trim())
}

type Found<'a> = (usize, Option<&'a str>);

/// Looks for a phone that `head` names, alone or followed by a storage.
fn find<'a>(
    head: &'a str,
    phones: &[Phone],
    matches: impl Fn(&Phone, &str) -> bool,
    shared: impl Fn(String) -> Problem,
) -> Result<Option<Found<'a>>, Problem> {
    let with_storage = head
        .match_indices('/')
        .map(|(at, _)| (&head[..at], Some(&head[at + 1..])));
    let mut found = None;
    for (phone_text, storage) in std::iter::once((head, None)).chain(with_storage) {
        for (index, phone) in phones.iter().enumerate() {
            if matches(phone, phone_text) && found.replace((index, storage)).is_some() {
                return Err(shared(phone_text.to_owned()));
            }
        }
    }
    Ok(found)
}

fn target((phone, storage): Found<'_>, path: &str) -> Result<Target, Problem> {
    Ok(Target {
        phone,
        storage: storage.map(str::to_owned),
        path: DevicePath::new(path).map_err(|_: Error| Problem::Invalid)?,
    })
}

/// Picks the storage with this name. Without a name, picks the internal one.
/// Fails with the number of storages that match.
pub fn storage<'a>(storages: &'a [Storage], name: Option<&str>) -> Result<&'a Storage, usize> {
    let Some(name) = name else {
        return Storage::internal(storages).ok_or(0);
    };
    let mut matching = storages
        .iter()
        .filter(|storage| storage.name.trim() == name.trim());
    match (matching.next(), matching.count()) {
        (Some(storage), 0) => Ok(storage),
        (None, _) => Err(0),
        (Some(_), more) => Err(more + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phones() -> Vec<Phone> {
        [
            ("4f2a", "Pixel 9 Pro"),
            ("b81c", "Galaxy Tab"),
            ("0001", "Twin"),
            ("0002", "Twin"),
            ("0003", "Odd/name:/x "),
            ("0004", "4f2a"),
        ]
        .map(|(id, name)| Phone {
            id: id.into(),
            name: Some(name.into()),
        })
        .into()
    }

    fn check(text: &str, phone: usize, storage: Option<&str>, path: &str) {
        let expected = Target {
            phone,
            storage: storage.map(str::to_owned),
            path: DevicePath::new(path).unwrap(),
        };
        assert_eq!(resolve(text, &phones()), Ok(expected), "{text}");
    }

    #[test]
    fn finds_phones_by_name_or_id_with_an_optional_storage() {
        check("Pixel 9 Pro:/Download", 0, None, "/Download");
        check("b81c:/", 1, None, "/");
        check("b81c/SD card:/Movies", 1, Some("SD card"), "/Movies");
        check("Galaxy Tab/A/B: c:/x", 1, Some("A/B: c"), "/x");
    }

    #[test]
    fn colons_later_in_the_path_belong_to_the_path() {
        check("Pixel 9 Pro:/a:b/c", 0, None, "/a:b/c");
        check("b81c:/backup/SD card:/x", 1, None, "/backup/SD card:/x");
        check("b81c/SD card:/a:/b", 1, Some("SD card"), "/a:/b");
    }

    #[test]
    fn unusual_phone_names_still_work() {
        check("Odd/name:/x:/Download", 4, None, "/Download");
        check("0003:/Download", 4, None, "/Download");
    }

    #[test]
    fn an_id_wins_over_a_name() {
        check("4f2a:/Download", 0, None, "/Download");
    }

    #[test]
    fn ambiguous_phones_are_refused() {
        let shared = |text: &str| resolve(text, &phones());
        assert_eq!(shared("Twin:/x"), Err(Problem::SharedName("Twin".into())));
        assert_eq!(
            shared("Twin/SD:/x"),
            Err(Problem::SharedName("Twin".into()))
        );
        check("0002:/x", 3, None, "/x");

        let same_id = ["A", "B"].map(|name| Phone {
            id: "aaaa".into(),
            name: Some(name.into()),
        });
        assert_eq!(
            resolve("aaaa:/x", &same_id),
            Err(Problem::SharedId("aaaa".into()))
        );
    }

    #[test]
    fn a_phone_alone_is_found_by_the_same_rules() {
        let find = |text: &str| phone(text, &phones());
        assert_eq!(find("Galaxy Tab "), Ok(1));
        assert_eq!(find("0002"), Ok(3));
        // An ID wins over a name, and a name is never split.
        assert_eq!(find("4f2a"), Ok(0));
        assert_eq!(find("Odd/name:/x"), Ok(4));
        assert_eq!(find("Twin"), Err(Problem::SharedName("Twin".into())));
        for text in ["", "Nokia", "b81c/SD card"] {
            assert_eq!(find(text), Err(Problem::NoSuchPhone(text.into())));
        }
    }

    #[test]
    fn other_text_is_refused() {
        for text in ["", "Pixel 9 Pro", "Pixel 9 Pro:", "Pixel 9 Pro:Download"] {
            assert_eq!(resolve(text, &phones()), Err(Problem::Invalid), "{text}");
        }
        assert_eq!(
            resolve("Pixel 9 Pro:/a/../b", &phones()),
            Err(Problem::Invalid)
        );
        assert_eq!(
            resolve("Nokia:/x", &phones()),
            Err(Problem::NoSuchPhone("Nokia".into()))
        );
        assert_eq!(
            resolve(":/x", &[]),
            Err(Problem::NoSuchPhone(String::new()))
        );
    }
}
