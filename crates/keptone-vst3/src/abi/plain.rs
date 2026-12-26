// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The order of an identifier's bytes and the numbers of the results on every system but Windows.

/// The bytes of an identifier's four words, each from its highest on.
pub(super) const fn bytes([a, b, c, d]: [u32; 4]) -> [u8; 16] {
    let (a, b, c, d) = (a.to_be_bytes(), b.to_be_bytes(), c.to_be_bytes(), d.to_be_bytes());
    [
        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1], d[2], d[3],
    ]
}

pub(super) const NO_INTERFACE: u32 = u32::MAX;
pub(super) const INVALID_ARGUMENT: u32 = 2;
pub(super) const NOT_IMPLEMENTED: u32 = 3;
pub(super) const INTERNAL_ERROR: u32 = 4;
pub(super) const NOT_INITIALIZED: u32 = 5;
pub(super) const OUT_OF_MEMORY: u32 = 6;
