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
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ferry_link::{
    Devices, Door, Fingerprint, KeyError, KeyStore, Limits, Link, Met, PrivateKey, SoftwareKey,
    connect,
};
use ferry_messages::{Frames, HEADER, MAX_BODY};
use zeroize::Zeroizing;

type Anything<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

const TIME: Duration = Duration::from_secs(10);
/// So much is sent at once.
const BLOCK: usize = 256 * 1024;
/// How many small files there are, and their size.
const FILES: u32 = 1_000;
const FILE: u32 = 100_000;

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
                        return Err("the other side has gone".into());
                    }
                    frames.push(&bytes[..count]);
                }
            }
            Self::Encrypted(link) => Ok(link.receiver.receive()?),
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

/// Answers one phone until it goes.
fn answer(mut pipe: Pipe, key: &dyn PrivateKey, phones: &Devices) -> Anything {
    let noise = noise(BLOCK);
    let mut received = 0_u64;
    while let Ok(body) = pipe.receive() {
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
                phones.add(Fingerprint::new(phone.try_into()?));
                pipe.send(&message(KEY, key.public_key().fingerprint().as_bytes())?)?;
            }
            _ => return Err("the other side said something unknown".into()),
        }
    }
    Ok(())
}

fn mac(port: u16) -> Anything {
    let key: Arc<dyn PrivateKey> = SoftwareKey::load_or_make(&Nowhere::default())?;
    let phones = Devices::default();
    let door = Door::new(Arc::clone(&key), phones.clone(), Limits::default())?;
    let plain = TcpListener::bind(("0.0.0.0", port))?;
    let encrypted = TcpListener::bind(("0.0.0.0", port + 1))?;
    println!("Ready.");
    thread::scope(|scope| {
        scope.spawn(|| {
            for socket in encrypted.incoming().flatten() {
                let Ok(visitor) = door.enter(socket) else {
                    continue;
                };
                let (key, phones) = (&key, &phones);
                scope.spawn(move || {
                    if let Ok(Met::Known(link)) = visitor.meet() {
                        report(answer(Pipe::Encrypted(link.into()), &**key, phones));
                    }
                });
            }
        });
        for socket in plain.incoming().flatten() {
            let (key, phones) = (&key, &phones);
            scope.spawn(move || {
                report(Pipe::plain(socket).and_then(|pipe| answer(pipe, &**key, phones)));
            });
        }
    });
    Ok(())
}

fn report(result: Anything) {
    if let Err(error) = result {
        eprintln!("{error}");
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

/// Asks for `count` blocks, and for `ahead` of them before the first one is there.
fn ask(pipe: &mut Pipe, count: u32, length: u32, ahead: u32) -> Anything<u64> {
    let request = message(SEND, &length.to_be_bytes())?;
    let mut bytes = 0;
    for _ in 0..ahead.min(count) {
        pipe.send(&request)?;
    }
    for number in 0..count {
        bytes += u64::try_from(pipe.receive()?.len() - 1)?;
        if number + ahead < count {
            pipe.send(&request)?;
        }
    }
    Ok(bytes)
}

fn to_phone(pipe: &mut Pipe, time: Duration) -> Anything<f64> {
    let length = u32::try_from(BLOCK)?;
    let start = Instant::now();
    let mut bytes = 0;
    while start.elapsed() < time {
        bytes += ask(pipe, 64, length, 16)?;
    }
    Ok(speed(bytes, start.elapsed()))
}

/// How long a short question and its answer take, in milliseconds: usually, and for the slowest
/// of twenty.
fn round_trips(pipe: &mut Pipe) -> Anything<(f64, f64)> {
    let mut times = Vec::new();
    for _ in 0..300 {
        let start = Instant::now();
        ask(pipe, 1, 100, 1)?;
        times.push(start.elapsed().as_secs_f64() * 1_000.0);
    }
    times.sort_by(f64::total_cmp);
    Ok((times[times.len() / 2], times[times.len() * 95 / 100]))
}

fn small_files(pipe: &mut Pipe, ahead: u32) -> Anything<f64> {
    let start = Instant::now();
    let bytes = ask(pipe, FILES, FILE, ahead)?;
    Ok(speed(bytes, start.elapsed()))
}

fn middle(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or_default()
}

fn phone(address: IpAddr, port: u16, rounds: usize, time: Duration) -> Anything {
    let key: Arc<dyn PrivateKey> = SoftwareKey::load_or_make(&Nowhere::default())?;
    let open = |port| TcpStream::connect_timeout(&SocketAddr::new(address, port), TIME);
    let mut plain = Pipe::plain(open(port)?)?;
    plain.send(&message(KEY, key.public_key().fingerprint().as_bytes())?)?;
    let mac = Fingerprint::new(plain.receive()?.get(1..).ok_or("no key")?.try_into()?);
    let link = connect(open(port + 1)?, key, &Devices::new([mac]), TIME)?;
    let mut encrypted = Pipe::Encrypted(link.into());

    // One after the other in every round, because a network changes all the time.
    let mut lines = vec![Vec::new(); 8];
    for round in 1..=rounds {
        eprintln!("Round {round} of {rounds}…");
        for (index, pipe) in [&mut plain, &mut encrypted].into_iter().enumerate() {
            lines[index].push(to_mac(pipe, time)?);
            lines[2 + index].push(to_phone(pipe, time)?);
            lines[4 + index].push(round_trips(pipe)?.0);
        }
        lines[6].push(small_files(&mut encrypted, 1)?);
        lines[7].push(small_files(&mut encrypted, 8)?);
    }
    let slowest = round_trips(&mut encrypted)?.1;
    let mut values = lines.into_iter().map(middle);
    let mut next = || values.next().unwrap_or_default();
    println!("| What | Without encryption | As in the app |\n|---|---|---|");
    println!("| Phone to Mac, MB/s | {:.1} | {:.1} |", next(), next());
    println!("| Mac to phone, MB/s | {:.1} | {:.1} |", next(), next());
    println!(
        "| Question and answer, ms | {:.1} | {:.1} |",
        next(),
        next()
    );
    println!("| The slowest of 20, ms | | {slowest:.1} |");
    println!(
        "| {FILES} files of 100 kB, one at a time, MB/s | | {:.1} |",
        next()
    );
    println!("| The same, 8 at a time, MB/s | | {:.1} |", next());
    Ok(())
}

fn main() -> Anything {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["mac", port] => mac(port.parse()?),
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
