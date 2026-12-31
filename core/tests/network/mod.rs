// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A paired phone on this computer: both sides of the app, with a real encrypted connection
//! between them.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    reason = "every test uses another part of this, and a failed setup should fail the test"
)]

use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ferry_core::{
    Access, DeviceId, DeviceManager, LocalStorage, MacProgress, PairedPhone, PhoneApp, PhoneServer,
    ServeEnd, Session, StorageId, WifiPhones,
};
use ferry_link::{
    Devices, Door, Fingerprint, KeyError, KeyStore, Limits, Met, PhonePairing, PrivateKey, Sender,
    SoftwareKey, Way, connect,
};
use futures_executor::block_on;
use zeroize::Zeroizing;

#[derive(Default)]
struct InMemory(Mutex<Option<Vec<u8>>>);

impl KeyStore for InMemory {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        Ok(self.0.lock().unwrap().clone().map(Into::into))
    }

    fn store_first(&self, key: &[u8]) -> Result<bool, KeyError> {
        *self.0.lock().unwrap() = Some(key.to_vec());
        Ok(true)
    }
}

fn key() -> Arc<SoftwareKey> {
    SoftwareKey::load_or_make(&InMemory::default()).unwrap()
}

struct App {
    storages: Vec<LocalStorage>,
    access: Mutex<Access>,
}

impl PhoneApp for App {
    fn access(&self) -> Access {
        *self.access.lock().unwrap()
    }

    fn storages(&self) -> Vec<LocalStorage> {
        self.storages.clone()
    }

    fn named(&self, _: &Path) {}

    fn thumbnail(&self, _: &Path, _: u16) -> Option<Vec<u8>> {
        None
    }

    fn show(&self, _: Fingerprint, _: Option<&MacProgress>) {}

    fn left(&self, _: Fingerprint) {}
}

/// A phone whose internal storage is a folder.
pub struct WifiPhone {
    pub id: DeviceId,
    app: Arc<App>,
    server: Arc<PhoneServer>,
    phone_key: Arc<SoftwareKey>,
    mac_key: Arc<SoftwareKey>,
    /// Where it keeps which files were begun.
    _private: tempfile::TempDir,
}

/// The phone's end of one connection.
pub struct Connected {
    sender: Sender,
    serving: JoinHandle<ServeEnd>,
}

impl Connected {
    /// As if the network were gone.
    pub fn cut(self) {
        self.sender.close();
        self.serving.join().unwrap();
    }

    pub fn end(self) -> ServeEnd {
        self.serving.join().unwrap()
    }
}

impl WifiPhone {
    pub fn new(number: u8, folder: &Path) -> Self {
        let app = Arc::new(App {
            storages: vec![LocalStorage {
                id: 1,
                name: "Internal storage".into(),
                removable: false,
                path: folder.to_owned(),
            }],
            access: Mutex::new(Access::AllFiles),
        });
        let private = tempfile::tempdir().unwrap();
        let begun = private.path().join("begun.json");
        let server = PhoneServer::new(app.clone(), "Google", "Pixel 9", begun);
        server.start();
        Self {
            id: DeviceId::paired([number; 16]),
            app,
            server: Arc::new(server),
            phone_key: key(),
            mac_key: key(),
            _private: private,
        }
    }

    /// What the Mac has kept since pairing.
    pub fn paired(&self, name: &str) -> PairedPhone {
        PairedPhone {
            id: self.id.clone(),
            fingerprint: self.phone_key.public_key().fingerprint(),
            name: Some(name.to_owned()),
        }
    }

    pub fn allow(&self, access: Access) {
        *self.app.access.lock().unwrap() = access;
        self.server.changed();
    }

    pub fn server(&self) -> &PhoneServer {
        &self.server
    }

    /// Adds this phone where a Mac listens on this computer, and its Mac to `macs`. The person
    /// compares the digits here and on the Mac with `agree`.
    pub fn pair(&self, port: u16, name: &str, macs: &Devices, agree: impl FnOnce(String)) -> bool {
        let pairing = PhonePairing::new(macs.clone(), name);
        pairing.open();
        let socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let time = Duration::from_secs(10);
        let question = pairing.connect(socket, self.phone_key.clone(), Way::Address, time);
        let question = question.unwrap();
        agree(question.digits().to_string());
        question.answerer().equal();
        question.wait(|_| true, |_| {}).is_ok()
    }

    /// Connects to one of its Macs that listens on this computer. Returns when that is over, or
    /// `None` if it wasn't possible.
    pub fn dial(&self, port: u16, macs: &Devices) -> Option<ServeEnd> {
        let socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).ok()?;
        let time = Duration::from_secs(10);
        let link = connect(socket, self.phone_key.clone(), macs, time).ok()?;
        Some(self.server.serve(link))
    }

    pub fn connect(&self, phones: &WifiPhones) -> Connected {
        let time = Duration::from_secs(10);
        let known = Devices::new([self.phone_key.public_key().fingerprint()]);
        let macs = Devices::new([self.mac_key.public_key().fingerprint()]);
        let door = Door::new(self.mac_key.clone(), known, Limits::default()).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let visitor = door.enter(listener.accept().unwrap().0).unwrap();
        let (key, server) = (self.phone_key.clone(), Arc::clone(&self.server));
        let (said, sender) = std::sync::mpsc::channel();
        let serving = thread::spawn(move || {
            let link = connect(socket, key, &macs, time).unwrap();
            said.send(link.sender.clone()).unwrap();
            server.serve(link)
        });
        let Met::Known(link) = visitor.meet().unwrap() else {
            panic!("the phone is known");
        };
        assert!(phones.connected(link));
        Connected {
            sender: sender.recv().unwrap(),
            serving,
        }
    }
}

/// Connects a phone with this folder over Wi-Fi, opens it and passes its session to `test`.
pub fn with_wifi_phone(folder: &Path, test: impl AsyncFnOnce(Arc<Session>, StorageId)) {
    let phone = WifiPhone::new(1, folder);
    let phones = WifiPhones::new([phone.paired("Pixel")]);
    let connected = phone.connect(&phones);
    block_on(async {
        let manager = DeviceManager::for_virtual_phones().with_wifi(phones.clone());
        let session = manager.open(&phone.id).await.unwrap();
        let storage = session.storages().await.unwrap()[0].id;
        test(session, storage).await;
        manager.close(&phone.id).await;
    });
    phones.disconnect_all(ferry_core::Farewell::Ended);
    assert_eq!(
        connected.end(),
        ServeEnd::ByMac(ferry_core::Farewell::Ended)
    );
}
