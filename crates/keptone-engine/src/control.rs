// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Controllers and amplitude modulation (docs/MATH.md §7.1, §7.2), and the
//! pitch's modulation by the LFO and the bend (§2.4): a step of a depth or a
//! range scaled as the firmware scales it; the depth of the controllers
//! assigned to a destination, the depths of the LFO's modulations with them,
//! and the EG bias, each in the two evaluations of MATH §0.7, so that what a
//! parameter beyond its scale adds passes the instrument's limits; the LFO's
//! pitch; the part of its amplitude that an operator keeps and the level by
//! which that lowers it, as a value and as a jet in time; and the bend from a
//! value of its message, its range and its step. Each is a function of its
//! inputs at an instant, which a voice evaluates wherever it needs it (MATH
//! §0.3).
//!
//! Each function documents its error against the law's exact value at its
//! binary64 inputs, relatively or in the magnitudes of its values; where a
//! value is subnormal, each rounding adds up to 2⁻¹⁰⁷⁵ more. tests/control.rs
//! measures each against exact values (`scripts/control_references.py`,
//! `scripts/lowering_references.py`).

use core::f64::consts::LOG2_E;

use keptone_math::eft::two_product;
use keptone_math::{MinMax, log2};

use crate::binary64::finite;
use crate::jet::Jet;
use crate::steps::{between, lerp, scale_value};

/// The saturation of the firmware's sums of depths, 255/256 (MATH §7.1).
const SATURATION: f64 = 255.0 / 256.0;

/// pmstab of MATH §2.4, the pitch's sensitivity in 1/256 octave at PMS 0 to 7
/// \[MSFA `pitchmodsenstab`; AJXS-ROM\].
const PITCH_SENSITIVITY: [f64; 8] = [0.0, 10.0, 20.0, 33.0, 55.0, 92.0, 153.0, 255.0];

/// The amplitude's sensitivity of MATH §7.2 in 1/255 at AMS 0 to 3 \[MSFA
/// `ampmodsenstab`\], provisional (VERIFICATION V14).
const AMPLITUDE_SENSITIVITY: [f64; 4] = [0.0, 66.0, 109.0, 255.0];

/// A whole step of a table's scale as its index.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 7] converts exactly"
)]
fn index(step: f64) -> usize {
    step as usize
}

/// A step of a depth or a range, 0 to 99 on its scale, scaled as the firmware
/// scales it, ⌊165v/64⌋/256 \[AJXS-ROM `PATCH_ACTIVATE_SCALE_VALUE`\]: from 0 to
/// 255/256 on the scale at whole v, linear between them (MATH §0.6), and as
/// written beyond the scale (§0.5).
///
/// Exact at whole values below 3.49·10¹⁵ in magnitude, where ⌊165v/64⌋ is
/// below 2⁵³, and within 2u of itself beyond. Between whole values there the
/// two steps and their difference are exact, so that the fused step rounds
/// alone, within u|d|, and the part of a v in (−1, 0), alone inexact, within
/// u/2 of a difference of 3/256: 3u/512 more there. Between whole values
/// beyond, the steps' 2u and the fused step's u: within 3u|d|.
#[must_use]
pub fn depth(value: f64) -> f64 {
    between(value, |whole| scale_value(whole) / 256.0)
}

/// A value of a law with limits in the two evaluations of MATH §0.7.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limited {
    /// The first evaluation, with the parameters as they are: the law's value,
    /// which passes a limit by what the parameters beyond their scales add.
    pub value: f64,
    /// The second evaluation, with each parameter beyond its scale at the
    /// scale's nearer end: the instrument's value, within its limits.
    pub on_scale: f64,
}

impl Limited {
    /// A limit at most a bound (MATH §0.7): the second evaluation takes the
    /// bound where it lies beyond it, and the first that value plus the
    /// difference between the two at the limit's input.
    fn at_most(self, bound: f64) -> Self {
        let on_scale = self.on_scale.at_most(bound);
        Self {
            value: passed(on_scale, self),
            on_scale,
        }
    }

    /// A limit at least a bound, likewise.
    fn at_least(self, bound: f64) -> Self {
        let on_scale = self.on_scale.at_least(bound);
        Self {
            value: passed(on_scale, self),
            on_scale,
        }
    }
}

/// The first evaluation at a limit: the second's value there plus the
/// difference between the two evaluations at the limit's input, exactly the
/// second's where the two agree, the difference then 0, and otherwise within
/// u of the difference and u of the result.
fn passed(on_scale: f64, input: Limited) -> f64 {
    finite(on_scale + finite(input.value - input.on_scale))
}

/// A controller's position and range (MATH §7.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    /// Its position x, from 0 at rest to 1 at its far end.
    pub position: f64,
    /// Its RANGE, 0 to 99 on its scale.
    pub range: f64,
}

/// The controllers' depth of MATH §7.1, of the controllers assigned to a
/// destination, the pitch or the amplitude: their depths x·r, r the [`depth`]
/// of the range,
/// summed in the order given, which the engine takes from the function data:
/// the modulation wheel, the foot controller, the breath controller and
/// aftertouch; and saturating at 255/256, a limit of the instrument that a
/// range beyond its scale passes (MATH §0.7).
///
/// Each evaluation sums with fused steps: within Σ|x|e + uΣ|S| of its exact
/// value, e the error of each depth and S the sum after each controller. At
/// the limit the first evaluation, where it differs from the second, adds
/// the second's error, the difference's rounding within u of it and the
/// sum's within u|d|.
#[must_use]
pub fn controllers(sources: &[Source]) -> Limited {
    let (mut value, mut on_scale) = (0.0, 0.0);
    for source in sources {
        value = finite(source.position.mul_add(depth(source.range), value));
        on_scale = finite(source.position.mul_add(depth(source.range.clamp(0.0, 99.0)), on_scale));
    }
    Limited { value, on_scale }.at_most(SATURATION)
}

/// D of MATH §2.4 or a of §7.2, the depth of the LFO's modulation of the pitch
/// or of the amplitude: the [`depth`] of PMD or AMD times the fade w of the
/// LFO's delay, added to the depth of the controllers assigned to the
/// destination ([`controllers`]), and saturating at 255/256, a limit of the
/// instrument that a depth or a range beyond its scale passes (MATH §0.7).
///
/// Each evaluation, d·w + c in a fused step, c the controllers' depth, is
/// within |w|e + u|d·w + c| of its exact value at the depth's error e, beside
/// the error of the controllers' depth; the limit adds as in [`controllers`].
#[must_use]
pub fn modulation(depth_parameter: f64, fade: f64, controllers: Limited) -> Limited {
    let value = finite(depth(depth_parameter).mul_add(fade, controllers.value));
    let on_scale = finite(depth(depth_parameter.clamp(0.0, 99.0)).mul_add(fade, controllers.on_scale));
    Limited { value, on_scale }.at_most(SATURATION)
}

/// The slope in the fade w of [`modulation`]'s first evaluation, D, at a fade
/// (MATH §0.7, §6.4): the [`depth`] of the depth parameter, d₁, while the
/// second evaluation lies below 255/256, and d₁ − d₂ once it saturates there,
/// d₂ the depth at the scale's nearer end, the part beyond the scale passing
/// the limit; at the saturating fade itself the slope above it. The
/// controllers' depth, which no fade moves, adds nothing. The difference
/// rounds within u of itself, beside the depths' own errors.
#[must_use]
pub fn modulation_slope(depth_parameter: f64, fade: f64, controllers: Limited) -> f64 {
    let full = depth(depth_parameter);
    if modulation(depth_parameter, fade, controllers).on_scale >= SATURATION {
        finite(full - depth(depth_parameter.clamp(0.0, 99.0)))
    } else {
        full
    }
}

/// The fade w of the LFO's delay at which the second evaluation of
/// [`modulation`] reaches 255/256 and saturates, the corner of the depth that
/// a rising fade moves (MATH §2.5): (255/256 − c₂)/d₂, c₂ the second
/// evaluation of the controllers' depth and d₂ the [`depth`] of the depth
/// parameter at its scale's nearer end; none where that lies outside (0, 1),
/// where no fade of a rise reaches it, or where d₂ is 0.
///
/// The difference and the quotient round within u each: the fade lies within
/// 2u of the exact one relatively, beside d₂'s relative error, which
/// [`depth`] documents. The depth is continuous there, so that a part of the
/// pitch split near the corner errs by the second order of the distance.
#[must_use]
pub fn saturating_fade(depth_parameter: f64, controllers: Limited) -> Option<f64> {
    let slope = depth(depth_parameter.clamp(0.0, 99.0));
    if slope <= 0.0 {
        return None;
    }
    let fade = finite(SATURATION - controllers.on_scale) / slope;
    (fade > 0.0 && fade < 1.0).then_some(fade)
}

/// The fade w of the LFO's delay at which the second evaluation of the depth
/// of the amplitude modulation ([`modulation`]) meets the room that the EG
/// bias leaves it, 255/256 − b₂ ([`kept`]), the corner of the depth that the
/// operator keeps, which a rising fade moves (MATH §7.2, §10.10):
/// (255/256 − b₂ − c₂)/d₂, c₂ the controllers' depth's second evaluation and
/// d₂ the [`depth`] of the depth parameter at its scale's nearer end; none
/// where that lies outside (0, 1), where no fade of a rise reaches it, or
/// where d₂ is 0. As [`saturating_fade`] finds the saturation at 255/256,
/// which the room never passes, b₂ being 0 at least.
///
/// The room, the difference and the quotient round within u each: the fade
/// lies within 3u of the exact one relatively, beside d₂'s relative error.
#[must_use]
pub fn meeting_fade(depth_parameter: f64, controllers: Limited, bias: Limited) -> Option<f64> {
    let slope = depth(depth_parameter.clamp(0.0, 99.0));
    if slope <= 0.0 {
        return None;
    }
    let room = finite(SATURATION - bias.on_scale);
    let fade = finite(room - controllers.on_scale) / slope;
    (fade > 0.0 && fade < 1.0).then_some(fade)
}

/// b of MATH §7.1, the EG bias of the controllers assigned to it
/// \[AJXS-ROM `MOD_PROCESS_INPUT_SOURCES`\]: the sum of their ranges' depths,
/// saturating at 255/256, less the sum of their depths x·r, and at least 0,
/// both limits of the instrument that a range beyond its scale passes (MATH
/// §0.7). A controller at rest attenuates by its whole range and one at its
/// far end not at all.
///
/// Each evaluation's sums are within Σe + uΣ|R| and Σ|x|e + uΣ|S| of their
/// exact values, R and S the sums after each controller, and their
/// difference within u|R − S| more; each limit adds as in [`controllers`].
#[must_use]
pub fn bias(sources: &[Source]) -> Limited {
    let (mut ranges, mut ranges_on_scale, mut depths, mut depths_on_scale) = (0.0, 0.0, 0.0, 0.0);
    for source in sources {
        let scaled = depth(source.range);
        let nearer = depth(source.range.clamp(0.0, 99.0));
        ranges = finite(ranges + scaled);
        ranges_on_scale = finite(ranges_on_scale + nearer);
        depths = finite(source.position.mul_add(scaled, depths));
        depths_on_scale = finite(source.position.mul_add(nearer, depths_on_scale));
    }
    let ranges = Limited {
        value: ranges,
        on_scale: ranges_on_scale,
    }
    .at_most(SATURATION);
    Limited {
        value: finite(ranges.value - depths),
        on_scale: finite(ranges.on_scale - depths_on_scale),
    }
    .at_least(0.0)
}

/// A table's value in its steps at a value of its scale, from 0 to the last
/// step: linear between the steps (MATH §0.6), exact at them and within one
/// fused rounding between them, the step's part and the steps' difference
/// being exact.
fn table(steps: &[f64], value: f64) -> f64 {
    between(value, |step| steps[index(step)])
}

/// σ(PMS) of MATH §2.4 in octaves: pmstab\[PMS\]/256 at the steps, linear
/// between them (MATH §0.6), and along its first step below 0 and its last
/// above 7 (§0.5), 10/256 and 102/256 octave a step.
///
/// Exact at the steps; within u|σ| between them and below 0, a product's or a
/// fused step's rounding, and within 2u|σ| above 7, where PMS − 7 rounds
/// within u|PMS − 7| as well; the division by 256 exact.
#[must_use]
pub fn pitch_sensitivity(pms: f64) -> f64 {
    let steps = if pms < 0.0 {
        finite(10.0 * pms)
    } else if pms > 7.0 {
        finite(102.0_f64.mul_add(finite(pms - 7.0), 255.0))
    } else {
        table(&PITCH_SENSITIVITY, pms)
    };
    steps / 256.0
}

/// α(AMS) of MATH §7.2: (0, 66, 109, 255)/255 at AMS 0 to 3 \[MSFA
/// `ampmodsenstab`\], provisional (VERIFICATION V14), linear between the steps
/// (MATH §0.6), and along its first step below 0 and its last above 3 (§0.5),
/// so that below 0 the modulation and the bias raise the level.
///
/// The steps in 1/255 as [`pitch_sensitivity`] has them, and their division
/// by 255 within u more: within u|α| at the steps, 2u|α| between them and below
/// 0, and 3u|α| above 3.
#[must_use]
pub fn amplitude_sensitivity(ams: f64) -> f64 {
    let steps = if ams < 0.0 {
        finite(66.0 * ams)
    } else if ams > 3.0 {
        finite(146.0_f64.mul_add(finite(ams - 3.0), 255.0))
    } else {
        table(&AMPLITUDE_SENSITIVITY, ams)
    };
    steps / 255.0
}

/// The LFO's pitch of MATH §2.4 in octaves: σ(PMS)·D·ℓ, for the PMS, the depth
/// D of the pitch modulation (the first evaluation of [`modulation`]'s) and
/// the LFO's wave ℓ (`crate::lfo`).
///
/// [`pitch_sensitivity`]'s error and the two products' roundings: within
/// 2u|p| more than σ's relative error times |p|.
#[must_use]
pub fn lfo_pitch(pms: f64, depth: f64, wave: f64) -> f64 {
    finite(finite(pitch_sensitivity(pms) * depth) * wave)
}

/// r of MATH §7.2, the part of its amplitude that an operator keeps:
/// 1 − b − min(a, 255/256 − b)·(1 − ℓ)/2 for the EG bias b ([`bias`]), the
/// depth a of the amplitude modulation ([`modulation`]) and the LFO's wave ℓ,
/// the room that the bias leaves the depth being the second evaluation's
/// 255/256 − b₂, and what a beyond its scale adds passing it (MATH §0.7): at
/// least 1/256 on the scales.
///
/// The room rounds within u|255/256 − b₂|; the depth so held, where the two
/// evaluations of a differ, within u(|a − a₂| + |e|) more, e the depth; h =
/// (1 − ℓ)/2 within u|h|; 1 − b within u|1 − b|; and the fused step within
/// u|r|: within u(|1 − b| + |h|(|255/256 − b₂| + |a − a₂| + 2|e|) + |r|)
/// absolutely, 5u on the scales.
#[must_use]
pub fn kept(bias: Limited, depth: Limited, wave: f64) -> f64 {
    let room = finite(SATURATION - bias.on_scale);
    let held = depth.on_scale.at_most(room);
    let modulation = finite(held + finite(depth.value - depth.on_scale));
    finite((-modulation).mul_add((1.0 - wave) / 2.0, 1.0 - bias.value))
}

/// Whether the LFO's wave may have a part in what an operator keeps ([`kept`]) of a depth
/// parameter, the controllers' depth and the EG bias: where either evaluation of the
/// depth may be other than 0, or where the bias leaves it no room, its second evaluation
/// above 255/256, as a controller's position below 0 makes it, and the room itself, below 0,
/// is what the wave scales (MATH §7.2).
#[must_use]
pub fn trembles(depth_parameter: f64, controllers: Limited, bias: Limited) -> bool {
    depth(depth_parameter) != 0.0
        || controllers.value != 0.0
        || controllers.on_scale != 0.0
        || bias.on_scale > SATURATION
}

/// ΔT of MATH §7.2, the level in steps by which the amplitude modulation and
/// the EG bias lower an operator's level: (Aₘₐₓ/8)·α(AMS)·log₂(1/r), for
/// `am.max_steps` Aₘₐₓ, the AMS ([`amplitude_sensitivity`]) and the part r of
/// its amplitude that the operator keeps ([`kept`]); where r is 0 or less, the
/// value that it tends to as r falls to 0: none at AMS 0 or Aₘₐₓ 0, binary64's
/// largest finite number, at which the operator is silent, where Aₘₐₓ·α(AMS)
/// lies above 0, and its negative, at which it takes the largest gain (MATH
/// §3.4), below 0.
///
/// Aₘₐₓ/8 exact, its product with α within u, log₂ r within 0.81 ulp, 1.62u
/// relatively, and the last product within u: within 3.62u|ΔT| more than α's
/// relative error times |ΔT|.
#[must_use]
pub fn attenuation(max_steps: f64, ams: f64, kept: f64) -> f64 {
    lowering(max_steps, amplitude_sensitivity(ams), kept)
}

/// ΔT of MATH §7.2 at the sensitivity α(AMS) itself, as the compiled patch
/// holds it ([`amplitude_sensitivity`]), within the bound that [`attenuation`]
/// documents beyond α's own error.
#[must_use]
pub fn lowering(max_steps: f64, sensitivity: f64, kept: f64) -> f64 {
    let scale = finite(max_steps / 8.0 * sensitivity);
    if scale == 0.0 {
        0.0
    } else if kept <= 0.0 {
        f64::MAX.copysign(scale)
    } else {
        finite(scale * -log2(kept))
    }
}

/// ΔT of MATH §7.2 as a jet in time on a side of an instant (§10.10), in steps,
/// steps a sample and steps a sample squared: its value as [`lowering`] gives
/// it at the LFO's wave ℓ and fade w there, and its slope and curvature from
/// theirs, `wave` ℓ, ℓ′ and ℓ″ and `fade` w and w′, the fade moving w on a
/// line: ΔT′ = −S·r′/(r ln 2) and ΔT″ = −S·(r″/r − (r′/r)²)/ln 2, S = Aₘₐₓα/8,
/// r′ = −M′h + Mℓ′/2 and r″ = M′ℓ′ + Mℓ″/2, h = (1 − ℓ)/2 and M the depth as
/// [`kept`] holds it within the room that the bias leaves. M′ is d₁w′ below
/// the corner at which the depth's second evaluation meets that room, and
/// (d₁ − d₂)w′ from there (MATH §0.7), d₁ the [`depth`] of the depth parameter
/// and d₂ its depth at its scale's nearer end, so that on the scales the depth
/// holds still beyond the corner; `above` chooses the side of that corner at
/// the corner itself, where the second evaluation meets the room within its
/// rounding. Where r is 0 or less, or S is 0, or neither the depth nor the
/// wave moves r, ΔT holds its value there.
///
/// The value within [`lowering`]'s bound, beside the error e(r) of r, which
/// [`kept`] documents and which moves it by S·e(r)/(r ln 2). M within the
/// errors of the depth's two evaluations ([`modulation`]) and u of the room,
/// their difference and itself; M′ within |w′| times the depths' errors
/// ([`depth`]) and u of their difference, and u of itself; h within u of
/// itself. r′ and r″ each within u of each of their terms, those terms'
/// factors' errors and u of themselves; their quotients by r within u of
/// themselves and the errors of r′, r″ and r over r; S/ln 2 within 2.5u of
/// itself, S's rounding, log₂ e's and the product's; and the slope, q₁²,
/// q₂ − q₁² and the curvature within u of themselves each.
#[must_use]
pub fn lowering_jet(
    (max_steps, sensitivity): (f64, f64),
    (depth_parameter, controllers, bias): (f64, Limited, Limited),
    (wave, fade): ([f64; 3], [f64; 2]),
    above: Option<bool>,
) -> Jet {
    let modulated = modulation(depth_parameter, fade[0], controllers);
    let kept = kept(bias, modulated, wave[0]);
    let value = lowering(max_steps, sensitivity, kept);
    let scale = finite(max_steps / 8.0 * sensitivity);
    if scale == 0.0 || kept <= 0.0 {
        return Jet::constant(value);
    }
    let room = finite(SATURATION - bias.on_scale);
    let held = modulated.on_scale.at_most(room);
    let depth_now = finite(held + finite(modulated.value - modulated.on_scale));
    let first = depth(depth_parameter);
    let rate = if above.unwrap_or(modulated.on_scale >= room) {
        finite(first - depth(depth_parameter.clamp(0.0, 99.0)))
    } else {
        first
    };
    let moving = finite(rate * fade[1]);
    if moving == 0.0 && (depth_now == 0.0 || (wave[1] == 0.0 && wave[2] == 0.0)) {
        return Jet::constant(value);
    }
    let half = (1.0 - wave[0]) / 2.0;
    let slope = finite(finite(depth_now * wave[1]) / 2.0 - finite(moving * half));
    let curvature = finite(finite(moving * wave[1]) + finite(depth_now * wave[2]) / 2.0);
    let (first_ratio, second_ratio) = (finite(slope / kept), finite(curvature / kept));
    let logarithmic = finite(scale * LOG2_E);
    Jet {
        value,
        slope: finite(-logarithmic * first_ratio),
        curvature: finite(-logarithmic * finite(second_ratio - finite(first_ratio * first_ratio))),
    }
}

/// 2^(m − 1) for a count of bits m from 2 to 53, exactly.
fn centre(bits: u32) -> f64 {
    f64::from_bits(u64::from(1022 + bits) << 52)
}

/// A value below 2⁵³ as a binary64, exactly.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an integer below 2⁵³ converts exactly"
)]
fn exactly(value: u64) -> f64 {
    value as f64
}

/// The bend's position x of a value v of its message, of m bits from 2 to 53
/// (MATH §2.4): (v − 2^(m−1))/2^(m−1) below the centre and
/// (v − 2^(m−1))/(2^(m−1) − 1) from it on, so that both ends reach the range,
/// −1 at 0, 0 at the centre and 1 at 2^m − 1; none where v has more bits than
/// m, or m lies outside 2 to 53.
///
/// v − 2^(m−1) is exact, and so is the quotient below the centre; above it
/// the quotient rounds within u|x|.
#[must_use]
pub fn bend_position(value: u64, bits: u32) -> Option<f64> {
    if !(2..=53).contains(&bits) || value >> bits != 0 {
        return None;
    }
    let centre = centre(bits);
    let offset = exactly(value) - centre;
    Some(if offset < 0.0 {
        offset / centre
    } else {
        offset / (centre - 1.0)
    })
}

/// ⌊a·b⌋ of the exact product of two binary64 of 0 or more whose product lies
/// below 2⁵³: the product's high part's floor, one less where the high part is
/// whole and the low part, at most half an ulp of it, lies below 0; a high
/// part that is not whole lies farther than its low part from every integer.
fn floor_of_product(a: f64, b: f64) -> f64 {
    let (high, low) = two_product(a, b);
    let whole = high.floor();
    if low < 0.0 && high - whole == 0.0 {
        whole - 1.0
    } else {
        whole
    }
}

/// The bend k of MATH §2.4 at a whole STEP of 0 or more: x·RANGE at STEP 0,
/// and at a STEP s of 1 or more n = min(N, ⌊|x|(N + ½)⌋) steps of s toward
/// x's side, N = ⌊12/s⌋, whatever the range, and none above 12.
fn bend_at(position: f64, range: f64, step: f64) -> f64 {
    if step <= 0.0 {
        return finite(position * range);
    }
    let most = (12.0 / step).floor();
    let steps = floor_of_product(position.abs(), most + 0.5).at_most(most);
    (steps * step).copysign(position)
}

/// The bend k of MATH §2.4 in semitones, at a position x of the bend from −1
/// to 1, a RANGE and a STEP: x·RANGE at STEP 0, the default; at a STEP s of 1
/// or more, whatever the range, n = min(N, ⌊|x|(N + ½)⌋) steps of s semitones
/// toward x's side, N = ⌊12/s⌋, a staircase by design, which MATH §0.6 does
/// not smooth, and none above 12; linear between whole STEPs (§0.6), and below
/// 0 along its first step, k(x, 0) + s·(k(x, 1) − k(x, 0)).
///
/// The staircase's floor is taken of the exact product, so that it is exact
/// at whole STEPs of 1 or more; x·RANGE within u|k|. Between whole STEPs n and
/// n + 1, and below 0, t the STEP's part or the STEP: within
/// u(|1 − t|·|k(n)| + |t|·|k(n + 1) − k(n)| + |k|), the first term only where
/// n is 0, the difference and the fused step each rounding.
#[must_use]
pub fn bend(position: f64, range: f64, step: f64) -> f64 {
    if step < 0.0 {
        return lerp(step, bend_at(position, range, 0.0), bend_at(position, range, 1.0));
    }
    between(step, |whole| bend_at(position, range, whole))
}
