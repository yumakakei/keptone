// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The settings of docs/MATH.md §17: every choice that changes behaviour, each
//! with its name, the values it takes and its default.
//!
//! [`SPECS`] lists them in the order of MATH's table, and a setting's place
//! there is its number, which its ID holds (docs/DESIGN.md §7.4, [`crate::id`]):
//! from Keptone's first release on, a setting to come takes the next place,
//! and none is taken away.
//! [`Settings`] holds a value of each, each one its [`Spec`] takes, so that no
//! settings out of range can be made.

use crate::json::{self, Number};

/// The bounds of a setting that is a number: those of the values at which its
/// law means something, beyond which its method cannot go (MATH §0.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bounds {
    /// Any finite number.
    Finite,
    /// Above 0.
    Positive,
    /// 0 or above.
    NonNegative,
    /// Below 1.
    BelowOne,
}

impl Bounds {
    /// Whether a number lies within them, finite as every setting is.
    #[must_use]
    pub fn contain(self, value: f64) -> bool {
        value.is_finite()
            && match self {
                Self::Finite => true,
                Self::Positive => value > 0.0,
                Self::NonNegative => value >= 0.0,
                Self::BelowOne => value < 1.0,
            }
    }
}

/// What values a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// On or off.
    Switch,
    /// One of these, by its index, each the name MATH gives it.
    Choice(&'static [&'static str]),
    /// A binary64 within these bounds.
    Number(Bounds),
    /// An integer of at least this.
    Count(u64),
    /// Any integer of 64 bits.
    Seed,
}

/// A setting's value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    /// A switch's.
    Switch(bool),
    /// The index of a choice's name.
    Choice(u8),
    /// A number.
    Number(f64),
    /// A count or a seed.
    Integer(u64),
}

/// A setting: its name, the values it takes and its default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec {
    /// Its name, as MATH §17 gives it.
    pub name: &'static str,
    /// What values it takes.
    pub kind: Kind,
    /// Its default.
    pub default: Value,
}

impl Spec {
    /// A value of it as a state has it (docs/STATE-FORMAT.md): a switch's boolean, a choice's name, a number, or an integer,
    /// written whole.
    #[must_use]
    pub fn written(&self, value: Value) -> json::Value {
        match (self.kind, value) {
            (_, Value::Switch(on)) => json::Value::Bool(on),
            (Kind::Choice(names), Value::Choice(index)) => names
                .get(usize::from(index))
                .map_or(json::Value::Null, |name| json::Value::String((*name).to_owned())),
            (_, Value::Number(value)) => Number::from_f64(value).map_or(json::Value::Null, json::Value::Number),
            (_, Value::Integer(integer)) => json::Value::Number(Number::from_u64(integer)),
            (_, Value::Choice(_)) => json::Value::Null,
        }
    }

    /// What a value of JSON is for it, as [`Self::written`] writes it, if it is one of its kind; whether it takes it,
    /// [`Self::takes`] says.
    #[must_use]
    pub fn read(&self, value: &json::Value) -> Option<Value> {
        match self.kind {
            Kind::Switch => value.as_bool().map(Value::Switch),
            Kind::Choice(names) => value
                .as_str()
                .and_then(|name| names.iter().position(|known| *known == name))
                .and_then(|index| u8::try_from(index).ok())
                .map(Value::Choice),
            Kind::Number(_) => value.as_f64().map(Value::Number),
            Kind::Count(_) | Kind::Seed => value.as_u64().map(Value::Integer),
        }
    }

    /// Whether it takes a value.
    #[must_use]
    pub fn takes(&self, value: Value) -> bool {
        match (self.kind, value) {
            (Kind::Switch, Value::Switch(_)) | (Kind::Seed, Value::Integer(_)) => true,
            (Kind::Choice(names), Value::Choice(index)) => usize::from(index) < names.len(),
            (Kind::Number(bounds), Value::Number(number)) => bounds.contain(number),
            (Kind::Count(least), Value::Integer(count)) => count >= least,
            _ => false,
        }
    }
}

/// A switch, its default given.
const fn switch(name: &'static str, default: bool) -> Spec {
    Spec {
        name,
        kind: Kind::Switch,
        default: Value::Switch(default),
    }
}

/// A choice of names, its default the first.
const fn choice(name: &'static str, names: &'static [&'static str]) -> Spec {
    Spec {
        name,
        kind: Kind::Choice(names),
        default: Value::Choice(0),
    }
}

/// A number within bounds, its default given.
const fn number(name: &'static str, bounds: Bounds, default: f64) -> Spec {
    Spec {
        name,
        kind: Kind::Number(bounds),
        default: Value::Number(default),
    }
}

/// A count of at least `least`, its default given.
const fn count(name: &'static str, least: u64, default: u64) -> Spec {
    Spec {
        name,
        kind: Kind::Count(least),
        default: Value::Integer(default),
    }
}

/// The controller whose position of a note one of its expressions moves (MATH
/// §7.1, DESIGN §7.3), its default given by its index.
const fn expression(name: &'static str, default: u8) -> Spec {
    Spec {
        name,
        kind: Kind::Choice(&[
            "none",
            "modulation-wheel",
            "foot-controller",
            "breath-controller",
            "aftertouch",
        ]),
        default: Value::Choice(default),
    }
}

/// How many settings there are.
pub const COUNT: usize = 43;

/// Every setting, in the order of MATH §17's table; a setting's place is its
/// number.
pub const SPECS: [Spec; COUNT] = [
    number("tuning.a4_hz", Bounds::Positive, 440.0),
    choice("tuning.source", &["12-tet", "scala", "mts-esp"]),
    choice("osc.fixed_detune", &["msfa", "symmetric", "none"]),
    choice("osc.free_phase_start", &["continue", "zero", "random"]),
    number("eg.clock_hz", Bounds::Positive, 49096.0),
    choice("eg.rate_law", &["dx7", "exponential"]),
    switch("eg.attack_jump", true),
    choice("eg.static_segments", &["dx7", "none"]),
    number("param.level_glide_s", Bounds::NonNegative, 0.002),
    choice("lfo.scope", &["part", "voice"]),
    Spec {
        name: "lfo.seed",
        kind: Kind::Seed,
        default: Value::Integer(0),
    },
    number("am.max_steps", Bounds::Finite, 2048.0),
    choice("graph.algorithm_scope", &["patch", "voice"]),
    count("graph.operators", 1, 6),
    number("feedback.tau_s", Bounds::Positive, 1.5 / 49096.0),
    number("output.kernel_s", Bounds::Positive, 0.005),
    count("voice.max_panels", 1, 1_048_576),
    count("voice.count", 1, 16),
    choice("voice.steal", &["dx7", "oldest", "quietest", "released-first"]),
    // new-voice: a key pressed again takes a new voice, as the DX7's firmware
    // gives it one (MATH §13.2).
    Spec {
        name: "voice.retrigger",
        kind: Kind::Choice(&["same-voice", "new-voice"]),
        default: Value::Choice(1),
    },
    count("part.count", 1, 2),
    choice("part.function_source", &["patch", "part"]),
    number("output.gain", Bounds::Finite, 0.5),
    choice("output.carrier_normalization", &["none", "count", "sqrt-count"]),
    choice("output.channels", &["stereo", "mono"]),
    switch("syx.accept_bad_checksum", true),
    Spec {
        name: "syx.out_of_range",
        kind: Kind::Choice(&["clamp", "reject", "keep"]),
        default: Value::Choice(2),
    },
    count("json.max_depth", 0, 64),
    choice("tuning.transpose_octave", &["keys", "period"]),
    choice("scaling.key", &["key", "onset-pitch", "pitch"]),
    choice("tuning.modulation", &["pitch", "keys"]),
    number("feedback.relaxation_onset", Bounds::BelowOne, 0.9),
    choice("scaling.rate_key", &["frequency", "level"]),
    choice("syx.export_out_of_range", &["keep", "clamp"]),
    number("control.glide_s", Bounds::NonNegative, 0.01),
    expression("expression.pressure", 4),
    expression("expression.brightness", 2),
    expression("expression.vibrato", 1),
    expression("expression.expression", 3),
    count("midi.mpe_lower", 0, 0),
    count("midi.mpe_upper", 0, 0),
    count("expression.notes", 0, 256),
    count("syx.report_bytes", 0, 262_144),
];

/// The number of `tuning.a4_hz`, which a host has among its parameters (docs/DESIGN.md §7.4).
pub const A4_HZ: u16 = 0;

/// The number of `output.gain`, which a host has among its parameters as well.
pub const OUTPUT_GAIN: u16 = 22;

/// The number of `part.count`, by which a state has its parts.
pub const PART_COUNT: u16 = 20;

/// The number of `graph.operators`, by how many of which patches are played.
pub const OPERATORS: u16 = 13;

/// The number of a setting of a name, if one has it.
#[must_use]
pub fn number_of(name: &str) -> Option<u16> {
    SPECS
        .iter()
        .position(|spec| spec.name == name)
        .and_then(|place| u16::try_from(place).ok())
}

/// A value of each setting.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The values, in the order of [`SPECS`].
    values: [Value; COUNT],
}

impl Settings {
    /// Every setting at its default.
    #[must_use]
    pub fn new() -> Self {
        Self {
            values: SPECS.map(|spec| spec.default),
        }
    }

    /// The value of the setting of a number, if one has it.
    #[must_use]
    pub fn get(&self, number: u16) -> Option<Value> {
        self.values.get(usize::from(number)).copied()
    }

    /// Sets the setting of a number to a value, if one has the number and it
    /// takes the value, and says whether it did; a number setting takes −0
    /// as 0, so that equal values are written alike.
    pub fn set(&mut self, number: u16, value: Value) -> bool {
        let place = usize::from(number);
        let takes = SPECS.get(place).is_some_and(|spec| spec.takes(value));
        if takes {
            self.values[place] = match value {
                Value::Number(number) => Value::Number(number + 0.0),
                other => other,
            };
        }
        takes
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}
