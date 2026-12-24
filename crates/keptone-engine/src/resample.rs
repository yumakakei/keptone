// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The decimators (docs/MATH.md §11.2): a part's cascade of ×2 halfband
//! stages from the engine's rate down to the host's, each a
//! Kaiser-windowed halfband, run a sample at a time.
//!
//! Stage j, from 1, takes its input at 2^(m−j+1) times the host's rate and
//! gives an output at each of its even input samples, from the inputs up to
//! that one, so that the cascade gives host sample i from the engine samples
//! up to M·i (MATH §11.1). The design comes from `keptone-math`'s
//! `kaiser::cascade`; the memory of every stage is
//! taken when the decimators are made, and running them allocates nothing.
//! Each stage's states whose magnitude lies below `engine.flush_below`, 2⁻⁵⁰⁰
//! by default, are set to 0 at each of its own input samples, after its
//! output (MATH §13.4).
//!
//! The design of a part's output filters, [`Design`], also gives the output's
//! latency and its response, which the alias metric takes (§16.1), with bounds of
//! its error and of its slope, which the spectra across rates take (§16.2).

use core::f64::consts::TAU;

use keptone_math::eft::two_product;
use keptone_math::{cos2pi, kaiser, room, sin2pi};

use crate::binary64::finite;
use crate::configuration::{Configuration, Refusal};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// χ, the error of the rotation by the output's delay: its phase, at most half
/// a turn, rounded once within u/2 of a turn, which turns it by at most πu,
/// and `cos2pi` and `sin2pi` adding μ = 1.457u: πu + μ(1 + πu) = 4.599u, as
/// `scripts/rounding_bounds.py` computes it for a chirp, raised.
const ROTATION: f64 = 4.61 * U;

/// p = (2 + u)u, a product of two complex numbers, two fused steps a part,
/// over the product of their sizes, raised.
const PRODUCT: f64 = 2.01 * U;

/// 2⁻⁴⁰, of which a bound is raised for its own roundings.
const MARGIN: f64 = f64::from_bits((1023 - 40) << 52);

/// 2⁻⁵⁰⁰, `engine.flush_below`'s default, below which a state is flushed to 0
/// (MATH §13.4) where a part's filters are given no other threshold.
pub(crate) const TINY: f64 = f64::from_bits((1023 - 500) << 52);

/// A state of magnitude below a threshold taken as 0, others as they are.
pub(crate) fn flushed(state: f64, below: f64) -> f64 {
    if state.abs() < below { 0.0 } else { state }
}

/// A Kaiser-windowed halfband stage (MATH §11.2): of 2d + 1 taps hₘ =
/// h_|m − d|, d odd, so that at each even input n it gives Σₘ hₘxₙ₋ₘ, its
/// delay d input samples. The taps at even distances from the middle but the
/// middle's are 0 and take no part: the sum runs over the pairs of inputs
/// at the odd distances j from the middle, from j = d down to 1, each pair's
/// sum rounded once and taken by one fused step, and the middle's input last,
/// times h₀ = 1/2.
#[derive(Debug, Clone)]
struct Windowed {
    /// The taps from h₀, d + 1 of them.
    taps: Vec<f64>,
    /// The last 2d + 1 inputs, each where it was written, the latest at
    /// `next − 1` round the ring.
    ring: Vec<f64>,
    /// Where the next input goes.
    next: usize,
    /// Whether its next input is an odd one.
    odd_next: bool,
}

impl Windowed {
    /// The stage of these taps, from h₀, at rest; none where its memory
    /// cannot be had or where it has no tap.
    fn new(taps: &[f64]) -> Option<Self> {
        let length = taps.len().checked_sub(1)?.checked_mul(2)?.checked_add(1)?;
        Some(Self {
            taps: room::copy(taps)?,
            ring: room::filled(length, 0.0)?,
            next: 0,
            odd_next: false,
        })
    }

    /// Takes one input sample and gives its output where the sample is an even
    /// one; the sample is then kept, as 0 where its magnitude lies below the
    /// threshold.
    fn push(&mut self, x: f64, below: f64) -> Option<f64> {
        let length = self.ring.len();
        let latest = self.next;
        self.ring[latest] = x;
        self.next = (latest + 1) % length;
        let even = !self.odd_next;
        self.odd_next = !self.odd_next;
        let out = even.then(|| {
            let half = self.taps.len() - 1;
            // The input m samples before the latest is at latest − m round the
            // ring, the middle's at m = d.
            let at = |m: usize| self.ring[(latest + length - m) % length];
            let mut sum = 0.0_f64;
            for j in (1..=half).rev().step_by(2) {
                let pair = finite(at(half - j) + at(half + j));
                sum = finite(self.taps[j].mul_add(pair, sum));
            }
            finite(self.taps[0].mul_add(at(half), sum))
        });
        self.ring[latest] = flushed(x, below);
        out
    }

    /// Sets every input it keeps to 0, its phase kept.
    fn zero(&mut self) {
        self.ring.fill(0.0);
    }

    /// As [`Windowed::new`] gives it: every input 0, and its next even.
    fn reset(&mut self) {
        self.zero();
        self.next = 0;
        self.odd_next = false;
    }

    /// Whether every input it keeps is 0.
    fn holds_zero(&self) -> bool {
        self.ring.iter().all(|&x| x == 0.0)
    }
}

/// A part's decimators (MATH §11.2): its m stages from the engine's rate down,
/// none at M = 1.
#[derive(Debug, Clone)]
pub struct Decimators {
    /// Its stages.
    stages: Vec<Windowed>,
    /// The magnitude below which a stage's state is set to 0 at each of its
    /// inputs, `engine.flush_below`, 2⁻⁵⁰⁰ unless it is given another.
    below: f64,
}

impl Decimators {
    /// No stage, as at M = 1: each sample at the engine's rate is the host's.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            stages: Vec::new(),
            below: TINY,
        }
    }

    /// The stages of these designs, from the engine's rate down,
    /// as `keptone-math`'s `kaiser::Cascade` holds them, at rest; none where
    /// their memory cannot be had or a design has no tap.
    #[must_use]
    pub fn new(stages: &[kaiser::Design]) -> Option<Self> {
        Self::taps(stages.iter().map(|stage| stage.taps.as_slice()))
    }

    /// The stages of these taps, each from h₀, d + 1 of them, d
    /// odd, from the engine's rate down, at rest; none where their memory
    /// cannot be had or a stage has no tap.
    pub fn taps<'a>(stages: impl ExactSizeIterator<Item = &'a [f64]>) -> Option<Self> {
        let mut built = room::empty(stages.len())?;
        for taps in stages {
            built.push(Windowed::new(taps)?);
        }
        Some(Self {
            stages: built,
            below: TINY,
        })
    }

    /// The same stages, their states set to 0 below a threshold at each of
    /// their inputs, `engine.flush_below` (MATH §13.4): 0 sets none.
    #[must_use]
    pub fn flushing_below(mut self, below: f64) -> Self {
        self.below = below;
        self
    }

    /// Takes one sample at the engine's rate, and gives the sample at the
    /// host's rate that the cascade gives after it, if any: at M = 1 the
    /// sample itself.
    pub fn push(&mut self, x: f64) -> Option<f64> {
        let below = self.below;
        self.stages.iter_mut().try_fold(x, |x, stage| stage.push(x, below))
    }

    /// Sets every state to 0 (MATH §13.4), each stage's phase kept, so that
    /// the cascade goes on giving its outputs at the same samples.
    pub fn zero(&mut self) {
        self.stages.iter_mut().for_each(Windowed::zero);
    }

    /// Takes them back to where they were made: every stage's states 0, as
    /// [`Decimators::zero`] sets them, and its next input its first, so that
    /// the next engine sample gives a host sample (MATH §0.3).
    pub fn reset(&mut self) {
        self.stages.iter_mut().for_each(Windowed::reset);
    }

    /// Whether every state holds 0, so that the cascade gives 0 until a sample
    /// that is not 0 comes.
    #[must_use]
    pub fn holds_zero(&self) -> bool {
        self.stages.iter().all(Windowed::holds_zero)
    }
}

/// The design of a configuration's output filters (MATH §11.2, §14), which every
/// part's take: the decimators' stages, with the output's latency Nₗₐₜ in host
/// samples and the output's offset sₒᵤₜ in engine samples (§10.1): the least
/// whole number of engine samples, at least the reach R of the discontinuities'
/// residuals (§10.2), for which sₒᵤₜ/M plus the decimators' delay is a whole
/// number, Nₗₐₜ.
#[derive(Debug, Clone)]
pub struct Design {
    /// The stages' designs, none at M = 1.
    cascade: kaiser::Cascade,
    /// `engine.flush_below`, which a part's filters take.
    below: f64,
    /// Nₗₐₜ.
    latency: u64,
    /// sₒᵤₜ.
    delay: u64,
}

impl Design {
    /// The design of a configuration's output filters. With R the reach of the
    /// discontinuities' residuals in engine samples (MATH §10.2), the
    /// decimators' delay is Σⱼ dⱼ/2^(m−j+1) host samples, which with
    /// sₒᵤₜ = M⌈(R + Σⱼ dⱼ2^(j−1))/M⌉ − Σⱼ dⱼ2^(j−1), in whole numbers, makes
    /// Nₗₐₜ that ceiling; with no stage, at M = 1, sₒᵤₜ = Nₗₐₜ = R.
    ///
    /// # Errors
    ///
    /// [`Refusal::Decimators`] where the decimators cannot be made: where
    /// their memory cannot be had, where a stage's length would pass
    /// 2⁶⁴ − 1 or the 7.5·10¹⁴ taps a half beyond which binary64 bounds no
    /// stopband, or where the latency would pass 2⁶⁴ − 1.
    pub fn new(configuration: &Configuration) -> Result<Self, Refusal> {
        Self::of(configuration).ok_or(Refusal::Decimators)
    }

    /// [`Design::new`]'s, none where it cannot be made.
    fn of(configuration: &Configuration) -> Option<Self> {
        let (host, stages) = (configuration.host_rate, configuration.stages);
        let (passband, attenuation) = (configuration.passband_hz, configuration.stopband_db);
        let cascade = kaiser::cascade(host, stages, passband, attenuation)?;
        // Σⱼ dⱼ2^(j−1), the delay in engine samples, each dⱼ below 2⁵⁰,
        // as far as a design's bound reaches (MATH §11.2), and j at
        // most 63, so that it holds in u128 with the reach.
        let mut samples: u128 = 0;
        for (j, stage) in (0_u32..).zip(&cascade.stages) {
            let half = u128::try_from(stage.taps.len().checked_sub(1)?).ok()?;
            samples = samples.checked_add(half.checked_shl(j)?)?;
        }
        let factor = 1_u128.checked_shl(stages)?;
        let reach = u128::try_from(configuration.reach).ok()?;
        let latency = samples.checked_add(reach)?.div_ceil(factor);
        Some(Self {
            cascade,
            below: configuration.flush_below,
            latency: u64::try_from(latency).ok()?,
            delay: u64::try_from(latency.checked_mul(factor)? - samples).ok()?,
        })
    }

    /// Nₗₐₜ, the output's latency in host samples, which the host is told.
    #[must_use]
    pub const fn latency(&self) -> u64 {
        self.latency
    }

    /// sₒᵤₜ, the engine samples by which the output's instant lies before the
    /// sample's (MATH §10.1), and by which the engine delays a part's sum
    /// before its decimators, so that the output's latency is Nₗₐₜ.
    #[must_use]
    pub const fn delay(&self) -> u64 {
        self.delay
    }

    /// The output's response at t = `turns` cycles per host sample with the
    /// delay that the output's latency takes removed, which the alias metric
    /// takes (MATH §16.1), the decimators' Hdec(t)·e^(2πitd), as (real,
    /// imaginary) parts, d the cascade's delay in host samples: 1 with
    /// no stage. The phase td is taken modulo 1 exactly through a two-product
    /// and rounded once, and each part of the product is fused.
    #[must_use]
    pub fn response(&self, turns: f64) -> (f64, f64) {
        let h = self.cascade.response(turns);
        let (high, low) = two_product(turns, self.cascade.delay);
        let phase = (high - high.round_ties_even()) + low;
        let (c, s) = (cos2pi(phase), sin2pi(phase));
        (h.0.mul_add(c, -(h.1 * s)), h.0.mul_add(s, h.1 * c))
    }

    /// A bound of the error of [`Design::response`] at t = `turns` (MATH §11.2):
    /// with b the cascade's bound at t, [`kaiser::Cascade::bound`], and Ĥ its
    /// response as computed, |Ĥ| taken at
    /// most |re| + |im|, the rotation by the delay within χ = 4.61u and the
    /// fused product within p = (2 + u)u: b(1 + χ) + (|Ĥ| + b)χ + p|Ĥ|(1 + χ),
    /// raised by 2⁻⁴⁰ for the bound's own roundings; 0 with no stage, where the
    /// response is 1 exactly.
    #[must_use]
    pub fn response_bound(&self, turns: f64) -> f64 {
        if self.cascade.stages.is_empty() {
            return 0.0;
        }
        let (h, bound) = (self.cascade.response(turns), self.cascade.bound(turns));
        let size = h.0.abs() + h.1.abs();
        let total = bound.mul_add(1.0 + ROTATION, (size + bound) * ROTATION) + PRODUCT * size * (1.0 + ROTATION);
        let raised = total.mul_add(MARGIN, total);
        if raised.is_finite() { raised } else { f64::INFINITY }
    }

    /// A bound of the size of [`Design::response`]'s derivative in t, |dH/dt| a
    /// turn, at every frequency (MATH §11.2), so that the response at a
    /// frequency rounded by δ lies within δ times it of the response at the
    /// frequency itself: the decimators'
    /// e^(2πitδ)·H(t), δ the delay that the latency takes, has a derivative at
    /// most |H′| + 2π|δ||H|, the cascade's slope and 2π|δ| times its peak,
    /// [`kaiser::Cascade::slope`] and
    /// [`kaiser::Cascade::peak`], raised by 2⁻⁴⁰ of itself for the three
    /// roundings that form it; 0 with no stage, where the response is 1.
    #[must_use]
    pub fn response_slope(&self) -> f64 {
        let total = (TAU * self.cascade.delay.abs()).mul_add(self.cascade.peak(), self.cascade.slope());
        let raised = total.mul_add(MARGIN, total);
        if raised.is_finite() { raised } else { f64::INFINITY }
    }

    /// A part's decimators of this design, at rest, flushing their states
    /// below `engine.flush_below`; none where their memory cannot be had.
    #[must_use]
    pub fn decimators(&self) -> Option<Decimators> {
        Decimators::new(&self.cascade.stages).map(|decimators| decimators.flushing_below(self.below))
    }
}
