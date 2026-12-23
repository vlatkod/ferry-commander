// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Changes over USB.

use mtp_rs::ObjectHandle;

use super::{UsbConnection, from_mtp};
use crate::change::{Abilities, Answer, Modify};
use crate::transport::{BoxFuture, ObjectId};
use crate::{Error, StorageId};

impl Modify for UsbConnection {
    fn abilities(&self, storage: StorageId) -> BoxFuture<'_, Result<Abilities, Error>> {
        Box::pin(async move {
            // "Read-only, but deleting is allowed" counts as read-only here.
            let writable = self.storage(storage).await?.info().is_writable;
            let device = self.device()?;
            let can = device.capabilities();
            Ok(Abilities {
                read_only: !writable,
                create_folder: writable && can.can_create_folder,
                rename: writable && can.can_rename,
                move_items: writable && can.can_move,
                delete: writable && can.can_delete,
            })
        })
    }

    fn create_folder<'a>(
        &'a self,
        storage: StorageId,
        folder: Option<ObjectId>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        Box::pin(async move {
            let storage = self.storage(storage).await?;
            let folder = folder.map(|folder| ObjectHandle(folder.0));
            answer(storage.create_folder(folder, name).await.map(drop))
        })
    }

    fn rename<'a>(
        &'a self,
        storage: StorageId,
        object: ObjectId,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Answer, Error>> {
        Box::pin(async move {
            let storage = self.storage(storage).await?;
            answer(storage.rename(ObjectHandle(object.0), name).await)
        })
    }

    fn move_object(
        &self,
        storage: StorageId,
        object: ObjectId,
        folder: Option<ObjectId>,
    ) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            let storage = self.storage(storage).await?;
            let folder = folder.map_or(ObjectHandle::ROOT, |folder| ObjectHandle(folder.0));
            let object = ObjectHandle(object.0);
            answer(storage.move_object(object, folder, None).await)
        })
    }

    fn delete(&self, storage: StorageId, object: ObjectId) -> BoxFuture<'_, Result<Answer, Error>> {
        Box::pin(async move {
            let storage = self.storage(storage).await?;
            answer(storage.delete(ObjectHandle(object.0)).await)
        })
    }
}

/// Tells a refusal by the device from a request that got no answer. Anything not
/// listed counts as no answer, which claims less.
fn answer(result: Result<(), mtp_rs::Error>) -> Result<Answer, Error> {
    use mtp_rs::Error as Mtp;

    match result {
        Ok(()) => Ok(Ok(())),
        Err(
            error @ (Mtp::AccessDenied
            | Mtp::NotFound
            | Mtp::StaleHandle
            | Mtp::Unsupported
            | Mtp::Busy
            | Mtp::StorageFull
            | Mtp::NameTooLong { .. }
            | Mtp::Other { .. }),
        ) => Ok(Err(from_mtp(error))),
        Err(error) => Err(from_mtp(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_without_an_answer_is_not_a_refusal() {
        assert_eq!(answer(Ok(())), Ok(Ok(())));
        let refused = answer(Err(mtp_rs::Error::AccessDenied));
        assert_eq!(refused, Ok(Err(Error::AccessDenied)));
        let lost = answer(Err(mtp_rs::Error::Disconnected));
        assert_eq!(lost, Err(Error::Disconnected));
        let message = String::new;
        for unanswered in [
            mtp_rs::Error::Timeout,
            mtp_rs::Error::NoAnswer,
            mtp_rs::Error::InvalidData { message: message() },
            mtp_rs::Error::Io { message: message() },
        ] {
            assert!(answer(Err(unanswered)).is_err());
        }
        let reset = answer(Err(mtp_rs::Error::DeviceReset));
        assert_eq!(reset, Err(Error::Disconnected));
    }
}
