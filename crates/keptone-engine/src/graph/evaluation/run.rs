// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A graph's evaluation over a run of a voice's samples at once (docs/DESIGN.md
//! §6.2).
//!
//! At each instant an operator on no loop, and a self-loop whose feedback takes its
//! delay-free solution, give what θ, g and their modulators are there (docs/MATH.md
//! §8.2, §9.4), whatever they gave before. So where the θ and g of a run of samples
//! are known, the plan takes its stages in their order and each of them over the
//! whole run: such a stage's samples side by side (`keptone_math::lanes`), and those of
//! a stage that keeps something from one sample to the next one after another. A run
//! gives what [`Plan::integrate`], [`Plan::output`] and [`Memory::flush`] give at its
//! samples one at a time, by the same equations and within the same bounds.

use keptone_math::{lanes, sin2pi};

use super::{Kapteyn, Lag, Loop, Memory, Plan, Series, Stage, filled, lag_between, looped_beta};
use crate::binary64::{count_f64, finite, same};
use crate::configuration::{Feedback, FeedbackModel};
use crate::feedback::{self, Relaxed};
use crate::time::Instant;

/// A row of numbers for each operator, whose length is a run's most samples and one more.
#[derive(Debug, Clone)]
pub struct Matrix {
    /// The numbers of a row.
    width: usize,
    /// The rows, by the operators' indices.
    values: Vec<f64>,
}

impl Matrix {
    /// Rows of 0, none where the memory cannot be had.
    fn new(rows: usize, width: usize) -> Option<Self> {
        Some(Self {
            width,
            values: filled(rows.checked_mul(width)?, 0.0)?,
        })
    }

    /// Operator k's row.
    #[must_use]
    pub fn row(&self, k: usize) -> &[f64] {
        &self.values[k * self.width..(k + 1) * self.width]
    }

    /// Operator k's row, to be written.
    pub fn row_mut(&mut self, k: usize) -> &mut [f64] {
        &mut self.values[k * self.width..(k + 1) * self.width]
    }
}

/// A substep's instant of the relaxation inside a run's sample (MATH §9.6): the run's
/// j-th sample, j from 1 on, and the i-th of the sample's m substeps, i below m.
#[derive(Debug, Clone, Copy)]
pub struct Substep {
    /// j.
    pub sample: usize,
    /// i.
    pub index: u64,
    /// m.
    pub count: u64,
}

/// A voice's operators over a run of samples, for each of them a row of its θ in
/// turns, one of its g, one of its outputs and one of its frequencies, and the
/// working room of the run's evaluation. Entry j of a row is the run's j-th sample's
/// instant, j from 1 on, and entry 0 the instant before the first.
#[derive(Debug, Clone)]
pub struct Rows {
    /// θ.
    pub turns: Matrix,
    /// g.
    pub gains: Matrix,
    /// The outputs, which the evaluation writes from entry 1 on.
    pub outputs: Matrix,
    /// The frequencies of the self-loops that the series can take, in cycles a sample
    /// (MATH §9.5).
    pub frequencies: Matrix,
    /// Whether the voice has been silent for so long that its feedback's states are
    /// set to 0 after the sample (MATH §13.4).
    pub idle: Vec<bool>,
    /// The carriers' sum, which the evaluation writes.
    pub sums: Vec<f64>,
    /// A stage's κ.
    kappas: Vec<f64>,
    /// Its θ + μ, its solution, its β and β's magnitude.
    phases: Vec<f64>,
    solved: Vec<f64>,
    betas: Vec<f64>,
    magnitudes: Vec<f64>,
    /// Every operator's θ and g at a sample's start and at its end, and their outputs
    /// at the start and at the end.
    start: Vec<(f64, f64)>,
    end: Vec<(f64, f64)>,
    before: Vec<f64>,
    now: Vec<f64>,
}

impl Rows {
    /// Room for so many operators over runs of so many samples, none where the
    /// memory cannot be had.
    #[must_use]
    pub fn new(operators: usize, samples: usize) -> Option<Self> {
        let width = samples.checked_add(1)?;
        let table = || Matrix::new(operators, width);
        Some(Self {
            turns: table()?,
            gains: table()?,
            outputs: table()?,
            frequencies: table()?,
            idle: filled(width, false)?,
            sums: filled(width, 0.0)?,
            kappas: filled(width, 0.0)?,
            phases: filled(width, 0.0)?,
            solved: filled(width, 0.0)?,
            betas: filled(width, 0.0)?,
            magnitudes: filled(width, 0.0)?,
            start: filled(operators, (0.0, 0.0))?,
            end: filled(operators, (0.0, 0.0))?,
            before: filled(operators, 0.0)?,
            now: filled(operators, 0.0)?,
        })
    }
}

/// How a run's feedback goes: its settings, the engine's rate and
/// `engine.flush_below`.
type Law<'a> = (&'a Feedback, f64, f64);

/// The θ and g of a stage's operators at a substep's instant, in the stage's order.
type Within<'a> = &'a mut dyn FnMut(Substep, &[usize], &mut [(f64, f64)]);

/// A feedback's state after a sample (MATH §13.4): 0 where the voice has been silent
/// for long or where it lies below the threshold.
fn kept(state: f64, idle: bool, below: f64) -> f64 {
    if idle || state.abs() < below { 0.0 } else { state }
}

impl Plan {
    /// Evaluates the graph at the instants of a run of `count` samples from an instant whose θ, g and
    /// frequencies the rows hold, and what the operators gave at the instant before:
    /// the relaxation's lags over each sample from its two ends and from what `within`
    /// gives at the substeps' instants (MATH §9.6), the operators' outputs and the
    /// carriers' sum into the rows, and the feedback's states, flushed after each
    /// sample, into the memory. The voice sounds throughout, and every stage has been
    /// evaluated at the instant before and is renewed at none of the run's. It
    /// allocates nothing.
    pub fn run(
        &self,
        memory: &mut Memory,
        rows: &mut Rows,
        (from, count): (Instant, usize),
        law: Law<'_>,
        mut series: Option<Kapteyn<'_>>,
        within: Within<'_>,
    ) {
        let settings = law.0;
        for stage in &self.stages {
            match stage {
                Stage::Operator(k) => self.plain(*k, rows, count),
                Stage::Silent(operators) => {
                    for &k in operators.of(&self.members) {
                        rows.outputs.row_mut(k)[1..=count].fill(0.0);
                    }
                }
                Stage::Feedback(stage) => {
                    let alone = stage.order.len == 1;
                    for (kappa, gone) in rows.kappas[..=count].iter_mut().zip(0..) {
                        let at = Instant::at(from.sample().saturating_add(gone));
                        *kappa = self.stage_at(stage, at).kappa;
                    }
                    let below_onset =
                        |(&gain, &kappa): (&f64, &f64)| feedback::beta(kappa, gain).abs() <= settings.relaxation_onset;
                    let mut taken = rows.gains.row(stage.to)[..=count].iter().zip(&rows.kappas);
                    match settings.model {
                        FeedbackModel::Clamp if alone => {
                            let clamp = Some(settings.beta_clamp);
                            self.delayless(stage, memory, rows, count, (law, clamp), &mut series);
                        }
                        FeedbackModel::Relaxation if alone && taken.all(below_onset) => {
                            memory.lagging[stage.to] = false;
                            self.delayless(stage, memory, rows, count, (law, None), &mut series);
                        }
                        FeedbackModel::Relaxation if alone && self.unmodulated(stage.to) => {
                            self.lagging(stage, memory, rows, (from, count), law, &mut series, within);
                        }
                        FeedbackModel::Relaxation | FeedbackModel::Dx7Discrete | FeedbackModel::Clamp => {
                            self.sequential(stage, memory, rows, (from, count), law, &mut series, within);
                        }
                    }
                }
            }
        }
        let sums = &mut rows.sums[1..=count];
        sums.fill(0.0);
        for &carrier in &self.carriers {
            for (sum, output) in sums.iter_mut().zip(&rows.outputs.row(carrier)[1..]) {
                *sum = finite(*sum + output);
            }
        }
    }

    /// θ + μ of operator k over a run into the rows' phases, μ of its modulators but its
    /// own feedback ([`Plan::modulation`]).
    fn modulated(&self, k: usize, rows: &mut Rows, count: usize) {
        let phases = &mut rows.phases[1..=count];
        phases.fill(0.0);
        for modulator in self.modulators_of(k).iter().filter(|modulator| !modulator.feedback) {
            for (sum, output) in phases.iter_mut().zip(&rows.outputs.row(modulator.from)[1..]) {
                *sum = finite(*sum + output);
            }
        }
        for (phase, turns) in phases.iter_mut().zip(&rows.turns.row(k)[1..]) {
            *phase += turns;
        }
    }

    /// An operator on no loop over a run, g sin 2π(θ + μ), or one at a feedback of
    /// κ = 0, which gives the same.
    fn plain(&self, k: usize, rows: &mut Rows, count: usize) {
        self.modulated(k, rows, count);
        let phases = &mut rows.phases[1..=count];
        lanes::sin2pi(phases);
        let operands = rows.gains.row(k)[1..].iter().zip(phases.iter());
        for (output, (gain, sine)) in rows.outputs.row_mut(k)[1..=count].iter_mut().zip(operands) {
            *output = finite(gain * sine);
        }
    }

    /// A self-loop over a run at whose every instant its feedback takes its delay-free
    /// solution ([`Plan::kepler`]), β clamped where a clamp is given.
    fn delayless(
        &self,
        stage: &Loop,
        memory: &mut Memory,
        rows: &mut Rows,
        count: usize,
        ((settings, _, below), clamp): (Law<'_>, Option<f64>),
        series: &mut Option<Kapteyn<'_>>,
    ) {
        let to = stage.to;
        if rows.kappas[1..=count].iter().all(|&kappa| kappa == 0.0) {
            self.plain(to, rows, count);
            memory.lagged[to] = kept(rows.outputs.row(to)[count], rows.idle[count], below);
            return;
        }
        self.modulated(to, rows, count);
        let gains = &rows.gains.row(to)[1..=count];
        let (betas, magnitudes) = (&mut rows.betas[1..=count], &mut rows.magnitudes[1..=count]);
        let (phases, solved) = (&rows.phases[1..=count], &mut rows.solved[1..=count]);
        // The solution at a negative β is the one at |β| half a turn away, its sine
        // turned over (MATH §9.4, `feedback::solved`).
        for (j, (&gain, &kappa)) in gains.iter().zip(&rows.kappas[1..]).enumerate() {
            let beta = looped_beta(kappa, gain, clamp);
            betas[j] = beta;
            magnitudes[j] = if beta < 0.0 { -beta } else { beta };
            solved[j] = if beta < 0.0 { phases[j] - 0.5 } else { phases[j] };
        }
        lanes::kepler(solved, magnitudes, settings.max_iterations);
        lanes::sin2pi(solved);
        let outputs = &mut rows.outputs.row_mut(to)[1..=count];
        for (j, &gain) in gains.iter().enumerate() {
            let sine = if betas[j] < 0.0 { -solved[j] } else { solved[j] };
            outputs[j] = finite(gain * sine);
        }
        memory.lagged[to] = kept(outputs[count - 1], rows.idle[count], below);
        let Some(series) = series.as_mut().filter(|_| self.unmodulated(to)) else {
            return;
        };
        let frequencies = &rows.frequencies.row(to)[1..=count];
        // The largest |β| that the series can take, and the largest frequency.
        let below = |largest: f64, &magnitude: &f64| {
            if magnitude < settings.band.beta_max && magnitude > largest {
                magnitude
            } else {
                largest
            }
        };
        let highest = |largest: f64, &frequency: &f64| {
            let nu = frequency.abs();
            if nu > largest { nu } else { largest }
        };
        let largest = (
            magnitudes.iter().fold(0.0, below),
            frequencies.iter().fold(0.0, highest),
        );
        if feedback::points_stand(largest.0, largest.1, &settings.band) {
            return;
        }
        // Whether the point form stands for the band-limited one at the last β and
        // frequency that asked.
        let mut last: Option<(f64, f64, bool)> = None;
        for (j, (output, (&beta, &frequency))) in outputs.iter_mut().zip(betas.iter().zip(frequencies)).enumerate() {
            let stands = match last {
                Some((of, at, stands)) if same(of, beta) && same(at, frequency) => stands,
                _ => feedback::point_stands(beta, frequency, &settings.band, series.table),
            };
            last = Some((beta, frequency, stands));
            if !stands {
                let point = *output;
                *output = feedback::band_limited(
                    point,
                    phases[j],
                    gains[j],
                    beta,
                    frequency,
                    0,
                    &settings.band,
                    series.table,
                    series.room,
                );
            }
        }
    }

    /// A self-loop that nothing else modulates, under the relaxation, over a run in
    /// which its loop gain passes the onset: sample after sample, as
    /// [`Plan::integrate`] and [`Plan::output`] take it, its operations alone.
    #[expect(
        clippy::too_many_arguments,
        reason = "a stage's evaluation takes all that it depends on"
    )]
    fn lagging(
        &self,
        stage: &Loop,
        memory: &mut Memory,
        rows: &mut Rows,
        (from, count): (Instant, usize),
        (settings, sample_rate, below): Law<'_>,
        series: &mut Option<Kapteyn<'_>>,
        within: Within<'_>,
    ) {
        let to = stage.to;
        let mut value = memory.lagged[to];
        // Where a lag has left the loop at the sample's start.
        let mut left: Option<Relaxed> = None;
        let mut start = (rows.turns.row(to)[0], rows.gains.row(to)[0]);
        // The lag between the last two loop gains.
        let mut known: Option<([f64; 2], Lag)> = None;
        for j in 1..=count {
            let end = (rows.turns.row(to)[j], rows.gains.row(to)[j]);
            let kappas = [rows.kappas[j - 1], rows.kappas[j]];
            let ends = [
                feedback::beta(kappas[0], start.1).abs(),
                feedback::beta(kappas[1], end.1).abs(),
            ];
            let lag = match known {
                Some((last, lag)) if same(last[0], ends[0]) && same(last[1], ends[1]) => lag,
                _ => lag_between(ends, settings, sample_rate),
            };
            known = Some((ends, lag));
            memory.lagging[to] = lag.tau > 0.0;
            if lag.tau > 0.0 {
                let a = finite(1.0 / (2.0 * lag.tau * sample_rate * count_f64(lag.steps)));
                let mut standing = left.unwrap_or_else(|| {
                    let (phase, gain) = start;
                    Relaxed {
                        lagged: value,
                        output: finite(gain * sin2pi(finite(kappas[0].mul_add(value, phase)))),
                    }
                });
                for index in 1..=lag.steps {
                    let (mut next, mut kappa) = ([end], kappas[1]);
                    if index < lag.steps {
                        kappa = self.kappa_within(stage, from.later(j - 1), (index, lag.steps));
                        let substep = Substep {
                            sample: j,
                            index,
                            count: lag.steps,
                        };
                        within(substep, &[to], &mut next);
                    }
                    let [next] = next;
                    standing = feedback::own_trapezoid(standing, a, next, kappa, settings.max_iterations);
                }
                rows.outputs.row_mut(to)[j] = standing.output;
                value = standing.lagged;
                left = Some(standing);
            } else {
                let frequency = |k: usize| rows.frequencies.row(k)[j];
                let mut form = series.as_mut().map(|series| Series {
                    table: series.table,
                    room: &mut *series.room,
                    frequency: &frequency,
                });
                let stage = &Loop {
                    kappa: kappas[1],
                    ..*stage
                };
                (value, _) = self.kepler(stage, &|_| end, settings, None, &mut form, &[], &mut rows.now);
                rows.outputs.row_mut(to)[j] = rows.now[to];
                left = None;
            }
            let before = value;
            value = kept(value, rows.idle[j], below);
            left = left.filter(|_| same(value, before));
            start = end;
        }
        memory.lagged[to] = value;
    }

    /// Any other feedback stage over a run, sample after sample, as
    /// [`Plan::integrate`] and [`Plan::output`] take it.
    #[expect(
        clippy::too_many_arguments,
        reason = "a stage's evaluation takes all that it depends on"
    )]
    fn sequential(
        &self,
        stage: &Loop,
        memory: &mut Memory,
        rows: &mut Rows,
        (from, count): (Instant, usize),
        (settings, sample_rate, below): Law<'_>,
        series: &mut Option<Kapteyn<'_>>,
        within: Within<'_>,
    ) {
        let to = stage.to;
        for k in 0..rows.now.len() {
            rows.start[k] = (rows.turns.row(k)[0], rows.gains.row(k)[0]);
            rows.before[k] = rows.outputs.row(k)[0];
        }
        for j in 1..=count {
            for k in 0..rows.now.len() {
                rows.end[k] = (rows.turns.row(k)[j], rows.gains.row(k)[j]);
                rows.now[k] = rows.outputs.row(k)[j];
            }
            let ends = [rows.kappas[j - 1], rows.kappas[j]].map(|kappa| Loop { kappa, ..*stage });
            let Rows {
                frequencies,
                start,
                end,
                before,
                now,
                ..
            } = rows;
            if settings.model == FeedbackModel::Relaxation {
                let lag = self.lag(&ends, [start, end], settings, sample_rate);
                self.integrate_stage(
                    stage,
                    memory,
                    lag,
                    [start, end],
                    before,
                    (from.later(j - 1), settings, sample_rate),
                    |index, order, out| {
                        let substep = Substep {
                            sample: j,
                            index,
                            count: lag.steps,
                        };
                        within(substep, order, out);
                    },
                );
            }
            let frequency = |k: usize| frequencies.row(k)[j];
            let mut form = series.as_mut().map(|series| Series {
                table: series.table,
                room: &mut *series.room,
                frequency: &frequency,
            });
            self.feedback(&ends[1], memory, &|k| end[k], settings, &mut form, now, &[]);
            for &k in self.order(stage) {
                rows.outputs.row_mut(k)[j] = rows.now[k];
            }
            for state in [&mut memory.lagged[to], &mut memory.before[to]] {
                *state = kept(*state, rows.idle[j], below);
            }
            core::mem::swap(&mut rows.start, &mut rows.end);
            core::mem::swap(&mut rows.before, &mut rows.now);
        }
    }
}
