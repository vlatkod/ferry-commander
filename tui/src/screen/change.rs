// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Makes folders, renames and deletes, by the same rules as the Mac app: nothing is ever
//! replaced, and on the Mac everything that is deleted goes to the Trash (TUI-12).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use ferry_core::{
    ChangeError, DateTime, DevicePath, EntryKind, Error, NameError, Session, Stop, StorageId,
    UsageFile, mac_name_key,
};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;

use super::mac;
use super::pane::Item;

/// Why something on the Mac wasn't changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacError {
    Name(NameError),
    Gone,
    /// It isn't what the user saw any more.
    Changed,
    NoPermission,
    Full,
    /// Its drive has no Trash. Nothing is ever deleted for good instead.
    NoTrash,
    Other(String),
}

impl From<io::Error> for MacError {
    fn from(error: io::Error) -> Self {
        match Errno::from_io_error(&error) {
            Some(Errno::EXIST | Errno::NOTEMPTY) => Self::Name(NameError::Taken),
            Some(Errno::NAMETOOLONG) => Self::Name(NameError::TooLong),
            Some(Errno::NOENT | Errno::NOTDIR) => Self::Gone,
            Some(Errno::PERM | Errno::ACCESS | Errno::ROFS) => Self::NoPermission,
            Some(Errno::NOSPC | Errno::DQUOT) => Self::Full,
            _ => Self::Other(error.kind().to_string()),
        }
    }
}

impl From<Errno> for MacError {
    fn from(error: Errno) -> Self {
        io::Error::from(error).into()
    }
}

/// The rules of the Finder. `others` are the other names in the folder.
pub fn check_mac_name<'a>(
    name: &str,
    others: impl IntoIterator<Item = &'a str>,
) -> Result<(), NameError> {
    match name {
        "" => return Err(NameError::Empty),
        "." | ".." => return Err(NameError::Reserved),
        _ => {}
    }
    if let Some(c) = name.chars().find(|c| matches!(c, '/' | ':' | '\0')) {
        return Err(NameError::Forbidden(c));
    }
    let key = mac_name_key(name);
    if others.into_iter().any(|other| mac_name_key(other) == key) {
        return Err(NameError::Taken);
    }
    Ok(())
}

pub fn create(folder: &Path, name: &str) -> Result<(), MacError> {
    check_mac_name(name, [])?;
    Ok(fs::create_dir(folder.join(name))?)
}

impl From<NameError> for MacError {
    fn from(error: NameError) -> Self {
        Self::Name(error)
    }
}

pub fn rename(folder: &Path, item: &Item, name: &str) -> Result<(), MacError> {
    check_mac_name(name, [])?;
    check_same(folder, item)?;
    let (old, new) = (folder.join(&item.name), folder.join(name));
    match renameat_with(CWD, &old, CWD, &new, RenameFlags::NOREPLACE) {
        // exFAT and some network drives can't refuse to replace something.
        Err(Errno::NOTSUP | Errno::INVAL) => rename_with_placeholder(&old, &new),
        result => Ok(result?),
    }
}

/// Reserves the name with something empty first, which fails if the name is taken. Only that
/// is replaced.
fn rename_with_placeholder(old: &Path, new: &Path) -> Result<(), MacError> {
    use std::os::unix::fs::MetadataExt;

    let identity = |info: &fs::Metadata| (info.dev(), info.ino());
    let before = fs::symlink_metadata(old)?;
    if let Ok(there) = fs::symlink_metadata(new) {
        // Only upper and lower case change.
        let lower = |path: &Path| path.to_string_lossy().to_lowercase();
        if identity(&there) != identity(&before) || lower(old) != lower(new) {
            return Err(NameError::Taken.into());
        }
        return Ok(fs::rename(old, new)?);
    }
    if before.is_dir() {
        fs::create_dir(new)?;
        // A folder with something in it can't be replaced.
        return fs::rename(old, new).map_err(|error| {
            let _ = fs::remove_dir(new);
            error.into()
        });
    }
    fs::File::create_new(new)?;
    let reserved = fs::symlink_metadata(new)?;
    if reserved.len() > 0 {
        // Another app was faster.
        return Err(NameError::Taken.into());
    }
    fs::rename(old, new).map_err(|error| {
        // Rather an empty file stays than one of another app goes.
        let now = fs::symlink_metadata(new);
        if now.is_ok_and(|now| identity(&now) == identity(&reserved) && now.len() == 0) {
            let _ = fs::remove_file(new);
        }
        error.into()
    })
}

/// The list can be out of date, and the user has decided about what it shows.
fn check_same(folder: &Path, item: &Item) -> Result<(), MacError> {
    let info = fs::symlink_metadata(folder.join(&item.name))?;
    let now = mac::item(item.name.clone(), &info);
    // The date of a folder says little about what is in it, and Finder changes it all the time.
    let is_same = now.kind == item.kind
        && now.is_link == item.is_link
        && (item.is_folder() || now.modified == item.modified);
    if is_same {
        Ok(())
    } else {
        Err(MacError::Changed)
    }
}

/// Moves files to the Trash, and returns what became of each.
pub type Trash = dyn Fn(&[PathBuf]) -> Vec<Result<(), MacError>> + Send + Sync;

/// One program for each file would take a third of a second each.
const AT_ONCE: usize = 50;

/// Moves items to the Trash. Stops at the first problem, and returns how many are there, and
/// the name of the one with the problem.
pub fn trash(
    folder: &Path,
    items: &[Item],
    trash: &Trash,
    stop: &Stop,
) -> (usize, Option<(String, MacError)>) {
    let mut done = 0;
    for some in items.chunks(AT_ONCE) {
        if stop.is_stopped() {
            break;
        }
        let checked: Vec<_> = some.iter().map(|item| check_same(folder, item)).collect();
        let good = checked.iter().take_while(|result| result.is_ok()).count();
        let paths: Vec<_> = some[..good]
            .iter()
            .map(|item| folder.join(&item.name))
            .collect();
        let mut results = if paths.is_empty() {
            Vec::new()
        } else {
            trash(&paths)
        };
        results.extend(checked.into_iter().skip(good).take(1));
        done += results.iter().filter(|result| result.is_ok()).count();
        let problem = results.into_iter().zip(some).find_map(|(result, item)| {
            let error = result.err()?;
            Some((item.name.clone(), error))
        });
        if problem.is_some() {
            return (done, problem);
        }
    }
    (done, None)
}

/// The same function of macOS that the Mac app uses. Calling it from Rust would take unsafe
/// code. The paths are arguments and never part of the script. It stops at the first problem.
const SCRIPT: &str = r#"function run(paths) {
  ObjC.import("Foundation");
  const results = [];
  for (const path of paths) {
    const error = $();
    const url = $.NSURL.fileURLWithPath(path);
    const files = $.NSFileManager.defaultManager;
    if (!files.trashItemAtURLResultingItemURLError(url, null, error)) {
      results.push(String(error.code));
      break;
    }
    results.push("done");
  }
  return results.join(" ");
}"#;

/// The Trash of the user. Tests must never use it.
pub fn real_trash(paths: &[PathBuf]) -> Vec<Result<(), MacError>> {
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", SCRIPT]).args(paths);
    match command.output() {
        Ok(output) => results(&String::from_utf8_lossy(&output.stdout)),
        Err(error) => vec![Err(error.into())],
    }
}

fn results(printed: &str) -> Vec<Result<(), MacError>> {
    let words: Vec<_> = printed.split_whitespace().collect();
    if words.is_empty() {
        return vec![Err(MacError::Other("no answer from osascript".into()))];
    }
    let result = |word: &&str| match *word {
        "done" => Ok(()),
        // From NSError.h, FoundationErrors.h.
        "4" | "260" => Err(MacError::Gone),
        "257" | "513" => Err(MacError::NoPermission),
        "640" => Err(MacError::Full),
        "3328" => Err(MacError::NoTrash),
        code => Err(MacError::Other(format!("Cocoa error {code}"))),
    };
    words.iter().map(result).collect()
}

/// Deletes items from a phone for good. One that can't be deleted doesn't stop the others, but
/// a lost connection does. Returns how many are gone, and the first problem.
pub async fn delete(
    session: &Arc<Session>,
    storage: StorageId,
    folder: &DevicePath,
    items: &[Item],
    stop: &Stop,
) -> (usize, Option<(String, ChangeError)>) {
    let items = items.iter().map(|item| {
        let path = folder.child(&item.name);
        (item.name.as_str(), path, item.kind, item.modified)
    });
    let (done, problem) = delete_each(session, storage, items, stop).await;
    (done.len(), problem)
}

/// The same for files in different folders. Returns those that are gone.
pub async fn delete_files(
    session: &Arc<Session>,
    storage: StorageId,
    files: &[UsageFile],
    stop: &Stop,
) -> (Vec<DevicePath>, Option<(String, ChangeError)>) {
    let files = files.iter().map(|file| {
        let name = file.path.components().last().unwrap_or_default();
        let kind = EntryKind::File { size: file.size };
        (name, Ok(file.path.clone()), kind, file.modified)
    });
    delete_each(session, storage, files, stop).await
}

async fn delete_each<'a>(
    session: &Arc<Session>,
    storage: StorageId,
    items: impl Iterator<
        Item = (
            &'a str,
            Result<DevicePath, Error>,
            EntryKind,
            Option<DateTime>,
        ),
    >,
    stop: &Stop,
) -> (Vec<DevicePath>, Option<(String, ChangeError)>) {
    let mut done = Vec::new();
    let mut problem: Option<(String, ChangeError)> = None;
    for (name, path, kind, modified) in items {
        if stop.is_stopped() {
            break;
        }
        let result = match path {
            Ok(path) => {
                let result = session
                    .delete_seen(storage, &path, (kind, modified), stop)
                    .await;
                result.map(|()| path)
            }
            Err(error) => Err(error.into()),
        };
        match result {
            Ok(path) => done.push(path),
            // Nothing is wrong with it. The user knows.
            Err(ChangeError::Stopped) => break,
            Err(error) => {
                let is_over = is_over(&error);
                // One that may be half gone is what the user has to know about most.
                let is_worse = problem
                    .as_ref()
                    .is_none_or(|(_, first)| is_uncertain(&error) && !is_uncertain(first));
                if is_worse {
                    problem = Some((name.to_owned(), error));
                }
                if is_over {
                    break;
                }
            }
        }
    }
    (done, problem)
}

/// Whether something may have changed nevertheless.
pub fn is_uncertain(error: &ChangeError) -> bool {
    matches!(
        error,
        ChangeError::Unknown(_) | ChangeError::PartlyDeleted(_) | ChangeError::StoppedInside
    )
}

/// Whether the phone won't do anything else either.
fn is_over(error: &ChangeError) -> bool {
    match error {
        ChangeError::Unknown(_)
        | ChangeError::Stopped
        | ChangeError::StoppedInside
        | ChangeError::ReadOnly
        | ChangeError::Unsupported => true,
        ChangeError::Failed(error)
        | ChangeError::Refused(error)
        | ChangeError::PartlyDeleted(error) => error.ends_everything(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(folder: &Path, name: &str) -> Item {
        let info = fs::symlink_metadata(folder.join(name)).unwrap();
        mac::item(name.into(), &info)
    }

    #[test]
    fn a_new_name_never_replaces_anything() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        for name in ["a", "b"] {
            fs::write(folder.join(name), name).unwrap();
        }
        fs::create_dir(folder.join("dir")).unwrap();
        let a = seen(folder, "a");
        // Most Mac disks take "b" and "B" for the same name. Linux doesn't.
        let ignores_case = folder.join("B").exists();
        for taken in ["b", "dir"].into_iter().chain(ignores_case.then_some("B")) {
            let result = rename(folder, &a, taken);
            assert_eq!(result, Err(MacError::Name(NameError::Taken)), "{taken}");
            let placeholder = rename_with_placeholder(&folder.join("a"), &folder.join(taken));
            assert_eq!(
                placeholder,
                Err(MacError::Name(NameError::Taken)),
                "{taken}"
            );
        }
        assert_eq!(create(folder, "b"), Err(MacError::Name(NameError::Taken)));
        assert_eq!(fs::read(folder.join("b")).unwrap(), b"b");

        // Only upper and lower case, and to a free name, both ways.
        rename(folder, &a, "A").unwrap();
        rename_with_placeholder(&folder.join("A"), &folder.join("a")).unwrap();
        rename_with_placeholder(&folder.join("a"), &folder.join("c")).unwrap();
        rename_with_placeholder(&folder.join("dir"), &folder.join("dir 2")).unwrap();
        rename(folder, &seen(folder, "dir 2"), "dir 3").unwrap();
        create(folder, "new").unwrap();
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["b", "c", "dir 3", "new"]);
    }

    #[test]
    fn what_has_changed_since_the_user_saw_it_stays() {
        fn never(_: &[PathBuf]) -> Vec<Result<(), MacError>> {
            panic!("nothing may be moved");
        }
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        fs::write(folder.join("a"), "a").unwrap();
        let item = seen(folder, "a");
        fs::write(folder.join("a"), "something else").unwrap();
        assert_eq!(rename(folder, &item, "b"), Err(MacError::Changed));
        let changed = |error| (0, Some(("a".to_owned(), error)));
        let result = trash(folder, std::slice::from_ref(&item), &never, &Stop::new());
        assert_eq!(result, changed(MacError::Changed));
        fs::remove_file(folder.join("a")).unwrap();
        let result = trash(folder, &[item], &never, &Stop::new());
        assert_eq!(result, changed(MacError::Gone));
    }

    #[test]
    fn the_first_problem_with_the_trash_stops_the_rest() {
        fn half(paths: &[PathBuf]) -> Vec<Result<(), MacError>> {
            assert_eq!(paths.len(), 3);
            vec![Ok(()), Err(MacError::NoTrash)]
        }
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let items = ["a", "b", "c"].map(|name| {
            fs::write(folder.join(name), name).unwrap();
            seen(folder, name)
        });
        let expected = (1, Some(("b".into(), MacError::NoTrash)));
        assert_eq!(trash(folder, &items, &half, &Stop::new()), expected);
        let stop = Stop::new();
        stop.stop();
        assert_eq!(trash(folder, &items, &half, &stop), (0, None));
    }

    #[test]
    fn the_answers_of_the_script_are_understood() {
        assert_eq!(results("done done\n"), [Ok(()), Ok(())]);
        assert_eq!(results("done 3328\n"), [Ok(()), Err(MacError::NoTrash)]);
        assert_eq!(results("4"), [Err(MacError::Gone)]);
        // A crash must not count as done.
        assert!(matches!(results("")[..], [Err(MacError::Other(_))]));
        // The script itself, with something that isn't there and so can't get into the Trash.
        let folder = tempfile::tempdir().unwrap();
        let missing = [folder.path().join("it's \"$(x)\" 写真")];
        assert_eq!(real_trash(&missing), [Err(MacError::Gone)]);
    }

    #[test]
    fn names_follow_the_rules_of_the_finder() {
        for (name, error) in [
            ("", NameError::Empty),
            ("..", NameError::Reserved),
            ("a/b", NameError::Forbidden('/')),
            ("a:b", NameError::Forbidden(':')),
            ("TAKEN", NameError::Taken),
        ] {
            assert_eq!(check_mac_name(name, ["x", "taken"]), Err(error), "{name}");
        }
        assert_eq!(check_mac_name("free.", ["taken"]), Ok(()));
    }
}
