// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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

use core::f64::consts::{LN_2, PI, TAU};

use keptone_kernels::operator::{self, Operator};
use keptone_math::eft::{two_product, two_sum};
use keptone_math::lanes::{self, Level};
use keptone_math::panel::{COUNT, Eight, RULES, Rule, Values};
use keptone_math::room::filled;
use keptone_math::series::{Series, horner};
use keptone_math::{log2, sin_cos2pi};

use super::bound::{Most, Reach};
use super::flow::abreast::Abreast;
use super::flow::{Flow, Waiting};
pub use super::look::Hint;
use super::look::{Coming, Look};
use super::{Loop, Plan, Stage};
use crate::binary64::finite;

/// x − round(x), exactly.
#[inline]
fn reduced(turns: f64) -> f64 {
    turns - turns.round_ties_even()
}

/// start + speed·x modulo 1, start and speed each the sum of two binary64: as two more, the first no
/// further from 0 than half a turn.
#[inline]
fn placed(start: (f64, f64), speed: (f64, f64), x: f64) -> (f64, f64) {
    let (high, low) = two_product(speed.0, x);
    let (sum, error) = two_sum(start.0, reduced(high));
    (reduced(sum), error + speed.1.mul_add(x, low) + start.1)
}

/// The turns that an operator may make over a panel for its phases there to come by one fused step
/// each, which rounds by u/4 of a turn at the most: half as much as the phase itself does.
const NEAR: f64 = 0.5;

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
        placed(self.start, self.speed, x)
    }

    /// Its start and its step over a panel that starts at a place in samples and is so long, each as two binary64.
    fn over(&self, (start, length): (f64, f64)) -> ((f64, f64), (f64, f64)) {
        let (step, less) = two_product(self.speed.0, length);
        (self.placed(start), (step, self.speed.1.mul_add(length, less)))
    }

    /// The same of several operators, each at a place of its own.
    pub(super) fn abreast<const W: usize>(turns: [&Self; W], places: &[f64; W]) -> [f64; W] {
        // Number by number, so that the processor's vectors take them side by side.
        let start = [turns.map(|turns| turns.start.0), turns.map(|turns| turns.start.1)];
        let speed = [turns.map(|turns| turns.speed.0), turns.map(|turns| turns.speed.1)];
        core::array::from_fn(|i| {
            let (first, rest) = placed((start[0][i], start[1][i]), (speed[0][i], speed[1][i]), places[i]);
            first + rest
        })
    }

    /// The phase at the stretch's end, so many samples from its start, as two binary64.
    #[must_use]
    pub fn end(&self, length: f64) -> (f64, f64) {
        let (first, rest) = self.placed(length);
        let (high, low) = two_sum(first, self.bend.at(1.0));
        let (high, low) = two_sum(reduced(high), low + rest);
        (reduced(high), low)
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

/// A panel of a voice's output, as its nodes have it.
#[derive(Debug, Clone, Copy)]
pub struct Panel {
    /// Its start, in samples from its quantum's.
    pub start: f64,
    /// Its length in samples.
    pub length: f64,
    /// The rule that has its nodes.
    pub rule: &'static Rule,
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

/// The loop gain of what an operator hears of itself at once from which on the flow takes it, as it
/// does whatever lags. The nearer it is to 1, the closer to the real line lie the phases at which the
/// operator's sine turns back on itself, and panels that are to do for every phase grow short, where
/// the flow's steps are short at these phases alone.
const LOUD: f64 = 0.5;

/// The size at which an output at a node is held, 2¹⁰⁰⁰, so that what sums of them come to stays
/// within binary64 (MATH §0.5).
const LARGEST: f64 = f64::from_bits((1023 + 1000) << 52);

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

/// Room for values at a panel's nodes, with none in it.
const EMPTY: Values = [[0.0; 8]; COUNT / 8];

/// Room for a graph's evaluation at the nodes of its panels.
#[derive(Debug, Clone)]
pub struct Nodes {
    /// Each operator's outputs.
    outputs: Vec<Values>,
    /// The carriers' sum.
    sum: Values,
    /// An operator's phases.
    turns: Values,
    /// The nodes' places in the stretch.
    places: Values,
    /// The gains of an operator that hears itself, and what its output makes of itself.
    fed: [Values; 2],
    /// How far each goes off the real line, what it does on the stretch at the most, and how fast its output
    /// may change ([`super::bound`], [`super::look`]).
    pub(super) far_out: Vec<Reach>,
    pub(super) most: Vec<Most>,
    pub(super) speeds: Vec<f64>,
    /// About how many turns a sample the carriers' phases make at the most on the stretch, and how many more for
    /// each unit a sample by which what the flow gives changes, once a look has asked for them.
    pub(super) speed: Option<[f64; 2]>,
    /// Whether anything takes each one's output on the stretch: the voice's own, or an operator that gives
    /// something and is taken itself.
    pub(super) heard: Vec<bool>,
    /// Whether each one's phases on the stretch are of so many turns that its loop would not tell their parts.
    vast: Vec<bool>,
    /// Whether the flow gives it.
    pub(super) flowing: Vec<bool>,
    /// Whether that gives any.
    pub(super) flows: bool,
    /// The flow.
    pub(super) flow: Flow,
    /// What its steps are worked out on where they are taken by themselves.
    alone: Abreast<1>,
    /// How far the panels of a stretch in which a loop flows have come, in samples from its start.
    pub(super) from: f64,
    /// The plan's parts that these are of, from one up to another, whether the flow gives any of what is heard
    /// of them, and whether that is all of them together until it is known to do.
    pub(super) parts: (usize, usize),
    pub(super) stepped: bool,
    pub(super) together: bool,
    /// The next panels from there on.
    pub(super) coming: Coming,
    /// Half the length of the output's kernel in the host's samples, and how many of these a sample holds.
    pub(super) half: f64,
    pub(super) division: f64,
    /// What the panels far from an output's instant come to in its integral, together.
    pub(super) far: f64,
    /// The processor's level of instructions, whose kernels take the sines.
    level: Level,
}

impl Nodes {
    /// Room for so many operators before a kernel so many host samples long on either side
    /// (`keptone_math::kernel`), a sample here holding so many of them; none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize, half: f64, division: f64) -> Option<Self> {
        Some(Self {
            outputs: filled(operators, EMPTY)?,
            sum: EMPTY,
            turns: EMPTY,
            places: EMPTY,
            fed: [EMPTY; 2],
            far_out: filled(operators, Reach::NONE)?,
            most: filled(operators, Most::NONE)?,
            speeds: filled(operators, 0.0)?,
            speed: None,
            heard: filled(operators, false)?,
            vast: filled(operators, false)?,
            flowing: filled(operators, false)?,
            flows: false,
            flow: Flow::new(operators)?,
            alone: Abreast::new(operators)?,
            from: 0.0,
            parts: (0, 0),
            stepped: false,
            together: false,
            coming: Coming::NONE,
            half,
            division,
            far: 2.0 / PI * (1.0 + LN_2 * log2(PI * half)),
            level: keptone_kernels::level(),
        })
    }

    /// The flow, where it waits for steps over a stretch that has begun.
    pub fn waiting<'a>(&'a mut self, stretch: Stretch<'a>) -> Option<Waiting<'a>> {
        let flow = &mut self.flow;
        Some(Waiting { stretch, flow }).filter(Waiting::wants)
    }

    /// Takes the steps for which its flow waits over a stretch by itself.
    pub fn step(&mut self, stretch: Stretch<'_>) {
        let Self { flow, alone, level, .. } = self;
        alone.take(Waiting { stretch, flow }, *level);
    }
}

/// A number held at [`LARGEST`], and 0 for none.
#[inline]
fn held(value: f64) -> f64 {
    let held = value.clamp(-LARGEST, LARGEST);
    if held.is_nan() { 0.0 } else { held }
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

    /// Whether the flow takes a loop by itself: one that lags; one through several operators that feeds
    /// anything back, whose output would else have to be looked for at each node; and an operator that
    /// hears itself with a loop gain above [`LOUD`].
    fn is_stepped(&self, stretch: &Stretch<'_>, stage: &Loop) -> bool {
        let feeding = &stretch.feedings[stage.to];
        let least = match self.order(stage) {
            &[k] => LOUD / TAU / stretch.signals[k].gain.largest(1.0),
            _ => 0.0,
        };
        feeding.lags() || !feeding.at_once.holds() || feeding.at_once.largest(1.0) > least
    }

    /// Marks the operators whose outputs anything takes on a stretch, from the carriers on to what they hear:
    /// one that gives nothing hears nobody, and on a loop each hears the others.
    fn hears(&self, stretch: &Stretch<'_>, heard: &mut [bool]) {
        for (heard, role) in heard.iter_mut().zip(&self.roles) {
            *heard = role.carries;
        }
        for stage in self.stages.iter().rev() {
            let order = match stage {
                Stage::Operator(k) => core::slice::from_ref(k),
                Stage::Feedback(stage) => self.order(stage),
                Stage::Silent(_) => continue,
            };
            let taken = order.iter().any(|k| heard[*k]);
            for &k in order {
                heard[k] = taken;
                if taken && !is_nothing(&stretch.signals[k].gain) {
                    for from in self.modulators(k) {
                        heard[from] = true;
                    }
                }
            }
        }
    }

    /// Marks the operators whose outputs the flow gives: those on a loop that it takes
    /// ([`Plan::is_stepped`]), and those that one of these hears, however far off. Whether there are
    /// any.
    pub(super) fn flows(&self, stretch: &Stretch<'_>, flowing: &mut [bool]) -> bool {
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
                    if self.is_stepped(stretch, stage) || order.iter().any(|k| flowing[*k]) {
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

    /// Begins a stretch from what its loops keep, for which so many panels may still be taken
    /// ([`Plan::over`]).
    pub fn begin(&self, stretch: &Stretch<'_>, loops: &mut Loops, nodes: &mut Nodes, left: u64) {
        nodes.flows = false;
        self.enter(stretch, loops, nodes);
        self.hears(stretch, &mut nodes.heard);
        nodes.flows = self.flows(stretch, &mut nodes.flowing);
        if nodes.flows {
            let Nodes { flow, flowing, .. } = nodes;
            flow.begin((self, flowing), stretch, [&loops.lagged, &loops.given], left);
        }
        for (most, signal) in nodes.most.iter_mut().zip(stretch.signals) {
            *most = Most::of(signal, stretch.half);
        }
        let Nodes { vast, most, .. } = &mut *nodes;
        for (k, vast) in vast.iter_mut().enumerate() {
            let own = 2.0 * stretch.half * most[k].bend[0];
            let turns = self.modulators(k).fold(own, |sum, from| sum + most[from].gain[0]);
            *vast = turns >= operator::LARGEST;
        }
        nodes.together = self.parts.len() > 1;
        self.take_parts((0, self.parts.len()), nodes);
    }

    /// Whether some of its parts give anything over a stretch.
    fn sounds(&self, stretch: &Stretch<'_>, (from, to): (usize, usize)) -> bool {
        let own = |k: &&usize| (from..to).contains(&self.roles[**k].part);
        let mut own = self.carriers.iter().filter(own);
        own.any(|k| !is_nothing(&stretch.signals[*k].gain))
    }

    /// Has a stretch's panels start anew for some of its parts.
    pub(super) fn take_parts(&self, parts: (usize, usize), nodes: &mut Nodes) {
        let own = |k: &usize| (parts.0..parts.1).contains(&self.roles[*k].part);
        nodes.stepped = nodes.flows
            && (0..self.roles.len())
                .filter(own)
                .any(|k| nodes.flowing[k] && nodes.heard[k]);
        (nodes.parts, nodes.from, nodes.coming, nodes.speed) = (parts, 0.0, Coming::NONE, None);
    }

    /// Runs the graph over a stretch that it has begun ([`Plan::begin`]) and that starts at a place in
    /// its [`Quantum`](crate::time::Quantum): `take` is given each panel, its start in the quantum and its length, and the
    /// carriers' sum at its nodes times the loudness. Of the panels that may still be taken so many are
    /// left: a stretch that asks for more is silent, and none are left then.
    ///
    /// Whether it has come to the stretch's end, where its loops keep what they have there. Otherwise it
    /// waits for steps of the loops' flow, by itself ([`Nodes::step`]) or beside those of others
    /// ([`super::flow::abreast::Steps`]), and is to go on after them.
    pub fn over(
        &self,
        stretch: &Stretch<'_>,
        (place, loudness): (f64, &Series),
        (loops, hint): (&mut Loops, &mut Hint),
        nodes: &mut Nodes,
        left: &mut u64,
        mut take: impl FnMut(&Panel, &[Eight]),
    ) -> bool {
        let whole = 2.0 * stretch.half;
        if nodes.flows {
            *left = nodes.flow.left();
        }
        'parts: loop {
            if nodes.from < whole && !self.sounds(stretch, nodes.parts) {
                // It counts as a panel, so that the stretches of a voice that gives nothing come to an end too.
                *left = left.saturating_sub(1);
                nodes.from = whole;
            }
            while nodes.from < whole {
                let from = nodes.from;
                let Some((to, rule)) = nodes.coming.next().filter(|_| *left > 0) else {
                    match self.look_ahead(stretch, nodes, hint, *left) {
                        Look::Found => continue,
                        Look::Waits => return false,
                        Look::Apart => {
                            nodes.together = false;
                            self.take_parts((0, 1), nodes);
                            continue 'parts;
                        }
                        Look::Nothing => {
                            *left = 0;
                            break;
                        }
                    }
                };
                *left -= 1;
                let panel = Panel {
                    start: place + from,
                    length: to - from,
                    rule: &RULES[rule],
                };
                let values = self.at_nodes(panel.rule, (stretch, (from, panel.length)), nodes, loudness);
                take(&panel, values);
                if nodes.stepped {
                    nodes.flow.forget(to);
                }
                nodes.from = to;
            }
            let (_, next) = nodes.parts;
            if *left == 0 {
                hint.forget();
                break;
            }
            if next >= self.parts.len() {
                break;
            }
            self.take_parts((next, next + 1), nodes);
        }
        // Loops that nobody hears go on all the same.
        if nodes.flows && nodes.flow.reached() < whole && *left > 0 {
            nodes.flow.forget(nodes.flow.reached());
            nodes.flow.allow(*left);
            return false;
        }
        self.leave(stretch, loops, nodes);
        true
    }

    /// What its loops that begin to feed something back at a stretch's start have fed back late up
    /// to there: their outputs, at a κ of 0.
    fn enter(&self, stretch: &Stretch<'_>, loops: &mut Loops, nodes: &mut Nodes) {
        let begins = |stage: &Stage| match stage {
            Stage::Feedback(stage) => stretch.feedings[stage.to] != Feeding::NONE && !loops.known[stage.to],
            Stage::Operator(_) | Stage::Silent(_) => false,
        };
        if self.stages.iter().any(begins) {
            self.at_place(stretch, (0.0, -1.0), nodes, false, |_, stage, given| {
                if !loops.known[stage.to] {
                    loops.keep(stage.to, given, given);
                }
            });
        }
    }

    /// What its loops keep at a stretch's end.
    fn leave(&self, stretch: &Stretch<'_>, loops: &mut Loops, nodes: &mut Nodes) {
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
        let place = (2.0 * stretch.half, 1.0);
        self.at_place(stretch, place, nodes, true, |flow, stage, given| {
            let feeding = &stretch.feedings[stage.to];
            if let Some(flow) = flow {
                let (lagged, given) = flow.ends(stage.to, stage.from);
                loops.keep(stage.to, if feeding.lags() { lagged } else { given }, given);
                return;
            }
            loops.keep(stage.to, given, given);
            loops.known[stage.to] = *feeding != Feeding::NONE;
        });
    }

    /// Goes through its operators up to its last loop at a place in a stretch, given in samples and
    /// in s, and gives `keep` each loop and its output there, with the flow where that gives it, whose
    /// last step ends there. Of the others only operators that hear themselves feed anything back, if
    /// they are to.
    fn at_place(
        &self,
        stretch: &Stretch<'_>,
        place: (f64, f64),
        nodes: &mut Nodes,
        fed: bool,
        mut keep: impl FnMut(Option<&Flow>, &Loop, f64),
    ) {
        let Nodes {
            outputs,
            flowing,
            flows,
            flow,
            level,
            ..
        } = nodes;
        let flowed = |k: usize| (*flows && flowing[k]).then_some(&*flow);
        let is_loop = |stage: &Stage| matches!(stage, Stage::Feedback(_));
        let count = self.stages.iter().rposition(is_loop).map_or(0, |last| last + 1);
        for stage in &self.stages[..count] {
            match stage {
                Stage::Operator(k) => {
                    outputs[*k][0][0] = match flowed(*k) {
                        Some(flow) => flow.last(*k),
                        None => self.output((stretch, *level), *k, place, 0.0, outputs),
                    };
                }
                Stage::Feedback(stage) => {
                    let flow = flowed(stage.to);
                    let feeding = &stretch.feedings[stage.to];
                    let share = if fed { feeding.at_once.at(place.1) } else { 0.0 };
                    for &k in self.order(stage) {
                        outputs[k][0][0] = match flow {
                            Some(flow) => flow.last(k),
                            None => self.output((stretch, *level), k, place, share, outputs),
                        };
                    }
                    keep(flow, stage, outputs[stage.from][0][0]);
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k][0][0] = 0.0;
                    }
                }
            }
        }
    }

    /// The carriers' sum at a rule's nodes of a panel, which starts at a place in a stretch and is so
    /// long.
    fn at_nodes<'a>(
        &self,
        rule: &'static Rule,
        (stretch, panel): (&Stretch<'_>, (f64, f64)),
        nodes: &'a mut Nodes,
        loudness: &Series,
    ) -> &'a [Eight] {
        let Nodes {
            outputs,
            sum,
            turns,
            places,
            fed,
            most,
            heard,
            vast,
            flowing,
            flows,
            flow,
            level,
            parts,
            ..
        } = nodes;
        let flow = flows.then_some((&*flow, flowing.as_slice()));
        let (start, length) = panel;
        let (first, share) = (start / stretch.half - 1.0, length / stretch.half);
        let count = rule.nodes.len();
        for (s, node) in places.as_flattened_mut().iter_mut().zip(rule.nodes.as_flattened()) {
            *s = share.mul_add(*node, first);
        }
        let s = &places[..count];
        let mut there = There {
            rule,
            stretch,
            panel,
            s,
            vast,
            outputs,
            turns,
            level: *level,
        };
        for stage in self.stages_of(*parts) {
            match stage {
                Stage::Operator(k) if !heard[*k] => {}
                Stage::Feedback(stage) if !heard[stage.to] => {}
                Stage::Operator(k) => {
                    if let Some((flow, flowing)) = flow
                        && flowing[*k]
                    {
                        if flow.is_taken(*k) {
                            flow.at_nodes(rule, *k, panel, &mut there.outputs[*k][..count]);
                        }
                        continue;
                    }
                    self.plain(*k, &mut there);
                }
                Stage::Feedback(stage) => {
                    let order = self.order(stage);
                    if let Some((flow, flowing)) = flow
                        && flowing[stage.to]
                    {
                        for &k in order.iter().filter(|k| flow.is_taken(**k)) {
                            flow.at_nodes(rule, k, panel, &mut there.outputs[k][..count]);
                        }
                    } else if is_nothing(&stretch.feedings[stage.to].at_once) {
                        for &k in order {
                            self.plain(k, &mut there);
                        }
                    } else {
                        // Alone on its loop, or the flow would have it.
                        self.closed(stage.to, &mut there, fed);
                    }
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        there.outputs[k][..count].fill([0.0; 8]);
                    }
                }
            }
        }
        let own = |k: &&usize| (parts.0..parts.1).contains(&self.roles[**k].part);
        let carriers = self.carriers.iter().filter(own);
        // What they come to at the most: binary64 holds it all but where a gain is beyond any scale.
        let largest = carriers.clone().fold(0.0, |sum, k| sum + most[*k].gain[0]) * loudness.largest(1.0);
        let given = together(carriers.map(|k| &outputs[*k]), &mut turns[..count]).unwrap_or(&EMPTY[..count]);
        let sum = &mut sum[..count];
        if loudness.holds() {
            let loudness = loudness.middle();
            for (sum, given) in sum.iter_mut().zip(given) {
                *sum = given.map(|given| loudness * given);
            }
        } else {
            for ((sum, given), s) in sum.iter_mut().zip(given).zip(s) {
                let loudness = horner(loudness.terms(), s);
                *sum = each(|i| loudness[i] * given[i]);
            }
        }
        if largest.is_nan() || largest > LARGEST {
            for sum in &mut *sum {
                *sum = sum.map(held);
            }
        }
        sum
    }

    /// The outputs at a panel's nodes of an operator that hears nothing of itself.
    fn plain(&self, k: usize, there: &mut There<'_>) {
        let signal = &there.stretch.signals[k];
        if is_nothing(&signal.gain) {
            there.outputs[k][..there.s.len()].fill([0.0; 8]);
            return;
        }
        if there.vast[k] {
            self.vast(k, there);
            return;
        }
        let Some((out, others)) = apart(there.outputs, k) else {
            return;
        };
        let count = there.s.len();
        let (start, step) = signal.turns.over(there.panel);
        let operator = Operator {
            nodes: there.rule.nodes,
            rests: there.rule.rests,
            places: there.s,
            start,
            step,
            bend: signal.turns.bend.terms(),
            heard: together(self.modulators(k).map(others), &mut there.turns[..count]),
            gain: signal.gain.terms(),
        };
        operator::outputs(there.level, &operator, &mut out[..count]);
    }

    /// The same where its phases are of so many turns that the loop would not tell their parts: they come by themselves, less
    /// their whole turns.
    #[cold]
    fn vast(&self, k: usize, there: &mut There<'_>) {
        for turns in self.phases(k, there) {
            *turns = reduced(*turns);
        }
        let count = there.s.len();
        let gain = there.stretch.signals[k].gain.terms();
        let operator = Operator::hearing(there.rule.nodes, there.s, &there.turns[..count], gain);
        operator::outputs(there.level, &operator, &mut there.outputs[k][..count]);
    }

    /// An operator's phases at a panel's nodes, with what its modulators give but for a feedback edge's.
    fn phases<'a>(&self, k: usize, there: &'a mut There<'_>) -> &'a mut [f64] {
        let There {
            rule,
            stretch,
            panel,
            s,
            outputs,
            turns,
            ..
        } = there;
        let signal = &stretch.signals[k];
        let own = &signal.turns;
        let ((first, rest), (step, less)) = own.over(*panel);
        // What a moving pitch adds, its first terms in the same loop as all else.
        let (terms, further) = own.bend.terms().split_at(own.bend.terms().len().min(5));
        let terms: [f64; 5] = core::array::from_fn(|k| terms.get(k).copied().unwrap_or(0.0));
        let bend = |s: f64| {
            let upper = terms[4].mul_add(s, terms[3]).mul_add(s, terms[2]);
            upper.mul_add(s, terms[1]).mul_add(s, terms[0])
        };
        let turns = &mut turns.as_flattened_mut()[..rule.count()];
        let mut modulators = self.modulators(k);
        let heard = modulators.next().map_or(&EMPTY, |from| &outputs[from]).as_flattened();
        let nodes = rule.nodes.as_flattened().iter().zip(rule.rests.as_flattened());
        let nodes = turns.iter_mut().zip(heard).zip(s.as_flattened()).zip(nodes);
        if step.abs() <= NEAR {
            for (((turns, heard), s), (node, left)) in nodes {
                let along = step.mul_add(*left, less.mul_add(*node, rest)) + bend(*s);
                *turns = first + step.mul_add(*node, along) + heard;
            }
        } else {
            for (((turns, heard), s), (node, left)) in nodes {
                let (high, low) = two_product(step, *node);
                let along = less.mul_add(*node, step.mul_add(*left, low)) + (rest + bend(*s));
                *turns = (first + reduced(high)) + along + heard;
            }
        }
        if !further.is_empty() {
            for (turns, s) in turns.as_chunks_mut::<8>().0.iter_mut().zip(*s) {
                let more = horner(further, s);
                *turns = each(|i| {
                    let square = s[i] * s[i];
                    (square * square * s[i]).mul_add(more[i], turns[i])
                });
            }
        }
        for from in modulators {
            for (turns, heard) in turns.iter_mut().zip(outputs[from].as_flattened()) {
                *turns += heard;
            }
        }
        turns
    }

    /// The outputs of an operator that hears itself at a panel's nodes, where nothing of that lags: its
    /// delay-free solution at each (MATH §9.4).
    fn closed(&self, k: usize, there: &mut There<'_>, [gains, betas]: &mut [Values; 2]) {
        let (s, level, stretch) = (there.s, there.level, there.stretch);
        let sines = self.phases(k, there);
        // One whose share moves the flow takes.
        let (gain, share) = (stretch.signals[k].gain.terms(), stretch.feedings[k].at_once.middle());
        for ((gains, betas), s) in gains.iter_mut().zip(&mut *betas).zip(s) {
            *gains = horner(gain, s);
            *betas = gains.map(|gain| TAU * (gain * share));
        }
        let betas = &betas[..s.len()];
        lanes::sin2pi_fed(level, sines, betas.as_flattened());
        let values = there.turns.as_flattened().iter().zip(gains.as_flattened());
        let output = there.outputs[k][..s.len()].as_flattened_mut();
        for (output, (sine, gain)) in output.iter_mut().zip(values) {
            *output = gain * sine;
        }
    }

    /// An operator's output at a place in a stretch, given in samples and in s, which hears so many
    /// turns a unit of itself at once and the first of its modulators' values.
    fn output(
        &self,
        (stretch, level): (&Stretch<'_>, Level),
        k: usize,
        (place, s): (f64, f64),
        share: f64,
        outputs: &[Values],
    ) -> f64 {
        let signal = &stretch.signals[k];
        let own = signal.turns.along(place) + signal.turns.bend.at(s);
        let turns = self.modulators(k).fold(own, |sum, from| sum + outputs[from][0][0]);
        let gain = signal.gain.at(s);
        if share == 0.0 {
            return finite(gain * sin_cos2pi(turns).0);
        }
        let mut sine = [turns];
        lanes::sin2pi_fed(level, &mut sine, &[TAU * gain * share]);
        finite(gain * sine[0])
    }
}

/// What the operators are worked out from at a panel's nodes, and where their outputs go.
struct There<'a> {
    rule: &'static Rule,
    stretch: &'a Stretch<'a>,
    /// The panel's start in the stretch and its length, in samples.
    panel: (f64, f64),
    /// The nodes' places in the stretch.
    s: &'a [Eight],
    /// Whether each one's phases are of so many turns that its loop would not tell their parts.
    vast: &'a [bool],
    outputs: &'a mut [Values],
    /// Room for an operator's phases.
    turns: &'a mut Values,
    level: Level,
}

/// An operator's outputs, to be written, and those of each other one.
fn apart<'a>(outputs: &'a mut [Values], k: usize) -> Option<(&'a mut Values, impl Fn(usize) -> &'a Values)> {
    let (before, from_it) = outputs.split_at_mut(k);
    let (own, after) = from_it.split_first_mut()?;
    let (before, after): (&[Values], &[Values]) = (before, after);
    Some((
        own,
        move |from: usize| {
            if from < k { &before[from] } else { &after[from - k - 1] }
        },
    ))
}

/// The sum of what several operators give at so many eights of nodes as there is room for, which that of one alone does not
/// need; none where there is nobody.
fn together<'a>(mut given: impl Iterator<Item = &'a Values>, sum: &'a mut [Eight]) -> Option<&'a [Eight]> {
    let first = given.next()?;
    let Some(second) = given.next() else {
        return Some(&first[..sum.len()]);
    };
    for ((sum, first), second) in sum.iter_mut().zip(first).zip(second) {
        *sum = each(|i| first[i] + second[i]);
    }
    for more in given {
        for (sum, more) in sum.iter_mut().zip(more) {
            *sum = each(|i| sum[i] + more[i]);
        }
    }
    Some(sum)
}

/// Whether a series is 0 throughout, with nothing left out.
pub(super) fn is_nothing(series: &Series) -> bool {
    series.holds() && series.middle() == 0.0 && series.rest() == 0.0
}

/// Eight numbers by their places.
#[inline]
fn each(of: impl FnMut(usize) -> f64) -> Eight {
    core::array::from_fn(of)
}

#[cfg(test)]
mod tests {
    use keptone_math::eft::{two_product, two_sum};
    use keptone_math::panel::RULES;
    use keptone_math::series::Series;
    use keptone_math::{MinMax, sin2pi};
    use keptone_model::graph::{Edge, Graph, Kind};

    use super::super::super::components;
    use super::{EMPTY, Feeding, Hint, Level, Loops, Nodes, Plan, Signal, Stretch, There, Turns, reduced};
    use crate::compile::FeedbackEdge;

    /// An operator's phases at a panel's nodes lie within 2u of a turn of the exact ones, however many turns it
    /// makes on the panel and before it: each comes by two additions, of numbers of half a turn at the most, whose
    /// other roundings are of numbers many times smaller.
    #[test]
    fn a_phase_is_as_exact_after_many_turns() {
        let graph = Graph::new(1, [], [0]).expect("a graph");
        let plan = Plan::new(&graph, &components(&graph), &[]);
        let mut worst = 0.0_f64;
        for (speed, from, length) in [
            (0.013, 0.0, 16.0),
            (0.7, 3.1, 0.7),
            (1.9, 2.3, 9.7),
            (11.3, 13.7, 2.3),
            (977.0, 15.9, 0.09),
        ] {
            let turns = Turns {
                start: (0.371, 1.3e-17),
                speed: (speed, 4.7e-17 * speed),
                bend: Series::ZERO,
            };
            let gain = Series::still(1.0);
            for rule in &RULES {
                let (mut turns_there, places) = (EMPTY, [[0.0; 8]; 16]);
                let (signals, feedings) = ([Signal { turns, gain }], [Feeding::NONE]);
                let mut there = There {
                    rule,
                    stretch: &Stretch {
                        half: 8.0,
                        signals: &signals,
                        feedings: &feedings,
                        lag: 1.0,
                    },
                    panel: (from, length),
                    s: &places[..rule.nodes.len()],
                    vast: &[false],
                    outputs: &mut [],
                    turns: &mut turns_there,
                    level: Level::PORTABLE,
                };
                let given = plan.phases(0, &mut there);
                let nodes = rule.nodes.as_flattened().iter().zip(rule.rests.as_flattened());
                for (given, (node, rest)) in given.iter().zip(nodes) {
                    // The place, then the turns up to there, each as two numbers.
                    let (whole, less) = two_product(length, *node);
                    let (place, more) = two_sum(from, whole);
                    let more = more + length.mul_add(*rest, less);
                    let (high, low) = two_product(speed, place);
                    let (sum, error) = two_sum(turns.start.0, reduced(high));
                    let low = low + speed.mul_add(more, turns.speed.1 * place) + turns.start.1 + error;
                    let apart = reduced(given - sum) - low;
                    worst = worst.at_least(apart.abs() * 2.0 / f64::EPSILON);
                }
            }
        }
        println!("{worst} u at the most");
        assert!(worst > 0.1 && worst <= 2.0, "{worst}");
    }

    /// An operator that others turn by more turns than its loop tells the parts of gives the sine of its phase as binary64
    /// has it all the same, and others are left to the loop.
    #[test]
    fn a_phase_of_vast_turns_keeps_its_part_of_one() {
        let heard = Edge {
            from: 1,
            to: 0,
            kind: Kind::Modulation,
        };
        let graph = Graph::new(2, [heard], [0]).expect("a graph");
        let plan = Plan::new(&graph, &components(&graph), &[]);
        let rule = &RULES[3];
        for (gain, is_vast) in [
            (4.0, false),
            (17_592_186_044_416.0, true),
            (1.1e15, true),
            (1e300, true),
        ] {
            let signal = |gain: f64, speed: f64| Signal {
                turns: Turns {
                    start: (0.3, 0.0),
                    speed: (speed, 0.0),
                    bend: Series::line(0.01, 0.01),
                },
                gain: Series::still(gain),
            };
            let signals = [signal(0.5, 0.2), signal(gain, 0.3)];
            let stretch = Stretch {
                half: 8.0,
                signals: &signals,
                feedings: &[Feeding::NONE; 2],
                lag: 1.0,
            };
            let mut nodes = Nodes::new(2, 240.0, 1.0).expect("room");
            plan.begin(&stretch, &mut Loops::new(2).expect("room"), &mut nodes, 1 << 20);
            assert_eq!(nodes.vast, [is_vast, false], "{gain}");
            let places = [[0.25; 8]; 16];
            let count = rule.nodes.len();
            let Nodes {
                outputs, turns, vast, ..
            } = &mut nodes;
            let mut there = There {
                rule,
                stretch: &stretch,
                panel: (1.0, 3.0),
                s: &places[..count],
                vast,
                outputs,
                turns,
                level: Level::best(),
            };
            plan.plain(1, &mut there);
            plan.plain(0, &mut there);
            let given = there.outputs[0];
            let phases = plan.phases(0, &mut there);
            for (given, phase) in given.as_flattened().iter().zip(phases) {
                let exact = 0.5 * sin2pi(*phase);
                // Of less turns the loop's phase may be another one within its roundings.
                let apart = if is_vast { 1e-15 } else { 1e-13 };
                assert!((given - exact).abs() <= apart, "{gain}: {given} for {exact}");
            }
        }
    }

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
            let mut nodes = Nodes::new(1, 240.0, 1.0).expect("room");
            let (mut hint, mut panels) = (Hint::NONE, 0);
            let one = Series::still(1.0);
            let mut steps = 0;
            plan.begin(&stretch, &mut loops, &mut nodes, left);
            while !plan.over(
                &stretch,
                (0.0, &one),
                (&mut loops, &mut hint),
                &mut nodes,
                &mut left,
                |_, _| panels += 1,
            ) {
                let before = nodes.flow.left();
                nodes.step(stretch);
                steps += before - nodes.flow.left();
            }
            (panels, steps, nodes.flow.reached(), left)
        };
        let (panels, steps, _, left) = taken(1 << 20);
        let asked = (1 << 20) - left;
        assert!(panels > 100 && left > 0, "{panels}, {left} left");
        // Each panel and each step is one of those that it may take.
        assert_eq!(asked, panels + steps);
        let (panels, _, reached, left) = taken(asked / 20);
        assert_eq!((panels, left), (0, 0));
        assert!(reached > 0.0 && reached < 0.01, "{reached}");
        let (panels, _, _, left) = taken(asked / 2);
        assert!(panels > 40 && left == 0, "{panels}, {left} left");
    }
}
