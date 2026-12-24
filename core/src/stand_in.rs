// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A phone that can't be used, for tests of the apps. The virtual phone of `mtp-rs` is
//! never locked or in use.

use crate::transport::{BoxFuture, Changes, Connection, Discovered, Transport};
use crate::{DeviceId, DeviceManager, Error, FoundDevice};

struct Refusing {
    name: String,
    error: Error,
}

impl Transport for Refusing {
    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        Box::pin(async {
            Ok(vec![Discovered {
                device: FoundDevice {
                    id: DeviceId::stand_in(&self.name),
                    name: Some(self.name.clone()),
                },
                address: 0,
            }])
        })
    }

    fn changes(&self) -> Option<Changes> {
        None
    }

    fn connect(&self, _: u64) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        Box::pin(async { Err(self.error.clone()) })
    }
}

impl DeviceManager {
    /// A manager with a single phone, which always fails to open with this error.
    #[must_use]
    pub fn stand_in(name: &str, error: Error) -> Self {
        Self::with_transport(Box::new(Refusing {
            name: name.to_owned(),
            error,
        }))
    }
}
