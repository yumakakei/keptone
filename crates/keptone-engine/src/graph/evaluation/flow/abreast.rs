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

use keptone_kernels::terms::{INVERSES, Rows, Side, Terms as Local, Waves};
use keptone_math::lanes::{self, Level};
use keptone_math::room::filled;
use keptone_math::series::{ORDER, Series};
use keptone_math::{MinMax, sin_cos2pi};

use super::super::panels::Turns;
use super::{Ahead, Link, Terms, Waiting};
use crate::binary64::finite;
use crate::feedback::{self, Fed};

/// How many flows go on side by side at the most.
pub const SIDE: usize = 8;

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

/// Takes the terms of a stretch's series about a place s of it in each flow, a unit of time a share of
/// the stretch's half length.
fn set<const W: usize>(local: &mut Local<W>, series: [&Series; W], s: &Side<W>, share: &Side<W>) {
    let count = series.iter().fold(1, |most, series| most.max(series.terms().len()));
    // Where the last time had more of them, they are to be 0s, as are those that a series has after its own.
    let last = core::mem::replace(&mut local.count, count).max(count);
    let terms = series.map(Series::all);
    for (k, row) in local.rows.iter_mut().enumerate().take(last) {
        *row = terms.map(|terms| terms[k]);
    }
    let terms = &mut local.rows[..count];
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

/// What a step works out of an operator in each flow.
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
pub(super) struct Working<const W: usize> {
    /// The terms of its phase but for what it hears within its loop.
    pub(super) turns: Local<W>,
    /// Its gain's, and those of its waves and of its output.
    pub(super) waves: Waves<W>,
    /// How much its output grows with the phase of the operator that its loop enters.
    through: Side<W>,
    /// Its output where each flow's step ends.
    end: Side<W>,
}

impl<const W: usize> Working<W> {
    pub(super) const NONE: Self = Self {
        turns: Local::NONE,
        waves: Waves::NONE,
        through: [0.0; W],
        end: [0.0; W],
    };

    /// The constant terms, from the phases.
    pub(super) fn start(&mut self, turns: &Side<W>, level: Level) {
        let [mut sines, mut cosines] = [[0.0; W]; 2];
        lanes::sin_cos2pi(level, turns, &mut sines, &mut cosines);
        self.waves.start(&sines, &cosines);
    }

    /// The output's terms of one flow.
    fn of(&self, flow: usize) -> Terms {
        self.waves.output().each_ref().map(|row| row[flow])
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
            working.end = at(working.waves.output(), &shares);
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
            for (sizes, terms) in sizes
                .iter_mut()
                .zip(&self.working[link.operator].waves.output()[ORDER - 1..])
            {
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
                set(&mut working.waves.gain, signals.map(|signal| &signal.gain), &s, &share);
                let turns = &mut working.turns;
                set(turns, signals.map(|signal| &signal.turns.bend), &s, &share);
                let own = Turns::abreast(signals.map(|signal| &signal.turns), &starts);
                turns.rows[0] = added(&turns.rows[0], &own);
                turns.rows[1] = fused(&signals.map(|signal| signal.turns.speed.0), &units, &turns.rows[1]);
                turns.count = turns.count.max(2);
                for &from in link.outside.of(&flow.heard) {
                    if let Ok([own, heard]) = self.working.get_disjoint_mut([k, from]) {
                        for (turns, heard) in own.turns.rows.iter_mut().zip(heard.waves.output()) {
                            *turns = added(turns, heard);
                        }
                        own.turns.count = ORDER + 1;
                    }
                }
            }
            if let Some((to, from)) = round.ends {
                let feedings = lanes.map(|lane| &lane.stretch.feedings[to]);
                set(&mut self.fed[0], feedings.map(|feeding| &feeding.at_once), &s, &share);
                set(&mut self.fed[1], feedings.map(|feeding| &feeding.lagged), &s, &share);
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
                    let turns = working.turns.rows[0];
                    working.start(&turns, level);
                    for n in 1..=ORDER {
                        working.waves.go_on(level, n, &working.turns.rows[n]);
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
        let [first, late] = [self.fed[0].rows[0], self.fed[1].rows[0]];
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
        let mut given = self.working[from].waves.output()[0];
        for n in 1..=ORDER {
            let returned = &mut self.returned[to].terms;
            returned[n] = core::array::from_fn(|i| (given[i] - returned[n - 1][i]) * (INVERSES[n] * rate[i]));
            let mut back = fused(&late, &returned[n], &self.fed[1].beside(n, returned));
            if at_once {
                back = added(&back, &self.fed[0].beside(n, self.working[from].waves.output()));
            }
            for link in ring.links {
                let turns = self.entering(ring, link, n, &back);
                self.working[link.operator].waves.go_on(level, n, &turns);
            }
            given = self.working[from].waves.output()[n];
            if at_once {
                // Without its own n-th term first, and then with what that makes.
                given = times(&given, &over);
                self.add(ring, n, &times(&first, &given));
            }
        }
    }

    /// Adds to the n-th terms of a loop's operators what so much more that comes back to the one that the loop enters gives
    /// them.
    fn add(&mut self, ring: Ring<'_>, n: usize, back: &Side<W>) {
        for link in ring.links {
            let mut entered = if link.operator == ring.to { *back } else { [0.0; W] };
            for &from in link.within.of(ring.heard) {
                entered = added(&entered, &self.working[from].through);
            }
            let working = &mut self.working[link.operator];
            working.through = working.waves.add(n, &entered);
        }
    }

    /// The n-th terms of the whole phase of an operator on a loop, where so much comes back to the one
    /// that the loop enters.
    #[inline]
    fn entering(&self, ring: Ring<'_>, link: &Link, n: usize, back: &Side<W>) -> Side<W> {
        let mut turns = self.working[link.operator].turns.rows[n];
        for &from in link.within.of(ring.heard) {
            turns = added(&turns, &self.working[from].waves.output()[n]);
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
            working.through = times(working.waves.slope(), &entered).map(finite);
        }
        self.working[ring.from].through
    }

    /// The output of a flow's loop at the instant, of which so many turns a unit come back at once
    /// beside those that come back late, looked for from a value of it (MATH §9.6).
    fn solve(&mut self, ring: Ring<'_>, flow: usize, (first, late): (f64, f64), start: f64) -> f64 {
        let bound = self.working[ring.from].waves.gain.rows[0][flow].abs();
        let own = self.working[ring.to].turns.rows[0][flow] + late;
        feedback::fixed_point(start.clamp(-bound, bound), bound, first, |given| {
            for link in ring.links {
                let (mut turns, mut entered) = (self.working[link.operator].turns.rows[0][flow], 0.0);
                for &from in link.within.of(ring.heard) {
                    turns += self.working[from].waves.output()[0][flow];
                    entered += self.working[from].through[flow];
                }
                if link.operator == ring.to {
                    turns = first.mul_add(given, turns + late);
                    entered += 1.0;
                }
                let working = &mut self.working[link.operator];
                let (sine, cosine) = sin_cos2pi(turns);
                let gain = working.waves.gain.rows[0][flow];
                working.waves.constants()[flow] = finite(gain * sine);
                working.through[flow] = finite(TAU * (gain * cosine) * entered);
            }
            let working = &self.working[ring.from];
            Fed {
                turns: first.mul_add(given, own),
                value: working.waves.output()[0][flow],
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
            level: keptone_kernels::level(),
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
    use keptone_math::{exp2, sin2pi};

    use super::super::Terms;
    use super::{Side, Working, set};

    /// u = 2⁻⁵³.
    const U: f64 = f64::EPSILON / 2.0;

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
        set(&mut working.waves.gain, gains.each_ref(), &[0.0; W], &[1.0; W]);
        // Its phase as a line and what bends it.
        let turns = laws.map(|(start, speed, bend, _)| {
            let along = Series::line(0.0, 1.0);
            Series::line(start, speed).plus(&along.times(&along).scaled(0.5 * bend))
        });
        set(&mut working.turns, turns.each_ref(), &[0.0; W], &[1.0; W]);
        let starts: Side<W> = working.turns.rows[0];
        working.start(&starts, Level::best());
        for n in 1..=ORDER {
            working.waves.go_on(Level::best(), n, &working.turns.rows[n]);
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
