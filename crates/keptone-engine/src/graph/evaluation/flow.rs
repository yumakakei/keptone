// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The graph's loops over a stretch of time (docs/MATH.md §9.5, §9.6). What a loop feeds back late
//! follows τẎ = −Y + y, y the loop's output, which itself takes Y. Every operator on a loop, and
//! every one that a loop hears, is an analytic function of the time over the stretch, so that from Y
//! at an instant each function's power series there follows, term by term, to the 24th; a step goes
//! as far as the last terms allow, and Y at its end starts the next. The steps' series are what a
//! panel's nodes take of these operators, and tell how large they are off the real line (§11.2). Of
//! loops of which nothing lags, in which Y has no part, it takes those that a panel's nodes would find
//! costly.

use core::f64::consts::TAU;

use keptone_math::panel::{Rule, Values};
use keptone_math::room::{empty, filled};
use keptone_math::series::{ORDER, Series};
use keptone_math::{MinMax, exp2, log2, sin_cos2pi};

use super::panels::Stretch;
use super::{Plan, Run, Stage};
use crate::binary64::{finite, floor_count};
use crate::feedback::{self, Fed};

/// The terms of a power series from the constant up.
type Terms = [f64; ORDER + 1];

/// The steps that are kept at once: a panel that would take more is cut where they end.
pub(super) const STEPS: usize = 64;

/// How small a step leaves the last two terms of each output, of the operator's largest gain over
/// the stretch: 2⁻⁵⁶.
const GOAL: f64 = f64::from_bits((1023 - 56) << 52);

/// 1/n for n from 1 to 24, and 0 for 0.
const INVERSES: Terms = {
    let mut inverses = [0.0; ORDER + 1];
    let mut n = 1;
    while n <= ORDER {
        inverses[n] = 1.0 / WHOLE[n];
        n += 1;
    }
    inverses
};

/// n for n from 0 to 24.
const WHOLE: Terms = {
    let mut numbers = [0.0; ORDER + 1];
    let mut n = 1;
    while n <= ORDER {
        numbers[n] = numbers[n - 1] + 1.0;
        n += 1;
    }
    numbers
};

/// Σ aⱼbₙ₋ⱼ for j from 1 to n − 1, in four sums side by side, the two products that take the
/// (n − 1)-th terms last, so that what comes before them is there when those are.
#[inline]
fn folded(a: &Terms, b: &[[f64; 2]; ORDER + 1], n: usize) -> [f64; 2] {
    if n < 2 {
        return [0.0; 2];
    }
    let mut sums = [[0.0_f64; 2]; 4];
    if n > 3 {
        let (fours, rest) = a[2..n - 1].as_chunks::<4>();
        let (first, others) = b[2..n - 1].as_rchunks::<4>();
        for (a, b) in fours.iter().zip(others.iter().rev()) {
            for (i, sum) in sums.iter_mut().enumerate() {
                for (sum, b) in sum.iter_mut().zip(b[3 - i]) {
                    *sum = a[i].mul_add(b, *sum);
                }
            }
        }
        for (sum, (a, b)) in sums.iter_mut().zip(rest.iter().zip(first.iter().rev())) {
            for (sum, b) in sum.iter_mut().zip(b) {
                *sum = a.mul_add(*b, *sum);
            }
        }
    }
    core::array::from_fn(|l| {
        let sum = (sums[0][l] + sums[1][l]) + (sums[2][l] + sums[3][l]);
        let sum = a[1].mul_add(b[n - 1][l], sum);
        if n > 2 { a[n - 1].mul_add(b[1][l], sum) } else { sum }
    })
}

/// A function's terms about an instant, in a unit of time of the step's.
#[derive(Debug, Clone, Copy)]
struct Local {
    /// The terms.
    terms: Terms,
    /// How many there are from the constant on, 1 at least.
    count: usize,
}

impl Local {
    /// 0.
    const NONE: Self = Self {
        terms: [0.0; ORDER + 1],
        count: 1,
    };

    /// Those of a stretch's series about a place s of it, a unit of time a share of its half
    /// length.
    fn about(series: &Series, s: f64, share: f64) -> Self {
        let given = series.terms();
        let count = given.len();
        let mut terms = [0.0; ORDER + 1];
        terms[..count].copy_from_slice(given);
        for first in 0..count.saturating_sub(1) {
            for k in (first..count - 1).rev() {
                terms[k] = terms[k + 1].mul_add(s, terms[k]);
            }
        }
        let mut power = 1.0;
        for term in &mut terms[..count] {
            *term *= power;
            power *= share;
        }
        Self { terms, count }
    }

    /// The n-th term of its product with a function whose terms are given by their number, but
    /// for what its constant term gives.
    #[inline]
    fn beside(&self, n: usize, other: impl Fn(usize) -> f64) -> f64 {
        (1..self.count.min(n + 1))
            .rev()
            .fold(0.0, |sum: f64, j| self.terms[j].mul_add(other(n - j), sum))
    }
}

/// What a step works out of an operator.
#[derive(Debug, Clone, Copy)]
struct Working {
    /// The terms of its phase but for what it hears within its loop.
    turns: Terms,
    /// Its gain's.
    gain: Local,
    /// 2πn times the n-th term of its whole phase.
    slopes: Terms,
    /// Its cosine's and its sine's terms.
    waves: [[f64; 2]; ORDER + 1],
    /// Its output's.
    output: Terms,
    /// What a term of its whole phase gives the same term of its output, 2πg times the cosine's
    /// constant term.
    slope: f64,
    /// How the two waves go with the phase at the instant, a turn's 2π taken for 1.
    across: [f64; 2],
    /// What the terms before the n-th give the n-th ones of its waves.
    beside: [f64; 2],
    /// What they give its output's.
    rest: f64,
    /// How much its output grows with the phase of the operator that its loop enters.
    through: f64,
}

impl Working {
    const NONE: Self = Self {
        turns: [0.0; ORDER + 1],
        gain: Local::NONE,
        slopes: [0.0; ORDER + 1],
        waves: [[0.0; 2]; ORDER + 1],
        output: [0.0; ORDER + 1],
        slope: 0.0,
        across: [0.0; 2],
        beside: [0.0; 2],
        rest: 0.0,
        through: 0.0,
    };

    /// The constant terms, from the phase.
    fn start(&mut self, turns: f64) {
        let (sine, cosine) = sin_cos2pi(turns);
        let gain = self.gain.terms[0];
        (self.waves[0], self.across) = ([cosine, sine], [-sine, cosine]);
        self.output[0] = finite(gain * sine);
        self.slope = TAU * (gain * cosine);
    }

    /// Readies the n-th terms, n from 1 on, by what those before them give.
    #[inline]
    fn ready(&mut self, n: usize) {
        // The two waves side by side all the way, as they are read: what is stored in two halves
        // keeps what reads it whole waiting.
        let [cosine, sine] = folded(&self.slopes, &self.waves, n);
        let turned = [sine, cosine];
        for ((beside, turned), inverse) in self.beside.iter_mut().zip(turned).zip([-INVERSES[n], INVERSES[n]]) {
            *beside = turned * inverse;
        }
        let output = self.gain.beside(n, |j| self.waves[j][1]);
        self.rest = self.gain.terms[0].mul_add(cosine * INVERSES[n], output);
    }

    /// The n-th terms, from the phase's.
    #[inline]
    fn go_on(&mut self, n: usize, turns: f64) {
        let angle = TAU * turns;
        self.output[n] = self.slope.mul_add(turns, self.rest);
        self.slopes[n] = WHOLE[n] * angle;
        for (wave, (across, beside)) in self.waves[n].iter_mut().zip(self.across.iter().zip(&self.beside)) {
            *wave = across.mul_add(angle, *beside);
        }
    }
}

/// The heights off the real line up to which a step tells how large its outputs are, in halves of
/// its length. Its terms, 2⁻⁵⁶ at a step's length, are as large as the gain at 5.04 times that,
/// where the series no longer converges; up to four times they tell what the function is.
const HEIGHTS: usize = 8;

/// The size from which on something off the real line is as good as not bounded, 2¹⁰⁰⁰.
const LARGEST: f64 = f64::from_bits((1023 + 1000) << 52);

/// The places above which a step takes how large an output is: its start, its middle and its end.
const PLACES: usize = 3;

/// How much larger than at the largest of its [`PLACES`] an output may be between them. Its terms
/// fall as those of a wave of 1.95 radians a step do, half of which lies between two of them, and
/// such a wave is no larger there than 1/cos(1.95/4) = 1.132 times what it is at the nearer one.
const MORE: f64 = 1.14;

/// How large something is at most up to each height off the real line from 0 to [`HEIGHTS`].
type Heights = [f64; HEIGHTS + 1];

/// What a step keeps of an operator that others than the flow take.
#[derive(Debug, Clone, Copy)]
struct Kept {
    /// Its output's terms.
    terms: Terms,
    /// How large the output's imaginary part is above the step, by the height in halves of the
    /// step's length.
    imaginary: Heights,
    /// How large the output is there.
    size: Heights,
}

impl Kept {
    const NONE: Self = Self {
        terms: [0.0; ORDER + 1],
        imaginary: [0.0; HEIGHTS + 1],
        size: [0.0; HEIGHTS + 1],
    };

    /// An output's terms, and how large it is above a step that goes so far, at each height in
    /// halves of a length.
    fn new(terms: &Terms, reached: f64, length: f64) -> Self {
        const POINTS: usize = PLACES * HEIGHTS;
        // The value at x + iy is b₀ − xb₁ + iyb₁ with bₙ = aₙ + 2xbₙ₊₁ − (x² + y²)bₙ₊₂, at every
        // height above every place side by side.
        let heights: [f64; HEIGHTS] = core::array::from_fn(|i| 0.5 * length * WHOLE[i + 1]);
        let places: [f64; PLACES] = core::array::from_fn(|k| 0.5 * reached * WHOLE[k]);
        let twice: [f64; POINTS] = core::array::from_fn(|i| 2.0 * places[i / HEIGHTS]);
        let squares: [f64; POINTS] = core::array::from_fn(|i| {
            let (x, y) = (places[i / HEIGHTS], heights[i % HEIGHTS]);
            -x.mul_add(x, y * y)
        });
        let (mut now, mut last) = ([0.0_f64; POINTS], [0.0_f64; POINTS]);
        for term in terms.iter().rev() {
            for i in 0..POINTS {
                let next = twice[i].mul_add(now[i], squares[i].mul_add(last[i], *term));
                (last[i], now[i]) = (now[i], next);
            }
        }
        // Comparisons alone, which the processor makes side by side.
        let larger = |a: f64, b: f64| if a > b { a } else { b };
        let (mut across, mut whole, mut held) = ([0.0_f64; HEIGHTS], [0.0_f64; HEIGHTS], 0.0);
        let (now, _) = now.as_chunks::<HEIGHTS>();
        let (last, _) = last.as_chunks::<HEIGHTS>();
        for ((now, last), place) in now.iter().zip(last).zip(&places) {
            for i in 0..HEIGHTS {
                let imaginary = (heights[i] * last[i]).abs();
                let size = last[i].mul_add(-place, now[i]).abs() + imaginary;
                held += 0.0 * size;
                (across[i], whole[i]) = (larger(imaginary, across[i]), larger(size, whole[i]));
            }
        }
        // Each no smaller than the one below, and at LARGEST where binary64 does not hold them.
        let most = |size: f64, below: f64| {
            let size = MORE * size;
            larger(if held == 0.0 && size < LARGEST { size } else { LARGEST }, below)
        };
        let mut kept = Self {
            terms: *terms,
            ..Self::NONE
        };
        let first = places.map(|place| horner(terms, place).abs());
        kept.size[0] = most(larger(larger(first[0], first[1]), first[2]), 0.0);
        for i in 0..HEIGHTS {
            kept.imaginary[i + 1] = most(across[i], kept.imaginary[i]);
            kept.size[i + 1] = most(whole[i], kept.size[i]);
        }
        kept
    }

    /// The two at a height up to [`HEIGHTS`], on the lines from one height to the next, below
    /// which lies what bends upwards with the height, as an analytic function's largest does.
    fn above(&self, height: f64) -> (f64, f64) {
        let i = usize::try_from(floor_count(height)).map_or(HEIGHTS - 1, |i| i.min(HEIGHTS - 1));
        let along = |sizes: &Heights| (sizes[i + 1] - sizes[i]).mul_add(height - WHOLE[i], sizes[i]);
        (along(&self.imaginary), along(&self.size))
    }
}

/// A loop on its way from one term of its operators to the next.
struct Turn<'a> {
    /// Every operator's terms.
    working: &'a mut [Working],
    /// The loop's operators, in their order.
    links: &'a [Link],
    /// What those hear.
    heard: &'a [usize],
    /// The operator that its feedback edge enters.
    to: usize,
    /// The one that it leaves.
    from: usize,
}

impl Turn<'_> {
    /// Its operators' n-th terms, which `take` takes from each one's phase, and the n-th of the
    /// output that it feeds back. The operator that the loop enters has so many turns beside its
    /// own and a share of what comes back late, whose n-th term is the last of all to be known, so
    /// that nothing waits for it but the sum that it goes into.
    #[inline]
    fn pass(&mut self, n: usize, beside: f64, (share, late): (f64, f64), take: impl Fn(&mut Working, f64)) -> f64 {
        for link in self.links {
            let own = self.working[link.operator].turns[n];
            let heard = link.within.of(self.heard).iter();
            let mut turns = heard.fold(own, |sum, from| sum + self.working[*from].output[n]);
            if link.operator == self.to {
                turns = share.mul_add(late, turns + beside);
            }
            take(&mut self.working[link.operator], turns);
        }
        self.working[self.from].output[n]
    }

    /// The constant terms, so many turns a unit of its output fed back at once and those that come
    /// back late, looked for from a value of that output; and how much the output grows with the
    /// phase of the operator that the loop enters.
    fn solve(&mut self, first: f64, late: (f64, f64), start: f64) -> f64 {
        if first == 0.0 {
            self.pass(0, 0.0, late, Working::start);
            return 0.0;
        }
        let bound = self.working[self.from].gain.terms[0].abs();
        let own = late.0.mul_add(late.1, self.working[self.to].turns[0]);
        let solved = feedback::fixed_point(start.clamp(-bound, bound), bound, first, |given| Fed {
            turns: first.mul_add(given, own),
            value: self.pass(0, first * given, late, Working::start),
            slope: finite(self.slope() * first),
        });
        self.pass(0, first * solved, late, Working::start);
        self.slope()
    }

    /// How much the output that it feeds back grows with the phase of the operator that it enters,
    /// at the instant.
    fn slope(&mut self) -> f64 {
        for link in self.links {
            let entered = if link.operator == self.to { 1.0 } else { 0.0 };
            let heard = link.within.of(self.heard).iter();
            let turns = heard.fold(entered, |sum, from| sum + self.working[*from].through);
            let working = &mut self.working[link.operator];
            working.through = finite(working.slope * turns);
        }
        self.working[self.from].through
    }
}

/// A step of a flow.
#[derive(Debug, Clone, Copy)]
struct Step {
    /// Its start, in samples from the stretch's.
    start: f64,
    /// Its end.
    end: f64,
    /// How many halves of its length, as far as its series would have let it go, a sample is.
    halves: f64,
}

/// An operator of the flow.
#[derive(Debug, Clone, Copy)]
struct Link {
    /// The operator.
    operator: usize,
    /// Those that it hears from outside of its loop, a run of what the flow's operators hear.
    outside: Run,
    /// Those that it hears within its loop, but for the feedback edge's.
    within: Run,
    /// How small a step leaves the last two terms of its output.
    goal: f64,
}

/// A stage of a plan that flows.
#[derive(Debug, Clone, Copy)]
struct Round {
    /// Its operators in their order, a run of the flow's.
    links: Run,
    /// The operators that its feedback edge enters and leaves, none where it is no loop.
    ends: Option<(usize, usize)>,
}

/// The steps of a stretch's loops, those that the panel on its way needs, and what they are worked out
/// on.
#[derive(Debug, Clone)]
pub struct Flow {
    /// The steps, in their order.
    steps: Vec<Step>,
    /// Where the last of them ends, in samples from the stretch's start, whether or not it has been let
    /// go of; none before the first.
    reached: Option<f64>,
    /// What they keep, every operator's at each step, after those of the steps let go of.
    kept: Vec<Kept>,
    /// How many steps let go of lie before them there.
    gone: usize,
    /// Whether something else than the flow takes each operator's output.
    taken: Vec<bool>,
    /// Each operator's working terms.
    working: Vec<Working>,
    /// The stages of the plan that flow, in their order.
    rounds: Vec<Round>,
    /// Their operators, in their order.
    links: Vec<Link>,
    /// What those hear.
    heard: Vec<usize>,
    /// What each loop feeds back late at the last step's end, by the operator that it enters.
    lagged: Vec<f64>,
    /// Each loop's output there, from which its delay-free part is looked for.
    given: Vec<f64>,
    /// The terms of what each loop feeds back, by the same.
    returned: Vec<Terms>,
    /// A unit of time in samples: one, or the largest power of 2 within the lag where that is
    /// shorter.
    unit: f64,
    /// The last step's length in units.
    share: f64,
}

impl Flow {
    /// Room for so many operators, none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            steps: empty(STEPS)?,
            reached: None,
            kept: filled(operators.checked_mul(STEPS)?, Kept::NONE)?,
            gone: 0,
            taken: filled(operators, false)?,
            working: filled(operators, Working::NONE)?,
            rounds: empty(operators)?,
            links: empty(operators)?,
            heard: empty(operators.checked_mul(operators)?)?,
            lagged: filled(operators, 0.0)?,
            given: filled(operators, 0.0)?,
            returned: filled(operators, [0.0; ORDER + 1])?,
            unit: 1.0,
            share: 0.0,
        })
    }

    /// Begins a stretch of a plan some of whose operators flow, from what each loop feeds back late
    /// at its start, by the operator that it enters, and from its output there.
    pub(super) fn begin(
        &mut self,
        (plan, flowing): (&Plan, &[bool]),
        stretch: &Stretch<'_>,
        [lagged, given]: [&[f64]; 2],
    ) {
        self.rounds.clear();
        self.links.clear();
        self.heard.clear();
        for stage in &plan.stages {
            let (order, ends) = match stage {
                Stage::Operator(k) => (core::slice::from_ref(k), None),
                Stage::Feedback(stage) => (plan.order(stage), Some((stage.to, stage.from))),
                Stage::Silent(_) => continue,
            };
            if !order.iter().any(|k| flowing[*k]) {
                continue;
            }
            let start = self.links.len();
            for &operator in order {
                let [outside, within] = [false, true].map(|inside| {
                    let start = self.heard.len();
                    let heard = plan.modulators(operator);
                    self.heard.extend(heard.filter(|from| order.contains(from) == inside));
                    Run {
                        start,
                        len: self.heard.len() - start,
                    }
                });
                self.links.push(Link {
                    operator,
                    outside,
                    within,
                    goal: GOAL * stretch.signals[operator].gain.largest(1.0),
                });
            }
            self.rounds.push(Round {
                links: Run {
                    start,
                    len: order.len(),
                },
                ends,
            });
        }
        self.taken.fill(false);
        for &k in plan.carriers() {
            self.taken[k] = true;
        }
        for k in (0..plan.operators()).filter(|k| !flowing[*k]) {
            for from in plan.modulators(k) {
                self.taken[from] = true;
            }
        }
        self.steps.clear();
        (self.gone, self.reached) = (0, None);
        let count = self.lagged.len().min(lagged.len()).min(given.len());
        self.lagged[..count].copy_from_slice(&lagged[..count]);
        self.given[..count].copy_from_slice(&given[..count]);
        self.unit = if stretch.lag < 1.0 {
            f64::from_bits(stretch.lag.at_least(f64::MIN_POSITIVE).to_bits() & f64::INFINITY.to_bits())
        } else {
            1.0
        };
        self.share = 0.0;
    }

    /// What a loop feeds back late at the last step's end, by the operator that it enters, and its
    /// output there, by the one that it leaves.
    pub(super) fn ends(&self, entered: usize, left: usize) -> (f64, f64) {
        (self.lagged[entered], self.last(left))
    }

    /// An operator's output at the last step's end.
    pub(super) fn last(&self, k: usize) -> f64 {
        finite(horner(&self.working[k].output, self.share))
    }

    /// Whether something else than the flow takes an operator's output, so that its steps keep it.
    pub(super) fn is_taken(&self, k: usize) -> bool {
        self.taken[k]
    }

    /// Where its steps end, in samples from the stretch's start, none before the first.
    pub(super) const fn reached(&self) -> Option<f64> {
        self.reached
    }

    /// Whether it holds as many steps as it has room for.
    pub(super) fn is_full(&self) -> bool {
        self.steps.len() >= STEPS
    }

    /// Lets go of the steps that end at or before a place in the stretch.
    pub(super) fn forget(&mut self, before: f64) {
        let gone = self.steps.partition_point(|step| step.end <= before);
        self.steps.drain(..gone);
        self.gone += gone;
    }

    /// Takes a step from the last one's end, up to the stretch's end at most, and gives how long
    /// it would have been: 0, and no step, where binary64 does not hold what it works out.
    pub(super) fn step(&mut self, stretch: &Stretch<'_>) -> f64 {
        let (start, whole) = (self.reached.unwrap_or(0.0), 2.0 * stretch.half);
        self.expand(stretch, start);
        // Beyond some stretches' lengths it says no more.
        let length = (self.furthest() * self.unit).at_most(4.0 * whole);
        let end = if length < whole - start { start + length } else { whole };
        if end.partial_cmp(&start) != Some(core::cmp::Ordering::Greater) {
            return 0.0;
        }
        self.share = (end - start) / self.unit;
        for (to, from) in self.rounds.iter().filter_map(|round| round.ends) {
            self.lagged[to] = finite(horner(&self.returned[to], self.share));
            self.given[to] = self.last(from);
        }
        let count = self.working.len();
        if self.gone + self.steps.len() >= STEPS {
            // Back to the start of the room, over what has been let go of.
            let from = self.gone * count;
            self.kept.copy_within(from..from + self.steps.len() * count, 0);
            self.gone = 0;
        }
        let first = (self.gone + self.steps.len()) * count;
        for k in self.links.iter().map(|link| link.operator) {
            if self.taken[k] {
                self.kept[first + k] = Kept::new(&self.working[k].output, self.share, length / self.unit);
            }
        }
        self.steps.push(Step {
            start,
            end,
            halves: 2.0 / length,
        });
        self.reached = Some(end);
        length
    }

    /// How far the last terms let a step go, in units: until the last two of every output are
    /// 2⁻⁵⁶ of its gain; 0 where a term is beyond binary64.
    fn furthest(&self) -> f64 {
        let (mut sizes, mut held) = ([0.0_f64; 2], 0.0);
        for link in &self.links {
            let last = &self.working[link.operator].output[ORDER - 1..];
            for (size, term) in sizes.iter_mut().zip(last) {
                held += 0.0 * term;
                if link.goal > 0.0 {
                    *size = size.at_least(term.abs() / link.goal);
                }
            }
        }
        if held != 0.0 {
            return 0.0;
        }
        let [before, last] = sizes.map(log2);
        exp2(-(before * INVERSES[ORDER - 1]).at_least(last * INVERSES[ORDER]))
    }

    /// The terms of every flowing operator's output about a place in the stretch.
    fn expand(&mut self, stretch: &Stretch<'_>, start: f64) {
        let (s, share) = (start / stretch.half - 1.0, self.unit / stretch.half);
        let about = |series: &Series| Local::about(series, s, share);
        for n in 0..self.rounds.len() {
            let round = self.rounds[n];
            for link in round.links.of(&self.links) {
                let (k, signal) = (link.operator, &stretch.signals[link.operator]);
                let mut turns = about(&signal.turns.bend).terms;
                turns[0] += signal.turns.along(start);
                turns[1] += signal.turns.speed.0 * self.unit;
                for &from in link.outside.of(&self.heard) {
                    for (turns, heard) in turns.iter_mut().zip(&self.working[from].output) {
                        *turns += heard;
                    }
                }
                (self.working[k].turns, self.working[k].gain) = (turns, about(&signal.gain));
            }
            if let Some((to, from)) = round.ends {
                let feeding = &stretch.feedings[to];
                let fed = [about(&feeding.at_once), about(&feeding.lagged)];
                self.go_round(round.links, (to, from), &fed, self.unit / stretch.lag);
            } else {
                for link in round.links.of(&self.links) {
                    let working = &mut self.working[link.operator];
                    working.start(working.turns[0]);
                    for n in 1..=ORDER {
                        working.ready(n);
                        working.go_on(n, working.turns[n]);
                    }
                }
            }
        }
    }

    /// The terms of a loop's operators and of what it feeds back, by what it feeds back at once and
    /// late, the lag's rate in units of time. What it feeds back of its own output at once takes
    /// that output's n-th term, which the loop's slope at the instant gives.
    fn go_round(&mut self, links: Run, (to, from): (usize, usize), [at_once, late]: &[Local; 2], rate: f64) {
        let mut turn = Turn {
            working: &mut self.working,
            links: links.of(&self.links),
            heard: &self.heard,
            to,
            from,
        };
        let (returned, first) = (&mut self.returned[to], at_once.terms[0]);
        returned[0] = self.lagged[to];
        let slope = turn.solve(first, (late.terms[0], returned[0]), self.given[to]);
        returned[1] = (turn.working[from].output[0] - returned[0]) * rate;
        for n in 1..=ORDER {
            let output = &turn.working[from].output;
            let beside = late.beside(n, |j| returned[j]) + at_once.beside(n, |j| output[j]);
            let back = (late.terms[0], returned[n]);
            // Without its own n-th term first, and then with what that makes.
            let mut given = turn.pass(n, beside, back, |working, turns| {
                working.ready(n);
                working.go_on(n, turns);
            });
            if first != 0.0 {
                given /= 1.0 - slope * first;
                let beside = first.mul_add(given, beside);
                turn.pass(n, beside, back, |working, turns| working.go_on(n, turns));
            }
            if n < ORDER {
                returned[n + 1] = (given - returned[n]) * (INVERSES[n + 1] * rate);
            }
        }
    }

    /// A flowing operator's output at a rule's nodes of a panel that starts at a place in the
    /// stretch and is so long, all of it within the steps kept.
    pub(super) fn at_nodes<const N: usize>(
        &self,
        Rule { nodes, rests, .. }: &Rule<N>,
        k: usize,
        (start, length): (f64, f64),
        out: &mut Values,
    ) {
        let mut from = 0;
        for (step, kept) in self.steps.iter().zip(self.of(k)) {
            // Each node from the step's start, so that it rounds as the step is long.
            let before = start - step.start;
            let within = |node: &f64| length.mul_add(*node, start) <= step.end;
            let to = from + nodes[from..].partition_point(within);
            // Four nodes side by side, of which the step takes its own.
            for first in (from - from % 4..to).step_by(4) {
                let places: [f64; 4] = core::array::from_fn(|i| {
                    length.mul_add(nodes[first + i], length.mul_add(rests[first + i], before)) / self.unit
                });
                let mut values = [0.0_f64; 4];
                for term in kept.terms.iter().rev() {
                    for (value, place) in values.iter_mut().zip(&places) {
                        *value = value.mul_add(*place, *term);
                    }
                }
                for (i, value) in values.iter().enumerate() {
                    if (from..to).contains(&(first + i)) {
                        out[first + i] = *value;
                    }
                }
            }
            from = to;
        }
        out[from..].fill(0.0);
    }

    /// What each step keeps of an operator.
    fn of(&self, k: usize) -> impl Iterator<Item = &Kept> {
        let count = self.working.len().max(1);
        self.kept[self.gone * count..].iter().skip(k).step_by(count)
    }

    /// How large the imaginary part of a flowing operator's output, and its size, are above a
    /// part of the stretch, at heights that `height` gives for places in it and that are the
    /// largest in its middle.
    pub(super) fn above(&self, k: usize, (from, to): (f64, f64), height: impl Fn(f64) -> f64) -> (f64, f64) {
        let middle = f64::midpoint(from, to);
        let (mut imaginary, mut size) = (0.0_f64, 0.0_f64);
        for (step, kept) in self.steps.iter().zip(self.of(k)) {
            let (start, end) = (step.start.at_least(from), step.end.at_most(to));
            if start > end {
                continue;
            }
            let halves = height(middle.clamp(start, end)) * step.halves;
            if halves > WHOLE[HEIGHTS] {
                return (f64::INFINITY, f64::INFINITY);
            }
            let (across, whole) = kept.above(halves);
            (imaginary, size) = (imaginary.at_least(across), size.at_least(whole));
        }
        (imaginary, size)
    }
}

/// Σ aₙxⁿ.
fn horner(terms: &Terms, x: f64) -> f64 {
    terms.iter().rev().fold(0.0, |sum, term| sum.mul_add(x, *term))
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use keptone_math::panel::{COUNT, OF_32};
    use keptone_math::series::{ORDER, Series};
    use keptone_math::{MinMax, cos2pi, sin2pi};
    use keptone_model::graph::{Edge, Graph, Kind};

    use super::super::super::components;
    use super::super::panels::{Feeding, Signal, Turns};
    use super::{Flow, HEIGHTS, Kept, LARGEST, Local, Plan, Stretch, Terms, WHOLE, Working, folded, horner};
    use crate::compile::FeedbackEdge;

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
            let a: Terms = core::array::from_fn(|_| random.number());
            let b: [[f64; 2]; ORDER + 1] = core::array::from_fn(|_| [random.number(), random.number()]);
            let given = folded(&a, &b, n);
            for l in 0..2 {
                let products = (1..n).map(|j| a[j] * b[n - j][l]);
                let (sum, sizes) = products.fold((0.0, 0.0), |(sum, sizes), x: f64| (sum + x, sizes + x.abs()));
                assert!(
                    (given[l] - sum).abs() <= 2.0 * WHOLE[n] * U * sizes,
                    "{n}: {} for {sum}",
                    given[l]
                );
            }
        }
    }

    /// An operator whose phase and gain move, about an instant: its frequency in turns a unit of
    /// time, how much that grows in one, and its gain's rate in octaves.
    fn operator(start: f64, (speed, bend): (f64, f64), rate: f64) -> Working {
        let mut working = Working::NONE;
        // The gain over two units of time about the instant.
        working.gain = Local::about(&Series::power(1.0, rate), 0.0, 1.0);
        working.turns[..3].copy_from_slice(&[start, speed, 0.5 * bend]);
        working.start(start);
        for n in 1..=ORDER {
            working.ready(n);
            working.go_on(n, working.turns[n]);
        }
        working
    }

    #[test]
    fn an_operator_s_terms_are_those_of_its_wave() {
        for (n, &(start, speed, bend, rate)) in [
            (0.1, 0.2, 0.0, 0.0),
            (0.3, 0.25, 0.05, 0.0),
            (0.7, -0.2, 0.03, -0.4),
            (0.95, 0.0, 0.05, 0.8),
            (0.5, 0.01, 0.0, -1.5),
        ]
        .iter()
        .enumerate()
        {
            let working = operator(start, (speed, bend), rate);
            // What follows the 24th term is less than 2⁻⁵⁸ there.
            for place in [-1.0, -0.7, -0.1, 0.0, 0.3, 0.8, 1.0] {
                let turns = 0.5f64.mul_add(bend * place * place, speed.mul_add(place, start));
                let exact = keptone_math::exp2(rate * place) * sin2pi(turns);
                let given = horner(&working.output, place);
                assert!((given - exact).abs() <= 32.0 * U, "{n} at {place}: {given} for {exact}");
            }
        }
    }

    /// The value of terms at a point off the real line.
    fn complex(terms: &Terms, (x, y): (f64, f64)) -> (f64, f64) {
        terms.iter().rev().fold((0.0, 0.0), |(re, im): (f64, f64), term| {
            (re.mul_add(x, (-im).mul_add(y, *term)), re.mul_add(y, im * x))
        })
    }

    #[test]
    fn a_step_tells_how_large_its_outputs_are_off_the_real_line() {
        // Waves of 1.9 radians a step and slower ones, whose steps would go further than what is
        // left of their stretch.
        let (mut imaginary, mut size) = ([f64::INFINITY, 0.0_f64], [f64::INFINITY, 0.0_f64]);
        for (speed, rate) in [(0.3, 0.0), (0.3, 0.5), (0.3, -0.5), (0.27, 1.0), (0.15, 0.0)] {
            for step in 0..32 {
                let start = f64::from(step) / 32.0;
                let terms = operator(start, (speed, 0.0), rate).output;
                for reached in [1.0, 0.4] {
                    let kept = Kept::new(&terms, reached, 1.0);
                    for tenths in 1..=10 * HEIGHTS {
                        let height = f64::from(u32::try_from(tenths).expect("a few")) / 10.0;
                        let (across, whole) = kept.above(height);
                        let places = (0..=20).map(|k| complex(&terms, (reached * f64::from(k) / 20.0, 0.5 * height)));
                        let most = places.fold((0.0, 0.0), |(across, whole): (f64, f64), (re, im)| {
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
        // 1 + z² is 0 at i, below which it is 1; and sizes beyond binary64 are the largest.
        let mut terms = [0.0; ORDER + 1];
        (terms[0], terms[2]) = (1.0, 1.0);
        assert!(Kept::new(&terms, 0.0, 2.0).above(1.0).1 >= 1.0);
        assert_eq!(Kept::new(&[1e300; ORDER + 1], 1.0, 1e9).above(3.0), (LARGEST, LARGEST));
        println!("of the largest imaginary parts {imaginary:.3?}, of the largest sizes {size:.3?}");
        assert!(imaginary[0] >= 1.0 && size[0] >= 1.0, "{imaginary:?}, {size:?}");
        assert!(imaginary[1] <= 2.0 && size[1] <= 2.0, "{imaginary:?}, {size:?}");
    }

    /// The plan of one operator that feeds back to itself.
    fn looped() -> Plan {
        let edge = Edge {
            from: 0,
            to: 0,
            kind: Kind::Feedback,
        };
        let graph = Graph::new(1, [edge], [0]).expect("a graph");
        let feedback = [FeedbackEdge {
            from: 0,
            to: 0,
            kappa: 1.0,
        }];
        Plan::new(&graph, &components(&graph), &feedback)
    }

    /// A flow of one operator, which feeds nothing back, over a stretch of 16 samples: what it
    /// gives at the nodes of panels, and how large it says that this is above them, against the
    /// wave itself, sin 2πz(t) with z(x + iy) = 0.1 + fx + ify.
    #[test]
    fn a_flow_s_steps_hold_a_wave_and_bound_it_above_a_panel() {
        let plan = looped();
        for speed in [0.3, 0.07, 3.0] {
            let signals = [Signal {
                turns: Turns {
                    start: (0.1, 0.0),
                    speed: (speed, 0.0),
                    bend: Series::ZERO,
                },
                gain: Series::still(1.0),
            }];
            let stretch = Stretch {
                half: 8.0,
                signals: &signals,
                feedings: &[Feeding::NONE],
                lag: 1.5,
            };
            let mut flow = Flow::new(1).expect("room");
            flow.begin((&plan, &[true]), &stretch, [&[0.0], &[0.0]]);
            let (mut from, mut least) = (0.0, f64::INFINITY);
            while from < 16.0 {
                let to = 5.3f64.mul_add(1.0 / speed, from).at_most(16.0);
                while flow.reached().is_none_or(|reached| reached < to) {
                    assert!(flow.step(&stretch) > 0.0);
                }
                let length = to - from;
                let mut values = [f64::NAN; COUNT];
                flow.at_nodes(&OF_32, 0, (from, length), &mut values);
                for (value, node) in values.iter().zip(OF_32.nodes) {
                    let exact = sin2pi(speed.mul_add(length.mul_add(node, from), 0.1));
                    assert!(
                        (value - exact).abs() <= 64.0 * U * (1.0 + 16.0 * speed),
                        "{value} for {exact}"
                    );
                }
                // An arc above the panel, highest above its middle.
                for most in [0.02, 0.3, 0.9] {
                    let arc = |x: f64| {
                        let off = 1.6 * (x - from) / length - 0.8;
                        (most / speed) * off.mul_add(-off, 1.0).sqrt()
                    };
                    let (across, whole) = flow.above(0, (from, to), arc);
                    let sizes = (0..=200).map(|k| {
                        let x = length.mul_add(f64::from(k) / 200.0, from);
                        let (turns, up) = (speed.mul_add(x, 0.1), TAU * speed * arc(x));
                        let shrunk = keptone_math::exp2(-up * core::f64::consts::LOG2_E);
                        let (wave, risen) = (sin2pi(turns), 0.5 * (1.0 / shrunk - shrunk));
                        ((cos2pi(turns) * risen).abs(), wave.mul_add(wave, risen * risen).sqrt())
                    });
                    let (im, size) = sizes.fold((0.0, 0.0), |(im, size): (f64, f64), (a, b)| {
                        (im.at_least(a), size.at_least(b))
                    });
                    assert!(
                        across >= im && whole >= size,
                        "{speed}, {most}: {across} for {im}, {whole} for {size}"
                    );
                    least = least.at_most(im / across);
                }
                flow.forget(to);
                from = to;
            }
            println!("{speed} turns a sample: the largest imaginary part at least {least:.3} of its bound");
            assert!(least > 0.4, "{speed}: {least}");
        }
    }

    /// A flow of a loop of one operator that lags, in a time drawn out so many times: what comes
    /// back late at the end of its steps, and how many of these there are.
    fn drawn_out(times: f64) -> (f64, usize) {
        let plan = looped();
        let signals = [Signal {
            turns: Turns {
                start: (0.1, 0.0),
                speed: (0.2 / times, 0.0),
                bend: Series::ZERO,
            },
            gain: Series::still(1.0),
        }];
        let stretch = Stretch {
            half: 2.0 * times,
            signals: &signals,
            feedings: &[Feeding {
                at_once: Series::ZERO,
                lagged: Series::still(0.4),
            }],
            lag: 0.75 * times,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[0.3], &[0.0]]);
        while flow.reached().is_none_or(|reached| reached < 4.0 * times) {
            assert!(flow.step(&stretch) > 0.0);
        }
        (flow.ends(0, 0).0, flow.steps.len())
    }

    /// A lag of some 10⁻¹⁸ samples, whose loop's terms would leave binary64 if they were taken a
    /// sample each.
    #[test]
    fn a_flow_goes_by_the_time_of_its_lag() {
        let ((given, steps), (expected, others)) = (drawn_out(f64::EPSILON / 256.0), drawn_out(1.0));
        assert!((given - expected).abs() <= 64.0 * U, "{given} for {expected}");
        assert_eq!(steps, others);
    }
}
