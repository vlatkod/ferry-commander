// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Managers for tests, with virtual phones or with one that can't be used. A virtual phone is
//! never locked or in use.

use crate::transport::{Address, BoxFuture, Changes, Connection, Discovered, Transport};
use crate::usb::Usb;
use crate::{ConnectedBy, DeviceId, DeviceManager, Error, FoundDevice};

struct Refusing {
    name: String,
    error: Error,
}

impl Transport for Refusing {
    fn way(&self) -> ConnectedBy {
        ConnectedBy::Cable
    }

    fn discover(&self) -> BoxFuture<'_, Result<Vec<Discovered>, Error>> {
        Box::pin(async {
            Ok(vec![Discovered {
                own: DeviceId::stand_in(&self.name),
                device: FoundDevice {
                    id: DeviceId::stand_in(&self.name),
                    name: Some(self.name.clone()),
                },
                address: Address::Cable(0),
                absent: None,
            }])
        })
    }

    fn changes(&self) -> Option<Changes> {
        None
    }

    fn connect(&self, _: Address) -> BoxFuture<'_, Result<Box<dyn Connection>, Error>> {
        Box::pin(async { Err(self.error.clone()) })
    }
}

impl DeviceManager {
    /// A manager for the phones from
    /// [`register_virtual_device`](crate::register_virtual_device). It never looks at USB.
    #[must_use]
    pub fn for_virtual_phones() -> Self {
        Self::with_transports(vec![Box::new(Usb::default())])
    }

    /// A manager with a single phone, which always fails to open with this error.
    #[must_use]
    pub fn stand_in(name: &str, error: Error) -> Self {
        Self::with_transports(vec![Box::new(Refusing {
            name: name.to_owned(),
            error,
        })])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "this build is for tests and never looks at USB")]
    fn a_test_that_would_look_at_usb_fails() {
        let _ = DeviceManager::new();
    }
}
