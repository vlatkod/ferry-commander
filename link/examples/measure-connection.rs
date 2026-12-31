// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Measures the network between a phone and a Mac, once as it is and once with the encryption of
//! Freight Commander. It sends only generated data, reads no files, and is never in a release.
//! `scripts/measure-connection.sh` runs both sides.
//!
//! The two sides tell each other their keys without a check. That is only good enough here,
//! because nothing that they send is a secret.

use std::error::Error;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{
    Devices, Door, Fingerprint, KeyError, KeyStore, Limits, Link, LinkError, Met, PrivateKey,
    SoftwareKey, connect,
};
use ferry_messages::{Frames, HEADER, MAX_BODY};
use zeroize::Zeroizing;

type Anything<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

const TIME: Duration = Duration::from_secs(10);
/// So much is sent at once.
const BLOCK: usize = 256 * 1024;
/// The size of a small file.
const FILE: usize = 100_000;
/// The Mac's side ends by itself then, in case nobody ends it.
const LONGEST: Duration = Duration::from_mins(20);

// The first byte of a message says what it is.
const KEY: u8 = b'k';
const DATA: u8 = b'd';
const COUNT: u8 = b'c';
const SEND: u8 = b's';

/// Keeps the key only in memory.
#[derive(Default)]
struct Nowhere(Mutex<Option<Vec<u8>>>);

impl KeyStore for Nowhere {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        let key = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(key.clone().map(Zeroizing::new))
    }

    fn store_first(&self, key: &[u8]) -> Result<bool, KeyError> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(key.to_vec());
        Ok(true)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the other side has gone")]
struct Gone;

/// A connection with or without encryption. Both send the same messages.
enum Pipe {
    Plain(TcpStream, Frames),
    Encrypted(Box<Link>),
}

impl Pipe {
    fn plain(socket: TcpStream) -> Anything<Self> {
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(Duration::from_secs(30)))?;
        socket.set_write_timeout(Some(Duration::from_secs(30)))?;
        Ok(Self::Plain(socket, Frames::new(MAX_BODY)))
    }

    /// Sends a message that begins with its length.
    fn send(&mut self, message: &[u8]) -> Anything {
        match self {
            Self::Plain(socket, _) => socket.write_all(message)?,
            Self::Encrypted(link) => link.sender.send(message)?,
        }
        Ok(())
    }

    fn receive(&mut self) -> Anything<Vec<u8>> {
        match self {
            Self::Plain(socket, frames) => {
                let mut bytes = vec![0; 64 * 1024];
                loop {
                    if let Some(body) = frames.next()? {
                        return Ok(body.to_vec());
                    }
                    let count = socket.read(&mut bytes)?;
                    if count == 0 {
                        return Err(Gone.into());
                    }
                    frames.push(&bytes[..count]);
                }
            }
            Self::Encrypted(link) => Ok(link.receiver.receive()?),
        }
    }
}

impl Drop for Pipe {
    /// Otherwise the other side would say that the connection was lost.
    fn drop(&mut self) {
        if let Self::Encrypted(link) = self {
            link.sender.end();
        }
    }
}

fn message(kind: u8, content: &[u8]) -> Anything<Vec<u8>> {
    let length = u32::try_from(content.len() + 1)?;
    let mut message = Vec::with_capacity(HEADER + content.len() + 1);
    message.extend_from_slice(&length.to_be_bytes());
    message.push(kind);
    message.extend_from_slice(content);
    Ok(message)
}

/// Bytes that can't be made smaller, in case something on the way tries to.
fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut bytes = Vec::with_capacity(length + 8);
    while bytes.len() < length {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(length);
    bytes
}

/// The key of this Mac, and the only phone that it knows.
struct Keys {
    mac: Arc<dyn PrivateKey>,
    phones: Devices,
    has_phone: AtomicBool,
}

/// Answers one phone until it goes.
fn answer(mut pipe: Pipe, keys: &Keys) -> Anything {
    let noise = noise(BLOCK);
    let mut received = 0_u64;
    loop {
        let body = match pipe.receive() {
            Ok(body) => body,
            // The phone opens a new connection for every measurement.
            Err(error) if has_ended(&*error) => return Ok(()),
            Err(error) => return Err(error),
        };
        match body.split_first() {
            Some((&DATA, data)) => received += u64::try_from(data.len())?,
            Some((&COUNT, _)) => {
                pipe.send(&message(COUNT, &received.to_be_bytes())?)?;
                received = 0;
            }
            Some((&SEND, length)) => {
                let length = usize::try_from(u32::from_be_bytes(length.try_into()?))?;
                let data = noise.get(..length).ok_or("too much was asked for")?;
                pipe.send(&message(DATA, data)?)?;
            }
            // Only over the plain connection, so that the encrypted one can begin.
            Some((&KEY, phone)) if matches!(pipe, Pipe::Plain(..)) => {
                if keys.has_phone.swap(true, Ordering::SeqCst) {
                    return Err("another phone wanted to be measured too".into());
                }
                keys.phones.add(Fingerprint::new(phone.try_into()?));
                pipe.send(&message(
                    KEY,
                    keys.mac.public_key().fingerprint().as_bytes(),
                )?)?;
            }
            _ => return Err("the other side said something unknown".into()),
        }
    }
}

fn has_ended(error: &(dyn Error + Send + Sync + 'static)) -> bool {
    matches!(error.downcast_ref(), Some(LinkError::Ended)) || error.is::<Gone>()
}

fn mac(address: IpAddr, port: u16) -> Anything {
    let keys = Keys {
        mac: SoftwareKey::load_or_make(&Nowhere::default())?,
        phones: Devices::default(),
        has_phone: AtomicBool::new(false),
    };
    let door = Door::new(
        Arc::clone(&keys.mac),
        keys.phones.clone(),
        Limits::default(),
    )?;
    let plain = TcpListener::bind((address, port))?;
    let encrypted = TcpListener::bind((address, port + 1))?;
    thread::spawn(|| {
        thread::sleep(LONGEST);
        std::process::exit(1);
    });
    println!("Ready.");
    thread::scope(|scope| {
        let (keys, door, encrypted) = (&keys, &door, &encrypted);
        scope.spawn(move || {
            for socket in encrypted.incoming().flatten() {
                let Ok(visitor) = door.enter(socket) else {
                    continue;
                };
                scope.spawn(move || match visitor.meet() {
                    Ok(Met::Known(link)) => report(answer(Pipe::Encrypted(link.into()), keys)),
                    Ok(Met::Stranger(_)) => report(Err("somebody else has connected".into())),
                    Err(error) => report(Err(error.into())),
                });
            }
        });
        for socket in plain.incoming().flatten() {
            scope.spawn(move || {
                report(Pipe::plain(socket).and_then(|pipe| answer(pipe, keys)));
            });
        }
    });
    Ok(())
}

fn report(result: Anything) {
    if let Err(error) = result {
        eprintln!("On the Mac: {error}");
    }
}

/// Bytes in one second, as megabytes.
fn speed(bytes: u64, time: Duration) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "it is rounded anyway")]
    let bytes = bytes as f64;
    bytes / 1_000_000.0 / time.as_secs_f64()
}

fn to_mac(pipe: &mut Pipe, time: Duration) -> Anything<f64> {
    let data = message(DATA, &noise(BLOCK))?;
    let start = Instant::now();
    while start.elapsed() < time {
        pipe.send(&data)?;
    }
    // Only what has arrived counts.
    pipe.send(&message(COUNT, &[])?)?;
    let answer = pipe.receive()?;
    let bytes = answer.get(1..).ok_or("no number")?.try_into()?;
    Ok(speed(u64::from_be_bytes(bytes), start.elapsed()))
}

/// Asks again and again, with `ahead` questions on the way at the same time. Returns how many
/// answers have come in one second.
fn ask(pipe: &mut Pipe, question: &[u8], ahead: u32, time: Duration) -> Anything<f64> {
    let start = Instant::now();
    for _ in 0..ahead {
        pipe.send(question)?;
    }
    let (mut waiting, mut answers) = (ahead, 0_u32);
    while waiting > 0 {
        pipe.receive()?;
        answers += 1;
        if start.elapsed() < time {
            pipe.send(question)?;
        } else {
            waiting -= 1;
        }
    }
    Ok(f64::from(answers) / start.elapsed().as_secs_f64())
}

/// Asks for data of this length.
fn wants(length: usize) -> Anything<Vec<u8>> {
    message(SEND, &u32::try_from(length)?.to_be_bytes())
}

/// Sends a file, and asks whether it has arrived.
fn brings(length: usize) -> Anything<Vec<u8>> {
    let mut question = message(DATA, &noise(length))?;
    question.extend(message(COUNT, &[])?);
    Ok(question)
}

/// The speed for files of this length, in megabytes in one second.
fn files(
    pipe: &mut Pipe,
    question: &[u8],
    length: usize,
    ahead: u32,
    time: Duration,
) -> Anything<f64> {
    let length = u32::try_from(length)?;
    Ok(ask(pipe, question, ahead, time)? * f64::from(length) / 1_000_000.0)
}

/// How long each short question and its answer take, in milliseconds.
fn round_trips(pipe: &mut Pipe) -> Anything<Vec<f64>> {
    let question = wants(100)?;
    let mut times = Vec::new();
    for _ in 0..200 {
        let start = Instant::now();
        pipe.send(&question)?;
        pipe.receive()?;
        times.push(start.elapsed().as_secs_f64() * 1_000.0);
    }
    Ok(times)
}

/// The value in the middle, or at another place between 0 and 100.
fn at(values: &mut [f64], percent: usize) -> f64 {
    values.sort_by(f64::total_cmp);
    let index = values.len().saturating_sub(1) * percent / 100;
    values.get(index).copied().unwrap_or_default()
}

/// The middle, the lowest and the highest.
fn shown(values: &mut [f64]) -> String {
    let (low, middle, high) = (at(values, 0), at(values, 50), at(values, 100));
    format!("{middle:.1} ({low:.1} to {high:.1})")
}

/// One column of the result.
#[derive(Default)]
struct Column {
    to_mac: Vec<f64>,
    to_phone: Vec<f64>,
    trips: Vec<f64>,
    /// To the Mac and to the phone, each with one and with eight at a time.
    small: [[Vec<f64>; 2]; 2],
}

struct Way {
    address: IpAddr,
    port: u16,
    key: Arc<dyn PrivateKey>,
    macs: Devices,
}

impl Way {
    /// A new connection for each measurement: one that waits for long would be taken for lost.
    fn open(&self, is_encrypted: bool) -> Anything<Pipe> {
        let port = self.port + u16::from(is_encrypted);
        let socket = TcpStream::connect_timeout(&SocketAddr::new(self.address, port), TIME)?;
        if !is_encrypted {
            return Pipe::plain(socket);
        }
        let link = connect(socket, Arc::clone(&self.key), &self.macs, TIME)?;
        Ok(Pipe::Encrypted(link.into()))
    }

    fn measure(
        &self,
        column: &mut Column,
        is_encrypted: bool,
        turned: bool,
        time: Duration,
    ) -> Anything {
        let open = || self.open(is_encrypted);
        column.to_mac.push(to_mac(&mut open()?, time)?);
        let block = files(&mut open()?, &wants(BLOCK)?, BLOCK, 16, time)?;
        column.to_phone.push(block);
        column.trips.extend(round_trips(&mut open()?)?);
        for (question, results) in [brings(FILE)?, wants(FILE)?].iter().zip(&mut column.small) {
            let mut ways = [(1, 0), (8, 1)];
            if turned {
                ways.reverse();
            }
            for (ahead, index) in ways {
                results[index].push(files(&mut open()?, question, FILE, ahead, time / 2)?);
            }
        }
        Ok(())
    }
}

fn phone(address: IpAddr, port: u16, rounds: usize, time: Duration) -> Anything {
    let mut way = Way {
        address,
        port,
        key: SoftwareKey::load_or_make(&Nowhere::default())?,
        macs: Devices::default(),
    };
    let mut plain = way.open(false)?;
    let key = way.key.public_key().fingerprint();
    plain.send(&message(KEY, key.as_bytes())?)?;
    let mac = plain.receive()?.get(1..).ok_or("no key")?.try_into()?;
    way.macs = Devices::new([Fingerprint::new(mac)]);
    // Wi-Fi needs a moment until it is fast.
    to_mac(&mut plain, time / 3)?;
    drop(plain);

    let mut columns = [Column::default(), Column::default()];
    for round in 1..=rounds {
        eprintln!("Round {round} of {rounds}…");
        // Not always the same one first, because phones become warm.
        let turned = round % 2 == 0;
        for is_encrypted in [turned, !turned] {
            let column = &mut columns[usize::from(is_encrypted)];
            way.measure(column, is_encrypted, turned, time)?;
        }
    }
    println!(
        "The middle of {rounds} rounds, and the lowest and highest. MB/s, if nothing else is said.\n"
    );
    println!("| What | Without encryption | As in the app |\n|---|---|---|");
    let line = |what: &str, mut values: [Vec<f64>; 2]| {
        let [plain, encrypted] = values.each_mut().map(|values| shown(values));
        println!("| {what} | {plain} | {encrypted} |");
    };
    line("Phone to Mac", columns.each_ref().map(|c| c.to_mac.clone()));
    line(
        "Mac to phone",
        columns.each_ref().map(|c| c.to_phone.clone()),
    );
    for (direction, to) in ["Phone to Mac", "Mac to phone"].into_iter().enumerate() {
        for (index, many) in ["one", "8"].into_iter().enumerate() {
            let what = format!("{to}, files of 100 kB, {many} at a time");
            line(
                &what,
                columns
                    .each_ref()
                    .map(|c| c.small[direction][index].clone()),
            );
        }
    }
    let [plain, encrypted] = columns.each_mut().map(|column| {
        let trips = &mut column.trips;
        format!("{:.1}, {:.1}", at(trips, 50), at(trips, 95))
    });
    println!("| Question and answer in ms: usual, slowest of 20 | {plain} | {encrypted} |");
    Ok(())
}

fn main() -> Anything {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["mac", address, port] => mac(address.parse()?, port.parse()?),
        ["phone", address, port] => phone(address.parse()?, port.parse()?, 3, TIME),
        // To see whether it works at all.
        ["phone", address, port, "--quick"] => phone(
            address.parse()?,
            port.parse()?,
            1,
            Duration::from_millis(300),
        ),
        _ => Err("Use scripts/measure-connection.sh, which starts both sides.".into()),
    }
}
