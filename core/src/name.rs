// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which names a new or renamed item on a device may have.
//!
//! One set of rules is used for every storage. Internal storage may accept more,
//! but an SD card doesn't, and which one a path is on shouldn't change what a
//! name may be.

use unicode_normalization::UnicodeNormalization;

/// The longest name in bytes. Android's file systems allow this many, and
/// `FileUtils.buildValidFatFilename` in Android cuts names to it.
const MAX_BYTES: usize = 255;

/// The longest name in UTF-16 units that an MTP string can carry.
const MAX_UTF16_UNITS: usize = 254;

/// Why a name can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    /// Nothing but spaces and invisible characters.
    #[error("the name is empty")]
    Empty,
    /// `.` or `..`, which mean this folder and the one above.
    #[error("the name is reserved")]
    Reserved,
    /// A character that Android or an SD card can't store.
    #[error("the name contains {0:?}")]
    Forbidden(char),
    /// A dot or space at the end. FAT and exFAT drop dots there, so the item
    /// would get another name, possibly that of an existing one.
    #[error("the name ends with a dot or a space")]
    TrailingDotOrSpace,
    /// More than 255 bytes in UTF-8, or 254 units in UTF-16.
    #[error("the name is too long")]
    TooLong,
    /// Another item in the folder has this name, if upper and lower case are
    /// ignored, as Android does.
    #[error("the name is taken")]
    Taken,
}

/// Checks a name for a new or renamed item, for example while it is typed.
///
/// `others` are the names of the other items in the folder. Leave out the item
/// being renamed, so that the case of its own name can be changed. The name is
/// checked as it is, so trim it first if typed spaces shouldn't count.
///
/// # Errors
///
/// Returns why the name can't be used.
pub fn check_name<'a>(
    name: &str,
    others: impl IntoIterator<Item = &'a str>,
) -> Result<(), NameError> {
    if name.chars().all(|c| c.is_whitespace() || is_ignorable(c)) {
        return Err(NameError::Empty);
    }
    if name == "." || name == ".." {
        return Err(NameError::Reserved);
    }
    if let Some(character) = name.chars().find(|&character| is_forbidden(character)) {
        return Err(NameError::Forbidden(character));
    }
    if name.ends_with(['.', ' ']) {
        return Err(NameError::TrailingDotOrSpace);
    }
    if name.len() > MAX_BYTES || name.encode_utf16().count() > MAX_UTF16_UNITS {
        return Err(NameError::TooLong);
    }
    if is_taken(name, others) {
        return Err(NameError::Taken);
    }
    Ok(())
}

/// The characters that `FileUtils.isValidFatFilenameChar` in Android refuses.
/// SCR-6 names `/` and `:` of these.
fn is_forbidden(character: char) -> bool {
    matches!(
        character,
        '\0'..='\x1f' | '\x7f' | '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|'
    )
}

/// Whether a device could take `name` for one of `others`.
///
/// Android's MTP server compares names exactly, but its storage doesn't, so a
/// rename or move onto such a name would overwrite the other file.
pub(crate) fn is_taken<'a>(name: &str, others: impl IntoIterator<Item = &'a str>) -> bool {
    let name = fold(name);
    others.into_iter().any(|other| fold(other) == name)
}

/// A name as case-insensitive storage sees it: letter case, the two ways of
/// writing an accented letter, and invisible characters make no difference.
/// Where real storage keeps two such names apart, one is refused needlessly.
pub(crate) fn fold(name: &str) -> String {
    let visible: String = name
        .chars()
        .filter(|&character| !is_ignorable(character))
        // Before the case changes, because the capital form of U+0345 is a letter,
        // which the accents behind it would then belong to.
        .nfd()
        .collect();
    // This also counts the Turkish "ı" as "i", which refuses a name needlessly and is
    // harmless.
    ignore_case(&visible).nfd().collect()
}

/// Lower, upper, lower: "ẞ" only reaches "SS" by way of "ß", and both Greek sigmas match.
fn ignore_case(name: &str) -> String {
    name.to_lowercase().to_uppercase().to_lowercase()
}

/// The same for two names that a device could take for each other. Some storage would keep
/// them apart, so two copies to one folder are sometimes refused needlessly.
#[must_use]
pub fn device_name_key(name: &str) -> String {
    fold(name)
}

/// The same for two names that stand for one file on a Mac disk, as APFS decides it unless
/// the disk was formatted to tell upper and lower case apart. Unlike a device, it tells
/// "ı" from "i" and doesn't ignore invisible characters.
#[must_use]
pub fn mac_name_key(name: &str) -> String {
    let name: String = name.nfd().collect();
    let parts: Vec<_> = name.split('ı').map(ignore_case).collect();
    parts.join("ı").nfd().collect()
}

/// Whether two names differ at most in upper and lower case and in how an accent is
/// written. [`fold`] finds more names equal, which is right for refusing one but not
/// for choosing what to replace: "kız" and "kiz" are two people's names.
pub(crate) fn is_same_name(a: &str, b: &str) -> bool {
    let normal = |name: &str| name.nfc().collect::<String>().to_lowercase();
    normal(a) == normal(b)
}

/// `Default_Ignorable_Code_Point` from `DerivedCoreProperties.txt` of Unicode
/// 18.0.0, all of it. Linux leaves these out when it ignores case.
fn is_ignorable(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fff8}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str) -> Result<(), NameError> {
        check_name(name, ["Photo.jpg", "Caf\u{e9}", "straße"])
    }

    #[test]
    fn every_refusal_has_its_reason() {
        for name in ["", "  ", "\u{200b}", " \u{fe0f}\u{3164} "] {
            assert_eq!(check(name), Err(NameError::Empty), "{name:?}");
        }
        for name in [".", ".."] {
            assert_eq!(check(name), Err(NameError::Reserved), "{name}");
        }
        for character in "\"*/:<>?\\|\0\n\x1f\x7f".chars() {
            let name = format!("a{character}b");
            assert_eq!(check(&name), Err(NameError::Forbidden(character)));
        }
        for name in ["a.", "a ", "a. .", "..."] {
            assert_eq!(check(name), Err(NameError::TrailingDotOrSpace), "{name:?}");
        }
    }

    #[test]
    fn long_names_are_counted_in_bytes_and_utf16_units() {
        assert_eq!(check(&"a".repeat(254)), Ok(()));
        assert_eq!(check(&"a".repeat(255)), Err(NameError::TooLong));
        assert_eq!(check(&"写".repeat(85)), Ok(()));
        assert_eq!(check(&"写".repeat(86)), Err(NameError::TooLong));
    }

    #[test]
    fn names_that_storage_could_confuse_are_taken() {
        for name in [
            "Photo.jpg",
            "PHOTO.JPG",
            "Cafe\u{301}",
            "CAFÉ",
            "STRASSE",
            "STRA\u{1e9e}E",
            "Photo\u{34f}.jpg",
            "Photo\u{180e}.jpg",
            "Photo\u{1d17a}.jpg",
            "Pho\u{200b}to.jpg",
        ] {
            assert_eq!(check(name), Err(NameError::Taken), "{name:?}");
        }
        // Three ways to write the same two marks on one letter.
        let marks = [
            "\u{3ac}\u{345}",
            "\u{3b1}\u{301}\u{345}",
            "\u{3b1}\u{345}\u{301}",
        ];
        for name in marks {
            assert!(is_taken(name, [marks[2]]), "{name:?}");
        }
        for (a, b, is_same) in [
            ("A.JPG", "a.jpg", true),
            ("CAF\u{c9}", "cafe\u{301}", true),
            ("k\u{131}z", "kiz", false),
            ("K\u{131}z", "KIZ", false),
            ("Ma\u{df}e", "Masse", false),
            ("a\u{200b}", "a", false),
        ] {
            assert_eq!(fold(a), fold(b));
            assert_eq!(is_same_name(a, b), is_same, "{a} {b}");
        }
        for name in [" a", ".hidden", "Cafe", "写真 😀", "a+b,c;d=e[f]"] {
            assert_eq!(check(name), Ok(()), "{name}");
        }
    }

    /// Asks the disk itself.
    #[test]
    fn a_mac_disk_finds_the_same_names_equal() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        std::fs::write(path("case"), "").unwrap();
        if !path("CASE").exists() {
            // Not a Mac, or one with an unusual disk.
            return;
        }
        for (a, b, is_same) in [
            ("a.jpg", "A.JPG", true),
            ("caf\u{e9}", "CAFE\u{301}", true),
            ("stra\u{df}e", "STRASSE", true),
            ("\u{149}", "\u{2bc}N", true),
            ("\u{3c3}", "\u{3c2}", true),
            ("k\u{131}z", "kiz", false),
            ("K\u{131}z", "KIZ", false),
            ("b\u{200b}", "b", false),
            ("\u{fb01}", "fi", true),
            ("\u{b2}", "2", false),
        ] {
            std::fs::write(path(a), "").unwrap();
            assert_eq!(path(b).exists(), is_same, "{a} {b}");
            assert_eq!(mac_name_key(a) == mac_name_key(b), is_same, "{a} {b}");
            std::fs::remove_file(path(a)).unwrap();
        }
    }
}
