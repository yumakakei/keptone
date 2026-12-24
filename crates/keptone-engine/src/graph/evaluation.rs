// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A voice's operators at an engine sample (docs/MATH.md §1, §8.2, §9):
//! its graph's strongly connected components in their order of evaluation,
//! an operator on no loop by y = g sin 2π(θ + μ), and a self-loop and a loop
//! through several operators by the model that `feedback.model` names (§9.6,
//! §9.7); and the sum of the carriers' outputs.
//!
//! A sample is evaluated in two steps. [`Plan::integrate`] takes the lags of
//! the relaxation over the sample, by the laws that held over it, from what
//! the voice records of it ([`Sampled`]): θ and g at its two ends and at the
//! instants of each feedback stage's substeps, whose count [`Plan::lags`]
//! gives; then the sample's events act (MATH §0.3); and [`Plan::output`] gives
//! the operators' outputs at the sample's instant, θ, g and κ taken there. What the feedback keeps from sample to sample is
//! a [`Memory`], which a voice takes when the engine is prepared; neither
//! step allocates. A plan keeps its stages, their operators and the
//! operators' modulators in flat vectors, so that a voice can copy its part's
//! into one whose room it took when the engine was prepared
//! ([`Plan::room`], [`Plan::copy_from`]), as it keeps the graph that it
//! started with under `graph.algorithm_scope = voice` (MATH §8.3).
//!
//! An operator's μ adds its modulators' outputs in the ascending order of
//! their operators, and the carriers' sum adds theirs in that order too, so
//! that each sum's order is fixed (MATH §8.2); a feedback edge's term is κ
//! times the value that its model feeds back. tests/evaluation.rs measures the
//! outputs of every algorithm against their exact values at binary64 inputs
//! (`scripts/evaluation_references.py`), within the bounds that the functions
//! here and in `crate::feedback` document.

mod run;

use std::f64::consts::TAU;

use keptone_math::kapteyn::Table;
use keptone_math::room::{empty, filled};
use keptone_math::{MinMax, cos2pi, sin2pi};
use keptone_model::graph::{Graph, Kind};

use super::Component;
use crate::binary64::{count_f64, finite};
use crate::compile::FeedbackEdge;
use crate::configuration::{Feedback, FeedbackModel};
use crate::feedback::{self, Band, Fed, Relaxed};
use crate::jet::Jet;
use crate::pieces::copied;
use crate::positions::{Side, Way};
use crate::time::Instant;

pub use run::{Matrix, Rows, Substep};

/// A feedback stage's lag of the relaxation over an engine sample (MATH §9.6):
/// τ, at the larger of the stage's loop gains' magnitudes at the sample's two
/// ends, and the substeps' count, `feedback.max_substeps` at most times
/// `feedback.substep_factor`; 0 substeps where τ is 0.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Lag {
    /// τ in seconds.
    pub tau: f64,
    /// The substeps' count.
    pub steps: u64,
}

/// What a voice records of an engine sample for the relaxation (MATH §9.6),
/// by the laws that held over the sample: its operators' θ in turns and gains
/// g at the sample's two ends, by their indices, each feedback stage's
/// [`Lag`], in the order of [`Plan::feedback_stages`], and each stage's
/// operators' θ and g at its substeps' instants within the sample, j/m of it
/// for j from 1 to m − 1, m its substeps' count, the stages in turn, each
/// stage's instants in turn and its operators in its order at each.
#[derive(Debug, Clone, Copy)]
pub struct Sampled<'a> {
    /// The sample's start.
    pub from: Instant,
    /// θ and g there, the instant before the sample's own.
    pub start: &'a [(f64, f64)],
    /// At its end, its own instant, before its events.
    pub end: &'a [(f64, f64)],
    /// Each feedback stage's lag.
    pub lags: &'a [Lag],
    /// The stages' operators' θ and g at their substeps' instants.
    pub substeps: &'a [(f64, f64)],
}

/// What a self-loop's band-limited form takes at an instant (MATH §9.5): the
/// table of the Kapteyn coefficients, room for an instant's coefficients, and
/// an operator's frequency there in cycles an engine sample, by its index,
/// which the form asks for only where it may apply.
pub struct Series<'a> {
    /// The table of the coefficients.
    pub table: &'a Table,
    /// Room for an instant's coefficients, the table's terms at most.
    pub room: &'a mut [f64],
    /// An operator's frequency at the instant in cycles an engine sample.
    pub frequency: &'a dyn Fn(usize) -> f64,
}

impl core::fmt::Debug for Series<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Series")
            .field("table", &self.table)
            .field("room", &self.room.len())
            .finish_non_exhaustive()
    }
}

/// What a self-loop's band-limited form takes for its jets (MATH §9.5, §10.2):
/// the table of the Kapteyn coefficients and room for an instant's
/// coefficients, the table's terms at most.
pub struct Kapteyn<'a> {
    /// The table of the coefficients.
    pub table: &'a Table,
    /// Room for an instant's coefficients.
    pub room: &'a mut [f64],
}

impl core::fmt::Debug for Kapteyn<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Kapteyn")
            .field("table", &self.table)
            .field("room", &self.room.len())
            .finish()
    }
}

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
        self.start
            .checked_add(self.len)
            .and_then(|end| values.get(self.start..end))
            .unwrap_or(&[])
    }
}

/// A step of a sample's evaluation: one strongly connected component.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// An operator on no loop.
    Operator(usize),
    /// A self-loop, or a loop through several operators closed by one
    /// feedback edge (MATH §9.7).
    Feedback(Loop),
    /// Operators on loops that no model here solves, a component closed by
    /// more than one feedback edge or by none, which none of the DX7's
    /// algorithms has (MATH §8.1): they give nothing until user graphs come
    /// (DESIGN §16, M8b). Its operators are a run of the plan's members.
    Silent(Run),
}

/// What a loop feeds back at an instant, as its voice knows it there (MATH §9.6,
/// §9.7, §10.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Returned {
    /// The relaxation's Y or the recurrence's mean there, or the value from which a
    /// loop's delay-free solution is looked for.
    pub value: f64,
    /// Whether the relaxation lags there, as over the sample that ends there or
    /// holds it, none for a memory renewed there, which its loop gain there says.
    pub lagging: Option<bool>,
}

/// A self-loop's output as a jet by its band-limited form (MATH §9.5, §10.2), from
/// that by its delay-free solution, its θ, its g and its β, at the frequency that its
/// phase moves at, whose logarithm is taken to go on along a line: the value as
/// [`Plan::output`] takes it.
fn band_limited(solution: Jet, (phase, gain, beta): (Jet, Jet, Jet), band: &Band, series: &mut Kapteyn<'_>) -> Jet {
    let quickening = finite(finite(phase.curvature * phase.curvature) / phase.slope);
    let frequency = Jet {
        value: phase.slope,
        slope: phase.curvature,
        curvature: if phase.slope == 0.0 { 0.0 } else { quickening },
    };
    let value = feedback::band_limited(
        solution.value,
        phase.value,
        gain.value,
        beta.value,
        phase.slope,
        band,
        series.table,
        series.room,
    );
    feedback::band_limited_jet((value, solution), phase, (gain, beta), frequency, band, series.table)
}

/// The working room of a graph's jets, a number or a jet for each operator.
#[derive(Debug, Clone)]
pub struct Room {
    /// The operators' outputs.
    scratch: Vec<f64>,
    /// Their slopes in the value fed back.
    slopes: Vec<f64>,
    /// Their outputs' jets as the carriers' sum takes them ([`Jet::sines`]).
    carried: Vec<Jet>,
}

impl Room {
    /// Room for so many operators, none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            scratch: filled(operators, 0.0)?,
            slopes: filled(operators, 0.0)?,
            carried: filled(operators, Jet::ZERO)?,
        })
    }
}

/// How the value that a loop feeds back moves on a side of an instant.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    /// With the loop's output, its delay-free solution.
    Solved,
    /// Toward the loop's output by a lag of so many samples.
    Lagged(f64),
    /// Not at all.
    Held,
}

/// Whether a feedback stage is a self-loop whose value is its delay-free
/// solution, for which its band-limited form may stand (§9.5), and the law by
/// which the value that it feeds back moves from there.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Solving {
    /// Such a self-loop.
    Solution(Law),
    /// Any other loop: one of several operators, one at κ = 0, or one whose
    /// output keeps the value that its memory returns.
    Other,
}

/// A feedback stage: its operators in their order of evaluation, a run of the
/// plan's members, each after its modulators but the feedback edge's, the
/// operator that the edge enters, which indexes the stage's memory, the one
/// that it leaves, whose output yᵇ feeds back, and the edge's κ, in a plan the one to
/// which it goes and in a stage at an instant ([`Plan::stage_at`]) the one there.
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
    /// The way of each feedback edge's κ, by the operator that it enters (MATH §9.1): at rest
    /// but where a change of its patch gave a voice's plan another ([`Plan::succeed`]).
    ways: Vec<Way>,
    /// The length of the ways in samples.
    length: f64,
}

impl Clone for Plan {
    fn clone(&self) -> Self {
        Self {
            stages: copied(&self.stages, self.stages.capacity()),
            members: copied(&self.members, self.members.capacity()),
            modulators: copied(&self.modulators, self.modulators.capacity()),
            runs: copied(&self.runs, self.runs.capacity()),
            carriers: copied(&self.carriers, self.carriers.capacity()),
            ways: copied(&self.ways, self.ways.capacity()),
            length: self.length,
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
        let mut ways = vec![Way::still(0.0); count];
        for stage in &stages {
            if let Stage::Feedback(stage) = stage
                && let Some(way) = ways.get_mut(stage.to)
            {
                *way = Way::still(stage.kappa);
            }
        }
        Self {
            stages,
            members,
            modulators,
            runs,
            carriers: graph.carriers().to_vec(),
            ways,
            length: 0.0,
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
        plan.ways = empty(operators)?;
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
            ways: Vec::new(),
            length: 0.0,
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
            && other.ways.len() <= self.ways.capacity()
    }

    /// Takes it back to [`Plan::room`]'s: no graph, its room kept.
    pub fn clear(&mut self) {
        let Self {
            stages,
            members,
            modulators,
            runs,
            carriers,
            ways,
            length,
        } = self;
        stages.clear();
        members.clear();
        modulators.clear();
        runs.clear();
        carriers.clear();
        ways.clear();
        *length = 0.0;
    }

    /// Copies another plan into its own room, neither allocating nor freeing
    /// memory, and tells whether it did: false, and nothing copied, where its
    /// room does not hold the other ([`Plan::has_room_for`]).
    pub fn copy_from(&mut self, other: &Self) -> bool {
        let fits = self.has_room_for(other);
        if fits {
            self.copy_graph(other);
            self.copy_ways(other);
        }
        fits
    }

    /// Copies another plan's graph into its own room, which holds it.
    fn copy_graph(&mut self, other: &Self) {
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
    }

    /// Copies the ways of another plan's κ into its own room, which holds them.
    pub(crate) fn copy_ways(&mut self, other: &Self) {
        self.ways.clear();
        self.ways.extend_from_slice(&other.ways);
        self.length = other.length;
    }

    /// Takes a new graph in the place of an old one at an instant, neither allocating nor
    /// freeing memory: its ways being those of the old graph's κ, the κ of a feedback edge
    /// whose component the new graph keeps ([`Plan::changed`]) goes from where it is there to
    /// the new graph's in a straight line over so many samples (MATH §7.1, §9.1), and every
    /// other is the new graph's at once. False, and nothing taken, where its room does not
    /// hold the new graph.
    pub fn succeed(&mut self, (old, new): (&Self, &Self), at: Instant, length: f64) -> bool {
        let fits = self.has_room_for(new);
        if fits {
            self.copy_graph(new);
            self.length = length;
            self.ways.truncate(new.ways.len());
            for (k, way) in new.ways.iter().enumerate() {
                let goes =
                    |stage: &Stage| matches!(stage, Stage::Feedback(stage) if stage.to == k && kept(old, new, stage));
                match self.ways.get_mut(k) {
                    Some(own) if new.stages.iter().any(goes) => own.turn(at, way.target(), length),
                    Some(own) => *own = *way,
                    None => self.ways.push(*way),
                }
            }
        }
        fits
    }

    /// Gives every feedback stage's edge a κ (MATH §9.1, §9.7), at once.
    pub fn set_kappa(&mut self, kappa: f64) {
        for stage in &mut self.stages {
            if let Stage::Feedback(stage) = stage {
                stage.kappa = kappa;
                if let Some(way) = self.ways.get_mut(stage.to) {
                    *way = Way::still(kappa);
                }
            }
        }
    }

    /// A feedback stage as it is at an instant, its κ the one there.
    fn stage_at(&self, stage: &Loop, at: Instant) -> Loop {
        Loop {
            kappa: self.way(stage).at(at, self.length),
            ..*stage
        }
    }

    /// A stage's κ at the i-th of a sample's m substeps' instants from the sample's start.
    fn kappa_within(&self, stage: &Loop, from: Instant, (index, steps): (u64, u64)) -> f64 {
        let at = from.after(count_f64(index) / count_f64(steps));
        self.stage_at(stage, at.unwrap_or(from)).kappa
    }

    /// The way of a stage's κ.
    fn way(&self, stage: &Loop) -> Way {
        self.ways.get(stage.to).copied().unwrap_or(Way::still(stage.kappa))
    }

    /// The ends of the ways of its κ after an instant, each where one comes to rest there.
    fn ends(&self, from: Instant) -> impl Iterator<Item = Instant> + '_ {
        let ends = self.ways.iter().filter_map(|way| way.end(self.length));
        ends.filter(move |&end| end > from)
    }

    /// The first instant after another at which one of its κ comes to rest, none where none
    /// moves then.
    #[must_use]
    pub fn next_end(&self, from: Instant) -> Option<Instant> {
        self.ends(from)
            .reduce(|first, end| if end < first { end } else { first })
    }

    /// The feedback edges that its stages solve and the κ that each has at an instant, in the
    /// stages' order.
    pub fn feedback_edges(&self, at: Instant) -> impl Iterator<Item = FeedbackEdge> + '_ {
        self.stages.iter().filter_map(move |stage| match stage {
            Stage::Feedback(stage) => Some(FeedbackEdge {
                from: stage.from,
                to: stage.to,
                kappa: self.stage_at(stage, at).kappa,
            }),
            Stage::Operator(_) | Stage::Silent(_) => None,
        })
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

    /// Its feedback stages' operators, each stage's in the order in which the
    /// stage evaluates them, the stages in their order: the operators whose θ
    /// and g a voice records at each stage's substeps (MATH §9.6).
    pub fn feedback_stages(&self) -> impl Iterator<Item = &[usize]> {
        self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage) => Some(self.order(stage)),
            Stage::Operator(_) | Stage::Silent(_) => None,
        })
    }

    /// The operators whose frequency the band-limited form of a self-loop can
    /// take at an instant (MATH §9.5), with the κ to which the self-loop's goes: each
    /// self-loop's, where nothing else modulates its operator and its κ is not
    /// 0, nor goes there from 0, in the stages' order. The form takes the frequency where the loop
    /// gain, at most `feedback.beta_clamp` in magnitude under `clamp`, lies
    /// below `feedback.series_beta_max` in magnitude.
    pub fn series_operators(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage)
                if !self.way(stage).is_zero() && self.order(stage).len() == 1 && self.unmodulated(stage.to) =>
            {
                Some((stage.to, stage.kappa))
            }
            Stage::Feedback(_) | Stage::Operator(_) | Stage::Silent(_) => None,
        })
    }

    /// Marks in `renewed`, by the operator that each stage's feedback edge
    /// enters, the stages of this plan whose component, its operators and its
    /// feedback edge, the old plan does not have: those whose memory starts
    /// anew where a voice that sounds takes this plan in place of the old
    /// (MATH §8.3), as [`Memory::renew_changed`] renews them. The others' marks
    /// stay as they were.
    pub fn changed(&self, old: &Plan, renewed: &mut [bool]) {
        for stage in &self.stages {
            let Stage::Feedback(stage) = stage else {
                continue;
            };
            if !kept(old, self, stage)
                && let Some(mark) = renewed.get_mut(stage.to)
            {
                *mark = true;
            }
        }
    }

    /// The lag of each feedback stage over the engine sample from an instant whose operators'
    /// θ and g at its two ends are `start` and `end`, by their indices (MATH
    /// §9.6, §9.7), into `lags` in the order of [`Plan::feedback_stages`], as
    /// many as it has room for: τ at the larger of the stage's loop gain's
    /// magnitudes at the two ends, B of §9.7, β for a self-loop
    /// ([`feedback::lag`]), and where τ is above 0 the substeps' count
    /// ([`feedback::substeps`], `feedback.max_substeps` at most, 1 at least)
    /// times `feedback.substep_factor`. Every stage's, whether its memory is
    /// renewed or not; nothing where `start` or `end` holds fewer operators
    /// than the plan.
    pub fn lags(
        &self,
        from: Instant,
        [start, end]: [&[(f64, f64)]; 2],
        settings: &Feedback,
        sample_rate: f64,
        lags: &mut [Lag],
    ) {
        if start.len() < self.operators() || end.len() < self.operators() {
            return;
        }
        let stages = self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage) => Some(stage),
            Stage::Operator(_) | Stage::Silent(_) => None,
        });
        for (stage, lag) in stages.zip(lags.iter_mut()) {
            let to = from.after(1.0).unwrap_or(from);
            let ends = [from, to].map(|at| self.stage_at(stage, at));
            *lag = self.lag(&ends, [start, end], settings, sample_rate);
        }
    }

    /// A feedback stage's lag over an engine sample ([`Plan::lags`]) from what it is at the
    /// sample's two ends and its operators' θ and g there.
    fn lag(&self, ends: &[Loop; 2], values: [&[(f64, f64)]; 2], settings: &Feedback, sample_rate: f64) -> Lag {
        let [start, end] = [0, 1].map(|n| self.gain(&ends[n], |k| values[n][k].1).abs());
        lag_between([start, end], settings, sample_rate)
    }

    /// The lags of the relaxation over an engine sample (MATH §9.6, §9.7),
    /// by the laws that held over it, from what its voice recorded of it,
    /// `sampled`: each feedback stage's τ and substeps as [`Plan::lags`] gives
    /// them, its operators' θ and g at each substep's instant, and at the
    /// sample's two ends, from 0, the instant before, to 1, the sample's own.
    /// `before` holds the operators' outputs at the instant before, at which a
    /// stage's modulators outside it, which none of the DX7's algorithms has
    /// (§8.1), are held over the substeps; user graphs (M8b) will take them at
    /// the substeps' instants. Nothing under the other models, which keep no
    /// lag, nor for a renewed memory, whose voice starts at the next output's
    /// instant, nor where the memory, `before` or the record holds fewer
    /// operators or stages than the plan; and each substep's root by
    /// `crate::feedback`'s Newton iteration within its bracket.
    pub fn integrate(
        &self,
        memory: &mut Memory,
        sampled: &Sampled<'_>,
        before: &[f64],
        settings: &Feedback,
        sample_rate: f64,
    ) {
        let count = self.operators();
        let held = memory.holds(count) && before.len() >= count;
        let recorded = sampled.start.len() >= count && sampled.end.len() >= count;
        if settings.model != FeedbackModel::Relaxation || !held || !recorded {
            return;
        }
        let stages = self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage) => Some(stage),
            Stage::Operator(_) | Stage::Silent(_) => None,
        });
        let mut first = 0_usize;
        for (n, stage) in stages.enumerate() {
            let Some(&lag) = sampled.lags.get(n) else {
                return;
            };
            let order = self.order(stage);
            // Its operators' values at its substeps' instants.
            let span = usize::try_from(lag.steps.saturating_sub(1))
                .ok()
                .and_then(|instants| instants.checked_mul(order.len()));
            let Some(last) = span.and_then(|span| first.checked_add(span)) else {
                return;
            };
            let Some(values) = sampled.substeps.get(first..last) else {
                return;
            };
            first = last;
            let mut instants = values.chunks_exact(order.len().max(1));
            self.integrate_stage(
                stage,
                memory,
                lag,
                [sampled.start, sampled.end],
                before,
                (sampled.from, settings, sample_rate),
                |_, _, out| {
                    if let Some(instant) = instants.next() {
                        out[..instant.len()].copy_from_slice(instant);
                    }
                },
            );
        }
    }

    /// A feedback stage's Y taken over the engine sample from an instant
    /// ([`Plan::integrate`]) from the operators' θ and g at its two ends and their outputs at its start, by its
    /// lag there; its operators' θ and g at the i-th of its substeps' instants, i
    /// from 1 on, given in their order by `within`.
    #[expect(
        clippy::too_many_arguments,
        reason = "a stage's integration takes all that it depends on"
    )]
    fn integrate_stage(
        &self,
        stage: &Loop,
        memory: &mut Memory,
        Lag { tau, steps }: Lag,
        [start, end]: [&[(f64, f64)]; 2],
        before: &[f64],
        (start_at, settings, sample_rate): (Instant, &Feedback, f64),
        mut within: impl FnMut(u64, &[usize], &mut [(f64, f64)]),
    ) {
        let count = self.operators();
        let Memory {
            lagged,
            fresh,
            lagging,
            scratch,
            slopes,
            from,
            to,
            instant,
            ..
        } = memory;
        let entered = stage.to;
        if fresh[entered] {
            return;
        }
        lagging[entered] = tau > 0.0;
        if tau <= 0.0 {
            return;
        }
        let order = self.order(stage);
        let a = finite(1.0 / (2.0 * tau * sample_rate * count_f64(steps)));
        scratch[..count].copy_from_slice(&before[..count]);
        from[..count].copy_from_slice(&start[..count]);
        // The stage at the j-th substep's end.
        let there = |j: u64| Loop {
            kappa: self.kappa_within(stage, start_at, (j, steps)),
            ..*stage
        };
        let mut value = self.standing(&there(0), lagged[entered], from, scratch, slopes);
        for j in 1..=steps {
            if j >= steps {
                to[..count].copy_from_slice(&end[..count]);
            } else {
                // The stage's own operators alone: the others are not read.
                within(j, order, &mut instant[..order.len()]);
                for (&k, &value) in order.iter().zip(instant.iter()) {
                    to[k] = value;
                }
            }
            value = self.relaxed(&there(j), (value, a), to, settings, scratch, slopes);
            core::mem::swap(from, to);
        }
        lagged[entered] = value.lagged;
    }

    /// Where the relaxation of a stage stands at an instant from its Y there, its
    /// operators' θ and g by their indices there, the operators outside the stage taken
    /// from the scratch.
    fn standing(
        &self,
        stage: &Loop,
        lagged: f64,
        at: &[(f64, f64)],
        scratch: &mut [f64],
        slopes: &mut [f64],
    ) -> Relaxed {
        Relaxed {
            lagged,
            output: self.chain(stage, stage.kappa, lagged, |k| at[k], scratch, slopes).value,
        }
    }

    /// Where it stands at the end of a substep (MATH §9.6) from where it stood at the
    /// substep's start, a the substep over twice its lag, and its stage's operators' θ
    /// and g by their indices at the end, those outside it as in [`Plan::standing`].
    fn relaxed(
        &self,
        stage: &Loop,
        (value, a): (Relaxed, f64),
        to: &[(f64, f64)],
        settings: &Feedback,
        scratch: &mut [f64],
        slopes: &mut [f64],
    ) -> Relaxed {
        let (kappa, most) = (stage.kappa, settings.max_iterations);
        if let &[k] = self.order(stage) {
            let (phase, gain) = to[k];
            let phase = finite(phase + self.modulation(k, scratch, 0.0, 0.0));
            return feedback::own_trapezoid(value, a, (phase, gain), kappa, most);
        }
        let bound = to[stage.from].1;
        feedback::trapezoid(value, a, bound, kappa, most, |fed| {
            self.chain(stage, kappa, fed, |k| to[k], scratch, slopes)
        })
    }

    /// Each feedback stage's Y at an instant inside the sample that `sampled`
    /// records, so many samples into it, for the jets there (MATH §9.6, §10.2): by
    /// the substeps that [`Plan::integrate`] takes up to the last that ends at or
    /// before the instant, from the one up to which an earlier instant took them,
    /// and by one from there to the instant, at the operators' θ and g just before
    /// it, `there`; Y itself is left where it was, as the sample's own substeps go
    /// on without the instant. `before` holds the operators' outputs at the sample's
    /// start. Nothing where one of them holds fewer operators than the plan.
    pub fn relax(
        &self,
        memory: &mut Memory,
        sampled: &Sampled<'_>,
        before: &[f64],
        (elapsed, there): (f64, impl Fn(usize) -> (f64, f64)),
        (settings, sample_rate): (&Feedback, f64),
    ) {
        let count = self.operators();
        let recorded = sampled.start.len() >= count && sampled.end.len() >= count;
        if !memory.holds(count) || before.len() < count || !recorded {
            return;
        }
        let Memory {
            fresh,
            scratch,
            slopes,
            from,
            to,
            reached,
            inside,
            ..
        } = memory;
        let stages = self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage) => Some(stage),
            Stage::Operator(_) | Stage::Silent(_) => None,
        });
        let mut first = 0_usize;
        for (stage, &Lag { tau, steps }) in stages.zip(sampled.lags) {
            let order = self.order(stage);
            let span = usize::try_from(steps.saturating_sub(1))
                .ok()
                .and_then(|instants| instants.checked_mul(order.len()));
            let Some(last) = span.and_then(|span| first.checked_add(span)) else {
                return;
            };
            let Some(values) = sampled.substeps.get(first..last) else {
                return;
            };
            first = last;
            if fresh[stage.to] || tau <= 0.0 {
                continue;
            }
            // The operators' θ and g at a substep's end, by their places in the order.
            let at = |step: u64, place: usize, k: usize| {
                let row = usize::try_from(step).ok().and_then(|step| step.checked_sub(1));
                match row {
                    None => sampled.start[k],
                    Some(_) if step >= steps => sampled.end[k],
                    Some(row) => values[row * order.len() + place],
                }
            };
            scratch[..count].copy_from_slice(&before[..count]);
            let (mut step, value) = reached[stage.to];
            for (place, &k) in order.iter().enumerate() {
                from[k] = at(step, place, k);
            }
            let stage_after = |gone: f64| {
                let at = sampled.from.after(gone).unwrap_or(sampled.from);
                self.stage_at(stage, at)
            };
            let gone = |step: u64| count_f64(step) / count_f64(steps);
            let mut value = self.standing(&stage_after(gone(step)), value, from, scratch, slopes);
            let a = finite(1.0 / (2.0 * tau * sample_rate * count_f64(steps)));
            while step < steps && count_f64(step + 1) <= elapsed * count_f64(steps) {
                step += 1;
                for (place, &k) in order.iter().enumerate() {
                    to[k] = at(step, place, k);
                }
                value = self.relaxed(&stage_after(gone(step)), (value, a), to, settings, scratch, slopes);
                core::mem::swap(from, to);
            }
            reached[stage.to] = (step, value.lagged);
            let left = elapsed - gone(step);
            if left > 0.0 {
                for &k in order {
                    to[k] = there(k);
                }
                let a = finite(left / (2.0 * tau * sample_rate));
                value = self.relaxed(&stage_after(elapsed), (value, a), to, settings, scratch, slopes);
            }
            inside[stage.to] = Some(value.lagged);
        }
    }

    /// The operators' outputs at an engine sample's instant, written into
    /// `outputs` by their indices, and the carriers' sum (MATH §1, §8.2):
    /// `values(k)` gives operator k's θ in turns and its gain g there, after the
    /// sample's events. Each operator on no loop is g·sin2pi(θ + μ); a
    /// feedback stage is its model's:
    ///
    /// - `relaxation`: where its lag over the sample was 0, the delay-free
    ///   solution, to which Y is set; elsewhere its operators with κY fed back.
    ///   A renewed memory takes its lag at the instant alone, from Y = 0.
    /// - `dx7-discrete`: its operators with κ times the mean of yᵇ's two
    ///   outputs before, both 0 for a renewed memory.
    /// - `clamp`: the delay-free solution with κ scaled so that the loop gain
    ///   is at most `feedback.beta_clamp`.
    ///
    /// A self-loop's delay-free solution is Kepler's equation's
    /// ([`feedback::point`], at β clamped under `clamp`); a loop's is
    /// `crate::feedback`'s Newton iteration from the previous sample's yᵇ, 0
    /// for a renewed memory. Where the series is given, a self-loop that
    /// nothing else modulates takes the band-limited form where its delay-free
    /// solution stands, [`feedback::band_limited`] from that solution, while Y
    /// is still the solution (MATH §9.5). Where `outputs` or the memory holds
    /// fewer operators than the plan, nothing is written and the sum is 0.
    ///
    /// θ + μ rounds within u|θ + μ| turns, μ's sum within (m − 1)u of its m
    /// terms' magnitudes and κ's product within u, sin2pi within 1.46u and the
    /// product with g within u: an operator's output lies within
    /// 2π|g cos 2π(θ + μ)|·(u|θ + μ| + δμ) + 2.46u|y| of its exact value at its
    /// binary64 θ and g, δμ the error that its modulators' outputs and the sum
    /// give μ; the carriers' sum adds (c − 1)u of its c terms' magnitudes.
    pub fn output(
        &self,
        memory: &mut Memory,
        (at, values): (Instant, impl Fn(usize) -> (f64, f64)),
        settings: &Feedback,
        mut series: Option<Series<'_>>,
        outputs: &mut [f64],
    ) -> f64 {
        let count = self.operators();
        if !memory.holds(count) || outputs.len() < count {
            return 0.0;
        }
        for stage in &self.stages {
            match stage {
                Stage::Operator(k) => {
                    let (phase, gain) = values(*k);
                    let turns = phase + self.modulation(*k, outputs, 0.0, 0.0);
                    outputs[*k] = finite(gain * sin2pi(turns));
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k] = 0.0;
                    }
                }
                Stage::Feedback(stage) => {
                    let stage = self.stage_at(stage, at);
                    self.feedback(&stage, memory, &values, settings, &mut series, outputs);
                }
            }
        }
        self.carriers
            .iter()
            .fold(0.0, |sum, &carrier| finite(sum + outputs[carrier]))
    }

    /// The operators' outputs and the carriers' sum at an instant as jets, on
    /// one side of it (MATH §10.2), each operator's θ and g as jets by `values`:
    /// y = g·sin 2π(θ + μ), μ the sum of its modulators' outputs, into
    /// `outputs` by the operators' indices, the components in their order;
    /// a silent component's operators 0, and a feedback component's as its loop
    /// gives them (MATH §10.2) from what it feeds back there, `returned` by the
    /// operator that its feedback edge enters, under the feedback's settings
    /// at an engine rate, with the band-limited form's table where it is given
    /// (§9.5), `room` the working room of its solution. The sum takes each carrier's
    /// sine as one within a band moves, in cycles a sample ([`Jet::sines`]), and
    /// `outputs` as it is.
    /// None where `returned` gives none for a loop or `values` for an operator, or where
    /// `outputs` or the room holds fewer operators than the plan.
    pub fn jets(
        &self,
        ((instant, side), at): ((Instant, Side), impl Fn(usize) -> Option<(Jet, Jet)>),
        returned: impl Fn(usize) -> Option<Returned>,
        (settings, sample_rate, band): (&Feedback, f64, f64),
        mut series: Option<Kapteyn<'_>>,
        room: &mut Room,
        outputs: &mut [Jet],
    ) -> Option<Jet> {
        let count = self.operators();
        if outputs.len() < count || room.scratch.len() < count {
            return None;
        }
        for stage in &self.stages {
            match stage {
                Stage::Operator(k) => {
                    (outputs[*k], room.carried[*k]) = self.jet(*k, at(*k)?, outputs, (Jet::ZERO, band));
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        (outputs[k], room.carried[k]) = (Jet::ZERO, Jet::ZERO);
                    }
                }
                Stage::Feedback(stage) => {
                    let moving = self.way(stage).jet(instant, side, self.length);
                    let stage = &Loop {
                        kappa: moving.value,
                        ..*stage
                    };
                    let edge = (stage, moving);
                    let taken = self.looped(edge, &at, &returned, (settings, sample_rate, band), room, outputs)?;
                    let form = series.as_mut().filter(|_| self.unmodulated(stage.to));
                    if let (Solving::Solution(law), Some(series)) = (taken, form) {
                        let (phase, gain) = at(stage.to)?;
                        let clamp = (settings.model == FeedbackModel::Clamp).then_some(settings.beta_clamp);
                        let kappa = self.scaled_kappa(edge, &at, self.gain(stage, |_| gain.value), clamp)?;
                        let beta = Jet {
                            value: looped_beta(stage.kappa, gain.value, clamp),
                            ..kappa * gain * TAU
                        };
                        let carried = room.carried[stage.to];
                        let form = band_limited(carried, (phase, gain, beta), &settings.band, series);
                        if law == Law::Solved {
                            (outputs[stage.to], room.carried[stage.to]) = (form, form);
                        } else {
                            // It starts to lag from the form's value.
                            outputs[stage.to].value = form.value;
                            room.carried[stage.to].value = form.value;
                        }
                    }
                }
            }
        }
        Some(
            self.carriers
                .iter()
                .fold(Jet::ZERO, |sum, &carrier| sum + room.carried[carrier]),
        )
    }

    /// Operator k's output as a jet from its θ and g, its modulators' outputs
    /// in `outputs` and a feedback edge's term in μ, `fed`: μ summed first, in the
    /// modulators' order, and θ + μ then, as [`Plan::output`] sums them, so that
    /// the jet's value is the output's; and the same as the carriers' sum takes it in
    /// a band ([`Jet::sines`]).
    fn jet(&self, k: usize, (phase, gain): (Jet, Jet), outputs: &[Jet], (fed, band): (Jet, f64)) -> (Jet, Jet) {
        let mu = self.modulators_of(k).iter().fold(Jet::ZERO, |sum, modulator| {
            sum + if modulator.feedback {
                fed
            } else {
                outputs[modulator.from]
            }
        });
        let (sine, carried) = (phase + mu).sines(band);
        (gain * sine, gain * carried)
    }

    /// A feedback stage's operators' outputs as jets on a side of an instant
    /// (MATH §10.2), into `outputs`, those of its modulators outside it there
    /// already: its loop's value as [`Plan::output`] takes it, and its
    /// derivatives by its model there.
    ///
    /// With κ·Y in the operator that the edge enters, the loop's output yᵇ is a
    /// function of Y and time whose slope is A·Y′ + B and whose curvature A·Y″ +
    /// C, A the loop's own slope and B and C what the operators' θ and g give at
    /// Y′ = 0 and at that Y′. A delay-free solution has Y = yᵇ, so that Y′ = B/(1 −
    /// A) and Y″ = C/(1 − A); the relaxation's Y goes toward yᵇ by its lag of ε
    /// samples, Y′ = (yᵇ − Y)/ε and Y″ = (yᵇ′ − Y′)/ε; and the recurrence's mean
    /// holds still. Under `clamp` above its loop gain κ falls as the gains rise.
    ///
    /// Under `relaxation` Y is the lagged one wherever the output takes that, so
    /// that nothing jumps where nothing happens. Where the loop's lag lies below an
    /// engine sample at a loop gain below 1, which the samples do not resolve, Y moves
    /// from there as the delay-free solution does, and above that gain such a lag is
    /// taken as a sample.
    ///
    /// Whether it is a self-loop whose value is its delay-free solution, and how
    /// the value that it feeds back moves from there; none as [`Plan::jets`]
    /// says.
    fn looped(
        &self,
        (stage, moving): (&Loop, Jet),
        at: &impl Fn(usize) -> Option<(Jet, Jet)>,
        returned: &impl Fn(usize) -> Option<Returned>,
        (settings, sample_rate, band): (&Feedback, f64, f64),
        room: &mut Room,
        outputs: &mut [Jet],
    ) -> Option<Solving> {
        let order = self.order(stage);
        let count = self.operators();
        for &k in order {
            at(k)?;
        }
        if moving == Jet::ZERO {
            for &k in order {
                (outputs[k], room.carried[k]) = self.jet(k, at(k)?, outputs, (Jet::ZERO, band));
            }
            return Some(Solving::Other);
        }
        let returned = returned(stage.to)?;
        let Room {
            scratch,
            slopes,
            carried,
        } = room;
        for (slot, output) in scratch.iter_mut().zip(outputs.iter()).take(count) {
            *slot = output.value;
        }
        let value = |k: usize| at(k).map_or((0.0, 0.0), |(phase, gain)| (phase.value, gain.value));
        let loop_gain = self.gain(stage, |k| value(k).1);
        let clamp = (settings.model == FeedbackModel::Clamp).then_some(settings.beta_clamp);
        let kappa = self.scaled_kappa((stage, moving), at, loop_gain, clamp)?;
        let lag = feedback::lag(loop_gain, settings.relaxation_onset, settings.tau_s);
        let samples = finite(lag * sample_rate);
        let law = match settings.model {
            FeedbackModel::Dx7Discrete => Law::Held,
            FeedbackModel::Relaxation if samples >= 1.0 || loop_gain.abs() >= 1.0 => Law::Lagged(samples.at_least(1.0)),
            FeedbackModel::Relaxation | FeedbackModel::Clamp => Law::Solved,
        };
        // Whether the output takes the value returned, a mean or a lagged Y, and else
        // the value fed back is the delay-free solution, a self-loop's its solver's.
        let kept = match settings.model {
            FeedbackModel::Dx7Discrete => true,
            FeedbackModel::Relaxation => returned.lagging.unwrap_or(lag > 0.0),
            FeedbackModel::Clamp => false,
        };
        let single = stage.order.len == 1;
        let (fed, solved) = match law {
            _ if kept => (returned.value, None),
            _ if single => {
                let (phase, gain) = value(stage.to);
                let turns = phase + self.modulation(stage.to, scratch, 0.0, 0.0);
                let beta = looped_beta(stage.kappa, gain, clamp);
                let point = feedback::point(turns, gain, beta, settings.max_iterations);
                (point, Some(point))
            }
            _ => {
                let found = self.solve(stage, kappa.value, returned.value, &value, settings, scratch, slopes);
                (found, None)
            }
        };
        let mut fed_by = |outputs: &mut [Jet], fed: Jet| -> Option<Jet> {
            let term = kappa * fed;
            for &k in order {
                (outputs[k], carried[k]) = self.jet(k, at(k)?, outputs, (term, band));
            }
            Some(outputs[stage.from])
        };
        let returns = match law {
            Law::Held => Jet::constant(fed),
            Law::Lagged(lag) => {
                let still = fed_by(outputs, Jet::constant(fed))?;
                let slope = finite(finite(still.value - fed) / lag);
                let moving = fed_by(outputs, Jet::line(fed, slope))?;
                Jet {
                    value: fed,
                    slope,
                    curvature: finite(finite(moving.slope - slope) / lag),
                }
            }
            Law::Solved => {
                let chained = self.chain(stage, kappa.value, fed, value, scratch, slopes);
                let rest = finite(1.0 - chained.slope).at_least(f64::EPSILON);
                let still = fed_by(outputs, Jet::constant(fed))?;
                let slope = finite(still.slope / rest);
                let moving = fed_by(outputs, Jet::line(fed, slope))?;
                Jet {
                    value: fed,
                    slope,
                    curvature: finite(moving.curvature / rest),
                }
            }
        };
        fed_by(outputs, returns)?;
        if let Some(point) = solved {
            (outputs[stage.to].value, carried[stage.to].value) = (point, point);
        }
        Some(if single && !kept {
            Solving::Solution(law)
        } else {
            Solving::Other
        })
    }

    /// A feedback stage's κ as a jet: its edge's, `moving`, or where its loop gain passes a
    /// clamp, that times the clamp over the loop gain, which moves with its
    /// operators' gains alone, whatever its edge's does. None where an operator's jets are
    /// none.
    fn scaled_kappa(
        &self,
        (stage, moving): (&Loop, Jet),
        at: &impl Fn(usize) -> Option<(Jet, Jet)>,
        loop_gain: f64,
        clamp: Option<f64>,
    ) -> Option<Jet> {
        let magnitude = loop_gain.abs();
        let Some(clamp) = clamp.filter(|&clamp| magnitude > clamp) else {
            return Some(moving);
        };
        // The loop gain over its value there.
        let mut share = Jet::constant(1.0);
        for &k in self.order(stage) {
            let (_, gain) = at(k)?;
            share = share * (gain / gain.value);
        }
        let falls = Jet {
            value: 1.0,
            slope: -share.slope,
            curvature: finite(finite(2.0 * finite(share.slope * share.slope)) - share.curvature),
        };
        Some(falls * finite(stage.kappa * (clamp / magnitude)))
    }

    /// A feedback stage's outputs at the sample's instant (see [`Plan::output`]),
    /// into `outputs`, the operators outside it taken from the scratch, which holds
    /// `outputs`.
    fn feedback(
        &self,
        stage: &Loop,
        memory: &mut Memory,
        at: &impl Fn(usize) -> (f64, f64),
        settings: &Feedback,
        series: &mut Option<Series<'_>>,
        outputs: &mut [f64],
    ) {
        let count = self.operators();
        let Memory {
            lagged,
            before,
            fresh,
            lagging,
            scratch,
            slopes,
            ..
        } = memory;
        let to = stage.to;
        let single = stage.order.len == 1;
        let loop_gain = self.gain(stage, |k| at(k).1);
        scratch[..count].copy_from_slice(&outputs[..count]);
        match settings.model {
            FeedbackModel::Relaxation => {
                // A renewed memory's Y is 0 ([`Memory::renew`]).
                if fresh[to] {
                    let tau = feedback::lag(loop_gain, settings.relaxation_onset, settings.tau_s);
                    lagging[to] = tau > 0.0;
                }
                if lagging[to] {
                    self.feed(stage, stage.kappa, lagged[to], at, scratch, slopes, outputs);
                } else if single {
                    lagged[to] = self.kepler(stage, at, settings, None, series, scratch, outputs);
                } else {
                    lagged[to] = self.solve(stage, stage.kappa, lagged[to], at, settings, scratch, slopes);
                    self.feed(stage, stage.kappa, lagged[to], at, scratch, slopes, outputs);
                }
            }
            FeedbackModel::Dx7Discrete => {
                let mean = f64::midpoint(lagged[to], before[to]);
                self.feed(stage, stage.kappa, mean, at, scratch, slopes, outputs);
                before[to] = lagged[to];
                lagged[to] = outputs[stage.from];
            }
            FeedbackModel::Clamp => {
                if single {
                    lagged[to] = self.kepler(stage, at, settings, Some(settings.beta_clamp), series, scratch, outputs);
                } else {
                    let magnitude = loop_gain.abs();
                    let kappa = if magnitude > settings.beta_clamp {
                        finite(stage.kappa * (settings.beta_clamp / magnitude))
                    } else {
                        stage.kappa
                    };
                    lagged[to] = self.solve(stage, kappa, lagged[to], at, settings, scratch, slopes);
                    self.feed(stage, kappa, lagged[to], at, scratch, slopes, outputs);
                }
            }
        }
        fresh[to] = false;
    }

    /// A self-loop's delay-free solution at the instant, Kepler's equation's
    /// at θ + μ, its modulators' outputs but its own in μ from the scratch,
    /// with |β| clamped where a clamp is given, which it gives
    /// (`feedback::point`); its output, written into outputs, is that solution,
    /// or the band-limited form where the series is given, nothing else modulates
    /// the operator and |β| lies below `feedback.series_beta_max` (MATH §9.5). At
    /// κ = 0, FB 0, both are the plain operator's output g sin 2π(θ + μ), as an
    /// operator on no loop gives it (MATH §9.1).
    #[expect(
        clippy::too_many_arguments,
        reason = "a stage's evaluation takes all that it depends on"
    )]
    fn kepler(
        &self,
        stage: &Loop,
        at: &impl Fn(usize) -> (f64, f64),
        settings: &Feedback,
        clamp: Option<f64>,
        series: &mut Option<Series<'_>>,
        scratch: &[f64],
        outputs: &mut [f64],
    ) -> f64 {
        let to = stage.to;
        let (phase, gain) = at(to);
        let turns = phase + self.modulation(to, scratch, 0.0, 0.0);
        if stage.kappa == 0.0 {
            // FB 0: the plain operator's output (MATH §9.1).
            let plain = finite(gain * sin2pi(turns));
            outputs[to] = plain;
            return plain;
        }
        let beta = looped_beta(stage.kappa, gain, clamp);
        let point = feedback::point(turns, gain, beta, settings.max_iterations);
        outputs[to] = match series {
            Some(series) if beta.abs() < settings.band.beta_max && self.unmodulated(to) => feedback::band_limited(
                point,
                turns,
                gain,
                beta,
                (series.frequency)(to),
                &settings.band,
                series.table,
                series.room,
            ),
            _ => point,
        };
        point
    }

    /// Whether nothing but its own feedback edge modulates an operator.
    fn unmodulated(&self, k: usize) -> bool {
        self.modulators_of(k).iter().all(|modulator| modulator.feedback)
    }

    /// A loop's delay-free solution yᵇ at the instant, at a κ, from a start,
    /// by `crate::feedback`'s Newton iteration within [−|gᵇ|, |gᵇ|], the
    /// operators outside the stage taken from the scratch.
    #[expect(
        clippy::too_many_arguments,
        reason = "a loop's solution takes all that it depends on"
    )]
    fn solve(
        &self,
        stage: &Loop,
        kappa: f64,
        start: f64,
        at: &impl Fn(usize) -> (f64, f64),
        settings: &Feedback,
        scratch: &mut [f64],
        slopes: &mut [f64],
    ) -> f64 {
        let bound = at(stage.from).1;
        feedback::fixed_point(start, bound, kappa, settings.max_iterations, |fed| {
            self.chain(stage, kappa, fed, at, scratch, slopes)
        })
    }

    /// A feedback stage's operators at the instant with a value fed back at a
    /// κ, from the operators outside the stage in the scratch, written into
    /// outputs.
    #[expect(
        clippy::too_many_arguments,
        reason = "a stage's evaluation takes all that it depends on"
    )]
    fn feed(
        &self,
        stage: &Loop,
        kappa: f64,
        fed: f64,
        at: &impl Fn(usize) -> (f64, f64),
        scratch: &mut [f64],
        slopes: &mut [f64],
        outputs: &mut [f64],
    ) {
        self.chain(stage, kappa, fed, at, scratch, slopes);
        for &k in self.order(stage) {
            outputs[k] = scratch[k];
        }
    }

    /// The loop gain of a feedback stage at its operators' gains, B of MATH
    /// §9.7 and β of §9.1 for a self-loop: 2πκ times the gain of the operator
    /// that the edge enters, times 2π times each other's, each product
    /// rounding within u, saturated at binary64's largest finite number.
    fn gain(&self, stage: &Loop, gains: impl Fn(usize) -> f64) -> f64 {
        self.order(stage).iter().fold(1.0, |product, &k| {
            let factor = if k == stage.to {
                feedback::beta(stage.kappa, gains(k))
            } else {
                finite(TAU * gains(k))
            };
            finite(product * factor)
        })
    }

    /// μ of operator k, its modulators' outputs added in their ascending
    /// order, a feedback edge's term being κ times `fed`.
    fn modulation(&self, k: usize, outputs: &[f64], kappa: f64, fed: f64) -> f64 {
        self.modulators_of(k).iter().fold(0.0, |sum, modulator| {
            let term = if modulator.feedback {
                finite(kappa * fed)
            } else {
                outputs[modulator.from]
            };
            finite(sum + term)
        })
    }

    /// A feedback stage's operators evaluated in their order with a value
    /// `fed` fed back at a κ, into the scratch, whose entries outside the stage hold
    /// its modulators' outputs: each operator's output and its derivative in
    /// the fed-back value, forward from κ where the feedback edge enters; G of
    /// the fed-back value and its slope.
    fn chain(
        &self,
        stage: &Loop,
        kappa: f64,
        fed: f64,
        values: impl Fn(usize) -> (f64, f64),
        scratch: &mut [f64],
        slopes: &mut [f64],
    ) -> Fed {
        let mut entering = 0.0;
        let order = self.order(stage);
        for &k in order {
            let (phase, gain) = values(k);
            let turns = phase + self.modulation(k, scratch, kappa, fed);
            let slope = self.modulators_of(k).iter().fold(0.0, |sum, modulator| {
                let term = if modulator.feedback {
                    kappa
                } else if order.contains(&modulator.from) {
                    slopes[modulator.from]
                } else {
                    0.0
                };
                finite(sum + term)
            });
            scratch[k] = finite(gain * sin2pi(turns));
            // g·2π·cos 2π(θ + μ) times μ′, in that order but where a product
            // on the way leaves binary64, where 2π·cos 2π(θ + μ)·μ′ comes
            // first and the gain last, so that a slope that binary64 holds
            // passes through no value that it does not (MATH §0.5).
            let derivative = gain * TAU * cos2pi(turns);
            let product = derivative * slope;
            slopes[k] = if derivative.is_finite() && product.is_finite() {
                product
            } else {
                finite(gain * (TAU * cos2pi(turns) * slope))
            };
            if k == stage.to {
                entering = turns;
            }
        }
        Fed {
            turns: entering,
            value: scratch[stage.from],
            slope: slopes[stage.from],
        }
    }
}

/// A feedback stage's lag over an engine sample ([`Plan::lags`]) from the magnitudes of
/// its loop gain at the sample's two ends.
fn lag_between(ends: [f64; 2], settings: &Feedback, sample_rate: f64) -> Lag {
    let largest = ends[0].at_least(ends[1]);
    let tau = feedback::lag(largest, settings.relaxation_onset, settings.tau_s);
    let steps = if tau > 0.0 {
        feedback::substeps(largest, tau, sample_rate, settings.max_substeps)
            .max(1)
            .saturating_mul(settings.substep_factor.max(1))
    } else {
        0
    };
    Lag { tau, steps }
}

/// β = 2πκg of a self-loop at a gain, its magnitude held at `clamp` where
/// one is given (MATH §9.1, §9.6).
fn looped_beta(kappa: f64, gain: f64, clamp: Option<f64>) -> f64 {
    let beta = feedback::beta(kappa, gain);
    clamp.map_or(beta, |clamp| beta.clamp(-clamp, clamp))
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

/// What a voice's feedback keeps from sample to sample (MATH §9.6, §9.7),
/// for each feedback stage by the operator that its edge enters: the
/// relaxation's lagged Y and whether the sample's lag was above 0, the DX7's
/// recurrence's two outputs before, the delay-free solution's last yᵇ, from
/// which the next starts, and whether its voice starts at the next output's
/// instant; and the room in which a stage is evaluated.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    /// Y, yᵇ\[n − 1\] or the last yᵇ.
    lagged: Vec<f64>,
    /// yᵇ\[n − 2\].
    before: Vec<f64>,
    /// Whether the stage's voice starts at the next output's instant.
    fresh: Vec<bool>,
    /// Whether the relaxation's lag over the sample was above 0.
    lagging: Vec<bool>,
    /// The outputs in which a stage is evaluated.
    scratch: Vec<f64>,
    /// Their derivatives in the fed-back value.
    slopes: Vec<f64>,
    /// The operators' θ and g at a substep's start.
    from: Vec<(f64, f64)>,
    /// At its end.
    to: Vec<(f64, f64)>,
    /// A stage's operators' θ and g at a substep's instant, in its order.
    instant: Vec<(f64, f64)>,
    /// The substeps of the last sample taken for the jets inside it, and Y there
    /// ([`Plan::relax`]).
    reached: Vec<(u64, f64)>,
    /// Y at the last instant inside it that they were taken for, none where the
    /// sample has no lag.
    inside: Vec<Option<f64>>,
}

impl Memory {
    /// A memory for a voice of so many operators, renewed, or none where the memory
    /// cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            lagged: filled(operators, 0.0)?,
            before: filled(operators, 0.0)?,
            fresh: filled(operators, true)?,
            lagging: filled(operators, false)?,
            scratch: filled(operators, 0.0)?,
            slopes: filled(operators, 0.0)?,
            from: filled(operators, (0.0, 0.0))?,
            to: filled(operators, (0.0, 0.0))?,
            instant: filled(operators, (0.0, 0.0))?,
            reached: filled(operators, (0, 0.0))?,
            inside: filled(operators, None)?,
        })
    }

    /// Takes it back to where it was made, as [`Memory::new`] gives it: every
    /// state 0 and every stage fresh (MATH §0.3).
    pub fn reset(&mut self) {
        let Self {
            lagged,
            before,
            fresh,
            lagging,
            // Working room, written before it is read.
            scratch: _,
            slopes: _,
            from: _,
            to: _,
            instant: _,
            reached,
            inside,
        } = self;
        lagged.fill(0.0);
        before.fill(0.0);
        lagging.fill(false);
        fresh.fill(true);
        reached.fill((0, 0.0));
        inside.fill(None);
    }

    /// Whether it holds so many operators.
    fn holds(&self, operators: usize) -> bool {
        self.lagged.len() >= operators
    }

    /// Renews every stage's memory, as a new voice's: its voice starts at the
    /// next output's instant (MATH §9.6).
    pub fn renew(&mut self) {
        self.lagged.fill(0.0);
        self.before.fill(0.0);
        self.fresh.fill(true);
    }

    /// Renews the memory of each stage of a new plan whose component, its
    /// operators and its feedback edge, the old plan does not have, and keeps
    /// the others' (MATH §8.3).
    pub fn renew_changed(&mut self, old: &Plan, new: &Plan) {
        for stage in &new.stages {
            let Stage::Feedback(stage) = stage else {
                continue;
            };
            if !kept(old, new, stage) && stage.to < self.lagged.len() {
                self.lagged[stage.to] = 0.0;
                self.before[stage.to] = 0.0;
                self.fresh[stage.to] = true;
            }
        }
    }

    /// Renews the memory of each stage whose feedback edge enters an operator
    /// that `renewed` marks, by the operators' indices, as [`Memory::renew`]
    /// renews them all and [`Memory::renew_changed`] those that a new plan
    /// alters ([`Plan::changed`]).
    pub fn renew_operators(&mut self, renewed: &[bool]) {
        let marked = renewed.iter().zip(self.fresh.iter_mut()).enumerate();
        for (k, (&mark, fresh)) in marked {
            if mark {
                self.lagged[k] = 0.0;
                self.before[k] = 0.0;
                *fresh = true;
            }
        }
    }

    /// Whether the relaxation lagged the feedback of the stage whose edge
    /// enters an operator over its last sample (MATH §9.6), as MATH §16's
    /// suites read it.
    #[must_use]
    pub fn lagging(&self, operator: usize) -> bool {
        self.lagging.get(operator).copied().unwrap_or(false)
    }

    /// Takes the substeps of the next sample's lags for the jets inside it from its
    /// start on ([`Plan::relax`]).
    pub fn enter(&mut self) {
        for (reached, &value) in self.reached.iter_mut().zip(&self.lagged) {
            *reached = (0, value);
        }
        self.inside.fill(None);
    }

    /// What the stage whose edge enters an operator feeds back at the instant that
    /// follows its last evaluation's, before the evaluation there (MATH §9.6, §9.7):
    /// the relaxation's Y with whether it lagged over the sample between them, the
    /// mean of the recurrence's two last outputs, or the delay-free solution's last
    /// yᵇ; and of a memory renewed since, 0, as its first evaluation takes it. None
    /// beyond the operators that it holds.
    #[must_use]
    pub fn returned(&self, operator: usize, model: FeedbackModel) -> Option<Returned> {
        let (&lagged, &before) = (self.lagged.get(operator)?, self.before.get(operator)?);
        let fresh = *self.fresh.get(operator)?;
        Some(Returned {
            value: if model == FeedbackModel::Dx7Discrete {
                f64::midpoint(lagged, before)
            } else {
                lagged
            },
            lagging: (!fresh).then(|| self.lagging(operator)),
        })
    }

    /// What it feeds back at an instant inside the sample after its last
    /// evaluation: the relaxation's Y at the last instant for which [`Plan::relax`]
    /// took it, where that lags over the sample, and else as [`Memory::returned`]
    /// gives it, without a lag.
    #[must_use]
    pub fn inside(&self, operator: usize, model: FeedbackModel) -> Option<Returned> {
        let returned = self.returned(operator, model)?;
        Some(match *self.inside.get(operator)? {
            Some(value) => Returned {
                value,
                lagging: Some(true),
            },
            None => Returned {
                lagging: returned.lagging.map(|_| false),
                ..returned
            },
        })
    }

    /// Every state that it keeps from one sample to the next, by the operator
    /// that each stage's feedback edge enters: Y, yᵇ\[n − 1\] or the last yᵇ
    /// for each operator, then yᵇ\[n − 2\] for each, 0 where no stage enters
    /// the operator.
    pub fn states(&self) -> impl Iterator<Item = f64> + '_ {
        self.lagged.iter().chain(&self.before).copied()
    }

    /// Sets every stage's state to 0, its voice going on, as MATH §13.4 does
    /// once a voice has been silent for `engine.idle_s`.
    pub fn zero(&mut self) {
        self.lagged.fill(0.0);
        self.before.fill(0.0);
    }

    /// Sets each state whose magnitude lies below a threshold to 0, as MATH
    /// §13.4 does at every engine sample below `engine.flush_below`.
    pub fn flush(&mut self, below: f64) {
        for state in self.lagged.iter_mut().chain(self.before.iter_mut()) {
            if state.abs() < below {
                *state = 0.0;
            }
        }
    }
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
    use keptone_model::graph::Graph;
    use keptone_model::voice::Algorithm;

    use super::super::components;
    use super::Plan;

    impl Plan {
        /// Where each of its vectors lies in memory, and its room.
        pub(crate) fn places(&self) -> [(usize, usize); 6] {
            [
                (self.stages.as_ptr().addr(), self.stages.capacity()),
                (self.members.as_ptr().addr(), self.members.capacity()),
                (self.modulators.as_ptr().addr(), self.modulators.capacity()),
                (self.runs.as_ptr().addr(), self.runs.capacity()),
                (self.carriers.as_ptr().addr(), self.carriers.capacity()),
                (self.ways.as_ptr().addr(), self.ways.capacity()),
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
}
