// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Spectra across rates (docs/MATH.md §16.2): a patch's renders at several
//! host rates, each with the pair of references that its alias metric took
//! (§16.1), compared at the bins of their discrete Fourier transforms that
//! they share.
//!
//! Every render and reference, its frames placed as the alias metric places
//! them, those before the latency at the end, where the transform's circle
//! puts the negative times that they stand for, is zero-padded to L = Tf
//! samples at its rate f, T the least multiple of 1/300 s that holds every
//! one of them at every rate, so that bin k lies at k/T at every rate: each
//! rate must be a whole multiple of 300 Hz. The bins compared are those from
//! 0 to ⌊F·T⌋, F the least of 20 kHz, every rate's `output.passband_hz` and
//! half every rate. Each channel's bins are [`fft::real_bins`]'s (MATH §12.7),
//! and each bin is divided by its rate and by its frames' response at k/L
//! cycles a host sample, `resample::Design::response`.
//!
//! For each rate, ‖r‖ is the render's distance from its reference over every
//! channel and bin, and ‖e‖ the reference's from the one at twice its factor;
//! for each two rates i and j, the references' distance is held against
//! 2(‖eᵢ‖ + ‖eⱼ‖) and the renders' against ‖rᵢ‖ + ‖rⱼ‖ + 2(‖eᵢ‖ + ‖eⱼ‖), each
//! with the bound of every quantity's error beside, so that a pair holds
//! wherever the spectra as they are exactly meet §16.2's bounds.
//!
//! A spectrum's error. With X̂ₖ a bin as computed, the bins within E of their
//! exact values Xₖ in the 2-norm (§12.7); Ĥₖ the response as computed at
//! t̂ₖ = k/L rounded, within bₖ of the exact response there
//! (`resample::Design::response_bound`), which lies within s|t̂ₖ − k/L| ≤
//! 1.01s·u·t̂ₖ of the exact Hₖ at k/L, s a bound of its derivative
//! (`resample::Design::response_slope`), so that Ĥₖ lies within βₖ = bₖ +
//! 1.01s·u·t̂ₖ of Hₖ; and hₖ = max(|Re Ĥₖ|, |Im Ĥₖ|), at most |Ĥₖ| and above
//! βₖ, so that |1/Ĥₖ − 1/Hₖ| is at most wₖ = βₖ/(hₖ(hₖ − βₖ)): the spectrum as
//! computed, Ŝₖ, the quotient of X̂ₖ by Ĥₖ divided by f, lies within
//!
//! (E/min hₖ + ‖w·|X̂|‖ + max wₖ·E + 6.9u‖|X̂|/h‖)/f
//!
//! of Xₖ/(Hₖf) in the 2-norm over the bins, |X̂ₖ| taken at most |Re X̂ₖ| +
//! |Im X̂ₖ|: the first term is X̂'s error over the response; the second and
//! the third, the response's error, |Xₖ| being at most |X̂ₖ| and its error;
//! and the last, the quotient's roundings. The quotient a·conj(b)/|b|²
//! (`alias::quotient`) forms a·conj(b) by a fused product a part, within
//! (2 + u)u(|a₀b₀| + |a₁b₁|) and (2 + u)u(|a₀b₁| + |a₁b₀|), √2(2 + u)u|a||b| in
//! all; |b|² within (2 + u)u of itself, so that each part's quotient, rounded
//! once, lies within 3u of the part over the exact |b|²; and the division by f
//! adds u: 2√2u + 3u + u and their products, below 6.9u of |a|/(|b|f). A
//! channel's bound, computed from nonnegative quantities by at most K + 12
//! roundings along each term's way, K the bins, is raised by 2(K + 16)u of
//! itself, and a spectrum's is the sum of its channels'.
//!
//! A distance or a norm over the B bins of every channel is the square root of
//! a sum of squares formed bin by bin, a difference, a square and a fused
//! step a part and B − 1 additions, so within 2(B + 8)u of the distance of
//! the spectra as computed, and within their two bounds of the distance of the
//! exact spectra. A pair's bounds add those errors to §16.2's terms, and are
//! raised by 2⁻⁴⁰ of themselves for the dozen roundings that sum them.

use core::fmt;

use keptone_math::{MinMax, fft};

use crate::alias::{Measured, placed, quotient};
use crate::render::Frames;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The error of a quotient a·conj(b)/|b|² divided by a rate, over
/// |a|/(|b|f): 2√2u + 3u + u and their products, raised.
const QUOTIENT: f64 = 6.9 * U;

/// The error of k/L rounded, over the quotient as computed: u/(1 − u),
/// raised.
const ARGUMENT: f64 = 1.01 * U;

/// 2⁻⁴⁰, of which a pair's bounds are raised for their own roundings.
const MARGIN: f64 = f64::from_bits((1023 - 40) << 52);

/// The highest frequency compared, 20 kHz (MATH §16.2).
const HIGHEST: f64 = 20_000.0;

/// The grid of the windows: T is a whole number of 300ths of a second.
const GRID: u64 = 300;

/// A rate's spectra, each from its render and its references.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rated {
    /// The host's rate.
    pub rate: f64,
    /// The factor of the references, the alias metric's.
    pub factor: u64,
    /// ‖r‖, the render's spectrum's distance from its reference's, and the
    /// bound of its error.
    pub r: (f64, f64),
    /// ‖e‖, the reference's spectrum's distance from the one at twice its
    /// factor, and the bound of its error.
    pub e: (f64, f64),
    /// The reference's spectrum's norm.
    pub reference: f64,
    /// The bounds of the errors of the render's spectrum, of the reference's
    /// and of the one at twice its factor.
    pub bounds: [f64; 3],
}

/// Two rates' spectra, compared (MATH §16.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pair {
    /// The two host rates.
    pub rates: (f64, f64),
    /// The references' distance, and the most that §16.2 allows it with the
    /// bounds of every quantity's error beside.
    pub references: (f64, f64),
    /// The renders' distance, and the most that §16.2 allows it so.
    pub renders: (f64, f64),
}

impl Pair {
    /// Whether both distances lie within what §16.2 allows them.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.references.0 <= self.references.1 && self.renders.0 <= self.renders.1
    }
}

/// The spectra of a patch at several rates, compared (MATH §16.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// T in seconds.
    pub seconds: f64,
    /// The bins compared at each channel, from bin 0.
    pub bins: usize,
    /// Each rate's spectra, in the order given.
    pub rates: Vec<Rated>,
    /// Every two rates, in the order given.
    pub pairs: Vec<Pair>,
}

impl Comparison {
    /// Whether every pair holds.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.pairs.iter().all(Pair::holds)
    }
}

/// Why spectra were not compared.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Error {
    /// A host rate that is no whole multiple of 300 Hz below 2⁵³ Hz, whose
    /// bins would not lie at the others'.
    Rate(f64),
    /// Renders of differing counts of channels.
    Channels,
    /// The memory for the transforms cannot be had, or their lengths pass
    /// what the system's sizes hold.
    Memory,
    /// A spectrum has no bound of its error: a sample that is not finite, a
    /// transform too long for its analysis (MATH §12.7), or a response that
    /// does not lie above its error.
    Unbounded,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rate(rate) => write!(formatter, "{rate} Hz is no whole multiple of 300 Hz"),
            Self::Channels => write!(formatter, "the renders differ in their channels"),
            Self::Memory => write!(formatter, "the memory for the transforms cannot be had"),
            Self::Unbounded => write!(formatter, "a spectrum has no bound of its error"),
        }
    }
}

impl std::error::Error for Error {}

/// A spectrum at the bins: each channel's values, each divided by the rate
/// and by the response, and the bound of their error in the 2-norm over every
/// channel and bin.
struct Spectrum {
    /// Each channel's values at the bins.
    channels: Vec<Vec<(f64, f64)>>,
    /// The bound of their error.
    bound: f64,
}

/// The spectra across rates of renders that the alias metric took (MATH
/// §16.2), each rate's render with its references at the metric's factor and
/// at twice it.
///
/// # Errors
///
/// Where a rate is no whole multiple of 300 Hz, where the renders differ in
/// their channels, where the transforms' memory cannot be had, and where a
/// spectrum has no bound of its error.
pub fn compare(measured: &[&Measured]) -> Result<Comparison, Error> {
    let channels = measured.first().map_or(1, |each| each.render.channels);
    let mut steps = Vec::new();
    steps.try_reserve_exact(measured.len()).map_err(|_| Error::Memory)?;
    let (mut periods, mut top) = (1_u64, HIGHEST);
    for each in measured {
        let configuration = &each.render.configuration;
        let step = per_grid(configuration.host_rate)?;
        for frames in [&each.render, &each.reference, &each.fine] {
            if frames.channels != channels {
                return Err(Error::Channels);
            }
            let count = frames.samples.len() / usize::from(channels.max(1));
            periods = periods.max(u64::try_from(count).map_err(|_| Error::Memory)?.div_ceil(step));
        }
        top = top
            .at_most(configuration.passband_hz)
            .at_most(0.5 * configuration.host_rate);
        steps.push(step);
    }
    let seconds = real(periods) / real(GRID);
    let last = usize::try_from(whole((top * real(periods) / real(GRID)).floor())).map_err(|_| Error::Memory)?;
    let bins = last.checked_add(1).ok_or(Error::Memory)?;
    let mut spectra = Vec::new();
    spectra.try_reserve_exact(measured.len()).map_err(|_| Error::Memory)?;
    for (each, &step) in measured.iter().zip(&steps) {
        let length = usize::try_from(periods.checked_mul(step).ok_or(Error::Memory)?).map_err(|_| Error::Memory)?;
        spectra.push([
            spectrum(&each.render, length, bins)?,
            spectrum(&each.reference, length, bins)?,
            spectrum(&each.fine, length, bins)?,
        ]);
    }
    let share = rounding(bins, channels)?;
    let mut rates = Vec::new();
    rates.try_reserve_exact(measured.len()).map_err(|_| Error::Memory)?;
    for (each, [render, reference, fine]) in measured.iter().zip(&spectra) {
        let r = distance(&render.channels, &reference.channels);
        let e = distance(&reference.channels, &fine.channels);
        rates.push(Rated {
            rate: each.render.configuration.host_rate,
            factor: each.metric.factor,
            r: (r, share.mul_add(r, render.bound + reference.bound)),
            e: (e, share.mul_add(e, reference.bound + fine.bound)),
            reference: distance(&reference.channels, &[]),
            bounds: [render.bound, reference.bound, fine.bound],
        });
    }
    let mut pairs = Vec::new();
    for (i, (a, [render_a, reference_a, _])) in rates.iter().zip(&spectra).enumerate() {
        for (b, [render_b, reference_b, _]) in rates.iter().zip(&spectra).skip(i + 1) {
            let errors = 2.0 * (a.e.0 + b.e.0);
            let slack = 2.0 * (a.e.1 + b.e.1);
            let references = distance(&reference_a.channels, &reference_b.channels);
            let allowed = errors + slack + share.mul_add(references, reference_a.bound + reference_b.bound);
            let renders = distance(&render_a.channels, &render_b.channels);
            let allowed_renders = (a.r.0 + b.r.0)
                + (a.r.1 + b.r.1)
                + errors
                + slack
                + share.mul_add(renders, render_a.bound + render_b.bound);
            pairs.push(Pair {
                rates: (a.rate, b.rate),
                references: (references, allowed.mul_add(MARGIN, allowed)),
                renders: (renders, allowed_renders.mul_add(MARGIN, allowed_renders)),
            });
        }
    }
    Ok(Comparison {
        seconds,
        bins,
        rates,
        pairs,
    })
}

/// A spectrum of frames at the first `bins` bins of their transform at
/// `length` samples, each divided by the rate and by the frames' response, and
/// the bound of its error.
fn spectrum(frames: &Frames, length: usize, bins: usize) -> Result<Spectrum, Error> {
    let rate = frames.configuration.host_rate;
    let design = &frames.design;
    let slope = design.response_slope();
    let size = real(u64::try_from(length).map_err(|_| Error::Memory)?);
    let mut responses = Vec::new();
    responses.try_reserve_exact(bins).map_err(|_| Error::Memory)?;
    let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
    for k in 0..bins {
        let turns = real(u64::try_from(k).map_err(|_| Error::Memory)?) / size;
        let h = design.response(turns);
        let beta = slope.mul_add(ARGUMENT * turns, design.response_bound(turns));
        let low = h.0.abs().at_least(h.1.abs());
        if !(beta.is_finite() && low > beta) {
            return Err(Error::Unbounded);
        }
        let weight = beta / (low * (low - beta));
        least = least.at_most(low);
        most = most.at_least(weight);
        responses.push((h, low, weight));
    }
    let channels = usize::from(frames.channels);
    let mut values = Vec::new();
    values.try_reserve_exact(channels).map_err(|_| Error::Memory)?;
    let mut bound = 0.0_f64;
    for channel in 0..channels {
        let padded = placed(frames, channel, length).ok_or(Error::Memory)?;
        let transform = fft::real_bins(&padded, bins).ok_or(Error::Memory)?;
        let mut out = Vec::new();
        out.try_reserve_exact(bins).map_err(|_| Error::Memory)?;
        let (mut weighted, mut scaled) = (0.0_f64, 0.0_f64);
        for (&x, &(h, low, weight)) in transform.values.iter().zip(&responses) {
            let q = quotient(x, h);
            out.push((q.0 / rate, q.1 / rate));
            let magnitude = x.0.abs() + x.1.abs();
            let (by_weight, by_size) = (weight * magnitude, magnitude / low);
            weighted = by_weight.mul_add(by_weight, weighted);
            scaled = by_size.mul_add(by_size, scaled);
        }
        let error = transform.bound;
        let total = (error / least + weighted.sqrt() + most * error + QUOTIENT * scaled.sqrt()) / rate;
        bound += raised(total, real(u64::try_from(bins).map_err(|_| Error::Memory)?) + 16.0);
        values.push(out);
    }
    if bound.is_finite() {
        Ok(Spectrum {
            channels: values,
            bound,
        })
    } else {
        Err(Error::Unbounded)
    }
}

/// The 2-norm of a − b over every channel and bin, b taken as 0 where it has
/// no channel: the square root of the sum of squares formed bin by bin.
fn distance(first: &[Vec<(f64, f64)>], second: &[Vec<(f64, f64)>]) -> f64 {
    let mut sum = 0.0_f64;
    for (index, channel) in first.iter().enumerate() {
        let other = second.get(index);
        for (bin, &value) in channel.iter().enumerate() {
            let against = other.and_then(|other| other.get(bin)).copied().unwrap_or((0.0, 0.0));
            let apart = (value.0 - against.0, value.1 - against.1);
            sum += apart.0.mul_add(apart.0, apart.1 * apart.1);
        }
    }
    sum.sqrt()
}

/// 2(B + 8)u, the share of itself within which a distance over B bins of
/// every channel lies of the distance of the spectra as computed.
fn rounding(bins: usize, channels: u16) -> Result<f64, Error> {
    let count = real(u64::try_from(bins).map_err(|_| Error::Memory)?) * f64::from(channels.max(1));
    let share = 2.0 * (count + 8.0) * U;
    if share <= 0.25 {
        Ok(share)
    } else {
        Err(Error::Unbounded)
    }
}

/// A bound computed from nonnegative quantities by at most `count` roundings
/// along each term's way, raised by 2·`count`·u of itself, which covers
/// γ(`count`) and the raise's own rounding while that share is at most 1/4;
/// +∞ beyond, or where the bound is not finite.
fn raised(total: f64, count: f64) -> f64 {
    let share = 2.0 * count * U;
    let out = total.mul_add(share, total);
    if share <= 0.25 && out.is_finite() {
        out
    } else {
        f64::INFINITY
    }
}

/// The 300 Hz steps of a host rate: a whole multiple of 300 Hz below 2⁵³ Hz.
fn per_grid(rate: f64) -> Result<u64, Error> {
    let below = rate >= 1.0 && rate < real(1 << 53) && rate.fract() == 0.0;
    let hertz = whole(rate);
    if below && hertz.is_multiple_of(GRID) {
        Ok(hertz / GRID)
    } else {
        Err(Error::Rate(rate))
    }
}

/// A count as binary64: exact below 2⁵³, rounded to the nearest beyond.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³ and rounded once beyond"
)]
fn real(count: u64) -> f64 {
    count as f64
}

/// A whole binary64 of [0, 2⁶⁴) as a u64: Rust's conversion saturates at both
/// ends, and a NaN gives 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly; Rust's conversion saturates at both ends, a NaN at 0"
)]
fn whole(value: f64) -> u64 {
    value as u64
}
