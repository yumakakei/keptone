// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! λ over the samples of a run (docs/MATH.md §2.5, docs/DESIGN.md §6.2), each of which
//! the walk takes as one piece: the pieces' lines, or their values at the rule's
//! instants, once for every operator, and the operators' increments over the samples,
//! side by side (`keptone_math::lanes`), within the bounds of the walk's parts
//! ([`super::Part::increment`]).

use keptone_math::quadrature::{HIGHEST, Rule};

use super::{Depths, Fade, Grid, Part, Piece, Shape, Signals, line_of, moving_at};
use crate::binary64::finite;
use crate::pitch::phase::{self, Falls, gauss_instants};
use crate::time::Instant;

/// How λ goes over the samples of a run.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// A line over each.
    Lines,
    /// The rule on the whole of each.
    Ruled(Rule),
}

/// λ over the samples of a run, in the ratio and the fixed mode ([`Piece::at`]).
#[derive(Debug, Clone)]
pub(crate) struct Path {
    /// The samples that it has room for.
    room: usize,
    /// How λ goes over each of the last run's samples.
    kind: Kind,
    /// λ at each sample's start where it is a line, and else at the rule's instants, an
    /// instant's values over the samples after another's; in either mode.
    pitches: [Vec<f64>; 2],
    /// The lines' slopes a sample and what their falls give an increment.
    slopes: [Vec<f64>; 2],
    falls: [Falls; 2],
    /// P and the LFO's phase at each sample's start.
    levels: Vec<f64>,
    turns: Vec<f64>,
    /// Working room.
    work: phase::Work,
}

impl Path {
    /// Room for runs of so many samples, none where the memory cannot be had.
    pub(crate) fn new(samples: usize) -> Option<Self> {
        let row = |rows: usize| {
            let mut values = Vec::new();
            let count = samples.checked_mul(rows)?;
            values.try_reserve_exact(count).ok()?;
            values.resize(count, 0.0);
            Some(values)
        };
        Some(Self {
            room: samples,
            kind: Kind::Lines,
            pitches: [row(HIGHEST)?, row(HIGHEST)?],
            slopes: [row(1)?, row(1)?],
            falls: [Falls::new(samples)?, Falls::new(samples)?],
            levels: row(1)?,
            turns: row(1)?,
            work: phase::Work::new(samples)?,
        })
    }

    /// Takes λ over so many samples from an instant, each of which the walk takes as one
    /// piece ([`super::until_split`]); false where their pieces go in different ways, or
    /// take the rule on more than one part, so that each sample has to be walked.
    pub(crate) fn take(&mut self, from: Instant, count: usize, signals: &Signals<'_>) -> bool {
        if count == 0 || count > self.room {
            return false;
        }
        let fade = Fade::new(signals.lfo.fading(from));
        let grid = Grid::new(signals.lfo, signals.wave, from);
        // A sine that turns twice or more a sample splits nothing, and the walk takes its
        // whole periods together (MATH §2.5), in pieces of their own.
        if grid.step >= 2.0 {
            return false;
        }
        let Some(first) = piece_from(from, (&fade, &grid), signals) else {
            return false;
        };
        let Some(kind) = kind_of(&first) else {
            return false;
        };
        self.kind = kind;
        // Where the LFO's depth and the portamento hold still over the run, the samples'
        // pieces differ by the wave's phase and the pitch envelope's level alone.
        if fade.still() && first.rate <= 0.0 {
            self.take_alike(from, count, &first, &grid, signals);
            return true;
        }
        self.put(0, &first);
        for j in 1..count {
            let at = Instant::at(from.sample().saturating_add(u64::try_from(j).unwrap_or(u64::MAX)));
            let fade = Fade::new(signals.lfo.fading(at));
            let grid = Grid::new(signals.lfo, signals.wave, at);
            match piece_from(at, (&fade, &grid), signals) {
                Some(piece) if kind_of(&piece) == Some(kind) => self.put(j, &piece),
                _ => return false,
            }
        }
        if kind == Kind::Lines {
            for (falls, slopes) in self.falls.iter_mut().zip(&self.slopes) {
                falls.take(&slopes[..count]);
            }
        }
        true
    }

    /// [`Path::take`] of samples whose pieces are the first's but for the LFO's phase and
    /// the pitch envelope's level at their starts.
    fn take_alike(&mut self, from: Instant, count: usize, first: &Piece, grid: &Grid, signals: &Signals<'_>) {
        // P at each sample's start, with a glide or a key heard that holds still.
        let levels = &mut self.levels[..count];
        levels.fill(first.pitch);
        if first.slope != 0.0 {
            for (sample, level) in (from.sample()..).zip(levels.iter_mut()) {
                let at = Instant::at(sample);
                *level = moving_at(&signals.pitch_envelope, &signals.portamento, signals.place, at).pitch;
            }
        }
        // The wave's phase there.
        let turns = &mut self.turns[..count];
        signals.lfo.turns_over(from, turns);
        match self.kind {
            Kind::Lines => {
                let glide = first.glide;
                for level in levels.iter_mut() {
                    *level = if glide == 0.0 { *level } else { finite(*level + glide) };
                }
                let [ratio, fixed] = &mut self.pitches;
                let (ratio, fixed) = (&mut ratio[..count], &mut fixed[..count]);
                let slope = first.lfo_line().map_or(0.0, |(_, slope)| slope);
                match (first.shape, line_of(signals.wave, grid.first())) {
                    (Shape::Linear { .. }, Some((rise, start))) if first.depth != 0.0 => {
                        for (fixed, &turns) in fixed.iter_mut().zip(turns.iter()) {
                            *fixed = finite(first.depth * rise.mul_add(turns, start));
                        }
                    }
                    _ => fixed.fill(first.lfo_line().map_or(0.0, |(value, _)| value)),
                }
                for ((ratio, fixed), level) in ratio.iter_mut().zip(fixed.iter()).zip(levels.iter()) {
                    *ratio = finite(*level + *fixed);
                }
                self.slopes[0][..count].fill(finite(first.slope + slope));
                self.slopes[1][..count].fill(slope);
                for (falls, slopes) in self.falls.iter_mut().zip(&self.slopes) {
                    falls.take(&slopes[..count]);
                }
            }
            Kind::Ruled(rule) => {
                for (node, &instant) in gauss_instants(rule, 1.0).iter().enumerate().take(rule.order()) {
                    let row = node * self.room;
                    let [ratio, fixed] = &mut self.pitches;
                    let rows = (&mut ratio[row..row + count], &mut fixed[row..row + count]);
                    first.over(instant, (levels, turns), rows);
                }
            }
        }
    }

    /// The λ of the j-th sample's piece.
    fn put(&mut self, j: usize, piece: &Piece) {
        let rule = match self.kind {
            Kind::Lines => Rule::THREE,
            Kind::Ruled(rule) => rule,
        };
        match piece.part(rule, 1, 0) {
            Part::Linear {
                pitch,
                slope,
                fixed_pitch,
                fixed_slope,
                ..
            } => {
                self.pitches[0][j] = pitch;
                self.pitches[1][j] = fixed_pitch;
                self.slopes[0][j] = slope;
                self.slopes[1][j] = fixed_slope;
            }
            Part::Rule { pitches, fixed, .. } => {
                for node in 0..rule.order() {
                    self.pitches[0][node * self.room + j] = pitches[node];
                    self.pitches[1][node * self.room + j] = fixed[node];
                }
            }
        }
    }

    /// An operator's increment over each of the samples taken last, into `out`: that of
    /// its frequency ratio over the engine's rate, its pitch's constant and its mode
    /// ([`super::Parts::increment`]).
    pub(crate) fn increments(&mut self, ratio: f64, constant: f64, fixed: bool, out: &mut [f64]) {
        let (mode, count) = (usize::from(fixed), out.len());
        let (pitches, slopes) = (&self.pitches[mode], &self.slopes[mode]);
        match self.kind {
            Kind::Lines => {
                let lines = (&pitches[..count], &slopes[..count], &self.falls[mode]);
                phase::linear_increments(ratio, constant, lines, out, &mut self.work);
            }
            Kind::Ruled(rule) => {
                phase::gauss_increments(ratio, constant, (rule, pitches, self.room), out, &mut self.work);
            }
        }
    }
}

/// The one piece that the walk takes of the sample from an instant, none where its depth's
/// line leaves binary64.
fn piece_from(at: Instant, (fade, grid): (&Fade, &Grid), signals: &Signals<'_>) -> Option<Piece> {
    let depths = Depths::over(signals, fade, 0.0, 1.0);
    let shape = grid.shape(signals.lfo, signals.wave, grid.cell(0.0), 0.0);
    let moved = moving_at(&signals.pitch_envelope, &signals.portamento, signals.place, at);
    depths.slope.is_finite().then(|| Piece::of(moved, depths, shape, 1.0))
}

/// How λ goes over a piece, none where the rule takes more than one part of it.
fn kind_of(piece: &Piece) -> Option<Kind> {
    if piece.linear().is_some() {
        return Some(Kind::Lines);
    }
    let sizing = piece.sizing();
    (sizing.count() == Some(1)).then_some(Kind::Ruled(sizing.rule))
}

#[cfg(test)]
mod tests {
    use core::f64::consts::LN_2;

    use keptone_math::MinMax;
    use keptone_model::voice::Wave;

    use super::super::{Parts, Portamento, Signals, sample, until_split};
    use super::{Kind, Path};
    use crate::binary64::floor_count;
    use crate::control::{Source, controllers, pitch_sensitivity};
    use crate::lfo::Lfo;
    use crate::peg::{self, PitchEnvelope};
    use crate::pitch::HIGHEST_PITCH;
    use crate::portamento::{self, Glide, Glissando, Unit};
    use crate::random;
    use crate::time::Instant;
    use crate::tuning::Place;

    /// The outputs of a `SplitMix64` generator, one after another.
    struct Random {
        seed: u64,
        drawn: u64,
    }

    impl Random {
        fn next(&mut self) -> u64 {
            self.drawn += 1;
            random::value(self.seed, self.drawn)
        }

        fn pick<T: Copy>(&mut self, of: &[T]) -> T {
            of[usize::try_from(self.next() % u64::try_from(of.len()).expect("a length")).expect("an index")]
        }

        fn within(&mut self, low: f64, high: f64) -> f64 {
            let unit = f64::from(u32::try_from(self.next() >> 32).expect("32 bits")) / 4_294_967_296.0;
            unit.mul_add(high - low, low)
        }
    }

    /// The numbers that a drawn voice's signals take.
    struct Voice {
        envelope: PitchEnvelope,
        parameters: peg::Parameters,
        portamento: Portamento,
        lfo: Lfo,
        wave: Wave,
        rate: f64,
    }

    fn voice(random: &mut Random) -> Voice {
        let rate = random.pick(&[8000.0, 44_100.0, 96_000.0, 384_000.0]);
        let start = Instant::at(random.next() % 1000);
        let [speed, level] = [[99.0, 60.0, 80.5, 150.0], [50.0, 99.0, 25.5, -10.0]];
        let parameters = peg::Parameters {
            rates: [(); 4].map(|()| random.pick(&speed)),
            levels: [(); 4].map(|()| random.pick(&level)),
        };
        let mut envelope = PitchEnvelope::new(&parameters, start);
        // Half the envelopes hold still.
        if random.next().is_multiple_of(2) {
            envelope.key_on(start, &parameters, rate);
        }
        // A glide at rest goes at a speed of 0.
        let kappa =
            random.pick(&[0.0, 1.0, 1.0]) * portamento::speed(random.pick(&[30.0, 70.0, 99.0])).expect("a glide");
        let offset = random.within(-2.0, 2.0);
        let portamento = match random.next() % 6 {
            0 => Portamento::Glide(Glide::new(start, offset, kappa, Unit::Octaves, rate)),
            1 => Portamento::Glide(Glide::new(start, 12.0 * offset, kappa, Unit::Keys, rate)),
            2 => Portamento::Glissando(Glissando::new(start, 12.0 * offset, kappa, rate)),
            _ => Portamento::Still,
        };
        // From the scale to one of 2.4 turns a sample at 44.1 kHz and one of hundreds.
        let speed = random.pick(&[0.0, 35.0, 99.0, 99.0, 300.0, 2000.0, 3400.0, 40_000.0]);
        let mut lfo = Lfo::new(start, speed, rate, random.next(), 0);
        let delay = random.pick(&[0.0, 0.0, 0.01, 0.3, 5.0, 40.0]);
        lfo.key_on(start, random.next().is_multiple_of(2), delay, rate);
        Voice {
            envelope,
            parameters,
            portamento,
            lfo,
            wave: random.pick(&[
                Wave::Triangle,
                Wave::SawDown,
                Wave::SawUp,
                Wave::Square,
                Wave::Sine,
                Wave::Sine,
                Wave::SampleAndHold,
            ]),
            rate,
        }
    }

    /// The magnitude of λ's parts at a sample's start: the pitch envelope's level, at most
    /// the glide's two octaves, and the LFO's depth.
    fn largest(signals: &Signals<'_>, at: Instant) -> f64 {
        signals.pitch_envelope.level(at).abs() + 2.0 + signals.depth_at(signals.lfo.fade(at)).abs()
    }

    /// The increments of a run lie beside those that the walk of each of its samples
    /// gives: voices whose pitch envelope, portamento, LFO and its fade move or hold
    /// still, at runs of up to 64 samples in which nothing splits the walk, on the scales
    /// and where the pitch passes what a power of 2 of binary64 takes. Either lies within
    /// 14.25u of the exact increment along λ at its nodes, and λ and the pitch, whose
    /// parts are each rounded a few times, within 8u of their magnitudes together.
    #[test]
    fn a_run_gives_the_walk_s_increments() {
        let mut random = Random {
            seed: 0x7061_7468,
            drawn: 0,
        };
        let (mut path, mut parts) = (
            Path::new(64).expect("a path"),
            Parts::new(256).expect("room for the parts"),
        );
        // The samples taken as lines and by the rule, those of a depth or a glide on its
        // way, and those that a run left to the walk.
        let (mut lines, mut ruled, mut moving, mut left) = (0, 0, 0, 0);
        // The operators whose pitch passes the highest inside a sample.
        let mut passed = 0;
        let voices = if cfg!(debug_assertions) { 2000 } else { 20_000 };
        for drawn in 0..voices {
            let mut voice = voice(&mut random);
            let from = Instant::at(1000 + random.next() % 30_000);
            while voice.envelope.end().is_some_and(|end| end <= from) {
                voice.envelope.next(&voice.parameters, voice.rate);
            }
            voice.portamento.advance(from);
            let position = random.pick(&[0.0, 0.0, 0.3, 1.0]);
            let signals = Signals {
                pitch_envelope: voice.envelope,
                pitch_parameters: &voice.parameters,
                portamento: voice.portamento,
                place: Place::from(60.0),
                lfo: &voice.lfo,
                wave: voice.wave,
                sensitivity: pitch_sensitivity(random.pick(&[0.0, 3.0, 7.0, 7.0, 900.0])),
                depth: random.pick(&[0.0, 99.0, 99.0, 60.0]),
                controllers: controllers(&[Source { position, range: 99.0 }]),
                sample_rate: voice.rate,
                // The walk takes whole periods together where the voice's pitch leaves
                // room for their shift, and not where it does not.
                highest: random.pick(&[20.0, 1100.0]),
            };
            let until = floor_count(until_split(from, &signals) - 1.0);
            let count = usize::try_from(until.min(1 + random.next() % 64)).expect("a run");
            if count == 0 {
                continue;
            }
            if !path.take(from, count, &signals) {
                left += count;
                continue;
            }
            match path.kind {
                Kind::Lines => lines += count,
                Kind::Ruled(_) => ruled += count,
            }
            let fade = [from, Instant::at(from.sample() + 1)].map(|at| voice.lfo.fade(at));
            let glides = matches!(voice.portamento, Portamento::Glide(glide) if glide.end().is_some());
            moving += if fade[0] < fade[1] || glides { count } else { 0 };
            for operator in 0..5 {
                let ratio = random.pick(&[1.0, 0.5, -3.0, 0.0, 1.0e300]) / voice.rate;
                let mut constant = random.pick(&[8.78, 8.78, 5.3, 0.0, 1015.0, 1022.9, -1021.0, 5000.0, -5000.0]);
                let fixed = random.next().is_multiple_of(3);
                if operator == 4 {
                    // One whose pitch passes the highest inside a sample, or meets it.
                    let j = random.pick(&[0, count / 2, count - 1]);
                    let (line, mode) = (path.kind == Kind::Lines, usize::from(fixed));
                    let slope = if line { path.slopes[mode][j] } else { 0.0 };
                    constant = HIGHEST_PITCH - path.pitches[mode][j] - slope / 2.0;
                    passed += usize::from(slope > 0.0 && constant + path.pitches[mode][j] < HIGHEST_PITCH);
                }
                let mut out = [f64::NAN; 64];
                path.increments(ratio, constant, fixed, &mut out[..count]);
                for (j, given) in (0_u64..).zip(&out[..count]) {
                    let at = Instant::at(from.sample() + j);
                    sample(&mut parts, at, &signals);
                    let expected = parts.increment(ratio, constant, fixed);
                    let magnitude = constant.abs().at_most(4096.0) + largest(&signals, at);
                    let units = 2.0 * LN_2.mul_add(8.0 * magnitude, 14.25);
                    let apart = (given - expected).abs();
                    assert!(
                        apart <= units * f64::EPSILON / 2.0 * expected.abs() + f64::MIN_POSITIVE,
                        "voice {drawn}, sample {j} of {count} at {ratio:e}, {constant}, fixed: {fixed}: {given:e} against {expected:e}, {:?}, {:?}",
                        path.kind,
                        voice.wave
                    );
                }
            }
        }
        let least = 4 * voices;
        assert!(
            lines > least && ruled > least && moving > least,
            "{lines}, {ruled}, {moving}, {left}"
        );
        assert!(passed > voices / 20, "{passed}");
        assert!(left < (lines + ruled) / 5, "{lines}, {ruled}, {moving}, {left}");
    }
}
