// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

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

mod run;

use std::f64::consts::TAU;

use keptone_math::adaa;
use keptone_math::kapteyn::Table;
use keptone_math::room::{empty, filled};
use keptone_math::{MinMax, cos2pi, sin2pi};
use keptone_model::graph::{Graph, Kind};

use super::Component;
use super::alignment::{Alignment, Input, Kernel, need};
use crate::binary64::{count_f64, finite, same};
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

/// What a voice recorded of an operator at an engine sample, as a kernel of
/// MATH §10 takes it: θ in turns and g at the sample's instant after its
/// events and before them, the phase's increment over the sample, and θ and g
/// at the sample's middle with the increment over its first half, which
/// ADAA-1 takes; and for an operator whose self-loop the band-limited form
/// may take (§9.5, §10.8), its frequency at the instant and, under ADAA-1, at
/// the middle. A gain and a frequency after the events are 0 where the voice
/// does not sound there, and the values before them, the increments and the
/// middle's are 0 where it did not sound over the sample, so that before a
/// voice's first note its gain is 0 (§10.9).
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
    /// The operator's frequency at the sample's instant after its events, in
    /// cycles an engine sample, where the voice recorded it there for the
    /// band-limited form, its loop gain lying below `feedback.series_beta_max`
    /// at the graph that the voice recorded it by, and 0 elsewhere.
    pub frequency: f64,
    /// Under ADAA-1, its frequency at the sample's middle, recorded alike.
    pub middle_frequency: f64,
}

/// The weight that a kernel gives a part of a sample, t the samples from
/// the sample's start (MATH §10.3, §10.9).
#[derive(Debug, Clone, Copy)]
enum Weight {
    /// ADAA-1's box, 1.
    Box,
    /// The tent's later side, 1 − t.
    Falling,
    /// Its earlier side, t.
    Rising,
}

/// A part of a sample between the jumps inside it (MATH §10.9), on which x
/// is linear, or, of a self-loop's delay-free solution, Φ.
#[derive(Debug, Clone, Copy)]
struct Part {
    /// Its place among the sample's parts: the jump before it is one less.
    index: usize,
    /// The samples from the sample's start to its start.
    start: f64,
    /// To its end.
    end: f64,
    /// x at its midpoint, in turns, or Θ's for a self-loop's.
    midpoint: f64,
    /// x's increment over it, or Θ's for a self-loop's.
    increment: f64,
    /// For a self-loop's delay-free solution, β over it: the mean of β at its
    /// ends, as a sample's side takes it (§10.8). None for any other
    /// operator.
    beta: Option<f64>,
}

impl Part {
    /// Its integral under a weight, ∫(α + γt) sin 2πx dt over it, from the
    /// weight at its midpoint and its slope ([`adaa::part`]); or, a
    /// self-loop's, ∫(α + γt) sin Θ dt, L(wB − γLC/(2π)) with §10.8's B and
    /// C of its own two Θs ([`adaa::kepler_side`]).
    fn integral(self, weight: Weight) -> f64 {
        let length = self.end - self.start;
        let middle = 0.5_f64.mul_add(length, self.start);
        let (at, slope) = match weight {
            Weight::Box => (1.0, 0.0),
            Weight::Falling => (1.0 - middle, -1.0),
            Weight::Rising => (middle, 1.0),
        };
        match self.beta {
            None => adaa::part(self.midpoint, self.increment, length, at, slope),
            Some(beta) => {
                let (average, slopes) = adaa::kepler_side(self.midpoint, self.increment, beta);
                finite(length * finite(at * average - slope * length * slopes / TAU))
            }
        }
    }
}

/// The parts of a window of a sample that the jumps inside it split (MATH
/// §10.9), x linear on each: the window's start and end each as the samples
/// from the sample's start and the phase's increment from the sample's start
/// to it, a whole sample [(0, 0), (1, its increment)]; from x at the window's
/// start, `start`, the phase's increments to each jump and to the window's
/// end, and μ's rate over the window, `rate`, in turns a sample, μ taken
/// linearly in time.
fn parts(start: f64, window: [(f64, f64); 2], rate: f64, jumps: &[Jump]) -> impl Iterator<Item = Part> + '_ {
    let [(origin, first), end] = window;
    (0..=jumps.len()).map(move |index| {
        let (from, before) = index
            .checked_sub(1)
            .map_or((origin, first), |jump| (jumps[jump].at, jumps[jump].step));
        let (to, after) = jumps.get(index).map_or(end, |jump| (jump.at, jump.step));
        let increment = finite(finite(after - before) + finite((to - from) * rate));
        let at_start = finite(finite(start + finite(before - first)) + finite((from - origin) * rate));
        Part {
            index,
            start: from,
            end: to,
            midpoint: finite(0.5_f64.mul_add(increment, at_start)),
            increment,
            beta: None,
        }
    })
}

/// A window of a sample of a self-loop's delay-free solution as its parts take
/// it (MATH §10.9): Θ at its start, its ends, Θ's increment from its start to
/// its end and β at its ends, each on the window's side of a jump there, and
/// what solves Θ at the jumps inside it.
#[derive(Debug, Clone, Copy)]
struct Window {
    /// Θ at its start, in turns.
    start: f64,
    /// Its start and end, each as the samples from the sample's start and
    /// the phase's increment from there.
    bounds: [(f64, f64); 2],
    /// Θ's increment from its start to its end.
    increment: f64,
    /// β at its start and at its end.
    betas: (f64, f64),
    /// μ at its start, with the feedback edge's term, Θ − Φ.
    mu: f64,
    /// μ without the term at its start, and its rate a sample over the
    /// window, μ's other terms taken linearly in time.
    outer: (f64, f64),
    /// κ over the window.
    kappa: f64,
    /// β's clamp under `feedback.model = clamp`.
    clamp: Option<f64>,
    /// `feedback.max_iterations`.
    iterations: u64,
}

/// The parts of a window of a self-loop's sample between the jumps of its
/// gain inside it (MATH §10.9), in Θ: at each jump, Θ solved anew on either
/// side, at Φ = θ + μ's other terms there and β = 2πκg of the gain on that
/// side, as an instant where the gain jumps solves it; each part from Θ at its
/// start to Θ at its end, each on the part's own side, its β the mean of β
/// there, as a sample's side takes it (§10.8). Where nothing jumps, the window
/// is one part.
fn kepler_parts(window: Window, jumps: &[Jump]) -> impl Iterator<Item = Part> + '_ {
    let [(origin, first), (end, _)] = window.bounds;
    // Θ's increment from the window's start to a jump, and β there, on the
    // side of a gain.
    let side = move |jump: &Jump, gain: f64| {
        let outer = finite(window.outer.0 + finite((jump.at - origin) * window.outer.1));
        let beta = looped_beta(window.kappa, gain, window.clamp);
        let offset = feedback::solved(jump.turns + outer, beta, window.iterations).offset;
        let from = finite(finite(jump.step - first) + finite(finite(outer + offset) - window.mu));
        (from, beta)
    };
    (0..=jumps.len()).map(move |index| {
        let (from, (low, low_beta)) = index.checked_sub(1).map_or((origin, (0.0, window.betas.0)), |jump| {
            (jumps[jump].at, side(&jumps[jump], jumps[jump].after))
        });
        let (to, (high, high_beta)) = jumps
            .get(index)
            .map_or((end, (window.increment, window.betas.1)), |jump| {
                (jump.at, side(jump, jump.before))
            });
        let increment = finite(high - low);
        Part {
            index,
            start: from,
            end: to,
            midpoint: finite(0.5_f64.mul_add(increment, finite(window.start + low))),
            increment,
            beta: Some(f64::midpoint(low_beta, high_beta)),
        }
    })
}

/// The parts of a window of a sample, a plain operator's or a self-loop's.
enum Split<A, B> {
    /// x linear on each ([`parts`]).
    Plain(A),
    /// In Θ ([`kepler_parts`]).
    Looped(B),
}

impl<A: Iterator<Item = Part>, B: Iterator<Item = Part>> Iterator for Split<A, B> {
    type Item = Part;

    fn next(&mut self) -> Option<Part> {
        match self {
            Self::Plain(parts) => parts.next(),
            Self::Looped(parts) => parts.next(),
        }
    }
}

/// A window's parts between the jumps inside it: a self-loop's in Θ where
/// `looped` gives its window, another operator's from x at the window's start
/// as [`parts`] takes them.
fn split_parts(
    looped: Option<Window>,
    start: f64,
    window: [(f64, f64); 2],
    rate: f64,
    jumps: &[Jump],
) -> Split<impl Iterator<Item = Part> + '_, impl Iterator<Item = Part> + '_> {
    match looped {
        Some(looped) => Split::Looped(kepler_parts(looped, jumps)),
        None => Split::Plain(parts(start, window, rate, jumps)),
    }
}

/// A jump of an operator's gain inside an engine sample (MATH §10.9), as a
/// voice records it, or a boundary of the equal parts into which a sample
/// whose jumps would make more parts than `osc.max_pieces` is split, at which
/// the gain is the same on either side: the samples from the sample's start
/// to it, θ there in turns and the phase's increment from the sample's start
/// to it, and g just before it and from it on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Jump {
    /// The samples from the sample's start to it, in (0, 1).
    pub at: f64,
    /// θ there, in turns.
    pub turns: f64,
    /// The phase's increment from the sample's start to it, in turns, as the
    /// walk of a span gives it (MATH §2.5), not reduced: a part's increment
    /// may pass half a turn.
    pub step: f64,
    /// g just before it.
    pub before: f64,
    /// g from it on.
    pub after: f64,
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

/// What a self-loop's band-limited form takes under a kernel (MATH §10.8):
/// the table of the Kapteyn coefficients and room for a sample's
/// coefficients, the table's terms at most; the frequencies come with the
/// voice's records ([`Recorded`]).
pub struct Kapteyn<'a> {
    /// The table of the coefficients.
    pub table: &'a Table,
    /// Room for a sample's coefficients.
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

/// An evaluation of a component under a kernel (MATH §10.5): the component's
/// stage, its lead, the half engine samples by which its instant follows the
/// output's, and the inputs of its operators from outside the component, a
/// run of the plan's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Evaluated {
    /// The component's stage, by its index.
    stage: usize,
    /// Its lead.
    lead: u64,
    /// Its operators' inputs from outside the component.
    inputs: Run,
}

/// An output that an operator takes from outside its component, or that the
/// output takes from a carrier (MATH §10.5): the operator that takes it, the
/// one that gives it, the slot of the evaluation that gives it ([`slot`]),
/// whether it is that evaluation's average rather than its value at its
/// instant, and the samples back at which the evaluation gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Taken {
    /// The operator that takes it, the carrier itself for the output.
    to: usize,
    /// The operator that gives it.
    from: usize,
    /// The slot of the evaluation that gives it.
    slot: usize,
    /// Whether it is the average.
    averaged: bool,
    /// The samples back at which the evaluation gave it.
    back: u64,
}

/// The slot of operator k's evaluation at a lead: 2k at a whole sample's
/// instant and 2k + 1 at a half sample's, as an operator is evaluated once at
/// most at each (MATH §10.5).
fn slot(k: usize, lead: u64) -> usize {
    2 * k + usize::from(!lead.is_multiple_of(2))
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
/// §9.7, §10.10).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Returned {
    /// The relaxation's Y or the recurrence's mean there, or the value from which a
    /// loop's delay-free solution is looked for.
    pub value: f64,
    /// Whether the relaxation lags there, as over the sample that ends there or
    /// holds it, none for a memory renewed there, which its loop gain there says.
    pub lagging: Option<bool>,
}

/// A self-loop's output as a jet by its band-limited form (MATH §9.5, §10.10), from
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
        0,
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
    /// The evaluations under its kernel, in their order, each after those
    /// that give its inputs (MATH §10.5).
    evaluations: Vec<Evaluated>,
    /// Their operators' inputs from outside their components.
    takes: Vec<Taken>,
    /// The carriers' outputs that the output takes, ascending.
    gives: Vec<Taken>,
    /// The kernel of MATH §10 under which it was planned.
    kernel: Kernel,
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
            evaluations: copied(&self.evaluations, self.evaluations.capacity()),
            takes: copied(&self.takes, self.takes.capacity()),
            gives: copied(&self.gives, self.gives.capacity()),
            kernel: self.kernel,
            ways: copied(&self.ways, self.ways.capacity()),
            length: self.length,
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
    /// Its evaluations are the graph's alignment's ([`Alignment`]), taken with
    /// the output at the [`need`] of every graph of that many operators, so
    /// that a lead, the half engine samples by which an evaluation's instant
    /// follows the output's, does not depend on sₒᵤₜ, which is at least that
    /// need (MATH §10.5): a component is evaluated once at the latest of its
    /// instants that lie whole samples apart and once more where it is needed
    /// half a sample from them, and an operator that takes an output that an
    /// evaluation gave samples before reads it from the memory's history.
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
        let (evaluations, takes, gives) = evaluated(graph, components, kernel, need(operators.max(count), kernel));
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
            evaluations,
            takes,
            gives,
            kernel,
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
        // An alignment evaluates a component twice at most, and each takes
        // the edges into it from outside it.
        plan.evaluations = empty(operators.checked_mul(2)?)?;
        plan.takes = empty(edges.checked_mul(2)?)?;
        plan.gives = empty(operators)?;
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
            evaluations: Vec::new(),
            takes: Vec::new(),
            gives: Vec::new(),
            kernel: POINT,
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
            && other.evaluations.len() <= self.evaluations.capacity()
            && other.takes.len() <= self.takes.capacity()
            && other.gives.len() <= self.gives.capacity()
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
            evaluations,
            takes,
            gives,
            kernel,
            ways,
            length,
        } = self;
        stages.clear();
        members.clear();
        modulators.clear();
        runs.clear();
        carriers.clear();
        evaluations.clear();
        takes.clear();
        gives.clear();
        *kernel = POINT;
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
        self.evaluations.clear();
        self.evaluations.extend_from_slice(&other.evaluations);
        self.takes.clear();
        self.takes.extend_from_slice(&other.takes);
        self.gives.clear();
        self.gives.extend_from_slice(&other.gives);
        self.kernel = other.kernel;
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

    /// The kernel under which it was planned.
    #[must_use]
    pub const fn kernel(&self) -> Kernel {
        self.kernel
    }

    /// The greatest of its evaluations' leads, the half engine samples by
    /// which their instants follow the output's (MATH §10.5), which the
    /// records that a voice keeps reach.
    #[must_use]
    pub fn reach(&self) -> u64 {
        self.evaluations
            .iter()
            .map(|evaluation| evaluation.lead)
            .max()
            .unwrap_or(0)
    }

    /// A stage's operators.
    fn members_of<'s>(&'s self, stage: &'s Stage) -> &'s [usize] {
        match stage {
            Stage::Operator(k) => core::slice::from_ref(k),
            Stage::Feedback(stage) => self.order(stage),
            Stage::Silent(operators) => operators.of(&self.members),
        }
    }

    /// The lead of operator k's evaluation in a slot's class, 0 at whole
    /// samples' instants and 1 at half samples', none where it has none.
    fn lead_of(&self, k: usize, class: usize) -> Option<u64> {
        self.evaluations
            .iter()
            .filter(|evaluation| slot(k, evaluation.lead) == 2 * k + class)
            .find(|evaluation| {
                self.stages
                    .get(evaluation.stage)
                    .is_some_and(|stage| self.members_of(stage).contains(&k))
            })
            .map(|evaluation| evaluation.lead)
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
    /// records, so many samples into it, for the jets there (MATH §9.6, §10.10): by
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
                    self.feedback(&stage, memory, &values, settings, &mut series, outputs, &[]);
                }
            }
        }
        self.carriers
            .iter()
            .fold(0.0, |sum, &carrier| finite(sum + outputs[carrier]))
    }

    /// The operators' outputs and the carriers' sum at an instant as jets, on
    /// one side of it (MATH §10.10), each operator's θ and g as jets by `values`:
    /// y = g·sin 2π(θ + μ), μ the sum of its modulators' outputs, into
    /// `outputs` by the operators' indices, the components in their order;
    /// a silent component's operators 0, and a feedback component's as its loop
    /// gives them (MATH §10.10) from what it feeds back there, `returned` by the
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
    /// (MATH §10.10), into `outputs`, those of its modulators outside it there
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

    /// The operators' outputs, into `outputs` by their indices, and the
    /// carriers' sum at the output's instant under the plan's kernel of order
    /// 1 or 2 (MATH §10): each component at its own instant, which follows the
    /// output's by its lead (§10.5), the components in their order, each
    /// operator's x = θ + μ there (§10.1) and its output averaged by the kernel
    /// about the instant that the lead stamps, the carriers' the output's, and
    /// its value g sin 2πx at its instant, which the operators of its component
    /// and, under `adaa.modulators = false`, those that it modulates take.
    /// `recorded(k, j)` gives what the voice recorded of operator k at the
    /// j-th engine sample after the output's instant, `at`, 0 for the output's own,
    /// as far as [`Plan::reach`] goes. An operator on no path to the output,
    /// which no evaluation takes, gives 0. Where the memory or `outputs` holds
    /// fewer operators than the plan, nothing is written and the sum is 0.
    ///
    /// ADAA-2 takes the tent of §10.3 from two samples' sides: the side of the
    /// sample that ends at the operator's instant, from x at its start, the
    /// value after the events there, with its increment, the phase's over the
    /// sample and μ's difference (§10.1), and the side that the operator's last
    /// evaluation took; each times the gain at the centre, the instant between
    /// them, from its own side (§10.9), before the events there for the earlier
    /// and after them for the later, so that a phase that a key-on resets, a
    /// gain that it starts and a voice's first note, before which the gain is
    /// 0, are averaged as they jump. ADAA-1 at a whole sample's instant takes
    /// its sample's box (§10.2) times the gain at the sample's middle; at a
    /// half sample's, the box from x at the last evaluation's instant to x at
    /// its own: one part where nothing jumps at the sample's instant between
    /// them, its gain the one there, and two halves where something does,
    /// §10.9's parts, the phases on their own sides and μ linear, each times
    /// the gain there from its own side. A sample whose gain jumps inside it,
    /// as `jumps(k, j)` gives the voice's record of the jumps ([`Jump`]), is
    /// split there into parts, at a whole sample's instant and at a half
    /// sample's alike, each part times the gain at its instant nearest the
    /// kernel's centre from its own side (§10.9), the tent's earlier side as
    /// its sample was split when it was the later: x linear on each part, or,
    /// of a self-loop's delay-free solution, Φ, Θ solved anew on either side of
    /// each jump and each part's β the mean of β at its ends. A component at
    /// κ = 0 gives its operators' plain outputs averaged (§10.8); one at
    /// another κ is solved at its instant by its model, as [`Plan::output`]
    /// solves it, and each of its operators averaged on its solved phase, the
    /// solution's term in μ, a self-loop's delay-free solution in Θ by §10.8's
    /// sides, Θ at a sample's end before its events solved anew where θ, g or
    /// κ jump there, and β the mean of β at the sample's ends. Where `series` gives the table, such a
    /// self-loop that nothing else modulates takes §9.5's band-limited form:
    /// its value at its instant, where an operator takes that value, and its
    /// average, where an operator or the output takes that, the series weighted
    /// by the kernel's response at the stamp (MATH §10.8), the frequencies
    /// those that the voice recorded ([`Recorded`]). An operator whose kernel
    /// restarts ([`Memory::restart`]) takes its x held still before its
    /// instant, so that its first average is its value there times the gain at
    /// the centre, and an output that an evaluation takes of it from samples
    /// before the restart is that first one (§10.9).
    pub fn averaged<'j>(
        &self,
        memory: &mut Memory,
        (output_at, recorded): (Instant, impl Fn(usize, u64) -> Recorded),
        jumps: impl Fn(usize, u64) -> &'j [Jump],
        settings: &Feedback,
        mut series: Option<Kapteyn<'_>>,
        outputs: &mut [f64],
    ) -> f64 {
        let count = self.operators();
        if !memory.holds(count) || outputs.len() < count {
            return 0.0;
        }
        // An operator on no path to the output has no instant and gives
        // nothing (MATH §10.5).
        outputs[..count].fill(0.0);
        for evaluation in &self.evaluations {
            let Some(stage) = self.stages.get(evaluation.stage) else {
                continue;
            };
            let lead = evaluation.lead;
            match stage {
                Stage::Operator(k) => self.average(*k, evaluation, memory, (&recorded, &jumps), outputs, None, None),
                Stage::Feedback(stage) if self.way(stage).is_zero() => {
                    for &k in self.order(stage) {
                        self.average(k, evaluation, memory, (&recorded, &jumps), outputs, None, None);
                    }
                }
                Stage::Feedback(stage) => {
                    // The stage at its evaluation's instant, its κ held there over the
                    // sample after it.
                    let instant = output_at.after(count_f64(lead) / 2.0).unwrap_or(output_at);
                    let stage = &self.stage_at(stage, instant);
                    let at = |k: usize| {
                        let values = recorded(k, lead.div_ceil(2));
                        if lead.is_multiple_of(2) {
                            values.after
                        } else {
                            values.middle
                        }
                    };
                    // A self-loop's value at its instant is §9.5's form where
                    // an operator takes it, at the frequency recorded there.
                    let frequency = |k: usize| {
                        let values = recorded(k, lead.div_ceil(2));
                        if lead.is_multiple_of(2) {
                            values.frequency
                        } else {
                            values.middle_frequency
                        }
                    };
                    let mut instant = series
                        .as_mut()
                        .filter(|_| self.taken_as(stage.to, false))
                        .map(|kapteyn| Series {
                            table: kapteyn.table,
                            room: &mut *kapteyn.room,
                            frequency: &frequency,
                        });
                    let inputs = evaluation.inputs.of(&self.takes);
                    let solution = self.feedback(stage, memory, &at, settings, &mut instant, outputs, inputs);
                    let clamp = (settings.model == FeedbackModel::Clamp).then_some(settings.beta_clamp);
                    let single = stage.order.len == 1;
                    for &k in self.order(stage) {
                        let fed = Feeding {
                            term: solution.term,
                            point: outputs[k],
                            looped: (single && k == stage.to).then_some(Looped {
                                kappa: stage.kappa,
                                band: settings.band,
                                clamp,
                                iterations: settings.max_iterations,
                                delayless: solution.delayless,
                            }),
                        };
                        self.average(
                            k,
                            evaluation,
                            memory,
                            (&recorded, &jumps),
                            outputs,
                            Some(fed),
                            series.as_mut(),
                        );
                    }
                }
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        outputs[k] = 0.0;
                        memory.give(slot(k, lead), 0.0, 0.0);
                    }
                }
            }
        }
        let sum = self
            .gives
            .iter()
            .fold(0.0, |sum, given| finite(sum + memory.taken(given)));
        memory.pass = memory.pass.wrapping_add(1);
        sum
    }

    /// Operator k's average by the kernel at an evaluation, into `outputs`,
    /// and with its value at the evaluation's instant into the memory's
    /// history (see [`Plan::averaged`]). Its μ adds its modulators' outputs in
    /// their ascending order: for one outside its component the output that
    /// the evaluation takes, the average or the value that the alignment says,
    /// given at the present sample or samples before, and for one within it
    /// its value at the instant; its feedback edge's term is 0 at κ = 0 and
    /// otherwise what its stage's solution gives (`fed`, MATH §10.8), so that
    /// x = θ + μ is the stage's solved phase, and its value then the stage's
    /// output. A self-loop's delay-free solution takes §10.8's sides in Θ,
    /// every other operator §10.3's; and where `series` gives the table, its
    /// average is §10.8's band-limited form where that stands ([`Plan::banded`]).
    #[expect(
        clippy::too_many_arguments,
        reason = "an operator's average takes all that it depends on"
    )]
    fn average<'j>(
        &self,
        k: usize,
        evaluation: &Evaluated,
        memory: &mut Memory,
        (recorded, jumps): (&impl Fn(usize, u64) -> Recorded, &impl Fn(usize, u64) -> &'j [Jump]),
        outputs: &mut [f64],
        fed: Option<Feeding>,
        series: Option<&mut Kapteyn<'_>>,
    ) {
        let lead = evaluation.lead;
        let own = slot(k, lead);
        let inputs = evaluation.inputs.of(&self.takes);
        let class = own - 2 * k;
        let mu = self.mu(k, inputs, memory, class, fed.map_or(0.0, |fed| fed.term));
        let restart = core::mem::replace(&mut memory.restart[own], false);
        let now = recorded(k, lead.div_ceil(2));
        let values = if lead.is_multiple_of(2) { now.after } else { now.middle };
        let turns = values.0 + mu;
        let x = reduced(turns);
        let point = fed.map_or_else(|| finite(values.1 * sin2pi(turns)), |fed| fed.point);
        // A self-loop's β at the instant, its κ and μ without its feedback
        // edge's term, which the ends of its sides solved anew take (§10.8).
        let looped = fed.and_then(|fed| fed.looped).map(|looped| Kept {
            looped,
            beta: looped_beta(looped.kappa, values.1, looped.clamp),
            outer: self.mu(k, inputs, memory, class, 0.0),
        });
        let taking = Taking {
            k,
            own,
            class,
            inputs,
            mu,
            x,
            restart,
            looped: looped.filter(|kept| kept.looped.delayless),
        };
        let averaged = if lead.is_multiple_of(2) {
            self.whole(&taking, memory, (recorded, jumps), lead / 2)
        } else {
            Self::half(&taking, memory, (recorded, jumps), lead.div_ceil(2))
        };
        let averaged = match (series, taking.looped) {
            (Some(kapteyn), Some(kept)) => {
                self.banded(&taking, &kept, memory, (recorded, jumps), lead, averaged, kapteyn)
            }
            _ => averaged,
        };
        outputs[k] = averaged;
        if restart {
            memory.hold(own, averaged, point);
        } else {
            memory.give(own, averaged, point);
        }
        memory.start[own] = x;
        memory.mu[own] = mu;
        if let Some(kept) = looped {
            // Whether nothing jumped at a whole sample's instant, the centre of
            // the next evaluation's tent (§10.8).
            memory.steady[own] = !restart
                && lead.is_multiple_of(2)
                && same(now.before.0, now.after.0)
                && same(now.before.1, now.after.1)
                && same(memory.kappa[own], kept.looped.kappa);
            memory.beta[own] = kept.beta;
            memory.kappa[own] = kept.looped.kappa;
            memory.outer[own] = kept.outer;
        }
    }

    /// A self-loop's average under the kernel by §10.8's band-limited form,
    /// from the average of its point form, `averaged`, which stands for it
    /// where another operator modulates it, where no operator nor the output
    /// takes its average, and where the kernel's support holds a jump (MATH
    /// §10.8): where the kernel restarts (§10.9); where θ, g or κ jump at the
    /// stamp, Dᵣ before the instant, which is the last evaluation's instant
    /// under ADAA-2 and the sample's instant between the box's ends at ADAA-1's
    /// half samples, ADAA-1's box at a whole sample's instant holding no
    /// instant of events; and where the voice recorded a jump of its gain
    /// inside a sample of the support, `jumps(k, j)`, under ADAA-2 in either of
    /// the tent's samples, under ADAA-1 in the box's sample or in either of its
    /// halves. Elsewhere it is the series weighted by the kernel's response at
    /// the stamp, [`feedback::band_limited`] from θ, g and the frequency that
    /// the voice recorded there, ADAA-1's at a whole sample's instant at the
    /// sample's middle, and β there from the κ that held over the sample,
    /// blended with `averaged`, which a frequency of 0 gives.
    #[expect(
        clippy::too_many_arguments,
        reason = "the form takes the operator's evaluation, its memory and its records"
    )]
    fn banded<'j>(
        &self,
        taking: &Taking<'_>,
        kept: &Kept,
        memory: &Memory,
        (recorded, jumps): (&impl Fn(usize, u64) -> Recorded, &impl Fn(usize, u64) -> &'j [Jump]),
        lead: u64,
        averaged: f64,
        kapteyn: &mut Kapteyn<'_>,
    ) -> f64 {
        let (k, own) = (taking.k, taking.own);
        if taking.restart || !self.unmodulated(k) || !self.taken_as(k, true) {
            return averaged;
        }
        let j = lead.div_ceil(2);
        let inside = if self.kernel.order >= 2 {
            !jumps(k, j.saturating_sub(1)).is_empty() || !jumps(k, j).is_empty()
        } else if lead.is_multiple_of(2) {
            !jumps(k, j).is_empty()
        } else {
            jumps(k, j.saturating_sub(1)).iter().any(|jump| jump.at > 0.5)
                || jumps(k, j).iter().any(|jump| jump.at < 0.5)
        };
        if inside {
            return averaged;
        }
        let kappa = memory.kappa[own];
        let stamp = if self.kernel.order >= 2 {
            memory.steady[own].then(|| {
                let centre = recorded(k, j.saturating_sub(1));
                (centre.after, centre.frequency)
            })
        } else if lead.is_multiple_of(2) {
            let now = recorded(k, j);
            Some((now.middle, now.middle_frequency))
        } else {
            let between = recorded(k, j.saturating_sub(1));
            let still = same(between.before.0, between.after.0)
                && same(between.before.1, between.after.1)
                && same(kappa, kept.looped.kappa);
            still.then_some((between.after, between.frequency))
        };
        let Some(((phase, gain), frequency)) = stamp else {
            return averaged;
        };
        let looped = kept.looped;
        feedback::band_limited(
            averaged,
            phase,
            gain,
            looped_beta(kappa, gain, looped.clamp),
            frequency,
            self.kernel.order,
            &looped.band,
            kapteyn.table,
            kapteyn.room,
        )
    }

    /// Whether an evaluation or the output takes operator k's average, or,
    /// where `average` is false, its value at its instant (MATH §10.5).
    fn taken_as(&self, k: usize, average: bool) -> bool {
        self.takes
            .iter()
            .chain(&self.gives)
            .any(|taken| taken.from == k && taken.averaged == average)
    }

    /// μ of operator k at an evaluation (see [`Plan::average`]), its feedback
    /// edge's term `term`.
    fn mu(&self, k: usize, inputs: &[Taken], memory: &Memory, class: usize, term: f64) -> f64 {
        self.modulators_of(k).iter().fold(0.0, |sum, modulator| {
            let term = if modulator.feedback {
                term
            } else if modulator.inner {
                memory.points[2 * modulator.from + class]
            } else {
                inputs
                    .iter()
                    .find(|input| input.to == k && input.from == modulator.from)
                    .map_or(0.0, |input| memory.taken(input))
            };
            finite(sum + term)
        })
    }

    /// An operator's average at a whole sample's instant (see
    /// [`Plan::average`]), the j-th after the output's: ADAA-2 the tent of
    /// §10.3 from two samples' sides, the side of the sample that ends at the
    /// instant from x at its start, the value after the events there, with its
    /// increment, the phase's over the sample and μ's difference (§10.1), and
    /// the side that the operator's last evaluation took, each times the gain
    /// at the centre, the instant between them, from its own side (§10.9), so
    /// that a phase that a key-on resets, a gain that it starts and a voice's
    /// first note, before which the gain is 0, are averaged as they jump;
    /// ADAA-1 its sample's box (§10.2) times the gain at the sample's middle.
    /// A self-loop's delay-free solution takes §10.8's side of the sample, Θ at
    /// its end before the events there, the solution at the instant's or,
    /// where θ, g or κ jump at the instant, solved anew there, and β the mean
    /// of β at its start and that end. A sample whose gain jumps inside it is
    /// split there into parts (§10.9), each times the gain at its instant
    /// nearest the kernel's centre from its own side: x linear on each, or, a
    /// self-loop's, Φ, in Θ ([`kepler_parts`]).
    fn whole<'j>(
        &self,
        taking: &Taking<'_>,
        memory: &mut Memory,
        (recorded, jumps): (&impl Fn(usize, u64) -> Recorded, &impl Fn(usize, u64) -> &'j [Jump]),
        j: u64,
    ) -> f64 {
        let (own, x) = (taking.own, taking.x);
        let now = recorded(taking.k, j);
        let (start, delta) = if taking.restart {
            (x, 0.0)
        } else {
            (memory.start[own], finite(now.step + finite(taking.mu - memory.mu[own])))
        };
        // A self-loop's delay-free solution: the sample as a window in Θ.
        let looped = taking
            .looped
            .filter(|_| !taking.restart)
            .map(|kept| self.looped_window(taking, &kept, memory, &now, (start, delta)));
        let side = match looped {
            Some(window) => adaa::kepler_side(
                0.5_f64.mul_add(window.increment, start),
                window.increment,
                f64::midpoint(window.betas.0, window.betas.1),
            ),
            None => adaa::side(0.5_f64.mul_add(delta, start), delta),
        };
        // A sample whose gain jumps inside it, split there (MATH §10.9); a
        // restarted kernel's x held still is not.
        let parted = if taking.restart { &[] } else { jumps(taking.k, j) };
        let rise = finite(taking.mu - memory.mu[own]);
        if self.kernel.order >= 2 {
            let centre = recorded(taking.k, j.saturating_sub(1));
            let earlier = if taking.restart { side } else { memory.side[own] };
            let split = memory.split[own] && !taking.restart;
            memory.side[own] = side;
            let (before, after) = (centre.before.1, centre.after.1);
            let average = if parted.is_empty() && !split {
                if same(before, after) {
                    finite(after * adaa::tent(side, earlier))
                } else {
                    let early = finite(before * 0.5_f64.mul_add(earlier.0, -earlier.1 / TAU));
                    finite(early + finite(after * 0.5_f64.mul_add(side.0, side.1 / TAU)))
                }
            } else {
                // The earlier side as its sample left it, its last part times
                // the gain at the centre before its events, and the later's
                // parts, its first times the gain at the centre after them and
                // each other times the gain at its jump from its own side.
                let early = if split {
                    finite(memory.partial[own] + finite(before * memory.last[own]))
                } else {
                    finite(before * 0.5_f64.mul_add(earlier.0, -earlier.1 / TAU))
                };
                let late = if parted.is_empty() {
                    finite(after * 0.5_f64.mul_add(side.0, side.1 / TAU))
                } else {
                    split_parts(looped, start, [(0.0, 0.0), (1.0, now.step)], rise, parted).fold(0.0, |sum, part| {
                        let gain = part.index.checked_sub(1).map_or(after, |jump| parted[jump].after);
                        finite(sum + finite(gain * part.integral(Weight::Falling)))
                    })
                };
                finite(early + late)
            };
            // The sample's parts as the next evaluation's earlier side, each
            // but the last times the gain at the jump that ends it.
            memory.split[own] = !parted.is_empty();
            if !parted.is_empty() {
                let (mut partial, mut last) = (0.0, 0.0);
                for part in split_parts(looped, start, [(0.0, 0.0), (1.0, now.step)], rise, parted) {
                    let integral = part.integral(Weight::Rising);
                    match parted.get(part.index) {
                        Some(jump) => partial = finite(partial + finite(jump.before * integral)),
                        None => last = integral,
                    }
                }
                memory.partial[own] = partial;
                memory.last[own] = last;
            }
            average
        } else if parted.is_empty() {
            if looped.is_some() {
                finite(now.middle.1 * side.0)
            } else {
                finite(now.middle.1 * adaa::first_order(start, delta))
            }
        } else {
            // ADAA-1's box: each part times the gain at its instant nearest the
            // sample's middle, its end's jump before it, its start's after it,
            // or the middle's in the part that holds it.
            split_parts(looped, start, [(0.0, 0.0), (1.0, now.step)], rise, parted).fold(0.0, |sum, part| {
                let gain = if part.end <= 0.5 {
                    parted[part.index].before
                } else if part.start >= 0.5 {
                    parted[part.index - 1].after
                } else {
                    now.middle.1
                };
                finite(sum + finite(gain * part.integral(Weight::Box)))
            })
        }
    }

    /// A self-loop's sample as a window in Θ (see [`Plan::whole`]): from Θ at
    /// its start, `start`, x there, to Θ at its end before the events there,
    /// the solution at the instant, `delta` past `start`, or, where θ, g or κ
    /// jump at the instant, solved anew before them; β at its ends.
    fn looped_window(
        &self,
        taking: &Taking<'_>,
        kept: &Kept,
        memory: &Memory,
        now: &Recorded,
        (start, delta): (f64, f64),
    ) -> Window {
        let own = taking.own;
        let kappa = memory.kappa[own];
        let still = same(now.before.0, now.after.0) && same(now.before.1, now.after.1);
        let (increment, end) = if still && same(kappa, kept.looped.kappa) {
            (delta, kept.beta)
        } else {
            let end = looped_beta(kappa, now.before.1, kept.looped.clamp);
            let solved = feedback::solved(now.before.0 + kept.outer, end, kept.looped.iterations);
            let mu = self.mu(taking.k, taking.inputs, memory, taking.class, solved.offset);
            (finite(now.step + finite(mu - memory.mu[own])), end)
        };
        Window {
            start,
            bounds: [(0.0, 0.0), (1.0, now.step)],
            increment,
            betas: (memory.beta[own], end),
            mu: memory.mu[own],
            outer: (memory.outer[own], finite(kept.outer - memory.outer[own])),
            kappa,
            clamp: kept.looped.clamp,
            iterations: kept.looped.iterations,
        }
    }

    /// An operator's average at a half sample's instant, the middle of the
    /// j-th sample after the output's instant (see [`Plan::average`]): ADAA-1's
    /// box from x at the last evaluation's instant to x at its own, one part
    /// where nothing jumps at the sample's instant between them, its gain the
    /// one there, and two halves where something does, §10.9's parts, the
    /// phases on their own sides and μ linear, each times the gain there from
    /// its own side. A plain operator's halves are split at the jumps of its
    /// gain inside them, the second half of the sample before and the first
    /// of its own, as `jumps(k, j)` gives the voice's record of them, x linear
    /// on each part and each part times the gain at its instant nearest the
    /// sample's instant between the halves from its own side (§10.9). A
    /// self-loop's delay-free solution takes §10.8's box in Θ, Θ at the
    /// instant solved anew on each side of a jump there, β of each part the
    /// mean of β at its ends, its halves split alike at the jumps inside them
    /// ([`Plan::looped_halves`]). A restarted kernel takes x held still.
    fn half<'j>(
        taking: &Taking<'_>,
        memory: &Memory,
        (recorded, jumps): (&impl Fn(usize, u64) -> Recorded, &impl Fn(usize, u64) -> &'j [Jump]),
        j: u64,
    ) -> f64 {
        let (own, x, mu) = (taking.own, taking.x, taking.mu);
        let (now, previous) = (recorded(taking.k, j), recorded(taking.k, j.saturating_sub(1)));
        let (before, after) = (previous.before, previous.after);
        if taking.restart {
            let value = sin2pi(x);
            return if same(before.1, after.1) {
                finite(after.1 * value)
            } else {
                finite(finite(0.5 * before.1 * value) + finite(0.5 * after.1 * value))
            };
        }
        let start = memory.start[own];
        // The second half of the sample before, which the box takes from x at
        // the last evaluation's instant to the sample's.
        let second = finite(previous.step - previous.first);
        let increment = |step: f64| finite(step + finite(mu - memory.mu[own]));
        let still = same(before.0, after.0) && same(before.1, after.1);
        // The jumps inside the box: after the middle of the sample before, and
        // before the middle of its own sample.
        let (earlier, later) = (jumps(taking.k, j.saturating_sub(1)), jumps(taking.k, j));
        let (early, late) = (
            &earlier[earlier.partition_point(|jump| jump.at <= 0.5)..],
            &later[..later.partition_point(|jump| jump.at < 0.5)],
        );
        let parted = !early.is_empty() || !late.is_empty();
        // A jump at the box's end, the middle of its own sample, where a
        // self-loop's Θ on the box's side is solved anew.
        let ending = later.get(late.len()).filter(|jump| jump.at <= 0.5);
        match taking.looped {
            Some(kept) if still && same(memory.kappa[own], kept.looped.kappa) && !parted && ending.is_none() => {
                let delta = increment(finite(second + now.first));
                let beta = f64::midpoint(memory.beta[own], kept.beta);
                finite(after.1 * adaa::kepler_side(0.5_f64.mul_add(delta, start), delta, beta).0)
            }
            Some(kept) => Self::looped_halves(taking, &kept, memory, (&previous, &now), (early, late), ending),
            None if still && !parted => {
                finite(after.1 * adaa::first_order(start, increment(finite(second + now.first))))
            }
            None if parted => {
                // Each half's parts, each times the gain at its instant nearest
                // the sample's instant between the halves from its own side:
                // before it, the gain just before the jump that ends the part,
                // or before the instant's events; after it, the gain from the
                // jump that starts the part, or after the events.
                let middle = f64::midpoint(memory.mu[own], mu);
                let joined = reduced(after.0 + middle);
                let window = [(0.5, previous.first), (1.0, previous.step)];
                let rate = finite(2.0 * finite(middle - memory.mu[own]));
                let a = parts(start, window, rate, early).fold(0.0, |sum, part| {
                    let gain = early.get(part.index).map_or(before.1, |jump| jump.before);
                    finite(sum + finite(gain * part.integral(Weight::Box)))
                });
                let rate = finite(2.0 * finite(mu - middle));
                let b = parts(joined, [(0.0, 0.0), (0.5, now.first)], rate, late).fold(0.0, |sum, part| {
                    let gain = part.index.checked_sub(1).map_or(after.1, |jump| late[jump].after);
                    finite(sum + finite(gain * part.integral(Weight::Box)))
                });
                finite(a + b)
            }
            None => {
                let middle = f64::midpoint(memory.mu[own], mu);
                let early = finite(second + finite(middle - memory.mu[own]));
                let late = finite(now.first + finite(mu - middle));
                let joined = reduced(after.0 + middle);
                let a = adaa::part(0.5_f64.mul_add(early, start), early, 0.5, 1.0, 0.0);
                let b = adaa::part(0.5_f64.mul_add(late, joined), late, 0.5, 1.0, 0.0);
                finite(finite(before.1 * a) + finite(after.1 * b))
            }
        }
    }

    /// A self-loop's box at a half sample's instant where something jumps at
    /// the sample's instant between its ends, inside its halves or at its end
    /// (see [`Plan::half`]): its two halves in Θ, Θ at the instant solved on
    /// either side of the events there and μ's other terms linear between the
    /// box's ends, each half in parts at the jumps of the gain inside it,
    /// `early` and `late`, each part's β the mean of β at its ends (MATH
    /// §10.8, §10.9); and, where the gain jumps at the box's end, `ending`, Θ
    /// there on the box's side, solved anew with β before the jump, the
    /// evaluation's own Θ there being after it.
    fn looped_halves(
        taking: &Taking<'_>,
        kept: &Kept,
        memory: &Memory,
        (previous, now): (&Recorded, &Recorded),
        (early, late): (&[Jump], &[Jump]),
        ending: Option<&Jump>,
    ) -> f64 {
        let (own, mu) = (taking.own, taking.mu);
        let (before, after) = (previous.before, previous.after);
        let start = memory.start[own];
        let second = finite(previous.step - previous.first);
        let parted = !early.is_empty() || !late.is_empty();
        let looped = kept.looped;
        let middle = f64::midpoint(memory.outer[own], kept.outer);
        let early_beta = looped_beta(memory.kappa[own], before.1, looped.clamp);
        let late_beta = looped_beta(looped.kappa, after.1, looped.clamp);
        let early_end = feedback::solved(before.0 + middle, early_beta, looped.iterations);
        let late_start = feedback::solved(after.0 + middle, late_beta, looped.iterations);
        let (early_mu, late_mu) = (finite(middle + early_end.offset), finite(middle + late_start.offset));
        let (end_mu, end_beta) = ending.map_or((mu, kept.beta), |jump| {
            let beta = looped_beta(looped.kappa, jump.before, looped.clamp);
            let solved = feedback::solved(now.middle.0 + kept.outer, beta, looped.iterations);
            (finite(kept.outer + solved.offset), beta)
        });
        let early_increment = finite(second + finite(early_mu - memory.mu[own]));
        let late_increment = finite(now.first + finite(end_mu - late_mu));
        let joined = reduced(after.0 + late_mu);
        if parted {
            // Each half's parts in Θ, each times the gain at its instant
            // nearest the sample's instant between the halves from its own
            // side (§10.9), as a plain operator's halves take it.
            let a = Window {
                start,
                bounds: [(0.5, previous.first), (1.0, previous.step)],
                increment: early_increment,
                betas: (memory.beta[own], early_beta),
                mu: memory.mu[own],
                outer: (memory.outer[own], finite(2.0 * finite(middle - memory.outer[own]))),
                kappa: memory.kappa[own],
                clamp: looped.clamp,
                iterations: looped.iterations,
            };
            let a = kepler_parts(a, early).fold(0.0, |sum, part| {
                let gain = early.get(part.index).map_or(before.1, |jump| jump.before);
                finite(sum + finite(gain * part.integral(Weight::Box)))
            });
            let b = Window {
                start: joined,
                bounds: [(0.0, 0.0), (0.5, now.first)],
                increment: late_increment,
                betas: (late_beta, end_beta),
                mu: late_mu,
                outer: (middle, finite(2.0 * finite(kept.outer - middle))),
                kappa: looped.kappa,
                clamp: looped.clamp,
                iterations: looped.iterations,
            };
            let b = kepler_parts(b, late).fold(0.0, |sum, part| {
                let gain = part.index.checked_sub(1).map_or(after.1, |jump| late[jump].after);
                finite(sum + finite(gain * part.integral(Weight::Box)))
            });
            return finite(a + b);
        }
        let a = adaa::kepler_side(
            0.5_f64.mul_add(early_increment, start),
            early_increment,
            f64::midpoint(memory.beta[own], early_beta),
        );
        let b = adaa::kepler_side(
            0.5_f64.mul_add(late_increment, joined),
            late_increment,
            f64::midpoint(late_beta, end_beta),
        );
        finite(finite(before.1 * (0.5 * a.0)) + finite(after.1 * (0.5 * b.0)))
    }

    /// A feedback stage's outputs at the sample's instant (see
    /// [`Plan::output`] and [`Plan::averaged`]), into `outputs`, the operators
    /// outside it taken from the scratch, which holds `outputs` and, under a
    /// kernel, the inputs of the stage's evaluation as the alignment takes
    /// them (`inputs`, MATH §10.5); and what its solution gives its kernel
    /// (§10.8): the term of its feedback edge in μ, Θ − Φ for a self-loop's
    /// delay-free solution and κ times the fed-back value for the others, and
    /// whether the solution is delay-free.
    #[expect(
        clippy::too_many_arguments,
        reason = "a stage's evaluation takes all that it depends on"
    )]
    fn feedback(
        &self,
        stage: &Loop,
        memory: &mut Memory,
        at: &impl Fn(usize) -> (f64, f64),
        settings: &Feedback,
        series: &mut Option<Series<'_>>,
        outputs: &mut [f64],
        inputs: &[Taken],
    ) -> Solution {
        let count = self.operators();
        let Memory {
            lagged,
            before,
            fresh,
            lagging,
            scratch,
            slopes,
            history,
            depth,
            pass,
            ..
        } = memory;
        let to = stage.to;
        let single = stage.order.len == 1;
        let loop_gain = self.gain(stage, |k| at(k).1);
        scratch[..count].copy_from_slice(&outputs[..count]);
        for input in inputs {
            scratch[input.from] = taken_from(history, *depth, *pass, input);
        }
        let solution = match settings.model {
            FeedbackModel::Relaxation => {
                // A renewed memory's Y is 0 ([`Memory::renew`]).
                if fresh[to] {
                    let tau = feedback::lag(loop_gain, settings.relaxation_onset, settings.tau_s);
                    lagging[to] = tau > 0.0;
                }
                if lagging[to] {
                    self.feed(stage, stage.kappa, lagged[to], at, scratch, slopes, outputs);
                    Solution::fed(stage.kappa, lagged[to])
                } else if single {
                    let (point, offset) = self.kepler(stage, at, settings, None, series, scratch, outputs);
                    lagged[to] = point;
                    Solution::delayless(offset)
                } else {
                    lagged[to] = self.solve(stage, stage.kappa, lagged[to], at, settings, scratch, slopes);
                    self.feed(stage, stage.kappa, lagged[to], at, scratch, slopes, outputs);
                    Solution::fed(stage.kappa, lagged[to])
                }
            }
            FeedbackModel::Dx7Discrete => {
                let mean = f64::midpoint(lagged[to], before[to]);
                self.feed(stage, stage.kappa, mean, at, scratch, slopes, outputs);
                before[to] = lagged[to];
                lagged[to] = outputs[stage.from];
                Solution::fed(stage.kappa, mean)
            }
            FeedbackModel::Clamp => {
                if single {
                    let (point, offset) =
                        self.kepler(stage, at, settings, Some(settings.beta_clamp), series, scratch, outputs);
                    lagged[to] = point;
                    Solution::delayless(offset)
                } else {
                    let magnitude = loop_gain.abs();
                    let kappa = if magnitude > settings.beta_clamp {
                        finite(stage.kappa * (settings.beta_clamp / magnitude))
                    } else {
                        stage.kappa
                    };
                    lagged[to] = self.solve(stage, kappa, lagged[to], at, settings, scratch, slopes);
                    self.feed(stage, kappa, lagged[to], at, scratch, slopes, outputs);
                    Solution::fed(kappa, lagged[to])
                }
            }
        };
        fresh[to] = false;
        solution
    }

    /// A self-loop's delay-free solution at the instant, Kepler's equation's
    /// at θ + μ, its modulators' outputs but its own in μ from the scratch,
    /// with |β| clamped where a clamp is given, which it gives with the
    /// solution's Θ − Φ in turns (`feedback::solved`); its output, written
    /// into outputs, is that solution, or the band-limited form where the
    /// series is given, nothing else modulates the operator and |β| lies below
    /// `feedback.series_beta_max` (MATH §9.5). At κ = 0, FB 0, both are the
    /// plain operator's output g sin 2π(θ + μ), as an operator on no loop gives
    /// it (MATH §9.1, §10.8), and Θ − Φ is 0.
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
    ) -> (f64, f64) {
        let to = stage.to;
        let (phase, gain) = at(to);
        let turns = phase + self.modulation(to, scratch, 0.0, 0.0);
        if stage.kappa == 0.0 {
            // FB 0: the plain operator's output, Θ = Φ (MATH §9.1, §10.8).
            let plain = finite(gain * sin2pi(turns));
            outputs[to] = plain;
            return (plain, 0.0);
        }
        let beta = looped_beta(stage.kappa, gain, clamp);
        let solved = feedback::solved(turns, beta, settings.max_iterations);
        let point = finite(gain * solved.sine);
        outputs[to] = match series {
            Some(series) if beta.abs() < settings.band.beta_max && self.unmodulated(to) => feedback::band_limited(
                point,
                turns,
                gain,
                beta,
                (series.frequency)(to),
                0,
                &settings.band,
                series.table,
                series.room,
            ),
            _ => point,
        };
        (point, solved.offset)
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

/// A graph's evaluations under a kernel, their inputs and the carriers'
/// outputs (see [`Plan::aligned`]), from its alignment with the output at
/// `output` half engine samples, none where there is no alignment.
fn evaluated(
    graph: &Graph,
    components: &[Component],
    kernel: Kernel,
    output: Option<u64>,
) -> (Vec<Evaluated>, Vec<Taken>, Vec<Taken>) {
    let output = output.unwrap_or(0);
    let (mut evaluations, mut takes, mut gives) = (Vec::new(), Vec::new(), Vec::new());
    if let Some(alignment) = Alignment::new(graph, components, kernel, output) {
        let lead = |offset: u64| output.saturating_sub(offset);
        let input_of = |input: &Input| {
            let from_lead = alignment
                .evaluations()
                .get(input.evaluation)
                .map_or(0, |evaluation| lead(evaluation.offset));
            Taken {
                to: input.to,
                from: input.from,
                slot: slot(input.from, from_lead),
                averaged: input.averaged,
                back: input.back,
            }
        };
        for evaluation in alignment.evaluations() {
            let start = takes.len();
            let inputs = alignment.inputs().get(evaluation.inputs.clone()).unwrap_or(&[]);
            takes.extend(inputs.iter().map(input_of));
            evaluations.push(Evaluated {
                stage: evaluation.component,
                lead: lead(evaluation.offset),
                inputs: Run {
                    start,
                    len: takes.len() - start,
                },
            });
        }
        gives.extend(alignment.outputs().iter().map(input_of));
    }
    (evaluations, takes, gives)
}

/// x reduced to [−½, ½] by its nearest whole number of turns, exactly.
fn reduced(x: f64) -> f64 {
    x - x.round_ties_even()
}

/// An output that an evaluation takes from a history of `depth` samples a
/// slot at its `pass` (see `Memory::taken`).
fn taken_from(history: &[(f64, f64)], depth: usize, pass: u64, input: &Taken) -> f64 {
    let ring = u64::try_from(depth).unwrap_or(u64::MAX);
    let at = usize::try_from((pass % ring + ring - input.back % ring) % ring).unwrap_or(0);
    let (averaged, point) = history[input.slot * depth + at];
    if input.averaged { averaged } else { point }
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

/// What a feedback stage's solution gives its kernel (MATH §10.8): the term
/// of its feedback edge in μ, in turns, and whether the solution is a
/// self-loop's delay-free one, whose sides are taken in Θ.
#[derive(Debug, Clone, Copy)]
struct Solution {
    /// Θ − Φ for a delay-free self-loop, κ times the fed-back value
    /// otherwise.
    term: f64,
    /// Whether it is a self-loop's delay-free solution.
    delayless: bool,
}

impl Solution {
    /// A self-loop's delay-free solution, Θ − Φ in turns.
    const fn delayless(offset: f64) -> Self {
        Self {
            term: offset,
            delayless: true,
        }
    }

    /// A value fed back at a κ.
    fn fed(kappa: f64, value: f64) -> Self {
        Self {
            term: finite(kappa * value),
            delayless: false,
        }
    }
}

/// What a feedback stage gives each of its operators under a kernel (MATH
/// §10.8): its feedback edge's term in μ, the operator's output at the
/// instant, and, for a self-loop, what its sides take.
#[derive(Debug, Clone, Copy)]
struct Feeding {
    /// The term of the stage's feedback edge in μ.
    term: f64,
    /// The operator's output at the instant.
    point: f64,
    /// For a self-loop's operator, what its kernel takes.
    looped: Option<Looped>,
}

/// A self-loop as its kernel takes it (MATH §10.8): its κ, β's clamp under
/// `feedback.model = clamp`, the solver's iterations, whether its solution at
/// the instant is delay-free, and the settings of its band-limited form.
#[derive(Debug, Clone, Copy)]
struct Looped {
    /// κ at the instant.
    kappa: f64,
    /// The settings of the band-limited form (§9.5).
    band: Band,
    /// The clamp of |β|.
    clamp: Option<f64>,
    /// `feedback.max_iterations`.
    iterations: u64,
    /// Whether the solution is delay-free.
    delayless: bool,
}

/// A self-loop's operator at an evaluation: β there and μ without the
/// feedback edge's term, which its memory keeps for the next.
#[derive(Debug, Clone, Copy)]
struct Kept {
    /// The self-loop.
    looped: Looped,
    /// β at the instant.
    beta: f64,
    /// μ without the feedback edge's term.
    outer: f64,
}

/// What an operator's kernel takes at an evaluation (see `Plan::average`).
struct Taking<'a> {
    /// The operator.
    k: usize,
    /// Its evaluation's slot.
    own: usize,
    /// Its class, 0 for a whole sample's instant and 1 for a half's.
    class: usize,
    /// The evaluation's inputs from outside its component.
    inputs: &'a [Taken],
    /// μ at the instant.
    mu: f64,
    /// x = θ + μ there, reduced.
    x: f64,
    /// Whether its kernel restarts.
    restart: bool,
    /// A self-loop's delay-free solution's.
    looped: Option<Kept>,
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
    /// Under a kernel (MATH §10), by the slot of each operator's evaluation,
    /// whole or half ([`slot`]): μ at its last instant.
    mu: Vec<f64>,
    /// x there, after the events, reduced to [−½, ½].
    start: Vec<f64>,
    /// The side of the triangular kernel that it took last (§10.3).
    side: Vec<(f64, f64)>,
    /// Whether its kernel restarts at its next evaluation (§10.9).
    restart: Vec<bool>,
    /// Its value at its instant, which the operators of its component take.
    points: Vec<f64>,
    /// For the operator that a self-loop's edge enters, β there (§10.8).
    beta: Vec<f64>,
    /// κ there, which holds over the sample after it.
    kappa: Vec<f64>,
    /// μ there without the feedback edge's term.
    outer: Vec<f64>,
    /// Whether nothing jumped there, θ, g and κ the same on either side of the
    /// events and the kernel not restarted, at a whole sample's instant.
    steady: Vec<bool>,
    /// Under ADAA-2, whether the gain jumped inside the sample that ends
    /// there, which the next evaluation's tent then takes as parts (§10.9).
    split: Vec<bool>,
    /// Then that sample's parts but the last as the tent's earlier side, each
    /// times the gain at its end from its own side.
    partial: Vec<f64>,
    /// And its last part as the earlier side, which the gain at the next
    /// centre, before its events, multiplies.
    last: Vec<f64>,
    /// Its average and value at each of its last samples, a ring of `depth`
    /// for each slot, which the outputs taken samples before read (§10.5).
    history: Vec<(f64, f64)>,
    /// The samples that the history holds of each slot, 1 at least.
    depth: usize,
    /// The samples evaluated under a kernel, which the history's ring counts.
    pass: u64,
}

impl Memory {
    /// A memory for a voice of so many operators, renewed, its kernels'
    /// outputs kept for so many samples, the most that an alignment takes
    /// back and one, 1 at least (MATH §10.5), or none where the memory cannot
    /// be had.
    #[must_use]
    pub fn new(operators: usize, depth: usize) -> Option<Self> {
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
            mu: filled(operators.checked_mul(2)?, 0.0)?,
            start: filled(operators.checked_mul(2)?, 0.0)?,
            side: filled(operators.checked_mul(2)?, (0.0, 0.0))?,
            restart: filled(operators.checked_mul(2)?, false)?,
            points: filled(operators.checked_mul(2)?, 0.0)?,
            beta: filled(operators.checked_mul(2)?, 0.0)?,
            kappa: filled(operators.checked_mul(2)?, 0.0)?,
            outer: filled(operators.checked_mul(2)?, 0.0)?,
            steady: filled(operators.checked_mul(2)?, false)?,
            split: filled(operators.checked_mul(2)?, false)?,
            partial: filled(operators.checked_mul(2)?, 0.0)?,
            last: filled(operators.checked_mul(2)?, 0.0)?,
            history: filled(operators.checked_mul(2)?.checked_mul(depth.max(1))?, (0.0, 0.0))?,
            depth: depth.max(1),
            pass: 0,
        })
    }

    /// Takes it back to where it was made, as [`Memory::new`] gives it: every
    /// state 0, every stage fresh, and no kernel under way (MATH §0.3).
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
            mu,
            start,
            side,
            restart,
            points,
            beta,
            kappa,
            outer,
            steady,
            split,
            partial,
            last,
            history,
            depth: _,
            pass,
        } = self;
        for states in [lagged, before, mu, start, points, beta, kappa, outer, partial, last] {
            states.fill(0.0);
        }
        for flags in [lagging, restart, steady, split] {
            flags.fill(false);
        }
        fresh.fill(true);
        reached.fill((0, 0.0));
        inside.fill(None);
        side.fill((0.0, 0.0));
        history.fill((0.0, 0.0));
        *pass = 0;
    }

    /// Whether it holds so many operators.
    fn holds(&self, operators: usize) -> bool {
        self.lagged.len() >= operators
    }

    /// Marks for a restart the kernel of each evaluation of a new plan, by its
    /// slot, to whose operator the new plan gives other modulators than an old
    /// one, or an instant that the old plan's evaluation in that slot did not
    /// have, or a kernel of another order, so that at its next evaluation it
    /// takes its x held still before its instant (MATH §10.9). A voice's first
    /// plan, after the empty one that it was given room for, restarts nothing:
    /// before its first note its gains are 0.
    pub fn restart(&mut self, old: &Plan, new: &Plan) {
        if old.evaluations.is_empty() {
            return;
        }
        let operators = new.operators();
        for (index, mark) in self.restart.iter_mut().enumerate().take(2 * operators) {
            let (k, class) = (index / 2, index % 2);
            if let Some(lead) = new.lead_of(k, class) {
                *mark |= old.kernel != new.kernel
                    || old.lead_of(k, class) != Some(lead)
                    || old.modulators_of(k) != new.modulators_of(k);
            }
        }
    }

    /// Gives an evaluation's average and value at the present sample, by its
    /// slot: its value to the operators of its component, both to the history.
    fn give(&mut self, slot: usize, averaged: f64, point: f64) {
        self.points[slot] = point;
        let depth = u64::try_from(self.depth).unwrap_or(u64::MAX);
        let at = usize::try_from(self.pass % depth).unwrap_or(0);
        self.history[slot * self.depth + at] = (averaged, point);
    }

    /// Gives a restarted evaluation's first average and value, by its slot,
    /// as every one that its history holds: an evaluation that takes its
    /// output from samples before the restart takes these, x being held
    /// still before it (MATH §10.9).
    fn hold(&mut self, slot: usize, averaged: f64, point: f64) {
        self.points[slot] = point;
        let start = slot * self.depth;
        if let Some(entries) = self.history.get_mut(start..start + self.depth) {
            entries.fill((averaged, point));
        }
    }

    /// An output that an evaluation takes: from the history, the average or
    /// the value that its slot gave so many samples before the present, fewer
    /// than its depth, 0 before the first.
    fn taken(&self, input: &Taken) -> f64 {
        taken_from(&self.history, self.depth, self.pass, input)
    }

    /// A sample at which the voice neither sounds nor sounded at any instant
    /// that its evaluations take: every evaluation's average and value 0 in
    /// the history, the kernels' memory as it was but that no instant is
    /// steady and no sample split, as none was evaluated.
    pub fn idle(&mut self) {
        self.steady.fill(false);
        self.split.fill(false);
        let depth = u64::try_from(self.depth).unwrap_or(u64::MAX);
        let at = usize::try_from(self.pass % depth).unwrap_or(0);
        for entry in self.history.iter_mut().skip(at).step_by(self.depth) {
            *entry = (0.0, 0.0);
        }
        self.pass = self.pass.wrapping_add(1);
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

    /// μ and the value of an evaluation, by its slot, 2k for operator k at a
    /// whole sample's instant and 2k + 1 at a half sample's, at its last
    /// instant under a kernel (MATH §10.5, §10.8), as MATH §16's suites read
    /// them: μ with its feedback edge's term, so that θ + μ is its solved
    /// phase, and the value that it gives the operators that take its value, a
    /// self-loop's §9.5 form where one takes it and the table is given; none
    /// beyond the operators it holds.
    #[must_use]
    pub fn evaluated(&self, slot: usize) -> Option<(f64, f64)> {
        Some((*self.mu.get(slot)?, *self.points.get(slot)?))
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

    use super::super::alignment::Kernel;
    use super::super::components;
    use super::Plan;

    impl Plan {
        /// Where each of its vectors lies in memory, and its room.
        pub(crate) fn places(&self) -> [(usize, usize); 9] {
            [
                (self.stages.as_ptr().addr(), self.stages.capacity()),
                (self.members.as_ptr().addr(), self.members.capacity()),
                (self.modulators.as_ptr().addr(), self.modulators.capacity()),
                (self.runs.as_ptr().addr(), self.runs.capacity()),
                (self.carriers.as_ptr().addr(), self.carriers.capacity()),
                (self.evaluations.as_ptr().addr(), self.evaluations.capacity()),
                (self.takes.as_ptr().addr(), self.takes.capacity()),
                (self.gives.as_ptr().addr(), self.gives.capacity()),
                (self.ways.as_ptr().addr(), self.ways.capacity()),
            ]
        }
    }

    /// The plans of the 32 algorithms under every kernel, copied one after another into
    /// the room of one: each as it is, every vector where it was in memory with the room
    /// that it had.
    #[test]
    fn a_plan_is_copied_into_the_room_of_another() {
        let mut room = Plan::room(6).expect("memory");
        let before = room.places();
        for (order, modulators) in [(0, true), (1, false), (1, true), (2, false), (2, true)] {
            let kernel = Kernel { order, modulators };
            for algorithm in (0..).map_while(Algorithm::from_step) {
                let graph = Graph::of_algorithm(algorithm, true);
                let plan = Plan::aligned(&graph, &components(&graph), &[], kernel, 6);
                assert!(room.copy_from(&plan), "{algorithm:?}, {kernel:?}");
                assert_eq!(room, plan, "{algorithm:?}, {kernel:?}");
                assert_eq!(room.places(), before, "{algorithm:?}, {kernel:?}");
            }
        }
        // One without room stays as it was.
        let mut bare = Plan::empty();
        assert!(!bare.copy_from(&room));
        assert_eq!(bare, Plan::empty());
    }
}
