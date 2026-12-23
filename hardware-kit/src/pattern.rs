// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The contents of the test files. They look random, but every byte follows from its
//! position. So a copy is checked byte by byte without keeping the original, also when
//! only a part of it was read.

use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;

const BLOCK: usize = 256 * 1024;

/// Eight bytes of the file, by their number. This is `SplitMix64`, in which every number
/// gives an unrelated result, so swapped or repeated blocks are noticed.
fn word(index: u64) -> [u8; 8] {
    let mut z = index.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)).to_le_bytes()
}

/// Fills `buffer` with what a test file has at this position.
fn fill(position: u64, buffer: &mut [u8]) {
    let skip = usize::try_from(position % 8).unwrap_or(0);
    let mut index = position / 8;
    let first = word(index);
    let (head, rest) = buffer.split_at_mut(buffer.len().min((8 - skip) % 8));
    head.copy_from_slice(&first[skip..][..head.len()]);
    if skip > 0 {
        index += 1;
    }
    for piece in rest.chunks_mut(8) {
        piece.copy_from_slice(&word(index)[..piece.len()]);
        index += 1;
    }
}

/// Whether these bytes are the ones that a test file has at this position.
pub fn is_intact(position: u64, bytes: &[u8]) -> bool {
    let mut expected = vec![0; BLOCK.min(bytes.len())];
    let mut position = position;
    bytes.chunks(BLOCK).all(|piece| {
        let expected = &mut expected[..piece.len()];
        fill(position, expected);
        position += piece.len() as u64;
        expected == piece
    })
}

/// Creates a test file. Stops early if `stop` says so.
pub fn create(path: &Path, size: u64, stop: impl Fn() -> bool) -> io::Result<()> {
    let mut file = BufWriter::with_capacity(BLOCK, File::create_new(path)?);
    let mut buffer = vec![0; BLOCK];
    let mut position = 0;
    while position < size && !stop() {
        let length = usize::try_from(size - position).map_or(BLOCK, |left| left.min(BLOCK));
        fill(position, &mut buffer[..length]);
        file.write_all(&buffer[..length])?;
        position += length as u64;
    }
    file.into_inner().map_err(io::IntoInnerError::into_error)?;
    Ok(())
}

/// Whether a file is a complete test file of this size. `None` if it was stopped.
pub fn check(path: &Path, size: u64, stop: impl Fn() -> bool) -> io::Result<Option<bool>> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != size {
        return Ok(Some(false));
    }
    let mut buffer = vec![0; BLOCK];
    let mut position = 0;
    loop {
        if stop() {
            return Ok(None);
        }
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(Some(position == size));
        }
        if !is_intact(position, &buffer[..read]) {
            return Ok(Some(false));
        }
        position += read as u64;
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::FileExt;

    use super::*;

    #[test]
    fn every_part_is_recognised_at_its_own_place_only() {
        let mut whole = vec![0; 100];
        fill(0, &mut whole);
        for start in 0..20 {
            for end in start..40 {
                let position = start as u64;
                assert!(is_intact(position, &whole[start..end]));
                assert!(end - start < 4 || !is_intact(position + 8, &whole[start..end]));
            }
        }
    }

    #[test]
    fn one_changed_byte_or_a_missing_end_is_noticed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        let size = 2 * BLOCK as u64 + 5;
        create(&path, size, || false).unwrap();
        let check = || check(&path, size, || false).unwrap();
        assert_eq!(check(), Some(true));

        let file = File::options().write(true).read(true).open(&path).unwrap();
        let mut byte = [0];
        file.read_exact_at(&mut byte, size - 1).unwrap();
        file.write_all_at(&[!byte[0]], size - 1).unwrap();
        assert_eq!(check(), Some(false));
        file.write_all_at(&byte, size - 1).unwrap();
        assert_eq!(check(), Some(true));
        file.set_len(size - 1).unwrap();
        assert_eq!(check(), Some(false));
    }

    #[test]
    fn checking_can_be_stopped() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        create(&path, 10, || false).unwrap();
        assert_eq!(check(&path, 10, || true).unwrap(), None);
    }
}
