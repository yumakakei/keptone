// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host's streams, from which a state is read and into which one is written.

use crate::abi::{self, IBStream};
use crate::host::table;

/// How many bytes are asked for or given at once at the most.
const PIECE: usize = 1 << 16;

/// Reads a stream from where it is to its end, none where there is none or no memory for it.
///
/// # Safety
///
/// The pointer is null, or one to a stream of a host's.
pub(crate) unsafe fn read(stream: *mut IBStream) -> Option<Vec<u8>> {
    // SAFETY: the caller's.
    let read = unsafe { table(stream) }?.read?;
    let (mut text, mut piece) = (Vec::new(), vec![0_u8; PIECE]);
    loop {
        let mut taken = 0;
        let most = i32::try_from(piece.len()).unwrap_or(i32::MAX);
        // SAFETY: the host's stream, with room for so many bytes and for their number.
        let result = unsafe { read(stream.cast(), piece.as_mut_ptr().cast(), most, &raw mut taken) };
        let taken = usize::try_from(taken).ok().and_then(|taken| piece.get(..taken))?;
        text.try_reserve(taken.len()).ok()?;
        text.extend_from_slice(taken);
        // Some streams say at their end that nothing was read, and others that it was not done.
        if result != abi::OK || taken.is_empty() {
            return Some(text);
        }
    }
}

/// Writes bytes into a stream, in as many pieces as it takes, and says whether it took them all.
///
/// # Safety
///
/// The pointer is null, or one to a stream of a host's.
pub(crate) unsafe fn write(stream: *mut IBStream, mut bytes: &[u8]) -> bool {
    // SAFETY: the caller's.
    let Some(write) = (unsafe { table(stream) }).and_then(|table| table.write) else {
        return false;
    };
    while !bytes.is_empty() {
        let piece = &bytes[..bytes.len().min(PIECE)];
        let mut written = 0;
        let count = i32::try_from(piece.len()).unwrap_or(i32::MAX);
        // SAFETY: the host's stream, and so many bytes, which it only reads.
        let result = unsafe { write(stream.cast(), piece.as_ptr().cast_mut().cast(), count, &raw mut written) };
        // None written is no end that a stream has, and would be tried for ever.
        match usize::try_from(written).ok().filter(|&written| written > 0) {
            Some(written) if result == abi::OK => bytes = bytes.get(written..).unwrap_or(&[]),
            _ => return false,
        }
    }
    true
}
