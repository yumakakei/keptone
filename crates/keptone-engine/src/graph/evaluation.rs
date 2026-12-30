// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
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
//! of every other loop, and those that it hears (§9.5, §9.6).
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

use keptone_math::room::empty;
use keptone_model::graph::{Graph, Kind};

use super::Component;
use crate::compile::FeedbackEdge;

/// A modulator of an operator: the operator whose output adds to its phase, and
/// whether the edge is its stage's feedback edge, whose term the stage's model
/// gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Modulator {
    /// The operator that modulates.
    from: usize,
    /// Whether the edge is the feedback edge of the stage that it lies in.
    feedback: bool,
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
    /// Its entries of a vector, none where it lies beyond the vector.
    fn of<T>(self, values: &[T]) -> &[T] {
        let from = values.get(self.start..).unwrap_or(&[]);
        from.get(..self.len).unwrap_or(&[])
    }
}

/// A step of a sample's evaluation: one strongly connected component.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// An operator on no loop.
    Operator(usize),
    /// A self-loop, or a loop through several operators closed by one
    /// feedback edge (MATH §9.6).
    Feedback(Loop),
    /// Operators on loops that no model here solves, a component closed by
    /// more than one feedback edge or by none, which none of the DX7's
    /// algorithms has (MATH §8.1): they give nothing until user graphs come
    /// (DESIGN §16, M8b). Its operators are a run of the plan's members.
    Silent(Run),
}

/// A feedback stage: its operators in their order of evaluation, a run of the
/// plan's members, each after its modulators but the feedback edge's, the
/// operator that the edge enters, which indexes the stage's memory, the one
/// that it leaves, whose output yᵇ feeds back, and the edge's κ.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Loop {
    /// The stage's operators in their order of evaluation.
    order: Run,
    /// The operator that the feedback edge enters.
    to: usize,
    /// The operator that it leaves.
    from: usize,
    /// The edge's κ.
    kappa: f64,
}

/// The least operator of those that each operator of a graph hangs together with: that hear one another, however
/// far off, or lie on loops, given by the operators that their closing edges join, since the steps of all
/// loops are taken together.
fn hanging_together(graph: &Graph, loops: &[(usize, usize)]) -> Vec<usize> {
    let heard = graph.edges().iter().map(|edge| (edge.from, edge.to));
    let looped = loops.windows(2).map(|loops| (loops[0].1, loops[1].1));
    let joined: Vec<(usize, usize)> = heard.chain(looped).collect();
    let mut least: Vec<usize> = (0..graph.operators()).collect();
    let mut changes = true;
    while changes {
        changes = false;
        for &(a, b) in &joined {
            let of_both = least[a].min(least[b]);
            changes |= least[a] != of_both || least[b] != of_both;
            (least[a], least[b]) = (of_both, of_both);
        }
    }
    least
}

/// What an operator is to the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Role {
    /// Whether the voice's output has it.
    carries: bool,
    /// Whether another hears it, or it itself, but for a stage's feedback edge.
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
    /// The operators of the feedback and silent stages, each stage's a run.
    members: Vec<usize>,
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
}

impl Clone for Plan {
    fn clone(&self) -> Self {
        Self {
            stages: copied(&self.stages, self.stages.capacity()),
            members: copied(&self.members, self.members.capacity()),
            modulators: copied(&self.modulators, self.modulators.capacity()),
            runs: copied(&self.runs, self.runs.capacity()),
            carriers: copied(&self.carriers, self.carriers.capacity()),
            roles: copied(&self.roles, self.roles.capacity()),
            parts: copied(&self.parts, self.parts.capacity()),
        }
    }
}

impl Plan {
    /// The plan of a graph, its components in their order of evaluation
    /// (`super::components`) and its feedback edges with their κ (MATH §9.1): a
    /// self-loop is a stage of one operator, and a loop through several operators a
    /// stage where one feedback edge closes it and its other edges leave no loop;
    /// another loop is silent. A self-loop's edge that is no feedback edge, which no
    /// algorithm has, is one of κ = 1, a modulation of unit gain.
    #[must_use]
    pub fn new(graph: &Graph, components: &[Component], feedback: &[FeedbackEdge]) -> Self {
        let kappa = |from: usize, to: usize| {
            feedback
                .iter()
                .find(|edge| edge.from == from && edge.to == to)
                .map_or(1.0, |edge| edge.kappa)
        };
        let mut stages = Vec::with_capacity(components.len());
        let mut members = Vec::new();
        let mut closing = Vec::new();
        let run = |operators: &[usize], members: &mut Vec<usize>| {
            let start = members.len();
            members.extend_from_slice(operators);
            Run {
                start,
                len: operators.len(),
            }
        };
        for component in components {
            stages.push(match component {
                Component::Operator(k) => Stage::Operator(*k),
                Component::SelfLoop(k) => {
                    closing.push((*k, *k));
                    Stage::Feedback(Loop {
                        order: run(&[*k], &mut members),
                        to: *k,
                        from: *k,
                        kappa: kappa(*k, *k),
                    })
                }
                Component::Loop(operators) => match loop_order(graph, operators) {
                    Some((order, from, to)) => {
                        closing.push((from, to));
                        Stage::Feedback(Loop {
                            order: run(&order, &mut members),
                            to,
                            from,
                            kappa: kappa(from, to),
                        })
                    }
                    None => Stage::Silent(run(operators, &mut members)),
                },
            });
        }
        let count = graph.operators();
        let mut modulators = Vec::new();
        let mut runs = Vec::with_capacity(count);
        for k in 0..count {
            let start = modulators.len();
            modulators.extend(graph.edges_to(k).iter().map(|edge| Modulator {
                from: edge.from,
                feedback: closing.contains(&(edge.from, edge.to)),
            }));
            runs.push(Run {
                start,
                len: modulators.len() - start,
            });
        }
        let heard = |k: usize| {
            modulators
                .iter()
                .any(|modulator| modulator.from == k && !modulator.feedback)
        };
        let least = hanging_together(graph, &closing);
        let of = |stage: &Stage| match stage {
            Stage::Operator(k) => least[*k],
            Stage::Feedback(stage) => least[stage.to],
            Stage::Silent(operators) => operators.of(&members).first().map_or(0, |k| least[*k]),
        };
        // Each part's stages stay in their order.
        stages.sort_by_key(of);
        let (mut parts, mut part) = (Vec::with_capacity(stages.len()), vec![0; count]);
        for run in stages.chunk_by(|a, b| of(a) == of(b)) {
            let start = parts.last().map_or(0, |run: &Run| run.start + run.len);
            for k in (0..count).filter(|k| least[*k] == of(&run[0])) {
                part[k] = parts.len();
            }
            parts.push(Run { start, len: run.len() });
        }
        let role = |k: usize| Role {
            carries: graph.carriers().contains(&k),
            modulates: heard(k),
            part: part[k],
        };
        Self {
            stages,
            members,
            roles: (0..count).map(role).collect(),
            parts,
            modulators,
            runs,
            carriers: graph.carriers().to_vec(),
        }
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
            modulators: Vec::new(),
            runs: Vec::new(),
            carriers: Vec::new(),
            roles: Vec::new(),
            parts: Vec::new(),
        }
    }

    /// Whether its room holds another plan: no vector of the other longer than
    /// its own room.
    #[must_use]
    pub fn has_room_for(&self, other: &Self) -> bool {
        other.stages.len() <= self.stages.capacity()
            && other.members.len() <= self.members.capacity()
            && other.modulators.len() <= self.modulators.capacity()
            && other.runs.len() <= self.runs.capacity()
            && other.carriers.len() <= self.carriers.capacity()
            && other.roles.len() <= self.roles.capacity()
            && other.parts.len() <= self.parts.capacity()
    }

    /// Takes it back to [`Plan::room`]'s: no graph, its room kept.
    pub fn clear(&mut self) {
        let Self {
            stages,
            members,
            modulators,
            runs,
            carriers,
            roles,
            parts,
        } = self;
        stages.clear();
        members.clear();
        modulators.clear();
        runs.clear();
        carriers.clear();
        roles.clear();
        parts.clear();
    }

    /// Copies another plan into its own room, neither allocating nor freeing
    /// memory, and tells whether it did: false, and nothing copied, where its
    /// room does not hold the other ([`Plan::has_room_for`]).
    pub fn copy_from(&mut self, other: &Self) -> bool {
        if !self.has_room_for(other) {
            return false;
        }
        self.stages.clear();
        self.stages.extend_from_slice(&other.stages);
        self.members.clear();
        self.members.extend_from_slice(&other.members);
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
        true
    }

    /// Gives every feedback stage's edge a κ (MATH §9.1, §9.6), at once.
    pub fn set_kappa(&mut self, kappa: f64) {
        for stage in &mut self.stages {
            if let Stage::Feedback(stage) = stage {
                stage.kappa = kappa;
            }
        }
    }

    /// The operators that modulate an operator, ascending, but for the one whose output a
    /// feedback stage feeds back to it.
    pub fn modulators(&self, operator: usize) -> impl Iterator<Item = usize> + '_ {
        self.modulators_of(operator)
            .iter()
            .filter(|modulator| !modulator.feedback)
            .map(|modulator| modulator.from)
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

    /// Operator k's modulators, ascending.
    fn modulators_of(&self, k: usize) -> &[Modulator] {
        self.runs.get(k).map_or(&[], |run| run.of(&self.modulators))
    }

    /// The number of its operators, which a voice's outputs and its memory
    /// hold.
    #[must_use]
    pub fn operators(&self) -> usize {
        self.runs.len()
    }

    /// Gives, by the operator that each one's feedback edge enters, its loops whose component, its
    /// operators and its feedback edge, the old plan does not have: those whose feedback starts
    /// anew where a voice that sounds takes this plan in place of the old (MATH §8.3).
    pub fn changed(&self, old: &Plan, mut renew: impl FnMut(usize)) {
        for stage in &self.stages {
            if let Stage::Feedback(stage) = stage
                && !kept(old, self, stage)
            {
                renew(stage.to);
            }
        }
    }
}

/// The operators that a loop's operators run through, in an order in which
/// each comes after its modulators but the feedback edge's, with the feedback
/// edge's ends: none where the loop is closed by more than one feedback edge,
/// or by none, or where its other edges leave a loop.
fn loop_order(graph: &Graph, operators: &[usize]) -> Option<(Vec<usize>, usize, usize)> {
    let inside = |k: usize| operators.binary_search(&k).is_ok();
    let mut closing = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == Kind::Feedback && inside(edge.from) && inside(edge.to));
    let edge = closing.next()?;
    if closing.next().is_some() {
        return None;
    }
    let (from, to) = (edge.from, edge.to);
    // Kahn's order over the loop's other edges, the highest operator first
    // among those whose modulators are all placed, as the components are.
    let mut order = Vec::with_capacity(operators.len());
    let mut placed = vec![false; operators.len()];
    while order.len() < operators.len() {
        let (index, &k) = operators.iter().enumerate().rev().find(|&(index, &k)| {
            !placed[index]
                && graph
                    .edges_to(k)
                    .iter()
                    .filter(|modulator| inside(modulator.from) && (modulator.from, modulator.to) != (from, to))
                    .all(|modulator| order.contains(&modulator.from))
        })?;
        placed[index] = true;
        order.push(k);
    }
    Some((order, from, to))
}

/// Whether an old plan has a stage of a new plan's: a feedback stage of the
/// same feedback edge on the same operators (MATH §8.3).
fn kept(old: &Plan, new: &Plan, stage: &Loop) -> bool {
    old.stages.iter().any(|before| {
        matches!(before, Stage::Feedback(before)
            if before.to == stage.to
                && before.from == stage.from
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

    use super::super::components;
    use super::Plan;
    use crate::compile::FeedbackEdge;

    impl Plan {
        /// Where each of its vectors lies in memory, and its room.
        pub(crate) fn places(&self) -> [(usize, usize); 7] {
            [
                (self.stages.as_ptr().addr(), self.stages.capacity()),
                (self.members.as_ptr().addr(), self.members.capacity()),
                (self.modulators.as_ptr().addr(), self.modulators.capacity()),
                (self.runs.as_ptr().addr(), self.runs.capacity()),
                (self.carriers.as_ptr().addr(), self.carriers.capacity()),
                (self.roles.as_ptr().addr(), self.roles.capacity()),
                (self.parts.as_ptr().addr(), self.parts.capacity()),
            ]
        }
    }

    /// The plans of the 32 algorithms, copied one after another into the room of one: each
    /// as it is, every vector where it was in memory with the room that it had.
    #[test]
    fn a_plan_is_copied_into_the_room_of_another() {
        let mut room = Plan::room(6).expect("memory");
        let before = room.places();
        for algorithm in (0..).map_while(Algorithm::from_step) {
            let graph = Graph::of_algorithm(algorithm, true);
            let plan = Plan::new(&graph, &components(&graph), &[]);
            assert!(room.copy_from(&plan), "{algorithm:?}");
            assert_eq!(room, plan, "{algorithm:?}");
            assert_eq!(room.places(), before, "{algorithm:?}");
        }
        // One without room stays as it was.
        let mut bare = Plan::empty();
        assert!(!bare.copy_from(&room));
        assert_eq!(bare, Plan::empty());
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
            let feedback = graph.edges().iter().filter(|edge| edge.kind == Kind::Feedback);
            let feedback: Vec<FeedbackEdge> = feedback
                .map(|edge| FeedbackEdge {
                    from: edge.from,
                    to: edge.to,
                    kappa: 1.0,
                })
                .collect();
            let plan = Plan::new(graph, &components(graph), &feedback);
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
                        super::Stage::Operator(k) => core::slice::from_ref(k),
                        super::Stage::Feedback(stage) => plan.order(stage),
                        super::Stage::Silent(operators) => operators.of(&plan.members),
                    };
                    assert!(of.iter().all(|k| plan.roles[*k].part == part), "graph {n}");
                }
            }
            assert_eq!(next, plan.stages.len());
        }
    }
}
