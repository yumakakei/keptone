// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How far a render lies from the same signal rendered at another rate (docs/MATH.md §16.1).
//!
//! An input defines one signal, and a render at a host rate holds the band of it that the output's
//! kernel passes there whole. The engine computes a render at another rate by other quanta, other
//! panels and another kernel, so that what the two hold of the band that both pass differs by
//! their errors alone.
//!
//! Each render's frames, placed on a circle of T seconds with those before the latency at its end,
//! where the transform's circle puts the negative times that they stand for, are taken to the
//! bins k/T of their transform ([`fft::real_bins`], MATH §12.7) and divided by their rate, T the
//! least multiple of 1/300 s that holds both renders: each rate is a whole multiple of 300 Hz.
//! Over the bins up to the lesser of the two passbands and every channel ρ = Σ|Y − Ŷ|²/Σ|Ŷ|², and
//! the measure is 10 log₁₀ ρ dB.

use core::f64::consts::LOG10_2;

use keptone_engine::configuration::Configuration;
use keptone_math::kernel::Kernel;
use keptone_math::{MinMax, fft, log2};

use crate::render::{self, Frames, Options, Source};

/// The grid of the circles: T is a whole number of 300ths of a second.
const GRID: usize = 300;

/// Why a measure was not made.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// A render was not made.
    Render(render::Error),
    /// A render did not reach its own end within `--max-seconds`: cut there, it is not the whole
    /// signal's.
    Unended,
    /// A rate is no whole multiple of 300 Hz.
    Rate(f64),
    /// The other render holds nothing in the band.
    Silent,
    /// The memory for the transforms cannot be had.
    Memory,
}

impl core::fmt::Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Render(error) => write!(formatter, "{error}"),
            Self::Unended => write!(formatter, "a render does not end within --max-seconds"),
            Self::Rate(rate) => write!(formatter, "the rate {rate} is no whole multiple of 300 Hz"),
            Self::Silent => write!(formatter, "the other render holds nothing in the band"),
            Self::Memory => write!(formatter, "the memory for the transforms cannot be had"),
        }
    }
}

impl std::error::Error for Error {}

/// An index as binary64: exact below 2⁵³, rounded to the nearest beyond, where binary64 holds no
/// finer frequency.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an index's binary64, exact below 2⁵³ and rounded once beyond"
)]
pub(crate) fn bin(index: usize) -> f64 {
    index as f64
}

/// |a|².
pub(crate) fn norm(a: (f64, f64)) -> f64 {
    a.0.mul_add(a.0, a.1 * a.1)
}

/// 10 log₁₀ x.
pub(crate) fn decibels(x: f64) -> f64 {
    10.0 * LOG10_2 * log2(x)
}

/// The samples of a rate in 1/300 s, a whole number of them.
fn grid(rate: f64) -> Result<usize, Error> {
    (1..=100_000)
        .find(|&samples| (bin(samples * GRID) - rate).abs() <= 0.0)
        .ok_or(Error::Rate(rate))
}

/// The highest frequency in hertz that the output's kernel of a configuration passes whole.
pub(crate) fn passband(configuration: &Configuration) -> f64 {
    let rate = configuration.sample_rate;
    Kernel::new(configuration.kernel_half()).map_or(0.0, |kernel| kernel.passband() * rate)
}

/// The bins of a channel of a render's transform over a circle of so many samples, from 0 on.
fn spectrum(frames: &Frames, channel: usize, length: usize, count: usize) -> Option<Vec<(f64, f64)>> {
    let channels = usize::from(frames.channels);
    let mut circle = Vec::new();
    circle.try_reserve_exact(length).ok()?;
    circle.resize(length, 0.0);
    let early = frames.latency.min(length);
    for (n, &sample) in frames.samples.iter().skip(channel).step_by(channels).enumerate() {
        let place = if n < early { length - early + n } else { n - early };
        *circle.get_mut(place)? = sample;
    }
    fft::real_bins(&circle, count).map(|bins| bins.values)
}

/// How far two renders of one signal lie from each other in decibels, relatively to the second.
///
/// # Errors
///
/// Where a render did not end, a rate is no whole multiple of 300 Hz, the second render holds
/// nothing in the band, or the memory for the transforms cannot be had.
pub fn apart(first: &Frames, second: &Frames) -> Result<f64, Error> {
    if !(first.ended && second.ended) {
        return Err(Error::Unended);
    }
    let both = [first, second];
    let mut steps = 1;
    for frames in both {
        let grid = grid(frames.configuration.sample_rate)?;
        let taken = frames.samples.len() / usize::from(frames.channels);
        // The frames before the latency lie at the circle's end.
        steps = steps.max(taken.max(1).div_ceil(grid));
    }
    let seconds = bin(steps) / bin(GRID);
    let band = passband(&first.configuration).at_most(passband(&second.configuration));
    let highest = usize::try_from(render::whole((band * seconds).floor())).map_err(|_| Error::Memory)?;
    let count = highest.checked_add(1).ok_or(Error::Memory)?;
    let (mut residual, mut total) = (0.0_f64, 0.0_f64);
    for channel in 0..usize::from(first.channels) {
        let mut spectra = Vec::with_capacity(2);
        for frames in both {
            let rate = frames.configuration.sample_rate;
            let length = grid(rate)?.checked_mul(steps).ok_or(Error::Memory)?;
            let bins = spectrum(frames, channel, length, count).ok_or(Error::Memory)?;
            spectra.push(
                bins.into_iter()
                    .map(move |(x, y)| (x / rate, y / rate))
                    .collect::<Vec<_>>(),
            );
        }
        for (one, other) in spectra[0].iter().zip(&spectra[1]) {
            residual += norm((one.0 - other.0, one.1 - other.1));
            total += norm(*other);
        }
    }
    if total > 0.0 {
        Ok(decibels(residual / total))
    } else {
        Err(Error::Silent)
    }
}

/// How far the render of a patch that options give lies from the one at another rate, everything
/// else the same.
///
/// # Errors
///
/// Where a render is not made, and as [`apart`]'s.
pub fn measure(source: Source<'_>, options: &Options, other: f64) -> Result<f64, Error> {
    let one = render::frames(source, options).map_err(Error::Render)?;
    let options = Options {
        rate: other,
        ..options.clone()
    };
    apart(&one, &render::frames(source, &options).map_err(Error::Render)?)
}
