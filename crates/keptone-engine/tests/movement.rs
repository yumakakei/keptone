// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The signal of a note whose controllers move (docs/MATH.md §7.1), through the whole engine:
//! the part's positions and the note's own, the bend, the per-note pitch, the note's volume and
//! κ, each given another value again and again while it is on its way or at rest, against the
//! signal of a sine that feeds back into itself as these tests write it down in closed form:
//! its phase the integral of its frequency, exponential between the instants at which a line
//! ends, its gain what the depths and the bias leave it, and its output the solution of its own
//! equation. What the laws give for each line is asked of `tests/positions.rs`,
//! `tests/pieces.rs` and `tests/evaluation.rs`; that each line begins at its event's instant,
//! lasts `control.glide_s` at the engine's rate and ends where it goes is asked here.

mod common;

use core::f64::consts::{LN_2, TAU};

use common::Random;
use common::scenario::{settings_of, value};
use keptone_engine::compile::CompiledPart;
use keptone_engine::control::{amplitude_sensitivity, depth, pitch_sensitivity};
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, To};
use keptone_engine::feedback::kappa;
use keptone_engine::time::Instant;
use keptone_math::{MinMax, cos2pi, exp2, exp2m1, log2, sin2pi};
use keptone_model::part::Part;
use keptone_model::settings::Value;
use keptone_model::voice::{Algorithm, Wave};

/// How far the engine's output may lie from the closed form: far above what the roundings of
/// both make of some ten thousand samples, and far below what a line that begins or ends a
/// sample off gives.
const WITHIN: f64 = 1e-10;

/// The FBs between which κ moves, whose loop gains at the operator's full level lie below the
/// relaxation's onset (MATH §9.6).
const FEEDBACKS: [f64; 4] = [0.0, 2.0, 3.0, 4.0];

/// The ranges of the wheel and of the breath controller, the AMS and the PMS.
const RANGES: [f64; 2] = [50.0, 40.0];
const AMS: f64 = 2.0;
const PMS: f64 = 3.0;

/// The bend's RANGE in keys.
const BEND: f64 = 7.0;

/// A position on its way, as MATH §7.1 has it, in samples.
#[derive(Clone, Copy)]
struct Line {
    start: f64,
    from: f64,
    to: f64,
}

impl Line {
    fn still(value: f64) -> Self {
        Self {
            start: 0.0,
            from: value,
            to: value,
        }
    }

    fn at(&self, t: f64, length: f64) -> f64 {
        let gone = ((t - self.start) / length).at_most(1.0);
        self.from + (self.to - self.from) * gone
    }

    fn turn(&mut self, t: f64, to: f64, length: f64) {
        *self = Self {
            start: t,
            from: self.at(t, length),
            to,
        };
    }
}

/// What moves, by its place among a scenario's lines.
const WHEEL: usize = 0;
const OWN_WHEEL: usize = 1;
const BREATH: usize = 2;
const OWN_BREATH: usize = 3;
const BENT: usize = 4;
const PER_NOTE: usize = 5;
const VOLUME: usize = 6;
const KAPPA: usize = 7;

/// The part: OP6 of algorithm 32 alone, held at its full level, its wheel assigned to the pitch
/// and to the amplitude and its breath controller to the EG bias, under an LFO whose square
/// wave stays at −1 throughout.
fn part(feedback: f64) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(32).expect("an algorithm");
    voice.feedback = value(feedback);
    for operator in &mut voice.operators[..5] {
        operator.on = false;
    }
    voice.operators[5].output_level = value(99.0);
    voice.operators[5].amplitude_sensitivity = value(AMS);
    voice.pitch_sensitivity = value(PMS);
    voice.lfo.wave = Wave::Square;
    voice.lfo.speed = value(0.0);
    voice.lfo.sync = true;
    let function = &mut part.function;
    function.pitch_bend_range = value(BEND);
    function.modulation_wheel.range = value(RANGES[0]);
    function.modulation_wheel.assign.pitch = true;
    function.modulation_wheel.assign.amplitude = true;
    function.breath_controller.range = value(RANGES[1]);
    function.breath_controller.assign.eg_bias = true;
    part
}

/// The moved pitch in octaves over a note's own at t: the bend, the per-note pitch, and the
/// LFO's wave of −1 at the wheel's depth.
fn moved(lines: &[Line; 8], t: f64, length: f64) -> f64 {
    let at = |place: usize| lines[place].at(t, length);
    let wheel = depth(RANGES[0]) * (at(WHEEL) + at(OWN_WHEEL));
    (BEND * at(BENT) + at(PER_NOTE)) / 12.0 - pitch_sensitivity(PMS) * wheel
}

/// The turns of a phase over [a, b], where its pitch goes in one line, at so many turns a
/// sample at a moved pitch of 0.
fn turns(lines: &[Line; 8], (a, b): (f64, f64), length: f64, frequency: f64) -> f64 {
    let (first, last) = (moved(lines, a, length), moved(lines, b, length));
    let rise = last - first;
    let mean = if rise.abs() < 1e-9 {
        1.0 + rise * LN_2 / 2.0
    } else {
        exp2m1(rise) / (rise * LN_2)
    };
    frequency * (b - a) * exp2(first) * mean
}

/// The share of its gain that the depths and the bias leave the operator at t (MATH §7.2).
fn left(lines: &[Line; 8], t: f64, length: f64) -> f64 {
    let at = |place: usize| lines[place].at(t, length);
    let amplitude = depth(RANGES[0]) * (at(WHEEL) + at(OWN_WHEEL));
    let bias = depth(RANGES[1]) * (1.0 - at(BREATH) - at(OWN_BREATH));
    exp2(amplitude_sensitivity(AMS) * log2(1.0 - bias - amplitude))
}

/// The y of y = g sin 2π(θ + κy) at a loop gain below 1.
fn solved(theta: f64, gain: f64, kappa: f64) -> f64 {
    let mut y = 0.0;
    for _ in 0..60 {
        let turns = theta + kappa * y;
        let slope = 1.0 - TAU * kappa * gain * cos2pi(turns);
        y -= (y - gain * sin2pi(turns)) / slope;
    }
    y
}

/// A scenario's events, each at its sample with the place of the line that it moves and where
/// that goes, a few of them within a line's length of one another.
fn drawn(random: &mut Random, samples: u64, length: f64) -> Vec<(u64, usize, f64)> {
    let mut events = Vec::new();
    let mut at = 400;
    loop {
        let apart = [60, 900][random.index(2)];
        at += 1 + random.below(apart);
        if at >= samples {
            return events;
        }
        let place = random.index(8);
        let to = match place {
            // A part's position and its note's own sum to less than 1.
            WHEEL | BREATH => 0.5 * random.unit(),
            OWN_WHEEL | OWN_BREATH => 0.45 * random.unit(),
            BENT => 2.0 * random.unit() - 1.0,
            PER_NOTE => 5.0 * random.unit() - 2.5,
            VOLUME => 1.4 * random.unit(),
            _ => FEEDBACKS[random.index(4)],
        };
        assert!(length > 60.0);
        events.push((at, place, to));
    }
}

/// The engine's event for one of a scenario's, a change of FB by the place of its part among
/// the patches.
fn kind(place: usize, to: f64) -> Kind {
    let notes = Notes::on(0, Key::new(57).expect("a key"));
    match place {
        WHEEL | BREATH => Kind::Controller {
            to: To::Part(0),
            controller: if place == WHEEL {
                Controller::Wheel
            } else {
                Controller::Breath
            },
            position: to,
        },
        OWN_WHEEL | OWN_BREATH => Kind::NoteController {
            notes,
            controller: if place == OWN_WHEEL {
                Controller::Wheel
            } else {
                Controller::Breath
            },
            position: to,
        },
        BENT => Kind::Bend {
            to: To::Part(0),
            position: to,
        },
        PER_NOTE => Kind::PerNote { notes, keys: to },
        _ => Kind::Volume { notes, volume: to },
    }
}

#[test]
fn a_note_whose_controllers_move_follows_its_closed_form() {
    let mut random = Random(0x006D_6F76_6564);
    let mut worst = 0.0_f64;
    for (rate, glide) in [
        (44_100.0, 0.01),
        (48_000.0, 0.01),
        (96_000.0, 0.0037),
        (192_000.0, 0.000_51),
    ] {
        for number in 0..if cfg!(debug_assertions) { 3 } else { 12 } {
            let settings = settings_of(&[("control.glide_s", Value::Number(glide))]);
            let mut engine = Engine::new(&settings, rate, &[part(0.0)]).expect("an engine");
            let configuration = *engine.configuration();
            let (samples, length) = (12_000, glide * rate);
            let scenario = drawn(&mut random, samples, length);
            let mut lines = [Line::still(0.0); 8];
            lines[VOLUME] = Line::still(1.0);
            let label = format!("{rate} Hz, scenario {number}");
            // The phase and the gain at a depth of 0 and no bias, from the note's own at sample
            // 400, before the first event.
            let mut own: Option<(f64, f64, f64)> = None;
            let mut patches = Vec::new();
            for n in 0..samples {
                let mut events = Vec::new();
                if n == 0 {
                    events.push(Kind::NoteOn {
                        channel: 0,
                        key: Key::new(57).expect("a key"),
                        velocity: 100.0,
                        id: None,
                    });
                }
                let t = f64::from(u32::try_from(n).expect("a few"));
                // The sample up to n, split where a line ends inside it.
                if let Some((theta, _, frequency)) = &mut own {
                    let mut ends = vec![t - 1.0, t];
                    let within = |end: &f64| *end > t - 1.0 && *end < t;
                    ends.extend(lines.iter().map(|line| line.start + length).filter(within));
                    ends.sort_by(f64::total_cmp);
                    for pair in ends.windows(2) {
                        *theta += turns(&lines, (pair[0], pair[1]), length, *frequency);
                    }
                    *theta = theta.fract();
                }
                for &(_, place, to) in scenario.iter().filter(|(at, ..)| *at == n) {
                    let goes = if place == KAPPA { kappa(to) } else { to };
                    // One that goes there already goes on as it does.
                    if lines[place].to.to_bits() != goes.to_bits() {
                        lines[place].turn(t, goes, length);
                    }
                    if place == KAPPA {
                        events.push(Kind::Patch {
                            part: 0,
                            index: patches.len(),
                        });
                        patches.push(CompiledPart::new(&part(to), &configuration));
                    } else {
                        events.push(kind(place, to));
                    }
                }
                let events: Vec<Event> = events.into_iter().map(|kind| Event { offset: 0, kind }).collect();
                let (mut one, mut two) = ([0.0], [0.0]);
                engine.render(&events, &mut patches, &mut [&mut one, &mut two]);
                patches.clear();
                if n == 400 {
                    let at = Instant::at(n);
                    let voice = engine.voice(0, 0).expect("a voice");
                    let taken = voice.taken(5).expect("a voice that sounds");
                    let (theta, gain) = (taken.phase, taken.gain);
                    let context = engine.context_of(0, 0).expect("a slot");
                    let pitch = voice.probe(5, at, &context).expect("a probe").pitch;
                    own = Some((theta, gain / left(&lines, t, length), exp2(pitch) / rate));
                }
                let Some((theta, gain, _)) = own else {
                    continue;
                };
                let gain = gain * left(&lines, t, length);
                let expected = 0.5 * lines[VOLUME].at(t, length) * solved(theta, gain, lines[KAPPA].at(t, length));
                let error = (one[0] - expected).abs();
                assert!(
                    error <= WITHIN,
                    "{label}, sample {n}: {:e} against {expected:e}, {error:e} apart",
                    one[0]
                );
                worst = worst.at_least(error);
            }
        }
    }
    println!("the worst error {worst:e}");
}
