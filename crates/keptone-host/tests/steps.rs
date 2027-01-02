// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The steps of what a user does in an editor (docs/UI.md §4.7): which of them are kept, who takes them back, and what
//! becomes of them where a state or a message gives the plugin other values than those to which they were done.

use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use keptone_engine::engine::Played;
use keptone_host::edits::Edit;
use keptone_host::io::{Message, Output};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_host::steps::Step;
use keptone_host::view::View;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::state::{self, State};
use keptone_model::syx::{self, Channel, Export};

const LEVEL: &str = "voice.op3.output_level";
const COARSE: &str = "voice.op3.coarse";

/// A parameter of a part, by its name.
fn of(part: u16, name: &str) -> Parameter {
    Parameter::Part(part, PartParameter::of_name(name).expect("a parameter"))
}

/// Who hears nothing.
struct Nobody;

impl Output for Nobody {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn edited(&mut self, _: u32, _: Edit) {}

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

/// A plugin with two parts, the first on the first channel and the second on the second.
fn plugin() -> Plugin {
    let mut state = State::new();
    for (part, channel) in state.parts_mut().iter_mut().zip([0.0, 1.0]) {
        for (name, value) in [
            ("part.on", 1.0),
            ("part.omni", 0.0),
            ("part.channel", channel),
            (LEVEL, 70.0),
        ] {
            assert!(part.set_value(PartParameter::of_name(name).expect("a parameter"), value));
        }
    }
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin
}

/// A system-exclusive message.
const fn raw(bytes: &[u8]) -> Message<'_> {
    Message::Sysex { group: 0, bytes }
}

/// Moves values as one step.
fn step(view: &mut View, values: &[(Parameter, f64)]) {
    let mut step = Step::default();
    for &(parameter, value) in values {
        view.edit(Edit::Begin(parameter));
        view.change(&mut step, parameter, value);
        view.edit(Edit::End(parameter));
    }
    view.keep(step);
}

/// The values of parameters as the plugin has them.
fn values<const COUNT: usize>(plugin: &Plugin, of: [Parameter; COUNT]) -> [f64; COUNT] {
    of.map(|own| plugin.value(own).expect("a value"))
}

/// Plays a message, and lets the main thread and an editor see what it has done.
fn play(plugin: &Plugin, view: &mut View, message: Message<'_>) {
    let (mut left, mut right) = ([0.0; 32], [0.0; 32]);
    plugin
        .process(&&[(0, message)][..], &mut Nobody, &mut [&mut left, &mut right])
        .expect("an active plugin");
    plugin.attend().expect("the main thread's half");
    view.look();
}

#[test]
fn a_step_is_taken_back_and_done_again_by_whoever_looks() {
    let plugin = plugin();
    let (mut view, mut other) = (plugin.view().expect("a view"), plugin.view().expect("a view"));
    let (level, coarse) = (of(0, LEVEL), of(1, COARSE));
    step(&mut view, &[(level, 0.1 + 0.2), (coarse, 3.0), (level, 50.0)]);
    step(&mut view, &[(Parameter::A4, 442.0)]);
    assert_eq!((view.steps(), other.steps()), ([2, 0], [2, 0]));
    plugin.attend().expect("the main thread's half");
    // The other one takes them back, in movements of the host's, which it calls.
    other.look();
    let calls = Arc::new(AtomicU64::new(0));
    let count = Arc::clone(&calls);
    other.call_by(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let step = other.go_back(false).expect("a step");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(step.changes()[0].values, [440.0, 442.0]);
    let first = other.go_back(false).expect("a step");
    let moved: Vec<(Parameter, [f64; 2])> = first.changes().iter().map(|own| (own.parameter, own.values)).collect();
    assert_eq!(moved, [(level, [70.0, 50.0]), (coarse, [1.0, 3.0])]);
    assert_eq!((other.go_back(false), other.steps()), (None, [0, 2]));
    assert_eq!(values(&plugin, [level, coarse, Parameter::A4]), [70.0, 1.0, 440.0]);
    let one = |own, value| [Edit::Begin(own), Edit::Value(own, value), Edit::End(own)];
    let told = plugin.attend().expect("the main thread's half").edits;
    assert_eq!(
        told,
        [one(Parameter::A4, 440.0), one(level, 70.0), one(coarse, 1.0)].concat()
    );
    // And the first one does them again.
    view.look();
    for expected in [Some(first), Some(step), None] {
        assert_eq!(view.go_back(true), expected);
    }
    assert_eq!(view.steps(), [2, 0]);
    assert_eq!(values(&plugin, [level, coarse, Parameter::A4]), [50.0, 3.0, 442.0]);
}

#[test]
fn only_what_has_come_of_it_is_kept() {
    let plugin = plugin();
    let mut view = plugin.view().expect("a view");
    let (level, coarse) = (of(0, LEVEL), of(0, COARSE));
    // Nothing, there and back, and what no parameter takes.
    view.keep(Step::default());
    step(&mut view, &[(level, 50.0), (level, 70.0)]);
    step(&mut view, &[(of(0, "voice.algorithm"), 0.5), (level, f64::NAN)]);
    assert_eq!(view.steps(), [0, 0]);
    // One value of two; what is less than any screen shows is something.
    step(&mut view, &[(level, 70.0f64.next_up()), (coarse, 2.0), (coarse, 1.0)]);
    let step_of = view.go_back(false).expect("a step");
    assert_eq!(step_of.changes().len(), 1);
    assert_eq!((view.seen().value(level), view.steps()), (Some(70.0), [0, 1]));
    // Nothing leaves those that can be done again, and something does not.
    view.keep(Step::default());
    assert_eq!(view.steps(), [0, 1]);
    step(&mut view, &[(coarse, 2.0)]);
    assert_eq!(view.steps(), [1, 0]);
}

#[test]
fn a_step_goes_with_its_state() {
    let plugin = plugin();
    let mut view = plugin.view().expect("a view");
    let level = of(0, LEVEL);
    step(&mut view, &[(level, 50.0)]);
    let mut open = Step::default();
    view.change(&mut open, level, 40.0);
    plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
    // Whether the editor has seen it or not, nothing is done to the other state.
    view.keep(open.clone());
    assert!(view.go_back(false).is_some());
    assert_eq!(values(&plugin, [level]), [0.0]);
    view.look();
    view.keep(open);
    assert_eq!((view.steps(), view.go_back(false)), ([0, 0], None));
    step(&mut view, &[(level, 1.0)]);
    assert_eq!(view.steps(), [1, 0]);
}

#[test]
fn a_step_goes_with_the_patch_of_its_part() {
    let plugin = plugin();
    let mut view = plugin.view().expect("a view");
    plugin.activate(48_000.0).expect("an activation");
    let (levels, a4) = ([of(0, LEVEL), of(1, LEVEL)], Parameter::A4);
    let set = |view: &mut View| {
        step(view, &[(levels[0], 50.0)]);
        step(view, &[(levels[1], 60.0)]);
        step(view, &[(a4, 441.0), (levels[0], 51.0)]);
        step(view, &[(levels[0], 52.0)]);
        step(view, &[(levels[1], 61.0)]);
        view.go_back(false);
        view.go_back(false);
        assert_eq!(view.steps(), [3, 2]);
    };
    set(&mut view);
    // Single values that others give, a character of the name and a program that there is none of leave them all.
    let midi = |bytes| Message::Midi { group: 0, bytes };
    for message in [
        Message::Set {
            parameter: of(0, COARSE),
            value: 5.0,
        },
        midi([0xb0, 1, 100]),
        raw(&[0xf0, 0x43, 0x10, 0x00, 0x02, 50, 0xf7]),
        raw(&[0xf0, 0x43, 0x10, 0x01, 0x11, b'K', 0xf7]),
        midi([0xc0, 99, 0]),
    ] {
        play(&plugin, &mut view, message);
        assert_eq!(view.steps(), [3, 2], "{message:?}");
    }
    assert!(view.seen().parts[0].patch.voice.name.as_str().starts_with('K'));
    // Another patch of the first part's, while something is done to both.
    let mut open = Step::default();
    view.change(&mut open, levels[0], 80.0);
    view.change(&mut open, levels[1], 81.0);
    let dumps = [0, 1].map(|part| {
        let channel = Channel::new(part).expect("a channel");
        syx::write_voice(&Part::initial(true).patch.voice, channel, Export::default()).0
    });
    play(&plugin, &mut view, raw(&dumps[0]));
    assert_eq!(view.steps(), [2, 1]);
    // What is done to both patches of the first, one after the other, leaves the second one's of it.
    view.change(&mut open, levels[0], 3.0);
    view.keep(open);
    assert_eq!(view.steps(), [3, 0]);
    let last = view.go_back(false).expect("a step");
    let moved: Vec<(Parameter, [f64; 2])> = last.changes().iter().map(|own| (own.parameter, own.values)).collect();
    assert_eq!(moved, [(levels[1], [60.0, 81.0]), (levels[0], [0.0, 3.0])]);
    assert_eq!(values(&plugin, [levels[0], levels[1], a4]), [0.0, 60.0, 441.0]);
    view.go_back(false);
    view.go_back(false);
    assert_eq!(values(&plugin, [levels[0], levels[1], a4]), [0.0, 70.0, 440.0]);
    // The second part's, twice, and what an editor does that has not looked since.
    let mut late = plugin.view().expect("a view");
    play(&plugin, &mut view, raw(&dumps[1]));
    play(&plugin, &mut view, raw(&dumps[1]));
    let before = view.steps();
    step(&mut late, &[(levels[1], 33.0)]);
    assert_eq!((before, view.steps()), ([0, 2], [0, 2]));
    late.look();
    step(&mut late, &[(levels[1], 34.0)]);
    assert_eq!(view.steps(), [1, 0]);
    // Of an engine that is prepared anew, or of none, they stay.
    plugin.deactivate().expect("the main thread's half");
    view.look();
    assert_eq!(view.steps(), [1, 0]);
    plugin.activate(44_100.0).expect("an activation");
    play(&plugin, &mut view, midi([0xb0, 1, 0]));
    assert_eq!(view.steps(), [1, 0]);
    play(&plugin, &mut view, raw(&dumps[1]));
    assert_eq!(view.steps(), [0, 0]);
}
