// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One of the two panes: a folder, and where the user is in it.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ferry_core::{DateTime, DeviceId, DevicePath, EntryKind, Storage};

/// The folder that a pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Mac(PathBuf),
    Phone {
        device: DeviceId,
        /// `None` until the phone was ready for the first time.
        storage: Option<Storage>,
        path: DevicePath,
    },
    /// There was no phone yet. The first one opens here by itself.
    AnyPhone,
}

impl Place {
    pub fn device(&self) -> Option<&DeviceId> {
        match self {
            Self::Phone { device, .. } => Some(device),
            Self::Mac(_) | Self::AnyPhone => None,
        }
    }

    /// The folder that this one is in, and its name there.
    pub fn parent(&self) -> Option<(Self, String)> {
        match self {
            Self::Mac(path) => {
                let name = path.file_name()?.to_string_lossy().into_owned();
                Some((Self::Mac(path.parent()?.to_path_buf()), name))
            }
            Self::Phone {
                device,
                storage,
                path,
            } => {
                let mut names: Vec<_> = path.components().collect();
                let name = names.pop()?.to_owned();
                let parent = Self::Phone {
                    device: device.clone(),
                    storage: storage.clone(),
                    path: DevicePath::new(&format!("/{}", names.join("/"))).ok()?,
                };
                Some((parent, name))
            }
            Self::AnyPhone => None,
        }
    }

    /// `None` for a name that would lead somewhere else.
    pub fn child(&self, name: &str) -> Option<Self> {
        match self {
            Self::Mac(folder) => mac_child(folder, name).map(Self::Mac),
            Self::Phone {
                device,
                storage,
                path,
            } => Some(Self::Phone {
                device: device.clone(),
                storage: storage.clone(),
                path: path.child(name).ok()?,
            }),
            Self::AnyPhone => None,
        }
    }
}

impl Place {
    /// Whether it is the same folder. The free space of a storage doesn't matter.
    pub fn is_same(&self, other: &Self) -> bool {
        let number = |place: &Self| match place {
            Self::Phone { storage, .. } => storage.as_ref().map(|storage| storage.id),
            Self::Mac(_) | Self::AnyPhone => None,
        };
        let is_same_path = match (self, other) {
            (Self::Mac(a), Self::Mac(b)) => a == b,
            (Self::Phone { path: a, .. }, Self::Phone { path: b, .. }) => a == b,
            _ => false,
        };
        is_same_path && self.device() == other.device() && number(self) == number(other)
    }
}

fn mac_child(folder: &Path, name: &str) -> Option<PathBuf> {
    let is_plain = !matches!(name, "" | "." | "..") && !name.contains('/');
    is_plain.then(|| folder.join(name))
}

/// A file or folder in a pane. Its name is untrusted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub kind: EntryKind,
    pub modified: Option<DateTime>,
    /// Links are shown, but never followed or copied.
    pub is_link: bool,
}

impl Item {
    pub fn is_folder(&self) -> bool {
        self.kind == EntryKind::Folder
    }

    pub fn size(&self) -> u64 {
        match self.kind {
            EntryKind::File { size } => size,
            EntryKind::Folder => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// The items so far are shown already.
    First,
    /// The old items are shown until all of the new ones are there.
    Again(Vec<Item>),
    Done,
    /// The reason, as text to show.
    Failed(String),
}

#[derive(Debug)]
pub struct Pane {
    pub place: Place,
    pub reading: Reading,
    /// Something was copied into it since.
    pub is_outdated: bool,
    /// Tells answers to an older question apart.
    pub request: u64,
    pub filter: String,
    /// Items that the phone or the Mac couldn't describe.
    pub unreadable: usize,
    pub free: Option<u64>,
    /// How many rows fit. The view says so.
    pub height: usize,
    /// The first row that is seen.
    pub top: usize,
    /// The row that the user is on. The first one may be the folder around this one.
    pub cursor: usize,
    items: Vec<Item>,
    /// Which items are shown, in their order.
    shown: Vec<usize>,
    marks: HashSet<String>,
    shows_hidden: bool,
    /// The item to go to once it is there.
    wanted: Option<String>,
}

impl Pane {
    pub fn new(place: Place) -> Self {
        Self {
            place,
            reading: Reading::First,
            is_outdated: false,
            request: 0,
            filter: String::new(),
            unreadable: 0,
            free: None,
            height: 10,
            top: 0,
            cursor: 0,
            items: Vec::new(),
            shown: Vec::new(),
            marks: HashSet::new(),
            shows_hidden: false,
            wanted: None,
        }
    }

    // What is shown

    pub fn has_parent(&self) -> bool {
        self.place.parent().is_some()
    }

    pub fn rows(&self) -> usize {
        self.shown.len() + usize::from(self.has_parent())
    }

    /// `None` for the row that leads to the folder around this one.
    pub fn item(&self, row: usize) -> Option<&Item> {
        let index = row.checked_sub(usize::from(self.has_parent()))?;
        self.items.get(*self.shown.get(index)?)
    }

    pub fn current(&self) -> Option<&Item> {
        self.item(self.cursor)
    }

    /// There isn't even a hidden item.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// All names, also hidden ones.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|item| item.name.as_str())
    }

    /// Whether the item is still there as it was.
    pub fn lists(&self, item: &Item) -> bool {
        self.items.contains(item)
    }

    /// Goes to an item as soon as it is there.
    pub fn want(&mut self, name: String) {
        self.wanted = Some(name);
    }

    /// Whether the user is still on another item than the one to go to. Until the folder is
    /// read, nobody can mean the item that the cursor is on.
    pub fn is_on_the_way(&self) -> bool {
        let is_reading = match self.reading {
            Reading::Again(_) => true,
            // Before the first item, there is nothing to mistake for another one.
            Reading::First => !self.is_empty(),
            Reading::Done | Reading::Failed(_) => false,
        };
        let here = self.current().map(|item| &item.name);
        is_reading && self.wanted.is_some() && self.wanted.as_ref() != here
    }

    pub fn is_marked(&self, item: &Item) -> bool {
        self.marks.contains(&item.name)
    }

    pub fn count(&self) -> usize {
        self.shown.len()
    }

    /// Marked items that can be seen. Nothing ever happens to others: the user may have
    /// forgotten them behind a filter.
    pub fn marked(&self) -> Vec<&Item> {
        let shown = self.shown.iter().filter_map(|&index| self.items.get(index));
        shown.filter(|item| self.is_marked(item)).collect()
    }

    /// The marked items, or else the one that the user is on.
    pub fn chosen(&self) -> Vec<&Item> {
        let marked = self.marked();
        if marked.is_empty() {
            self.current().into_iter().collect()
        } else {
            marked
        }
    }

    // Moving around

    pub fn move_by(&mut self, rows: isize) {
        self.go_to(self.cursor.saturating_add_signed(rows));
    }

    pub fn go_to(&mut self, row: usize) {
        self.cursor = row.min(self.rows().saturating_sub(1));
        self.wanted = None;
        self.scroll();
    }

    /// Keeps the cursor in sight.
    pub fn scroll(&mut self) {
        let height = self.height.max(1);
        self.top = self
            .top
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(height))
            .min(self.rows().saturating_sub(height));
    }

    pub fn toggle_mark(&mut self) {
        if let Some(name) = self.current().map(|item| item.name.clone())
            && !self.marks.remove(&name)
        {
            self.marks.insert(name);
        }
        self.move_by(1);
    }

    /// Marks everything that is shown, or nothing if that is so already.
    pub fn toggle_all(&mut self) {
        if self.marked().len() == self.shown.len() {
            self.marks.clear();
        } else {
            let names = self.shown.iter().filter_map(|&index| self.items.get(index));
            self.marks = names.map(|item| item.name.clone()).collect();
        }
    }

    pub fn clear_marks(&mut self) {
        self.marks.clear();
    }

    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.arrange();
    }

    pub fn show_hidden(&mut self, shows_hidden: bool) {
        self.shows_hidden = shows_hidden;
        self.arrange();
    }

    // Reading

    /// Goes to another folder. The items come later.
    pub fn open(&mut self, place: Place, at: Option<String>) {
        self.place = place;
        self.items.clear();
        self.marks.clear();
        self.filter.clear();
        self.is_outdated = false;
        self.unreadable = 0;
        self.cursor = 0;
        self.top = 0;
        self.arrange();
        self.wanted = at;
        self.reading = Reading::First;
    }

    /// Nothing that is shown can be trusted any more.
    pub fn start_over(&mut self) {
        let here = self.current().map(|item| item.name.clone());
        self.wanted = self.wanted.take().or(here);
        self.clear();
        self.reading = Reading::First;
    }

    /// What nobody can see isn't marked either.
    fn clear(&mut self) {
        self.items.clear();
        self.marks.clear();
        self.arrange();
    }

    /// What is shown is about to be read again.
    pub fn refresh(&mut self) {
        self.reading = match self.reading {
            Reading::Done | Reading::Again(_) => Reading::Again(Vec::new()),
            Reading::First | Reading::Failed(_) => {
                self.clear();
                Reading::First
            }
        };
    }

    pub fn add(&mut self, mut new: Vec<Item>) {
        match &mut self.reading {
            Reading::Again(items) => items.append(&mut new),
            Reading::First => {
                self.items.append(&mut new);
                self.arrange();
            }
            Reading::Done | Reading::Failed(_) => {}
        }
    }

    pub fn finish(&mut self, unreadable: usize, free: Option<u64>) {
        // While the old items are still there.
        let here = self.current().map(|item| item.name.clone());
        self.wanted = self.wanted.take().or(here);
        if let Reading::Again(items) = std::mem::replace(&mut self.reading, Reading::Done) {
            self.items = items;
        }
        self.unreadable = unreadable;
        self.free = free;
        let names: HashSet<&str> = self.items.iter().map(|item| item.name.as_str()).collect();
        self.marks.retain(|name| names.contains(name.as_str()));
        self.arrange();
        self.wanted = None;
    }

    pub fn fail(&mut self, reason: String) {
        self.clear();
        self.reading = Reading::Failed(reason);
    }

    /// Sorts and filters, and stays on the same item.
    fn arrange(&mut self) {
        // Who hasn't moved yet stays at the top while more items come.
        let has_moved = self.reading != Reading::First || self.cursor > 0;
        let here = (self.current().filter(|_| has_moved)).map(|item| item.name.clone());
        let here = self.wanted.clone().or(here);
        let filter = self.filter.to_lowercase();
        let mut shown: Vec<usize> = (0..self.items.len())
            .filter(|&index| {
                let name = &self.items[index].name;
                (self.shows_hidden || !name.starts_with('.'))
                    && (filter.is_empty() || name.to_lowercase().contains(&filter))
            })
            .collect();
        shown.sort_by_cached_key(|&index| {
            let item = &self.items[index];
            (!item.is_folder(), Natural(item.name.to_lowercase()), index)
        });
        self.shown = shown;
        let start = usize::from(self.has_parent());
        let row = here.and_then(|name| {
            let mut shown = self.shown.iter();
            shown.position(|&index| self.items[index].name == name)
        });
        self.cursor = row
            .map_or(self.cursor, |row| row + start)
            .min(self.rows().saturating_sub(1));
        self.scroll();
    }
}

/// Text in which `img2` comes before `img10`.
#[derive(Debug, PartialEq, Eq)]
struct Natural(String);

impl PartialOrd for Natural {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Natural {
    fn cmp(&self, other: &Self) -> Ordering {
        let (mut a, mut b) = (self.0.as_str(), other.0.as_str());
        loop {
            let (Some(x), Some(y)) = (a.chars().next(), b.chars().next()) else {
                return a.len().cmp(&b.len()).then_with(|| self.0.cmp(&other.0));
            };
            if x.is_ascii_digit() && y.is_ascii_digit() {
                let (one, rest) = digits(a);
                let (two, others) = digits(b);
                let order = one.len().cmp(&two.len()).then_with(|| one.cmp(two));
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (rest, others);
            } else if x == y {
                (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
            } else {
                return x.cmp(&y);
            }
        }
    }
}

/// The number at the start without its zeros, and what follows.
fn digits(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    (text[..end].trim_start_matches('0'), &text[end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> Item {
        let (name, kind) = name.strip_suffix('/').map_or_else(
            || (name, EntryKind::File { size: 1 }),
            |name| (name, EntryKind::Folder),
        );
        Item {
            name: name.into(),
            kind,
            modified: None,
            is_link: false,
        }
    }

    fn pane(names: &[&str]) -> Pane {
        let mut pane = Pane::new(Place::Mac("/a".into()));
        pane.add(names.iter().map(|name| item(name)).collect());
        pane.finish(0, None);
        pane
    }

    fn names(pane: &Pane) -> Vec<&str> {
        let start = usize::from(pane.has_parent());
        (start..pane.rows())
            .map(|row| pane.item(row).unwrap().name.as_str())
            .collect()
    }

    #[test]
    fn folders_come_first_and_numbers_count_as_numbers() {
        let pane = pane(&["img10", "IMG2", "b/", "img002", "A/", ".hidden", "a"]);
        assert_eq!(names(&pane), ["A", "b", "a", "img002", "IMG2", "img10"]);
    }

    #[test]
    fn the_cursor_stays_on_its_item_when_the_folder_is_read_again() {
        let mut pane = pane(&["a", "b", "c"]);
        pane.go_to(2);
        pane.toggle_mark();
        pane.go_to(2);
        pane.refresh();
        pane.add(vec![item("0"), item("a"), item("b")]);
        assert_eq!(names(&pane), ["a", "b", "c"]);
        pane.finish(0, None);
        assert_eq!(names(&pane), ["0", "a", "b"]);
        assert_eq!(pane.current().unwrap().name, "b");
        assert_eq!(pane.marked().len(), 1);
        // What is gone isn't marked any more, even if it comes back.
        for names in [&["a"][..], &["a", "b"]] {
            pane.refresh();
            pane.add(names.iter().map(|name| item(name)).collect());
            pane.finish(0, None);
        }
        assert_eq!(pane.marked().len(), 0);
    }

    #[test]
    fn who_has_not_moved_stays_at_the_top_while_items_come() {
        // The top folder has no row that leads up.
        let mut pane = Pane::new(Place::Mac("/".into()));
        for name in ["b", "a"] {
            pane.add(vec![item(name)]);
            assert_eq!(pane.current().unwrap().name, name);
        }
    }

    #[test]
    fn nothing_happens_to_marked_items_that_are_not_shown() {
        let mut pane = pane(&["apple", "pear", ".x"]);
        pane.show_hidden(true);
        pane.toggle_all();
        assert_eq!(pane.chosen().len(), 3);
        pane.set_filter("PP".into());
        let chosen: Vec<_> = pane.chosen().iter().map(|item| &item.name).collect();
        assert_eq!(chosen, ["apple"]);
        pane.set_filter(String::new());
        pane.show_hidden(false);
        assert_eq!(pane.chosen().len(), 2);
        pane.toggle_all();
        assert_eq!(pane.marked().len(), 0);
    }

    #[test]
    fn names_cannot_lead_out_of_the_folder() {
        for name in ["", ".", "..", "a/b"] {
            assert_eq!(Place::Mac("/a".into()).child(name), None);
        }
        let (parent, name) = Place::Mac("/a/b".into()).parent().unwrap();
        assert_eq!((parent, name.as_str()), (Place::Mac("/a".into()), "b"));
        assert_eq!(Place::Mac("/".into()).parent(), None);
    }

    #[test]
    fn the_cursor_is_always_in_sight() {
        let names: Vec<_> = (0..100).map(|number| number.to_string()).collect();
        let mut pane = pane(&names.iter().map(String::as_str).collect::<Vec<_>>());
        pane.height = 10;
        for row in [50, 45, 100, 0, 9, 10] {
            pane.go_to(row);
            assert!((pane.top..pane.top + 10).contains(&pane.cursor), "{row}");
        }
        pane.go_to(100);
        assert_eq!(pane.top, 91);
        pane.set_filter("99".into());
        assert_eq!((pane.top, pane.cursor), (0, 1));
    }
}
