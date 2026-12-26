// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the suites share that hold a part to the exact values of its scenarios, which
//! scripts write (docs/MATH.md §16): the numbers and the events that their lines give.

use keptone_engine::engine::{Controller, Key, Kind, Notes, To};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::Value as Parameter;

/// Settings at their defaults but for controllers that take their new positions at once, and
/// for some changes.
pub fn settings_of(changes: &[(&str, Value)]) -> Settings {
    let plain = [("control.glide_s", Value::Number(0.0))];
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

/// The controller of a name of the references.
fn controller(name: &str) -> Controller {
    match name {
        "wheel" => Controller::Wheel,
        "pedal" => Controller::Foot,
        "breath" => Controller::Breath,
        "aftertouch" => Controller::Aftertouch,
        _ => panic!("a controller of no name: {name}"),
    }
}

/// An event of the references: its kind's name and its numbers after its instant.
pub fn kind(name: &str, x: &[f64]) -> Kind {
    if let Some(own) = name.strip_prefix("own-") {
        return Kind::NoteController {
            notes: Notes::on(0, key_of(x[0])),
            controller: controller(own),
            position: x[1],
        };
    }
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
        "choke" => Kind::Choke {
            notes: Notes::on(0, key_of(x[0])),
        },
        "wheel" | "pedal" | "breath" | "aftertouch" => Kind::Controller {
            to: To::Channel(0),
            controller: controller(name),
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
        "volume" => Kind::Volume {
            notes: Notes::on(0, key_of(x[0])),
            volume: x[1],
        },
        "part-volume" => Kind::PartVolume {
            to: To::Channel(0),
            position: x[0],
        },
        "expression" => Kind::Expression {
            to: To::Channel(0),
            position: x[0],
        },
        "gain" => Kind::Gain { gain: x[0] },
        "tune" => Kind::MasterTune { cents: x[0] },
        "patch" => Kind::Patch {
            part: 0,
            index: usize::try_from(integer(x[0])).expect("a small index"),
        },
        "values" => Kind::Values {
            part: 0,
            index: usize::try_from(integer(x[0])).expect("a small index"),
        },
        "a4" => Kind::A4 { hz: x[0] },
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
