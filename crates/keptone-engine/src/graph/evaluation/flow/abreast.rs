// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Steps of flows side by side (docs/MATH.md §9.5): the terms of the power series that flows of
//! several voices take at once, one number of each flow beside the others'. Every term of a loop's
//! waits for the one before it, so that a processor's vectors are mostly idle over the terms of one
//! loop alone; those of as many loops as a vector has places fill it, each flow with a step as long
//! as its own terms allow. On an i7-1360P's performance core, x86-64-v3, a step of a loop of three
//! operators takes 0.83 µs by itself, one of each of four loops 1.03 µs side by side, and one of each of
//! eight 1.63 µs (the best of 80 runs of 1380 steps at some 4 GHz).

use core::f64::consts::TAU;

use keptone_math::lanes::{self, Level};
use keptone_math::room::filled;
use keptone_math::series::{ORDER, Series};
use keptone_math::{MinMax, sin_cos2pi};

use super::super::panels::Turns;
use super::{Ahead, INVERSES, Link, Terms, WHOLE, Waiting};
use crate::binary64::finite;
use crate::feedback::{self, Fed};

/// How many flows go on side by side at the most.
pub const SIDE: usize = 8;

/// A number of each flow.
type Side<const W: usize> = [f64; W];

/// The terms of a power series of each flow, from the constants up.
type Rows<const W: usize> = [Side<W>; ORDER + 1];

/// ab + c.
#[inline]
fn fused<const W: usize>(a: &Side<W>, b: &Side<W>, c: &Side<W>) -> Side<W> {
    core::array::from_fn(|i| a[i].mul_add(b[i], c[i]))
}

/// a + b.
#[inline]
fn added<const W: usize>(a: &Side<W>, b: &Side<W>) -> Side<W> {
    core::array::from_fn(|i| a[i] + b[i])
}

/// ab.
#[inline]
fn times<const W: usize>(a: &Side<W>, b: &Side<W>) -> Side<W> {
    core::array::from_fn(|i| a[i] * b[i])
}

/// A number times each.
#[inline]
fn scaled<const W: usize>(a: &Side<W>, by: f64) -> Side<W> {
    a.map(|a| by * a)
}

/// The terms before the n-th, but for the first and for the middle one of an odd number of them: those
/// below the middle and those above it.
#[inline]
fn halves<const W: usize>(terms: &Rows<W>, n: usize) -> (&[Side<W>], &[Side<W>]) {
    let half = n.saturating_sub(1) / 2;
    (&terms[1..=half], &terms[n - half..n])
}

/// Σ aⱼcₙ₋ⱼ and Σ aⱼsₙ₋ⱼ for j from 1 to n − 1, each in two sums side by side from the middle outwards, so
/// that the products that take the (n − 1)-th terms come last and what lies before them is there when
/// these are.
#[inline]
fn folded<const W: usize>(a: &Rows<W>, [cosines, sines]: [&Rows<W>; 2], n: usize) -> [Side<W>; 2] {
    let middle = |wave: &Rows<W>| {
        if n > 0 && n.is_multiple_of(2) {
            times(&a[n / 2], &wave[n / 2])
        } else {
            [0.0; W]
        }
    };
    let (mut c0, mut s0, mut c1, mut s1) = (middle(cosines), middle(sines), [0.0; W], [0.0; W]);
    let [(low, high), cosines, sines] = [a, cosines, sines].map(|terms| halves(terms, n));
    let lows = low.iter().zip(cosines.0).zip(sines.0).rev();
    let highs = high.iter().zip(cosines.1).zip(sines.1);
    for (((a, c), s), ((b, d), t)) in lows.zip(highs) {
        c0 = fused(a, d, &c0);
        c1 = fused(b, c, &c1);
        s0 = fused(a, t, &s0);
        s1 = fused(b, s, &s1);
    }
    [added(&c0, &c1), added(&s0, &s1)]
}

/// A function of each flow's about its instant, in its unit of time.
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
pub(super) struct Local<const W: usize> {
    /// The terms.
    pub(super) terms: Rows<W>,
    /// How many there are from the constants on, 1 at least: in every flow those after them are 0.
    count: usize,
}

impl<const W: usize> Local<W> {
    /// 0.
    const NONE: Self = Self {
        terms: [[0.0; W]; ORDER + 1],
        count: 1,
    };

    /// Takes those of a stretch's series about a place s of it in each flow, a unit of time a share of
    /// the stretch's half length.
    pub(super) fn set(&mut self, series: [&Series; W], s: &Side<W>, share: &Side<W>) {
        let terms = series.map(Series::terms);
        let count = terms.iter().fold(1, |most, terms| most.max(terms.len()));
        // Beside the terms that a series has, and those of the last time, there are to be 0s.
        let last = core::mem::replace(&mut self.count, count).max(count);
        for (k, row) in self.terms[..last].iter_mut().enumerate() {
            *row = terms.map(|terms| terms.get(k).copied().unwrap_or(0.0));
        }
        let terms = &mut self.terms;
        for first in 0..count - 1 {
            for k in (first..count - 1).rev() {
                terms[k] = fused(&terms[k + 1], s, &terms[k]);
            }
        }
        let mut power = *share;
        for row in &mut terms[1..count] {
            *row = times(row, &power);
            power = times(&power, share);
        }
    }

    /// The n-th terms of its product with a function of others, but for what its constant terms give.
    #[inline]
    fn beside(&self, n: usize, others: &Rows<W>) -> Side<W> {
        let mut sum = [0.0; W];
        for j in (1..self.count.min(n + 1)).rev() {
            sum = fused(&self.terms[j], &others[n - j], &sum);
        }
        sum
    }
}

/// What a step works out of an operator in each flow.
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
pub(super) struct Working<const W: usize> {
    /// The terms of its phase but for what it hears within its loop.
    pub(super) turns: Local<W>,
    /// Its gain's.
    pub(super) gain: Local<W>,
    /// 2πn times the n-th term of its whole phase.
    slopes: Rows<W>,
    /// Its cosine's terms and its sine's.
    waves: [Rows<W>; 2],
    /// Its output's.
    pub(super) output: Rows<W>,
    /// What a term of its whole phase gives the same term of its output, 2πg times the cosine's
    /// constant term.
    slope: Side<W>,
    /// What the terms before the n-th give the n-th ones of its two waves.
    beside: [Side<W>; 2],
    /// What they give its output's.
    rest: Side<W>,
    /// How much its output grows with the phase of the operator that its loop enters.
    through: Side<W>,
    /// Its output where each flow's step ends.
    end: Side<W>,
}

impl<const W: usize> Working<W> {
    pub(super) const NONE: Self = Self {
        turns: Local::NONE,
        gain: Local::NONE,
        slopes: [[0.0; W]; ORDER + 1],
        waves: [[[0.0; W]; ORDER + 1]; 2],
        output: [[0.0; W]; ORDER + 1],
        slope: [0.0; W],
        beside: [[0.0; W]; 2],
        rest: [0.0; W],
        through: [0.0; W],
        end: [0.0; W],
    };

    /// The constant terms, from the phases.
    pub(super) fn start(&mut self, turns: &Side<W>, level: Level) {
        let [cosines, sines] = &mut self.waves;
        lanes::sin_cos2pi(level, turns, &mut sines[0], &mut cosines[0]);
        let gain = &self.gain.terms[0];
        self.output[0] = times(gain, &sines[0]).map(finite);
        self.slope = scaled(&times(gain, &cosines[0]), TAU);
    }

    /// Readies the n-th terms, n from 1 on, by what those before them give.
    #[inline]
    pub(super) fn ready(&mut self, n: usize) {
        let [cosines, sines] = &self.waves;
        let [cosine, sine] = folded(&self.slopes, [cosines, sines], n);
        self.beside = [scaled(&sine, -INVERSES[n]), scaled(&cosine, INVERSES[n])];
        self.rest = fused(&self.gain.terms[0], &self.beside[1], &self.gain.beside(n, sines));
    }

    /// The n-th terms, from the phases'.
    #[inline]
    pub(super) fn go_on(&mut self, n: usize, turns: &Side<W>) {
        let angle = scaled(turns, TAU);
        self.output[n] = fused(&self.slope, turns, &self.rest);
        self.slopes[n] = scaled(&angle, WHOLE[n]);
        let [cosines, sines] = &mut self.waves;
        cosines[n] = fused(&sines[0].map(|sine| -sine), &angle, &self.beside[0]);
        sines[n] = fused(&cosines[0], &angle, &self.beside[1]);
    }

    /// The output's terms of one flow.
    fn of(&self, flow: usize) -> Terms {
        core::array::from_fn(|n| self.output[n][flow])
    }
}

/// What each loop feeds back late, of each flow.
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
struct Returned<const W: usize> {
    /// The terms.
    terms: Rows<W>,
    /// What it is where each flow's step ends.
    end: Side<W>,
}

/// Room for a step of each of so many flows side by side.
#[derive(Debug, Clone)]
pub(in super::super) struct Abreast<const W: usize> {
    /// Each operator's working terms.
    working: Vec<Working<W>>,
    /// What each loop feeds back late, by the operator that it enters.
    returned: Vec<Returned<W>>,
    /// The two functions by which a loop feeds back, at once and late.
    fed: [Local<W>; 2],
}

/// A loop on its way round: its operators, what those hear, and the two that its feedback edge enters
/// and leaves.
#[derive(Clone, Copy)]
struct Ring<'a> {
    links: &'a [Link],
    heard: &'a [usize],
    to: usize,
    from: usize,
}

/// Σ aₙxⁿ of each flow, held within binary64.
fn at<const W: usize>(terms: &Rows<W>, x: &Side<W>) -> Side<W> {
    let sum = terms.iter().rev().fold([0.0; W], |sum, term| fused(&sum, x, term));
    sum.map(finite)
}

impl<const W: usize> Abreast<W> {
    /// Room for flows of so many operators, none where the memory cannot be had.
    pub(in super::super) fn new(operators: usize) -> Option<Self> {
        let none = Returned {
            terms: [[0.0; W]; ORDER + 1],
            end: [0.0; W],
        };
        Some(Self {
            working: filled(operators, Working::NONE)?,
            returned: filled(operators, none)?,
            fed: [Local::NONE; 2],
        })
    }

    /// Takes a step of each of some flows that are like one another, no more than it has places for,
    /// from where it has come to, up to its stretch's end at most. One of which binary64 does not hold
    /// what the step works out goes no further.
    pub(in super::super) fn step(&mut self, lanes: &mut [Option<Waiting<'_>>], level: Level) {
        let Some(Some(first)) = lanes.first() else {
            return;
        };
        // Its numbers stand in the places that are left, where nobody reads them.
        let given: [&Waiting<'_>; W] = core::array::from_fn(|i| lanes.get(i).and_then(Option::as_ref).unwrap_or(first));
        self.expand(&given, level);
        let units = self.furthest(&given, level);
        let steps: [Option<Ahead>; W] =
            core::array::from_fn(|i| given[i].flow.ahead(2.0 * given[i].stretch.half, units[i]));
        let shares = steps.map(|step| step.map_or(0.0, |step| step.share));
        for link in &first.flow.links {
            let working = &mut self.working[link.operator];
            working.end = at(&working.output, &shares);
        }
        for (to, _) in first.flow.rounds.iter().filter_map(|round| round.ends) {
            let returned = &mut self.returned[to];
            returned.end = at(&returned.terms, &shares);
        }
        for (i, (lane, step)) in lanes.iter_mut().flatten().zip(&steps).enumerate() {
            let flow = &mut *lane.flow;
            let Some(step) = step else {
                flow.left = 0;
                continue;
            };
            flow.keep(step, 2.0 * lane.stretch.half, |k| self.working[k].of(i));
            for link in &flow.links {
                flow.last[link.operator] = self.working[link.operator].end[i];
            }
            for (to, _) in flow.rounds.iter().filter_map(|round| round.ends) {
                flow.lagged[to] = self.returned[to].end[i];
            }
        }
    }

    /// How far the last terms let each flow's step go, in units: until the last two of every output are
    /// 2⁻⁵⁶ of its gain; 0 where a term is beyond binary64.
    fn furthest(&self, given: &[&Waiting<'_>; W], level: Level) -> Side<W> {
        let (mut sizes, mut held) = ([[0.0_f64; W]; 2], [0.0; W]);
        for link in &given[0].flow.links {
            let goals = given.map(|lane| lane.flow.goals[link.operator]);
            for (sizes, terms) in sizes.iter_mut().zip(&self.working[link.operator].output[ORDER - 1..]) {
                for (((size, held), term), goal) in sizes.iter_mut().zip(&mut held).zip(terms).zip(&goals) {
                    *held += 0.0 * term;
                    if *goal > 0.0 {
                        *size = size.at_least(term.abs() / goal);
                    }
                }
            }
        }
        // The 23rd and the 24th root of what they are too large by.
        for sizes in &mut sizes {
            lanes::log2(level, sizes);
        }
        let [before, last] = &sizes;
        let mut units: Side<W> =
            core::array::from_fn(|i| -(before[i] * INVERSES[ORDER - 1]).at_least(last[i] * INVERSES[ORDER]));
        lanes::exp2(level, &mut units);
        core::array::from_fn(|i| if held[i] == 0.0 { units[i] } else { 0.0 })
    }

    /// The terms of every flowing operator's output about where each flow has come to.
    fn expand(&mut self, lanes: &[&Waiting<'_>; W], level: Level) {
        let starts = lanes.map(|lane| lane.flow.reached);
        let units = lanes.map(|lane| lane.flow.unit);
        let s: Side<W> = core::array::from_fn(|i| starts[i] / lanes[i].stretch.half - 1.0);
        let share: Side<W> = core::array::from_fn(|i| units[i] / lanes[i].stretch.half);
        let flow = &*lanes[0].flow;
        for round in &flow.rounds {
            let links = round.links.of(&flow.links);
            for link in links {
                let k = link.operator;
                let signals = lanes.map(|lane| &lane.stretch.signals[k]);
                let working = &mut self.working[k];
                working.gain.set(signals.map(|signal| &signal.gain), &s, &share);
                let turns = &mut working.turns;
                turns.set(signals.map(|signal| &signal.turns.bend), &s, &share);
                let own = Turns::abreast(signals.map(|signal| &signal.turns), &starts);
                turns.terms[0] = added(&turns.terms[0], &own);
                turns.terms[1] = fused(&signals.map(|signal| signal.turns.speed.0), &units, &turns.terms[1]);
                turns.count = turns.count.max(2);
                for &from in link.outside.of(&flow.heard) {
                    if let Ok([own, heard]) = self.working.get_disjoint_mut([k, from]) {
                        for (turns, heard) in own.turns.terms.iter_mut().zip(&heard.output) {
                            *turns = added(turns, heard);
                        }
                        own.turns.count = ORDER + 1;
                    }
                }
            }
            if let Some((to, from)) = round.ends {
                let feedings = lanes.map(|lane| &lane.stretch.feedings[to]);
                self.fed[0].set(feedings.map(|feeding| &feeding.at_once), &s, &share);
                self.fed[1].set(feedings.map(|feeding| &feeding.lagged), &s, &share);
                let ring = Ring {
                    links,
                    heard: &flow.heard,
                    to,
                    from,
                };
                self.go_round(ring, lanes, level);
            } else {
                for link in links {
                    let working = &mut self.working[link.operator];
                    let turns = working.turns.terms[0];
                    working.start(&turns, level);
                    for n in 1..=ORDER {
                        working.ready(n);
                        let turns = working.turns.terms[n];
                        working.go_on(n, &turns);
                    }
                }
            }
        }
    }

    /// The terms of a loop's operators and of what it feeds back late, each flow's by the time of its own
    /// lag. What it feeds back of its own output at once takes that output's n-th term, which the loop's
    /// slope at the instant gives.
    fn go_round(&mut self, ring: Ring<'_>, lanes: &[&Waiting<'_>; W], level: Level) {
        let Ring { to, from, .. } = ring;
        let rate = lanes.map(|lane| lane.flow.unit / lane.stretch.lag);
        let [first, late] = [self.fed[0].terms[0], self.fed[1].terms[0]];
        let lagged = lanes.map(|lane| lane.flow.lagged[to]);
        self.returned[to].terms[0] = lagged;
        let mut back = times(&late, &lagged);
        // Whether any hears itself at once, if only from the instant on, and how much its output then grows
        // with what enters it.
        let at_once = self.fed[0].count > 1 || first.iter().any(|first| *first != 0.0);
        if at_once {
            let solved: Side<W> = core::array::from_fn(|i| {
                if first[i] == 0.0 {
                    0.0
                } else {
                    self.solve(ring, i, (first[i], back[i]), lanes[i].flow.last[from])
                }
            });
            back = fused(&first, &solved, &back);
        }
        for link in ring.links {
            let turns = self.entering(ring, link, 0, &back);
            self.working[link.operator].start(&turns, level);
        }
        let slope = if at_once { self.slope(ring) } else { [0.0; W] };
        let over: Side<W> = core::array::from_fn(|i| 1.0 / (1.0 - slope[i] * first[i]));
        let mut given = self.working[from].output[0];
        for n in 1..=ORDER {
            let returned = &mut self.returned[to].terms;
            returned[n] = core::array::from_fn(|i| (given[i] - returned[n - 1][i]) * (INVERSES[n] * rate[i]));
            let mut back = fused(&late, &returned[n], &self.fed[1].beside(n, returned));
            if at_once {
                back = added(&back, &self.fed[0].beside(n, &self.working[from].output));
            }
            for link in ring.links {
                let turns = self.entering(ring, link, n, &back);
                let working = &mut self.working[link.operator];
                working.ready(n);
                working.go_on(n, &turns);
            }
            given = self.working[from].output[n];
            if at_once {
                // Without its own n-th term first, and then with what that makes.
                given = times(&given, &over);
                back = fused(&first, &given, &back);
                for link in ring.links {
                    let turns = self.entering(ring, link, n, &back);
                    self.working[link.operator].go_on(n, &turns);
                }
            }
        }
    }

    /// The n-th terms of the whole phase of an operator on a loop, where so much comes back to the one
    /// that the loop enters.
    #[inline]
    fn entering(&self, ring: Ring<'_>, link: &Link, n: usize, back: &Side<W>) -> Side<W> {
        let mut turns = self.working[link.operator].turns.terms[n];
        for &from in link.within.of(ring.heard) {
            turns = added(&turns, &self.working[from].output[n]);
        }
        if link.operator == ring.to {
            turns = added(&turns, back);
        }
        turns
    }

    /// How much the output that each loop feeds back grows with the phase of the operator that it
    /// enters, at the instant.
    fn slope(&mut self, ring: Ring<'_>) -> Side<W> {
        for link in ring.links {
            let mut entered = [if link.operator == ring.to { 1.0 } else { 0.0 }; W];
            for &from in link.within.of(ring.heard) {
                entered = added(&entered, &self.working[from].through);
            }
            let working = &mut self.working[link.operator];
            working.through = times(&working.slope, &entered).map(finite);
        }
        self.working[ring.from].through
    }

    /// The output of a flow's loop at the instant, of which so many turns a unit come back at once
    /// beside those that come back late, looked for from a value of it (MATH §9.6).
    fn solve(&mut self, ring: Ring<'_>, flow: usize, (first, late): (f64, f64), start: f64) -> f64 {
        let bound = self.working[ring.from].gain.terms[0][flow].abs();
        let own = self.working[ring.to].turns.terms[0][flow] + late;
        feedback::fixed_point(start.clamp(-bound, bound), bound, first, |given| {
            for link in ring.links {
                let (mut turns, mut entered) = (self.working[link.operator].turns.terms[0][flow], 0.0);
                for &from in link.within.of(ring.heard) {
                    turns += self.working[from].output[0][flow];
                    entered += self.working[from].through[flow];
                }
                if link.operator == ring.to {
                    turns = first.mul_add(given, turns + late);
                    entered += 1.0;
                }
                let working = &mut self.working[link.operator];
                let (sine, cosine) = sin_cos2pi(turns);
                let gain = working.gain.terms[0][flow];
                working.output[0][flow] = finite(gain * sine);
                working.through[flow] = finite(TAU * (gain * cosine) * entered);
            }
            let working = &self.working[ring.from];
            Fed {
                turns: first.mul_add(given, own),
                value: working.output[0][flow],
                slope: finite(working.through[flow] * first),
            }
        })
    }
}

impl Abreast<1> {
    /// Takes the steps for which a flow waits by themselves.
    pub(in super::super) fn take(&mut self, waiting: Waiting<'_>, level: Level) {
        let mut lane = [Some(waiting)];
        while lane[0].as_ref().is_some_and(Waiting::wants) {
            self.step(&mut lane, level);
        }
    }
}

/// Rooms for steps of up to [`SIDE`] flows side by side.
#[derive(Debug, Clone)]
pub struct Steps {
    one: Abreast<1>,
    four: Abreast<4>,
    eight: Abreast<SIDE>,
    /// The processor's level of instructions, whose kernels take the sines.
    level: Level,
}

impl Steps {
    /// Rooms for flows of so many operators, none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            one: Abreast::new(operators)?,
            four: Abreast::new(operators)?,
            eight: Abreast::new(operators)?,
            level: Level::best(),
        })
    }

    /// Takes steps of up to [`SIDE`] flows that wait for them, those that are alike together, until one of
    /// these waits no longer. Whether any waited.
    pub fn take<'a>(&mut self, mut waiting: impl Iterator<Item = Waiting<'a>>) -> bool {
        let mut lanes: [Option<Waiting<'a>>; SIDE] = core::array::from_fn(|_| waiting.next());
        let count = lanes.iter().flatten().count();
        let mut rest = &mut lanes[..count];
        while let [first, others @ ..] = rest {
            // Those that are like the first go with it.
            let alike = |lane: &Option<Waiting<'a>>| match (lane, &*first) {
                (Some(lane), Some(first)) => lane.is_like(first),
                _ => false,
            };
            others.sort_unstable_by_key(|lane| !alike(lane));
            let alike = 1 + others.partition_point(alike);
            let (together, others) = rest.split_at_mut(alike);
            while together.iter().flatten().all(Waiting::wants) {
                match alike {
                    1 => self.one.step(together, self.level),
                    2..=4 => self.four.step(together, self.level),
                    _ => self.eight.step(together, self.level),
                }
            }
            rest = others;
        }
        count > 0
    }
}

#[cfg(test)]
mod tests {
    use keptone_math::lanes::Level;
    use keptone_math::series::{ORDER, Series};
    use keptone_math::{MinMax, exp2, sin2pi};

    use super::super::{HEIGHT, LARGEST, MORE, PLACES, Terms, WHOLE, off_the_line};
    use super::{Rows, Side, Working, folded};

    /// u = 2⁻⁵³.
    const U: f64 = f64::EPSILON / 2.0;

    /// The outputs of a `SplitMix64` generator as numbers of [−1, 1).
    struct Random(u64);

    impl Random {
        fn number(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            f64::from(u32::try_from((z ^ (z >> 31)) >> 33).expect("31 bits")) / f64::from(1 << 30) - 1.0
        }
    }

    #[test]
    fn a_folded_sum_has_every_product_once() {
        let mut random = Random(1);
        for n in 0..=ORDER {
            let mut rows = || -> Rows<4> { core::array::from_fn(|_| core::array::from_fn(|_| random.number())) };
            let (a, waves) = (rows(), [rows(), rows()]);
            let given = folded(&a, [&waves[0], &waves[1]], n);
            for (given, wave) in given.iter().zip(&waves) {
                for i in 0..4 {
                    let products = (1..n).map(|j| a[j][i] * wave[n - j][i]);
                    let (sum, sizes) = products.fold((0.0, 0.0), |(sum, sizes), x: f64| (sum + x, sizes + x.abs()));
                    let error = (given[i] - sum).abs();
                    assert!(error <= 2.0 * WHOLE[n] * U * sizes, "{n}, {i}: {} for {sum}", given[i]);
                }
            }
        }
    }

    /// The laws of an operator about an instant: its phase there, its frequency in turns a unit of time
    /// and how much that grows in one, and its gain's rate in octaves.
    const LAWS: [(f64, f64, f64, f64); 8] = [
        (0.1, 0.2, 0.0, 0.0),
        (0.3, 0.25, 0.05, 0.0),
        (0.7, -0.2, 0.03, -0.4),
        (0.95, 0.0, 0.05, 0.8),
        (0.5, 0.01, 0.0, -1.5),
        (0.0, 0.3, 0.0, 0.5),
        (0.2, 0.0, 0.0, 0.0),
        (0.6, 0.27, 0.0, 1.0),
    ];

    /// The terms of so many operators' outputs, worked out side by side.
    fn operators<const W: usize>(laws: [(f64, f64, f64, f64); W]) -> [Terms; W] {
        let mut working = Working::NONE;
        // The gains over two units of time about the instant.
        let gains = laws.map(|(.., rate)| Series::power(1.0, rate));
        working.gain.set(gains.each_ref(), &[0.0; W], &[1.0; W]);
        // Its phase as a line and what bends it.
        let turns = laws.map(|(start, speed, bend, _)| {
            let along = Series::line(0.0, 1.0);
            Series::line(start, speed).plus(&along.times(&along).scaled(0.5 * bend))
        });
        working.turns.set(turns.each_ref(), &[0.0; W], &[1.0; W]);
        let starts: Side<W> = working.turns.terms[0];
        working.start(&starts, Level::best());
        for n in 1..=ORDER {
            working.ready(n);
            let turns = working.turns.terms[n];
            working.go_on(n, &turns);
        }
        core::array::from_fn(|i| working.of(i))
    }

    /// Σ aₙxⁿ.
    fn horner(terms: &Terms, x: f64) -> f64 {
        terms.iter().rev().fold(0.0, |sum, term| sum.mul_add(x, *term))
    }

    #[test]
    fn operators_terms_are_those_of_their_waves() {
        let [first, second] = [0, 4].map(|from| operators::<4>(core::array::from_fn(|i| LAWS[from + i])));
        let one = LAWS.map(|laws| operators([laws])[0]);
        for (i, (start, speed, bend, rate)) in LAWS.into_iter().enumerate() {
            let four = if i < 4 { &first[i] } else { &second[i - 4] };
            for (count, terms) in [(1, &one[i]), (4, four), (8, &operators(LAWS)[i])] {
                // What follows the 24th term is less than 2⁻⁵⁸ there.
                for place in [-1.0, -0.7, -0.1, 0.0, 0.3, 0.8, 1.0] {
                    let turns = 0.5f64.mul_add(bend * place * place, speed.mul_add(place, start));
                    let exact = exp2(rate * place) * sin2pi(turns);
                    let given = horner(terms, place);
                    assert!(
                        (given - exact).abs() <= 32.0 * U,
                        "{i} of {count} at {place}: {given} for {exact}"
                    );
                }
            }
        }
    }

    /// The value of terms at a point off the real line.
    fn complex(terms: &Terms, (x, y): (f64, f64)) -> (f64, f64) {
        terms.iter().rev().fold((0.0, 0.0), |(re, im): (f64, f64), term| {
            (re.mul_add(x, (-im).mul_add(y, *term)), re.mul_add(y, im * x))
        })
    }

    /// How large terms are at some places so high is within a hair of the most that they are between
    /// the places: of waves of up to 1.9 radians a step, over parts of a step.
    #[test]
    fn a_step_tells_how_large_its_outputs_are_off_the_real_line() {
        let (mut imaginary, mut size) = ([f64::INFINITY, 0.0_f64], [f64::INFINITY, 0.0_f64]);
        for (speed, rate) in [(0.3, 0.0), (0.3, 0.5), (0.3, -0.5), (0.27, 1.0), (0.15, 0.0)] {
            for step in 0..32 {
                let [terms] = operators([(f64::from(step) / 32.0, speed, 0.0, rate)]);
                for (from, to) in [(0.0, 1.0), (0.3, 0.7), (0.9, 1.0)] {
                    let places = PLACES.map(|share| share.mul_add(to - from, from));
                    for tenths in 1..=40 {
                        let height = HEIGHT * f64::from(tenths) / 40.0;
                        let (across, whole) = off_the_line(&terms, &places, height);
                        let points =
                            (0..=21).map(|k| complex(&terms, ((to - from).mul_add(f64::from(k) / 21.0, from), height)));
                        let most = points.fold((0.0, 0.0), |(across, whole): (f64, f64), (re, im)| {
                            (
                                across.at_least(im.abs()),
                                whole.at_least(re.mul_add(re, im * im).sqrt()),
                            )
                        });
                        for (worst, share) in [(&mut imaginary, across / most.0), (&mut size, whole / most.1)] {
                            *worst = [worst[0].at_most(share), worst[1].at_least(share)];
                        }
                    }
                }
            }
        }
        println!("of the largest imaginary parts {imaginary:.4?}, of the largest sizes {size:.4?}");
        for [least, most] in [imaginary, size] {
            assert!(
                MORE * least >= 1.0 && most <= 1.0 + 256.0 * U,
                "{imaginary:?}, {size:?}"
            );
        }
        // 1 + z² is 0 at i; and sizes beyond binary64 are the largest.
        let mut terms = [0.0; ORDER + 1];
        (terms[0], terms[2]) = (1.0, 1.0);
        assert_eq!(off_the_line(&terms, &[0.0; 4], 1.0), (0.0, 0.0));
        assert_eq!(off_the_line(&[1e300; ORDER + 1], &PLACES, 1e9), (LARGEST, LARGEST));
    }
}
