// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a copy to the Mac would do. Only reads.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{PlannedFile, PlannedFolder, PullPlan};
use crate::follow::Version;
use crate::guard::{Guard, Ledger};
use crate::name::mac_name_key;
use crate::preview::{Planned, PreviewedPull, PullPreview, SpaceNeeded};
use crate::{
    DevicePath, Error, IncompleteFolder, MacFolder, OnConflict, PullError, PullRequest, Session,
    Stop,
};

impl Session {
    /// Finds out what [`pull`](Self::pull) would do now. Changes nothing, on the device or
    /// on the Mac.
    ///
    /// Something can change until the copy, and some problems only show while copying,
    /// such as a file that the device can't read. Two names in one folder count as the same if
    /// [`mac_name_key`] says so, although a few disks can store both.
    ///
    /// # Errors
    ///
    /// Returns an error if the source can't be found or read, or if it was stopped. Too
    /// little space is no error here, see [`PullPreview::space`].
    pub async fn preview_pull(
        self: &Arc<Self>,
        request: PullRequest<'_>,
        stop: &Stop,
    ) -> Result<PullPreview, PullError> {
        let _busy = self.busy();
        let plan = self.plan_pull(request.storage, request.path, stop).await?;
        let ledger = Ledger::default();
        let nothing_done = |_: &Version| false;
        let survey = self.survey_pull(request, &plan, &nothing_done, &Guard::alone(&ledger))?;
        let space = SpaceNeeded {
            space: survey.space,
            available: request.into.free()?,
        };

        let mut look = Look::new(request, &plan);
        let mut preview = PullPreview {
            files: Vec::with_capacity(plan.files().count()),
            incomplete_folders: Vec::new(),
            not_shared: plan.not_shared(),
            space,
        };
        for folder in plan.folders {
            look.folder(folder, stop, &mut preview)?;
        }
        Ok(preview)
    }
}

/// The folder for the copies.
enum Here {
    /// The one of the request.
    Top,
    Inside(MacFolder),
    /// It would be created.
    New,
}

struct Look<'a> {
    request: PullRequest<'a>,
    /// How many items on the device have each path. More than one can't be told apart.
    items: HashMap<String, usize>,
    /// What would be on the Mac by now, in the form that [`mac_name_key`] gives.
    made: HashSet<String>,
}

impl<'a> Look<'a> {
    fn new(request: PullRequest<'a>, plan: &PullPlan) -> Self {
        let mut items = HashMap::new();
        for folder in &plan.folders {
            *items.entry(folder.path.to_string()).or_default() += 1;
            for file in &folder.files {
                if let Ok(path) = folder.path.child(&file.name) {
                    *items.entry(path.to_string()).or_default() += 1;
                }
            }
        }
        Self {
            request,
            items,
            made: HashSet::new(),
        }
    }

    fn folder(
        &mut self,
        folder: PlannedFolder,
        stop: &Stop,
        preview: &mut PullPreview,
    ) -> Result<(), PullError> {
        let here = self.open(&folder.on_mac);
        let problems = folder.problems.into_iter();
        for reason in problems.chain(here.as_ref().err().cloned()) {
            preview.incomplete_folders.push(IncompleteFolder {
                folder: folder.path.clone(),
                reason,
            });
        }
        for file in folder.files {
            stop.check()?;
            let plan = match &here {
                Ok(here) => {
                    let here = match here {
                        Here::Top => Some(self.request.into),
                        Here::Inside(folder) => Some(folder),
                        Here::New => None,
                    };
                    self.file(here, &folder.path, &folder.on_mac, &file)
                        .unwrap_or_else(Planned::Fail)
                }
                Err(error) => Planned::Fail(error.clone()),
            };
            preview.files.push(PreviewedPull {
                folder: folder.path.clone(),
                name: file.name,
                size: file.size,
                plan,
            });
        }
        Ok(())
    }

    /// Finds the folder for the copies.
    fn open(&mut self, names: &[String]) -> Result<Here, PullError> {
        let into = self.request.into;
        let mut here = Here::Top;
        for name in names {
            // Notices names that this disk can't store.
            into.has(name)?;
            let next = match &here {
                Here::Top => into.subfolder(name)?,
                Here::Inside(folder) => folder.subfolder(name)?,
                Here::New => None,
            };
            here = next.map_or(Here::New, Here::Inside);
        }
        // The top folder can't be in anybody's way.
        if !names.is_empty() && !self.made.insert(key(names, None)) {
            return Err(PullError::NameTaken);
        }
        Ok(here)
    }

    fn file(
        &mut self,
        here: Option<&MacFolder>,
        folder: &DevicePath,
        names: &[String],
        file: &PlannedFile,
    ) -> Result<Planned<PullError>, PullError> {
        let name = &file.name;
        let path = folder.child(name).map_err(|_| PullError::NameNotAllowed)?;
        self.request.into.has(name)?;
        let key = key(names, Some(name));
        let is_made = self.made.contains(&key);
        let is_there = is_made || here.map_or(Ok(false), |here| here.has(name))?;
        let plan = match self.request.on_conflict {
            OnConflict::Skip if is_there => return Ok(Planned::Skip),
            OnConflict::Replace if is_there => {
                // Neither a folder nor what the same copy has just made is replaced.
                if is_made {
                    return Err(PullError::NameTaken);
                }
                here.map_or(Ok(None), |here| here.replaceable(name))?;
                Planned::Replace
            }
            OnConflict::KeepBoth if is_there => Planned::KeepBoth,
            _ => Planned::Copy,
        };
        if self.items.get(&path.to_string()).is_some_and(|&n| n > 1) {
            return Err(Error::DuplicateName.into());
        }
        self.made.insert(key);
        Ok(plan)
    }
}

/// A path on the Mac, seen from the target folder. No name holds a `/`.
fn key(names: &[String], name: Option<&str>) -> String {
    let names = names.iter().map(String::as_str).chain(name);
    let names: Vec<_> = names.map(mac_name_key).collect();
    names.join("/")
}
