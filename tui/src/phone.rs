// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Opens the phone that phone paths mean.

use std::sync::Arc;

use ferry_core::{DeviceId, DevicePath, Error, Session, Storage};

use crate::failure::{FAILED, Failure, NO_PHONE, WRONG_USE};
use crate::phone_path::{self, Phone, Problem};
use crate::text::printable;
use crate::wait::{Meant, Phones};

/// Where a phone path leads.
pub struct Place {
    pub storage: Storage,
    pub path: DevicePath,
}

pub struct Connected {
    /// To show, without control characters.
    pub name: String,
    /// The same name as the phone gives it, for the import history.
    pub model: Option<String>,
    pub session: Arc<Session>,
    /// One for each path.
    pub places: Vec<Place>,
}

pub struct Connector<'a> {
    phones: &'a Phones,
    /// It stays open while waiting for it: opening it again and again can confuse it.
    opened: Option<DeviceId>,
}

impl<'a> Connector<'a> {
    pub fn new(phones: &'a Phones) -> Self {
        Self {
            phones,
            opened: None,
        }
    }

    /// Opens the one phone that all these paths mean.
    pub async fn connect(&mut self, paths: &[String]) -> Result<Connected, Failure> {
        let phones = self.phones.manager.discover().await;
        let phones = phones.map_err(|error| Failure::from_core(&error, "the phone", None))?;
        let names: Vec<_> = phones.iter().map(Phone::from).collect();
        let mut targets = Vec::with_capacity(paths.len());
        for path in paths {
            let target = phone_path::resolve(path, &names).map_err(|problem| match problem {
                Problem::NoSuchPhone(_) => {
                    self.missing(Meant::Paths(paths), &problem, !phones.is_empty())
                }
                problem => explain(&problem),
            })?;
            targets.push(target);
        }
        let Some(first) = targets.first().map(|target| target.phone) else {
            return Err(explain(&Problem::Invalid));
        };
        if targets.iter().any(|target| target.phone != first) {
            return Err(Failure::new(
                WRONG_USE,
                "these paths are on different phones. Use one command for each phone.",
            ));
        }

        let phone = &phones[first];
        let name = crate::name(phone.name.as_deref());
        let failure = |error| Failure::from_core(&error, &name, None);
        if self.opened.as_ref().is_some_and(|id| *id != phone.id) {
            self.close().await;
        }
        let session = self.phones.manager.open(&phone.id).await.map_err(failure)?;
        self.opened = Some(phone.id.clone());
        let storages = session.storages().await.map_err(failure)?;
        let mut places = Vec::with_capacity(targets.len());
        for target in targets {
            let storage = phone_path::storage(&storages, target.storage.as_deref())
                .map_err(|matching| explain_storage(&name, &target, &storages, matching))?;
            places.push(Place {
                storage: storage.clone(),
                path: target.path,
            });
        }
        Ok(Connected {
            name,
            model: phone.name.clone(),
            session,
            places,
        })
    }

    /// Opens the phone with this name or ID. Without one, opens the phone that is connected
    /// if it is the only one. There are no places.
    pub async fn connect_only(&mut self, wanted: Option<&str>) -> Result<Connected, Failure> {
        let phones = self.phones.manager.discover().await;
        let phones = phones.map_err(|error| Failure::from_core(&error, "the phone", None))?;
        let phone = match (phones.as_slice(), wanted) {
            (all, Some(wanted)) => {
                let names: Vec<_> = all.iter().map(Phone::from).collect();
                let found = phone_path::phone(wanted, &names);
                &all[found.map_err(|problem| match problem {
                    Problem::NoSuchPhone(_) => {
                        self.missing(Meant::Phone(wanted), &problem, !all.is_empty())
                    }
                    problem => explain(&problem),
                })?]
            }
            ([], None) => {
                let problem = Problem::NoSuchPhone(String::new());
                return Err(self.missing(Meant::Only, &problem, false));
            }
            ([phone], None) => phone,
            // Guessing could fill the folder with the photos of another phone.
            _ => {
                return Err(Failure::new(
                    WRONG_USE,
                    "more than one phone is connected. Add --phone with the name or ID from `freight devices`.",
                ));
            }
        };
        let name = crate::name(phone.name.as_deref());
        let failure = |error| Failure::from_core(&error, &name, None);
        if self.opened.as_ref().is_some_and(|id| *id != phone.id) {
            self.close().await;
        }
        let session = self.phones.manager.open(&phone.id).await.map_err(failure)?;
        self.opened = Some(phone.id.clone());
        session.storages().await.map_err(failure)?;
        Ok(Connected {
            name,
            model: phone.name.clone(),
            session,
            places: Vec::new(),
        })
    }

    /// Why a phone isn't there, with what helps for this one.
    fn missing(&self, meant: Meant<'_>, problem: &Problem, are_others_here: bool) -> Failure {
        match self.phones.away(meant) {
            Some(name) => Failure::from_core(&Error::Away, &name, None),
            None if are_others_here => explain(problem),
            None => Failure::no_phone(),
        }
    }

    /// Lets other apps use the phone.
    pub async fn close(&mut self) {
        if let Some(id) = self.opened.take() {
            self.phones.manager.close(&id).await;
        }
    }
}

pub fn name(name: Option<&str>) -> String {
    crate::name(name)
}

pub fn explain(problem: &Problem) -> Failure {
    match problem {
        Problem::Invalid => Failure::new(
            WRONG_USE,
            "that is not a phone path. Write it like \"Pixel 9 Pro:/Download\", with the full path.",
        ),
        Problem::NoSuchPhone(name) => Failure::new(
            NO_PHONE,
            format!(
                "“{}” is not connected. Run `freight devices` to see the names and IDs.",
                printable(name)
            ),
        ),
        Problem::SharedName(name) => Failure::new(
            WRONG_USE,
            format!(
                "more than one connected phone is called “{}”. Use the ID from `freight devices` instead.",
                printable(name)
            ),
        ),
        Problem::SharedId(id) => Failure::new(
            WRONG_USE,
            format!(
                "more than one connected phone has the ID {}. Use the name instead, or unplug one.",
                printable(id)
            ),
        ),
    }
}

fn explain_storage(
    phone: &str,
    target: &phone_path::Target,
    storages: &[Storage],
    matching: usize,
) -> Failure {
    let wanted = printable(target.storage.as_deref().unwrap_or_default());
    if matching > 1 {
        return Failure::new(
            FAILED,
            format!("{phone} has {matching} storages called “{wanted}”."),
        );
    }
    let names: Vec<_> = storages.iter().map(|s| printable(&s.name)).collect();
    Failure::new(
        FAILED,
        format!(
            "{phone} has no storage called “{wanted}”. It has: {}.",
            names.join(", ")
        ),
    )
}
