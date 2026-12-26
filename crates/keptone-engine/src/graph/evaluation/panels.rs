// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A graph over a stretch of time in which no law changes its form (docs/MATH.md §8.2, §11):
//! its operators' phases and gains as functions of the time, the panels into which the stretch
//! is cut, as long as a bound of what their rule leaves out allows, and the carriers' sum at the
//! nodes of each.
//!
//! The bound follows from how large the sum can be off the real line. On an ellipse about a
//! panel an operator's phase goes no further from the real line than its speed there allows and
//! than what it hears does, d radians in all, and its output is no larger than its gain times
//! cosh d; so from the modulators on to the carriers, whatever the phases are.

use core::f64::consts::{LN_2, LOG2_E, PI, TAU};

use keptone_math::eft::{two_product, two_sum};
use keptone_math::panel::{self, COUNT, Ellipse, Values};
use keptone_math::room::filled;
use keptone_math::series::Series;
use keptone_math::{MinMax, exp2, exp2m1, kepler, lanes, log2, sin_cos2pi};

use super::flow::Flow;
use super::{Loop, Plan, Stage};
use crate::binary64::{count_f64, finite, floor_count};
use crate::feedback::{self, Fed};
use crate::time::Quantum;

/// x − round(x), exactly.
#[inline]
fn reduced(turns: f64) -> f64 {
    turns - turns.round_ties_even()
}

/// An operator's phase over a stretch, in turns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turns {
    /// At the stretch's start, modulo 1, as the sum of two binary64.
    pub start: (f64, f64),
    /// A sample's advance at a still pitch, as the sum of two.
    pub speed: (f64, f64),
    /// What a moving pitch adds to start + speed·x, in s from −1 at the stretch's start to 1 at
    /// its end; 0 at the start.
    pub bend: Series,
}

impl Turns {
    /// start + speed·x at a place x in samples from the stretch's start, modulo 1 but for the
    /// bend.
    pub(super) fn along(&self, x: f64) -> f64 {
        let (first, rest) = self.placed(x);
        first + rest
    }

    /// The same as two binary64, the first no further from 0 than half a turn.
    fn placed(&self, x: f64) -> (f64, f64) {
        let (high, low) = two_product(self.speed.0, x);
        let (sum, error) = two_sum(self.start.0, reduced(high));
        (reduced(sum), error + self.speed.1.mul_add(x, low) + self.start.1)
    }

    /// The phase at the stretch's end, so many samples from its start, as two binary64.
    #[must_use]
    pub fn end(&self, length: f64) -> (f64, f64) {
        let (first, rest) = self.placed(length);
        let (high, low) = two_sum(first, self.bend.at(1.0));
        let (high, low) = two_sum(reduced(high), low + rest);
        (reduced(high), low)
    }

    /// The phase at the nodes of a panel that starts at a place and is so long, `s` their places
    /// in the stretch.
    fn at_nodes(&self, (start, length): (f64, f64), s: &Values, out: &mut Values) {
        let (first, rest) = self.placed(start);
        let (step, less) = two_product(self.speed.0, length);
        let less = self.speed.1.mul_add(length, less);
        let nodes = panel::nodes().iter().zip(panel::rests());
        for (turns, (node, left)) in out.iter_mut().zip(nodes) {
            let (high, low) = two_product(step, *node);
            *turns = (first + reduced(high)) + (less.mul_add(*node, step.mul_add(*left, low)) + rest);
        }
        if !self.bend.holds() {
            for (turns, bend) in out.iter_mut().zip(self.bend.at_nodes(s)) {
                *turns += bend;
            }
        }
    }

    /// The turns a sample that it makes at the end of a stretch of half a length.
    #[must_use]
    pub fn speed_at_end(&self, half: f64) -> f64 {
        self.speed.0 + self.bend.slope_at(1.0) / half
    }

    /// The most turns a sample that it makes on a disc of a radius about the stretch's middle, in
    /// units of the stretch's half length.
    fn fastest(&self, radius: f64, half: f64) -> f64 {
        self.speed.0.abs() + self.bend.steepest(radius) / half
    }
}

/// What an operator does over a stretch: its phase and its gain, the latter in s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Signal {
    /// Its phase.
    pub turns: Turns,
    /// Its gain.
    pub gain: Series,
}

/// The turns a sample from which on an operator is out of reach, 2⁴⁶: its phase would move by some
/// thousandths of a turn from one binary64 to the next of a place in a stretch.
const FASTEST: f64 = 70_368_744_177_664.0;

impl Signal {
    /// Whether binary64 holds what it does over a stretch of half a length.
    #[must_use]
    pub fn is_held(&self, half: f64) -> bool {
        self.turns.fastest(1.0, half) <= FASTEST && self.gain.largest(1.0) <= LARGEST
    }

    /// One that gives nothing.
    pub const SILENT: Self = Self {
        turns: Turns {
            start: (0.0, 0.0),
            speed: (0.0, 0.0),
            bend: Series::ZERO,
        },
        gain: Series::ZERO,
    };
}

/// What a loop feeds back over a stretch (MATH §9.5): the turns that a unit of its output adds
/// at once, κ(1 − w), and those that a unit of its lagged output does, κw, in s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feeding {
    /// κ(1 − w).
    pub at_once: Series,
    /// κw.
    pub lagged: Series,
}

impl Feeding {
    /// Whether binary64 holds it over a stretch.
    #[must_use]
    pub fn is_held(&self) -> bool {
        self.at_once.largest(1.0) + self.lagged.largest(1.0) <= LARGEST
    }

    /// Nothing.
    pub const NONE: Self = Self {
        at_once: Series::ZERO,
        lagged: Series::ZERO,
    };

    /// Whether some of it lags.
    #[must_use]
    pub fn lags(&self) -> bool {
        !(self.lagged.holds() && self.lagged.middle() == 0.0)
    }
}

/// A stretch of time in which no law of a graph changes its form.
#[derive(Debug, Clone, Copy)]
pub struct Stretch<'a> {
    /// Half of its length in samples.
    pub half: f64,
    /// What each operator does.
    pub signals: &'a [Signal],
    /// What each loop feeds back, by the operator that it enters.
    pub feedings: &'a [Feeding],
    /// The lag of what a loop feeds back late, in samples.
    pub lag: f64,
}

/// The ratios of the ellipses on which a panel's bound is taken, the least of them all.
const RATIOS: [f64; 11] = [1.9, 2.2, 2.6, 3.2, 4.0, 5.2, 7.0, 10.0, 15.0, 24.0, 40.0];

/// The ellipses.
const ELLIPSES: [Ellipse; RATIOS.len()] = {
    let mut ellipses = [Ellipse::new(2.0); RATIOS.len()];
    let mut k = 0;
    while k < RATIOS.len() {
        ellipses[k] = Ellipse::new(RATIOS[k]);
        k += 1;
    }
    ellipses
};

/// The ellipse whose ratio lies the nearest to one, by their quotient.
fn nearest(ratio: f64) -> usize {
    let past = |pair: &[f64]| ratio * ratio > pair[0] * pair[1];
    RATIOS.windows(2).take_while(|pair| past(pair)).count()
}

/// What the rule may leave out of an output's integral over all of a voice's panels, of the sum
/// of its carriers' largest gains: 2⁻⁵⁰.
const GOAL: f64 = f64::from_bits((1023 - 50) << 52);

/// The radians off the real line from which on nothing is bounded.
const FAR: f64 = 300.0;

/// The size at which an output at a node is held, 2¹⁰⁰⁰, so that what sums of them come to stays
/// within binary64 (MATH §0.5).
const LARGEST: f64 = f64::from_bits((1023 + 1000) << 52);

/// The most panels of one length that a stretch is cut into, 2⁵³, as long as whole numbers go on
/// by 1.
const MOST: f64 = 9_007_199_254_740_992.0;

/// What a voice's loops keep from one stretch to the next (MATH §9.5), by the operator that each
/// one's feedback edge enters.
#[derive(Debug, Clone)]
pub struct Loops {
    /// What it feeds back late there, its output wherever nothing of it lags.
    lagged: Vec<f64>,
    /// Its output there.
    given: Vec<f64>,
    /// Whether the two are known: they are not worked out where its κ is 0.
    known: Vec<bool>,
}

impl Loops {
    /// Those of so many operators, each at rest at 0, none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            lagged: filled(operators, 0.0)?,
            given: filled(operators, 0.0)?,
            known: filled(operators, true)?,
        })
    }

    /// Has a loop keep what it feeds back late and its output.
    fn keep(&mut self, operator: usize, lagged: f64, given: f64) {
        (self.lagged[operator], self.given[operator]) = (held(lagged), held(given));
        self.known[operator] = true;
    }

    /// Takes the loop that enters an operator back to rest, as a new voice's.
    pub fn renew(&mut self, operator: usize) {
        self.keep(operator, 0.0, 0.0);
    }

    /// Takes every one back to rest.
    pub fn reset(&mut self) {
        self.lagged.fill(0.0);
        self.given.fill(0.0);
        self.known.fill(true);
    }

    /// Has the loop that enters an operator feed back so much late from here on.
    pub fn set(&mut self, operator: usize, lagged: f64) {
        self.keep(operator, lagged, 0.0);
    }

    /// The output of the loop that enters an operator, none where its κ was 0.
    #[must_use]
    pub fn given(&self, operator: usize) -> Option<f64> {
        self.known[operator].then(|| self.given[operator])
    }

    /// What the loop that enters an operator feeds back late, none where its κ was 0.
    #[must_use]
    pub fn lagged(&self, operator: usize) -> Option<f64> {
        self.known[operator].then(|| self.lagged[operator])
    }
}

/// What a voice's last stretch says of its next: where the search for its panels starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hint {
    /// The panels a sample that the bound of its last ones asked for.
    density: f64,
    /// The ratio of the ellipse that told the most of the last panel for which others were asked,
    /// times its length in samples: that of a shorter one is as much larger.
    spread: f64,
    /// Which of that one's neighbours is asked first, the one above it or the one below.
    up: bool,
    /// How long a stretch is tried at first, in samples.
    pub(crate) length: f64,
}

impl Hint {
    /// That of a voice that has had no stretch.
    pub const NONE: Self = Self {
        density: 0.0,
        spread: 83.2,
        up: false,
        length: f64::INFINITY,
    };
}

/// Room for a graph's evaluation at the nodes of its panels.
#[derive(Debug, Clone)]
pub struct Nodes {
    /// Each operator's outputs.
    outputs: Vec<Values>,
    /// How large its output's imaginary part may be off the real line.
    imaginary: Vec<f64>,
    /// Whether the flow of the lagging loops gives it.
    flowing: Vec<bool>,
    /// That flow.
    flow: Flow,
    /// Half the length of the output's kernel in samples.
    half: f64,
    /// What the panels far from an output's instant come to in its integral, together.
    far: f64,
}

impl Nodes {
    /// Room for so many operators before a kernel so many samples long on either side
    /// (`keptone_math::kernel`), none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize, half: f64) -> Option<Self> {
        Some(Self {
            outputs: filled(operators, [0.0; COUNT])?,
            imaginary: filled(operators, 0.0)?,
            flowing: filled(operators, false)?,
            flow: Flow::new(operators)?,
            half,
            far: 2.0 / PI * (1.0 + LN_2 * log2(PI * half)),
        })
    }
}

/// A number held at [`LARGEST`], and 0 for none.
#[inline]
fn held(value: f64) -> f64 {
    let held = value.clamp(-LARGEST, LARGEST);
    if held.is_nan() { 0.0 } else { held }
}

/// sinh and cosh of radians from 0 on.
fn hyperbolic(radians: f64) -> (f64, f64) {
    let grown = exp2m1(radians * LOG2_E);
    let shrunk = -grown / (1.0 + grown);
    (0.5 * (grown - shrunk), 0.5f64.mul_add(grown + shrunk, 1.0))
}

/// A loop of a graph as a voice's laws take it: the operator that its feedback edge enters, its
/// operators, and its κ.
#[derive(Debug, Clone, Copy)]
pub struct Edge<'a> {
    /// The operator that the edge enters.
    pub to: usize,
    /// The loop's operators.
    pub order: &'a [usize],
    /// Its κ.
    pub kappa: f64,
}

impl Plan {
    /// Its loops that one feedback edge closes, in their order.
    pub fn loops(&self) -> impl Iterator<Item = Edge<'_>> {
        self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage) => Some(Edge {
                to: stage.to,
                order: self.order(stage),
                kappa: stage.kappa,
            }),
            Stage::Operator(_) | Stage::Silent(_) => None,
        })
    }

    /// Marks the operators whose outputs the flow of the lagging loops gives: those on a loop
    /// that lags, and those that one hears, however far off. Whether there are any.
    pub(super) fn flows(&self, feedings: &[Feeding], flowing: &mut [bool]) -> bool {
        flowing.fill(false);
        let mut any = false;
        for stage in self.stages.iter().rev() {
            match stage {
                Stage::Operator(k) => {
                    if flowing[*k] {
                        for from in self.modulators(*k) {
                            flowing[from] = true;
                        }
                    }
                }
                Stage::Feedback(stage) => {
                    let order = self.order(stage);
                    if feedings[stage.to].lags() || order.iter().any(|k| flowing[*k]) {
                        any = true;
                        for &k in order {
                            flowing[k] = true;
                        }
                        for &k in order {
                            for from in self.modulators(k) {
                                flowing[from] = true;
                            }
                        }
                    }
                }
                Stage::Silent(_) => {}
            }
        }
        any
    }

    /// How large what the rule leaves out of an output may be where a voice's panels are all as
    /// one of a stretch, of the sum of its carriers' largest gains, by an ellipse about the
    /// panel. The panel starts at a place in the stretch and is so long; `flow` gives the
    /// operators that it holds. Not finite where the ellipse tells nothing.
    ///
    /// The rule errs by ε times the integrand's size on the ellipse (`keptone_math::panel`), a
    /// samples wide on either side of its middle and b high; the integrand is the output's
    /// kernel h times the sum. |h(z)| ≤ cosh(πb)·e^(18(b/ℓ)²)·min(1, 1/(π|z|)), ℓ half its
    /// length, its window I₀(36√(1 − (z/ℓ)²))/I₀(36) being the largest above its middle. So
    /// panels of a length L that lie side by side give an output 2a + L from those whose
    /// ellipse holds its instant and (2/π)(1 + ln πℓ) from the others, all times ε, the kernel's
    /// growth and the sum's.
    fn left_out(
        &self,
        stretch: &Stretch<'_>,
        (start, length): (f64, f64),
        ellipse: &Ellipse,
        flow: Option<(&Flow, &[bool])>,
        (imaginary, half, far): (&mut [f64], f64, f64),
    ) -> f64 {
        let middle = 0.5f64.mul_add(length, start);
        let (height, reach) = (length * ellipse.height, length * ellipse.half_width);
        let radius = ((middle - stretch.half).abs() + reach) / stretch.half;
        let above_the_kernel = height / half;
        let radians = PI * height + 18.0 * above_the_kernel * above_the_kernel;
        if radians > FAR {
            return f64::INFINITY;
        }
        let kernel = hyperbolic(radians).1 * (2.0f64.mul_add(reach, length) + far);
        // How high the ellipse is above a place of the panel.
        let above = |place: f64| {
            let off = (place - middle) / reach;
            height * off.mul_add(-off, 1.0).at_least(0.0).sqrt()
        };
        let panel = (start, start + length);
        kernel * ellipse.integral * self.grown(stretch, panel, (height, radius), flow, imaginary, &above)
    }

    /// What the rule leaves out of an output over a panel of a stretch and those like it, as
    /// [`Plan::left_out`] has it by the ellipse that tells the most, over what it may: the panel
    /// is short enough where that is 1 or less. The search goes from the last one's ellipse, its
    /// ratio as much larger as this panel is shorter, to the neighbour that tells more while one
    /// does, the bound having one least in the ratio. Where
    /// the panel does already it asks one neighbour alone, the one and the other in turns, and
    /// none where that says enough and no more is asked for.
    fn excess(
        &self,
        stretch: &Stretch<'_>,
        panel: (f64, f64),
        (flowing, enough): (bool, bool),
        nodes: &mut Nodes,
        hint: &mut Hint,
    ) -> f64 {
        let Nodes {
            imaginary,
            flowing: which,
            flow,
            half,
            far,
            ..
        } = nodes;
        let flow = flowing.then_some((&*flow, which.as_slice()));
        let mut by = |place: usize| self.left_out(stretch, panel, &ELLIPSES[place], flow, (imaginary, *half, *far));
        let mut ellipse = nearest(hint.spread / panel.1);
        let mut least = by(ellipse);
        if enough && least <= GOAL {
            return least / GOAL;
        }
        // Where an ellipse tells nothing, a lower one may.
        let first = hint.up && least.is_finite();
        hint.up = !hint.up;
        for up in [first, !first] {
            let mut found = false;
            loop {
                let next = if up { ellipse + 1 } else { ellipse.wrapping_sub(1) };
                if next >= ELLIPSES.len() {
                    break;
                }
                let bound = by(next);
                if bound < least || (!least.is_finite() && !up) {
                    (least, ellipse, found) = (bound.at_most(least), next, true);
                } else {
                    break;
                }
            }
            if found || least <= GOAL {
                break;
            }
        }
        hint.spread = RATIOS[ellipse] * panel.1;
        least / GOAL
    }

    /// How many times the sum of the carriers' largest gains the carriers' sum may be at a height
    /// above a panel, on a disc of a radius about the stretch's middle.
    fn grown(
        &self,
        stretch: &Stretch<'_>,
        panel: (f64, f64),
        (height, radius): (f64, f64),
        flow: Option<(&Flow, &[bool])>,
        bound: &mut [f64],
        above: &impl Fn(f64) -> f64,
    ) -> f64 {
        let (mut sum, mut gains) = (0.0, 0.0);
        for stage in &self.stages {
            let (order, own): (&[usize], _) = match stage {
                Stage::Operator(k) => (core::slice::from_ref(k), None),
                Stage::Feedback(stage) => (self.order(stage), Some(stage)),
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        bound[k] = 0.0;
                    }
                    continue;
                }
            };
            if let Some((flow, flowing)) = flow
                && flowing[order[0]]
            {
                for &k in order.iter().filter(|k| flow.is_taken(**k)) {
                    let (imaginary, size) = flow.above(k, panel, above);
                    bound[k] = imaginary;
                    if self.carriers.contains(&k) {
                        sum += size;
                        gains += stretch.signals[k].gain.largest(1.0);
                    }
                }
                continue;
            }
            // How far off the real line its phase goes by itself and by what it hears of others.
            let given = |bound: &[f64], k: usize, fed: f64| {
                let signal = &stretch.signals[k];
                let gain = signal.gain.largest(radius);
                if gain == 0.0 {
                    return (0.0, 0.0);
                }
                let own = height * signal.turns.fastest(radius, stretch.half);
                let heard = self.modulators(k).fold(own, |sum, from| sum + bound[from]);
                let radians = TAU * heard + fed;
                if radians > FAR {
                    return (f64::INFINITY, f64::INFINITY);
                }
                let turning = height * signal.gain.steepest(radius) / stretch.half;
                let (sinh, cosh) = hyperbolic(radians);
                (gain.mul_add(sinh, turning * cosh), gain * cosh)
            };
            let mut sizes = 0.0;
            let mut pass = |bound: &mut [f64], fed: f64| {
                sizes = 0.0;
                for &k in order {
                    let fed = if own.is_some_and(|stage| stage.to == k) {
                        TAU * fed
                    } else {
                        0.0
                    };
                    let (imaginary, size) = given(bound, k, fed);
                    bound[k] = imaginary;
                    if self.carriers.contains(&k) {
                        sizes += size;
                    }
                }
            };
            match own {
                None => pass(bound, 0.0),
                Some(stage) => {
                    // What its output's imaginary part makes of itself, F(x) ≥ x at first, is
                    // convex in it, so that the least x that holds itself, F(x) ≤ x, lies where
                    // the secants through what has been tried lead, from below, and a little on.
                    let share = stretch.feedings[stage.to].at_once.largest(radius);
                    pass(bound, 0.0);
                    let (mut held, mut made, mut slope) = (0.0, bound[stage.from], 0.0);
                    let mut holds = share == 0.0 || made == 0.0;
                    for _ in 0..40 {
                        if holds {
                            break;
                        }
                        let next = 1.01_f64.mul_add((made - held) / (1.0 - slope), held);
                        pass(bound, share * next);
                        let value = bound[stage.from];
                        slope = (value - made) / (next - held);
                        if !(slope < 1.0 && value.is_finite()) {
                            break;
                        }
                        holds = value <= next;
                        (held, made) = (next, value);
                    }
                    if !holds {
                        return f64::INFINITY;
                    }
                }
            }
            sum += sizes;
            for &k in order {
                if self.carriers.contains(&k) {
                    gains += stretch.signals[k].gain.largest(1.0);
                }
            }
        }
        if gains > 0.0 { sum / gains } else { 0.0 }
    }

    /// Runs the graph over a stretch that starts at a place in its [`Quantum`] and ends at
    /// another, from what its loops keep to what they keep at its end: `take` is given each
    /// panel, its start in the quantum and its length, and the carriers' sum at its nodes times
    /// the loudness. Of the panels that may still be taken so many are left: a stretch that asks
    /// for more is silent, and none are left then.
    pub fn over(
        &self,
        stretch: &Stretch<'_>,
        (place, loudness): (f64, &Series),
        (loops, hint): (&mut Loops, &mut Hint),
        nodes: &mut Nodes,
        left: &mut u64,
        mut take: impl FnMut((f64, f64), &Values),
    ) {
        let whole = 2.0 * stretch.half;
        self.enter(stretch, loops, nodes);
        if self.flows(stretch.feedings, &mut nodes.flowing) {
            self.along(stretch, (place, loudness), (loops, hint), nodes, left, take);
            return;
        }
        let count = self.count(stretch, nodes, hint, *left).unwrap_or(0);
        *left = if count == 0 { 0 } else { *left - count };
        let mut from = 0.0;
        for index in 1..=count {
            let to = if index == count {
                whole
            } else {
                Quantum::nearest(whole * count_f64(index) / count_f64(count))
            };
            let sum = self.at_nodes(stretch, (from, to - from), false, nodes, loudness);
            take((place + from, to - from), &sum);
            from = to;
        }
        self.leave(stretch, loops, nodes, false);
    }

    /// How many panels of one length a stretch asks for in which nothing lags: the fewest whose
    /// bound holds ([`Plan::excess`]), which falls as the 64th power of their length about the
    /// ellipse that tells the most, looked for from as many as the last stretches' bounds ask for;
    /// none where that is more than are left, once as many as those do not do.
    fn count(&self, stretch: &Stretch<'_>, nodes: &mut Nodes, hint: &mut Hint, left: u64) -> Option<u64> {
        let (whole, most) = (2.0 * stretch.half, count_f64(left).at_most(MOST));
        let mut count = (hint.density * whole).ceil().at_least(1.0).at_most(most);
        // The most that did not do, and the fewest that did.
        let (mut below, mut enough) = (0.0, f64::INFINITY);
        while below < most {
            // No fewer than one are asked for, so that one that does needs no better a bound.
            let single = (false, count <= 1.0);
            let excess = self.excess(stretch, (0.0, whole / count), single, nodes, hint);
            let asked = count * exp2(log2(excess.clamp(1e-300, 1e19)) / 64.0);
            if excess <= 1.0 {
                enough = count;
                count = asked.ceil().at_least(below + 1.0);
                // One cut short by a law's corner says less than one before it whose panels did.
                let density = asked / whole;
                hint.density = if below > 0.0 {
                    density
                } else {
                    density.at_most(hint.density)
                };
            } else {
                below = count;
                count = asked.ceil().at_least(count + 1.0).at_most(most);
            }
            if count >= enough {
                return Some(floor_count(enough));
            }
        }
        None
    }

    /// Runs the graph over a stretch in which a loop lags ([`Plan::over`]): panel after panel,
    /// each as long as its bound allows, the loops' steps taken as far as it goes, each of which
    /// counts as a panel does.
    fn along(
        &self,
        stretch: &Stretch<'_>,
        (place, loudness): (f64, &Series),
        (loops, hint): (&mut Loops, &mut Hint),
        nodes: &mut Nodes,
        left: &mut u64,
        mut take: impl FnMut((f64, f64), &Values),
    ) {
        let whole = 2.0 * stretch.half;
        let Nodes { flow, flowing, .. } = nodes;
        flow.begin((self, flowing), stretch, [&loops.lagged, &loops.given]);
        let mut from = 0.0;
        while from < whole {
            if *left == 0 {
                break;
            }
            *left -= 1;
            // So long that the rest takes panels as long.
            let rest = whole - from;
            let mut length = rest / (rest * hint.density).ceil().at_least(1.0);
            let excess = loop {
                let mut spent = false;
                while !spent && nodes.flow.reached().is_none_or(|reached| reached < from + length) {
                    if nodes.flow.is_full() {
                        length = nodes.flow.reached().unwrap_or(from) - from;
                        break;
                    }
                    spent = *left == 0;
                    if !spent {
                        *left -= 1;
                        // None was taken, or even sixteen times as long they would take more than
                        // are left.
                        let step = nodes.flow.step(stretch);
                        let rest = whole - nodes.flow.reached().unwrap_or(0.0);
                        spent = 16.0 * step * count_f64(*left) < rest;
                    }
                }
                if spent {
                    break f64::NAN;
                }
                let excess = self.excess(stretch, (from, length), (true, false), nodes, hint);
                if excess <= 1.0 || length <= Quantum::GRAIN {
                    break excess;
                }
                length *= exp2(-log2(excess.at_most(1e19)) / 64.0) * 0.98;
            };
            if excess.is_nan() || excess > 1.0 {
                // No panel is short enough, or nothing is left for the loop's steps.
                *left = 0;
                hint.density = 0.0;
                break;
            }
            let to = Quantum::nearest(from + length)
                .at_least(from + Quantum::GRAIN)
                .at_most(whole);
            let sum = self.at_nodes(stretch, (from, to - from), true, nodes, loudness);
            take((place + from, to - from), &sum);
            // The next may be as much longer as this one's bound leaves room for, twice at most.
            hint.density = 1.0 / (length * (exp2(-log2(excess.clamp(1e-19, 1.0)) / 64.0) * 0.98));
            nodes.flow.forget(to);
            from = to;
        }
        self.leave(stretch, loops, nodes, true);
    }

    /// What its loops that begin to feed something back at a stretch's start have fed back late up
    /// to there: their outputs, at a κ of 0.
    fn enter(&self, stretch: &Stretch<'_>, loops: &mut Loops, nodes: &mut Nodes) {
        let begins = |stage: &Stage| match stage {
            Stage::Feedback(stage) => stretch.feedings[stage.to] != Feeding::NONE && !loops.known[stage.to],
            Stage::Operator(_) | Stage::Silent(_) => false,
        };
        if self.stages.iter().any(begins) {
            self.at_place(stretch, (0.0, -1.0), nodes, false, |_, stage, _, outputs| {
                let there = (0.0, -1.0, 0);
                let given = self.chained(stretch, stage, there, 0.0, outputs).1;
                if !loops.known[stage.to] {
                    loops.keep(stage.to, given, given);
                }
            });
        }
    }

    /// What its loops keep at a stretch's end; `flows` says whether the flow of the lagging ones
    /// has gone there.
    fn leave(&self, stretch: &Stretch<'_>, loops: &mut Loops, nodes: &mut Nodes, flows: bool) {
        let feeds =
            |stage: &Stage| matches!(stage, Stage::Feedback(stage) if stretch.feedings[stage.to] != Feeding::NONE);
        if !self.stages.iter().any(feeds) {
            for stage in &self.stages {
                if let Stage::Feedback(stage) = stage {
                    loops.known[stage.to] = false;
                }
            }
            return;
        }
        let place = 2.0 * stretch.half;
        self.at_place(stretch, (place, 1.0), nodes, flows, |flow, stage, there, outputs| {
            let feeding = &stretch.feedings[stage.to];
            if let Some(flow) = flow {
                let (lagged, given) = flow.ends(stage.to, stage.from);
                loops.keep(stage.to, if feeding.lags() { lagged } else { given }, given);
                return;
            }
            let start = (loops.given[stage.to], feeding.at_once.at(1.0));
            let given = self.solved(stretch, stage, there, start, outputs);
            loops.keep(stage.to, given, given);
            loops.known[stage.to] = *feeding != Feeding::NONE;
        });
    }

    /// Goes through its operators up to its last loop at a place in a stretch, given in samples and
    /// in s, with `close` for each loop, which is given the flow where that has gone there and gives
    /// the loop its operators' outputs, the first of each one's.
    fn at_place(
        &self,
        stretch: &Stretch<'_>,
        (place, s): (f64, f64),
        nodes: &mut Nodes,
        flows: bool,
        mut close: impl FnMut(Option<&Flow>, &Loop, (f64, f64, usize), &mut [Values]),
    ) {
        let Nodes {
            outputs, flowing, flow, ..
        } = nodes;
        let flowed = |k: usize| (flows && flowing[k]).then_some(&*flow);
        let is_loop = |stage: &Stage| matches!(stage, Stage::Feedback(_));
        let count = self.stages.iter().rposition(is_loop).map_or(0, |last| last + 1);
        for stage in &self.stages[..count] {
            match stage {
                Stage::Operator(k) => {
                    outputs[*k][0] = if let Some(flow) = flowed(*k) {
                        flow.last(*k)
                    } else {
                        let signal = &stretch.signals[*k];
                        let own = signal.turns.along(place) + signal.turns.bend.at(s);
                        let turns = self.modulators(*k).fold(own, |sum, from| sum + outputs[from][0]);
                        finite(signal.gain.at(s) * sin_cos2pi(turns).0)
                    };
                }
                Stage::Feedback(stage) => {
                    let flow = flowed(stage.to);
                    if let Some(flow) = flow {
                        for &k in self.order(stage) {
                            outputs[k][0] = flow.last(k);
                        }
                    }
                    close(flow, stage, (place, s, 0), outputs);
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k][0] = 0.0;
                    }
                }
            }
        }
    }

    /// The carriers' sum at a panel's nodes, the panel starting at a place in a stretch and so
    /// long; `flow` gives the operators that it holds.
    fn at_nodes(
        &self,
        stretch: &Stretch<'_>,
        panel: (f64, f64),
        flowing: bool,
        nodes: &mut Nodes,
        loudness: &Series,
    ) -> Values {
        let Nodes {
            outputs,
            flowing: which,
            flow,
            ..
        } = nodes;
        let flow = flowing.then_some((&*flow, which.as_slice()));
        let (start, length) = panel;
        let first = start / stretch.half - 1.0;
        let s = panel::nodes().map(|node| (length / stretch.half).mul_add(node, first));
        for stage in &self.stages {
            match stage {
                Stage::Operator(k) => {
                    if let Some((flow, flowing)) = flow
                        && flowing[*k]
                    {
                        if flow.is_taken(*k) {
                            flow.at_nodes(*k, panel, &mut outputs[*k]);
                        }
                        continue;
                    }
                    self.chain(stretch, core::slice::from_ref(k), (panel, &s), outputs);
                }
                Stage::Feedback(stage) => {
                    let order = self.order(stage);
                    if let Some((flow, flowing)) = flow
                        && flowing[stage.to]
                    {
                        for &k in order.iter().filter(|k| flow.is_taken(**k)) {
                            flow.at_nodes(k, panel, &mut outputs[k]);
                        }
                    } else if is_nothing(&stretch.feedings[stage.to].at_once) {
                        self.chain(stretch, order, (panel, &s), outputs);
                    } else {
                        self.closed(stretch, stage, (panel, &s), outputs);
                    }
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k] = [0.0; COUNT];
                    }
                }
            }
        }
        let mut sum = [0.0; COUNT];
        for &carrier in &self.carriers {
            for (sum, output) in sum.iter_mut().zip(&outputs[carrier]) {
                *sum += *output;
            }
        }
        scale(&mut sum, loudness, &s);
        sum.map(held)
    }

    /// The outputs of operators that feed nothing back at a panel's nodes, one after another.
    fn chain(&self, stretch: &Stretch<'_>, order: &[usize], (panel, s): ((f64, f64), &Values), outputs: &mut [Values]) {
        let mut turns = [0.0; COUNT];
        for &k in order {
            let signal = &stretch.signals[k];
            if is_nothing(&signal.gain) {
                outputs[k] = [0.0; COUNT];
                continue;
            }
            signal.turns.at_nodes(panel, s, &mut turns);
            self.hear(k, outputs, &mut turns);
            lanes::sin2pi(&mut turns);
            scale(&mut turns, &signal.gain, s);
            outputs[k] = turns;
        }
    }

    /// Adds what an operator's modulators give, but for a feedback edge's, to its phases.
    fn hear(&self, k: usize, outputs: &[Values], turns: &mut Values) {
        for from in self.modulators(k) {
            for (turns, output) in turns.iter_mut().zip(&outputs[from]) {
                *turns += *output;
            }
        }
    }

    /// A loop's outputs at a panel's nodes where nothing that it feeds back lags: its delay-free
    /// solution at each (MATH §9.4, §9.6).
    fn closed(&self, stretch: &Stretch<'_>, stage: &Loop, (panel, s): ((f64, f64), &Values), outputs: &mut [Values]) {
        let order = self.order(stage);
        let mut kappas = [0.0; COUNT];
        kappas.fill(1.0);
        scale(&mut kappas, &stretch.feedings[stage.to].at_once, s);
        if let &[k] = order {
            let signal = &stretch.signals[k];
            let mut turns = [0.0; COUNT];
            signal.turns.at_nodes(panel, s, &mut turns);
            self.hear(k, outputs, &mut turns);
            let gains = signal.gain.at_nodes(s);
            let mut betas = [0.0; COUNT];
            for ((beta, gain), kappa) in betas.iter_mut().zip(&gains).zip(&kappas) {
                *beta = TAU * gain * kappa;
            }
            // Below 0 the operator is solved half a turn away.
            for (turns, beta) in turns.iter_mut().zip(&mut betas) {
                *turns = reduced(*turns + if *beta < 0.0 { 0.5 } else { 0.0 });
            }
            let magnitudes = betas.map(f64::abs);
            lanes::kepler(&mut turns, &magnitudes);
            lanes::sin2pi(&mut turns);
            for ((output, sine), (gain, beta)) in outputs[k].iter_mut().zip(&turns).zip(gains.iter().zip(&betas)) {
                *output = gain * if *beta < 0.0 { -sine } else { *sine };
            }
            return;
        }
        // Each node by itself, from where the one before it was solved.
        let (start, length) = panel;
        let mut found = 0.0;
        for (i, node) in panel::nodes().iter().enumerate() {
            let there = (length.mul_add(*node, start), s[i], i);
            found = self.solved(stretch, stage, there, (found, kappas[i]), outputs);
        }
    }

    /// A loop's output at a place in a stretch, given in samples and in s, of which it feeds back
    /// so many turns a unit at once, its delay-free solution looked for from a start (MATH §9.4,
    /// §9.6); its operators' outputs with it, into the i-th place of theirs, where those of the
    /// operators that it hears are.
    fn solved(
        &self,
        stretch: &Stretch<'_>,
        stage: &Loop,
        there: (f64, f64, usize),
        (start, share): (f64, f64),
        outputs: &mut [Values],
    ) -> f64 {
        if let &[k] = self.order(stage) {
            // As at the nodes of a panel ([`Plan::closed`]).
            let ((place, s, i), signal) = (there, &stretch.signals[k]);
            let own = signal.turns.along(place) + signal.turns.bend.at(s);
            let turns = self.modulators(k).fold(own, |sum, from| sum + outputs[from][i]);
            let gain = signal.gain.at(s);
            let beta = TAU * gain * share;
            let (away, gain) = if beta < 0.0 { (0.5, -gain) } else { (0.0, gain) };
            let solution = kepler::solve(turns + away, beta.abs());
            outputs[k][i] = finite(gain * sin_cos2pi(solution.turns).0);
            return outputs[k][i];
        }
        let bound = stretch.signals[stage.from].gain.at(there.1).abs();
        let solved = feedback::fixed_point(start.clamp(-bound, bound), bound, share, |given| {
            let (turns, value, slope) = self.chained(stretch, stage, there, share * given, outputs);
            Fed {
                turns,
                value,
                slope: finite(slope * share),
            }
        });
        self.chained(stretch, stage, there, share * solved, outputs);
        solved
    }

    /// A loop's operators' outputs at a place with so many turns fed back to it, as
    /// [`Plan::solved`] has them: the phase of the one that it enters, the loop's output, and that
    /// one's slope in the turns.
    fn chained(
        &self,
        stretch: &Stretch<'_>,
        stage: &Loop,
        (place, s, i): (f64, f64, usize),
        fed: f64,
        outputs: &mut [Values],
    ) -> (f64, f64, f64) {
        let (mut entered, mut last) = (0.0, (0.0, 0.0));
        // The slopes of the loop's operators, a few of them at most.
        let mut slopes: [(usize, f64); 16] = [(usize::MAX, 0.0); 16];
        for (position, &k) in self.order(stage).iter().enumerate() {
            let signal = &stretch.signals[k];
            let own = signal.turns.along(place) + signal.turns.bend.at(s);
            let (mut turns, mut slope) = if k == stage.to { (own + fed, 1.0) } else { (own, 0.0) };
            for from in self.modulators(k) {
                turns += outputs[from][i];
                slope += slopes
                    .iter()
                    .find(|(of, _)| *of == from)
                    .map_or(0.0, |(_, slope)| *slope);
            }
            let (sine, cosine) = sin_cos2pi(turns);
            let gain = signal.gain.at(s);
            outputs[k][i] = finite(gain * sine);
            let slope = finite(TAU * gain * cosine * slope);
            if let Some(slot) = slopes.get_mut(position) {
                *slot = (k, slope);
            }
            if k == stage.to {
                entered = turns;
            }
            if k == stage.from {
                last = (outputs[k][i], slope);
            }
        }
        (entered, last.0, last.1)
    }
}

/// Whether a series is 0 throughout, with nothing left out.
fn is_nothing(series: &Series) -> bool {
    series.holds() && series.middle() == 0.0 && series.rest() == 0.0
}

/// Multiplies values at a panel's nodes by a function there.
fn scale(values: &mut Values, by: &Series, s: &Values) {
    if by.holds() {
        for value in values {
            *value *= by.middle();
        }
    } else {
        for (value, factor) in values.iter_mut().zip(by.at_nodes(s)) {
            *value *= factor;
        }
    }
}

#[cfg(test)]
mod tests {
    use keptone_math::series::Series;
    use keptone_model::graph::{Edge, Graph, Kind};

    use super::super::super::components;
    use super::{Feeding, Hint, Loops, Nodes, Plan, Signal, Stretch, Turns};
    use crate::compile::FeedbackEdge;

    /// A loop whose steps would take many times what is left takes one of them and no panel; one
    /// that may come to its end with what is left goes on.
    #[test]
    fn a_loop_far_beyond_its_panels_falls_silent_at_its_first_step() {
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
        let plan = Plan::new(&graph, &components(&graph), &feedback);
        let signals = [Signal {
            turns: Turns {
                start: (0.1, 0.0),
                speed: (50.0, 0.0),
                bend: Series::ZERO,
            },
            gain: Series::still(1.0),
        }];
        let feedings = [Feeding {
            at_once: Series::ZERO,
            lagged: Series::still(1.0),
        }];
        let stretch = Stretch {
            half: 8.0,
            signals: &signals,
            feedings: &feedings,
            lag: 1.5,
        };
        let taken = |mut left: u64| {
            let mut loops = Loops::new(1).expect("room");
            let mut nodes = Nodes::new(1, 240.0).expect("room");
            let (mut hint, mut panels) = (Hint::NONE, 0);
            let one = Series::still(1.0);
            plan.over(
                &stretch,
                (0.0, &one),
                (&mut loops, &mut hint),
                &mut nodes,
                &mut left,
                |_, _| panels += 1,
            );
            (panels, nodes.flow.reached(), left)
        };
        let (panels, _, left) = taken(1 << 20);
        let asked = (1 << 20) - left;
        assert!(panels > 100 && left > 0, "{panels}, {left} left");
        let (panels, reached, left) = taken(asked / 20);
        assert_eq!((panels, left), (0, 0));
        assert!(reached.expect("a step") < 0.01, "{reached:?}");
        let (panels, _, left) = taken(asked / 2);
        assert!(panels > 40 && left == 0, "{panels}, {left} left");
    }
}
