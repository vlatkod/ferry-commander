// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What is in the code that the phone scans.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use zeroize::Zeroizing;

const START: &str = "FRGT1:";
/// The letters of Base32 (RFC 4648). A code with only these and capital letters is small.
const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
/// The most addresses in one code, and the most bytes that they take. More would make the code
/// too large for a terminal.
const MAX_ADDRESSES: usize = 4;
const MAX_ADDRESS_BYTES: usize = 24;

/// The code on the screen of the Mac: where it is, how to recognise it, and a key for one use.
///
/// Whoever has it can ask to be paired, so don't log or store it.
#[derive(Clone)]
pub struct Code {
    /// Where the Mac may be reached. The phone tries all of them.
    pub addresses: Vec<SocketAddr>,
    pub(super) key: Zeroizing<[u8; 16]>,
    /// The first 128 bits of the fingerprint.
    pub(super) mac: [u8; 16],
}

impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Code(…)")
    }
}

/// Whether a phone could reach a Mac there.
pub(super) fn is_useful(address: &IpAddr) -> bool {
    let is_local = match address {
        IpAddr::V4(address) => address.is_broadcast(),
        // It works only together with the name of a network interface, which each device calls
        // differently.
        IpAddr::V6(address) => address.is_unicast_link_local(),
    };
    // An IPv4 address has only one form here.
    *address == address.to_canonical()
        && !is_local
        && !address.is_unspecified()
        && !address.is_multicast()
        && !address.is_loopback()
}

impl Code {
    /// Leaves out addresses that don't fit or aren't useful, so put the best one first.
    pub(super) fn new(addresses: &[IpAddr], port: u16, key: [u8; 16], mac: [u8; 16]) -> Self {
        let mut bytes = 0;
        let useful = addresses.iter().filter(|address| is_useful(address));
        let fitting = useful.filter(|address| {
            let size = if address.is_ipv4() { 5 } else { 17 };
            let fits = bytes + size <= MAX_ADDRESS_BYTES;
            bytes += if fits { size } else { 0 };
            fits
        });
        let fitting = fitting.map(|address| SocketAddr::new(*address, port));
        Self {
            addresses: fitting.take(MAX_ADDRESSES).collect(),
            key: Zeroizing::new(key),
            mac,
        }
    }

    /// The text of the code. It is no link, so only the scanner in the app reads it.
    #[must_use]
    pub fn text(&self) -> Zeroizing<String> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(64));
        let port = self.addresses.first().map_or(0, SocketAddr::port);
        bytes.extend(port.to_be_bytes());
        bytes.extend(*self.key);
        bytes.extend(self.mac);
        for address in &self.addresses {
            match address.ip() {
                IpAddr::V4(address) => {
                    bytes.push(4);
                    bytes.extend(address.octets());
                }
                IpAddr::V6(address) => {
                    bytes.push(6);
                    bytes.extend(address.octets());
                }
            }
        }
        let mut text = Zeroizing::new(String::with_capacity(128));
        text.push_str(START);
        for group in bytes.chunks(5) {
            let mut bits = [0; 8];
            bits[..group.len()].copy_from_slice(group);
            let bits = u64::from_be_bytes(bits) >> 24;
            for at in 0..(group.len() * 8).div_ceil(5) {
                let letter = usize::try_from((bits >> (35 - 5 * at)) & 31).unwrap_or(0);
                text.push(char::from(LETTERS[letter]));
            }
        }
        text
    }

    /// Reads what the scanner has found. Returns `None` if it is any other code.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let letters = text.strip_prefix(START)?;
        if letters.len() > 128 {
            return None;
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(80));
        let (mut bits, mut count) = (0_u32, 0);
        for letter in letters.bytes() {
            let value = LETTERS.iter().position(|other| *other == letter)?;
            bits = (bits << 5) | u32::try_from(value).ok()?;
            count += 5;
            if count >= 8 {
                count -= 8;
                bytes.push(u8::try_from((bits >> count) & 0xff).ok()?);
            }
            bits &= (1 << count) - 1;
        }
        // There is only one way to write a code.
        if bits != 0 || count >= 5 {
            return None;
        }
        let (port, rest) = bytes.split_first_chunk()?;
        let (key, rest) = rest.split_first_chunk()?;
        let (mac, mut rest) = rest.split_first_chunk()?;
        let port = u16::from_be_bytes(*port);
        let mut addresses = Vec::new();
        while let Some((kind, address)) = rest.split_first() {
            let address: IpAddr = match kind {
                4 => {
                    let (address, left) = address.split_first_chunk::<4>()?;
                    rest = left;
                    Ipv4Addr::from(*address).into()
                }
                6 => {
                    let (address, left) = address.split_first_chunk::<16>()?;
                    rest = left;
                    Ipv6Addr::from(*address).into()
                }
                _ => return None,
            };
            if !is_useful(&address) {
                return None;
            }
            addresses.push(SocketAddr::new(address, port));
        }
        let is_valid = port != 0 && (1..=MAX_ADDRESSES).contains(&addresses.len());
        is_valid.then_some(Self {
            addresses,
            key: Zeroizing::new(*key),
            mac: *mac,
        })
    }

    /// The black squares of the QR code, line by line, without the white border of four squares
    /// that it needs around it. Returns `None` if there is no address.
    #[cfg(not(target_os = "android"))]
    #[must_use]
    pub fn squares(&self) -> Option<Vec<Vec<bool>>> {
        use qrcodegen::{QrCode, QrCodeEcc};
        if self.addresses.is_empty() {
            return None;
        }
        // Screens have no dirt or scratches, so the least correction is enough.
        let code = QrCode::encode_text(&self.text(), QrCodeEcc::Low).ok()?;
        let line = |y| (0..code.size()).map(|x| code.get_module(x, y)).collect();
        Some((0..code.size()).map(line).collect())
    }
}
