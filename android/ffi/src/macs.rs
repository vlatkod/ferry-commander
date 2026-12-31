// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Macs that this phone knows: adding, finding, connecting and removing them.
//!
//! Which rules this follows, and why, is in `docs/connection-security.md`. The app looks for
//! announcements in the network, keeps the key, and asks the person.

mod list;

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use ferry_core::{
    Access, Direction, Ending, Farewell, LocalStorage, MacProgress, MacSearch, MacState, PhoneApp,
    PhoneServer, SearchApp, Trouble,
};
use ferry_link::{
    Answerer, Code, Devices, Fingerprint, KeyError, LinkError, Paired, PairingError, PhonePairing,
    PrivateKey, PublicKey, Question, Refusal, Way, check_key, clean_name,
};
use ferry_messages::MAX_CALLED;

use self::list::{List, mac_of, name_of};
use crate::StoragePlace;

/// Until an address has to answer. Two of them have to fit into the ten seconds after which the
/// person has to know what is wrong.
const CONNECT: Duration = Duration::from_secs(4);
/// Until the Mac has to prove who it is.
const HANDSHAKE: Duration = Duration::from_secs(8);

/// More announcements at the same time are ignored.
const MOST_NAMES: usize = 32;
const MOST_ADDRESSES: usize = 4;

/// Why the key of this phone can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum KeyProblem {
    /// There is one, but it can't sign.
    #[error("the key is damaged")]
    Damaged,
    /// Android doesn't make one or doesn't use it, at least not now.
    #[error("the key can't be used now")]
    Unavailable,
}

impl From<uniffi::UnexpectedUniFFICallbackError> for KeyProblem {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unavailable
    }
}

/// The key of this phone, which never leaves Android's Keystore.
#[uniffi::export(with_foreign)]
pub trait PhoneKey: Send + Sync {
    /// The public key as `SubjectPublicKeyInfo`. Makes the key if there never was one, and never
    /// replaces one.
    ///
    /// # Errors
    ///
    /// See [`KeyProblem`].
    fn public_info(&self) -> Result<Vec<u8>, KeyProblem>;

    /// Signs with ECDSA and SHA-256, and returns the signature in ASN.1. The message isn't hashed
    /// yet. Called on any thread.
    ///
    /// # Errors
    ///
    /// See [`KeyProblem`].
    fn sign(&self, message: Vec<u8>) -> Result<Vec<u8>, KeyProblem>;
}

struct Key {
    key: Arc<dyn PhoneKey>,
    public: PublicKey,
}

impl PrivateKey for Key {
    fn public_key(&self) -> PublicKey {
        self.public.clone()
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        self.key
            .sign(message.to_vec())
            .map_err(|problem| match problem {
                KeyProblem::Damaged => KeyError::Damaged,
                KeyProblem::Unavailable => KeyError::Unavailable("Android refused".into()),
            })
    }
}

impl From<&KeyError> for KeyProblem {
    fn from(error: &KeyError) -> Self {
        match error {
            KeyError::Damaged => Self::Damaged,
            KeyError::NotSecret | KeyError::Unavailable(_) => Self::Unavailable,
        }
    }
}

/// What the person shares now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SharedFiles {
    /// Nothing.
    Nothing,
    /// The photos and videos that the person has chosen.
    ChosenPhotos,
    /// All photos and videos.
    Photos,
    /// All files.
    AllFiles,
}

/// The state of a connection that the person has asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionState {
    /// It is searched for, or the connection is being made. This goes on until the person ends it.
    Looking {
        /// There was a connection, and it was lost.
        again: bool,
        /// What is probably wrong, after a few seconds.
        trouble: Option<ConnectionTrouble>,
    },
    /// The Mac can ask for files.
    Connected,
    /// It is over. Only the person can start it again.
    Ended {
        /// Why.
        why: ConnectionEnd,
    },
}

/// What is probably wrong. A cable always helps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionTrouble {
    /// The phone is in no network.
    NoNetwork,
    /// The Mac is announced here, but can't be reached.
    Blocked,
    /// There is a device where the Mac was, but the app isn't open on it.
    NotOpen,
    /// There is no sign of the Mac. It can be asleep or somewhere else, and networks that keep
    /// devices apart look like this too.
    NotFound,
}

/// Why the search or the connection is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionEnd {
    /// On the phone, by the person.
    Here,
    /// On the Mac, by the person.
    OnTheMac,
    /// The Mac doesn't know this phone any more. It has to be added again.
    Removed,
    /// The app on the phone is too old for the one on the Mac.
    UpdatePhone,
    /// The app on the Mac is too old for this one.
    UpdateMac,
    /// The key of the phone can't be used.
    Key,
}

impl From<&MacState> for ConnectionState {
    fn from(state: &MacState) -> Self {
        match state {
            MacState::Looking { again, trouble } => Self::Looking {
                again: *again,
                trouble: trouble.map(|trouble| match trouble {
                    Trouble::NoNetwork => ConnectionTrouble::NoNetwork,
                    Trouble::Blocked => ConnectionTrouble::Blocked,
                    Trouble::NotOpen => ConnectionTrouble::NotOpen,
                    Trouble::NotFound => ConnectionTrouble::NotFound,
                }),
            },
            MacState::Connected => Self::Connected,
            MacState::Ended(why) => Self::Ended {
                why: match why {
                    Ending::Here => ConnectionEnd::Here,
                    Ending::OnTheMac => ConnectionEnd::OnTheMac,
                    Ending::Removed => ConnectionEnd::Removed,
                    Ending::UpdatePhone => ConnectionEnd::UpdatePhone,
                    Ending::UpdateMac => ConnectionEnd::UpdateMac,
                    Ending::Key(_) => ConnectionEnd::Key,
                },
            },
        }
    }
}

/// What the shared code needs of the app. Called on any thread. `nearby` and `show` must return at
/// once, and may not call [`Macs`] before that.
#[uniffi::export(with_foreign)]
pub trait MacsApp: Send + Sync {
    /// What the person shares now. Ask Android each time: this decides about every request.
    fn shared(&self) -> SharedFiles;

    /// The storages that are there now.
    fn storages(&self) -> Vec<StoragePlace>;

    /// A file from a Mac is complete, or has another name. Android doesn't always notice that by
    /// itself. Return at once.
    fn arrived(&self, path: String);

    /// A small picture of a photo or video as JPEG, whose longer edge has about so many pixels.
    /// Nothing if there is none. This can take its time: it has a thread of its own.
    fn picture(&self, path: String, edge: u16) -> Option<Vec<u8>>;

    /// Whether a known Mac can be reached.
    fn nearby(&self, mac: String, is_nearby: bool);

    /// The state of a connection that the person has asked for.
    fn show(&self, mac: String, state: ConnectionState);

    /// What a connected Mac says about its copies, or nothing if there are none now. It can say
    /// that as often as it likes. If the connection ends, only [`show`](Self::show) is called.
    fn copying(&self, mac: String, copy: Option<MacCopy>);
}

/// What a Mac says about its copies. Nothing here is checked: it is only for the screen.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MacCopy {
    /// From the phone to the Mac.
    pub is_to_mac: bool,
    /// The file that is copied now, without anything that could change the text around it. Never
    /// show it on the locked screen.
    pub file: Option<String>,
    /// How many files are done.
    pub files_done: u64,
    /// How many there are.
    pub files: u64,
    /// How many bytes are done.
    pub bytes_done: u64,
    /// How many there are.
    pub bytes: u64,
    /// Bytes in a second, once that is known.
    pub speed: Option<u64>,
    /// Every file was copied and checked.
    pub is_complete: bool,
}

impl From<&MacProgress> for MacCopy {
    fn from(progress: &MacProgress) -> Self {
        // The app counts with signed numbers.
        let number = |number: u64| number.min(i64::MAX.unsigned_abs());
        let (files, bytes) = (number(progress.files), number(progress.bytes));
        Self {
            is_to_mac: progress.direction == Direction::ToMac,
            file: progress.name.as_ref().map(|name| plain(name.as_str())),
            files_done: progress.files_done.min(files),
            files,
            bytes_done: progress.bytes_done.min(bytes),
            bytes,
            speed: progress.speed.map(number),
            is_complete: progress.is_complete,
        }
    }
}

/// Without control characters, and without those that change the direction of the text.
fn plain(name: &str) -> String {
    let is_plain = |letter: &char| {
        !letter.is_control()
            && !matches!(letter,
                '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    name.chars().filter(is_plain).collect()
}

/// Answers the Macs with what the app says.
struct Phone(Arc<dyn MacsApp>);

impl PhoneApp for Phone {
    fn access(&self) -> Access {
        match self.0.shared() {
            SharedFiles::Nothing => Access::Nothing,
            SharedFiles::ChosenPhotos => Access::ChosenPhotos,
            SharedFiles::Photos => Access::Photos,
            SharedFiles::AllFiles => Access::AllFiles,
        }
    }

    fn storages(&self) -> Vec<LocalStorage> {
        let storages = self.0.storages();
        storages.into_iter().map(LocalStorage::from).collect()
    }

    fn thumbnail(&self, file: &Path, edge: u16) -> Option<Vec<u8>> {
        self.0.picture(file.to_str()?.to_owned(), edge)
    }

    fn named(&self, file: &Path) {
        if let Some(path) = file.to_str() {
            self.0.arrived(path.to_owned());
        }
    }

    fn show(&self, mac: Fingerprint, progress: Option<&MacProgress>) {
        self.0.copying(name_of(&mac), progress.map(MacCopy::from));
    }

    /// [`MacsApp::show`] says it, and whether the connection is wanted again.
    fn left(&self, _: Fingerprint) {}
}

/// What the Macs are told about this phone once it is paired.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PhoneInfo {
    /// How the person calls it.
    pub name: String,
    /// Who has made it.
    pub manufacturer: String,
    /// Which one it is.
    pub model: String,
}

/// The name of the phone as a Mac would show it: not too long, and without what can't be seen.
/// Empty if nothing is left.
#[uniffi::export]
#[must_use]
#[allow(
    clippy::needless_pass_by_value,
    reason = "UniFFI hands over values of its own"
)]
pub fn phone_name(text: String) -> String {
    let name: String = clean_name(&text).chars().take(MAX_CALLED).collect();
    name.trim_end().to_owned()
}

/// A Mac that this phone knows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KnownMac {
    /// How to recognise it. Always the same for one Mac, so it doesn't belong into a log.
    pub id: String,
    /// How it calls itself. It can be empty.
    pub name: String,
}

/// What the scanner has found, if it is one of our codes.
#[derive(uniffi::Object)]
pub struct MacCode(Code);

/// Reads what the scanner has found. Returns nothing for every code that isn't one of ours. Never
/// open what is in those.
#[uniffi::export]
#[must_use]
#[allow(
    clippy::needless_pass_by_value,
    reason = "UniFFI hands over values of its own"
)]
pub fn read_mac_code(text: String) -> Option<Arc<MacCode>> {
    Code::read(&text).map(|code| Arc::new(MacCode(code)))
}

/// The address that a Mac shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Object)]
pub struct MacAddress(SocketAddrV4);

/// Reads what a person has typed, such as `192.168.1.20:50123`. Returns nothing if it isn't an
/// address with a port.
#[uniffi::export]
#[must_use]
#[allow(
    clippy::needless_pass_by_value,
    reason = "UniFFI hands over values of its own"
)]
pub fn read_mac_address(text: String) -> Option<Arc<MacAddress>> {
    let digit = |first: char, letter: char| {
        let digit = u32::from(letter) - u32::from(first);
        char::from_digit(digit, 10).unwrap_or(letter)
    };
    let plain = text.chars().filter(|letter| !letter.is_whitespace());
    // Some keyboards have their own digits, or no point.
    let plain = plain.map(|letter| match letter {
        '\u{660}'..='\u{669}' => digit('\u{660}', letter),
        '\u{6f0}'..='\u{6f9}' => digit('\u{6f0}', letter),
        '\u{ff10}'..='\u{ff19}' => digit('\u{ff10}', letter),
        ',' | '\u{66b}' | '\u{ff0e}' => '.',
        '\u{ff1a}' => ':',
        _ => letter,
    });
    let address: SocketAddrV4 = plain.collect::<String>().parse().ok()?;
    (address.port() != 0).then(|| Arc::new(MacAddress(address)))
}

/// Why a Mac wasn't added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum PairingProblem {
    /// The code is too old, was used before, or isn't shown any more.
    #[error("the code has expired")]
    Expired,
    /// Nobody waits at the address: the Mac doesn't show it any more.
    #[error("the Mac doesn't wait for a phone")]
    NotOpen,
    /// The Mac shows a code and not an address, or the other way round.
    #[error("the Mac shows something else")]
    OtherWay,
    /// The Mac is adding another phone.
    #[error("the Mac is adding another phone")]
    Busy,
    /// The person on the Mac said no.
    #[error("refused on the Mac")]
    Declined,
    /// The person on this phone has ended it.
    #[error("ended on the phone")]
    Cancelled,
    /// Somebody else has used the same code.
    #[error("the code was used twice")]
    CodeSeen,
    /// Somebody may be in the middle.
    #[error("the connection may not be private")]
    NotPrivate,
    /// The person has to start again.
    #[error("too many attempts have failed")]
    TooMany,
    /// One of both couldn't save the other one.
    #[error("not saved")]
    NotSaved,
    /// The address isn't in the network of this phone. The app never connects to others.
    #[error("not in this network")]
    Elsewhere,
    /// The phone is in no network.
    #[error("no network")]
    NoNetwork,
    /// There is no answer. The network keeps devices apart, or a firewall does.
    #[error("no answer")]
    Blocked,
    /// Another device is at this address.
    #[error("another device")]
    OtherDevice,
    /// The app on the phone is too old for the one on the Mac.
    #[error("this app is too old")]
    UpdatePhone,
    /// The app on the Mac is too old for this one.
    #[error("the app on the Mac is too old")]
    UpdateMac,
    /// The connection has ended.
    #[error("the connection was lost")]
    Lost,
    /// The key of this phone can't be used.
    #[error("the key can't be used")]
    Key,
}

impl From<PairingError> for PairingProblem {
    fn from(error: PairingError) -> Self {
        match error {
            PairingError::Refused(why) => match why {
                Refusal::NotOpen | Refusal::WrongKey => Self::Expired,
                Refusal::OtherWay => Self::OtherWay,
                Refusal::Busy => Self::Busy,
                Refusal::Declined => Self::Declined,
                Refusal::NotSaved => Self::NotSaved,
            },
            PairingError::Declined(why) => match why {
                Refusal::NotOpen | Refusal::WrongKey => Self::Expired,
                Refusal::NotSaved => Self::NotSaved,
                Refusal::OtherWay | Refusal::Busy | Refusal::Declined => Self::Cancelled,
            },
            PairingError::CodeSeen => Self::CodeSeen,
            PairingError::Running => Self::Busy,
            PairingError::NotPrivate => Self::NotPrivate,
            PairingError::TooMany => Self::TooMany,
            PairingError::NoRandom => Self::Key,
            PairingError::Link(error) => match error {
                LinkError::NotRecognised => Self::OtherDevice,
                // The right Mac, but it doesn't show the window for adding a phone.
                LinkError::Refused => Self::Expired,
                LinkError::TooMany => Self::Busy,
                LinkError::UpdateThis => Self::UpdatePhone,
                LinkError::UpdateOther => Self::UpdateMac,
                LinkError::Key(_) => Self::Key,
                _ => Self::Lost,
            },
        }
    }
}

impl From<KeyProblem> for PairingProblem {
    fn from(_: KeyProblem) -> Self {
        Self::Key
    }
}

/// Both screens show the same digits, and both persons have to say so.
#[derive(uniffi::Object)]
pub struct PairingQuestion {
    digits: String,
    answerer: Answerer,
    question: Mutex<Option<Question>>,
    address: SocketAddrV4,
    inside: Arc<Inside>,
}

/// How a question ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AnsweredQuestion {
    /// The Mac that is known now.
    pub mac: KnownMac,
    /// Whether the Mac has said that it knows this phone too. If not, the connection was lost at
    /// the last moment.
    pub is_confirmed: bool,
}

#[uniffi::export]
impl PairingQuestion {
    /// The six digits.
    #[must_use]
    pub fn digits(&self) -> String {
        self.digits.clone()
    }

    /// The person says that they are equal. After a code was scanned and the person has allowed
    /// the Mac, this needs no other question, because the code has proved which Mac it is.
    pub fn equal(&self) {
        self.answerer.equal();
    }

    /// The person says that they are different.
    pub fn decline(&self) {
        self.answerer.decline();
    }

    /// Waits until both persons have answered. The Mac is saved then. Only once.
    ///
    /// # Errors
    ///
    /// See [`PairingProblem`].
    pub fn wait(&self) -> Result<AnsweredQuestion, PairingProblem> {
        let question = lock(&self.question)
            .take()
            .ok_or(PairingProblem::Cancelled)?;
        let list = &self.inside.list;
        let save = |paired: &Paired| list.add(&paired.device, &paired.name, self.address);
        let undo = |paired: &Paired| {
            list.remove(&paired.device);
        };
        let paired = question.wait(save, undo)?;
        Ok(AnsweredQuestion {
            is_confirmed: paired.is_confirmed,
            mac: KnownMac {
                id: name_of(&paired.device),
                name: paired.name,
            },
        })
    }
}

/// All Macs. Keep one of these for the whole app, and call it only where waiting is fine.
#[derive(uniffi::Object)]
pub struct Macs(Arc<Inside>);

struct Inside {
    list: List,
    known: Devices,
    pairing: PhonePairing,
    /// Goes up when the screen for adding a Mac is opened or closed.
    attempt: AtomicU64,
    /// That screen is open. Without it, nothing is asked: the person has to see what happens.
    is_open: AtomicBool,
    phone_key: Arc<dyn PhoneKey>,
    key: Mutex<Option<Arc<Key>>>,
    app: Arc<dyn MacsApp>,
    server: Arc<PhoneServer>,
    search: Mutex<Searching>,
    /// The Macs that the app calls nearby. The search that has begun last decides about them.
    near: Mutex<Near>,
    /// What is announced in the network now, so that a search that begins later knows it too.
    announced: Mutex<HashMap<String, Vec<SocketAddrV4>>>,
    /// The connections that the person has asked for. Never held while something else is called.
    wanted: Mutex<HashSet<Fingerprint>>,
    /// Only tests connect to the same device.
    is_test: bool,
}

#[derive(Default)]
struct Searching {
    /// Only while somebody needs it, because it asks around in the network.
    search: Option<Arc<MacSearch>>,
    /// The list of Macs is on the screen.
    is_shown: bool,
}

#[derive(Default)]
struct Near {
    search: u64,
    macs: HashSet<Fingerprint>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[uniffi::export]
impl Macs {
    /// `folder` is a private folder of the app that isn't part of any backup.
    #[uniffi::constructor]
    #[must_use]
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn new(
        folder: String,
        phone: PhoneInfo,
        key: Arc<dyn PhoneKey>,
        app: Arc<dyn MacsApp>,
    ) -> Self {
        Self::make(Path::new(&folder), &phone, key, app, false)
    }

    /// The Macs that are known, the newest last.
    #[must_use]
    pub fn all(&self) -> Vec<KnownMac> {
        let macs = self.0.list.all().into_iter();
        macs.map(|one| KnownMac {
            id: one.mac,
            name: one.name,
        })
        .collect()
    }

    /// The person has opened the screen for adding a Mac. Never call this by itself after a
    /// failure.
    pub fn open_pairing(&self) {
        self.0.attempt.fetch_add(1, Ordering::SeqCst);
        self.0.pairing.open();
        self.0.is_open.store(true, Ordering::SeqCst);
    }

    /// The person has closed it. Ends an attempt that is running.
    pub fn close_pairing(&self) {
        self.0.is_open.store(false, Ordering::SeqCst);
        self.0.attempt.fetch_add(1, Ordering::SeqCst);
        self.0.pairing.close();
    }

    /// Asks the Mac that shows this code. **Call this only after the person has agreed to give it
    /// access**, because a code can come from anybody. It works only once.
    ///
    /// # Errors
    ///
    /// See [`PairingProblem`].
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn pair_with_code(
        &self,
        code: Arc<MacCode>,
    ) -> Result<Arc<PairingQuestion>, PairingProblem> {
        let addresses = code.0.addresses.iter().filter_map(|address| match address {
            SocketAddr::V4(address) => Some(*address),
            SocketAddr::V6(_) => None,
        });
        self.pair(addresses, Way::Code(&code.0))
            .map_err(|problem| match problem {
                // The Mac stops listening when it closes the window with the code.
                PairingProblem::NotOpen => PairingProblem::Expired,
                problem => problem,
            })
    }

    /// Asks the Mac at an address. **Call this only after the person has agreed to give it
    /// access.** Which Mac it is, only the digits tell.
    ///
    /// # Errors
    ///
    /// See [`PairingProblem`].
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn pair_with_address(
        &self,
        address: Arc<MacAddress>,
    ) -> Result<Arc<PairingQuestion>, PairingProblem> {
        self.pair([address.0], Way::Address)
            .map_err(|problem| match problem {
                PairingProblem::Expired => PairingProblem::NotOpen,
                problem => problem,
            })
    }

    /// The list of Macs is on the screen, or isn't any more.
    ///
    /// # Errors
    ///
    /// Returns an error if the key can't be used.
    pub fn look(&self, is_shown: bool) -> Result<(), KeyProblem> {
        lock(&self.0.search).is_shown = is_shown;
        if is_shown && !self.0.list.all().is_empty() {
            self.0.searching()?;
        }
        self.0.tidy();
        Ok(())
    }

    /// Something in the network is announced as a Mac, under this name.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn found(&self, name: String, address: String, port: u16) {
        let Ok(address) = address.parse::<Ipv4Addr>() else {
            return;
        };
        let address = SocketAddrV4::new(address, port);
        {
            let mut announced = lock(&self.0.announced);
            // Anybody can announce as many as they like.
            if announced.len() < MOST_NAMES || announced.contains_key(&name) {
                let addresses = announced.entry(name.clone()).or_default();
                addresses.retain(|other| *other != address);
                addresses.truncate(MOST_ADDRESSES - 1);
                addresses.insert(0, address);
            }
        }
        if let Some(search) = self.0.search() {
            search.found(&name, address);
        }
    }

    /// Something isn't announced any more.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn lost(&self, name: String) {
        lock(&self.0.announced).remove(&name);
        if let Some(search) = self.0.search() {
            search.lost(&name);
        }
    }

    /// The phone is in another network, or in none. Look for announcements again after this.
    pub fn network_changed(&self) {
        lock(&self.0.announced).clear();
        if let Some(search) = self.0.search() {
            search.network_changed();
        }
    }

    /// The person wants to connect to a Mac. The app is told how it goes on.
    ///
    /// # Errors
    ///
    /// Returns an error if the key can't be used.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn connect(&self, mac: String) -> Result<(), KeyProblem> {
        let Some(mac) = mac_of(&mac) else {
            return Ok(());
        };
        if !self.0.known.is_known(&mac) {
            // It was removed, but not from the file. Only adding it again helps.
            let why = ConnectionEnd::Removed;
            self.0
                .app
                .show(name_of(&mac), ConnectionState::Ended { why });
            return Ok(());
        }
        lock(&self.0.wanted).insert(mac);
        let connected = self
            .0
            .searching()
            .and_then(|search| search.connect(mac).map_err(|_| KeyProblem::Unavailable));
        if connected.is_err() {
            lock(&self.0.wanted).remove(&mac);
        }
        connected
    }

    /// The person doesn't want the connection any more. Takes up to three seconds.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn disconnect(&self, mac: String) {
        if let (Some(mac), Some(search)) = (mac_of(&mac), self.0.search()) {
            search.disconnect(&mac, Farewell::Stopped);
        }
        self.0.tidy();
    }

    /// Ends all connections. Takes up to three seconds.
    pub fn disconnect_all(&self) {
        if let Some(search) = self.0.search() {
            search.disconnect_all(Farewell::Stopped);
        }
        self.0.tidy();
    }

    /// Forgets a Mac. From now on it gets nothing, whatever is returned: `false` means that it
    /// couldn't be deleted from the list, so it would be known again after the next start.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    #[must_use]
    pub fn remove(&self, mac: String) -> bool {
        let Some(mac) = mac_of(&mac) else { return true };
        let is_gone = self.0.list.remove(&mac);
        if let Some(search) = self.0.search() {
            search.disconnect(&mac, Farewell::Removed);
        }
        self.0.pairing.remove(&mac);
        // It may have been added again right in between.
        let is_gone = self.0.list.remove(&mac) && is_gone;
        self.0.tidy();
        is_gone
    }

    /// The person calls this phone like this now. Use [`phone_name`] first. A connected Mac shows
    /// it at once.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI hands over values of its own"
    )]
    pub fn rename(&self, name: String) {
        self.0.pairing.rename(&name);
        self.0.server.rename(&name);
    }

    /// Call this when a card was put in or taken out, or the access has changed.
    pub fn changed(&self) {
        self.0.server.changed();
    }
}

impl Macs {
    fn make(
        folder: &Path,
        phone: &PhoneInfo,
        key: Arc<dyn PhoneKey>,
        app: Arc<dyn MacsApp>,
        is_test: bool,
    ) -> Self {
        let list = List::open(folder.join("macs.json"));
        let known = Devices::new(list.all().iter().filter_map(|one| mac_of(&one.mac)));
        let server = PhoneServer::new(
            Arc::new(Phone(Arc::clone(&app))),
            &phone.manufacturer,
            &phone.model,
            folder.join("begun.json"),
        );
        server.rename(&phone.name);
        Self(Arc::new(Inside {
            pairing: PhonePairing::new(known.clone(), &phone.name),
            list,
            known,
            attempt: AtomicU64::default(),
            is_open: AtomicBool::default(),
            phone_key: key,
            key: Mutex::default(),
            app,
            server: Arc::new(server),
            search: Mutex::default(),
            near: Mutex::default(),
            announced: Mutex::default(),
            wanted: Mutex::default(),
            is_test,
        }))
    }

    fn pair(
        &self,
        addresses: impl IntoIterator<Item = SocketAddrV4>,
        way: Way<'_>,
    ) -> Result<Arc<PairingQuestion>, PairingProblem> {
        let inside = &self.0;
        let attempt = inside.attempt.load(Ordering::SeqCst);
        let is_over = || {
            let is_open = inside.is_open.load(Ordering::SeqCst);
            !is_open || inside.attempt.load(Ordering::SeqCst) != attempt
        };
        if is_over() {
            return Err(PairingProblem::Cancelled);
        }
        let key = inside.key()?;
        // What the first address says is more likely to help than the second one, which is often
        // another network of the Mac.
        let mut problem = None;
        for address in addresses {
            if is_over() {
                return Err(PairingProblem::Cancelled);
            }
            let socket = match inside.dial(address) {
                Ok(socket) => socket,
                Err(error) => {
                    problem.get_or_insert(error);
                    continue;
                }
            };
            if is_over() {
                return Err(PairingProblem::Cancelled);
            }
            let key = Arc::clone(&key) as Arc<dyn PrivateKey>;
            match inside.pairing.connect(socket, key, way, HANDSHAKE) {
                Ok(question) => {
                    let answerer = question.answerer();
                    if is_over() {
                        answerer.decline();
                        return Err(PairingProblem::Cancelled);
                    }
                    return Ok(Arc::new(PairingQuestion {
                        digits: question.digits().to_string(),
                        answerer,
                        question: Mutex::new(Some(question)),
                        address,
                        inside: Arc::clone(inside),
                    }));
                }
                // Only then the key of the code wasn't sent.
                Err(PairingError::Link(LinkError::NotRecognised)) => {
                    problem = Some(PairingProblem::OtherDevice);
                }
                Err(_) if is_over() => return Err(PairingProblem::Cancelled),
                Err(error) => return Err(error.into()),
            }
        }
        Err(problem.unwrap_or(PairingProblem::Elsewhere))
    }
}

impl Inside {
    /// Android's Keystore is slow, and the key never changes.
    fn key(&self) -> Result<Arc<Key>, KeyProblem> {
        let mut key = lock(&self.key);
        if let Some(key) = &*key {
            return Ok(Arc::clone(key));
        }
        let public = PublicKey::from_info(&self.phone_key.public_info()?);
        let made = Arc::new(Key {
            key: Arc::clone(&self.phone_key),
            public: public.ok_or(KeyProblem::Damaged)?,
        });
        check_key(&*made).map_err(|error| KeyProblem::from(&error))?;
        *key = Some(Arc::clone(&made));
        Ok(made)
    }

    fn dial(&self, address: SocketAddrV4) -> Result<TcpStream, PairingProblem> {
        let is_test = self.is_test && address.ip().is_loopback();
        if !is_test && !ferry_core::is_near(address) {
            return Err(PairingProblem::Elsewhere);
        }
        TcpStream::connect_timeout(&address.into(), CONNECT).map_err(|error| match error.kind() {
            io::ErrorKind::ConnectionRefused => PairingProblem::NotOpen,
            io::ErrorKind::NetworkUnreachable | io::ErrorKind::NetworkDown => {
                PairingProblem::NoNetwork
            }
            _ => PairingProblem::Blocked,
        })
    }

    fn search(&self) -> Option<Arc<MacSearch>> {
        lock(&self.search).search.clone()
    }

    /// The search, which begins now if there was none.
    fn searching(self: &Arc<Self>) -> Result<Arc<MacSearch>, KeyProblem> {
        let key = self.key()?;
        let mut searching = lock(&self.search);
        if let Some(search) = &searching.search {
            return Ok(Arc::clone(search));
        }
        let number = {
            let mut near = lock(&self.near);
            near.search += 1;
            near.search
        };
        let search = MacSearch::new(
            Arc::clone(&self.server),
            key,
            self.known.clone(),
            Arc::new(Watcher(Arc::downgrade(self), number)),
        );
        let search = Arc::new(search.map_err(|_| KeyProblem::Unavailable)?);
        for (mac, address) in self.list.addresses() {
            search.try_address(mac, address);
        }
        for (name, addresses) in &*lock(&self.announced) {
            for address in addresses.iter().rev() {
                search.found(name, *address);
            }
        }
        searching.search = Some(Arc::clone(&search));
        Ok(search)
    }

    /// Nobody looks any more, so nobody knows. What the search still says doesn't count.
    fn nobody_is_near(&self) {
        let mut near = lock(&self.near);
        near.search += 1;
        for mac in near.macs.drain() {
            self.app.nearby(name_of(&mac), false);
        }
    }

    /// Ends the search if nobody needs it any more.
    fn tidy(&self) {
        let ended = {
            let mut searching = lock(&self.search);
            let is_needed = searching.is_shown || !lock(&self.wanted).is_empty();
            if is_needed {
                None
            } else {
                let ended = searching.search.take();
                if ended.is_some() {
                    self.nobody_is_near();
                }
                ended
            }
        };
        // Not while the lock is held, because it may tell the app something.
        drop(ended);
    }
}

/// Tells the app what the search with this number finds.
struct Watcher(Weak<Inside>, u64);

impl SearchApp for Watcher {
    fn nearby(&self, mac: Fingerprint, is_nearby: bool) {
        let Some(inside) = self.0.upgrade() else {
            return;
        };
        let mut near = lock(&inside.near);
        if near.search != self.1 {
            return;
        }
        if is_nearby {
            near.macs.insert(mac);
        } else {
            near.macs.remove(&mac);
        }
        // With the lock, so that the app hears everything in the right order.
        inside.app.nearby(name_of(&mac), is_nearby);
    }

    fn show(&self, mac: Fingerprint, state: &MacState) {
        let Some(inside) = self.0.upgrade() else {
            return;
        };
        inside.app.show(name_of(&mac), state.into());
        if matches!(state, MacState::Ended(_)) {
            lock(&inside.wanted).remove(&mac);
            // The search may not be ended from here.
            let _ = thread::Builder::new().spawn(move || inside.tidy());
        }
    }

    fn remember(&self, mac: Fingerprint, address: SocketAddrV4) {
        if let Some(inside) = self.0.upgrade() {
            inside.list.set_address(&mac, address);
        }
    }
}

#[cfg(test)]
#[cfg(not(target_os = "android"))]
mod tests;
