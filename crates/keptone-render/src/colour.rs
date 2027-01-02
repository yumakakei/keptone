// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Colours as amounts of light (docs/DESIGN.md §8.3).
//!
//! A theme gives a colour by sRGB's codes, which are no amounts of light: two
//! colours that share a pixel give it the sum of their light by their areas, and
//! only on amounts of light is that sum right. So a scene holds light, and what
//! is seen is coded again once everything in a pixel has been added up.

use crate::curve::CURVE;
use keptone_math::{exp2, log2};

/// A colour as light, 0 to 1 a channel, red, green and blue already multiplied
/// by the opacity that follows them: what covers a pixel wholly gives it this
/// light and leaves 1 less the opacity of what was there.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Colour(pub [f32; 4]);

impl Colour {
    /// Nothing: no light, and all of what lies below seen.
    pub const CLEAR: Self = Self([0.0; 4]);

    /// The colour of sRGB's codes for red, green and blue, of an opacity from 0
    /// to 1.
    #[must_use]
    pub fn of_srgb(codes: [u8; 3], opacity: f32) -> Self {
        let [red, green, blue] = codes.map(|code| light(code) * opacity);
        Self([red, green, blue, opacity])
    }

    /// The codes of sRGB that are nearest to it for red, green and blue, and its opacity in 255ths: those by which it was
    /// given where [`Colour::of_srgb`] gave it.
    #[must_use]
    pub fn srgb(self) -> [u8; 4] {
        let [red, green, blue, opacity] = self.0;
        let whole = if opacity > 0.0 { opacity } else { 1.0 };
        let code = |code: u32| u8::try_from(code).unwrap_or(u8::MAX);
        let [red, green, blue] = [red, green, blue].map(|light| code(nearest(light / whole)));
        // From 2²³ on binary32 holds whole numbers alone.
        let share = opacity.clamp(0.0, 1.0).mul_add(255.0, 8_388_608.0);
        [red, green, blue, code(share.to_bits() & 0xff)]
    }

    /// The same colour where a share of it alone is there.
    #[must_use]
    pub fn faint(self, share: f32) -> Self {
        Self(self.0.map(|channel| channel * share))
    }
}

/// The light of one of sRGB's codes, by its law \[SRGB\]: a line near black, and
/// above it a power of 2.4, within binary32's rounding.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a light is held in binary32"
)]
fn light(code: u8) -> f32 {
    let value = f64::from(code) / 255.0;
    let light = if value <= 0.040_45 {
        value / 12.92
    } else {
        exp2(2.4 * log2((value + 0.055) / 1.055))
    };
    light as f32
}

/// The light up to which sRGB's codes grow with it in a line.
const LINE: f32 = 0.003_130_8;

/// How many pixels are coded at once.
const LANES: usize = 8;

/// Gives pixels the codes of their light, a red, a green and a blue one a pixel, as
/// 0xffRRGGBB: each the nearest by sRGB's law \[SRGB\], whose power is taken by a
/// polynomial in the light's eighth root, so that a light within a thousandth of a
/// code of the middle between two may get either.
pub(crate) fn coded(light: [&[f32]; 3], pixels: &mut [u32]) {
    // Most of an editor is one colour beside itself, which is coded once.
    let (mut last, mut codes) = ([[f32::NAN; LANES]; 3], [0; LANES]);
    let mut code = |light: [[f32; LANES]; 3]| {
        let differ = |(a, b): (&f32, &f32)| a.to_bits() ^ b.to_bits();
        if light
            .as_flattened()
            .iter()
            .zip(last.as_flattened())
            .map(differ)
            .fold(0, |all, one| all | one)
            != 0
        {
            let [red, green, blue] = light.map(|channel| channel.map(nearest));
            codes = std::array::from_fn(|n| 0xff00_0000 | red[n] << 16 | green[n] << 8 | blue[n]);
            last = light;
        }
        codes
    };
    let parts = light.map(|channel| channel.as_chunks::<LANES>());
    let (whole, rest) = pixels.as_chunks_mut::<LANES>();
    for (n, pixels) in whole.iter_mut().enumerate() {
        *pixels = code(parts.map(|(whole, _)| whole[n]));
    }
    let mut light = [[0.0; LANES]; 3];
    for (light, (_, rest)) in light.iter_mut().zip(parts) {
        light[..rest.len()].copy_from_slice(rest);
    }
    let long = rest.len();
    rest.copy_from_slice(&code(light)[..long]);
}

/// The nearest code of a channel's light.
fn nearest(light: f32) -> u32 {
    let light = light.clamp(0.0, 1.0);
    let root = light.sqrt().sqrt().sqrt();
    let curve = CURVE
        .iter()
        .rev()
        .fold(0.0, |sum: f32, factor| sum.mul_add(root, *factor));
    let share = if light <= LINE { 12.92 * light } else { curve };
    // From 2²³ on binary32 holds whole numbers alone, so that the sum is rounded to one.
    share.mul_add(255.0, 8_388_608.0).to_bits() & 0xff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_has_the_codes_by_which_it_was_given() {
        for code in 0..=u8::MAX {
            let other = code.wrapping_mul(91).wrapping_add(7);
            for opacity in [255, 254, 128, 40, 9] {
                let colour = Colour::of_srgb([code, other, 255 - code], f32::from(opacity) / 255.0);
                assert_eq!(colour.srgb(), [code, other, 255 - code, opacity]);
            }
        }
        assert_eq!(Colour::CLEAR.srgb(), [0; 4]);
    }

    #[test]
    fn a_light_gets_the_nearest_code() {
        // The light halfway between each two codes, a thousandth of a code away from it on either side.
        let halfway = |code: u8, more: f64| {
            let value = (f64::from(code) + 0.5 + more) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                exp2(2.4 * log2((value + 0.055) / 1.055))
            }
        };
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a light is held in binary32"
        )]
        let light: Vec<f32> = (0..=254)
            .flat_map(|code| [-0.001, 0.001].map(|more| halfway(code, more) as f32))
            .collect();
        let mut pixels = vec![0; light.len()];
        coded([&light, &light, &light], &mut pixels);
        for (code, pair) in (0u32..).zip(pixels.as_chunks::<2>().0) {
            assert_eq!(pair.map(|pixel| pixel & 0xff), [code, code + 1]);
        }
        let mut pixels = [0; 3];
        coded(
            [&[-1.0, 0.0, 2.0], &[0.0, 1.0, 0.0], &[f32::MIN_POSITIVE, 0.5, 1.5]],
            &mut pixels,
        );
        assert_eq!(pixels, [0xff00_0000, 0xff00_ffbc, 0xffff_00ff]);
    }

    #[test]
    fn codes_are_light_by_srgb_s_law() {
        // Values of the law at 40 digits (Python's decimal), rounded to binary64.
        for (code, value) in [
            (0, 0.0),
            (1, 0.000_303_526_983_548_837_5),
            (10, 0.003_035_269_835_488_375),
            (11, 0.003_346_535_763_899_158_6),
            (128, 0.215_860_500_113_899_15),
            (188, 0.502_886_458_032_568_4),
            (255, 1.0),
        ] {
            assert!(
                (f64::from(light(code)) - value).abs() <= 6e-8 * value,
                "{code}: {}",
                light(code)
            );
        }
    }

    #[test]
    fn a_colour_holds_its_light_times_its_opacity() {
        assert_eq!(Colour::of_srgb([255, 0, 255], 0.25), Colour([0.25, 0.0, 0.25, 0.25]));
        assert_eq!(
            Colour([0.5, 0.25, 0.0, 1.0]).faint(0.5),
            Colour([0.25, 0.125, 0.0, 0.5])
        );
    }
}
