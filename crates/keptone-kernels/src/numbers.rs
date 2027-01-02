// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The numbers that the kernels take from memory, by whose places they know them.

use crate::turns::{COSINE, COSINE_16, ROWS, SINE, SINE_16, SIXTEENTHS};

/// What a phase in turns has been added to has the nearest 128th of a turn in its lowest bits: 1.5·2⁴⁵, in whose binade the
/// numbers are so far apart.
pub const SHIFT: f64 = f64::from_bits(((1023 + 45) << 52) | (1 << 51));

/// The same of 16ths of a turn, 1.5·2⁴⁸.
const SHIFT_16: f64 = f64::from_bits(((1023 + 48) << 52) | (1 << 51));

/// All of them, from a cache line on. A constant is there four times over, for a vector of 256 bits to read.
#[repr(C, align(64))]
pub struct Numbers {
    constants: [[f64; 4]; 8],
    /// The sine's table of 128ths of a turn.
    pub rows: [[f64; 4]; 128],
    /// That of 16ths, by columns.
    sixteenths: [[f64; 16]; 4],
    /// The polynomials that go with the latter, and its shift.
    wide: [f64; 11],
}

const _: () = assert!(
    core::mem::offset_of!(Numbers, rows) == 256
        && core::mem::offset_of!(Numbers, sixteenths) == 4352
        && core::mem::offset_of!(Numbers, wide) == 4864,
    "the places that the kernels know"
);

/// The bits that are left of 32 times a row's number, its place in the table.
const ROW: f64 = f64::from_bits(127 * 32);

/// The numbers.
pub static NUMBERS: Numbers = Numbers {
    constants: [
        [SHIFT; 4],
        [ROW; 4],
        [COSINE[2]; 4],
        [COSINE[1]; 4],
        [COSINE[0]; 4],
        [SINE[2]; 4],
        [SINE[1]; 4],
        [SINE[0]; 4],
    ],
    rows: ROWS,
    sixteenths: SIXTEENTHS,
    wide: [
        COSINE_16[0],
        COSINE_16[1],
        COSINE_16[2],
        COSINE_16[3],
        COSINE_16[4],
        SINE_16[0],
        SINE_16[1],
        SINE_16[2],
        SINE_16[3],
        SINE_16[4],
        SHIFT_16,
    ],
};
