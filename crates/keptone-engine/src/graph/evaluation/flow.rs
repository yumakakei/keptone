// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The graph's loops over a stretch of time (docs/MATH.md §9.5, §9.6). What is fed back late of an
//! operator follows τẎ = −Y + y, y its output, which itself takes what is fed back. Every operator on a loop, and
//! every one that a loop hears, is an analytic function of the time over the stretch, so that from each Y
//! at an instant each function's power series there follows, term by term, to the 24th; a step goes
//! as far as the last terms allow, and each Y at its end starts the next. The steps' series are what a
//! panel's nodes take of these operators, and tell how large they are off the real line (§11.2). Of
//! loops of which nothing lags, in which Y has no part, it takes those that a panel's nodes would find
//! costly.
//!
//! A stretch's steps come before its panels, as many as there is room for, so that a voice waits
//! for them and those of several voices are taken side by side ([`abreast`]).

pub mod abreast;

use core::hint::select_unpredictable;

use keptone_math::MinMax;
use keptone_math::panel::{Eight, Rule};
use keptone_math::room::{empty, filled};
use keptone_math::series::{ORDER, horner};

use super::bound::{HUGE, Reach, Tried, each, larger, within};
use super::panels::Stretch;
use super::{Closing, Plan, Run, Stage};
use crate::binary64::count_f64;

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

/// How far from its start a step tells how large its outputs are, in its lengths. Its terms, 2⁻⁵⁶
/// at a step's length, are as large as the gain at 5.04 times that, where the series no longer
/// converges; up to so many times they tell what the function is.
pub(super) const FURTHEST: f64 = 4.3;

/// A step of a flow.
#[derive(Debug, Clone, Copy)]
struct Step {
    /// Its start, in samples from the stretch's.
    start: f64,
    /// Its end.
    end: f64,
    /// How long its series would have let it go, in samples.
    length: f64,
    /// How fast an output that others take changes at its start, the fastest one, a sample.
    slope: f64,
}

/// An operator of the flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Link {
    /// The operator.
    operator: usize,
    /// Those that it hears from outside of its loops, a run of what the flow's operators hear.
    outside: Run,
    /// Those that it hears within its loops, but along the feedback edges that close them.
    within: Run,
    /// Those that it hears along these, a run of what the loops return.
    returned: Run,
}

/// What an operator hears along an edge that closes a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Returned {
    /// The operator whose output that is.
    from: usize,
    /// Its place among those of the round whose outputs are fed back.
    source: usize,
    /// The place of the edge among the plan's.
    edge: usize,
}

/// A stage of a plan that flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Round {
    /// Its operators in their order, a run of the flow's.
    links: Run,
    /// What these hear along the edges that close its loops, a run of what the loops return.
    closing: Run,
    /// Those whose outputs its loops feed back, a run of the flow's sources: none where it has no loop.
    sources: Run,
}

/// The steps of a stretch's loops, those that its panels still need, and where they have come to.
#[derive(Debug, Clone)]
pub struct Flow {
    /// The steps, in their order.
    steps: Vec<Step>,
    /// Where the last of them ends, in samples from the stretch's start, whether or not it has been let
    /// go of; 0 before the first.
    reached: f64,
    /// How many more it may take, each of which counts as one of its voice's panels does: none where
    /// binary64 does not hold what the next one works out.
    left: u64,
    /// The terms of every operator's output that others than the flow take, at each step, after those
    /// of the steps let go of.
    kept: Vec<Terms>,
    /// How many steps let go of lie before them there.
    gone: usize,
    /// Whether something else than the flow takes each operator's output.
    taken: Vec<bool>,
    /// The stages of the plan that flow, in their order.
    rounds: Vec<Round>,
    /// Their operators, in their order.
    links: Vec<Link>,
    /// What those hear: each operator, and the place of the edge from it among the plan's.
    heard: Vec<(usize, usize)>,
    /// And what they hear along the edges that close loops.
    returned: Vec<Returned>,
    /// The operators whose outputs loops feed back.
    sources: Vec<usize>,
    /// How small a step leaves the last two terms of each operator's output.
    goals: Vec<f64>,
    /// What is fed back late of each operator where the last step ends.
    lagged: Vec<f64>,
    /// Each operator's output there; before the first step that of each whose output is fed back,
    /// from which their delay-free part is looked for.
    last: Vec<f64>,
    /// A unit of time in samples: one, or the largest power of 2 within the lag and the stretch's length
    /// where one of these is shorter, so that no term leaves binary64 for the unit's sake.
    unit: f64,
}

impl Flow {
    /// Room for so many operators, none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            steps: empty(STEPS)?,
            reached: 0.0,
            left: 0,
            kept: filled(operators.checked_mul(STEPS)?, [0.0; ORDER + 1])?,
            gone: 0,
            taken: filled(operators, false)?,
            rounds: empty(operators)?,
            links: empty(operators)?,
            heard: empty(operators.checked_mul(operators)?)?,
            returned: empty(operators.checked_mul(operators)?)?,
            sources: empty(operators)?,
            goals: filled(operators, 0.0)?,
            lagged: filled(operators, 0.0)?,
            last: filled(operators, 0.0)?,
            unit: 1.0,
        })
    }

    /// Begins a stretch of a plan some of whose operators flow, from what is fed back late of each operator at
    /// its start and from its output there. It may take so many steps.
    pub(super) fn begin(
        &mut self,
        (plan, flowing): (&Plan, &[bool]),
        stretch: &Stretch<'_>,
        [lagged, given]: [&[f64]; 2],
        left: u64,
    ) {
        self.rounds.clear();
        self.links.clear();
        self.heard.clear();
        self.returned.clear();
        self.sources.clear();
        for stage in &plan.stages {
            let (order, closing, sources): (_, &[Closing], &[usize]) = match stage {
                Stage::Operator(k) => (core::slice::from_ref(k), &[], &[]),
                Stage::Feedback(stage) => (plan.order(stage), plan.closing(stage), plan.sources(stage)),
            };
            if !order.iter().any(|k| flowing[*k]) {
                continue;
            }
            let (start, first_back) = (self.links.len(), self.returned.len());
            for &operator in order {
                let [outside, within] = [false, true].map(|inside| {
                    let start = self.heard.len();
                    let heard = plan.modulators(operator);
                    self.heard
                        .extend(heard.filter(|(from, _)| order.contains(from) == inside));
                    Run {
                        start,
                        len: self.heard.len() - start,
                    }
                });
                let first = self.returned.len();
                let closing = closing.iter().filter(|edge| edge.to == operator);
                self.returned.extend(closing.map(|edge| Returned {
                    from: edge.from,
                    source: sources.iter().position(|source| *source == edge.from).unwrap_or(0),
                    edge: edge.edge,
                }));
                self.links.push(Link {
                    operator,
                    outside,
                    within,
                    returned: Run {
                        start: first,
                        len: self.returned.len() - first,
                    },
                });
                self.goals[operator] = GOAL * stretch.signals[operator].gain.largest(1.0);
            }
            self.rounds.push(Round {
                links: Run {
                    start,
                    len: order.len(),
                },
                closing: Run {
                    start: first_back,
                    len: self.returned.len() - first_back,
                },
                sources: Run::over(&mut self.sources, sources),
            });
        }
        self.taken.fill(false);
        for &k in plan.carriers() {
            self.taken[k] = true;
        }
        for k in (0..plan.operators()).filter(|k| !flowing[*k]) {
            for (from, _) in plan.modulators(k) {
                self.taken[from] = true;
            }
        }
        self.steps.clear();
        (self.gone, self.reached, self.left) = (0, 0.0, left);
        for &k in &self.sources {
            (self.lagged[k], self.last[k]) = (lagged[k], given[k]);
        }
        let shortest = stretch.lag.at_most(2.0 * stretch.half);
        self.unit = if shortest < 1.0 {
            f64::from_bits(shortest.at_least(f64::MIN_POSITIVE).to_bits() & f64::INFINITY.to_bits())
        } else {
            1.0
        };
    }

    /// What is fed back late of an operator at the last step's end.
    pub(super) fn lagged(&self, k: usize) -> f64 {
        self.lagged[k]
    }

    /// An operator's output at the last step's end.
    pub(super) fn last(&self, k: usize) -> f64 {
        self.last[k]
    }

    /// Whether something else than the flow takes an operator's output, so that its steps keep it.
    pub(super) fn is_taken(&self, k: usize) -> bool {
        self.taken[k]
    }

    /// Where its steps end, in samples from the stretch's start.
    pub(super) const fn reached(&self) -> f64 {
        self.reached
    }

    /// Whether it holds as many steps as it has room for.
    pub(super) fn is_full(&self) -> bool {
        self.steps.len() >= STEPS
    }

    /// How many more steps it may take.
    pub(super) const fn left(&self) -> u64 {
        self.left
    }

    /// Has it take so many more steps at the most.
    pub(super) const fn allow(&mut self, left: u64) {
        self.left = left;
    }

    /// Lets go of the steps that end at or before a place in the stretch.
    pub(super) fn forget(&mut self, before: f64) {
        let gone = self.steps.partition_point(|step| step.end <= before);
        self.steps.drain(..gone);
        self.gone += gone;
    }

    /// Where a step leads whose series let it go so many units: none where binary64 does not hold it.
    fn ahead(&self, whole: f64, units: f64) -> Option<Ahead> {
        let start = self.reached;
        // Beyond some stretches' lengths it says no more.
        let length = (units * self.unit).at_most(4.0 * whole);
        let end = if length < whole - start { start + length } else { whole };
        (end > start).then_some(Ahead {
            end,
            length,
            share: (end - start) / self.unit,
        })
    }

    /// Keeps a step of a stretch that is so long, of which `output` gives the terms of an operator's
    /// output.
    fn keep(&mut self, step: &Ahead, whole: f64, output: impl Fn(usize) -> Terms) {
        let &Ahead { end, length, .. } = step;
        let count = self.taken.len();
        if self.gone + self.steps.len() >= STEPS {
            // Back to the start of the room, over what has been let go of.
            let from = self.gone * count;
            self.kept.copy_within(from..from + self.steps.len() * count, 0);
            self.gone = 0;
        }
        let first = (self.gone + self.steps.len()) * count;
        let mut slope = 0.0;
        for k in self.links.iter().map(|link| link.operator) {
            if self.taken[k] {
                self.kept[first + k] = output(k);
                slope = larger(self.kept[first + k][1].abs() / self.unit, slope);
            }
        }
        self.steps.push(Step {
            start: self.reached,
            end,
            length,
            slope,
        });
        self.reached = end;
        self.left = self.left.saturating_sub(1);
        // Even sixteen times as long they would take more than are left.
        if 16.0 * length * count_f64(self.left) < whole - end {
            self.left = 0;
        }
    }

    /// A flowing operator's output at a rule's nodes of a panel that starts at a place in the
    /// stretch and is so long, all of it within the steps kept.
    ///
    /// Eight nodes at a time, by the terms of each step that any of them lies on: each keeps what the last step
    /// that starts before it gives, on whose end a node may lie by a rounding on either side.
    pub(super) fn at_nodes(&self, rule: &Rule, k: usize, (start, length): (f64, f64), out: &mut [Eight]) {
        // A power of 2.
        let units = 1.0 / self.unit;
        let mut steps = self
            .steps
            .iter()
            .zip(self.of(k))
            .filter(|(step, _)| step.end > start)
            .peekable();
        for ((out, nodes), rests) in out.iter_mut().zip(rule.nodes).zip(rule.rests) {
            *out = [0.0; 8];
            while let Some((step, terms)) = steps.peek() {
                // Each node from the step's start, so that it rounds as the step is long.
                let before = start - step.start;
                let places = each(|i| units * length.mul_add(nodes[i], length.mul_add(rests[i], before)));
                let values = horner(*terms, &places);
                *out = each(|i| select_unpredictable(places[i] >= 0.0, values[i], out[i]));
                if places[7] <= units * (step.end - step.start) {
                    break;
                }
                steps.next();
            }
        }
    }

    /// The terms of an operator's output at each step.
    fn of(&self, k: usize) -> impl Iterator<Item = &Terms> {
        let count = self.taken.len().max(1);
        self.kept[self.gone * count..].iter().skip(k).step_by(count)
    }

    /// Its steps from the one under a place on: how far after the place each starts, how long it could have been,
    /// had it gone as far as its series let it, and its place among those kept.
    pub(super) fn steps_from(&self, place: f64) -> impl Iterator<Item = (f64, f64, usize)> + '_ {
        let first = self.steps.partition_point(|step| step.end <= place);
        let steps = self.steps[first..].iter().enumerate();
        steps.map(move |(i, step)| (step.start - place, step.length, first + i))
    }

    /// How fast an output that others take changes at either end of a step, the fastest one, a sample.
    pub(super) fn fastest(&self, step: usize) -> f64 {
        let slope = |step: usize| self.steps.get(step).map_or(0.0, |step| step.slope);
        let [start, end] = [slope(step), slope(step + 1)];
        if start > end { start } else { end }
    }

    /// Which steps lie under a panel.
    pub(super) fn under(&self, (from, to): (f64, f64)) -> Under {
        let first = self.steps.partition_point(|step| step.end <= from);
        let count = self.steps[first..].partition_point(|step| step.start < to);
        Under { first, count }
    }

    /// A step's terms of a flowing operator, by its place among those kept.
    fn terms(&self, k: usize, step: usize) -> &Terms {
        &self.kept[(self.gone + step) * self.taken.len() + k]
    }

    /// How large a flowing operator's output is in the region about each of several panels, which its terms'
    /// own sizes tell on each step that a panel comes over: |Σ aₙzⁿ| ≤ Σ|aₙ||z|ⁿ. Where the region goes on
    /// beyond the panel's ends, the series of the steps there do.
    pub(super) fn sizes(&self, k: usize, tried: &Tried) -> Eight {
        let mut sizes = [0.0; 8];
        self.above(tried, |place, _, radii, seen| {
            let terms = self.terms(k, place);
            let size = terms.iter().rev().fold([0.0_f64; 8], |sum, term| {
                let size = term.abs();
                each(|i| sum[i].mul_add(radii[i], size))
            });
            sizes = each(|i| larger(sizes[i], within(size[i], HUGE) * seen[i]));
        });
        sizes
    }

    /// How far such an output goes there from what it is in the panel's middle, by how large its slope is: along the
    /// line and then across it.
    pub(super) fn reach(&self, k: usize, tried: &Tried) -> Reach {
        let Tried {
            middles,
            heights,
            reaches,
            ..
        } = tried;
        let units = 1.0 / self.unit;
        let (mut slopes, mut middle) = ([0.0; 8], [0.0; 8]);
        self.above(tried, |place, step, radii, seen| {
            let terms = self.terms(k, place);
            let slope = terms
                .iter()
                .zip(&WHOLE)
                .skip(1)
                .rev()
                .fold([0.0_f64; 8], |sum, (term, power)| {
                    let slope = power * term.abs();
                    each(|i| sum[i].mul_add(radii[i], slope))
                });
            slopes = each(|i| larger(slopes[i], within(units * slope[i], HUGE) * seen[i]));
            let here: [bool; 8] = core::array::from_fn(|i| middles[i] >= step.start && middles[i] < step.end);
            if here != [false; 8] {
                let own = horner(terms, &each(|i| units * (middles[i] - step.start)));
                middle = each(|i| if here[i] { own[i] } else { middle[i] });
            }
        });
        Reach {
            across: each(|i| heights[i] * slopes[i]),
            along: each(|i| (heights[i] + reaches[i]) * slopes[i]),
            middle,
        }
    }

    /// Goes over the steps that any of several panels comes over: gives each one's place among those kept, the
    /// furthest from its start that the region about each panel goes there, in units, and what a bound at
    /// that radius counts for: once, not at all where the panel lies elsewhere, and as [`HUGE`] where the
    /// step tells nothing so far off.
    fn above(&self, tried: &Tried, mut take: impl FnMut(usize, &Step, &Eight, &Eight)) {
        let Tried {
            middles,
            lengths,
            heights,
            reaches,
            under,
        } = tried;
        let units = 1.0 / self.unit;
        let first = under.iter().fold(usize::MAX, |first, under| first.min(under.first));
        let last = under.iter().fold(0, |last, under| last.max(under.first + under.count));
        let [start, end] = [-0.5_f64, 0.5].map(|side| each(|i| side.mul_add(lengths[i], middles[i])));
        let beyond = each(|i| 0.5f64.mul_add(-lengths[i], reaches[i]));
        for (place, step) in self.steps.iter().enumerate().take(last).skip(first) {
            let furthest = each(|i| {
                let before = beyond[i] - (start[i] - step.start);
                let before = if step.start > start[i] { 0.0 } else { before };
                let after = if step.end < end[i] {
                    step.end
                } else {
                    end[i] + beyond[i]
                };
                larger(before, after - step.start)
            });
            let radii = each(|i| heights[i].mul_add(heights[i], furthest[i] * furthest[i]).sqrt());
            let seen = each(|i| {
                let tells = if radii[i] <= FURTHEST * step.length { 1.0 } else { HUGE };
                if step.start < end[i] && step.end > start[i] {
                    tells
                } else {
                    0.0
                }
            });
            take(place, step, &radii.map(|radius| units * radius), &seen);
        }
    }
}

/// Which of a flow's steps lie under a panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Under {
    /// The first of them, by its place among those kept, and how many they are.
    first: usize,
    count: usize,
}

impl Under {
    /// None.
    pub(super) const NONE: Self = Self { first: 0, count: 0 };
}

/// Where a flow's next step leads.
#[derive(Debug, Clone, Copy)]
struct Ahead {
    /// Its end, in samples from the stretch's start.
    end: f64,
    /// How long its series would have let it go, in samples.
    length: f64,
    /// Its own length in units.
    share: f64,
}

/// A flow that waits for steps, over its stretch.
#[derive(Debug)]
pub struct Waiting<'a> {
    /// The stretch.
    pub(super) stretch: Stretch<'a>,
    /// The flow.
    pub(super) flow: &'a mut Flow,
}

impl Waiting<'_> {
    /// Whether it has room for one more step and somewhere to go.
    pub(super) fn wants(&self) -> bool {
        self.flow.left > 0 && !self.flow.is_full() && self.flow.reached < 2.0 * self.stretch.half
    }

    /// Whether its operators and what they hear are another's, so that steps of the two can be taken
    /// side by side.
    fn is_like(&self, other: &Self) -> bool {
        let (own, other) = (&*self.flow, &*other.flow);
        own.links == other.links
            && own.rounds == other.rounds
            && own.heard == other.heard
            && own.returned == other.returned
            && own.sources == other.sources
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use keptone_math::lanes::Level;
    use keptone_math::panel::{Eight, RULES};
    use keptone_math::series::Series;
    use keptone_math::{MinMax, cos2pi, exp2, log2, sin2pi};
    use keptone_model::graph::{Edge, Graph, Kind};

    use super::super::bound::{HUGE, Tried};
    use super::super::panels::{Feeding, Signal, Turns, Weight};
    use super::abreast::{Abreast, SIDE, Steps};
    use super::{Flow, GOAL, Plan, STEPS, Stretch, Waiting};

    /// u = 2⁻⁵³.
    const U: f64 = f64::EPSILON / 2.0;

    /// What edges carry where every factor is 1.
    const WHOLE: &[Weight] = &[Weight::ONE; 36];

    /// The plan of one operator that feeds back to itself.
    fn looped() -> Plan {
        let edge = Edge {
            from: 0,
            to: 0,
            kind: Kind::Feedback,
        };
        let graph = Graph::new(1, [edge], [0]).expect("a graph");
        Plan::new(&graph).expect("memory")
    }

    /// Takes the steps for which a flow of one operator waits.
    fn go(flow: &mut Flow, stretch: Stretch<'_>) {
        let mut room = Abreast::new(1).expect("room");
        room.take(Waiting { stretch, flow }, Level::best());
    }

    /// sin 2πz(t) and its size at a point off the real line, z(x + iy) = 0.1 + fx + ify.
    fn wave(speed: f64, (x, y): (f64, f64)) -> [f64; 3] {
        let (turns, up) = (speed.mul_add(x, 0.1), TAU * speed * y);
        let shrunk = exp2(-up * core::f64::consts::LOG2_E);
        let (sinh, cosh) = (0.5 * (1.0 / shrunk - shrunk), f64::midpoint(1.0 / shrunk, shrunk));
        let (re, im) = (sin2pi(turns) * cosh, cos2pi(turns) * sinh);
        [re, im, re.mul_add(re, im * im).sqrt()]
    }

    /// A flow of one operator, which feeds nothing back, over a stretch of 16 samples: what it
    /// gives at the nodes of panels, and what it says of how large this is about them and of how far it goes
    /// there from what it is in their middles, against the wave itself.
    #[test]
    fn a_flow_s_steps_hold_a_wave_and_bound_it_about_a_panel() {
        let plan = looped();
        let rule = RULES
            .iter()
            .find(|rule| rule.count() == 32)
            .expect("a rule of 32 nodes");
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
                weights: WHOLE,
                lag: 1.5,
            };
            let mut flow = Flow::new(1).expect("room");
            flow.begin((&plan, &[true]), &stretch, [&[0.0], &[0.0]], u64::MAX);
            let (mut from, mut least) = (0.0, [f64::INFINITY; 3]);
            while from < 16.0 {
                let to = 5.3f64.mul_add(1.0 / speed, from).at_most(16.0);
                if flow.reached() < to {
                    go(&mut flow, stretch);
                    assert!(flow.reached() >= to && flow.left() > 0);
                }
                let length = to - from;
                let mut values = [[f64::NAN; 8]; 4];
                flow.at_nodes(rule, 0, (from, length), &mut values);
                for (value, node) in values.as_flattened().iter().zip(rule.nodes.as_flattened()) {
                    let exact = sin2pi(speed.mul_add(length.mul_add(*node, from), 0.1));
                    assert!(
                        (value - exact).abs() <= 64.0 * U * (1.0 + 16.0 * speed),
                        "{value} for {exact}"
                    );
                }
                // Eight at once, of two panels: all of it and its first third, each of four heights and
                // reaching beyond its ends by as much.
                let lengths: Eight = core::array::from_fn(|i| if i < 4 { length } else { length / 3.0 });
                let middles = lengths.map(|length| 0.5f64.mul_add(length, from));
                let heights: Eight = core::array::from_fn(|i| [0.02, 0.1, 0.3, 0.45][i % 4] / speed);
                let tried = Tried {
                    middles,
                    lengths,
                    heights,
                    reaches: core::array::from_fn(|i| 0.5f64.mul_add(lengths[i], 0.7 * heights[i])),
                    under: lengths.map(|length| flow.under((from, from + length))),
                };
                let (sizes, reach) = (flow.sizes(0, &tried), flow.reach(0, &tried));
                for i in 0..8 {
                    let [middle, ..] = wave(speed, (middles[i], 0.0));
                    assert!((reach.middle[i] - middle).abs() <= 64.0 * U * (1.0 + 16.0 * speed));
                    // All around the region's edge, where a function without poles is the largest.
                    let mut most = [0.0_f64; 3];
                    for k in 0..=400 {
                        let share = f64::from(k - 200) / 200.0;
                        for (x, y) in [(share, 1.0), (1.0, share), (-1.0, share)] {
                            let point = (tried.reaches[i].mul_add(x, middles[i]), heights[i] * y);
                            let [re, im, size] = wave(speed, point);
                            let own = [size, im.abs(), (re - middle).abs()];
                            most = core::array::from_fn(|n| most[n].at_least(own[n]));
                        }
                    }
                    let told = [sizes[i], reach.across[i], reach.along[i]];
                    for n in 0..3 {
                        assert!(
                            told[n] >= most[n] && told[n] < HUGE,
                            "{speed}, {i}: {told:?} for {most:?}"
                        );
                        least[n] = least[n].at_most(most[n] / told[n]);
                    }
                }
                flow.forget(to);
                from = to;
            }
            println!("{speed} turns a sample: at least {least:.3?} of what is told");
            // A step's terms by their sizes alone tell the less, the further from its start it is.
            assert!(
                least[0] > 0.12 && least[1] > 0.04 && least[2] > 0.006,
                "{speed}: {least:?}"
            );
        }
    }

    /// Where a region reaches further from a step than its series tell, it says nothing of the size there; and of
    /// steps under which no panel lies nothing is taken.
    #[test]
    fn a_step_tells_nothing_of_what_lies_far_from_it() {
        let plan = looped();
        let signals = [Signal {
            turns: Turns {
                start: (0.1, 0.0),
                speed: (0.3, 0.0),
                bend: Series::ZERO,
            },
            gain: Series::power(1.0, -8.0),
        }];
        let stretch = Stretch {
            half: 8.0,
            signals: &signals,
            feedings: &[Feeding::NONE],
            weights: WHOLE,
            lag: 1.5,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[0.0], &[0.0]], u64::MAX);
        go(&mut flow, stretch);
        assert!(flow.steps.len() > 6);
        let step = flow.steps[3];
        let (length, middle) = (step.end - step.start, f64::midpoint(step.start, step.end));
        let tried = |heights: Eight| Tried {
            middles: [middle; 8],
            lengths: [length; 8],
            heights,
            reaches: [0.5 * length; 8],
            under: [flow.under((step.start, step.end)); 8],
        };
        let sizes = flow.sizes(
            0,
            &tried(core::array::from_fn(|i| if i < 4 { 4.1 } else { 4.4 } * step.length)),
        );
        assert!(sizes[..4].iter().all(|size| *size < HUGE) && sizes[4..].iter().all(|size| *size >= HUGE));
        // The gain falls by an octave a sample: the first step's own size would be far larger.
        let [size, ..] = flow.sizes(0, &tried([0.0; 8]));
        let gain = |place: f64| exp2(8.0 - place);
        let own = gain(step.start);
        assert!(size >= 0.5 * own && size <= 6.0 * own, "{size} for {own}");
        // And where a region goes on before the panel, it is larger there.
        let beyond: Eight = core::array::from_fn(|i| [0.0, 0.7, 1.3, 1.9, 2.4, 2.7, 3.0, 3.1][i] * step.length);
        let mut further = tried([0.0; 8]);
        further.reaches = beyond.map(|beyond| 0.5f64.mul_add(length, beyond));
        for (beyond, size) in beyond.into_iter().zip(flow.sizes(0, &further)) {
            let most = (0..=100).fold(0.0_f64, |most, n| {
                let place = (f64::from(n) / 100.0).mul_add(-beyond, step.start);
                most.at_least((gain(place) * sin2pi(0.3f64.mul_add(place, 0.1))).abs())
            });
            println!("{beyond} before, {size} for {most}");
            assert!(size >= most && size < HUGE, "{beyond} before, {size} for {most}");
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
            weights: WHOLE,
            lag: 0.75 * times,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[0.3], &[0.0]], u64::MAX);
        go(&mut flow, stretch);
        assert_eq!(flow.reached(), 4.0 * times);
        (flow.lagged(0), flow.steps.len())
    }

    /// A lag of some 10⁻¹⁸ samples, whose loop's terms would leave binary64 if they were taken a
    /// sample each.
    #[test]
    fn a_flow_goes_by_the_time_of_its_lag() {
        let ((given, steps), (expected, others)) = (drawn_out(f64::EPSILON / 256.0), drawn_out(1.0));
        assert!((given - expected).abs() <= 64.0 * U, "{given} for {expected}");
        assert_eq!(steps, others);
    }

    /// A stretch of some 10⁻¹⁴ samples, over which a gain goes through octaves: its terms would leave
    /// binary64 if they were taken a sample each.
    #[test]
    fn a_flow_goes_over_a_stretch_however_short() {
        let plan = looped();
        let gain = Series::power(0.5, 1.5);
        let signals = [Signal {
            turns: Turns {
                start: (0.1, 0.0),
                speed: (0.2, 0.0),
                bend: Series::ZERO,
            },
            gain,
        }];
        let half = f64::from_bits((1023 - 46) << 52);
        let stretch = Stretch {
            half,
            signals: &signals,
            feedings: &[Feeding {
                at_once: Series::ZERO,
                lagged: Series::still(0.4),
            }],
            weights: WHOLE,
            lag: 1.5,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[0.3], &[0.0]], u64::MAX);
        go(&mut flow, stretch);
        assert_eq!(flow.reached(), 2.0 * half);
        let (lagged, given) = (flow.lagged(0), flow.last(0));
        // It comes nearer to the output by no more than the time that passes.
        assert!((lagged - 0.3).abs() <= 2.0 * half, "{lagged}");
        let exact = 0.5 * exp2(1.5) * sin2pi(0.4f64.mul_add(lagged, 0.4f64.mul_add(half, 0.1)));
        assert!((given - exact).abs() <= 32.0 * U, "{given} for {exact}");
    }

    /// A flow goes on as far as it has room to keep its steps, then from where these end once some are
    /// let go of, and no further than it may.
    #[test]
    fn a_flow_goes_as_far_as_it_has_room_and_leave_to() {
        let plan = looped();
        let signals = [Signal {
            turns: Turns {
                start: (0.1, 0.0),
                speed: (3.0, 0.0),
                bend: Series::ZERO,
            },
            gain: Series::still(1.0),
        }];
        let stretch = Stretch {
            half: 50.0,
            signals: &signals,
            feedings: &[Feeding::NONE],
            weights: WHOLE,
            lag: 1.5,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[0.0], &[0.0]], 130);
        go(&mut flow, stretch);
        assert!(flow.is_full() && flow.left() == 130 - 64, "{} left", flow.left());
        let (reached, middle) = (flow.reached(), flow.steps[40].end);
        assert_eq!(flow.steps[STEPS - 1].end, reached);
        go(&mut flow, stretch);
        assert_eq!(flow.reached(), reached);
        flow.forget(middle);
        assert_eq!(flow.steps.len(), STEPS - 41);
        // It gives up where even sixteen times as many as are left would not take it to the end.
        go(&mut flow, stretch);
        assert_eq!(flow.steps[STEPS - 41].start, reached);
        assert!(flow.reached() > reached && flow.left() == 0);
        let count = flow.steps.len();
        let hopeless = |last: usize| {
            let left = 130 - 64 - (last + 1 - (STEPS - 41));
            let step = &flow.steps[last];
            16.0 * step.length * f64::from(u32::try_from(left).expect("few")) < 100.0 - step.end
        };
        assert!(count < STEPS && hopeless(count - 1) && !hopeless(count - 2), "{count}");
    }

    /// Flows side by side, whose gains lie up to some 200 octaves apart and whose speeds differ: each takes
    /// steps as long as its own last two terms leave 2⁻⁵⁶ of its own gain.
    #[test]
    fn a_flow_s_steps_are_as_long_as_its_own_terms_let_them_be() {
        let plan = looped();
        let numbers: [f64; SIDE] = core::array::from_fn(|i| f64::from(u32::try_from(i).expect("few")));
        let gains = numbers.map(|i| exp2(-30.0 * i));
        let signals = numbers.map(|i| {
            [Signal {
                turns: Turns {
                    start: (0.1 * i, 0.0),
                    speed: (0.2 + 0.05 * i, 0.0),
                    bend: Series::ZERO,
                },
                gain: Series::power(exp2(-30.0 * i), -0.5),
            }]
        });
        let mut flows = numbers.map(|_| Flow::new(1).expect("room"));
        let stretches = signals.each_ref().map(|signals| Stretch {
            half: 4.0,
            signals,
            feedings: &[Feeding::NONE],
            weights: WHOLE,
            lag: 1.5,
        });
        for (flow, stretch) in flows.iter_mut().zip(&stretches) {
            flow.begin((&plan, &[true]), stretch, [&[0.0], &[0.0]], u64::MAX);
        }
        let mut steps = Steps::new(1).expect("room");
        let lanes = flows.iter_mut().zip(stretches);
        assert!(steps.take(lanes.map(|(flow, stretch)| Waiting { stretch, flow })));
        for (i, (flow, gain)) in flows.iter().zip(gains).enumerate() {
            assert!(flow.steps.len() >= 4, "{i}: {}", flow.steps.len());
            // The gain falls by half an octave from the stretch's middle to its end.
            let goal = GOAL * gain * exp2(0.5);
            for (step, terms) in flow.steps.iter().zip(&flow.kept) {
                let left = [(23, 23.0), (24, 24.0)].map(|(n, power)| {
                    let reached = exp2(power * log2(step.length));
                    terms[n].abs() * reached / goal
                });
                let most = left[0].at_least(left[1]);
                assert!((most - 1.0).abs() < 1e-9, "{i}: {left:?} of the goal");
            }
        }
    }

    /// A loop that feeds back more than binary64 holds takes no step, and is not tried again.
    #[test]
    fn a_flow_beyond_binary64_takes_no_step() {
        let plan = looped();
        let huge = exp2(900.0);
        let signals = [Signal {
            turns: Turns {
                start: (0.1, 0.0),
                speed: (0.2, 0.0),
                bend: Series::ZERO,
            },
            gain: Series::still(huge),
        }];
        let feedings = [Feeding {
            at_once: Series::ZERO,
            lagged: Series::still(huge),
        }];
        let stretch = Stretch {
            half: 4.0,
            signals: &signals,
            feedings: &feedings,
            weights: WHOLE,
            lag: 1.5,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[huge], &[0.0]], u64::MAX);
        go(&mut flow, stretch);
        assert_eq!((flow.reached(), flow.steps.len(), flow.left()), (0.0, 0, 0));
    }
}
