// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Parts, settings and input drawn on the instruments' scales, at their steps and
//! between them, for the suites that look for what a way of taking samples misses.

use core::ops::RangeInclusive;

use keptone_engine::engine::{Controller, Key, Kind, Notes, To};
use keptone_math::MinMax;
use keptone_model::part::Part;
use keptone_model::settings::{self as model, Settings, Value};
use keptone_model::voice::{Algorithm, Curve, Mode, Value as Parameter, Wave};

use super::Random;
use super::scenario::value;

/// The keys that [`events`] play, six of them.
pub const KEYS: RangeInclusive<i16> = 40..=70;

/// A number of a scale's, one of its steps or between two.
fn number<const MAX: u8>(random: &mut Random, least: u64) -> Parameter<MAX> {
    let step = least + random.below(u64::from(MAX) + 1 - least);
    let step = f64::from(u8::try_from(step).expect("a step"));
    if random.one_in(4) {
        value((step + 0.37).at_most(f64::from(MAX)))
    } else {
        value(step)
    }
}

/// A part whose voice is drawn on the DX7's scales: envelopes that move fast and
/// slowly, reach their targets, wait and hold, any algorithm, any feedback or one below
/// its scale, and an LFO that moves the amplitude, the pitch or neither.
pub fn part(random: &mut Random) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(u8::try_from(1 + random.below(32)).expect("an algorithm")).expect("an algorithm");
    // Half the loops make less of a rounding than it is, whatever their operators' gains.
    voice.feedback = if random.one_in(2) {
        number(random, 0)
    } else {
        value([0.0, 1.0, 2.6, 3.0][random.index(4)])
    };
    if random.one_in(5) {
        // Below its scale, whose loop gain is negative (MATH §9.1).
        voice.feedback = value([-1.0, -16.0][random.index(2)] * voice.feedback.get());
    }
    voice.oscillator_sync = random.one_in(2);
    let curves = [
        Curve::NegativeLinear,
        Curve::NegativeExponential,
        Curve::PositiveExponential,
        Curve::PositiveLinear,
    ];
    for operator in &mut voice.operators {
        for rate in &mut operator.envelope.rates {
            *rate = number(random, 30);
        }
        for level in &mut operator.envelope.levels {
            *level = if random.one_in(4) {
                value(99.0)
            } else {
                number(random, 0)
            };
        }
        operator.envelope.levels[3] = if random.one_in(3) {
            number(random, 0)
        } else {
            value(0.0)
        };
        operator.break_point = number(random, 0);
        operator.left_depth = number(random, 0);
        operator.right_depth = number(random, 0);
        operator.left_curve = curves[random.index(4)];
        operator.right_curve = curves[random.index(4)];
        operator.rate_scaling = number(random, 0);
        operator.amplitude_sensitivity = if random.one_in(2) {
            value(0.0)
        } else {
            number(random, 0)
        };
        operator.velocity_sensitivity = number(random, 0);
        operator.output_level = number(random, 60);
        operator.mode = if random.one_in(6) { Mode::Fixed } else { Mode::Ratio };
        operator.coarse = number(random, 0);
        operator.fine = number(random, 0);
        operator.detune = number(random, 0);
        operator.on = !random.one_in(12);
    }
    // Half the voices hold their pitch still from the start.
    if random.one_in(2) {
        for rate in &mut voice.pitch_envelope.rates {
            *rate = number(random, 60);
        }
        for level in &mut voice.pitch_envelope.levels {
            *level = number(random, 40);
        }
    }
    let waves = [
        Wave::Triangle,
        Wave::SawDown,
        Wave::SawUp,
        Wave::Square,
        Wave::Sine,
        Wave::SampleAndHold,
    ];
    voice.lfo.wave = waves[random.index(6)];
    voice.lfo.speed = number(random, 0);
    voice.lfo.delay = if random.one_in(2) {
        value(0.0)
    } else {
        number(random, 0)
    };
    voice.lfo.pitch_depth = if random.one_in(4) {
        number(random, 0)
    } else {
        value(0.0)
    };
    voice.lfo.amplitude_depth = if random.one_in(2) {
        number(random, 0)
    } else {
        value(0.0)
    };
    voice.lfo.sync = random.one_in(2);
    voice.pitch_sensitivity = number(random, 0);
    let function = &mut part.function;
    function.portamento_time = if random.one_in(4) {
        number(random, 40)
    } else {
        value(0.0)
    };
    for controller in [&mut function.foot_controller, &mut function.breath_controller] {
        controller.range = number(random, 0);
        controller.assign.amplitude = random.one_in(2);
        controller.assign.eg_bias = random.one_in(2);
    }
    part
}

/// Settings drawn among those that change what a voice's samples take: the feedback's
/// model and its band-limited form, the rates' and the
/// levels' keys, the envelopes' laws, the LFO's scope, and the output's filters and
/// residuals.
pub fn settings(random: &mut Random) -> Settings {
    let mut settings = Settings::new();
    let choices = [
        ("feedback.model", 3),
        ("scaling.key", 3),
        ("scaling.rate_key", 2),
        ("eg.rate_law", 2),
        ("eg.static_segments", 2),
        ("lfo.scope", 2),
        ("graph.algorithm_scope", 2),
        ("osc.free_phase_start", 3),
        ("voice.retrigger", 2),
        ("voice.steal", 4),
    ];
    let mut set = |name: &str, value: Value| {
        assert!(
            settings.set(model::number_of(name).expect("a setting"), value),
            "{name}"
        );
    };
    for (name, count) in choices {
        if random.one_in(3) {
            set(
                name,
                Value::Choice(u8::try_from(random.index(count)).expect("a choice")),
            );
        }
    }
    if random.one_in(4) {
        set("eg.attack_jump", Value::Switch(false));
    }
    if random.one_in(3) {
        // An end level that levels on the scales cross.
        set("eg.end_db", Value::Number([-40.0, -60.0, -90.0][random.index(3)]));
    }
    if random.one_in(3) {
        set("output.discontinuity_reach", Value::Integer(0));
    }
    if random.one_in(2) {
        set("engine.oversampling", Value::Integer(1));
    }
    if random.one_in(3) {
        set("feedback.series_beta_max", Value::Number(0.0));
    }
    if random.one_in(3) {
        // Silence that sets the feedback's states to 0 within a note, and no flush.
        set("engine.idle_s", Value::Number([0.0, 0.0001, 0.004][random.index(3)]));
        set("engine.flush_below", Value::Number([0.0, 1.0e-3][random.index(2)]));
    }
    set("voice.count", Value::Integer(1 + random.below(4)));
    settings
}

/// The largest volume that [`events`] give a note.
pub const LOUDEST: f64 = 1.3;

/// Notes held long, released and pressed again, with controllers, bends, pedals, the
/// notes' own positions and volumes and new patches among them, some at the sample
/// after the one before.
pub fn events(random: &mut Random, samples: u64, patches: usize) -> Vec<(u64, Kind)> {
    let controllers = [Controller::Foot, Controller::Breath, Controller::Aftertouch];
    let mut events = vec![(0, on(random))];
    let mut at = 0;
    loop {
        at += if random.one_in(6) { 1 } else { 1 + random.below(900) };
        if at >= samples {
            return events;
        }
        // The one part, by its channel or by its index.
        let to = if at % 2 == 0 { To::Channel(0) } else { To::Part(0) };
        let kind = match random.below(14) {
            0..=3 => on(random),
            4..=6 => Kind::NoteOff {
                notes: Notes::on(0, one_of_six(random)),
            },
            7 => Kind::Controller {
                to,
                controller: controllers[random.index(3)],
                position: [0.0, 0.25, 1.0][random.index(3)],
            },
            8 => Kind::Bend {
                to,
                position: [0.0, 0.5, -1.0][random.index(3)],
            },
            9 => Kind::Sustain {
                to,
                on: random.one_in(2),
            },
            10 => Kind::Portamento {
                to,
                on: random.one_in(2),
            },
            11 => Kind::NoteController {
                notes: Notes::on(0, one_of_six(random)),
                controller: controllers[random.index(3)],
                position: [0.0, 0.25, 1.0][random.index(3)],
            },
            12 => Kind::Volume {
                notes: Notes::on(0, one_of_six(random)),
                volume: [0.5, 0.7, LOUDEST][random.index(3)],
            },
            _ => Kind::Patch {
                part: 0,
                index: random.index(patches),
            },
        };
        events.push((at, kind));
    }
}

/// Movements of the first part's controllers and its bend and of its notes' own and their
/// per-note pitches, each to a value drawn, some at the sample after the one before.
pub fn touches(random: &mut Random, samples: u64) -> Vec<(u64, Kind)> {
    let controllers = [Controller::Wheel, Controller::Foot, Controller::Breath];
    let (mut touches, mut at) = (Vec::new(), 0);
    loop {
        at += if random.one_in(6) { 1 } else { 1 + random.below(400) };
        if at >= samples {
            return touches;
        }
        let position = [0.0, 1.0, random.unit()][random.index(3)];
        let controller = controllers[random.index(3)];
        let notes = Notes::on(0, one_of_six(random));
        let kind = match random.below(6) {
            0 | 1 => Kind::Controller {
                to: To::Part(0),
                controller,
                position,
            },
            2 => Kind::Bend {
                to: To::Part(0),
                position: 2.0 * position - 1.0,
            },
            3 | 4 => Kind::NoteController {
                notes,
                controller,
                position,
            },
            _ => Kind::PerNote {
                notes,
                keys: 6.0 * position - 3.0,
            },
        };
        touches.push((at, kind));
    }
}

/// One of the six keys that the notes take.
fn one_of_six(random: &mut Random) -> Key {
    Key::new(u8::try_from(40 + 6 * random.below(6)).expect("a key")).expect("a key")
}

/// A note's start, on one of six keys.
fn on(random: &mut Random) -> Kind {
    Kind::NoteOn {
        channel: 0,
        key: one_of_six(random),
        velocity: f64::from(u8::try_from(20 + random.below(108)).expect("a velocity")),
        id: None,
    }
}
