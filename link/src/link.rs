// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A connection after the handshake.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_messages::{Agreement, Frames, Hello, LONGEST_ANSWER, LOST_AFTER, MAX_BODY};
use rustls::Connection;

use crate::door::Place;
use crate::tls::{self, Expected, WhichMac};
use crate::{Devices, Fingerprint, LinkError, PrivateKey, PublicKey};

/// How long a [`Stranger`] can stay, also if nobody says anything: two persons are comparing
/// digits.
const STRANGER_STAYS: Duration = Duration::from_mins(3);
/// So many bytes are encrypted at once, so that a large message isn't in memory twice.
const PORTION: usize = 64 * 1024;

/// The socket and the encryption, which both halves of a connection share.
pub(crate) struct Wire {
    socket: TcpStream,
    tls: Mutex<Connection>,
    /// Held from the encryption until the bytes are sent, because their order matters.
    sending: Mutex<Sending>,
    /// Nothing new may be sent, so that the last message gets its turn.
    is_ending: AtomicBool,
    /// Why this side has cut the connection.
    cut: OnceLock<LinkError>,
    /// When the last byte has arrived or left.
    last: Mutex<Instant>,
}

#[derive(Default)]
struct Sending {
    /// Why nothing can be sent any more.
    ended: Option<LinkError>,
    /// Since when this side has properly ended the connection.
    since: Option<Instant>,
}

/// How often a send that is stuck looks whether the connection is lost.
const LOOKS: Duration = Duration::from_secs(1);
/// How long ending a connection properly can take.
const ENDING: Duration = Duration::from_secs(2);
/// How long the other side has to hang up after the end.
const LINGERS: Duration = Duration::from_secs(1);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Wire {
    /// Cuts the connection at once, also if a thread is waiting for it. Never waits itself. Both
    /// halves return the first reason.
    pub(crate) fn close(&self, why: LinkError) {
        let _ = self.cut.set(why);
        // One after the other, because macOS refuses to end both directions at once if the other
        // side has ended its own already. It would wait for ever then.
        let _ = self.socket.shutdown(Shutdown::Write);
        let _ = self.socket.shutdown(Shutdown::Read);
    }

    fn check(&self) -> Result<(), LinkError> {
        self.cut.get().cloned().map_or(Ok(()), Err)
    }

    /// If this side has cut the connection, that is the reason for every other problem.
    fn reason(&self, error: LinkError) -> LinkError {
        self.check().err().unwrap_or(error)
    }

    fn touch(&self) {
        *lock(&self.last) = Instant::now();
    }

    fn send(&self, message: &[u8]) -> Result<(), LinkError> {
        let mut sending = lock(&self.sending);
        self.check()?;
        if let Some(error) = &sending.ended {
            return Err(error.clone());
        }
        if self.is_ending.load(Ordering::SeqCst) {
            return Err(LinkError::Closed);
        }
        let sent = self.send_portions(message, Instant::now() + LONGEST_ANSWER);
        sent.map_err(|error| {
            let error = self.reason(error);
            // Nobody knows how much has arrived. But what the other side has sent before it went
            // can still be read, for example why.
            sending.ended = Some(error.clone());
            let _ = self.socket.shutdown(Shutdown::Write);
            error
        })
    }

    fn send_portions(&self, message: &[u8], end: Instant) -> Result<(), LinkError> {
        let mut bytes = Vec::new();
        for portion in message.chunks(PORTION) {
            {
                let mut tls = lock(&self.tls);
                tls.writer().write_all(portion)?;
                encrypted(&mut tls, &mut bytes)?;
            }
            // Without the lock on the encryption. Otherwise both sides could wait for each other
            // if both send a lot.
            self.write(&bytes, end)?;
            bytes.clear();
        }
        Ok(())
    }

    /// Until `end` at most, and only as long as bytes arrive or leave.
    fn write(&self, mut bytes: &[u8], end: Instant) -> Result<(), LinkError> {
        self.touch();
        while !bytes.is_empty() {
            match (&self.socket).write(bytes) {
                Ok(count) => {
                    bytes = &bytes[count..];
                    self.touch();
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if is_timeout(&error) => {
                    if Instant::now() >= end || lock(&self.last).elapsed() >= LOST_AFTER {
                        return Err(LinkError::Lost);
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Whether the other side had enough time to hang up too.
    fn is_over(&self) -> bool {
        // If somebody is sending, it isn't over.
        let since = self
            .sending
            .try_lock()
            .ok()
            .and_then(|sending| sending.since);
        since.is_some_and(|since| since.elapsed() >= LINGERS)
    }

    /// Says that nothing more comes, so that the other side can tell it from a lost connection.
    fn end(&self, last: Option<&[u8]>) {
        let end = Instant::now() + ENDING;
        // Otherwise a thread that sends one message after the other would never let this one in.
        self.is_ending.store(true, Ordering::SeqCst);
        let mut sending = loop {
            match self.sending.try_lock() {
                Ok(sending) => break sending,
                Err(TryLockError::Poisoned(error)) => break error.into_inner(),
                Err(TryLockError::WouldBlock) if Instant::now() < end => {
                    thread::sleep(Duration::from_millis(5));
                }
                // The other side doesn't read any more.
                Err(TryLockError::WouldBlock) => return self.close(LinkError::Closed),
            }
        };
        if sending.ended.is_some() || self.check().is_err() {
            return;
        }
        sending.ended = Some(LinkError::Closed);
        sending.since = Some(Instant::now());
        if let Some(last) = last
            && self.send_portions(last, end).is_err()
        {
            return self.close(LinkError::Closed);
        }
        let mut bytes = Vec::new();
        {
            let mut tls = lock(&self.tls);
            tls.send_close_notify();
            let _ = encrypted(&mut tls, &mut bytes);
        }
        let _ = self.write(&bytes, end);
        let _ = self.socket.shutdown(Shutdown::Write);
    }
}

fn is_timeout(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// Takes everything that has to be sent.
fn encrypted(tls: &mut Connection, bytes: &mut Vec<u8>) -> io::Result<()> {
    while tls.wants_write() {
        tls.write_tls(bytes)?;
    }
    Ok(())
}

/// Sends messages. All copies belong to the same connection.
#[derive(Clone)]
pub struct Sender(Arc<Wire>);

impl Sender {
    /// Sends one message as `encode` returns it, with its length in front. Waits if the other
    /// side is slow. Gives up if no byte could be sent and none has arrived for [`LOST_AFTER`],
    /// and always after [`LONGEST_ANSWER`].
    ///
    /// Only [`Receiver::receive`] notices that bytes arrive. So the Mac receives on another
    /// thread while it sends the bytes of a file: the phone says `Working` if its storage is
    /// slow and it can't take them yet.
    ///
    /// # Errors
    ///
    /// See [`LinkError`]. Nothing more can be sent then, but what the other side has said before
    /// can still be received.
    pub fn send(&self, message: &[u8]) -> Result<(), LinkError> {
        self.0.send(message)
    }

    /// Ends the connection after everything that was sent. This can take two seconds if the
    /// other side doesn't read, so don't call it where a person would notice.
    pub fn end(&self) {
        self.0.end(None);
    }

    /// Like [`end`](Self::end), but sends this message as the last one, for example why. Messages
    /// that other threads are still waiting to send aren't sent any more.
    pub fn end_with(&self, message: &[u8]) {
        self.0.end(Some(message));
    }

    /// Whether the connection is over on this side, for example because the device has a newer one.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.check().is_err()
    }

    /// Cuts the connection at once, without waiting for anything.
    pub fn close(&self) {
        self.0.close(LinkError::Closed);
    }
}

impl fmt::Debug for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sender")
    }
}

/// Receives messages. When it is dropped, the connection is closed. After [`Sender::end`], that
/// waits for the other side to hang up too, for a second at most.
pub struct Receiver {
    wire: Arc<Wire>,
    frames: Frames,
    buffer: Box<[u8]>,
    has_ended: bool,
    /// Only for a [`Stranger`].
    until: Option<Instant>,
    /// Where the connection is noted.
    registered: Option<(Devices, Fingerprint)>,
}

impl Receiver {
    /// Waits for the next message, and returns it without its length.
    ///
    /// # Errors
    ///
    /// See [`LinkError`]. The connection is over then. That is also the case if nothing has
    /// come for [`LOST_AFTER`]. So a phone calls this only while it waits for the Mac, and not
    /// while it works on an answer: the Mac has nothing to say then.
    pub fn receive(&mut self) -> Result<Vec<u8>, LinkError> {
        let received = self.next();
        received.map_err(|error| {
            let error = self.wire.reason(error);
            // After a proper end, this side can still send.
            if error != LinkError::Ended {
                self.wire.close(error.clone());
            }
            error
        })
    }

    fn next(&mut self) -> Result<Vec<u8>, LinkError> {
        loop {
            // Also for messages that have arrived before.
            self.wire.check()?;
            if let Some(body) = self.frames.next()? {
                return Ok(body.to_vec());
            }
            if self.has_ended {
                let is_cut_off = self.frames.is_inside();
                return Err(if is_cut_off {
                    LinkError::Lost
                } else {
                    LinkError::Ended
                });
            }
            if let Some(until) = self.until {
                if self.wire.is_over() {
                    return Err(LinkError::Lost);
                }
                let left = left(until)?.min(LINGERS);
                self.wire.socket.set_read_timeout(Some(left))?;
            }
            let count = match (&self.wire.socket).read(&mut self.buffer) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                // Looks at the time again.
                Err(error) if self.until.is_some() && is_timeout(&error) => continue,
                count => count?,
            };
            if count == 0 {
                return Err(LinkError::Lost);
            }
            self.wire.touch();
            let mut tls = lock(&self.wire.tls);
            self.has_ended = decrypt(&mut tls, &self.buffer[..count], &mut self.frames)?;
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        if let Some((devices, device)) = &self.registered {
            devices.unregister(device, &self.wire);
        }
        // Never waits here for a thread that is sending: it may be stuck until this closes the
        // connection. As long as somebody is sending, nobody has ended it.
        let sending = self.wire.sending.try_lock();
        let has_ended = sending.is_ok_and(|sending| sending.ended == Some(LinkError::Closed));
        if has_ended && self.wire.check().is_ok() {
            // Closing a socket with bytes that weren't read would throw away what was sent last.
            read_the_rest(&self.wire.socket, Instant::now() + LINGERS);
        }
        self.wire.close(LinkError::Closed);
    }
}

impl fmt::Debug for Receiver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Receiver")
    }
}

/// Returns whether the other side has ended the connection properly.
fn decrypt(tls: &mut Connection, mut bytes: &[u8], to: &mut Frames) -> Result<bool, LinkError> {
    let mut plain = [0; 16 * 1024];
    loop {
        if !bytes.is_empty() {
            tls.read_tls(&mut bytes)?;
        }
        let state = tls.process_new_packets()?;
        let mut left = state.plaintext_bytes_to_read();
        while left > 0 {
            let count = tls.reader().read(&mut plain)?;
            to.push(&plain[..count]);
            left -= count;
        }
        if state.peer_has_closed() {
            return Ok(true);
        }
        if bytes.is_empty() {
            return Ok(false);
        }
    }
}

fn left(until: Instant) -> Result<Duration, LinkError> {
    let left = until.saturating_duration_since(Instant::now());
    // Zero would mean to wait for ever.
    (left > Duration::ZERO)
        .then_some(left)
        .ok_or(LinkError::Lost)
}

/// Reads and writes only until a moment, however slowly the bytes come.
struct Until<'a>(&'a TcpStream, Instant);

impl Until<'_> {
    fn left(&self) -> io::Result<Duration> {
        left(self.1).map_err(|_| io::ErrorKind::TimedOut.into())
    }
}

/// The system calls it `WouldBlock`, but rustls would try again then.
fn timed_out(error: io::Error) -> io::Error {
    if is_timeout(&error) {
        io::ErrorKind::TimedOut.into()
    } else {
        error
    }
}

impl Read for Until<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.set_read_timeout(Some(self.left()?))?;
        self.0.read(buffer).map_err(timed_out)
    }
}

impl Write for Until<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.set_write_timeout(Some(self.left()?))?;
        self.0.write(bytes).map_err(timed_out)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Both sides have proved their keys, and have agreed on a version.
pub(crate) struct Greeted {
    wire: Arc<Wire>,
    frames: Frames,
    other: Fingerprint,
    binding: [u8; 32],
    version: u16,
    pub(crate) wants_to_pair: bool,
}

/// Encrypts the connection and exchanges the versions, until `end` at the latest.
pub(crate) fn greet(
    socket: TcpStream,
    mut tls: Connection,
    hello: Hello,
    end: Instant,
) -> Result<Box<Greeted>, LinkError> {
    // Small messages go back and forth, so waiting for more would slow everything down.
    socket.set_nodelay(true)?;
    // On a Mac, it is as its listener was.
    socket.set_nonblocking(false)?;
    let greeted = shake_hands(&socket, &mut tls, hello, end);
    let (frames, other, binding, version, wants_to_pair) = match greeted {
        Ok(greeted) => greeted,
        Err(error) => {
            // The reason, for the other side.
            let mut bytes = Vec::new();
            let _ = encrypted(&mut tls, &mut bytes);
            let _ = Until(&socket, end).write_all(&bytes);
            say_goodbye(&socket, end);
            return Err(error);
        }
    };
    socket.set_read_timeout(Some(LOST_AFTER))?;
    socket.set_write_timeout(Some(LOOKS))?;
    let wire = Wire {
        socket,
        tls: Mutex::new(tls),
        sending: Mutex::default(),
        is_ending: AtomicBool::new(false),
        cut: OnceLock::new(),
        last: Mutex::new(Instant::now()),
    };
    Ok(Box::new(Greeted {
        wire: Arc::new(wire),
        frames,
        other,
        binding,
        version,
        wants_to_pair,
    }))
}

fn shake_hands(
    socket: &TcpStream,
    tls: &mut Connection,
    ours: Hello,
    end: Instant,
) -> Result<(Frames, Fingerprint, [u8; 32], u16, bool), LinkError> {
    let mut until = Until(socket, end);
    // `send` limits its portions itself.
    tls.set_buffer_limit(None);
    while tls.is_handshaking() {
        tls.complete_io(&mut until).map_err(|error| {
            match error.into() {
                // The other side hasn't proved yet who it is, so anybody could have sent this.
                LinkError::Refused => LinkError::Lost,
                error => error,
            }
        })?;
    }
    let key = tls.peer_certificates().and_then(|keys| keys.first());
    let key = key.and_then(|key| PublicKey::from_info(key));
    let other = key.ok_or(LinkError::NotRecognised)?.fingerprint();
    let binding =
        tls.export_keying_material([0; 32], b"EXPORTER-Freight-Commander-pairing", None)?;

    // The phone learns only from the first message whether the Mac has accepted its key.
    let mut bytes = Vec::new();
    tls.writer().write_all(&ours.encode())?;
    encrypted(tls, &mut bytes)?;
    until.write_all(&bytes)?;
    let mut frames = Frames::new(Hello::MAX);
    let mut buffer = [0; 4 * 1024];
    // The last bytes of the handshake can have come together with the first message.
    let mut has_ended = decrypt(tls, &[], &mut frames)?;
    let hello = loop {
        if let Some(body) = frames.next()? {
            break Hello::decode(body)?;
        }
        let count = if has_ended {
            0
        } else {
            until.read(&mut buffer)?
        };
        if count == 0 {
            return Err(LinkError::Lost);
        }
        has_ended = decrypt(tls, &buffer[..count], &mut frames)?;
    };
    let version = match ours.agree(hello) {
        Agreement::Version(version) => version,
        Agreement::UpdateThis => return Err(LinkError::UpdateThis),
        Agreement::UpdateOther => return Err(LinkError::UpdateOther),
    };
    Ok((frames, other, binding, version, hello.wants_to_pair()))
}

/// Gives the other side time to read why it was refused. If this side just closed the socket,
/// the system could throw that away together with the bytes that weren't read.
fn say_goodbye(socket: &TcpStream, end: Instant) {
    let _ = socket.shutdown(Shutdown::Write);
    read_the_rest(socket, end.min(Instant::now() + LINGERS));
}

/// Until the other side hangs up too.
fn read_the_rest(socket: &TcpStream, end: Instant) {
    let mut until = Until(socket, end);
    let mut buffer = [0; 4 * 1024];
    while let Ok(1..) = until.read(&mut buffer) {}
}

/// A connection between two devices that know each other.
#[derive(Debug)]
pub struct Link {
    /// Who the other side is.
    pub device: Fingerprint,
    /// The version of the messages that both sides use.
    pub version: u16,
    /// Sends messages.
    pub sender: Sender,
    /// Receives messages.
    pub receiver: Receiver,
}

impl Link {
    /// Returns the connection if the device isn't known.
    pub(crate) fn register(greeted: Box<Greeted>, devices: &Devices) -> Result<Self, Box<Greeted>> {
        if !devices.register(greeted.other, &greeted.wire) {
            return Err(greeted);
        }
        let mut frames = greeted.frames;
        frames.set_most(MAX_BODY);
        Ok(Self {
            device: greeted.other,
            version: greeted.version,
            sender: Sender(Arc::clone(&greeted.wire)),
            receiver: Receiver {
                wire: greeted.wire,
                frames,
                buffer: vec![0; PORTION].into(),
                has_ended: false,
                until: None,
                registered: Some((devices.clone(), greeted.other)),
            },
        })
    }
}

/// A connection to a device that isn't known yet. Only messages of up to 64 bytes are possible,
/// and only for three minutes.
pub struct Stranger {
    /// The key that the other side has proved. It says nothing about who that is.
    pub device: Fingerprint,
    /// The version of the messages that both sides use.
    pub version: u16,
    /// A secret that only the two ends of this connection have. If somebody is in the middle,
    /// each end has another one.
    pub binding: [u8; 32],
    sender: Sender,
    receiver: Receiver,
    /// On the Mac, which has only a few places for strangers.
    _place: Option<Place>,
}

impl fmt::Debug for Stranger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Nothing of the secret.
        f.write_str("Stranger")
    }
}

impl Stranger {
    pub(crate) fn new(greeted: Greeted, place: Option<Place>) -> Self {
        Self {
            device: greeted.other,
            version: greeted.version,
            binding: greeted.binding,
            sender: Sender(Arc::clone(&greeted.wire)),
            receiver: Receiver {
                wire: greeted.wire,
                frames: greeted.frames,
                buffer: vec![0; PORTION].into(),
                has_ended: false,
                until: Some(Instant::now() + STRANGER_STAYS),
                registered: None,
            },
            _place: place,
        }
    }

    /// Sends a message with its length in front.
    ///
    /// # Errors
    ///
    /// See [`LinkError`].
    pub fn send(&self, message: &[u8]) -> Result<(), LinkError> {
        self.sender.send(message)
    }

    /// Waits for the next message, and returns it without its length.
    ///
    /// # Errors
    ///
    /// See [`LinkError`].
    pub fn receive(&mut self) -> Result<Vec<u8>, LinkError> {
        self.receiver.receive()
    }

    /// The same connection, for sending from elsewhere or closing it.
    #[must_use]
    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    /// From now on, the connection lasts only for this time.
    pub(crate) fn limit(&mut self, time: Duration) {
        self.receiver.until = Some(Instant::now() + time);
    }
}

/// Connects the phone to a Mac that it knows.
///
/// # Errors
///
/// Returns [`LinkError::NotRecognised`] if it is another one, so the phone can try the next
/// address, and [`LinkError::Refused`] if that Mac doesn't know this phone any more.
pub fn connect(
    socket: TcpStream,
    key: Arc<dyn PrivateKey>,
    macs: &Devices,
    time: Duration,
) -> Result<Link, LinkError> {
    let tls = tls::client(key, Expected::KnownMac(macs.clone()))?;
    let greeted = greet(socket, tls, Hello::OURS, Instant::now() + time)?;
    Link::register(greeted, macs).map_err(|_| LinkError::NotRecognised)
}

/// Finds out for the phone which of the Macs that it knows is at an address. The Mac has to prove
/// its key, and the phone ends the connection before it shows its own.
///
/// # Errors
///
/// Returns [`LinkError::NotRecognised`] if it is none of them.
pub fn look(socket: TcpStream, macs: &Devices, time: Duration) -> Result<Fingerprint, LinkError> {
    let seen = Arc::new(OnceLock::new());
    let tls = tls::look(macs.clone(), Arc::clone(&seen))?;
    let end = Instant::now() + time;
    match (greet(socket, tls, Hello::OURS, end), seen.get()) {
        (_, Some(mac)) => Ok(*mac),
        (Err(error), None) => Err(error),
        (Ok(_), None) => Err(LinkError::NotRecognised),
    }
}

/// Connects the phone to a Mac to pair with it. The result is a [`Stranger`] even if the Mac is
/// known, because one of the two has asked for pairing.
///
/// # Errors
///
/// Returns [`LinkError::NotRecognised`] if it isn't the Mac with this code, and
/// [`LinkError::Refused`] if that Mac doesn't show the screen for pairing.
pub fn connect_to_pair(
    socket: TcpStream,
    key: Arc<dyn PrivateKey>,
    mac: WhichMac,
    time: Duration,
) -> Result<Stranger, LinkError> {
    let tls = tls::client(key, Expected::Mac(mac))?;
    let hello = Hello::OURS.to_pair();
    let greeted = greet(socket, tls, hello, Instant::now() + time)?;
    Ok(Stranger::new(*greeted, None))
}
