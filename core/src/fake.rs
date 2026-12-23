// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A scripted phone for unit tests, for what the virtual phone can't do: being
//! locked, being unplugged at a chosen moment, or holding duplicate names.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::transport::{BoxFuture, Connection, Discovered, Item, Items, ObjectId, Transport};
use crate::{DeviceId, Entry, EntryKind, Error, FoundDevice, Storage, StorageId};

pub(crate) const STORAGE: StorageId = StorageId(1);

#[derive(Clone, Default)]
pub(crate) struct FakePhone(Arc<Mutex<State>>);

#[derive(Default)]
pub(crate) struct State {
    pub(crate) folders: HashMap<Option<u64>, Vec<Item>>,
    pub(crate) locked: bool,
    /// Requests fail as if the phone had been unplugged and plugged in again.
    pub(crate) broken: bool,
    pub(crate) connects: usize,
    pub(crate) connected: usize,
    pub(crate) lists: usize,
}

impl FakePhone {
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub(crate) fn id() -> DeviceId {
        DeviceId::new("fake".into())
    }
}

pub(crate) fn folder(id: u64, name: &str) -> Item {
    item(id, name, EntryKind::Folder)
}

pub(crate) fn file(id: u64, name: &str) -> Item {
    item(id, name, EntryKind::File { size: 1 })
}

fn item(id: u64, name: &str, kind: EntryKind) -> Item {
    Item::Known(
        ObjectId(id),
        Entry {
            name: name.into(),
            kind,
            modified: None,
        },
    )
}

impl Transport for FakePhone {
    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        Box::pin(async {
            Ok(vec![Discovered {
                device: FoundDevice {
                    id: Self::id(),
                    name: Some("Fake".into()),
                },
                address: 7,
            }])
        })
    }

    fn connect(&self, address: u64) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        Box::pin(async move {
            assert_eq!(address, 7);
            let mut state = self.state();
            if state.connected > 0 {
                return Err(Error::InUse);
            }
            state.connects += 1;
            state.connected += 1;
            state.broken = false;
            Ok(Box::new(FakeConnection {
                phone: self.clone(),
                released: Mutex::new(false),
            }) as Box<dyn Connection>)
        })
    }
}

struct FakeConnection {
    phone: FakePhone,
    released: Mutex<bool>,
}

impl FakeConnection {
    fn state(&self) -> Result<MutexGuard<'_, State>, Error> {
        let state = self.phone.state();
        if state.broken || *self.released.lock().unwrap() {
            return Err(Error::Disconnected);
        }
        Ok(state)
    }
}

impl Connection for FakeConnection {
    fn storages(&self) -> BoxFuture<'_, Result<Vec<Storage>, Error>> {
        Box::pin(async {
            Ok(if self.state()?.locked {
                Vec::new()
            } else {
                vec![Storage {
                    id: STORAGE,
                    name: "Internal storage".into(),
                    removable: false,
                    capacity: 2,
                    free: 1,
                }]
            })
        })
    }

    fn list(
        &self,
        _storage: StorageId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Box<dyn Items>, Error>> {
        Box::pin(async move {
            let mut state = self.state()?;
            state.lists += 1;
            if state.locked {
                return Err(Error::NotFound);
            }
            let items = state.folders.get(&folder.map(|folder| folder.0));
            let items = items.cloned().ok_or(Error::Changed)?;
            Ok(Box::new(FakeItems {
                phone: self.phone.clone(),
                items: items.into(),
            }) as Box<dyn Items>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.release() })
    }

    fn release(&self) {
        let mut released = self.released.lock().unwrap();
        if !*released {
            *released = true;
            self.phone.state().connected -= 1;
        }
    }
}

struct FakeItems {
    phone: FakePhone,
    items: VecDeque<Item>,
}

impl Items for FakeItems {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Item, Error>>> {
        Box::pin(async {
            if self.phone.state().broken {
                return Some(Err(Error::Disconnected));
            }
            self.items.pop_front().map(Ok)
        })
    }
}
