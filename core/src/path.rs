// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::fmt;

use crate::Error;

/// An absolute path on one storage of a device, such as `/DCIM/Camera`.
///
/// Names are compared exactly, including upper and lower case.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DevicePath(String);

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
        let mut clean = String::with_capacity(path.len());
        for name in path.split('/').filter(|name| !name.is_empty()) {
            if name == "." || name == ".." {
                return Err(Error::InvalidPath);
            }
            clean.push('/');
            clean.push_str(name);
        }
        Ok(Self(clean))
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
    fn refuses_relative_paths() {
        for text in ["", "DCIM", "/DCIM/..", "/./DCIM", "../x"] {
            assert_eq!(DevicePath::new(text), Err(Error::InvalidPath), "{text}");
        }
    }
}
