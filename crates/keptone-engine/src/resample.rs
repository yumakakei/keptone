// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The decimators (docs/MATH.md §11.2): a part's cascade of ×2 halfband
//! stages from the engine's rate down to the host's, each stage a
//! two-path polyphase allpass under `resample.filter = iir` or a
//! Kaiser-windowed halfband under `fir`, run a sample at a time.
//!
//! Stage j, from 1, takes its input at 2^(m−j+1) times the host's rate and
//! gives an output at each of its even input samples, from the inputs up to
//! that one, so that the cascade gives host sample i from the engine samples
//! up to M·i (MATH §11.1). The designs come from `keptone-math`'s
//! `halfband::cascade` and `kaiser::cascade`; the memory of every stage is
//! taken when the decimators are made, and running them allocates nothing.
//! Each stage's states whose magnitude lies below `engine.flush_below`, 2⁻⁵⁰⁰
//! by default, are set to 0 at each of its own input samples, after its
//! output (MATH §13.4).
//!
//! The design of a part's output filters, [`Design`], also holds the
//! equaliser's taps where one runs (§10.7), which `crate::equaliser` runs
//! before the decimators, and gives the output's response that the alias
//! metric takes (§16.1), with bounds of its error and of its slope where the
//! kernels' order is 0, which the spectra across rates take (§16.2).

use core::f64::consts::TAU;

use keptone_math::eft::two_product;
use keptone_math::{cos2pi, droop, halfband, kaiser, sin2pi, sinc};

use crate::binary64::{finite, scaled};
use crate::configuration::{Configuration, Filter, Refusal};
use crate::equaliser::{self, Equaliser};
use crate::graph::alignment::need;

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

/// One first-order allpass section (a + z⁻¹)/(1 + az⁻¹) of a path, at the
/// path's rate, half its stage's input rate.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Section {
    /// Its coefficient a, in (0, 1).
    coefficient: f64,
    /// Its last input x₁.
    input: f64,
    /// Its last output y₁.
    output: f64,
}

impl Section {
    /// Its output for an input: y = a(x − y₁) + x₁, the difference rounded
    /// once and the rest one fused step, each no further than binary64's
    /// largest finite number (MATH §0.5).
    fn run(&mut self, x: f64) -> f64 {
        let y = finite(self.coefficient.mul_add(finite(x - self.output), self.input));
        self.input = x;
        self.output = y;
        y
    }
}

/// One path of an elliptic stage: its sections in the order of their
/// coefficients' numbers, each the input of the next.
fn run(path: &mut [Section], x: f64) -> f64 {
    path.iter_mut().fold(x, |x, section| section.run(x))
}

/// An elliptic halfband stage of `iir` (MATH §11.2): H(z) = (A₀(z²) +
/// z⁻¹A₁(z²))/2, the coefficients alternating between the paths, the
/// odd-numbered in A₀ and the even-numbered in A₁. Its input xₙ of even n = 2k
/// goes through A₀ at half the input rate, that of odd n = 2k − 1 through A₁,
/// and at each even n it gives yₖ = ((A₀e)ₖ + (A₁o)ₖ)/2, eₖ = x₂ₖ and oₖ =
/// x₂ₖ₋₁, H's output at n = 2k.
#[derive(Debug, Clone)]
struct Elliptic {
    /// Path 0's sections, A₀.
    even: Vec<Section>,
    /// Path 1's sections, A₁.
    odd: Vec<Section>,
    /// Path 1's output for the odd input before the next even one, 0 before
    /// any.
    pending: f64,
    /// Whether its next input is an odd one.
    odd_next: bool,
}

impl Elliptic {
    /// The stage of these coefficients at rest; none where its memory cannot
    /// be had.
    fn new(coefficients: &[f64]) -> Option<Self> {
        let section = |&coefficient: &f64| Section {
            coefficient,
            input: 0.0,
            output: 0.0,
        };
        let mut even = Vec::new();
        even.try_reserve_exact(coefficients.len().div_ceil(2)).ok()?;
        even.extend(coefficients.iter().step_by(2).map(section));
        let mut odd = Vec::new();
        odd.try_reserve_exact(coefficients.len() / 2).ok()?;
        odd.extend(coefficients.iter().skip(1).step_by(2).map(section));
        Some(Self {
            even,
            odd,
            pending: 0.0,
            odd_next: false,
        })
    }

    /// Takes one input sample, and gives its output where the sample is an
    /// even one: half the paths' sum, rounded once, no further than binary64's
    /// largest finite number. Its states below the threshold are then set to 0.
    fn push(&mut self, x: f64, below: f64) -> Option<f64> {
        let out = if self.odd_next {
            self.pending = run(&mut self.odd, x);
            None
        } else {
            let even = run(&mut self.even, x);
            Some(0.5 * finite(even + self.pending))
        };
        self.odd_next = !self.odd_next;
        for section in self.even.iter_mut().chain(self.odd.iter_mut()) {
            section.input = flushed(section.input, below);
            section.output = flushed(section.output, below);
        }
        self.pending = flushed(self.pending, below);
        out
    }

    /// Sets every state to 0, its phase kept, so that it goes on giving its
    /// outputs at the same samples.
    fn zero(&mut self) {
        for section in self.even.iter_mut().chain(self.odd.iter_mut()) {
            section.input = 0.0;
            section.output = 0.0;
        }
        self.pending = 0.0;
    }

    /// As [`Elliptic::new`] gives it: every state 0, and its next input even.
    fn reset(&mut self) {
        self.zero();
        self.odd_next = false;
    }

    /// Whether every state holds 0.
    fn holds_zero(&self) -> bool {
        self.pending == 0.0
            && self
                .even
                .iter()
                .chain(&self.odd)
                .all(|section| section.input == 0.0 && section.output == 0.0)
    }
}

/// A Kaiser-windowed halfband stage of `fir` (MATH §11.2): of 2d + 1 taps hₘ =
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
        let mut kept = Vec::new();
        kept.try_reserve_exact(taps.len()).ok()?;
        kept.extend_from_slice(taps);
        let mut ring = Vec::new();
        ring.try_reserve_exact(length).ok()?;
        ring.resize(length, 0.0);
        Some(Self {
            taps: kept,
            ring,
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
    stages: Stages,
    /// The magnitude below which a stage's state is set to 0 at each of its
    /// inputs, `engine.flush_below`, 2⁻⁵⁰⁰ unless it is given another.
    below: f64,
}

/// The stages of a cascade.
#[derive(Debug, Clone)]
enum Stages {
    /// No stage: the engine runs at the host's rate.
    None,
    /// Elliptic halfbands, `resample.filter = iir`.
    Elliptic(Vec<Elliptic>),
    /// Kaiser-windowed halfbands, `fir`.
    Windowed(Vec<Windowed>),
}

impl Decimators {
    /// No stage, as at M = 1: each sample at the engine's rate is the host's.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            stages: Stages::None,
            below: TINY,
        }
    }

    /// Elliptic stages of these coefficients, from the engine's rate down, as
    /// `keptone-math`'s `halfband::Cascade` holds them, at rest; none where
    /// their memory cannot be had.
    #[must_use]
    pub fn elliptic(stages: &[Vec<f64>]) -> Option<Self> {
        if stages.is_empty() {
            return Some(Self::none());
        }
        let mut built = Vec::new();
        built.try_reserve_exact(stages.len()).ok()?;
        for coefficients in stages {
            built.push(Elliptic::new(coefficients)?);
        }
        Some(Self {
            stages: Stages::Elliptic(built),
            below: TINY,
        })
    }

    /// Kaiser-windowed stages of these designs, from the engine's rate down,
    /// as `keptone-math`'s `kaiser::Cascade` holds them, at rest; none where
    /// their memory cannot be had or a design has no tap.
    #[must_use]
    pub fn windowed(stages: &[kaiser::Design]) -> Option<Self> {
        Self::taps(stages.iter().map(|stage| stage.taps.as_slice()))
    }

    /// Kaiser-windowed stages of these taps, each from h₀, d + 1 of them, d
    /// odd, from the engine's rate down, at rest; none where their memory
    /// cannot be had or a stage has no tap.
    pub fn taps<'a>(stages: impl ExactSizeIterator<Item = &'a [f64]>) -> Option<Self> {
        if stages.len() == 0 {
            return Some(Self::none());
        }
        let mut built = Vec::new();
        built.try_reserve_exact(stages.len()).ok()?;
        for taps in stages {
            built.push(Windowed::new(taps)?);
        }
        Some(Self {
            stages: Stages::Windowed(built),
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
        match &mut self.stages {
            Stages::None => Some(x),
            Stages::Elliptic(stages) => stages.iter_mut().try_fold(x, |x, stage| stage.push(x, below)),
            Stages::Windowed(stages) => stages.iter_mut().try_fold(x, |x, stage| stage.push(x, below)),
        }
    }

    /// Sets every state to 0 (MATH §13.4), each stage's phase kept, so that
    /// the cascade goes on giving its outputs at the same samples.
    pub fn zero(&mut self) {
        match &mut self.stages {
            Stages::None => {}
            Stages::Elliptic(stages) => stages.iter_mut().for_each(Elliptic::zero),
            Stages::Windowed(stages) => stages.iter_mut().for_each(Windowed::zero),
        }
    }

    /// Takes them back to where they were made: every stage's states 0, as
    /// [`Decimators::zero`] sets them, and its next input its first, so that
    /// the next engine sample gives a host sample (MATH §0.3).
    pub fn reset(&mut self) {
        match &mut self.stages {
            Stages::None => {}
            Stages::Elliptic(stages) => stages.iter_mut().for_each(Elliptic::reset),
            Stages::Windowed(stages) => stages.iter_mut().for_each(Windowed::reset),
        }
    }

    /// Whether every state holds 0, so that the cascade gives 0 until a sample
    /// that is not 0 comes.
    #[must_use]
    pub fn holds_zero(&self) -> bool {
        match &self.stages {
            Stages::None => true,
            Stages::Elliptic(stages) => stages.iter().all(Elliptic::holds_zero),
            Stages::Windowed(stages) => stages.iter().all(Windowed::holds_zero),
        }
    }
}

/// The design of a configuration's output filters (MATH §10.7, §11.2, §14),
/// which every part's filters take: the decimators' stages and the
/// equaliser's taps where one runs, with the output's latency Nₗₐₜ in host
/// samples and the output's offset sₒᵤₜ in engine samples (§10.5): the least
/// whole number of engine samples, at least the kernels' need for every graph
/// of `graph.operators` operators ([`need`]), for which sₒᵤₜ/M plus the
/// decimators' delay is a whole number, Nₗₐₜ. The equaliser is
/// minimum-phase and takes no part of the latency; its response is the
/// output's.
#[derive(Debug, Clone)]
pub struct Design {
    /// The stages' coefficients or taps.
    cascade: Cascade,
    /// `engine.flush_below`, which a part's filters take.
    below: f64,
    /// Nₗₐₜ.
    latency: u64,
    /// sₒᵤₜ.
    delay: u64,
    /// The equaliser's design, where one runs (MATH §10.7).
    equaliser: Option<droop::Design>,
    /// r, the kernels' order, whose droop sincʳ the output's response takes.
    order: u32,
    /// m, M = 2ᵐ.
    stages: u32,
}

/// A design's stages.
#[derive(Debug, Clone)]
enum Cascade {
    /// No stage, at M = 1.
    None,
    /// Elliptic halfbands.
    Elliptic(halfband::Cascade),
    /// Kaiser-windowed halfbands.
    Windowed(kaiser::Cascade),
}

impl Design {
    /// The design of a configuration's output filters: its equaliser's, as
    /// [`equaliser::design`] gives it, and its decimators'. With s the need in
    /// engine samples, half of [`need`]'s half samples rounded up, or under no
    /// kernel the reach R of the discontinuities' ring where that is more
    /// (MATH §10.5, §10.10): under `iir`
    /// the decimators' delay is their group delay at 0 Hz rounded to a whole
    /// host sample, so that sₒᵤₜ = M⌈s/M⌉ and Nₗₐₜ that sample and ⌈s/M⌉;
    /// under `fir` it is Σⱼ dⱼ/2^(m−j+1) host samples, which with
    /// sₒᵤₜ = M⌈(s + Σⱼ dⱼ2^(j−1))/M⌉ − Σⱼ dⱼ2^(j−1), in whole numbers, makes
    /// Nₗₐₜ that ceiling; with no stage, at M = 1, sₒᵤₜ = Nₗₐₜ = s.
    ///
    /// # Errors
    ///
    /// [`Refusal::Decimators`] where the decimators cannot be made: where
    /// their memory cannot be had, where a windowed stage's length would pass
    /// 2⁶⁴ − 1 or the 7.5·10¹⁴ taps a half beyond which binary64 bounds no
    /// stopband, or where the kernels' need passes 2⁶⁴ − 1; and
    /// [`Refusal::Equaliser`] where the equaliser cannot be designed.
    pub fn new(configuration: &Configuration) -> Result<Self, Refusal> {
        let decimated = Self::decimated(configuration).ok_or(Refusal::Decimators)?;
        Ok(Self {
            equaliser: equaliser::design(configuration)?,
            ..decimated
        })
    }

    /// The design of a configuration's decimators, with no equaliser; none
    /// where it cannot be made.
    fn decimated(configuration: &Configuration) -> Option<Self> {
        let (host, stages) = (configuration.host_rate, configuration.stages);
        let (passband, attenuation) = (configuration.passband_hz, configuration.stopband_db);
        let kernels = need(configuration.operators, configuration.kernel)?.div_ceil(2);
        let least = if configuration.kernel.order == 0 {
            kernels.max(u64::try_from(configuration.reach).ok()?)
        } else {
            kernels
        };
        let order = u32::from(configuration.kernel.order);
        if stages == 0 {
            return Some(Self {
                cascade: Cascade::None,
                below: configuration.flush_below,
                latency: least,
                delay: least,
                equaliser: None,
                order,
                stages,
            });
        }
        match configuration.filter {
            Filter::Elliptic => {
                let cascade = halfband::cascade(host, stages, passband, attenuation)?;
                let factor = 1_u64.checked_shl(stages)?;
                let after = least.div_ceil(factor);
                Some(Self {
                    latency: whole(cascade.whole_delay())?.checked_add(after)?,
                    cascade: Cascade::Elliptic(cascade),
                    below: configuration.flush_below,
                    delay: after.checked_mul(factor)?,
                    equaliser: None,
                    order,
                    stages,
                })
            }
            Filter::Windowed => {
                let cascade = kaiser::cascade(host, stages, passband, attenuation)?;
                // Σⱼ dⱼ2^(j−1), the delay in engine samples, each dⱼ below 2⁵⁰,
                // as far as a design's bound reaches (MATH §11.2), and j at
                // most 63, so that it holds in u128 with the need.
                let mut samples: u128 = 0;
                for (j, stage) in (0_u32..).zip(&cascade.stages) {
                    let half = u128::try_from(stage.taps.len().checked_sub(1)?).ok()?;
                    samples = samples.checked_add(half.checked_shl(j)?)?;
                }
                let factor = 1_u128.checked_shl(stages)?;
                let latency = samples.checked_add(u128::from(least))?.div_ceil(factor);
                Some(Self {
                    cascade: Cascade::Windowed(cascade),
                    below: configuration.flush_below,
                    latency: u64::try_from(latency).ok()?,
                    delay: u64::try_from(latency.checked_mul(factor)? - samples).ok()?,
                    equaliser: None,
                    order,
                    stages,
                })
            }
        }
    }

    /// Nₗₐₜ, the output's latency in host samples, which the host is told.
    #[must_use]
    pub const fn latency(&self) -> u64 {
        self.latency
    }

    /// sₒᵤₜ, the engine samples by which the output's instant lies before the
    /// sample's (MATH §10.5), and by which the engine delays a part's sum
    /// before its decimators, so that the output's latency is Nₗₐₜ.
    #[must_use]
    pub const fn delay(&self) -> u64 {
        self.delay
    }

    /// The output's response at t = `turns` cycles per host sample with the
    /// delay that the output's latency takes removed, which the alias metric
    /// takes (MATH §16.1), as (real, imaginary) parts: the kernels' droop
    /// sincʳ(t/M), the equaliser's response at t/M where one runs, by
    /// `droop::response`, and the decimators' Hdec(t)·e^(2πitd), whose product
    /// is formed in that order, each product rounded once and fused where two
    /// are summed. At r = 0, with no droop and no equaliser, the decimators'
    /// alone, as [`Design::decimated_response`] gives it.
    #[must_use]
    pub fn response(&self, turns: f64) -> (f64, f64) {
        let decimated = self.decimated_response(turns);
        if self.order == 0 {
            return decimated;
        }
        // t/M, exact but in the subnormals.
        let engine = scaled(turns, -f64::from(self.stages));
        let one = sinc(engine);
        let droop = (1..self.order).fold(one, |product, _| product * one);
        let (re, im) = match &self.equaliser {
            Some(design) => droop::response(&design.taps.values, engine),
            None => (1.0, 0.0),
        };
        let (a, b) = (droop * re, droop * im);
        let (c, d) = decimated;
        (a.mul_add(c, -(b * d)), a.mul_add(d, b * c))
    }

    /// The decimators' response at t = `turns` cycles per host sample with the
    /// delay that the output's latency takes removed, Hdec(t)·e^(2πitd), as
    /// (real, imaginary) parts: d is the elliptic cascade's delay at 0 Hz
    /// rounded to a whole host sample, or the windowed cascade's delay; 1 with
    /// no stage. The phase td is taken modulo 1 exactly through a two-product
    /// and rounded once, and each part of the product is fused.
    #[must_use]
    pub fn decimated_response(&self, turns: f64) -> (f64, f64) {
        let (h, delay) = match &self.cascade {
            Cascade::None => return (1.0, 0.0),
            Cascade::Elliptic(cascade) => (cascade.response(turns), cascade.whole_delay()),
            Cascade::Windowed(cascade) => (cascade.response(turns), cascade.delay),
        };
        let (high, low) = two_product(turns, delay);
        let phase = (high - high.round_ties_even()) + low;
        let (c, s) = (cos2pi(phase), sin2pi(phase));
        (h.0.mul_add(c, -(h.1 * s)), h.0.mul_add(s, h.1 * c))
    }

    /// A bound of the error of [`Design::response`] at t = `turns` (MATH §11.2):
    /// at the kernels' order 0, where the response is the decimators' alone,
    /// with b the cascade's bound at t, [`halfband::Cascade::bound`] or
    /// [`kaiser::Cascade::bound`], and Ĥ its response as computed, |Ĥ| taken at
    /// most |re| + |im|, the rotation by the delay within χ = 4.61u and the
    /// fused product within p = (2 + u)u: b(1 + χ) + (|Ĥ| + b)χ + p|Ĥ|(1 + χ),
    /// raised by 2⁻⁴⁰ for the bound's own roundings; 0 with no stage, where the
    /// response is 1 exactly. +∞ where the order is above 0: no bound of the
    /// kernels' droop and the equaliser's response is kept here, as no render
    /// takes them, the engine refusing `adaa.order` above 0.
    #[must_use]
    pub fn response_bound(&self, turns: f64) -> f64 {
        if self.order > 0 {
            return f64::INFINITY;
        }
        let (h, bound) = match &self.cascade {
            Cascade::None => return 0.0,
            Cascade::Elliptic(cascade) => (cascade.response(turns), cascade.bound(turns)),
            Cascade::Windowed(cascade) => (cascade.response(turns), cascade.bound(turns)),
        };
        let size = h.0.abs() + h.1.abs();
        let total = bound.mul_add(1.0 + ROTATION, (size + bound) * ROTATION) + PRODUCT * size * (1.0 + ROTATION);
        let raised = total.mul_add(MARGIN, total);
        if raised.is_finite() { raised } else { f64::INFINITY }
    }

    /// A bound of the size of [`Design::response`]'s derivative in t, |dH/dt| a
    /// turn, at every frequency (MATH §11.2), so that the response at a
    /// frequency rounded by δ lies within δ times it of the response at the
    /// frequency itself: at the kernels' order 0, the decimators'
    /// e^(2πitδ)·H(t), δ the delay that the latency takes, has a derivative at
    /// most |H′| + 2π|δ||H|, the cascade's slope and 2π|δ| times its peak,
    /// [`halfband::Cascade::slope`] and 1, or [`kaiser::Cascade::slope`] and
    /// [`kaiser::Cascade::peak`], raised by 2⁻⁴⁰ of itself for the three
    /// roundings that form it; 0 with no stage, where the response is 1; and
    /// +∞ where the order is above 0, as [`Design::response_bound`] is.
    #[must_use]
    pub fn response_slope(&self) -> f64 {
        if self.order > 0 {
            return f64::INFINITY;
        }
        let (slope, peak, delay) = match &self.cascade {
            Cascade::None => return 0.0,
            Cascade::Elliptic(cascade) => (cascade.slope(), 1.0, cascade.whole_delay()),
            Cascade::Windowed(cascade) => (cascade.slope(), cascade.peak(), cascade.delay),
        };
        let total = (TAU * delay.abs()).mul_add(peak, slope);
        let raised = total.mul_add(MARGIN, total);
        if raised.is_finite() { raised } else { f64::INFINITY }
    }

    /// The equaliser's design, where one runs (MATH §10.7).
    #[must_use]
    pub const fn equalisation(&self) -> Option<&droop::Design> {
        self.equaliser.as_ref()
    }

    /// A part's equaliser of this design, at rest, the inputs that it keeps
    /// set to 0 below `engine.flush_below`, or one that gives each sample as
    /// it is where none runs; none where its memory cannot be had.
    #[must_use]
    pub fn equaliser(&self) -> Option<Equaliser> {
        match &self.equaliser {
            None => Some(Equaliser::none()),
            Some(design) => Equaliser::of(&design.taps.values).map(|built| built.flushing_below(self.below)),
        }
    }

    /// A part's decimators of this design, at rest, flushing their states
    /// below `engine.flush_below`; none where their memory cannot be had.
    #[must_use]
    pub fn decimators(&self) -> Option<Decimators> {
        let built = match &self.cascade {
            Cascade::None => Some(Decimators::none()),
            Cascade::Elliptic(cascade) => Decimators::elliptic(&cascade.stages),
            Cascade::Windowed(cascade) => Decimators::windowed(&cascade.stages),
        };
        built.map(|decimators| decimators.flushing_below(self.below))
    }
}

/// A whole binary64 of [0, 2⁶⁴) as a u64, none beyond.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly, which the test before it ensures"
)]
fn whole(value: f64) -> Option<u64> {
    ((0.0..18_446_744_073_709_551_616.0).contains(&value) && value.fract() == 0.0).then_some(value as u64)
}
