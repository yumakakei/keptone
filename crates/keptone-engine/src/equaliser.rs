// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The droop equaliser in the engine (docs/MATH.md §10.7, §14): each part's
//! minimum-phase FIR at the engine's rate, which takes the part's sum before
//! its decimators where `adaa.droop_eq` asks for it, its taps those of
//! `keptone-math`'s `droop::design`, run a sample at a time.
//!
//! The design is made and every part's memory taken when the engine is
//! prepared, and running the equaliser allocates nothing. The inputs that it
//! keeps whose magnitude lies below `engine.flush_below` are set to 0 after
//! each of its outputs (MATH §13.4).

use keptone_math::droop;

use crate::binary64::finite;
use crate::configuration::{Configuration, DroopEq, Refusal};
use crate::resample::{TINY, flushed};

/// The equaliser that a configuration asks for (MATH §10.7): none where its
/// kernel's order r is 0, which leaves no droop, under `off`, and under
/// `auto` where the droop at the passband's edge lies within the tolerance
/// (`droop::needed`); else the design of `droop::design` for the passband
/// tₚ = fₚ/fₑ cycles per engine sample, rounded once from fₚ =
/// `output.passband_hz`, the order r, the cap `adaa.droop_eq_max_db` and the
/// tolerance `adaa.droop_eq_tolerance_db`.
///
/// # Errors
///
/// [`Refusal::Equaliser`] where the design cannot be made: where its memory
/// cannot be had, or where the cap or the tolerance is not a finite number
/// above 0, which the settings' bounds never give.
pub fn design(configuration: &Configuration) -> Result<Option<droop::Design>, Refusal> {
    let order = u32::from(configuration.kernel.order);
    let passband = configuration.passband_hz / configuration.sample_rate;
    let tolerance = configuration.droop_eq_tolerance_db;
    let wanted = order > 0
        && match configuration.droop_eq {
            DroopEq::Auto => droop::needed(passband, order, tolerance),
            DroopEq::On => true,
            DroopEq::Off => false,
        };
    if !wanted {
        return Ok(None);
    }
    droop::design(passband, order, configuration.droop_eq_max_db, tolerance)
        .map(Some)
        .ok_or(Refusal::Equaliser)
}

/// A part's equaliser (MATH §10.7, §14): the J + 1 taps of a design, from h₀,
/// run a sample at a time at the engine's rate; or none, which gives each
/// sample as it is.
#[derive(Debug, Clone)]
pub struct Equaliser {
    /// Its taps and the inputs that it keeps, none where no equaliser runs.
    filter: Option<Filter>,
    /// The magnitude below which a kept input is set to 0 after each output,
    /// `engine.flush_below`, 2⁻⁵⁰⁰ unless it is given another.
    below: f64,
}

/// The taps of an equaliser and the inputs that it keeps.
#[derive(Debug, Clone)]
struct Filter {
    /// The taps from h₀, J + 1 of them.
    taps: Vec<f64>,
    /// The last J + 1 inputs, each where it was written, the latest at
    /// `next − 1` round the ring.
    ring: Vec<f64>,
    /// Where the next input goes.
    next: usize,
}

impl Equaliser {
    /// No equaliser: each sample is given as it is.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            filter: None,
            below: TINY,
        }
    }

    /// The equaliser of these taps, from h₀, at rest; none where its memory
    /// cannot be had or where it has no tap.
    #[must_use]
    pub fn of(taps: &[f64]) -> Option<Self> {
        if taps.is_empty() {
            return None;
        }
        let mut kept = Vec::new();
        kept.try_reserve_exact(taps.len()).ok()?;
        kept.extend_from_slice(taps);
        let mut ring = Vec::new();
        ring.try_reserve_exact(taps.len()).ok()?;
        ring.resize(taps.len(), 0.0);
        Some(Self {
            filter: Some(Filter {
                taps: kept,
                ring,
                next: 0,
            }),
            below: TINY,
        })
    }

    /// The same equaliser, the inputs that it keeps set to 0 below a threshold
    /// after each of its outputs, `engine.flush_below` (MATH §13.4): 0 sets
    /// none.
    #[must_use]
    pub const fn flushing_below(mut self, below: f64) -> Self {
        self.below = below;
        self
    }

    /// Takes one sample of a part's sum and gives the equaliser's output,
    /// y = Σₖ hₖxₙ₋ₖ, its terms fused into the sum one at a time from k = J
    /// down to 0 and each step no further than binary64's largest finite
    /// number (MATH §0.5): within γ_{J+1} Σₖ |hₖ||xₙ₋ₖ| of the convolution of
    /// the taps as they are, γₙ = nu/(1 − nu) \[HIGHAM\], where nothing is
    /// held. The sample is then kept, as 0 where its magnitude lies below the
    /// threshold. With none, the sample itself.
    pub fn push(&mut self, x: f64) -> f64 {
        let Some(filter) = &mut self.filter else {
            return x;
        };
        let length = filter.ring.len();
        let latest = filter.next;
        filter.ring[latest] = x;
        filter.next = (latest + 1) % length;
        // The input k samples before the latest is at latest − k round the
        // ring.
        let mut sum = 0.0_f64;
        for (k, &tap) in filter.taps.iter().enumerate().rev() {
            sum = finite(tap.mul_add(filter.ring[(latest + length - k) % length], sum));
        }
        filter.ring[latest] = flushed(x, self.below);
        sum
    }

    /// Sets every input that it keeps to 0 (MATH §13.4), as it was made, at rest.
    pub fn zero(&mut self) {
        if let Some(filter) = &mut self.filter {
            filter.ring.fill(0.0);
            filter.next = 0;
        }
    }

    /// Whether every input that it keeps is 0, so that it gives 0 until a
    /// sample that is not 0 comes.
    #[must_use]
    pub fn holds_zero(&self) -> bool {
        self.filter
            .as_ref()
            .is_none_or(|filter| filter.ring.iter().all(|&x| x == 0.0))
    }

    /// Its taps from h₀, none where no equaliser runs.
    #[must_use]
    pub fn taps(&self) -> Option<&[f64]> {
        self.filter.as_ref().map(|filter| filter.taps.as_slice())
    }
}
