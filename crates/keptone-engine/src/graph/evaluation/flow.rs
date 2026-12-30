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
//!
//! A stretch's steps come before its panels, as many as there is room for, so that a voice waits
//! for them and those of several voices are taken side by side ([`abreast`]).

pub mod abreast;

use keptone_math::MinMax;
use keptone_math::panel::{Rule, Values};
use keptone_math::room::{empty, filled};
use keptone_math::series::ORDER;

use super::panels::Stretch;
use super::{Plan, Run, Stage};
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

/// How far off the real line a step tells how large its outputs are, in its lengths. Its terms, 2⁻⁵⁶
/// at a step's length, are as large as the gain at 5.04 times that, where the series no longer
/// converges; up to four times they tell what the function is.
const HEIGHT: f64 = 4.0;

/// The size from which on something off the real line is as good as not bounded, 2¹⁰⁰⁰.
const LARGEST: f64 = f64::from_bits((1023 + 1000) << 52);

/// The places of a part of a step above which its outputs are looked at.
const PLACES: [f64; 4] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];

/// How much larger than at the largest of its [`PLACES`] an output may be between them. Its terms
/// fall as those of a wave of 1.95 radians a step do, a third of which lies between two of them, and
/// such a wave is no larger there than 1/cos(1.95/6) = 1.055 times what it is at the nearer one.
const MORE: f64 = 1.06;

/// How large the imaginary part of Σ aₙzⁿ is at places so high off the real line, and how large the sum
/// itself, at the most.
#[inline]
fn off_the_line(terms: &Terms, places: &[f64; PLACES.len()], height: f64) -> (f64, f64) {
    // The value at x + iy is b₀ − xb₁ + iyb₁ with bₙ = aₙ + 2xbₙ₊₁ − (x² + y²)bₙ₊₂.
    let twice = places.map(|x| 2.0 * x);
    let squares = places.map(|x| -x.mul_add(x, height * height));
    let (mut now, mut last) = ([0.0_f64; PLACES.len()], [0.0_f64; PLACES.len()]);
    for term in terms.iter().rev() {
        let next = core::array::from_fn(|i| twice[i].mul_add(now[i], squares[i].mul_add(last[i], *term)));
        (last, now) = (now, next);
    }
    let (mut across, mut whole) = (0.0_f64, 0.0_f64);
    for ((now, last), place) in now.iter().zip(&last).zip(places) {
        let (real, imaginary) = (last.mul_add(-place, *now), height * last);
        // What binary64 does not hold is as good as not bounded.
        let size = real.mul_add(real, imaginary * imaginary).sqrt();
        whole = whole.at_least(if size < LARGEST { size } else { LARGEST });
        across = across.at_least(if size < LARGEST { imaginary.abs() } else { LARGEST });
    }
    (across, whole)
}

/// A step of a flow.
#[derive(Debug, Clone, Copy)]
struct Step {
    /// Its start, in samples from the stretch's.
    start: f64,
    /// Its end.
    end: f64,
    /// How long its series would have let it go, in samples.
    length: f64,
}

/// An operator of the flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Link {
    /// The operator.
    operator: usize,
    /// Those that it hears from outside of its loop, a run of what the flow's operators hear.
    outside: Run,
    /// Those that it hears within its loop, but for the feedback edge's.
    within: Run,
}

/// A stage of a plan that flows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Round {
    /// Its operators in their order, a run of the flow's.
    links: Run,
    /// The operators that its feedback edge enters and leaves, none where it is no loop.
    ends: Option<(usize, usize)>,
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
    /// What those hear.
    heard: Vec<usize>,
    /// How small a step leaves the last two terms of each operator's output.
    goals: Vec<f64>,
    /// What each loop feeds back late where the last step ends, by the operator that it enters.
    lagged: Vec<f64>,
    /// Each operator's output there; before the first step that of each operator that a loop leaves,
    /// from which its delay-free part is looked for.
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
            goals: filled(operators, 0.0)?,
            lagged: filled(operators, 0.0)?,
            last: filled(operators, 0.0)?,
            unit: 1.0,
        })
    }

    /// Begins a stretch of a plan some of whose operators flow, from what each loop feeds back late
    /// at its start and from its output there, by the operator that it enters. It may take so many
    /// steps.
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
                });
                self.goals[operator] = GOAL * stretch.signals[operator].gain.largest(1.0);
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
        (self.gone, self.reached, self.left) = (0, 0.0, left);
        for (to, from) in self.rounds.iter().filter_map(|round| round.ends) {
            (self.lagged[to], self.last[from]) = (lagged[to], given[to]);
        }
        let shortest = stretch.lag.at_most(2.0 * stretch.half);
        self.unit = if shortest < 1.0 {
            f64::from_bits(shortest.at_least(f64::MIN_POSITIVE).to_bits() & f64::INFINITY.to_bits())
        } else {
            1.0
        };
    }

    /// What a loop feeds back late at the last step's end, by the operator that it enters, and its
    /// output there, by the one that it leaves.
    pub(super) fn ends(&self, entered: usize, left: usize) -> (f64, f64) {
        (self.lagged[entered], self.last[left])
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
        for k in self.links.iter().map(|link| link.operator) {
            if self.taken[k] {
                self.kept[first + k] = output(k);
            }
        }
        self.steps.push(Step {
            start: self.reached,
            end,
            length,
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
    pub(super) fn at_nodes<const N: usize>(
        &self,
        Rule { nodes, rests, .. }: &Rule<N>,
        k: usize,
        (start, length): (f64, f64),
        out: &mut Values,
    ) {
        let mut from = 0;
        for (step, terms) in self.steps.iter().zip(self.of(k)) {
            if from == N {
                break;
            }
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
                for term in terms.iter().rev() {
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

    /// The terms of an operator's output at each step.
    fn of(&self, k: usize) -> impl Iterator<Item = &Terms> {
        let count = self.taken.len().max(1);
        self.kept[self.gone * count..].iter().skip(k).step_by(count)
    }

    /// How large the imaginary part of a flowing operator's output, and its size, are above a
    /// part of the stretch, at heights that `height` gives for places in it and that are the
    /// largest in its middle.
    pub(super) fn above(&self, k: usize, (from, to): (f64, f64), height: impl Fn(f64) -> f64) -> (f64, f64) {
        let middle = f64::midpoint(from, to);
        let (mut imaginary, mut size) = (0.0_f64, 0.0_f64);
        for (step, terms) in self.steps.iter().zip(self.of(k)) {
            if step.start >= to {
                break;
            }
            let (start, end) = (step.start.at_least(from), step.end.at_most(to));
            if start > end {
                continue;
            }
            // What is analytic is the largest on the edge of where it is looked at: above all of the
            // part where the height is the largest above it.
            let height = height(middle.clamp(start, end));
            if height > HEIGHT * step.length {
                return (f64::INFINITY, f64::INFINITY);
            }
            let places = PLACES.map(|share| share.mul_add(end - start, start - step.start) / self.unit);
            let (across, whole) = off_the_line(terms, &places, height / self.unit);
            (imaginary, size) = (imaginary.at_least(across), size.at_least(whole));
        }
        (MORE * imaginary, MORE * size)
    }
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
        own.links == other.links && own.rounds == other.rounds && own.heard == other.heard
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use keptone_math::lanes::Level;
    use keptone_math::panel::{COUNT, OF_32};
    use keptone_math::series::Series;
    use keptone_math::{MinMax, cos2pi, exp2, log2, sin2pi};
    use keptone_model::graph::{Edge, Graph, Kind};

    use super::super::super::components;
    use super::super::panels::{Feeding, Signal, Turns};
    use super::abreast::{Abreast, SIDE, Steps};
    use super::{Flow, GOAL, Plan, STEPS, Stretch, Waiting};
    use crate::compile::FeedbackEdge;

    /// u = 2⁻⁵³.
    const U: f64 = f64::EPSILON / 2.0;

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

    /// Takes the steps for which a flow of one operator waits.
    fn go(flow: &mut Flow, stretch: Stretch<'_>) {
        let mut room = Abreast::new(1).expect("room");
        room.take(Waiting { stretch, flow }, Level::best());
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
            flow.begin((&plan, &[true]), &stretch, [&[0.0], &[0.0]], u64::MAX);
            let (mut from, mut least) = (0.0, f64::INFINITY);
            while from < 16.0 {
                let to = 5.3f64.mul_add(1.0 / speed, from).at_most(16.0);
                if flow.reached() < to {
                    go(&mut flow, stretch);
                    assert!(flow.reached() >= to && flow.left() > 0);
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
                        let shrunk = exp2(-up * core::f64::consts::LOG2_E);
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
        flow.begin((&plan, &[true]), &stretch, [&[0.3], &[0.0]], u64::MAX);
        go(&mut flow, stretch);
        assert_eq!(flow.reached(), 4.0 * times);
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
            lag: 1.5,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[0.3], &[0.0]], u64::MAX);
        go(&mut flow, stretch);
        assert_eq!(flow.reached(), 2.0 * half);
        let (lagged, given) = flow.ends(0, 0);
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
            lag: 1.5,
        };
        let mut flow = Flow::new(1).expect("room");
        flow.begin((&plan, &[true]), &stretch, [&[huge], &[0.0]], u64::MAX);
        go(&mut flow, stretch);
        assert_eq!((flow.reached(), flow.steps.len(), flow.left()), (0.0, 0, 0));
    }
}
