// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The order of an identifier's bytes and the numbers of the results on Windows, where they are
//! those of COM.

/// The bytes of an identifier's four words: the first word from its lowest byte on, and the two
/// halves of the second one after the other, each from its lowest.
pub(super) const fn bytes([a, b, c, d]: [u32; 4]) -> [u8; 16] {
    let (a, b, c, d) = (
        a.to_le_bytes(),
        b.rotate_left(16).to_le_bytes(),
        c.to_be_bytes(),
        d.to_be_bytes(),
    );
    [
        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1], d[2], d[3],
    ]
}

pub(super) const NO_INTERFACE: u32 = 0x8000_4002;
pub(super) const INVALID_ARGUMENT: u32 = 0x8007_0057;
pub(super) const NOT_IMPLEMENTED: u32 = 0x8000_4001;
pub(super) const INTERNAL_ERROR: u32 = 0x8000_4005;
pub(super) const NOT_INITIALIZED: u32 = 0x8000_ffff;
pub(super) const OUT_OF_MEMORY: u32 = 0x8007_000e;
