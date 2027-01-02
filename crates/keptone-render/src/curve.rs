// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/srgb_curve.py; do not edit it by hand.

//! sRGB's curve above its line as a polynomial in the light's eighth root.

/// From the constant on; from the curve it lies 0.00068 of a code at the furthest.
pub(crate) const CURVE: [f32; 5] = [
    f32::from_bits(0xbd84_e269), // -0.0648849681
    f32::from_bits(0x3da5_2518), // 0.080637157
    f32::from_bits(0xbe98_2f99), // -0.297238141
    f32::from_bits(0x3f8c_30be), // 1.09523749
    f32::from_bits(0x3e3e_b87b), // 0.186250612
];
