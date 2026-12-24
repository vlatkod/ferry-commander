// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a copy to a device would do. Only reads.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use super::{
    Known, PlannedFile, PlannedFolder, PushBatch, PushPlan, SameNames, Target, same_folder, target,
};
use crate::follow::Space;
use crate::guard::Verdict;
use crate::name::fold;
use crate::preview::{Planned, PreviewedPush, PushPreview, SpaceNeeded};
use crate::session::{Folder, Names, Seen};
use crate::{
    Error, IncompleteMacFolder, MacFolder, NameError, OnConflict, PushError, PushRequest,
    PushResult, Session, Stop, check_name,
};

impl Session {
    /// Finds out what [`push`](Self::push) would do now. Changes nothing, on the Mac or on
    /// the device.
    ///
    /// Something can change until the copy, and some problems only show while copying.
    /// `batch` is only used to read a folder less often: copies that would come earlier in
    /// it aren't taken into account.
    ///
    /// # Errors
    ///
    /// Returns an error if the original or the target folder can't be found or read, if
    /// the device can't receive files, or if it was stopped. Too little space is no error
    /// here, see [`PushPreview::space`].
    pub async fn preview_push(
        self: &Arc<Self>,
        batch: &mut PushBatch,
        request: PushRequest<'_>,
        stop: &Stop,
    ) -> Result<PushPreview, PushError> {
        let _busy = self.busy();
        let plan = PushPlan::new(request.from, request.name, stop)?;
        let can_delete = self.check_target(request.storage).await?;
        let into = self.looked_up(
            async { Ok(self.trace(request.storage, request.into).await?.0) },
            async { Ok(self.trace(request.storage, request.into).await?.0) },
        );
        let into = into.await?;

        let mut look = Look {
            request,
            can_delete,
            space: Space::default(),
            made: HashSet::new(),
        };
        let mut files = Vec::new();
        let mut incomplete_folders = Vec::new();
        let mut there: Vec<Result<Option<Arc<Index>>, PushError>> = Vec::new();
        for folder in plan.0 {
            super::check_stop(stop)?;
            let found = match (folder.names.last(), folder.parent) {
                (Some(name), Some(parent)) => look.find(&folder, name, &there[parent]),
                _ => Ok(Some(into)),
            };
            let here = match found {
                Ok(Some(found)) => {
                    let known = batch.known.as_ref().filter(|known| known.folder == found);
                    let names = match known {
                        Some(known) => Some(Arc::clone(&known.names)),
                        None => self.names(found).await?,
                    };
                    if let Some(names) = names.as_ref().filter(|_| found == into) {
                        batch.known = Some(Known::new(found, Arc::clone(names)));
                    }
                    let names = names.ok_or(PushError::IncompleteFolder);
                    names.map(|names| Some(batch.index(names, found == into)))
                }
                Ok(None) => Ok(None),
                Err(error) => Err(error),
            };
            let from = folder.open(request.from);
            let path = folder.path();
            // An unreadable target folder is only reported with what goes into it.
            let error = here.as_ref().err().filter(|_| !folder.names.is_empty());
            let problems = folder.problems.iter().cloned();
            let problems = problems.chain(from.as_ref().err().cloned());
            for reason in problems.chain(error.cloned()) {
                incomplete_folders.push(IncompleteMacFolder {
                    folder: path.clone(),
                    reason,
                });
            }
            files.extend(folder.decided.iter().map(|(original, result)| {
                PreviewedPush {
                    original: original.clone(),
                    size: None,
                    plan: match result {
                        PushResult::LeftOut(reason) => Planned::LeftOut(*reason),
                        PushResult::NotCopied(error) => Planned::Fail(error.clone()),
                        // Nothing was copied, so these don't come up.
                        PushResult::Complete(_) | PushResult::Skipped => Planned::Skip,
                    },
                }
            }));
            for file in &folder.files {
                super::check_stop(stop)?;
                let plan = match (&from, &here) {
                    (Err(error), _) | (_, Err(error)) => {
                        look.count(file);
                        Err(error.clone())
                    }
                    (Ok(from), Ok(here)) => {
                        let from = from.as_ref().unwrap_or(request.from);
                        look.file((from, &path), here.as_deref(), file)
                    }
                };
                files.push(PreviewedPush {
                    original: path.join(&file.name),
                    size: Some(file.size),
                    plan: plan.unwrap_or_else(Planned::Fail),
                });
            }
            there.push(here);
        }
        let storages = self.storages().await?;
        let storage = storages.iter().find(|found| found.id == request.storage);
        Ok(PushPreview {
            files,
            incomplete_folders,
            space: SpaceNeeded {
                space: look.space,
                available: storage.ok_or(Error::NotFound)?.free,
            },
        })
    }
}

/// The names in a folder in the form that [`fold`] gives. That form takes a while to work
/// out, too long to do it with all names for each file.
#[derive(Default)]
pub(super) struct Index(HashMap<String, Vec<(String, Seen)>>);

impl Index {
    fn new(names: &Names) -> Self {
        let mut index = Self::default();
        for (name, seen) in names {
            let same = index.0.entry(fold(name)).or_default();
            same.push((name.clone(), *seen));
        }
        index
    }
}

impl SameNames for Index {
    fn same(&self, name: &str) -> Vec<(&str, Seen)> {
        let same = self.0.get(&fold(name)).into_iter().flatten();
        same.map(|(name, seen)| (name.as_str(), *seen)).collect()
    }
}

impl PushBatch {
    /// The index of these names. It is kept for the next copy if `is_target`.
    fn index(&mut self, names: Arc<Names>, is_target: bool) -> Arc<Index> {
        if let Some((known, index)) = &self.index
            && Arc::ptr_eq(known, &names)
        {
            return Arc::clone(index);
        }
        let index = Arc::new(Index::new(&names));
        if is_target {
            self.index = Some((names, Arc::clone(&index)));
        }
        index
    }
}

struct Look<'a> {
    request: PushRequest<'a>,
    /// Replaced files can be deleted.
    can_delete: bool,
    space: Space,
    /// What would be on the device by now, in the form that [`fold`] gives.
    made: HashSet<String>,
}

impl Look<'_> {
    /// Finds the folder for the copies. `None` if it would be created.
    fn find(
        &mut self,
        folder: &PlannedFolder,
        name: &str,
        parent: &Result<Option<Arc<Index>>, PushError>,
    ) -> Result<Option<Folder>, PushError> {
        let names = parent.as_ref().map_err(Clone::clone)?;
        check_name(name, [])?;
        let seen = match names {
            Some(names) => same_folder(&**names, name)?.map(|(_, seen)| seen),
            None => None,
        };
        if !self.made.insert(fold(&folder.path().to_string_lossy())) {
            return Err(NameError::Taken.into());
        }
        Ok(seen.map(|seen| (self.request.storage, Some(seen.object))))
    }

    /// The copy only finds out that it can't copy such a file when it is its turn. Until
    /// then it wants the space for it too.
    fn count(&mut self, file: &PlannedFile) {
        self.space.add(file.size, 0);
    }

    fn file(
        &mut self,
        (from, path): (&MacFolder, &Path),
        there: Option<&Index>,
        file: &PlannedFile,
    ) -> Result<Planned<PushError>, PushError> {
        let name = file.name.as_str();
        let check = || {
            check_name(name, [])?;
            from.original(name)?.ok_or(PushError::OriginalMissing)
        };
        if let Err(error) = check() {
            self.count(file);
            return Err(error);
        }
        let key = fold(&path.join(name).to_string_lossy());
        let on_conflict = self.request.on_conflict;
        let (plan, freed) = if self.made.contains(&key) {
            match on_conflict {
                OnConflict::Skip => return Ok(Planned::Skip),
                OnConflict::Replace => return Err(NameError::Taken.into()),
                OnConflict::KeepBoth => (Planned::KeepBoth, 0),
            }
        } else {
            let none = Index::default();
            let replace = |_: &str, _: &Seen| Verdict::Replace;
            match target(there.unwrap_or(&none), name, on_conflict, replace)? {
                Target::Skip => return Ok(Planned::Skip),
                Target::Name(free) if free == name => (Planned::Copy, 0),
                Target::Name(_) => (Planned::KeepBoth, 0),
                Target::Replace(old) if self.can_delete => (Planned::Replace, old.seen.size),
                Target::Replace(_) => (Planned::Replace, 0),
            }
        };
        self.space.add(file.size, freed);
        self.made.insert(key);
        Ok(plan)
    }
}
