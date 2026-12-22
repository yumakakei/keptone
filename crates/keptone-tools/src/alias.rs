// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The alias metric (docs/MATH.md §16.1): how far a render lies from the
//! ideal signal in the passband, as the reference renderer renders that
//! signal, once the response that the render's output stage gives each part's
//! sum is taken into account.
//!
//! A patch and its options are rendered as `keptone-tools render` renders them
//! ([`render::frames`]), and more times as the reference: with
//! `engine.oversampling` at 64 and at twice that, and at twice the last as
//! long as the check below asks, `adaa.order` at 0, `resample.filter = fir`
//! and `resample.stopband_db` 20 dB above the render's, every other setting as
//! the render's. Each runs from its first output sample,
//! its frames before the latency at the negative times that they stand for, to
//! its own end, which it must reach within `--max-seconds`: a render cut there,
//! or at its latency, would not take the output stage's response as the whole
//! signal does, its window's edge filtered otherwise by each. Their discrete
//! Fourier transforms, each channel zero-padded to N samples, the least power
//! of two at least twice the longer of the two, the frames before the latency
//! at the end, where the transform's circle puts negative times, are compared
//! at the bins of the passband, f ≤ `output.passband_hz`: the reference's Y′
//! taken through the render's output stage, Ŷ = (H/H′)·Y′, H the render's
//! decimators' response with the delay that the latency takes removed and H′
//! the reference's likewise, and ρ = Σ|Y − Ŷ|²/Σ|Ŷ|² over every channel. The
//! kernels' droop sinc^r is 1 and no equaliser runs, as `adaa.order` is 0, the
//! only order that the engine computes yet. The reference at a factor is
//! checked against the one at twice it by ρ′, each divided by its own
//! response: where 10 log₁₀ ρ′ lies at least 20 dB below 10 log₁₀ ρ the
//! metric is 10 log₁₀ ρ; elsewhere the reference is taken at twice its factor,
//! and so on, until the check holds, or until a doubling no longer lowers ρ′,
//! where the references resolve no more and the metric is 10 log₁₀(100ρ′) of
//! the factor before, the least that they resolve. Every quantity is a binary64, the transforms keptone-math's, so
//! that the metric is the same number wherever its renders are the same.

use core::f64::consts::LOG10_2;
use std::rc::Rc;

use keptone_engine::configuration::FeedbackModel;
use keptone_math::{exp2, fft, log2};
use keptone_model::settings::{self, Value};

use crate::render::{self, Frames, Options, Source};

/// A render's alias metric (MATH §16.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metric {
    /// The metric in decibels: `measured` where the reference resolves it,
    /// and otherwise `reference` + 20, the least that the references resolve.
    pub decibels: f64,
    /// 10 log₁₀ ρ: the render against the reference at `factor` times.
    pub measured: f64,
    /// 10 log₁₀ ρ′: the reference at `factor` times against the one at twice
    /// that.
    pub reference: f64,
    /// The reference's factor of oversampling that the metric took: 64, or a
    /// power of two above it where the check asked for one.
    pub factor: u64,
}

/// The first factor of the reference's oversampling (MATH §16.1).
pub const FIRST_FACTOR: u64 = 64;

/// A render's alias metric with the renders that gave it, which the spectra
/// across rates compare (MATH §16.2).
#[derive(Debug, Clone)]
pub struct Measured {
    /// The metric.
    pub metric: Metric,
    /// The render.
    pub render: Frames,
    /// The reference at the metric's factor.
    pub reference: Frames,
    /// The reference at twice the metric's factor.
    pub fine: Frames,
}

/// Why a metric was not made.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// A render, the render's own or a reference's, was not made.
    Render(render::Error),
    /// The render's feedback is `dx7-discrete`, whose timbre follows the
    /// engine's rate (MATH §9.6): it has no metric.
    Discrete,
    /// A render, the render's own or a reference's, did not reach its own end
    /// within `--max-seconds`: cut there, it would not take the output stage's
    /// response as a whole signal does, and has no metric.
    Unended,
    /// The reference holds nothing in the passband, against which a residual
    /// could be measured.
    Silent,
    /// The memory for the transforms cannot be had.
    Memory,
}

impl core::fmt::Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Render(error) => write!(formatter, "{error}"),
            Self::Discrete => write!(formatter, "feedback.model = dx7-discrete has no alias metric"),
            Self::Unended => write!(formatter, "a render does not end within --max-seconds"),
            Self::Silent => write!(formatter, "the reference holds nothing in the passband"),
            Self::Memory => write!(formatter, "the memory for the transforms cannot be had"),
        }
    }
}

impl std::error::Error for Error {}

/// The render's options with the reference's settings after its own: the
/// oversampling given, `adaa.order` 0, `resample.filter = fir` and the
/// stopband given.
fn referenced(options: &Options, factor: u64, stopband: f64) -> Options {
    let mut reference = options.clone();
    for (name, value) in [
        ("engine.oversampling", Value::Integer(factor)),
        ("adaa.order", Value::Choice(0)),
        ("resample.filter", Value::Choice(1)),
        ("resample.stopband_db", Value::Number(stopband)),
    ] {
        if let Some(number) = settings::number_of(name) {
            reference.settings.push((number, value));
        }
    }
    reference
}

/// A complex product.
fn product(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0.mul_add(b.0, -(a.1 * b.1)), a.0.mul_add(b.1, a.1 * b.0))
}

/// A complex quotient, a·conj(b)/|b|²: a·conj(b) by one fused product a
/// part, |b|² by one fused step, and each part divided by it.
pub(crate) fn quotient(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let size = b.0.mul_add(b.0, b.1 * b.1);
    let top = product(a, (b.0, -b.1));
    (top.0 / size, top.1 / size)
}

/// |a|².
fn norm(a: (f64, f64)) -> f64 {
    a.0.mul_add(a.0, a.1 * a.1)
}

/// Each channel's transform's bins from 0 to N/2, its samples [`placed`] in
/// N; none where its memory cannot be had, or where the frames do not fit N.
fn spectra(frames: &Frames, length: usize) -> Option<Vec<Vec<(f64, f64)>>> {
    let channels = usize::from(frames.channels);
    let mut out = Vec::new();
    out.try_reserve_exact(channels).ok()?;
    for channel in 0..channels {
        out.push(fft::real(&placed(frames, channel, length)?)?);
    }
    Some(out)
}

/// A channel's samples zero-padded to `length`, those before the latency at
/// the end, where a transform's circle puts the negative times that they stand
/// for (MATH §16.1); none where its memory cannot be had, or where the frames
/// do not fit the length.
pub(crate) fn placed(frames: &Frames, channel: usize, length: usize) -> Option<Vec<f64>> {
    let channels = usize::from(frames.channels);
    let mut padded = Vec::new();
    padded.try_reserve_exact(length).ok()?;
    padded.resize(length, 0.0);
    let early = frames.latency.min(length);
    for (n, &sample) in frames.samples.iter().skip(channel).step_by(channels).enumerate() {
        let place = if n < early { length - early + n } else { n - early };
        *padded.get_mut(place)? = sample;
    }
    Some(padded)
}

/// Σ|w₁(t)A − w₂(t)B|² over Σ|w₂(t)B|² at the passband's bins of two
/// renders' transforms, every channel, t = k/N cycles per host sample: ρ of
/// MATH §16.1 where w₁ is 1 and w₂ is H/H′, and ρ′ where each is the
/// reciprocal of its render's own response.
fn measure(
    a: &Frames,
    b: &Frames,
    weight_a: impl Fn(f64) -> (f64, f64),
    weight_b: impl Fn(f64) -> (f64, f64),
) -> Result<f64, Error> {
    let width = usize::from(a.channels).max(1);
    let longest = (a.samples.len() / width).max(b.samples.len() / width).max(1);
    let length = longest
        .checked_mul(2)
        .and_then(usize::checked_next_power_of_two)
        .ok_or(Error::Memory)?;
    let (spectra_a, spectra_b) = (
        spectra(a, length).ok_or(Error::Memory)?,
        spectra(b, length).ok_or(Error::Memory)?,
    );
    // N, a power of two, exactly.
    let size = exp2(f64::from(length.trailing_zeros()));
    let (host, passband) = (a.configuration.host_rate, a.configuration.passband_hz);
    let (mut residual, mut total) = (0.0_f64, 0.0_f64);
    for index in 0..=length / 2 {
        let turns = bin(index) / size;
        if turns * host > passband {
            break;
        }
        let (wa, wb) = (weight_a(turns), weight_b(turns));
        for (sa, sb) in spectra_a.iter().zip(&spectra_b) {
            let (ya, yb) = (product(wa, sa[index]), product(wb, sb[index]));
            residual += norm((ya.0 - yb.0, ya.1 - yb.1));
            total += norm(yb);
        }
    }
    if total > 0.0 {
        Ok(residual / total)
    } else {
        Err(Error::Silent)
    }
}

/// A bin's index as binary64: exact below 2⁵³, rounded to the nearest beyond,
/// where binary64 holds no finer frequency.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an index's binary64, exact below 2⁵³ and rounded once beyond"
)]
fn bin(index: usize) -> f64 {
    index as f64
}

/// 10 log₁₀ x.
fn decibels(x: f64) -> f64 {
    10.0 * LOG10_2 * log2(x)
}

/// The alias metric of the render of a patch that options give (MATH §16.1):
/// [`measured`]'s metric.
///
/// # Errors
///
/// Where [`measured`] gives none.
pub fn metric(source: Source<'_>, options: &Options) -> Result<Metric, Error> {
    measured(source, options).map(|measured| measured.metric)
}

/// The alias metric of the render of a patch that options give (MATH §16.1),
/// with the render and the pair of references that gave it: those at the
/// metric's factor and at twice it, where they resolve the render or where they
/// are the last that the doublings reach.
///
/// # Errors
///
/// Where a render is not made ([`render::frames`]), where the render's
/// feedback is `dx7-discrete`, where a render does not reach its own end within
/// `--max-seconds`, where the reference holds nothing in the passband, and
/// where the transforms' memory cannot be had. A reference whose factor would
/// pass 2⁶³ is not rendered: the metric is then the last pair's.
pub fn measured(source: Source<'_>, options: &Options) -> Result<Measured, Error> {
    let render = render::frames(source, options).map_err(Error::Render)?;
    if render.configuration.feedback.model == FeedbackModel::Dx7Discrete {
        return Err(Error::Discrete);
    }
    if !render.ended {
        return Err(Error::Unended);
    }
    let stopband = render.configuration.stopband_db + 20.0;
    let reference_at = |factor: u64| -> Result<Rc<Frames>, Error> {
        let frames = render::frames(source, &referenced(options, factor, stopband)).map_err(Error::Render)?;
        if frames.ended {
            Ok(Rc::new(frames))
        } else {
            Err(Error::Unended)
        }
    };
    let pair = |factor: u64, reference: Rc<Frames>, fine: Rc<Frames>| -> Result<Pair, Error> {
        let rho = measure(
            &render,
            &reference,
            |_| (1.0, 0.0),
            |turns| quotient(render.design.response(turns), reference.design.response(turns)),
        )?;
        let check = measure(
            &reference,
            &fine,
            |turns| quotient((1.0, 0.0), reference.design.response(turns)),
            |turns| quotient((1.0, 0.0), fine.design.response(turns)),
        )?;
        Ok((floor(decibels(rho), decibels(check), factor), (reference, fine)))
    };
    // The pairs at factors 64, 128, …, each reference rendered once: the
    // finer of a pair is the coarser of the next, which they share.
    let fine = reference_at(2 * FIRST_FACTOR)?;
    let first = pair(FIRST_FACTOR, reference_at(FIRST_FACTOR)?, Rc::clone(&fine))?;
    let mut coarse = Some((2 * FIRST_FACTOR, fine));
    let later = core::iter::from_fn(move || {
        let (factor, reference) = coarse.take()?;
        let twice = factor.checked_mul(2)?;
        Some(reference_at(twice).and_then(|fine| {
            let next = pair(factor, reference, Rc::clone(&fine))?;
            coarse = Some((twice, fine));
            Ok(next)
        }))
    });
    let (metric, (reference, fine)) = settled(first, later)?;
    Ok(Measured {
        metric,
        render,
        reference: owned(reference),
        fine: owned(fine),
    })
}

/// A pair's metric with its two references.
type Pair = (Metric, (Rc<Frames>, Rc<Frames>));

/// Frames that a pair held, owned again: taken out of their `Rc` where it is
/// the last, as it is once the doublings are over, and copied otherwise.
fn owned(frames: Rc<Frames>) -> Frames {
    Rc::try_unwrap(frames).unwrap_or_else(|shared| Frames::clone(&shared))
}

/// The metric that the pairs of references at doubling factors give, the
/// first and those that follow it (MATH §16.1), each with what it carries: the
/// first pair that resolves the render; or, where a pair's reference lies no
/// lower than the one before it, or no pair follows, the pair before's floor,
/// the least that the references resolve.
fn settled<T>(
    first: (Metric, T),
    later: impl Iterator<Item = Result<(Metric, T), Error>>,
) -> Result<(Metric, T), Error> {
    let mut pair = first;
    let mut later = later;
    loop {
        if let Some(metric) = resolved(pair.0) {
            return Ok((metric, pair.1));
        }
        let next = match later.next() {
            Some(next) => next?,
            None => return Ok(pair),
        };
        if next.0.reference >= pair.0.reference {
            return Ok(pair);
        }
        pair = next;
    }
}

/// A pair's metric where its references do not resolve the render: the
/// render's measure against the reference at `factor` and that reference's
/// against the one at twice it, in decibels, and the metric 20 dB above the
/// reference's, the least that the references resolve.
const fn floor(measured: f64, reference: f64, factor: u64) -> Metric {
    Metric {
        decibels: reference + 20.0,
        measured,
        reference,
        factor,
    }
}

/// A pair's metric where its references resolve the render: the reference's
/// measure lies at least 20 dB below the render's, so that the two references
/// differ by a tenth of the residual's amplitude at most (MATH §16.1), and the
/// metric is the render's measure.
fn resolved(pair: Metric) -> Option<Metric> {
    (pair.reference <= pair.measured - 20.0).then_some(Metric {
        decibels: pair.measured,
        ..pair
    })
}

#[cfg(test)]
mod tests {
    use super::{Error, decibels, floor, product, quotient, resolved, settled};

    #[test]
    fn decibels_of_powers_of_ten() {
        for (ratio, expected) in [(1.0, 0.0), (0.01, -20.0), (1e-12, -120.0), (100.0, 20.0)] {
            assert!((decibels(ratio) - expected).abs() <= 1e-12, "{ratio}");
        }
        assert_eq!(decibels(0.0), f64::NEG_INFINITY);
    }

    #[test]
    fn the_reference_resolves_from_20_db_below() {
        // Resolved, the metric is the render's measure; otherwise the floor,
        // 20 dB above the reference's.
        let at = |measured, reference| resolved(floor(measured, reference, 64));
        assert_eq!(at(-100.0, -120.0).map(|metric| metric.decibels), Some(-100.0));
        assert_eq!(at(-100.0, -119.0), None);
        assert_eq!(at(-150.0, -140.0), None);
        assert_eq!(floor(-150.0, -140.0, 128).decibels, -120.0);
        assert_eq!(at(f64::INFINITY, -140.0).map(|metric| metric.factor), Some(64));
    }

    #[test]
    fn the_references_double_until_they_resolve_or_resolve_no_more() {
        let at = |list: &[(f64, f64)]| {
            let mut pairs = (0_u32..)
                .zip(list)
                .map(|(doublings, &(measured, reference))| floor(measured, reference, 64 << doublings));
            let first = pairs.next().expect("a pair");
            settled((first, ()), pairs.map(|pair| Ok((pair, ())))).map(|(metric, ())| (metric.decibels, metric.factor))
        };
        // Resolved at the first pair, and at the third.
        assert_eq!(at(&[(-100.0, -125.0)]), Ok((-100.0, 64)));
        assert_eq!(
            at(&[(-100.0, -110.0), (-101.0, -115.0), (-102.0, -130.0)]),
            Ok((-102.0, 256))
        );
        // A pair whose reference lies no lower than the one before: the one
        // before's floor, at a tie too; and the last pair's where none follows.
        assert_eq!(
            at(&[(-100.0, -110.0), (-101.0, -115.0), (-101.0, -114.0)]),
            Ok((-95.0, 128))
        );
        assert_eq!(at(&[(-100.0, -110.0), (-100.0, -110.0)]), Ok((-90.0, 64)));
        assert_eq!(at(&[(-100.0, -110.0), (-101.0, -115.0)]), Ok((-95.0, 128)));
        // An error that a later pair meets ends it.
        let failing = [Err(Error::Unended)];
        assert_eq!(
            settled((floor(-100.0, -110.0, 64), ()), failing.into_iter()),
            Err(Error::Unended)
        );
    }

    #[test]
    fn complex_products_and_quotients() {
        assert_eq!(product((1.0, 2.0), (3.0, -4.0)), (11.0, 2.0));
        assert_eq!(quotient((11.0, 2.0), (3.0, -4.0)), (1.0, 2.0));
        assert_eq!(quotient((1.0, 0.0), (0.0, 1.0)), (0.0, -1.0));
    }
}
