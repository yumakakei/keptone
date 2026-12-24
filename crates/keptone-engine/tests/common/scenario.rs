// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the suites share that hold a part to the exact values of its scenarios, which
//! scripts write (docs/MATH.md §16): the numbers, the events and the parts that their
//! lines give, and the settings of point samples.

use keptone_engine::engine::{Controller, Key, Kind, Notes, To};
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Mode, Value as Parameter, Wave};

/// Settings at their defaults but for point samples at the host's rate, with neither the
/// band-limited form's series nor the discontinuities' residuals, for controllers that take
/// their new positions at once, and for some changes.
pub fn settings_of(changes: &[(&str, Value)]) -> Settings {
    let plain = [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
        ("control.glide_s", Value::Number(0.0)),
    ];
    let mut settings = Settings::new();
    for &(name, value) in plain.iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// A whole number that a binary64 of the references holds.
pub fn integer(x: f64) -> u64 {
    x.to_string().parse().expect("a whole number")
}

/// A key that a binary64 of the references holds.
pub fn key_of(x: f64) -> Key {
    Key::new(u8::try_from(integer(x)).expect("a key")).expect("a key")
}

/// An event of the references: its kind's name and its numbers after its instant.
pub fn kind(name: &str, x: &[f64]) -> Kind {
    match name {
        "on" => Kind::NoteOn {
            channel: 0,
            key: key_of(x[0]),
            velocity: x[1],
            id: None,
        },
        "off" => Kind::NoteOff {
            notes: Notes::on(0, key_of(x[0])),
        },
        "wheel" | "breath" | "aftertouch" => Kind::Controller {
            to: To::Channel(0),
            controller: match name {
                "wheel" => Controller::Wheel,
                "breath" => Controller::Breath,
                _ => Controller::Aftertouch,
            },
            position: x[0],
        },
        "bend" => Kind::Bend {
            to: To::Channel(0),
            position: x[0],
        },
        "per-note" => Kind::PerNote {
            notes: Notes::on(0, key_of(x[0])),
            keys: x[1],
        },
        "tune" => Kind::MasterTune { cents: x[0] },
        "foot" => Kind::Portamento {
            to: To::Channel(0),
            on: x[0] != 0.0,
        },
        _ => panic!("an event of no kind: {name}"),
    }
}

/// A parameter of a scale.
pub fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// The part of an audio scenario's head: VOICE INIT with its algorithm, its
/// feedback, its pitch envelope, its LFO without a delay, its PMS and
/// TRANSPOSE, and each operator's mode, COARSE, FINE, DETUNE, envelope, rate
/// scaling, output level and velocity sensitivity; and its bend and
/// modulation wheel: the 113 numbers that begin a line of `audio.txt` and, after its
/// rate and its length, of `signal.txt`.
pub fn audio_part(head: &[f64]) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(u8::try_from(integer(head[1])).expect("a number")).expect("an algorithm");
    voice.feedback = value(head[2]);
    voice.pitch_envelope.rates = [value(head[6]), value(head[7]), value(head[8]), value(head[9])];
    voice.pitch_envelope.levels = [value(head[10]), value(head[11]), value(head[12]), value(head[13])];
    voice.lfo.speed = value(head[14]);
    voice.lfo.wave = Wave::from_step(u8::try_from(integer(head[15])).expect("a step")).expect("a wave");
    voice.lfo.sync = head[16] != 0.0;
    voice.lfo.pitch_depth = value(head[17]);
    voice.pitch_sensitivity = value(head[18]);
    voice.transpose = value(head[19]);
    for (k, operator) in voice.operators.iter_mut().enumerate() {
        let x = &head[23 + 15 * k..38 + 15 * k];
        operator.mode = if x[0] == 0.0 { Mode::Ratio } else { Mode::Fixed };
        operator.coarse = value(x[1]);
        operator.fine = value(x[2]);
        operator.detune = value(x[3]);
        operator.envelope.rates = [value(x[4]), value(x[5]), value(x[6]), value(x[7])];
        operator.envelope.levels = [value(x[8]), value(x[9]), value(x[10]), value(x[11])];
        operator.rate_scaling = value(x[12]);
        operator.output_level = value(x[13]);
        operator.velocity_sensitivity = value(x[14]);
    }
    let function = &mut part.function;
    function.pitch_bend_range = value(head[20]);
    function.pitch_bend_step = value(head[21]);
    function.modulation_wheel.range = value(head[22]);
    part
}
