// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A voice's operators as a function of time (docs/MATH.md §8.2, §9, §11.2): its
//! graph's strongly connected components in their order of evaluation, a [`Plan`].
//! [`panels`] runs it over a stretch of time in which no law changes its form: the
//! operators' outputs at the nodes of the panels into which the stretch is cut, an
//! operator on no loop by y = g sin 2π(θ + μ), one that hears itself but faintly by its
//! delay-free solution (§9.4), and how long a panel may be. [`flow`] gives the operators
//! of every other loop, and those that these hear (§9.5, §9.6).
//!
//! A plan keeps its stages, their operators and the operators' modulators in flat
//! vectors, so that a voice can copy its part's into one whose room it took when the
//! engine was prepared ([`Plan::room`], [`Plan::copy_from`]), as it keeps the graph
//! that it started with under `graph.algorithm_scope = voice` (MATH §8.3).
//!
//! An operator's μ adds its modulators' outputs in the ascending order of their
//! operators, and the carriers' sum adds theirs in that order too, so that each
//! sum's order is fixed (MATH §8.2). tests/stretches.rs holds every algorithm to
//! exact integrals (`scripts/stretch_references.py`).

mod bound;
pub mod flow;
mod look;
pub mod panels;
mod planner;

use core::ops::Range;

use keptone_math::room::{empty, filled};
use keptone_math::series::Series;
use keptone_model::graph::Graph;

use self::panels::Ring;
use crate::binary64::finite;
use crate::loop_gain::LoopGain;

pub use self::planner::Planner;

/// What an edge carries of an operator's output beside its factor (MATH §8.4, §9.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Share {
    /// All of it.
    Whole,
    /// κ: along a feedback edge that closes no loop.
    Fed,
    /// What its stage's loops feed back, at once and late: along one that does.
    Returned,
}

/// A modulator of an operator: the operator whose output adds to its phase, and how much of it
/// the edge carries.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Modulator {
    /// The operator that modulates.
    from: usize,
    /// The edge's factor (MATH §8.4).
    factor: f64,
    /// What it carries beside.
    share: Share,
}

/// An edge of a plan, by the operators that it goes from and to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lead {
    /// The operator that it leaves.
    pub from: usize,
    /// The operator that it enters.
    pub to: usize,
    /// Its factor (MATH §8.4).
    pub factor: f64,
    /// Whether it carries κ of an output as well, as a feedback edge that closes no loop does.
    pub is_fed: bool,
}

/// A feedback edge that closes loops of its stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closing {
    /// The operator that it leaves.
    pub from: usize,
    /// The operator that it enters.
    pub to: usize,
    /// Its place among the plan's edges.
    pub edge: usize,
}

/// A run of one of a plan's flat vectors: its start and its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    /// The index of its first entry.
    start: usize,
    /// Its count of entries.
    len: usize,
}

impl Run {
    /// That of some entries, put behind those that a vector has.
    fn over<T: Clone>(into: &mut Vec<T>, entries: &[T]) -> Self {
        let start = into.len();
        into.extend_from_slice(entries);
        Self {
            start,
            len: entries.len(),
        }
    }

    /// Its entries of a vector, none where it lies beyond the vector.
    fn of<T>(self, values: &[T]) -> &[T] {
        values.get(self.places()).unwrap_or(&[])
    }

    /// Their places there.
    const fn places(self) -> Range<usize> {
        self.start..self.start + self.len
    }
}

/// A step of a sample's evaluation: one strongly connected component.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// An operator on no loop.
    Operator(usize),
    /// Operators on loops among them, one that hears itself or several (MATH §9.6).
    Feedback(Loop),
}

/// A feedback stage: its operators in their order of evaluation, each after those that it hears but
/// along feedback edges; the feedback edges by which its loops close, by the operators that they leave and
/// then by those that they enter; and the operators that they leave, ascending. Each is a run of the
/// plan's.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Loop {
    /// The stage's operators, of the plan's members.
    order: Run,
    /// Its feedback edges, of the plan's closing ones.
    closing: Run,
    /// The operators that these leave, of the plan's sources.
    sources: Run,
}

/// What an operator is to the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Role {
    /// Whether the voice's output has it.
    carries: bool,
    /// Whether another hears it, but for the edges by which its stage's loops close.
    modulates: bool,
    /// Which of the plan's parts it lies in.
    part: usize,
}

/// A copy of a vector's values with room for as many as the vector has room for, taken now, so
/// that the copy holds what the original would without allocating later: a derived clone takes
/// only the room that the values fill.
pub(crate) fn copied<T: Clone>(values: &[T], room: usize) -> Vec<T> {
    let mut copy = Vec::with_capacity(room.max(values.len()));
    copy.extend_from_slice(values);
    copy
}

/// What a voice evaluates at each engine sample (MATH §8.2): its graph's
/// strongly connected components in their order, each operator's modulators and
/// the carriers, in flat vectors. A copy keeps the room of each vector, so that a
/// voice's copy holds what [`Plan::room`] took.
#[derive(Debug, PartialEq)]
pub struct Plan {
    /// The components, in their order of evaluation.
    stages: Vec<Stage>,
    /// The operators of the feedback stages, each stage's a run.
    members: Vec<usize>,
    /// The feedback edges by which their loops close, each stage's a run.
    closing: Vec<Closing>,
    /// The operators that these leave, each stage's a run.
    sources: Vec<usize>,
    /// The operators' modulators, each operator's a run, ascending.
    modulators: Vec<Modulator>,
    /// Each operator's run of modulators.
    runs: Vec<Run>,
    /// The carriers, ascending.
    carriers: Vec<usize>,
    /// What each operator is to the others.
    roles: Vec<Role>,
    /// The stages of operators that hear one another, however far off, each a run: nothing in one of
    /// these parts hangs on another.
    parts: Vec<Run>,
    /// The κ of every feedback edge (MATH §9.1).
    kappa: f64,
}

impl Clone for Plan {
    fn clone(&self) -> Self {
        Self {
            stages: copied(&self.stages, self.stages.capacity()),
            members: copied(&self.members, self.members.capacity()),
            closing: copied(&self.closing, self.closing.capacity()),
            sources: copied(&self.sources, self.sources.capacity()),
            modulators: copied(&self.modulators, self.modulators.capacity()),
            runs: copied(&self.runs, self.runs.capacity()),
            carriers: copied(&self.carriers, self.carriers.capacity()),
            roles: copied(&self.roles, self.roles.capacity()),
            parts: copied(&self.parts, self.parts.capacity()),
            kappa: self.kappa,
        }
    }
}

impl Plan {
    /// The plan of a graph ([`Planner::plan`]), in room of its own, none where the memory cannot be had.
    #[must_use]
    pub fn new(graph: &Graph) -> Option<Self> {
        let count = graph.operators();
        let (mut planner, mut plan) = (Planner::room(count)?, Self::room(count)?);
        planner.plan(graph, count, &mut plan).then_some(plan)
    }

    /// A plan with room for any plan of so many operators, empty: its memory
    /// taken now, as the engine is prepared and never on the audio thread,
    /// or none where it cannot be had. A graph of N operators has at most N
    /// stages, N operators on loops and N² edges, one for each ordered pair
    /// of its operators, a self-loop's among them (MATH §8.4).
    #[must_use]
    pub fn room(operators: usize) -> Option<Self> {
        let mut plan = Self::empty();
        let edges = operators.checked_mul(operators)?;
        plan.stages = empty(operators)?;
        plan.members = empty(operators)?;
        plan.closing = empty(edges)?;
        plan.sources = empty(operators)?;
        plan.modulators = empty(edges)?;
        plan.runs = empty(operators)?;
        plan.carriers = empty(operators)?;
        plan.roles = empty(operators)?;
        plan.parts = empty(operators)?;
        Some(plan)
    }

    /// The plan of no operators, which takes no memory.
    pub(crate) const fn empty() -> Self {
        Self {
            stages: Vec::new(),
            members: Vec::new(),
            closing: Vec::new(),
            sources: Vec::new(),
            modulators: Vec::new(),
            runs: Vec::new(),
            carriers: Vec::new(),
            roles: Vec::new(),
            parts: Vec::new(),
            kappa: 1.0,
        }
    }

    /// Whether its room holds the plan of every graph of so many operators.
    #[must_use]
    pub fn has_room_for(&self, operators: usize) -> bool {
        let of_operators = [
            self.stages.capacity(),
            self.members.capacity(),
            self.sources.capacity(),
            self.runs.capacity(),
            self.carriers.capacity(),
            self.roles.capacity(),
            self.parts.capacity(),
        ];
        let of_edges = [self.closing.capacity(), self.modulators.capacity()];
        let edges = operators.saturating_mul(operators);
        of_operators.iter().all(|room| *room >= operators) && of_edges.iter().all(|room| *room >= edges)
    }

    /// Takes it back to [`Plan::room`]'s: no graph, its room kept.
    pub fn clear(&mut self) {
        let Self {
            stages,
            members,
            closing,
            sources,
            modulators,
            runs,
            carriers,
            roles,
            parts,
            kappa,
        } = self;
        *kappa = 1.0;
        stages.clear();
        members.clear();
        closing.clear();
        sources.clear();
        modulators.clear();
        runs.clear();
        carriers.clear();
        roles.clear();
        parts.clear();
    }

    /// Copies another plan into its own room, neither allocating nor freeing
    /// memory, and tells whether it did: false, and nothing copied, where it has no
    /// room for as many operators ([`Plan::has_room_for`]).
    pub fn copy_from(&mut self, other: &Self) -> bool {
        if !self.has_room_for(other.operators()) {
            return false;
        }
        self.stages.clear();
        self.stages.extend_from_slice(&other.stages);
        self.members.clear();
        self.members.extend_from_slice(&other.members);
        self.closing.clear();
        self.closing.extend_from_slice(&other.closing);
        self.sources.clear();
        self.sources.extend_from_slice(&other.sources);
        self.modulators.clear();
        self.modulators.extend_from_slice(&other.modulators);
        self.runs.clear();
        self.runs.extend_from_slice(&other.runs);
        self.carriers.clear();
        self.carriers.extend_from_slice(&other.carriers);
        self.roles.clear();
        self.roles.extend_from_slice(&other.roles);
        self.parts.clear();
        self.parts.extend_from_slice(&other.parts);
        self.kappa = other.kappa;
        true
    }

    /// Gives every feedback edge a κ (MATH §9.1, §9.6), at once.
    pub const fn set_kappa(&mut self, kappa: f64) {
        self.kappa = kappa;
    }

    /// The κ of its feedback edges.
    #[must_use]
    pub const fn kappa(&self) -> f64 {
        self.kappa
    }

    /// Gives every edge its factor (MATH §8.4), by the operators that it goes from and to.
    pub fn set_factors(&mut self, factor: impl Fn(usize, usize) -> f64) {
        for (to, run) in self.runs.iter().enumerate() {
            for modulator in &mut self.modulators[run.start..run.start + run.len] {
                modulator.factor = factor(modulator.from, to);
            }
        }
    }

    /// Its edges in their order.
    pub fn edges(&self) -> impl Iterator<Item = Lead> + '_ {
        let of = |(to, run): (usize, &Run)| {
            let edges = run.of(&self.modulators).iter();
            edges.map(move |modulator| Lead {
                from: modulator.from,
                to,
                factor: modulator.factor,
                is_fed: modulator.share == Share::Fed,
            })
        };
        self.runs.iter().enumerate().flat_map(of)
    }

    /// The operators that modulate an operator, ascending, but for those whose outputs its
    /// stage's loops feed back to it, each with the place of its edge among the plan's.
    pub fn modulators(&self, operator: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let run = self.runs.get(operator).copied().unwrap_or(Run { start: 0, len: 0 });
        let modulators = run.of(&self.modulators).iter().zip(run.start..);
        modulators
            .filter(|(modulator, _)| modulator.share != Share::Returned)
            .map(|(modulator, edge)| (modulator.from, edge))
    }

    /// Its strongly connected components in their order of evaluation (MATH §8.2): each one's operators in theirs, and
    /// whether they lie on loops.
    pub fn components(&self) -> impl Iterator<Item = (&[usize], bool)> + '_ {
        self.stages.iter().map(|stage| match stage {
            Stage::Operator(k) => (core::slice::from_ref(k), false),
            Stage::Feedback(stage) => (self.order(stage), true),
        })
    }

    /// The operators of each component with loops, ascending, and the gain B of these (MATH §9.6), by how many radians
    /// each operator's output is at the most, 2π times its gain: however large it is where one output alone is fed
    /// back, and of several infinite where they move one another so far that there is no such number any more, which
    /// is from 1 on. None where the memory cannot be had.
    #[must_use]
    pub fn loop_gains(&self, index: impl Fn(usize) -> f64) -> Option<Vec<(Vec<usize>, f64)>> {
        let factors: Vec<f64> = self.edges().map(|lead| lead.factor.abs()).collect();
        let mut grown: Vec<f64> = filled(self.operators(), 0.0)?;
        let of = |ring: Ring<'_>| {
            let count = ring.sources.len();
            let mut gains = LoopGain::new(count)?;
            for (column, &source) in ring.sources.iter().enumerate() {
                for &k in ring.order {
                    let fed = ring.closing.iter().filter(|own| (own.from, own.to) == (source, k));
                    let fed: f64 = fed.map(|own| self.kappa.abs() * factors[own.edge]).sum();
                    let heard = self.modulators(k).filter(|(heard, _)| ring.order.contains(heard));
                    let entered = heard.fold(fed, |sum, (heard, edge)| factors[edge].mul_add(grown[heard], sum));
                    grown[k] = finite(entered * index(k));
                }
                for (row, &other) in ring.sources.iter().enumerate() {
                    gains.set(count, (row, column), Series::still(grown[other]));
                }
            }
            let gain = if count == 1 {
                gains.first().middle()
            } else {
                gains.of(count, Series::middle).unwrap_or(f64::INFINITY)
            };
            let mut operators = ring.order.to_vec();
            operators.sort_unstable();
            Some((operators, gain))
        };
        self.loops().map(of).collect()
    }

    /// Its carriers, ascending, whose outputs the voice's output sums.
    #[must_use]
    pub fn carriers(&self) -> &[usize] {
        &self.carriers
    }

    /// The stages of some of its parts that follow one another.
    fn stages_of(&self, (from, to): (usize, usize)) -> &[Stage] {
        let start = |part: usize| self.parts.get(part).map_or(self.stages.len(), |run| run.start);
        &self.stages[start(from)..start(to)]
    }

    /// A feedback stage's operators in their order of evaluation.
    fn order(&self, stage: &Loop) -> &[usize] {
        stage.order.of(&self.members)
    }

    /// The number of its operators, which a voice's outputs and its memory
    /// hold.
    #[must_use]
    pub fn operators(&self) -> usize {
        self.runs.len()
    }

    /// A feedback stage's edges by which its loops close.
    fn closing(&self, stage: &Loop) -> &[Closing] {
        stage.closing.of(&self.closing)
    }

    /// The operators that these leave.
    fn sources(&self, stage: &Loop) -> &[usize] {
        stage.sources.of(&self.sources)
    }

    /// The edge along which an operator that lies on no loop with others hears itself, none of a stage
    /// of several.
    fn own(&self, stage: &Loop) -> Option<&Closing> {
        self.closing(stage).first().filter(|_| stage.order.len == 1)
    }

    /// Gives the operators whose outputs its loops feed back of every component, its operators and its
    /// feedback edges, that the old plan does not have: those whose feedback starts anew where a voice
    /// that sounds takes this plan in place of the old (MATH §8.3).
    pub fn changed(&self, old: &Plan, mut renew: impl FnMut(usize)) {
        for stage in &self.stages {
            if let Stage::Feedback(stage) = stage
                && !kept(old, self, stage)
            {
                self.sources(stage).iter().copied().for_each(&mut renew);
            }
        }
    }
}

/// Whether an old plan has a stage of a new plan's: a feedback stage of the
/// same feedback edges on the same operators (MATH §8.3).
fn kept(old: &Plan, new: &Plan, stage: &Loop) -> bool {
    let joined = |closing: &Closing| (closing.from, closing.to);
    old.stages.iter().any(|before| {
        matches!(before, Stage::Feedback(before)
            if old.closing(before).iter().map(joined).eq(new.closing(stage).iter().map(joined))
                && same_operators(old.order(before), new.order(stage)))
    })
}

/// Whether two stages' orders hold the same operators.
fn same_operators(a: &[usize], b: &[usize]) -> bool {
    a.len() == b.len() && a.iter().all(|k| b.contains(k))
}

#[cfg(test)]
mod tests {
    use keptone_model::graph::{Edge, Graph, Kind};
    use keptone_model::voice::Algorithm;

    use super::panels::Feeding;
    use super::{Plan, Planner, Stage};

    impl Plan {
        /// What its edges feed back where the one by which a loop closes from an operator to another does so much,
        /// and the others nothing.
        pub(super) fn fed(&self, (from, to): (usize, usize), feeding: &Feeding) -> Vec<Feeding> {
            let mut feedings = vec![Feeding::NONE; self.modulators.len()];
            let own = self.closing.iter().find(|edge| (edge.from, edge.to) == (from, to));
            feedings[own.expect("a feedback edge").edge] = *feeding;
            feedings
        }

        /// Where each of its vectors lies in memory, and its room.
        pub(crate) fn places(&self) -> [(usize, usize); 9] {
            [
                (self.stages.as_ptr().addr(), self.stages.capacity()),
                (self.members.as_ptr().addr(), self.members.capacity()),
                (self.closing.as_ptr().addr(), self.closing.capacity()),
                (self.sources.as_ptr().addr(), self.sources.capacity()),
                (self.modulators.as_ptr().addr(), self.modulators.capacity()),
                (self.runs.as_ptr().addr(), self.runs.capacity()),
                (self.carriers.as_ptr().addr(), self.carriers.capacity()),
                (self.roles.as_ptr().addr(), self.roles.capacity()),
                (self.parts.as_ptr().addr(), self.parts.capacity()),
            ]
        }
    }

    /// The plans of the 32 algorithms, copied one after another into the room of one, and made one after another in the
    /// room of another by one planner: each as it is, every vector where it was in memory with the room that it had. So
    /// it is of a graph of fewer operators; one of more has no room.
    #[test]
    fn a_plan_is_copied_into_the_room_of_another_or_made_there() {
        let mut rooms = [(); 2].map(|()| Plan::room(6).expect("memory"));
        let mut planner = Planner::room(6).expect("memory");
        let before = rooms.each_ref().map(Plan::places);
        let algorithms = (0..).map_while(Algorithm::from_step);
        let mut graphs: Vec<Graph> = algorithms
            .map(|algorithm| Graph::of_algorithm(algorithm, true))
            .collect();
        graphs.push(Graph::new(2, [], [1]).expect("a graph"));
        graphs.push(graphs[3].clone());
        for (n, graph) in graphs.iter().enumerate() {
            let plan = Plan::new(graph).expect("memory");
            let [copy, made] = &mut rooms;
            made.set_kappa(0.25);
            assert!(
                copy.copy_from(&plan) && planner.plan(graph, graph.operators(), made),
                "graph {n}"
            );
            assert_eq!([&*copy, &*made], [&plan; 2], "graph {n}");
            assert_eq!(rooms.each_ref().map(Plan::places), before, "graph {n}");
        }
        // One without room stays as it was.
        let mut bare = Plan::empty();
        assert!(!bare.copy_from(&rooms[0]) && !planner.plan(&graphs[0], 6, &mut bare));
        assert_eq!(bare, Plan::empty());
        let more = Graph::new(7, [], [6]).expect("a graph");
        let [_, made] = &mut rooms;
        let last = made.clone();
        let mut larger = Plan::room(7).expect("memory");
        assert!(!planner.plan(&more, 7, made) && !planner.plan(&more, 7, &mut larger));
        assert_eq!((&*made, larger.operators()), (&last, 0));
    }

    /// A plan holds no graph of so many operators for which one of its vectors is too short, as it would grow then.
    #[test]
    fn a_plan_with_room_has_it_in_every_vector() {
        assert!(Plan::room(4).expect("memory").has_room_for(4));
        let without = |narrow: fn(&mut Plan)| {
            let mut plan = Plan::room(4).expect("memory");
            narrow(&mut plan);
            plan.has_room_for(4)
        };
        let of_operators: [fn(&mut Plan); 7] = [
            |plan| plan.stages = Vec::with_capacity(3),
            |plan| plan.members = Vec::with_capacity(3),
            |plan| plan.sources = Vec::with_capacity(3),
            |plan| plan.runs = Vec::with_capacity(3),
            |plan| plan.carriers = Vec::with_capacity(3),
            |plan| plan.roles = Vec::with_capacity(3),
            |plan| plan.parts = Vec::with_capacity(3),
        ];
        let of_edges: [fn(&mut Plan); 2] = [
            |plan| plan.closing = Vec::with_capacity(15),
            |plan| plan.modulators = Vec::with_capacity(15),
        ];
        assert_eq!(of_operators.map(without), [false; 7]);
        assert_eq!(of_edges.map(without), [false; 2]);
    }

    /// Of every graph of three operators a loop closes by the feedback edges between its own operators, in the order of those
    /// that they leave and then of those that they enter, and by none that leads out of it; its operators come the highest
    /// first of those that hear none without a place; and whoever an operator modulates at once is none of its loop's.
    #[test]
    fn a_loop_closes_by_the_feedback_edges_between_its_operators() {
        let (mut planner, mut plan) = (Planner::room(3).expect("memory"), Plan::room(3).expect("memory"));
        let (mut loops, mut out) = (0, 0);
        for code in 0..3u32.pow(9) {
            let kind = |place: u32| {
                [None, Some(Kind::Modulation), Some(Kind::Feedback)]
                    [usize::try_from(code / 3u32.pow(place) % 3).expect("a few")]
            };
            let place = |place: u32| usize::try_from(place).expect("a few");
            let edges = (0..9).filter_map(|n| {
                Some(Edge {
                    from: place(n / 3),
                    to: place(n % 3),
                    kind: kind(n)?,
                })
            });
            // One whose loops modulations alone close is none.
            let Ok(graph) = Graph::new(3, edges, [0]) else { continue };
            assert!(planner.plan(&graph, 3, &mut plan));
            for stage in &plan.stages {
                let Stage::Feedback(stage) = stage else { continue };
                let own = plan.order(stage);
                for (place, k) in own.iter().enumerate() {
                    let (before, left) = own.split_at(place);
                    let waits = |k: usize| {
                        let heard = graph.edges_to(k).iter().filter(|edge| edge.kind == Kind::Modulation);
                        let mut heard = heard.filter(|edge| own.contains(&edge.from));
                        heard.any(|edge| !before.contains(&edge.from))
                    };
                    assert_eq!(left.iter().filter(|k| !waits(**k)).max(), Some(k), "{graph:?}: {own:?}");
                }
                for k in own {
                    let mut edges = graph.edges().iter().filter(|edge| edge.from == *k);
                    let modulates = edges.any(|edge| edge.kind == Kind::Modulation || !own.contains(&edge.to));
                    assert_eq!(plan.roles[*k].modulates, modulates, "{graph:?}: {k}");
                }
                let back = graph
                    .edges()
                    .iter()
                    .enumerate()
                    .filter(|(_, edge)| edge.kind == Kind::Feedback);
                let back = back.filter(|(_, edge)| own.contains(&edge.from));
                let (within, leading): (Vec<_>, Vec<_>) = back.partition(|(_, edge)| own.contains(&edge.to));
                let mut expected: Vec<(usize, usize, usize)> = within
                    .iter()
                    .map(|(place, edge)| (edge.from, edge.to, *place))
                    .collect();
                expected.sort_unstable();
                assert_eq!(
                    plan.closing(stage)
                        .iter()
                        .map(|own| (own.from, own.to, own.edge))
                        .collect::<Vec<_>>(),
                    expected,
                    "{graph:?}"
                );
                let mut sources: Vec<usize> = expected.iter().map(|own| own.0).collect();
                sources.dedup();
                assert_eq!(plan.sources(stage), sources, "{graph:?}");
                (loops, out) = (loops + 1, out + leading.len());
            }
        }
        assert!(loops > 5_000 && out > 1_000, "{loops} {out}");
    }

    /// The parts of the 32 algorithms, as many as the instruments' charts draw apart from one another, and of
    /// a graph with two loops that hear nothing of one another, which lie in one part all the same: no edge
    /// goes from one to another, and each one's stages follow one another.
    #[test]
    fn a_plan_s_parts_hear_nothing_of_one_another() {
        const APART: [usize; 32] = [
            2, 2, 2, 2, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 3, 3, 4, 3, 3, 3, 4, 4, 5, 6,
        ];
        let algorithms = (0..).map_while(Algorithm::from_step);
        let mut graphs: Vec<(Graph, usize)> = algorithms
            .zip(APART)
            .map(|(algorithm, apart)| (Graph::of_algorithm(algorithm, true), apart))
            .collect();
        let edge = |from, to, kind| Edge { from, to, kind };
        let edges = [
            edge(1, 0, Kind::Modulation),
            edge(1, 1, Kind::Feedback),
            edge(3, 2, Kind::Modulation),
            edge(3, 3, Kind::Feedback),
        ];
        graphs.push((Graph::new(5, edges, [0, 2, 4]).expect("a graph"), 2));
        assert_eq!(graphs.len(), 33);
        for (n, (graph, apart)) in graphs.iter().enumerate() {
            let plan = Plan::new(graph).expect("memory");
            assert_eq!(plan.parts.len(), *apart, "graph {n}");
            for edge in graph.edges() {
                assert_eq!(plan.roles[edge.from].part, plan.roles[edge.to].part, "graph {n}");
            }
            let mut next = 0;
            for (part, run) in plan.parts.iter().enumerate() {
                assert!(run.start == next && run.len > 0, "graph {n}");
                next += run.len;
                let own = plan.stages_of((part, part + 1));
                assert_eq!(own.len(), run.len);
                for stage in own {
                    let of = match stage {
                        Stage::Operator(k) => core::slice::from_ref(k),
                        Stage::Feedback(stage) => plan.order(stage),
                    };
                    assert!(of.iter().all(|k| plan.roles[*k].part == part), "graph {n}");
                }
            }
            assert_eq!(next, plan.stages.len());
        }
    }
}
