// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How large the carriers' sum may be off the real line about a stretch's panels, by which a rule's leaving
//! out of an output's integral over a panel is bounded (docs/MATH.md §11.2).
//!
//! About a panel each operator's phase goes no further across the line than its speed there allows and
//! than what it hears does, and along it from what it is in the panel's middle no further than these let
//! it. So from the modulators on to the carriers it tells how far each output goes, by where the phases
//! are. Every number there waits for the one before it, so that eight bounds side by side take about as
//! long as one.

use core::f64::consts::{LN_2, LOG2_E, PI, TAU};
use core::hint::select_unpredictable;

use keptone_math::panel::{Eight, REGIONS};
use keptone_math::series::{Series, horner};

use super::flow::Under;
use super::panels::{Nodes, Signal, Stretch, Weight};
use super::{Plan, Stage};

/// How many bounds are taken side by side.
pub(super) const WIDE: usize = 8;

/// The number of each of these.
#[inline]
pub(super) fn each(of: impl FnMut(usize) -> f64) -> Eight {
    core::array::from_fn(of)
}

/// The smaller of two numbers, the second where the first is none.
#[inline]
pub(super) fn within(number: f64, most: f64) -> f64 {
    if number < most { number } else { most }
}

/// The larger of two numbers, the second where the first is none.
#[inline]
pub(super) fn larger(number: f64, least: f64) -> f64 {
    if number > least { number } else { least }
}

/// What a rule may leave out of an output's integral over all of a voice's panels, of the sum
/// of its carriers' largest gains: 2⁻⁵⁰.
pub(super) const GOAL: f64 = f64::from_bits((1023 - 50) << 52);

/// The radians off the real line from which on nothing is bounded.
const FAR: f64 = 300.0;

/// A size that is as good as not bounded, and as large as numbers get here.
pub(super) const HUGE: f64 = f64::from_bits((1023 + 600) << 52);

/// How far what is taken roughly here lies from its value at the most, 2⁻¹⁹.
const ROUGH: f64 = f64::from_bits((1023 - 19) << 52);

/// The first terms of rᵏ/k! from r^first on, every step-th, their signs changing where so asked.
const fn exponential<const N: usize>(rate: f64, first: usize, step: usize, alternating: bool) -> [f64; N] {
    let mut terms = [0.0; N];
    let (mut term, mut power, mut n, mut whole) = (1.0, 0, 0, 0.0);
    while n < N {
        while power < first + n * step {
            whole += 1.0;
            term *= rate / whole;
            power += 1;
        }
        terms[n] = if alternating && n % 2 == 1 { -term } else { term };
        n += 1;
    }
    terms
}

/// sinh and cosh of radians from 0 to [`FAR`], no less than they are and up to 2⁻¹⁸ of e to them more.
#[inline]
fn hyperbolic(radians: &Eight) -> [Eight; 2] {
    const POWERS: [f64; 8] = exponential(LN_2, 0, 1, false);
    // A whole number of octaves in the lowest bits.
    const WHOLE: f64 = f64::from_bits((1023 + 52) << 52) + 1023.0;
    let octaves = each(|i| radians[i] * LOG2_E);
    let whole = octaves.map(f64::floor);
    let part = horner(&POWERS, &each(|i| octaves[i] - whole[i]));
    let grown = each(|i| part[i] * f64::from_bits((whole[i] + WHOLE).to_bits() << 52));
    let shrunk = grown.map(|grown| 1.0 / grown);
    let more = 1.0 + ROUGH;
    [
        each(|i| 0.5 * more.mul_add(grown[i], -shrunk[i])),
        each(|i| 0.5 * more.mul_add(grown[i], shrunk[i])),
    ]
}

/// sin 2πx and how large it and cos 2πx are, within 2⁻²⁰.
#[inline]
fn waves(turns: &Eight) -> [Eight; 3] {
    const HALF: [f64; 5] = exponential(PI, 1, 2, true);
    const FALL: [f64; 6] = exponential(TAU, 1, 2, true);
    let near = turns.map(|turns| turns - turns.round_ties_even());
    // From the crest, a quarter of a turn from 0.
    let from = near.map(|near| near.abs() - 0.25);
    let square = from.map(|from| from * from);
    let [half, fall] = [horner(&HALF, &square), horner(&FALL, &square)].map(|p| each(|i| from[i] * p[i]));
    let size = half.map(|half| (-2.0 * half).mul_add(half, 1.0));
    [each(|i| size[i].copysign(near[i])), size, fall.map(f64::abs)]
}

/// log₂ of a positive number, up to 0.09 less.
#[inline]
pub(super) fn octaves(number: f64) -> f64 {
    const ONE: f64 = f64::from_bits((1023 + 52) << 52);
    let [exponent, rest] = [number.to_bits() >> 52, number.to_bits() & ((1 << 52) - 1)];
    // A whole number in the lowest bits of one, and a fraction in those of the other.
    let whole = f64::from_bits(ONE.to_bits() | exponent) - ONE - 1023.0;
    whole + (f64::from_bits(1.0_f64.to_bits() | rest) - 1.0)
}

/// The radii of the discs about a stretch's middle on which its operators are looked at once for all of its
/// panels, in units of the stretch's half length: one that holds the regions about panels of a part of it,
/// and one that holds the highest about a panel of all of it.
const DISCS: [f64; 2] = [1.25, 5.5];
const _: () = assert!(2.0 * REGIONS[REGIONS.len() - 1].half_width <= DISCS[1]);

/// How fast an operator turns on these discs and how large its gain is, at the most.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Most {
    /// The turns a sample, and how many of them a moving pitch adds.
    pub(super) speed: [f64; 2],
    bend: [f64; 2],
    /// The gain, and how much it changes in a sample.
    pub(super) gain: [f64; 2],
    pub(super) slope: [f64; 2],
}

impl Most {
    /// That of one that gives nothing.
    pub(super) const NONE: Self = Self {
        speed: [0.0; 2],
        bend: [0.0; 2],
        gain: [0.0; 2],
        slope: [0.0; 2],
    };

    /// It and a little more, and a little more yet of how much its gain changes for its size.
    pub(super) fn raised(&self) -> Self {
        let raised = |[near, wide]: [f64; 2]| [near * (1.0 + 1.0 / 32.0), wide * (1.0 + 1.0 / 16.0)];
        Self {
            speed: raised(self.speed),
            bend: raised(self.bend),
            gain: raised(self.gain),
            slope: raised(self.slope),
        }
    }

    /// Whether it does no more than another anywhere, and its gain changes no more for its size.
    pub(super) fn is_within(&self, other: &Self) -> bool {
        let pairs = [
            (self.speed, other.speed),
            (self.bend, other.bend),
            (self.gain, other.gain),
            (self.slope, other.slope),
        ];
        pairs
            .iter()
            .all(|(own, other)| own[0] <= other[0] && own[1] <= other[1])
            && self.gain[1] * other.gain[0] <= other.gain[1] * self.gain[0]
    }

    /// That of what an operator does over a stretch of half a length.
    pub(super) fn of(signal: &Signal, half: f64) -> Self {
        let steepest = |series: &Series| {
            if series.holds() {
                [0.0; 2]
            } else {
                DISCS.map(|radius| series.steepest(radius) / half)
            }
        };
        let bend = steepest(&signal.turns.bend);
        Self {
            speed: bend.map(|bend| signal.turns.speed.0.abs() + bend),
            bend,
            gain: DISCS.map(|radius| signal.gain.largest(radius)),
            slope: steepest(&signal.gain),
        }
    }
}

/// How far an operator's output goes inside the region about each panel, in turns of the phases that hear
/// it, and what it is in the panel's middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Reach {
    /// Its imaginary part at the most.
    pub(super) across: Eight,
    /// How far its real part goes from what it is in the middle.
    pub(super) along: Eight,
    /// What that is.
    pub(super) middle: Eight,
}

impl Reach {
    /// That of an output that is 0.
    pub(super) const NONE: Self = Self {
        across: [0.0; WIDE],
        along: [0.0; WIDE],
        middle: [0.0; WIDE],
    };

    /// It and another's.
    #[inline]
    fn and(&self, other: &Self) -> Self {
        Self {
            across: each(|i| self.across[i] + other.across[i]),
            along: each(|i| self.along[i] + other.along[i]),
            middle: each(|i| self.middle[i] + other.middle[i]),
        }
    }
}

/// What a bound holds for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    /// The phases that the operators have in the panels' middles.
    There,
    /// Any phases.
    Anywhere,
    /// Any phases, and any share of the carriers in their sum.
    Always,
}

/// Panels that are bounded side by side: some that follow one another, each with regions of several heights
/// about it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tried {
    /// Where the middle of each lies in the stretch and how long it is, in samples.
    pub(super) middles: Eight,
    pub(super) lengths: Eight,
    /// How high the region about each is, and how far it reaches from the panel's middle, in samples.
    pub(super) heights: Eight,
    pub(super) reaches: Eight,
    /// Which steps of the flow lie under each.
    pub(super) under: [Under; WIDE],
}

impl Plan {
    /// How large what a rule leaves out of an output may be where a voice's panels are all as
    /// one of a stretch, of the sum of its carriers' largest gains, by the region about each that is tried,
    /// over what the rule leaves out of 1 there. ∞ where a region tells nothing.
    ///
    /// With every length in the host's samples, of which one here holds D: the rule leaves out so much of the
    /// integrand's size inside a region (`keptone_math::panel`), a
    /// samples wide on either side of its middle and b high; the integrand is the output's
    /// kernel h times the sum. |h(z)| ≤ cosh(πb)·e^(18(b/ℓ)²)·min(1, 1/(π|z|)), ℓ half its
    /// length, its window I₀(36√(1 − (z/ℓ)²))/I₀(36) being the largest above its middle. So
    /// panels of a length L that lie side by side give an output 2a + L from those whose
    /// region holds its instant and (2/π)(1 + ln πℓ) from the others, all times what the rule leaves
    /// out, the kernel's growth and the sum's.
    pub(super) fn left_out(&self, stretch: &Stretch<'_>, tried: &Tried, nodes: &mut Nodes, holds: Holds) -> Eight {
        let grown = self.grown(stretch, tried, nodes, holds);
        let (per_half, division) = (1.0 / nodes.half, nodes.division);
        let radians = tried.heights.map(|height| {
            let height = height * division;
            let above_the_kernel = height * per_half;
            PI * height + 18.0 * above_the_kernel * above_the_kernel
        });
        let [_, cosh] = hyperbolic(&radians.map(|radians| within(radians, FAR)));
        let far = nodes.far;
        each(|i| {
            let near = 2.0f64.mul_add(tried.reaches[i], tried.lengths[i]) * division;
            let size = cosh[i] * (near + far) * grown[i];
            if radians[i] <= FAR { size } else { f64::INFINITY }
        })
    }

    /// How many times the sum of the carriers' largest gains the carriers' sum may be inside the region
    /// about each panel; where it is to hold always, how many times its own the largest carrier may be.
    fn grown(&self, stretch: &Stretch<'_>, tried: &Tried, nodes: &mut Nodes, holds: Holds) -> Eight {
        let Nodes {
            far_out,
            most,
            heard: taken,
            flowing,
            flows,
            flow,
            parts,
            ..
        } = nodes;
        let about = About::new(stretch, tried);
        let (mut sizes, mut gains, mut worst) = ([0.0; WIDE], 0.0, [0.0; WIDE]);
        for stage in self.stages_of(*parts) {
            let (order, fed): (&[usize], _) = match stage {
                Stage::Operator(k) => (core::slice::from_ref(k), None),
                Stage::Feedback(stage) => (self.order(stage), self.heard_at_once(stretch, stage)),
            };
            if !taken[order[0]] {
                continue;
            }
            if *flows && flowing[order[0]] {
                for &k in order.iter().filter(|k| flow.is_taken(**k)) {
                    if self.roles[k].carries {
                        let own = flow.sizes(k, tried);
                        sizes = each(|i| sizes[i] + own[i]);
                        gains += most[k].gain[0];
                    }
                    if self.roles[k].modulates {
                        far_out[k] = flow.reach(k, tried);
                    }
                }
                continue;
            }
            for &k in order {
                let largest = most[k].gain[0];
                if largest == 0.0 {
                    far_out[k] = Reach::NONE;
                    continue;
                }
                let modulators = self.modulators(k).map(|(from, edge)| (from, &stretch.weights[edge]));
                let modulators = modulators.filter(|(_, weight)| !weight.is_nothing());
                let heard = modulators.fold(Reach::NONE, |sum, (from, weight)| {
                    sum.and(&about.carried(&far_out[from], weight))
                });
                let own = about.own(&most[k]);
                let across = about.across(&own, &heard, fed);
                worst = each(|i| larger(across[i], worst[i]));
                let grown = hyperbolic(&across.map(|across| within(across, FAR)));
                if self.roles[k].carries {
                    let [_, cosh] = &grown;
                    if holds == Holds::Always {
                        let share = 1.0 / largest;
                        (sizes, gains) = (each(|i| larger(sizes[i], share * own.gain[i] * cosh[i])), 1.0);
                    } else {
                        (sizes, gains) = (each(|i| own.gain[i].mul_add(cosh[i], sizes[i])), gains + largest);
                    }
                }
                if self.roles[k].modulates {
                    let signal = (holds == Holds::There).then_some((&stretch.signals[k], fed.is_none()));
                    far_out[k] = about.reach(signal, &own, &heard, &grown);
                }
            }
        }
        let per_gain = if gains > 0.0 { 1.0 / gains } else { 0.0 };
        each(|i| {
            if worst[i] <= FAR {
                sizes[i] * per_gain
            } else {
                f64::INFINITY
            }
        })
    }
}

/// What an operator does at the most in each region ([`Most`]).
struct Own {
    speed: Eight,
    bend: Eight,
    gain: Eight,
    slope: Eight,
    /// How large an imaginary part its gain may have there.
    turning: Eight,
}

/// Regions about panels of a stretch, for a bound of what its operators do there.
///
/// An operator's phase goes d radians across the real line in a region and r along it from what it is in
/// the panel's middle, φ, by its own speed and by what it hears. So its sine's imaginary part is no larger
/// than C sinh d, C = min(1, |cos φ| + r|sin φ|) no less than the largest cosine within r of φ, and its
/// real part goes from sin φ by no more than min(Cr, 1 + |sin φ|) cosh d + |sin φ|(cosh d − 1).
struct About<'a> {
    tried: &'a Tried,
    /// How much s goes on in a sample.
    per_half: f64,
    /// The panels' middles, in s.
    s: Eight,
    /// How far each region reaches from the stretch's middle, in s: which of the [`DISCS`] holds it.
    radii: Eight,
}

impl<'a> About<'a> {
    #[inline]
    fn new(stretch: &Stretch<'_>, tried: &'a Tried) -> Self {
        let Tried { middles, reaches, .. } = tried;
        let per_half = 1.0 / stretch.half;
        let s = middles.map(|middle| middle.mul_add(per_half, -1.0));
        Self {
            tried,
            per_half,
            s,
            radii: each(|i| reaches[i].mul_add(per_half, s[i].abs())),
        }
    }

    /// How far what an edge carries of an output goes there. A factor c that moves, by c′ a sample at the most, goes
    /// from what it is in the panel's middle by no more than it moves over the region's height and reach, and its
    /// imaginary part is no larger than what it moves over the height.
    #[inline]
    fn carried(&self, own: &Reach, weight: &Weight) -> Reach {
        if weight.holds() {
            let weight = weight.at(0.0);
            let size = weight.abs();
            return Reach {
                across: own.across.map(|across| size * across),
                along: own.along.map(|along| size * along),
                middle: own.middle.map(|middle| weight * middle),
            };
        }
        let Tried { heights, reaches, .. } = self.tried;
        let size = self.radii.map(|radius| weight.largest(radius));
        let slope = self.radii.map(|radius| self.per_half * weight.steepest(radius));
        let from_0 = own.middle.map(f64::abs);
        Reach {
            across: each(|i| size[i].mul_add(own.across[i], heights[i] * slope[i] * (from_0[i] + own.along[i]))),
            along: each(|i| {
                let moved = (heights[i] + reaches[i]) * slope[i];
                size[i].mul_add(own.along[i], moved * (from_0[i] + own.across[i]))
            }),
            middle: each(|i| weight.at(self.s[i]) * own.middle[i]),
        }
    }

    /// What an operator does there.
    #[inline]
    fn own(&self, most: &Most) -> Own {
        let on = |[near, wide]: [f64; 2]| each(|i| select_unpredictable(self.radii[i] <= DISCS[0], near, wide));
        let slope = on(most.slope);
        Own {
            speed: on(most.speed),
            bend: on(most.bend),
            gain: on(most.gain),
            slope,
            turning: each(|i| slope[i] * self.tried.heights[i]),
        }
    }

    /// How many radians its phase goes across the line, with what it hears and with what it feeds back to itself
    /// at once, if it does.
    #[inline]
    fn across(&self, own: &Own, heard: &Reach, fed: Option<&Series>) -> Eight {
        let heights = &self.tried.heights;
        let others = each(|i| TAU * own.speed[i].mul_add(heights[i], heard.across[i]));
        fed.map_or(others, |fed| {
            held(&others, TAU * fed.middle(), (&own.gain, &own.turning))
        })
    }

    /// How far its output goes, by sinh and cosh of how far its phase goes across the line; by where the phase
    /// is in the panels' middles, where its signal is given with whether it hears nothing of itself, as
    /// otherwise that is not known.
    #[inline]
    fn reach(&self, signal: Option<(&Signal, bool)>, own: &Own, heard: &Reach, [sinh, cosh]: &[Eight; 2]) -> Reach {
        let Tried {
            middles,
            heights,
            reaches,
            ..
        } = self.tried;
        let ([middle, sin, cos], along) = if let Some((signal, true)) = signal {
            let bent = horner(signal.turns.bend.terms(), &self.s);
            let (start, speed) = (signal.turns.start.0, signal.turns.speed.0);
            let turns = each(|i| speed.mul_add(middles[i], start) + bent[i] + heard.middle[i]);
            let gone = each(|i| own.speed[i].mul_add(reaches[i], own.bend[i].mul_add(heights[i], ROUGH)));
            (waves(&turns), each(|i| TAU * (gone[i] + heard.along[i])))
        } else {
            ([[0.0; WIDE], [1.0; WIDE], [1.0; WIDE]], [HUGE; WIDE])
        };
        let gain = signal.map_or(own.gain, |(signal, _)| horner(signal.gain.terms(), &self.s));
        let steep = each(|i| within(along[i].mul_add(sin[i], cos[i] + ROUGH), 1.0));
        Reach {
            across: each(|i| own.gain[i].mul_add(steep[i] * sinh[i], own.turning[i] * cosh[i])),
            along: each(|i| {
                let gone = within(steep[i] * along[i], 1.0 + sin[i]);
                let turned = gone.mul_add(cosh[i], sin[i].mul_add(cosh[i] - 1.0, ROUGH));
                let changed = own.slope[i].mul_add(reaches[i], own.turning[i]) * (1.0 + sinh[i]);
                own.gain[i].mul_add(turned, changed)
            }),
            middle: each(|i| gain[i] * middle[i]),
        }
    }
}

/// How many radians across the real line the phase goes of an operator that hears itself, where it goes so
/// many by all else and hears so many radians a unit of its output, whose gain is so large and has so large
/// an imaginary part; [`HUGE`] where nothing holds it.
///
/// What its output's imaginary part makes of itself, F(x) ≥ x at first, is convex in it, so that the
/// least x that holds itself, F(x) ≤ x, lies where the secants through what has been tried lead, from
/// below, and a little on.
fn held(others: &Eight, share: f64, (gain, turning): (&Eight, &Eight)) -> Eight {
    let share = share.abs();
    let made_by = |x: &Eight| {
        let radians = each(|i| within(share.mul_add(x[i], others[i]), FAR));
        let [sinh, cosh] = hyperbolic(&radians);
        each(|i| gain[i].mul_add(sinh[i], turning[i] * cosh[i]))
    };
    let (mut x, mut slope) = ([0.0; WIDE], [0.0; WIDE]);
    let mut made = made_by(&x);
    for _ in 0..40 {
        // Where it holds, or never will, it stays as it is.
        let goes: [bool; WIDE] = core::array::from_fn(|i| made[i] > x[i] && slope[i] < 1.0);
        if goes == [false; WIDE] {
            break;
        }
        let next = each(|i| {
            if goes[i] {
                1.01_f64.mul_add((made[i] - x[i]) / (1.0 - slope[i]), x[i])
            } else {
                x[i]
            }
        });
        let value = made_by(&next);
        slope = each(|i| {
            if goes[i] {
                (value[i] - made[i]) / (next[i] - x[i])
            } else {
                slope[i]
            }
        });
        (x, made) = (next, value);
    }
    each(|i| {
        if made[i] <= x[i] {
            share.mul_add(x[i], others[i])
        } else {
            HUGE
        }
    })
}

#[cfg(test)]
mod tests {
    use keptone_math::{MinMax, cos2pi, exp2, log2, sin_cos2pi, sin2pi};
    use keptone_model::graph::{Edge, Graph, Kind};
    use keptone_model::voice::Algorithm;

    use super::super::panels::{Feeding, Loops, Turns};
    use super::*;

    /// What edges carry where every factor is 1.
    const WHOLE: &[Weight] = &[Weight::ONE; 36];

    /// The outputs of a `SplitMix64` generator as numbers of [0, 1).
    struct Random(u64);

    impl Random {
        fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            f64::from(u32::try_from((z ^ (z >> 31)) >> 32).expect("32 bits")) / 4_294_967_296.0
        }

        fn between(&mut self, low: f64, high: f64) -> f64 {
            (high - low).mul_add(self.unit(), low)
        }

        /// A whole number below a few.
        fn index(&mut self, count: u32) -> usize {
            let number = (self.unit() * f64::from(count)).floor();
            (0..count)
                .position(|n| f64::from(n).to_bits() == number.to_bits())
                .expect("a number below it")
        }
    }

    /// e to so many radians by powers of 2, within some u.
    fn grown(radians: f64) -> f64 {
        exp2(radians * LOG2_E)
    }

    #[test]
    fn what_is_taken_roughly_lies_as_near_as_it_says() {
        for k in 0..=3000 {
            let x = 0.1 * f64::from(k);
            let [sinh, cosh] = hyperbolic(&[x; 8]).map(|values| values[3]);
            let (up, down) = (grown(x), grown(-x));
            let more = up * f64::from_bits((1023 - 18) << 52);
            for (given, exact) in [(sinh, 0.5 * (up - down)), (cosh, f64::midpoint(up, down))] {
                assert!(given >= exact && given - exact <= more, "{x}: {given} for {exact}");
            }
        }
        for k in -4000..=4000 {
            let turns = f64::from(k) / 1024.0 + 1.0 / 4096.0;
            let [sine, whole, cosine] = waves(&[turns; 8]).map(|values| values[5]);
            for (given, exact) in [
                (sine, sin2pi(turns)),
                (whole, sin2pi(turns).abs()),
                (cosine, cos2pi(turns).abs()),
            ] {
                assert!((given - exact).abs() <= 0.5 * ROUGH, "{turns}: {given} for {exact}");
            }
        }
        for k in 1..4000 {
            let number = exp2(f64::from(k - 2000) / 7.0);
            let less = log2(number) - octaves(number);
            assert!((-1e-9..0.0861).contains(&less), "{number}: {less} less");
        }
    }

    /// The least x that comes back as no more than itself, where there is one: a little more than
    /// where the iteration from 0 leads; and nothing where that goes on.
    #[test]
    fn what_an_operator_makes_of_itself_is_held_where_it_holds() {
        let mut random = Random(7);
        let (mut held_ones, mut most) = (0, 1.0_f64);
        for _ in 0..500 {
            let numbers: [[f64; 4]; WIDE] = core::array::from_fn(|_| {
                let gain = random.between(0.1, 3.0);
                // A loop gain up to 1.2 at the real line.
                let share = random.between(-1.2, 1.2) / gain;
                [random.between(0.0, 3.0), gain, random.between(0.0, 0.1) * gain, share]
            });
            let share = numbers[0][3];
            let of = |n: usize| each(|i| numbers[i][n]);
            let given = held(&of(0), share, (&of(1), &of(2)));
            for ([others, gain, turning, _], given) in numbers.iter().zip(given) {
                let made = |x: f64| {
                    let radians = share.abs().mul_add(x, *others);
                    let (up, down) = (grown(radians.at_most(700.0)), grown(-radians));
                    gain * 0.5 * (up - down) + turning * 0.5 * (up + down)
                };
                let least = (0..100_000).try_fold(0.0_f64, |x, _| {
                    let next = made(x);
                    if next - x <= 1e-12 * next {
                        Err(Some(next))
                    } else if next > 1e6 {
                        Err(None)
                    } else {
                        Ok(next)
                    }
                });
                if let Err(Some(x)) = least {
                    let exact = share.abs().mul_add(x, *others);
                    // Where the two solutions lie close, the search may pass both.
                    if given < HUGE {
                        assert!(given >= exact * (1.0 - 1e-9), "{given} for {exact}");
                        let x = (given - others) / share.abs();
                        assert!(
                            share == 0.0 || made(x) <= x * (1.0 + 1e-4),
                            "{given} does not hold itself"
                        );
                        (held_ones, most) = (held_ones + 1, most.at_least(given / exact));
                    }
                } else {
                    assert!(given >= HUGE, "{given} where nothing holds");
                }
            }
        }
        println!("{held_ones} held, at most {most:.3} times what is needed");
        assert!(held_ones > 1000 && most < 1.6, "{held_ones}, {most}");
    }

    /// A complex number.
    type Complex = [f64; 2];

    fn plus(a: Complex, b: Complex) -> Complex {
        [a[0] + b[0], a[1] + b[1]]
    }

    fn times(a: Complex, b: Complex) -> Complex {
        [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
    }

    fn size(a: Complex) -> f64 {
        a[0].mul_add(a[0], a[1] * a[1]).sqrt()
    }

    /// Σ cₖsᵏ.
    fn series(terms: &[f64], s: Complex) -> Complex {
        terms
            .iter()
            .rev()
            .fold([0.0; 2], |sum, term| plus(times(sum, s), [*term, 0.0]))
    }

    /// sin 2πz.
    fn sine(z: Complex) -> Complex {
        let (sine, cosine) = sin_cos2pi(z[0]);
        let (up, down) = (grown(TAU * z[1]), grown(-TAU * z[1]));
        [sine * 0.5 * (up + down), cosine * 0.5 * (up - down)]
    }

    /// From which case on the edges' factors are most of what moves, and from which they hold and are large.
    const MOVED: u32 = 360;
    const LARGE: u32 = 480;

    /// A graph and what it does over a stretch of 16 samples.
    struct Case {
        plan: Plan,
        signals: Vec<Signal>,
        feedings: Vec<Feeding>,
        weights: Vec<Weight>,
    }

    impl Case {
        /// An algorithm, or a graph of random edges with a loop of one operator, whose operators do what they may.
        fn new(random: &mut Random, number: u32) -> Self {
            let step = u8::try_from(number % 40).expect("few");
            let graph = Algorithm::from_step(step).map_or_else(
                || {
                    let mut edges = vec![Edge {
                        from: 5,
                        to: 5,
                        kind: Kind::Feedback,
                    }];
                    for to in 0..5 {
                        for from in to + 1..6 {
                            if random.unit() < 0.4 {
                                edges.push(Edge {
                                    from,
                                    to,
                                    kind: Kind::Modulation,
                                });
                            }
                        }
                    }
                    Graph::new(6, edges, [0, 1]).expect("a graph")
                },
                |algorithm| Graph::of_algorithm(algorithm, true),
            );
            let edge = graph
                .edges()
                .iter()
                .find(|edge| edge.kind == Kind::Feedback)
                .expect("a loop");
            let plan = Plan::new(&graph).expect("memory");
            let half = 8.0;
            // Operators that all but stand still, whose phases move by what the edges' factors do.
            let slow = (MOVED..LARGE).contains(&number);
            let signals: Vec<Signal> = (0..6)
                .map(|_| {
                    let along = Series::line(half, half);
                    let gain = exp2(random.between(-6.0, 1.0));
                    // One time in three a moving pitch alone turns it, and in three beside its own.
                    let bends = if slow { 0.0 } else { [0.0, 1e-3, 1e-2][random.index(3)] };
                    Signal {
                        turns: Turns {
                            start: (random.unit(), 0.0),
                            speed: (
                                if slow {
                                    1e-4 * random.unit()
                                } else if bends > 2e-3 {
                                    0.0
                                } else {
                                    0.3 * random.unit() * random.unit()
                                },
                                0.0,
                            ),
                            bend: if bends > 0.0 {
                                along.times(&along).scaled(bends * random.between(-1.0, 1.0))
                            } else {
                                Series::ZERO
                            },
                        },
                        gain: match number % 3 {
                            0 => Series::still(gain),
                            1 => Series::power(gain, random.between(-0.5, 0.5)),
                            _ => Series::line(gain, 0.5 * gain * random.between(-1.0, 1.0)),
                        },
                    }
                })
                .collect();
            let mut feeding = Feeding::NONE;
            if edge.from == edge.to && number % 4 != 0 {
                // A loop gain below that from which on the flow takes it.
                let share = 0.45 / TAU / signals[edge.to].gain.largest(1.0) * random.between(-1.0, 1.0);
                feeding.at_once = Series::still(share);
            }
            let feedings = plan.fed((edge.from, edge.to), &feeding);
            // Edges whose factors are 1 first, and then some that are not, two in three of which move, some that are
            // nothing in the middle of the stretch and a multiple of 1 at its ends, and some that are such a multiple.
            let mut drawn = || {
                if slow {
                    let size = random.between(-6.0, 6.0);
                    let line = Series::line(0.0, 1.0);
                    let other = if random.unit() < 0.5 { line } else { Series::still(1.0) };
                    return Weight::of(&line.times(&other).scaled(size));
                }
                if number >= LARGE {
                    return Weight::of(&Series::still(random.between(-6.0, 6.0)));
                }
                let (size, moves) = (random.between(-1.5, 1.5), [0.0, 0.4, 0.4][random.index(3)]);
                let [first, second] = [(); 2].map(|()| Series::line(1.0, moves * random.between(-1.0, 1.0)));
                Weight::of(&first.times(&second).scaled(size))
            };
            let weights = if number < 240 {
                WHOLE.to_vec()
            } else {
                (0..plan.edges().count()).map(|_| drawn()).collect()
            };
            Self {
                plan,
                signals,
                feedings,
                weights,
            }
        }

        fn stretch(&self) -> Stretch<'_> {
            Stretch {
                half: 8.0,
                signals: &self.signals,
                feedings: &self.feedings,
                weights: &self.weights,
                lag: 1.5,
            }
        }

        /// Each operator's output at a complex place in the stretch.
        fn outputs(&self, z: Complex) -> [Complex; 6] {
            let mut outputs = [[0.0; 2]; 6];
            let s = [z[0] / 8.0 - 1.0, z[1] / 8.0];
            for stage in &self.plan.stages {
                let (order, fed): (&[usize], f64) = match stage {
                    Stage::Operator(k) => (core::slice::from_ref(k), 0.0),
                    Stage::Feedback(stage) => {
                        let fed = self
                            .plan
                            .own(stage)
                            .map(|edge| self.feedings[edge.edge].at_once.middle());
                        (self.plan.order(stage), fed.unwrap_or(0.0))
                    }
                };
                for &k in order {
                    let Signal { turns, gain } = &self.signals[k];
                    let own = plus(
                        [turns.start.0 + turns.speed.0 * z[0], turns.speed.0 * z[1]],
                        series(turns.bend.terms(), s),
                    );
                    let heard = self.plan.modulators(k);
                    let phase = heard.fold(own, |sum, (from, edge)| {
                        plus(sum, times(series(self.weights[edge].terms(), s), outputs[from]))
                    });
                    let gain = series(gain.terms(), s);
                    outputs[k] = (0..if fed == 0.0 { 1 } else { 300 }).fold([0.0; 2], |output: Complex, _| {
                        times(gain, sine(plus(phase, [fed * output[0], fed * output[1]])))
                    });
                }
            }
            outputs
        }
    }

    /// The bound of the carriers' sum in the regions about panels, by the phases that there are, by any and by any
    /// share of the carriers in their sum, against that sum all around each region's edge, with edges that carry all
    /// of their operators' outputs and with factors of their own.
    #[test]
    fn a_region_holds_no_more_than_its_bound() {
        let mut random = Random(0x62_6f75_6e64);
        // Of the bound at the most, and how much less than any phases' that of the ones there is.
        let (mut worst, mut sharper, mut seen) = ([0.0_f64; 3], 0.0, 0);
        for number in 0..LARGE + 120 {
            let case = Case::new(&mut random, number);
            let stretch = case.stretch();
            let mut nodes = Nodes::new(6, 240.0, 1.0).expect("room");
            case.plan
                .begin(&stretch, &mut Loops::new(6).expect("room"), &mut nodes, u64::MAX);
            assert!(!nodes.flows, "{number}");
            for (most, signal) in nodes.most.iter_mut().zip(&case.signals) {
                *most = Most::of(signal, stretch.half);
            }
            // Panels of half a sample to all of the stretch, each with a region that reaches beyond its ends.
            let lengths: Eight = core::array::from_fn(|_| 16.0 * exp2(-5.0 * random.unit()));
            let middles = lengths.map(|length| random.between(0.5 * length, 16.0 - 0.5 * length));
            let heights = lengths.map(|length| length * random.between(0.05, 0.5));
            let tried = Tried {
                middles,
                lengths,
                heights,
                reaches: core::array::from_fn(|i| 0.5f64.mul_add(lengths[i], 0.6 * heights[i])),
                under: [Under::NONE; WIDE],
            };
            // By the phases that there are at last, for what each operator's output does is told with it.
            let [always, anywhere, there] = [Holds::Always, Holds::Anywhere, Holds::There]
                .map(|holds| case.plan.grown(&stretch, &tried, &mut nodes, holds));
            let told = [there, anywhere, always];
            let heard = (0..6).filter(|k| case.plan.roles[*k].modulates && nodes.heard[*k]);
            let heard: Vec<(usize, Reach)> = heard.map(|k| (k, nodes.far_out[k])).collect();
            let known = case.feedings.iter().all(|feeding| *feeding == Feeding::NONE);
            let gains: Vec<f64> = case.plan.carriers().iter().map(|k| nodes.most[*k].gain[0]).collect();
            for i in 0..WIDE {
                let (mut sum, mut own) = (0.0_f64, 0.0_f64);
                let middle = case.outputs([middles[i], 0.0]);
                for (k, reach) in heard.iter().filter(|_| known && there[i] < HUGE) {
                    let error = (reach.middle[i] - middle[*k][0]).abs();
                    assert!(
                        error <= 1e-4 * reach.across[i].at_least(1.0),
                        "{number}, {i}, {k}: {error} in the middle"
                    );
                }
                for step in 0..=48 {
                    let share = f64::from(step - 24) / 24.0;
                    // What lies below the line is the mirror image of what lies above.
                    for (x, y) in [(share, 1.0), (1.0, share.abs()), (-1.0, share.abs())] {
                        let outputs = case.outputs([tried.reaches[i].mul_add(x, middles[i]), heights[i] * y]);
                        for (k, reach) in heard.iter().filter(|_| there[i] < HUGE) {
                            let [re, im] = outputs[*k];
                            let gone = (re - reach.middle[i]).abs();
                            assert!(
                                im.abs() <= reach.across[i] * (1.0 + 1e-9) && gone <= reach.along[i] * (1.0 + 1e-9),
                                "{number}, {i}, {k}: {im} and {gone} beyond {reach:?}"
                            );
                        }
                        let carriers = case.plan.carriers().iter().zip(&gains);
                        sum = sum.at_least(size(
                            carriers.clone().fold([0.0; 2], |sum, (k, _)| plus(sum, outputs[*k])),
                        ));
                        own = carriers.fold(own, |own, (k, gain)| own.at_least(size(outputs[*k]) / gain));
                    }
                }
                let exact = [sum / gains.iter().sum::<f64>(), sum / gains.iter().sum::<f64>(), own];
                for ((worst, told), exact) in worst.iter_mut().zip(&told).zip(exact) {
                    let told = told[i];
                    assert!(
                        exact.is_nan() || exact <= told * (1.0 + 1e-9),
                        "{number}, {i}: {exact} beyond {told}"
                    );
                    *worst = worst.at_least(if told < HUGE { exact / told } else { 0.0 });
                }
                // Where an edge's factor moves, it moves an output that lies at 0 in the middle where no phase is known,
                // so that the phases may tell less than none.
                let moves = !case.weights.iter().all(Weight::holds);
                assert!(moves || told[0][i] <= told[1][i] * (1.0 + 1e-9));
                assert!(told[1][i] <= told[2][i] * (1.0 + 1e-9));
                if told[1][i] < HUGE {
                    sharper += log2(told[1][i] / told[0][i]);
                    seen += 1;
                }
            }
        }
        println!(
            "at most {worst:.3?} of the bounds, by the phases {:.2} octaves less in the mean of {seen}",
            sharper / f64::from(seen)
        );
        assert!(
            worst.iter().all(|worst| *worst > 0.9) && seen > 1000 && sharper > 0.3 * f64::from(seen),
            "{worst:?}, {sharper}"
        );
    }

    /// What panels leave out is one and the same whether a signal's time is counted in the host's samples or in
    /// fours of them, and of a carrier that stands still it is what the kernel makes of it: its size above the line
    /// times how long the panel and twice its region are, with what the panels far from the output come to.
    #[test]
    fn what_is_left_out_is_of_the_host_s_samples() {
        let mut random = Random(0x686f_7374);
        let bound = |speeds: &[f64; 6], division: f64, [middles, lengths, heights]: [Eight; 3]| {
            let graph = Graph::of_algorithm(Algorithm::from_step(4).expect("the fifth"), false);
            let plan = Plan::new(&graph).expect("memory");
            let signals: Vec<Signal> = speeds
                .iter()
                .map(|speed| Signal {
                    turns: Turns {
                        start: (0.2, 0.0),
                        speed: (speed * division, 0.0),
                        bend: Series::ZERO,
                    },
                    gain: Series::still(0.6),
                })
                .collect();
            let stretch = Stretch {
                half: 8.0 / division,
                signals: &signals,
                feedings: &[Feeding::NONE; 6],
                weights: WHOLE,
                lag: 1.5 / division,
            };
            let mut nodes = Nodes::new(6, 240.0, division).expect("room");
            plan.begin(&stretch, &mut Loops::new(6).expect("room"), &mut nodes, u64::MAX);
            for (most, signal) in nodes.most.iter_mut().zip(&signals) {
                *most = Most::of(signal, stretch.half);
            }
            let tried = Tried {
                middles: middles.map(|middle| middle / division),
                lengths: lengths.map(|length| length / division),
                heights: heights.map(|height| height / division),
                reaches: lengths.map(|length| 0.7 * length / division),
                under: [Under::NONE; WIDE],
            };
            plan.left_out(&stretch, &tried, &mut nodes, Holds::Anywhere)
        };
        for case in 0..40 {
            let lengths: Eight = core::array::from_fn(|_| 16.0 * exp2(-5.0 * random.unit()));
            let middles = lengths.map(|length| random.between(0.5 * length, 16.0 - 0.5 * length));
            let places = [
                middles,
                lengths,
                lengths.map(|length| length * random.between(0.05, 0.5)),
            ];
            let still = case % 2 == 0;
            let speeds = core::array::from_fn(|_| if still { 0.0 } else { 0.1 * random.unit() });
            let [one, four] = [1.0, 4.0].map(|division| bound(&speeds, division, places));
            for i in 0..WIDE {
                assert!(
                    (four[i] / one[i] - 1.0).abs() < 1e-12,
                    "{case}, {i}: {} and {}",
                    one[i],
                    four[i]
                );
                if still {
                    let radians = PI * places[2][i] + 18.0 * (places[2][i] / 240.0) * (places[2][i] / 240.0);
                    let far = 2.0 / PI * (1.0 + LN_2 * log2(PI * 240.0));
                    let exact = f64::midpoint(grown(radians), grown(-radians)) * (2.4 * lengths[i] + far);
                    assert!(
                        (1.0 - 1e-12..1.0 + 1e-5).contains(&(one[i] / exact)),
                        "{case}, {i}: {} for {exact}",
                        one[i]
                    );
                }
            }
        }
    }
}
