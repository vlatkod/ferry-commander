// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Error;

/// An absolute path on one storage of a device, such as `/DCIM/Camera`.
///
/// Names are compared exactly, including upper and lower case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DevicePath(String);

impl TryFrom<String> for DevicePath {
    type Error = Error;

    fn try_from(path: String) -> Result<Self, Error> {
        Self::new(&path)
    }
}

impl From<DevicePath> for String {
    fn from(path: DevicePath) -> Self {
        path.to_string()
    }
}

impl DevicePath {
    /// Reads a path. It starts with `/`, and `/` alone is the top folder. Extra
    /// slashes are dropped.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidPath`] if the path doesn't start with `/`, or has
    /// a `.` or `..` part. Devices have no such folders, and a path that means
    /// something else than it says is dangerous when files are deleted.
    pub fn new(path: &str) -> Result<Self, Error> {
        if !path.starts_with('/') {
            return Err(Error::InvalidPath);
        }
        let top = Self(String::with_capacity(path.len()));
        path.split('/')
            .filter(|name| !name.is_empty())
            .try_fold(top, Self::into_child)
    }

    /// The top folder, `/`.
    pub(crate) fn top() -> Self {
        Self(String::new())
    }

    /// The path of an item in this folder.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidPath`] if the name is empty, `.` or `..`, or
    /// contains `/`. Names come from the device, and such a name would lead
    /// somewhere else.
    pub fn child(&self, name: &str) -> Result<Self, Error> {
        self.clone().into_child(name)
    }

    fn into_child(mut self, name: &str) -> Result<Self, Error> {
        if matches!(name, "" | "." | "..") || name.contains('/') {
            return Err(Error::InvalidPath);
        }
        self.0.push('/');
        self.0.push_str(name);
        Ok(self)
    }

    /// The folder that holds this item, and the item's name. `None` for the
    /// top folder.
    pub(crate) fn split(&self) -> Option<(Self, &str)> {
        let (folder, name) = self.0.rsplit_once('/')?;
        Some((Self(folder.into()), name))
    }

    /// The names along the path, from the top. Empty for the top folder.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').skip(1)
    }
}

impl fmt::Display for DevicePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_empty() { "/" } else { &self.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_into_names_and_drops_extra_slashes() {
        let cases: [(&str, &str, &[&str]); 4] = [
            ("/", "/", &[]),
            ("//", "/", &[]),
            ("/DCIM//Camera/", "/DCIM/Camera", &["DCIM", "Camera"]),
            ("/a:b/ c", "/a:b/ c", &["a:b", " c"]),
        ];
        for (text, shown, names) in cases {
            let path = DevicePath::new(text).unwrap();
            assert_eq!(path.to_string(), shown);
            assert_eq!(path.components().collect::<Vec<_>>(), names);
        }
    }

    #[test]
    fn a_name_cannot_lead_out_of_its_folder() {
        let folder = DevicePath::new("/DCIM").unwrap();
        assert_eq!(folder.child("a:b").unwrap().to_string(), "/DCIM/a:b");
        for name in ["", ".", "..", "/", "a/b", "../x"] {
            assert_eq!(folder.child(name), Err(Error::InvalidPath), "{name}");
        }
    }

    #[test]
    fn refuses_relative_paths() {
        for text in ["", "DCIM", "/DCIM/..", "/./DCIM", "../x"] {
            assert_eq!(DevicePath::new(text), Err(Error::InvalidPath), "{text}");
        }
    }
}
