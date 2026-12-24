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
//! ([`super::Part::increment`]); and the operators' frequencies at the samples' ends,
//! which their band-limited self-loops take (MATH §9.5).

use keptone_math::quadrature::{HIGHEST, Rule};
use keptone_math::room::filled;

use super::{Depths, Fade, Grid, Part, Piece, Signals, line_of, moving_at};
use crate::binary64::finite;
use crate::pitch;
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
    /// λ at each sample's end in either mode, and at how many of them, 0 where the last
    /// run was not asked for it.
    ends: [Vec<f64>; 2],
    ended: usize,
    /// P, the glide's offset and the LFO's phase at each sample's start and at the last
    /// one's end.
    levels: Vec<f64>,
    glides: Vec<f64>,
    turns: Vec<f64>,
    /// Working room.
    work: phase::Work,
}

impl Path {
    /// Room for runs of so many samples, none where the memory cannot be had.
    pub(crate) fn new(samples: usize) -> Option<Self> {
        let row = |rows: usize| filled(samples.checked_mul(rows)?, 0.0);
        let starts = || filled(samples.checked_add(1)?, 0.0);
        Some(Self {
            room: samples,
            kind: Kind::Lines,
            pitches: [row(HIGHEST)?, row(HIGHEST)?],
            slopes: [row(1)?, row(1)?],
            falls: [Falls::new(samples)?, Falls::new(samples)?],
            ends: [row(1)?, row(1)?],
            ended: 0,
            levels: starts()?,
            glides: starts()?,
            turns: starts()?,
            work: phase::Work::new(samples)?,
        })
    }

    /// Takes λ over so many samples from an instant, each of which the walk takes as one
    /// piece ([`super::until_split`]), and where `ends` asks for it at each of their ends
    /// ([`Path::frequencies`]); false where their pieces go in different ways, or take the
    /// rule on more than one part, so that each sample has to be walked.
    pub(crate) fn take(&mut self, from: Instant, count: usize, signals: &Signals<'_>, ends: bool) -> bool {
        self.ended = 0;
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
        self.ended = if ends { count } else { 0 };
        // Where the LFO's depth holds still over the run, the samples' pieces differ by the
        // wave's phase, the pitch envelope's level and the glide's offset alone. As a glide
        // nears its target, the bounds of its derivatives fall ([`Piece::sizing`]), so that
        // the rule that the first of the pieces takes is one that each of them can.
        if fade.still() {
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
                _ => {
                    self.ended = 0;
                    return false;
                }
            }
        }
        if kind == Kind::Lines {
            for (falls, slopes) in self.falls.iter_mut().zip(&self.slopes) {
                falls.take(&slopes[..count]);
            }
        }
        true
    }

    /// [`Path::take`] of samples whose pieces are the first's but for the LFO's phase, the
    /// pitch envelope's level and the glide's offset at their starts.
    fn take_alike(&mut self, from: Instant, count: usize, first: &Piece, grid: &Grid, signals: &Signals<'_>) {
        // P, with a key heard, and the glide's offset.
        let (levels, glides) = (&mut self.levels[..=count], &mut self.glides[..=count]);
        levels.fill(first.pitch);
        glides.fill(first.glide);
        if first.slope != 0.0 || first.rate > 0.0 {
            let starts = levels.iter_mut().zip(glides.iter_mut());
            for (sample, (level, glide)) in (from.sample()..).zip(starts) {
                let at = Instant::at(sample);
                let moved = moving_at(&signals.pitch_envelope, &signals.portamento, signals.place, at);
                (*level, *glide) = (moved.pitch, moved.glide);
            }
        }
        // The wave's phase.
        let turns = &mut self.turns[..=count];
        signals.lfo.turns_over(from, turns);
        let line = line_of(signals.wave, grid.first());
        // λ at an instant into each sample, or into the one after each.
        let over = |samples: f64, after: usize, [ratio, fixed]: [&mut [f64]; 2]| {
            let starts = (&levels[after..], &glides[after..], &turns[after..]);
            first.over(samples, line, starts, (ratio, fixed));
        };
        match self.kind {
            Kind::Lines => {
                over(0.0, 0, self.pitches.each_mut().map(|pitches| &mut pitches[..count]));
                let slope = first.lfo_line().map_or(0.0, |(_, slope)| slope);
                self.slopes[0][..count].fill(finite(first.slope + slope));
                self.slopes[1][..count].fill(slope);
                for (falls, slopes) in self.falls.iter_mut().zip(&self.slopes) {
                    falls.take(&slopes[..count]);
                }
            }
            Kind::Ruled(rule) => {
                for (node, &instant) in gauss_instants(rule, 1.0).iter().enumerate().take(rule.order()) {
                    let row = node * self.room;
                    over(
                        instant,
                        0,
                        self.pitches.each_mut().map(|pitches| &mut pitches[row..][..count]),
                    );
                }
            }
        }
        if self.ended > 0 {
            over(0.0, 1, self.ends.each_mut().map(|ends| &mut ends[..count]));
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
        if self.ended > 0 {
            (self.ends[0][j], self.ends[1][j]) = piece.at(1.0);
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

    /// An operator's frequency in cycles a sample at each end of the samples taken last,
    /// its sign dropped (MATH §9.5), into `out`: that of its frequency ratio over the
    /// engine's rate, its pitch's constant and its mode; false where the run was refused,
    /// or not asked for λ there.
    pub(crate) fn frequencies(&self, ratio: f64, constant: f64, fixed: bool, out: &mut [f64]) -> bool {
        if self.ended != out.len() {
            return false;
        }
        for (out, &pitch) in out.iter_mut().zip(&self.ends[usize::from(fixed)]) {
            *out = finite(constant + pitch);
        }
        pitch::frequencies(ratio.abs(), out);
        true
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

    use super::super::{Parts, Portamento, Signals, moving_at, sample, until_split};
    use super::{Kind, Path};
    use crate::binary64::floor_count;
    use crate::control::{Source, controllers, pitch_sensitivity};
    use crate::lfo::Lfo;
    use crate::peg::{self, PitchEnvelope};
    use crate::pitch::{HIGHEST_PITCH, frequency};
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

    /// An operator's frequency at an instant by the laws of what moves its pitch.
    fn frequency_at(signals: &Signals<'_>, at: Instant, (ratio, constant, fixed): (f64, f64, bool)) -> f64 {
        let moved = moving_at(&signals.pitch_envelope, &signals.portamento, signals.place, at);
        let lfo = signals.depth_at(signals.lfo.fade(at)) * signals.lfo.wave(at, signals.wave);
        let pitch = if fixed { lfo } else { moved.pitch + moved.glide + lfo };
        frequency(ratio, constant + pitch).abs()
    }

    /// Asserts that a run gives an operator's frequencies at the ends of its samples as the
    /// laws give them there.
    #[track_caller]
    fn assert_frequencies(
        path: &Path,
        (from, count): (Instant, usize),
        signals: &Signals<'_>,
        operator: (f64, f64, bool),
    ) {
        let (ratio, constant, fixed) = operator;
        let mut out = [f64::NAN; 64];
        assert!(path.frequencies(ratio, constant, fixed, &mut out[..count]));
        for (j, &given) in (1_u64..).zip(&out[..count]) {
            let at = Instant::at(from.sample() + j);
            let expected = frequency_at(signals, at, operator);
            let magnitude = constant.abs().at_most(4096.0) + largest(signals, at);
            let units = 2.0 * LN_2.mul_add(8.0 * magnitude, 2.86);
            assert!(
                (given - expected).abs() <= units * f64::EPSILON / 2.0 * expected + f64::MIN_POSITIVE,
                "the end of sample {j} of {count} at {operator:?}: {given:e} against {expected:e}, {:?}",
                signals.wave
            );
        }
    }

    /// The increments of a run lie beside those that the walk of each of its samples
    /// gives, and the frequencies at its samples' ends beside those that the laws give
    /// there: voices whose pitch envelope, portamento, LFO and its fade move or hold
    /// still, at runs of up to 64 samples in which nothing splits the walk, on the scales
    /// and where the pitch passes what a power of 2 of binary64 takes. Either increment
    /// lies within 14.25u of the exact one along λ at its nodes, a frequency within 2.86u,
    /// and λ and the pitch, whose parts are each rounded a few times, within 8u of their
    /// magnitudes together.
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
            if !path.take(from, count, &signals, true) {
                assert!(!path.frequencies(1.0, 0.0, false, &mut [0.0; 64][..count]));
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
                assert_frequencies(&path, (from, count), &signals, (ratio, constant, fixed));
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
            // Not asked for λ at its samples' ends, the run gives no frequency.
            if drawn % 16 == 0 {
                assert!(path.take(from, count, &signals, false));
                assert!(!path.frequencies(1.0, 0.0, false, &mut [0.0; 64][..count]));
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
