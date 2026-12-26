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
use keptone_math::lanes::{self, Level};
use keptone_math::panel::{self, COUNT, Ellipse, Rule, Values};
use keptone_math::room::filled;
use keptone_math::series::Series;
use keptone_math::{MinMax, exp2, exp2m1, kepler, log2, sin_cos2pi};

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

    /// The phase at a rule's nodes of a panel that starts at a place and is so long, `s` their places
    /// in the stretch.
    fn at_nodes<const N: usize>(&self, rule: &Rule<N>, (start, length): (f64, f64), s: &[f64; N], out: &mut [f64; N]) {
        let (first, rest) = self.placed(start);
        let (step, less) = two_product(self.speed.0, length);
        let less = self.speed.1.mul_add(length, less);
        let nodes = rule.nodes.iter().zip(&rule.rests);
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

/// What a rule may leave out of an output's integral over all of a voice's panels, of the sum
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

/// At which height off the real line the ellipse about a panel tells the most of what a rule leaves
/// out, and how large that was there over the rule's ε ([`Plan::left_out`]). Both hang on how fast a
/// voice's operators turn and on how deeply they modulate one another, and little on the panel's
/// length.
///
/// The height follows the best one: from time to time a panel is bounded by one a little higher or
/// lower, which is kept where fewer nodes would do by it, and the next that is tried lies further
/// on; where they would not, it lies on the other side, nearer.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Height {
    /// The height in samples.
    best: f64,
    /// log₂ of what was left out over ε there.
    grown: f64,
    /// How far the next height to try lies from it, in octaves, above it or below.
    step: f64,
    /// How many panels are to be bounded by it before that.
    wait: u32,
}

impl Height {
    /// The furthest that a height to try lies from the best one, and the nearest, in octaves.
    const STEPS: [f64; 2] = [0.5, 0.04];

    /// How high over a panel's length an ellipse is at the most, whose ρ is 40, and at the least.
    const TALLEST: f64 = 10.0;
    const LOWEST: f64 = 0.05;

    /// What a rule's ε = (2 + …)ρ⁻²ⁿ/(1 − ρ⁻²) has to make up for in octaves, beside what is left out
    /// over it: [`GOAL`], its factor, and what hangs on the panel's length.
    const LEAST: f64 = 51.5;

    /// One of which nothing is known.
    const NONE: Self = Self {
        best: 8.0,
        grown: 40.0,
        step: Self::STEPS[0],
        wait: 1,
    };

    /// The nodes that a panel of a length asks for by a height and what was left out there.
    fn nodes((height, grown): (f64, f64), length: f64) -> f64 {
        (grown + Self::LEAST) / (2.0 * log2(ratio(height / length)))
    }

    /// The longest panel for which the most nodes that a rule has may do.
    fn longest(&self) -> f64 {
        // ρ − 1/ρ is four heights over the length.
        let ratio = exp2((self.grown + Self::LEAST) / (2.0 * MOST_NODES));
        4.0 * self.best / (ratio - 1.0 / ratio)
    }

    /// The height by which the next panel is to be bounded.
    fn next(&self) -> f64 {
        if self.wait > 0 {
            self.best
        } else {
            self.best * exp2(self.step)
        }
    }

    /// Learns what [`Height::next`] left out over ε of a panel of a length, none where an ellipse so
    /// high tells nothing.
    fn learn(&mut self, length: f64, grown: Option<f64>) {
        let (height, [furthest, nearest]) = (self.next(), Self::STEPS);
        let grown = grown.map_or(f64::INFINITY, |grown| log2(grown.at_least(1.0)));
        if self.wait > 0 {
            self.wait -= 1;
            if grown < f64::INFINITY {
                self.grown = grown;
            } else {
                (self.best, self.wait) = (0.5 * height, 1);
            }
        } else if Self::nodes((height, grown), length) < Self::nodes((self.best, self.grown), length) {
            (self.best, self.grown) = (height, grown);
            self.step = (1.5 * self.step).clamp(-furthest, furthest);
        } else {
            let size = (0.5 * self.step.abs()).at_least(nearest);
            self.step = if self.step > 0.0 { -size } else { size };
            self.wait = if size > nearest { 1 } else { 4 };
        }
    }
}

/// What a voice's last stretches say of its next: how its panels are to be bounded, of which it says
/// how long they may be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hint {
    /// The height of panels that take many nodes, and that of those that take few, which lies lower.
    many: Height,
    few: Height,
    /// How long a stretch is tried at first, in samples.
    pub(crate) length: f64,
}

impl Hint {
    /// The nodes up to which a panel takes few.
    const FEW: f64 = 24.0;

    /// That of a voice that has had no stretch.
    pub const NONE: Self = Self {
        many: Height::NONE,
        few: Height::NONE,
        length: f64::INFINITY,
    };

    /// The height by which a panel of a length is bounded.
    fn of(&mut self, length: f64) -> &mut Height {
        if Height::nodes((self.many.best, self.many.grown), length) > Self::FEW {
            &mut self.many
        } else {
            &mut self.few
        }
    }

    /// Forgets what was learnt, of a voice for which nothing held.
    fn forget(&mut self) {
        *self = Self {
            length: self.length,
            ..Self::NONE
        };
    }
}

/// The most nodes that a rule has.
const MOST_NODES: f64 = 64.0;

const _: () = assert!(COUNT == 64);

/// The ratio of the ellipse about a panel that is so high, over the panel's length: ρ − 1/ρ is four
/// times that.
fn ratio(height: f64) -> f64 {
    let twice = 2.0 * height;
    twice + twice.mul_add(twice, 1.0).sqrt()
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
    /// The processor's level of instructions, whose kernels take the sines.
    level: Level,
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
            level: Level::best(),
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

    /// How large what a rule leaves out of an output may be where a voice's panels are all as
    /// one of a stretch, of the sum of its carriers' largest gains, by an ellipse about the
    /// panel, over the ε of the rule there. The panel starts at a place in the stretch and is so
    /// long; `flow` gives the operators that it holds. Not finite where the ellipse tells nothing.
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
        kernel * self.grown(stretch, panel, (height, radius), flow, imaginary, &above)
    }

    /// The rule with the fewest nodes for which a panel of a stretch, and those like it, are short
    /// enough, by the height that the hint says, which learns from it: what [`Plan::left_out`] has is
    /// the same for every rule but for its ε. None where no rule does.
    fn rule(
        &self,
        stretch: &Stretch<'_>,
        panel: (f64, f64),
        flowing: bool,
        nodes: &mut Nodes,
        hint: &mut Hint,
    ) -> Option<usize> {
        let Nodes {
            imaginary,
            flowing: which,
            flow,
            half,
            far,
            ..
        } = nodes;
        let flow = flowing.then_some((&*flow, which.as_slice()));
        let length = panel.1;
        let mut by = |height: f64| {
            let ellipse = Ellipse::new(ratio(height / length));
            let grown = self.left_out(stretch, panel, &ellipse, flow, (imaginary, *half, *far));
            let rule = ellipse.integrals.iter().position(|left_out| grown * left_out <= GOAL);
            grown.is_finite().then_some((grown, rule))
        };
        let height = hint.of(length);
        if height.best > Height::TALLEST * length {
            // The height tells no more of so short a panel than a lower one, of which it learns
            // nothing: from the tallest down for as long as that takes fewer nodes.
            let (mut tried, mut least) = (Height::TALLEST * length, None);
            while tried > Height::LOWEST * length && least != Some(0) {
                let rule = by(tried).and_then(|(_, rule)| rule);
                if least.is_some() && (rule.is_none() || rule >= least) {
                    break;
                }
                (tried, least) = (0.5 * tried, rule);
            }
            return least;
        }
        while height.best > Height::LOWEST * length {
            let found = by(height.next());
            height.learn(length, found.map(|(grown, _)| grown));
            if let Some((_, rule)) = found {
                return rule;
            }
        }
        None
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
        mut take: impl FnMut((f64, f64), &[f64]),
    ) {
        let whole = 2.0 * stretch.half;
        self.enter(stretch, loops, nodes);
        if self.flows(stretch.feedings, &mut nodes.flowing) {
            self.along(stretch, (place, loudness), (loops, hint), nodes, left, take);
            return;
        }
        let (count, rule) = self.cut(stretch, nodes, hint, *left).unwrap_or((0, 0));
        *left = if count == 0 { 0 } else { *left - count };
        let mut from = 0.0;
        for index in 1..=count {
            let to = if index == count {
                whole
            } else {
                Quantum::nearest(whole * count_f64(index) / count_f64(count))
            };
            let give = |values: &[f64]| take((place + from, to - from), values);
            self.by_rule(rule, (stretch, (from, to - from), false), nodes, loudness, give);
            from = to;
        }
        self.leave(stretch, loops, nodes, false);
    }

    /// Gives what [`Plan::at_nodes`] has at the nodes of a rule, by its place.
    fn by_rule(
        &self,
        rule: usize,
        panel: (&Stretch<'_>, (f64, f64), bool),
        nodes: &mut Nodes,
        loudness: &Series,
        give: impl FnOnce(&[f64]),
    ) {
        match rule {
            0 => give(&self.at_nodes(&panel::OF_8, panel, nodes, loudness)),
            1 => give(&self.at_nodes(&panel::OF_16, panel, nodes, loudness)),
            2 => give(&self.at_nodes(&panel::OF_24, panel, nodes, loudness)),
            3 => give(&self.at_nodes(&panel::OF_32, panel, nodes, loudness)),
            4 => give(&self.at_nodes(&panel::OF_40, panel, nodes, loudness)),
            5 => give(&self.at_nodes(&panel::OF_48, panel, nodes, loudness)),
            6 => give(&self.at_nodes(&panel::OF_56, panel, nodes, loudness)),
            _ => give(&self.at_nodes(&panel::OF_64, panel, nodes, loudness)),
        }
    }

    /// The panels of one length into which a stretch is cut in which nothing lags, how many and by
    /// which rule: the fewest for which one of up to 64 nodes does, since a longer panel takes fewer
    /// nodes a sample than a shorter one. None where more than are left are asked for.
    fn cut(&self, stretch: &Stretch<'_>, nodes: &mut Nodes, hint: &mut Hint, left: u64) -> Option<(u64, usize)> {
        let (whole, most) = (2.0 * stretch.half, count_f64(left).at_most(MOST));
        let (mut count, mut tries) = (1.0_f64, 0);
        loop {
            count = (whole / hint.many.longest()).ceil().at_least(count);
            if count > most {
                hint.forget();
                return None;
            }
            if let Some(rule) = self.rule(stretch, (0.0, whole / count), false, nodes, hint) {
                return Some((floor_count(count), rule));
            }
            // What the bounds say may not be enough once or twice, and then the search goes on by itself.
            tries += 1;
            count = if tries > 2 { (1.25 * count).ceil() } else { count + 1.0 };
        }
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
        mut take: impl FnMut((f64, f64), &[f64]),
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
            let (rest, mut longest) = (whole - from, f64::INFINITY);
            let found = loop {
                let mut length = rest / (rest / hint.many.longest().at_most(longest)).ceil().at_least(1.0);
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
                    break None;
                }
                if let Some(rule) = self.rule(stretch, (from, length), true, nodes, hint) {
                    break Some((length, rule));
                }
                if length <= Quantum::GRAIN {
                    break None;
                }
                longest = 0.8 * length;
            };
            let Some((length, rule)) = found else {
                // No panel is short enough, or nothing is left for the loop's steps.
                *left = 0;
                hint.forget();
                break;
            };
            let to = Quantum::nearest(from + length)
                .at_least(from + Quantum::GRAIN)
                .at_most(whole);
            let give = |values: &[f64]| take((place + from, to - from), values);
            self.by_rule(rule, (stretch, (from, to - from), true), nodes, loudness, give);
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

    /// The carriers' sum at a rule's nodes of a panel, which starts at a place in a stretch and is so
    /// long; whether the flow gives the operators that it holds.
    fn at_nodes<const N: usize>(
        &self,
        rule: &Rule<N>,
        (stretch, panel, flowing): (&Stretch<'_>, (f64, f64), bool),
        nodes: &mut Nodes,
        loudness: &Series,
    ) -> [f64; N] {
        let Nodes {
            outputs,
            flowing: which,
            flow,
            level,
            ..
        } = nodes;
        let flow = flowing.then_some((&*flow, which.as_slice()));
        let (start, length) = panel;
        let first = start / stretch.half - 1.0;
        let s = rule.nodes.map(|node| (length / stretch.half).mul_add(node, first));
        for stage in &self.stages {
            match stage {
                Stage::Operator(k) => {
                    if let Some((flow, flowing)) = flow
                        && flowing[*k]
                    {
                        if flow.is_taken(*k) {
                            flow.at_nodes(rule, *k, panel, &mut outputs[*k]);
                        }
                        continue;
                    }
                    self.chain(rule, stretch, core::slice::from_ref(k), (panel, &s), (outputs, *level));
                }
                Stage::Feedback(stage) => {
                    let order = self.order(stage);
                    if let Some((flow, flowing)) = flow
                        && flowing[stage.to]
                    {
                        for &k in order.iter().filter(|k| flow.is_taken(**k)) {
                            flow.at_nodes(rule, k, panel, &mut outputs[k]);
                        }
                    } else if is_nothing(&stretch.feedings[stage.to].at_once) {
                        self.chain(rule, stretch, order, (panel, &s), (outputs, *level));
                    } else {
                        self.closed(rule, stretch, stage, (panel, &s), (outputs, *level));
                    }
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k] = [0.0; COUNT];
                    }
                }
            }
        }
        let mut sum = [0.0; N];
        for &carrier in &self.carriers {
            for (sum, output) in sum.iter_mut().zip(&outputs[carrier]) {
                *sum += *output;
            }
        }
        scale(&mut sum, loudness, &s);
        sum.map(held)
    }

    /// The outputs of operators that feed nothing back at a panel's nodes, one after another.
    fn chain<const N: usize>(
        &self,
        rule: &Rule<N>,
        stretch: &Stretch<'_>,
        order: &[usize],
        (panel, s): ((f64, f64), &[f64; N]),
        (outputs, level): (&mut [Values], Level),
    ) {
        let mut turns = [0.0; N];
        for &k in order {
            let signal = &stretch.signals[k];
            if is_nothing(&signal.gain) {
                outputs[k] = [0.0; COUNT];
                continue;
            }
            signal.turns.at_nodes(rule, panel, s, &mut turns);
            self.hear(k, outputs, &mut turns);
            lanes::sin2pi(level, &mut turns);
            scale(&mut turns, &signal.gain, s);
            for (output, value) in outputs[k].iter_mut().zip(turns) {
                *output = value;
            }
        }
    }

    /// Adds what an operator's modulators give, but for a feedback edge's, to its phases.
    fn hear<const N: usize>(&self, k: usize, outputs: &[Values], turns: &mut [f64; N]) {
        for from in self.modulators(k) {
            for (turns, output) in turns.iter_mut().zip(&outputs[from]) {
                *turns += *output;
            }
        }
    }

    /// A loop's outputs at a panel's nodes where nothing that it feeds back lags: its delay-free
    /// solution at each (MATH §9.4, §9.6).
    fn closed<const N: usize>(
        &self,
        rule: &Rule<N>,
        stretch: &Stretch<'_>,
        stage: &Loop,
        (panel, s): ((f64, f64), &[f64; N]),
        (outputs, level): (&mut [Values], Level),
    ) {
        let order = self.order(stage);
        let mut kappas = [1.0; N];
        scale(&mut kappas, &stretch.feedings[stage.to].at_once, s);
        if let &[k] = order {
            let signal = &stretch.signals[k];
            let mut turns = [0.0; N];
            signal.turns.at_nodes(rule, panel, s, &mut turns);
            self.hear(k, outputs, &mut turns);
            let gains = signal.gain.at_nodes(s);
            let mut betas = [0.0; N];
            for ((beta, gain), kappa) in betas.iter_mut().zip(&gains).zip(&kappas) {
                *beta = TAU * gain * kappa;
            }
            // Below 0 the operator is solved half a turn away.
            for (turns, beta) in turns.iter_mut().zip(&mut betas) {
                *turns = reduced(*turns + if *beta < 0.0 { 0.5 } else { 0.0 });
            }
            let magnitudes = betas.map(f64::abs);
            lanes::kepler(&mut turns, &magnitudes);
            lanes::sin2pi(level, &mut turns);
            for ((output, sine), (gain, beta)) in outputs[k].iter_mut().zip(&turns).zip(gains.iter().zip(&betas)) {
                *output = gain * if *beta < 0.0 { -sine } else { *sine };
            }
            return;
        }
        // Each node by itself, from where the one before it was solved.
        let (start, length) = panel;
        let mut found = 0.0;
        for (i, node) in rule.nodes.iter().enumerate() {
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
fn scale<const N: usize>(values: &mut [f64; N], by: &Series, s: &[f64; N]) {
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
