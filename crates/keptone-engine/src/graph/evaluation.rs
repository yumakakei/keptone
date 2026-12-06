// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! A voice's operators at an engine sample (docs/MATH.md §1, §8.2, §9, §10):
//! its graph's strongly connected components in their order of evaluation,
//! an operator on no loop by its point sample y = g sin 2π(θ + μ) where no
//! kernel averages it, and a self-loop and a loop through several operators by
//! the model that `feedback.model` names (§9.6, §9.7); under a kernel of §10,
//! each component at its own instant (§10.5) and each operator's output
//! averaged by the kernel ([`Plan::averaged`]); and the sum of the carriers'
//! outputs.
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

use std::f64::consts::TAU;

use keptone_math::adaa;
use keptone_math::kapteyn::Table;
use keptone_math::{MinMax, cos2pi, sin2pi};
use keptone_model::graph::{Graph, Kind};

use super::Component;
use super::alignment::{Alignment, Kernel, need};
use crate::binary64::{finite, same};
use crate::compile::FeedbackEdge;
use crate::configuration::{Feedback, FeedbackModel};
use crate::feedback::{self, Fed};
use crate::pieces::copied;

/// 2⁻⁵⁰⁰, below which a state is flushed to 0 (MATH §13.4).
const TINY: f64 = f64::from_bits((1023 - 500) << 52);

/// A feedback stage's lag of the relaxation over an engine sample (MATH §9.6):
/// τ, at the larger of the stage's loop gains' magnitudes at the sample's two
/// ends, and the substeps' count, `feedback.max_substeps` at most times
/// `feedback.substep_factor`; 0 substeps where τ is 0.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Lag {
    /// τ in seconds.
    pub tau: f64,
    /// The substeps' count.
    pub steps: u32,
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
    /// θ and g at the sample's start, the instant before.
    pub start: &'a [(f64, f64)],
    /// At its end, its own instant, before its events.
    pub end: &'a [(f64, f64)],
    /// Each feedback stage's lag.
    pub lags: &'a [Lag],
    /// The stages' operators' θ and g at their substeps' instants.
    pub substeps: &'a [(f64, f64)],
}

/// What a voice recorded of an operator at an engine sample, as a kernel of
/// MATH §10 takes it: θ in turns and g at the sample's instant after its
/// events and before them, the phase's increment over the sample, and θ and g
/// at the sample's middle with the increment over its first half, which
/// ADAA-1 takes. A gain after the events is 0 where the voice does not sound
/// there, and the values before them, the increments and the middle's are 0
/// where it did not sound over the sample, so that before a voice's first
/// note its gain is 0 (§10.9).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Recorded {
    /// θ and g at the sample's instant after its events.
    pub after: (f64, f64),
    /// θ and g there before its events.
    pub before: (f64, f64),
    /// The phase's increment over the sample, in turns.
    pub step: f64,
    /// θ and g at the sample's middle.
    pub middle: (f64, f64),
    /// The phase's increment over the sample's first half, in turns.
    pub first: f64,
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

/// A modulator of an operator: the operator whose output adds to its phase,
/// whether the edge is its stage's feedback edge, whose term the stage's
/// model gives, and whether it lies within the operator's component, whose
/// operators take one another's values at their instant under a kernel (MATH
/// §10.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Modulator {
    /// The operator that modulates.
    from: usize,
    /// Whether the edge is the feedback edge of the stage that it lies in.
    feedback: bool,
    /// Whether the operator that modulates lies in the same component.
    inner: bool,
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

/// What a voice evaluates at each engine sample (MATH §8.2): its graph's
/// strongly connected components in their order, each operator's modulators,
/// the carriers and the instants at which the components are evaluated under
/// its kernel (§10.5), in flat vectors. A copy keeps the room of each vector, so
/// that a voice's copy holds what [`Plan::room`] took.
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
    /// Each operator's lead: the half engine samples by which the instant at
    /// which its component is evaluated follows the output's (MATH §10.5).
    leads: Vec<u64>,
    /// The kernel of MATH §10 under which it was planned.
    kernel: Kernel,
}

impl Clone for Plan {
    fn clone(&self) -> Self {
        Self {
            stages: copied(&self.stages, self.stages.capacity()),
            members: copied(&self.members, self.members.capacity()),
            modulators: copied(&self.modulators, self.modulators.capacity()),
            runs: copied(&self.runs, self.runs.capacity()),
            carriers: copied(&self.carriers, self.carriers.capacity()),
            leads: copied(&self.leads, self.leads.capacity()),
            kernel: self.kernel,
        }
    }
}

/// No kernel: every operator at the output's instant.
const POINT: Kernel = Kernel {
    order: 0,
    modulators: true,
};

impl Plan {
    /// The plan of a graph without a kernel, every operator at the output's
    /// instant: [`Plan::aligned`] at order 0.
    #[must_use]
    pub fn new(graph: &Graph, components: &[Component], feedback: &[FeedbackEdge]) -> Self {
        Self::aligned(graph, components, feedback, POINT, graph.operators())
    }

    /// The plan of a graph under a kernel, its components in their order of
    /// evaluation (`super::components`) and its feedback edges with their κ
    /// (MATH §9.1), for the graphs of `operators` operators that a
    /// configuration takes (`graph.operators`): a self-loop is a stage of one
    /// operator, and a loop through several operators a stage where one
    /// feedback edge closes it and its other edges leave no loop; another loop
    /// is silent. A self-loop's edge that is no feedback edge, which no
    /// algorithm has, is one of κ = 1, a modulation of unit gain.
    ///
    /// Each operator is evaluated at its component's instant (MATH §10.5),
    /// which follows the output's by the operator's lead: the graph's
    /// alignment ([`Alignment`]) taken with the output at the [`need`] of
    /// every graph of that many operators, so that a lead does not depend on
    /// sₒᵤₜ, which is at least that need. A graph whose alignment evaluates a
    /// component at two instants or takes an output that an evaluation gave
    /// samples before, which none of the built-in algorithms does (§10.5), has
    /// each component at the first of its instants until user graphs take the
    /// rest (DESIGN §16, M8b).
    #[must_use]
    pub fn aligned(
        graph: &Graph,
        components: &[Component],
        feedback: &[FeedbackEdge],
        kernel: Kernel,
        operators: usize,
    ) -> Self {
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
        // Each operator's component, whose operators take one another's values
        // at their instant under a kernel.
        let count = graph.operators();
        let mut component_of = vec![usize::MAX; count];
        for (index, component) in components.iter().enumerate() {
            for &k in component.operators() {
                if let Some(slot) = component_of.get_mut(k) {
                    *slot = index;
                }
            }
        }
        let mut modulators = Vec::new();
        let mut runs = Vec::with_capacity(count);
        for k in 0..count {
            let start = modulators.len();
            modulators.extend(graph.edges_to(k).iter().map(|edge| Modulator {
                from: edge.from,
                feedback: closing.contains(&(edge.from, edge.to)),
                inner: component_of.get(edge.from) == component_of.get(k),
            }));
            runs.push(Run {
                start,
                len: modulators.len() - start,
            });
        }
        let output = need(operators.max(count), kernel).unwrap_or(0);
        let mut leads = vec![None; count];
        if let Some(alignment) = Alignment::new(graph, components, kernel, output) {
            for evaluation in alignment.evaluations() {
                let lead = output.saturating_sub(evaluation.offset);
                let operators = components
                    .get(evaluation.component)
                    .map_or(&[][..], Component::operators);
                for &k in operators {
                    if let Some(slot) = leads.get_mut(k)
                        && slot.is_none()
                    {
                        *slot = Some(lead);
                    }
                }
            }
        }
        Self {
            stages,
            members,
            modulators,
            runs,
            carriers: graph.carriers().to_vec(),
            leads: leads.into_iter().map(|lead| lead.unwrap_or(0)).collect(),
            kernel,
        }
    }

    /// A plan with room for any plan of so many operators, empty: its memory
    /// taken now, as the engine is prepared and never on the audio thread,
    /// or none where it cannot be had. A graph of N operators has at most N
    /// stages, N operators on loops and N² edges, one for each ordered pair
    /// of its operators, a self-loop's among them (MATH §8.4).
    #[must_use]
    pub fn room(operators: usize) -> Option<Self> {
        let mut plan = Self {
            stages: Vec::new(),
            members: Vec::new(),
            modulators: Vec::new(),
            runs: Vec::new(),
            carriers: Vec::new(),
            leads: Vec::new(),
            kernel: POINT,
        };
        plan.stages.try_reserve_exact(operators).ok()?;
        plan.members.try_reserve_exact(operators).ok()?;
        plan.modulators
            .try_reserve_exact(operators.checked_mul(operators)?)
            .ok()?;
        plan.runs.try_reserve_exact(operators).ok()?;
        plan.carriers.try_reserve_exact(operators).ok()?;
        plan.leads.try_reserve_exact(operators).ok()?;
        Some(plan)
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
            && other.leads.len() <= self.leads.capacity()
    }

    /// Copies another plan into its own room, neither allocating nor freeing
    /// memory, and tells whether it did: false, and nothing copied, where its
    /// room does not hold the other ([`Plan::has_room_for`]).
    pub fn copy_from(&mut self, other: &Self) -> bool {
        let fits = self.has_room_for(other);
        if fits {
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
            self.leads.clear();
            self.leads.extend_from_slice(&other.leads);
            self.kernel = other.kernel;
        }
        fits
    }

    /// Its carriers, ascending, whose outputs the voice's output sums.
    #[must_use]
    pub fn carriers(&self) -> &[usize] {
        &self.carriers
    }

    /// The kernel under which it was planned.
    #[must_use]
    pub const fn kernel(&self) -> Kernel {
        self.kernel
    }

    /// Operator k's lead, the half engine samples by which the instant at
    /// which it is evaluated follows the output's (MATH §10.5), 0 beyond its
    /// operators.
    #[must_use]
    pub fn lead(&self, k: usize) -> u64 {
        self.leads.get(k).copied().unwrap_or(0)
    }

    /// The greatest of its operators' leads, which the records that a voice
    /// keeps reach.
    #[must_use]
    pub fn reach(&self) -> u64 {
        self.leads.iter().copied().max().unwrap_or(0)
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
    /// take at an instant (MATH §9.5), with the self-loop's κ: each
    /// self-loop's, where nothing else modulates its operator and its κ is not
    /// 0, in the stages' order. The form takes the frequency where the loop
    /// gain, at most `feedback.beta_clamp` in magnitude under `clamp`, lies
    /// below `feedback.series_beta_max` in magnitude.
    pub fn series_operators(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage)
                if stage.kappa != 0.0 && self.order(stage).len() == 1 && self.unmodulated(stage.to) =>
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

    /// The lag of each feedback stage over an engine sample whose operators'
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
        start: &[(f64, f64)],
        end: &[(f64, f64)],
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
            let ends = [start, end].map(|at| self.gain(stage, |k| at[k].1).abs());
            let largest = ends[0].at_least(ends[1]);
            let tau = feedback::lag(largest, settings.relaxation_onset, settings.tau_s);
            let steps = if tau > 0.0 {
                feedback::substeps(largest, tau, sample_rate, settings.max_substeps)
                    .max(1)
                    .saturating_mul(settings.substep_factor.max(1))
            } else {
                0
            };
            *lag = Lag { tau, steps };
        }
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
        let Memory {
            lagged,
            fresh,
            lagging,
            scratch,
            slopes,
            from,
            to,
            ..
        } = memory;
        let stages = self.stages.iter().filter_map(|stage| match stage {
            Stage::Feedback(stage) => Some(stage),
            Stage::Operator(_) | Stage::Silent(_) => None,
        });
        let mut first = 0_usize;
        for (n, stage) in stages.enumerate() {
            let Some(&Lag { tau, steps }) = sampled.lags.get(n) else {
                return;
            };
            let order = self.order(stage);
            // Its operators' values at its substeps' instants.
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
            let entered = stage.to;
            if fresh[entered] {
                continue;
            }
            lagging[entered] = tau > 0.0;
            if tau <= 0.0 {
                continue;
            }
            let a = finite(1.0 / (2.0 * tau * sample_rate * f64::from(steps)));
            scratch[..count].copy_from_slice(&before[..count]);
            from[..count].copy_from_slice(&sampled.start[..count]);
            let mut value = lagged[entered];
            let mut instants = values.chunks_exact(order.len().max(1));
            for j in 1..=steps {
                if j >= steps {
                    to[..count].copy_from_slice(&sampled.end[..count]);
                } else if let Some(instant) = instants.next() {
                    // The stage's own operators alone: the others are not read.
                    for (&k, &value) in order.iter().zip(instant) {
                        to[k] = value;
                    }
                }
                let yielded = self.chain(stage, stage.kappa, value, |k| from[k], scratch, slopes);
                let bound = to[stage.from].1;
                value = feedback::trapezoid(
                    value,
                    yielded.value,
                    a,
                    bound,
                    stage.kappa,
                    settings.max_iterations,
                    |fed| self.chain(stage, stage.kappa, fed, |k| to[k], scratch, slopes),
                );
                core::mem::swap(from, to);
            }
            lagged[entered] = value;
        }
    }

    /// The operators' outputs at an engine sample's instant, written into
    /// `outputs` by their indices, and the carriers' sum (MATH §1, §8.2):
    /// `at(k)` gives operator k's θ in turns and its gain g there, after the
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
        at: impl Fn(usize) -> (f64, f64),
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
                    let (phase, gain) = at(*k);
                    let turns = phase + self.modulation(*k, outputs, 0.0, 0.0);
                    outputs[*k] = finite(gain * sin2pi(turns));
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k] = 0.0;
                    }
                }
                Stage::Feedback(stage) => self.feedback(stage, memory, &at, settings, &mut series, outputs),
            }
        }
        self.carriers
            .iter()
            .fold(0.0, |sum, &carrier| finite(sum + outputs[carrier]))
    }

    /// The operators' outputs, into `outputs` by their indices, and the
    /// carriers' sum at the output's instant under the plan's kernel of order
    /// 1 or 2 (MATH §10): each component at its own instant, which follows the
    /// output's by its lead (§10.5), the components in their order, each
    /// operator's x = θ + μ there (§10.1) and its output averaged by the kernel
    /// about the instant that the lead stamps, the carriers' the output's, and
    /// its value g sin 2πx at its instant, which the operators of its component
    /// and, under `adaa.modulators = false`, those that it modulates take.
    /// `recorded(k, j)` gives what the voice recorded of operator k at the
    /// j-th engine sample after the output's instant, 0 for the output's own,
    /// as far as [`Plan::reach`] goes. Where the memory or `outputs` holds
    /// fewer operators than the plan, nothing is written and the sum is 0.
    ///
    /// ADAA-2 takes the tent of §10.3 from two samples' sides: the side of the
    /// sample that ends at the operator's instant, from x at its start, the
    /// value after the events there, with its increment, the phase's over the
    /// sample and μ's difference (§10.1), and the side that the operator's
    /// last evaluation took; each times the gain at the centre, the instant
    /// between them, from its own side (§10.9), before the events there for the
    /// earlier and after them for the later, so that a phase that a key-on
    /// resets, a gain that it starts and a voice's first note, before which the
    /// gain is 0, are averaged as they jump. ADAA-1 at a whole sample's instant
    /// takes its sample's box (§10.2) times the gain at the sample's middle;
    /// at a half sample's, the box from x at the last evaluation's instant to
    /// x at its own: one part where nothing jumps at the sample's instant
    /// between them, its gain the one there, and two halves where something
    /// does, §10.9's parts, the phases on their own sides and μ linear, each
    /// times the gain there from its own side. A jump within a sample is
    /// averaged as though there were none. A component at κ = 0 gives its
    /// operators' plain outputs averaged (§10.8); one at another κ, its point
    /// solution at its instant, unaveraged, until the feedback stages' kernels
    /// come, before which the engine takes no kernel (DESIGN §16). An operator
    /// whose kernel restarts ([`Memory::restart`]) takes its x held still
    /// before its instant, so that its first average is its value there times
    /// the gain at the centre (§10.9).
    pub fn averaged(
        &self,
        memory: &mut Memory,
        recorded: impl Fn(usize, u64) -> Recorded,
        settings: &Feedback,
        outputs: &mut [f64],
    ) -> f64 {
        let count = self.operators();
        if !memory.holds(count) || outputs.len() < count {
            return 0.0;
        }
        for stage in &self.stages {
            match stage {
                Stage::Operator(k) => self.average(*k, memory, &recorded, outputs),
                Stage::Feedback(stage) if stage.kappa == 0.0 => {
                    for &k in self.order(stage) {
                        self.average(k, memory, &recorded, outputs);
                    }
                }
                Stage::Feedback(stage) => {
                    let lead = self.lead(stage.to);
                    let at = |k: usize| {
                        let values = recorded(k, lead.div_ceil(2));
                        if lead.is_multiple_of(2) {
                            values.after
                        } else {
                            values.middle
                        }
                    };
                    self.feedback(stage, memory, &at, settings, &mut None, outputs);
                    for &k in self.order(stage) {
                        memory.points[k] = outputs[k];
                    }
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k] = 0.0;
                        memory.points[k] = 0.0;
                    }
                }
            }
        }
        self.carriers
            .iter()
            .fold(0.0, |sum, &carrier| finite(sum + outputs[carrier]))
    }

    /// Operator k's average by the kernel, into `outputs`, and its value at
    /// its instant, into the memory's points (see [`Plan::averaged`]). Its μ
    /// adds its modulators' outputs in their ascending order: the average of
    /// one outside its component where the kernel averages the outputs that
    /// modulate, else its value, and the value of one within it; its feedback
    /// edge's term is 0, its κ being 0.
    fn average(&self, k: usize, memory: &mut Memory, recorded: &impl Fn(usize, u64) -> Recorded, outputs: &mut [f64]) {
        let modulators_averaged = self.kernel.order > 0 && self.kernel.modulators;
        let mu = self.modulators_of(k).iter().fold(0.0, |sum, modulator| {
            let term = if modulator.feedback {
                0.0
            } else if modulator.inner || !modulators_averaged {
                memory.points[modulator.from]
            } else {
                outputs[modulator.from]
            };
            finite(sum + term)
        });
        let lead = self.lead(k);
        let restart = core::mem::replace(&mut memory.restart[k], false);
        let before = memory.mu[k];
        let increment = |step: f64| finite(step + finite(mu - before));
        let (averaged, point, x) = if lead.is_multiple_of(2) {
            let now = recorded(k, lead / 2);
            let turns = now.after.0 + mu;
            let x = reduced(turns);
            let point = finite(now.after.1 * sin2pi(turns));
            let (start, delta) = if restart {
                (x, 0.0)
            } else {
                (memory.start[k], increment(now.step))
            };
            let averaged = if self.kernel.order >= 2 {
                let centre = recorded(k, (lead / 2).saturating_sub(1));
                let side = adaa::side(0.5_f64.mul_add(delta, start), delta);
                let earlier = if restart { side } else { memory.side[k] };
                memory.side[k] = side;
                let (before, after) = (centre.before.1, centre.after.1);
                if same(before, after) {
                    finite(after * adaa::tent(side, earlier))
                } else {
                    let early = finite(before * 0.5_f64.mul_add(earlier.0, -earlier.1 / TAU));
                    finite(early + finite(after * 0.5_f64.mul_add(side.0, side.1 / TAU)))
                }
            } else {
                finite(now.middle.1 * adaa::first_order(start, delta))
            };
            (averaged, point, x)
        } else {
            let index = lead.div_ceil(2);
            let (now, previous) = (recorded(k, index), recorded(k, index.saturating_sub(1)));
            let turns = now.middle.0 + mu;
            let x = reduced(turns);
            let point = finite(now.middle.1 * sin2pi(turns));
            let (before, after) = (previous.before, previous.after);
            let averaged = if restart {
                let value = sin2pi(x);
                if same(before.1, after.1) {
                    finite(after.1 * value)
                } else {
                    finite(finite(0.5 * before.1 * value) + finite(0.5 * after.1 * value))
                }
            } else {
                let start = memory.start[k];
                // The second half of the sample before, which the box takes
                // from x at the last evaluation's instant to the sample's.
                let second = finite(previous.step - previous.first);
                if same(before.0, after.0) && same(before.1, after.1) {
                    finite(after.1 * adaa::first_order(start, increment(finite(second + now.first))))
                } else {
                    let middle = f64::midpoint(memory.mu[k], mu);
                    let early = finite(second + finite(middle - memory.mu[k]));
                    let late = finite(now.first + finite(mu - middle));
                    let joined = reduced(after.0 + middle);
                    let a = adaa::part(0.5_f64.mul_add(early, start), early, 0.5, 1.0, 0.0);
                    let b = adaa::part(0.5_f64.mul_add(late, joined), late, 0.5, 1.0, 0.0);
                    finite(finite(before.1 * a) + finite(after.1 * b))
                }
            };
            (averaged, point, x)
        };
        outputs[k] = averaged;
        memory.points[k] = point;
        memory.start[k] = x;
        memory.mu[k] = mu;
    }

    /// A feedback stage's outputs at the sample's instant (see
    /// [`Plan::output`]).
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
                    lagged[to] = self.kepler(stage, at, settings, None, series, outputs);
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
                    lagged[to] = self.kepler(stage, at, settings, Some(settings.beta_clamp), series, outputs);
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
    /// at θ + μ, its modulators' outputs but its own in μ, with |β| clamped
    /// where a clamp is given, which it gives; its output, written into
    /// outputs, is that solution, or the band-limited form where the series is
    /// given, nothing else modulates the operator and |β| lies below
    /// `feedback.series_beta_max` (MATH §9.5). At κ = 0, FB 0, both are the
    /// plain operator's output g sin 2π(θ + μ), as an operator on no loop gives
    /// it, bit for bit (MATH §9.1, §10.8).
    fn kepler(
        &self,
        stage: &Loop,
        at: &impl Fn(usize) -> (f64, f64),
        settings: &Feedback,
        clamp: Option<f64>,
        series: &mut Option<Series<'_>>,
        outputs: &mut [f64],
    ) -> f64 {
        let to = stage.to;
        let (phase, gain) = at(to);
        let turns = phase + self.modulation(to, outputs, 0.0, 0.0);
        if stage.kappa == 0.0 {
            // FB 0: the plain operator's output, Θ = Φ (MATH §9.1, §10.8).
            let plain = finite(gain * sin2pi(turns));
            outputs[to] = plain;
            return plain;
        }
        let beta = feedback::beta(stage.kappa, gain);
        let beta = clamp.map_or(beta, |clamp| beta.clamp(-clamp, clamp));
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
            slopes[k] = finite(finite(gain * TAU * cos2pi(turns)) * slope);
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

/// x reduced to [−½, ½] by its nearest whole number of turns, exactly.
fn reduced(x: f64) -> f64 {
    x - x.round_ties_even()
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
    /// Under a kernel (MATH §10), each operator's μ at its last evaluation.
    mu: Vec<f64>,
    /// x there, after the events, reduced to [−½, ½].
    start: Vec<f64>,
    /// The side of the triangular kernel that its last evaluation took
    /// (§10.3).
    side: Vec<(f64, f64)>,
    /// Whether its kernel restarts at its next evaluation (§10.9).
    restart: Vec<bool>,
    /// Its value at its instant, which the operators of its component and
    /// those that take its value rather than its average take.
    points: Vec<f64>,
}

impl Memory {
    /// A memory for a voice of so many operators, renewed, or none where the
    /// memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        fn filled<T: Clone>(operators: usize, value: T) -> Option<Vec<T>> {
            let mut values = Vec::new();
            values.try_reserve_exact(operators).ok()?;
            values.resize(operators, value);
            Some(values)
        }
        Some(Self {
            lagged: filled(operators, 0.0)?,
            before: filled(operators, 0.0)?,
            fresh: filled(operators, true)?,
            lagging: filled(operators, false)?,
            scratch: filled(operators, 0.0)?,
            slopes: filled(operators, 0.0)?,
            from: filled(operators, (0.0, 0.0))?,
            to: filled(operators, (0.0, 0.0))?,
            mu: filled(operators, 0.0)?,
            start: filled(operators, 0.0)?,
            side: filled(operators, (0.0, 0.0))?,
            restart: filled(operators, false)?,
            points: filled(operators, 0.0)?,
        })
    }

    /// Whether it holds so many operators.
    fn holds(&self, operators: usize) -> bool {
        self.lagged.len() >= operators
    }

    /// Marks for a restart the kernel of each operator of an old plan to which
    /// a new plan gives other modulators, another instant or a kernel of
    /// another order, so that at its next evaluation it takes its x held still
    /// before its instant (MATH §10.9). A voice's first plan, after the empty
    /// one that it was given room for, restarts nothing: before its first note
    /// its gains are 0.
    pub fn restart(&mut self, old: &Plan, new: &Plan) {
        let operators = new.operators().min(old.operators());
        for (k, mark) in self.restart.iter_mut().enumerate().take(operators) {
            *mark |= old.kernel != new.kernel
                || old.leads.get(k) != new.leads.get(k)
                || old.modulators_of(k) != new.modulators_of(k);
        }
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

    /// Sets each state whose magnitude lies below 2⁻⁵⁰⁰ to 0, as MATH §13.4
    /// does at every engine sample.
    pub fn flush(&mut self) {
        for state in self.lagged.iter_mut().chain(self.before.iter_mut()) {
            if state.abs() < TINY {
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
