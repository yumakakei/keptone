// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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

use super::super::panels::{Turns, Weight};
use super::{Ahead, INVERSES, Link, Returned, Run, Terms, WHOLE, Waiting};
use crate::binary64::finite;
use crate::feedback::{self, Fed, Points};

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

/// What an edge carries about each flow's instant, in its unit of time: the terms of its factor, of which there
/// are three, and whether the two after the first are 0 in every flow (MATH §8.4).
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
struct Carried<const W: usize> {
    /// The operator whose output it is.
    from: usize,
    terms: [Side<W>; 3],
    holds: bool,
}

impl<const W: usize> Carried<W> {
    /// Nothing.
    const NONE: Self = Self {
        from: 0,
        terms: [[0.0; W]; 3],
        holds: true,
    };

    /// That of a stretch's edges from an operator about a place s of it in each flow, a unit of time a share of the
    /// stretch's half length.
    fn about(from: usize, weights: [&Weight; W], s: &Side<W>, share: &Side<W>) -> Self {
        let [a, b, c] = core::array::from_fn(|n| weights.map(|weight| weight.terms()[n]));
        if weights.iter().all(|weight| weight.holds()) {
            return Self {
                from,
                terms: [a, [0.0; W], [0.0; W]],
                holds: true,
            };
        }
        let slope = fused(&scaled(&c, 2.0), s, &b);
        Self {
            from,
            terms: [
                fused(&fused(&c, s, &b), s, &a),
                times(&slope, share),
                times(&times(&c, share), share),
            ],
            holds: false,
        }
    }

    /// A sum and the n-th terms of what it carries of an operator's output.
    #[inline]
    fn onto(&self, sum: &Side<W>, output: &Rows<W>, n: usize) -> Side<W> {
        let mut sum = fused(&self.terms[0], &output[n], sum);
        if !self.holds {
            for (j, term) in self.terms.iter().enumerate().take(n + 1).skip(1) {
                sum = fused(term, &output[n - j], &sum);
            }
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
    /// How much its output grows with one of those that its loops feed back, along their edges at once.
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

    /// Adds what so much more of the phases' n-th terms makes of the n-th terms.
    #[inline]
    fn add(&mut self, n: usize, turns: &Side<W>) {
        let angle = scaled(turns, TAU);
        self.output[n] = fused(&self.slope, turns, &self.output[n]);
        self.slopes[n] = added(&self.slopes[n], &scaled(&angle, WHOLE[n]));
        let [cosines, sines] = &mut self.waves;
        cosines[n] = fused(&sines[0].map(|sine| -sine), &angle, &cosines[n]);
        sines[n] = fused(&cosines[0], &angle, &sines[n]);
    }

    /// The output's terms of one flow.
    fn of(&self, flow: usize) -> Terms {
        core::array::from_fn(|n| self.output[n][flow])
    }
}

/// What is fed back late of an operator, of each flow.
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
struct Late<const W: usize> {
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
    /// What is fed back late of each operator.
    late: Vec<Late<W>>,
    /// What each edge of those that the flow's operators hear carries, in their order.
    carried: Vec<Carried<W>>,
    /// What each edge carries that closes a loop, in the order of those that the flow's operators hear: at once and late.
    fed: Vec<[Local<W>; 2]>,
    /// The n-th terms of the turns that each of these brings.
    coming: Vec<Side<W>>,
    /// How many turns a unit of each output that is fed back brings each operator at once, by all ways round: a row
    /// for each operator.
    entered: Vec<Side<W>>,
    /// How much less than their own terms of one order the outputs that are fed back make of one another's: a
    /// matrix's factors, row by row, the reciprocals of its pivots in their places ([`Abreast::eliminate`]).
    less: Vec<Side<W>>,
    /// Their terms of that order.
    solved: Vec<Side<W>>,
    /// Room for the outputs at an instant.
    points: Points,
}

/// Loops on their way round: their operators, along which edges they close, and those whose outputs are fed back.
#[derive(Clone, Copy)]
struct Ring<'a> {
    links: &'a [Link],
    returned: &'a [Returned],
    closing: Run,
    sources: &'a [usize],
}

impl Ring<'_> {
    /// The edges that close its loops, each with its place among those of its flow.
    fn closing(&self) -> impl Iterator<Item = (usize, &Returned)> {
        self.closing.places().zip(self.closing.of(self.returned))
    }
}

/// The n-th terms of what is fed back late of an operator, n from 1 on, from the terms before these of its output and
/// of itself, and how many lags a unit of time is: τẎ = −Y + y.
#[inline]
fn after<const W: usize>(n: usize, output: &Side<W>, late: &Side<W>, rate: &Side<W>) -> Side<W> {
    core::array::from_fn(|i| (output[i] - late[i]) * (INVERSES[n] * rate[i]))
}

/// Σ aₙxⁿ of each flow, held within binary64.
fn at<const W: usize>(terms: &Rows<W>, x: &Side<W>) -> Side<W> {
    let sum = terms.iter().rev().fold([0.0; W], |sum, term| fused(&sum, x, term));
    sum.map(finite)
}

impl<const W: usize> Abreast<W> {
    /// Room for flows of so many operators, none where the memory cannot be had.
    pub(in super::super) fn new(operators: usize) -> Option<Self> {
        let none = Late {
            terms: [[0.0; W]; ORDER + 1],
            end: [0.0; W],
        };
        let edges = operators.checked_mul(operators)?;
        Some(Self {
            working: filled(operators, Working::NONE)?,
            late: filled(operators, none)?,
            carried: filled(edges, Carried::NONE)?,
            fed: filled(edges, [Local::NONE; 2])?,
            coming: filled(edges, [0.0; W])?,
            entered: filled(edges, [0.0; W])?,
            less: filled(edges, [0.0; W])?,
            solved: filled(operators, [0.0; W])?,
            points: Points::new(operators)?,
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
        for &k in &first.flow.sources {
            let late = &mut self.late[k];
            late.end = at(&late.terms, &shares);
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
            for &k in &flow.sources {
                flow.lagged[k] = self.late[k].end[i];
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
        for (carried, (from, edge)) in self.carried.iter_mut().zip(&flow.heard) {
            *carried = Carried::about(*from, lanes.map(|lane| &lane.stretch.weights[*edge]), &s, &share);
        }
        for ([at_once, late], returned) in self.fed.iter_mut().zip(&flow.returned) {
            let feedings = lanes.map(|lane| &lane.stretch.feedings[returned.edge]);
            at_once.set(feedings.map(|feeding| &feeding.at_once), &s, &share);
            late.set(feedings.map(|feeding| &feeding.lagged), &s, &share);
        }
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
                for carried in link.outside.of(&self.carried) {
                    if let Ok([own, heard]) = self.working.get_disjoint_mut([k, carried.from]) {
                        for (n, turns) in own.turns.terms.iter_mut().enumerate() {
                            *turns = carried.onto(turns, &heard.output, n);
                        }
                        own.turns.count = ORDER + 1;
                    }
                }
            }
            let sources = round.sources.of(&flow.sources);
            if sources.is_empty() {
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
            } else {
                let ring = Ring {
                    links,
                    returned: &flow.returned,
                    closing: round.closing,
                    sources,
                };
                self.go_round(ring, lanes, level);
            }
        }
    }

    /// The terms of the operators on loops and of what is fed back late of them, each flow's by the time of its
    /// own lag. What is fed back at once takes the outputs' own n-th terms, which solve as many linear
    /// equations as there are such outputs, by the loops' slopes at the instant.
    fn go_round(&mut self, ring: Ring<'_>, lanes: &[&Waiting<'_>; W], level: Level) {
        let rate = lanes.map(|lane| lane.flow.unit / lane.stretch.lag);
        for &k in ring.sources {
            self.late[k].terms[0] = lanes.map(|lane| lane.flow.lagged[k]);
        }
        // Whether any is heard at once, if only from the instant on.
        let mut at_once = false;
        for (place, returned) in ring.closing() {
            let [first, late] = &self.fed[place];
            at_once |= first.count > 1 || first.terms[0].iter().any(|first| *first != 0.0);
            self.coming[place] = times(&late.terms[0], &self.late[returned.from].terms[0]);
        }
        if at_once {
            for (i, lane) in lanes.iter().enumerate() {
                self.solve(ring, i, &lane.flow.last);
            }
            self.return_at_once(ring);
        }
        for link in ring.links {
            let turns = self.entering(link, 0);
            self.working[link.operator].start(&turns, level);
        }
        if at_once {
            self.eliminate(ring);
        }
        if let ([link], Run { start, len: 1 }) = (ring.links, ring.closing) {
            self.hear_itself((link.operator, start), &rate, at_once);
            return;
        }
        for n in 1..=ORDER {
            for &k in ring.sources {
                let late = &mut self.late[k].terms;
                late[n] = after(n, &self.working[k].output[n - 1], &late[n - 1], &rate);
            }
            for (place, returned) in ring.closing() {
                let ([first, late], lagged) = (&self.fed[place], &self.late[returned.from].terms);
                let mut back = fused(&late.terms[0], &lagged[n], &late.beside(n, lagged));
                if at_once {
                    back = added(&back, &first.beside(n, &self.working[returned.from].output));
                }
                self.coming[place] = back;
            }
            for link in ring.links {
                let turns = self.entering(link, n);
                let working = &mut self.working[link.operator];
                working.ready(n);
                working.go_on(n, &turns);
            }
            if at_once {
                // That was without what the outputs' own n-th terms bring.
                self.substitute(ring, n);
                self.add(ring, n);
            }
        }
    }

    /// The terms from the first on of an operator that hears itself along one edge and is on no other loop, as on
    /// most loops: the same without looking for anything else.
    fn hear_itself(&mut self, (k, place): (usize, usize), rate: &Side<W>, at_once: bool) {
        let (working, late) = (&mut self.working[k], &mut self.late[k].terms);
        let ([first, lagged], entered, over) = (&self.fed[place], &self.entered[k], &self.less[0]);
        for n in 1..=ORDER {
            late[n] = after(n, &working.output[n - 1], &late[n - 1], rate);
            let mut back = fused(&lagged.terms[0], &late[n], &lagged.beside(n, late));
            if at_once {
                back = added(&back, &first.beside(n, &working.output));
            }
            let turns = added(&working.turns.terms[n], &back);
            working.ready(n);
            working.go_on(n, &turns);
            if at_once {
                working.add(n, &times(entered, &times(&working.output[n], over)));
            }
        }
    }

    /// Adds to the n-th terms what the outputs' that were just solved for bring at once.
    fn add(&mut self, ring: Ring<'_>, n: usize) {
        let count = ring.sources.len();
        for k in ring.links.iter().map(|link| link.operator) {
            let entered = self.entered[count * k..][..count].iter().zip(&self.solved);
            let turns = entered.fold([0.0; W], |turns, (entered, solved)| fused(entered, solved, &turns));
            self.working[k].add(n, &turns);
        }
    }

    /// Adds to what comes along the edges that close loops what the terms just solved for bring at once.
    fn return_at_once(&mut self, ring: Ring<'_>) {
        for (place, returned) in ring.closing() {
            let solved = &self.solved[returned.source];
            self.coming[place] = fused(&self.fed[place][0].terms[0], solved, &self.coming[place]);
        }
    }

    /// The n-th terms of the whole phase of an operator on loops.
    #[expect(
        clippy::inline_always,
        reason = "a call takes as long as what it does, some 25 times for each operator"
    )]
    #[inline(always)]
    fn entering(&self, link: &Link, n: usize) -> Side<W> {
        let mut turns = self.working[link.operator].turns.terms[n];
        for carried in link.within.of(&self.carried) {
            turns = carried.onto(&turns, &self.working[carried.from].output, n);
        }
        for coming in link.returned.of(&self.coming) {
            turns = added(&turns, coming);
        }
        turns
    }

    /// Readies the equations that the n-th terms y of the outputs solve that are fed back, the same for every n: of
    /// what they are without what they bring at once, e, y = e + Dy, D how much each grows with another's along
    /// the loops at the instant. I − D has pivots above 0 without rows being exchanged, as the sizes of D's
    /// entries leave it a matrix of a largest eigenvalue below 1 (MATH §9.6).
    fn eliminate(&mut self, ring: Ring<'_>) {
        let count = ring.sources.len();
        for column in 0..count {
            for link in ring.links {
                let mut entered = [0.0; W];
                for (returned, [first, _]) in link.returned.of(ring.returned).iter().zip(link.returned.of(&self.fed)) {
                    if returned.source == column {
                        entered = added(&entered, &first.terms[0]);
                    }
                }
                for carried in link.within.of(&self.carried) {
                    entered = fused(&carried.terms[0], &self.working[carried.from].through, &entered);
                }
                let working = &mut self.working[link.operator];
                working.through = times(&working.slope, &entered).map(finite);
                self.entered[count * link.operator + column] = entered;
            }
            for (row, &other) in ring.sources.iter().enumerate() {
                let one = if row == column { 1.0 } else { 0.0 };
                self.less[count * row + column] = self.working[other].through.map(|through| one - through);
            }
        }
        for pivot in 0..count {
            let over = self.less[count * pivot + pivot].map(|pivot| 1.0 / pivot);
            self.less[count * pivot + pivot] = over;
            for row in pivot + 1..count {
                let share = times(&self.less[count * row + pivot], &over);
                self.less[count * row + pivot] = share;
                for column in pivot + 1..count {
                    let above = self.less[count * pivot + column].map(|above| -above);
                    let own = &mut self.less[count * row + column];
                    *own = fused(&share, &above, own);
                }
            }
        }
    }

    /// Solves these equations for the n-th terms, from those that the outputs have without what they bring at once.
    fn substitute(&mut self, ring: Ring<'_>, n: usize) {
        if let [source] = ring.sources {
            self.solved[0] = times(&self.working[*source].output[n], &self.less[0]);
            return;
        }
        let count = ring.sources.len();
        for (row, &source) in ring.sources.iter().enumerate() {
            let mut own = self.working[source].output[n];
            for column in 0..row {
                let share = self.less[count * row + column].map(|share| -share);
                own = fused(&share, &self.solved[column], &own);
            }
            self.solved[row] = own;
        }
        for row in (0..count).rev() {
            let mut own = self.solved[row];
            for column in row + 1..count {
                let share = self.less[count * row + column].map(|share| -share);
                own = fused(&share, &self.solved[column], &own);
            }
            self.solved[row] = times(&own, &self.less[count * row + row]);
        }
    }

    /// The outputs of a flow at the instant that are fed back at once beside what comes late, looked for from a
    /// value of each (MATH §9.6): one between its bounds, and several by Newton's steps for all of them.
    fn solve(&mut self, ring: Ring<'_>, flow: usize, start: &[f64]) {
        let Self {
            working,
            carried,
            fed,
            coming,
            solved,
            points,
            ..
        } = self;
        let count = ring.sources.len();
        let firsts = ring.closing().map(|(place, _)| fed[place][0].terms[0][flow].abs());
        let largest = firsts.fold(0.0, f64::at_least);
        if largest == 0.0 {
            solved[..count].iter_mut().for_each(|solved| solved[flow] = 0.0);
            return;
        }
        for ((value, bound), &source) in points.values.iter_mut().zip(&mut points.bounds).zip(ring.sources) {
            (*value, *bound) = (start[source], working[source].gain.terms[0][flow].abs());
        }
        // The outputs where those that are fed back are so large, and how much each grows with another.
        let mut given = |values: &[f64], outputs: &mut [f64], slopes: &mut [f64]| {
            for column in 0..count {
                for link in ring.links {
                    // The outputs themselves on the first way round.
                    let (mut turns, mut entered) = (working[link.operator].turns.terms[0][flow], 0.0);
                    for carried in link.within.of(carried) {
                        let (factor, other) = (carried.terms[0][flow], &working[carried.from]);
                        turns = factor.mul_add(other.output[0][flow], turns);
                        entered = factor.mul_add(other.through[flow], entered);
                    }
                    for (place, returned) in link.returned.places().zip(link.returned.of(ring.returned)) {
                        let first = fed[place][0].terms[0][flow];
                        turns = first.mul_add(values[returned.source], turns + coming[place][flow]);
                        entered += if returned.source == column { first } else { 0.0 };
                    }
                    let working = &mut working[link.operator];
                    if column == 0 {
                        let (sine, cosine) = sin_cos2pi(turns);
                        let gain = working.gain.terms[0][flow];
                        working.output[0][flow] = finite(gain * sine);
                        working.slope[flow] = finite(TAU * (gain * cosine));
                    }
                    working.through[flow] = finite(working.slope[flow] * entered);
                }
                for (row, other) in ring.sources.iter().enumerate() {
                    slopes[count * row + column] = working[*other].through[flow];
                }
            }
            for (output, source) in outputs.iter_mut().zip(ring.sources) {
                *output = working[*source].output[0][flow];
            }
        };
        if let [bound] = points.bounds[..count] {
            let root = feedback::fixed_point(points.values[0], bound, largest, |value| {
                let (mut output, mut slope) = ([0.0], [0.0]);
                given(&[value], &mut output, &mut slope);
                Fed {
                    value: output[0],
                    slope: slope[0],
                }
            });
            solved[0][flow] = root;
        } else {
            feedback::fixed_points(points, count, given);
            for (solved, value) in solved.iter_mut().zip(&points.values[..count]) {
                solved[flow] = *value;
            }
        }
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
        while !rest.is_empty() {
            // Those that are like the first go with it.
            let mut alike = 1;
            for i in 1..rest.len() {
                if let (Some(first), Some(lane)) = (&rest[0], &rest[i])
                    && lane.is_like(first)
                {
                    rest.swap(alike, i);
                    alike += 1;
                }
            }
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
    use keptone_math::{exp2, sin2pi};

    use super::super::{Terms, WHOLE};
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
}
