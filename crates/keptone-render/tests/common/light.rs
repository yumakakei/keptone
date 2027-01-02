// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The light of a display's codes, for the tests of the renderers.

/// The code of a light by sRGB's law, and which part of the way to the next one the
/// light has gone.
pub fn code(light: f64) -> f64 {
    let light = light.clamp(0.0, 1.0);
    255.0
        * if light <= 0.003_130_8 {
            12.92 * light
        } else {
            1.055 * light.powf(1.0 / 2.4) - 0.055
        }
}

/// The codes of a pixel's red, green and blue.
pub fn channels(pixel: u32) -> [f64; 3] {
    assert_eq!(pixel >> 24, 255);
    [16, 8, 0].map(|shift| f64::from(pixel >> shift & 255))
}

/// How much light a code is wide at a light, no less than it is anywhere up to the next code.
pub fn width(light: f64) -> f64 {
    let next = (code(light) + 1.0) / 255.0;
    (if next <= 0.040_45 {
        1.0 / 12.92
    } else {
        2.4 / 1.055 * ((next + 0.055) / 1.055).powf(1.4)
    }) / 255.0
}
