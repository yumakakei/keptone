// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The settings that a user gives values in an editor (docs/DESIGN.md §7.4): from when on they hold, for what the host is
//! asked, and what becomes of parts that a lower count of them takes away.

use keptone_engine::configuration::Refusal;
use keptone_host::edits::Edit;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Ask, Error, Plugin};
use keptone_host::view::View;
use keptone_model::id::PartParameter;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::state::{self, State};
use keptone_model::voice::Name;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const RATE: f64 = 48_000.0;

fn number(name: &str) -> u16 {
    settings::number_of(name).expect("a setting")
}

fn of(settings: &Settings, name: &str) -> Value {
    settings.get(number(name)).expect("a value")
}

/// The state that is saved now.
fn saved(plugin: &Plugin) -> State {
    state::read(plugin.save().expect("a state").as_bytes(), 64)
        .expect("a state")
        .0
}

/// What the host is asked for.
fn asked(plugin: &Plugin) -> Vec<Ask> {
    plugin.attend().expect("the main thread's half").asks
}

fn level(part: u16) -> Parameter {
    Parameter::Part(
        part,
        PartParameter::of_name("voice.op1.output_level").expect("a parameter"),
    )
}

/// Gives a parameter a value as a user does.
fn move_to(view: &mut View, parameter: Parameter, value: f64) {
    let mut step = keptone_host::steps::Step::default();
    view.edit(Edit::Begin(parameter));
    view.change(&mut step, parameter, value);
    view.edit(Edit::End(parameter));
    view.keep(step);
}

#[test]
fn a_setting_holds_from_the_next_activation_on() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    let (voices, count) = (number("voice.count"), |settings: &Settings| of(settings, "voice.count"));
    // While it is not active, at once.
    view.set(voices, Value::Integer(8));
    assert!(!view.seen().waits() && count(&view.seen().settings) == Value::Integer(8));
    assert_eq!(asked(&plugin), [Ask::Changed]);
    view.look();
    let seen = view.seen();
    assert_eq!(
        (count(&seen.settings), count(&seen.next)),
        (Value::Integer(8), Value::Integer(8))
    );
    plugin.activate(RATE).expect("an activation");
    assert_eq!(asked(&plugin), []);
    // And then from the next one on, for which the host is asked.
    view.look();
    view.set(voices, Value::Integer(3));
    assert!(view.seen().waits() && count(&view.seen().next) == Value::Integer(3));
    assert_eq!(asked(&plugin), [Ask::Changed, Ask::Restart]);
    view.look();
    assert!(view.seen().waits() && count(&view.seen().settings) == Value::Integer(8));
    assert_eq!(count(saved(&plugin).settings()), Value::Integer(3));
    let shapes = || {
        (
            plugin.shape().expect("a shape").voices,
            plugin.coming_shape().expect("a shape").voices,
        )
    };
    assert_eq!(shapes(), (8, 3));
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    assert_eq!(shapes(), (3, 3));
    view.look();
    assert!(!view.seen().waits() && count(&view.seen().settings) == Value::Integer(3));
    assert_eq!(asked(&plugin), []);
    // One that it does not take, or has already, is nothing to anybody.
    view.set(voices, Value::Integer(0));
    view.set(voices, Value::Integer(3));
    assert_eq!(asked(&plugin), []);
    // Nor is there anything to do for one that has gone back before anybody has looked.
    view.set(voices, Value::Integer(5));
    view.set(voices, Value::Integer(3));
    assert_eq!(asked(&plugin), []);
    // Back again before the host has done what it was asked for, there is nothing to wait for.
    view.set(voices, Value::Integer(5));
    assert_eq!(asked(&plugin), [Ask::Changed, Ask::Restart]);
    view.set(voices, Value::Integer(3));
    assert_eq!(asked(&plugin), [Ask::Changed]);
    view.look();
    assert!(!view.seen().waits());
}

#[test]
fn what_is_given_last_is_there_though_the_editor_has_gone() {
    let plugin = Plugin::new();
    let voices = number("voice.count");
    let count = |plugin: &Plugin| of(saved(plugin).settings(), "voice.count");
    // For whoever saves the state before the plugin has been called for anything else.
    let mut view = plugin.view().expect("a view");
    view.set(voices, Value::Integer(5));
    assert_eq!(count(&plugin), Value::Integer(5));
    view.set(voices, Value::Integer(6));
    drop(view);
    // Which another editor does not change that comes meanwhile, nor an activation.
    drop(plugin.view());
    assert_eq!(count(&plugin), Value::Integer(6));
    let mut view = plugin.view().expect("a view");
    view.set(voices, Value::Integer(7));
    drop(view);
    plugin.activate(RATE).expect("an activation");
    assert_eq!(plugin.shape().expect("a shape").voices, 7);
    let mut view = plugin.view().expect("a view");
    view.set(voices, Value::Integer(8));
    drop(view);
    assert_eq!(asked(&plugin), [Ask::Changed, Ask::Restart]);
    assert_eq!(asked(&plugin), []);
    assert_eq!(plugin.setting("voice.count"), Some(Value::Integer(8)));
}

#[test]
fn whoever_takes_a_setting_is_called() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    let calls = [(); 2].map(|()| Arc::<AtomicU8>::default());
    let count = |own: &Arc<AtomicU8>| {
        let own = Arc::clone(own);
        move || {
            own.fetch_add(1, Ordering::Relaxed);
        }
    };
    let called = || calls.each_ref().map(|own| own.load(Ordering::Relaxed));
    let voices = number("voice.count");
    view.call_by(count(&calls[0]));
    view.set(voices, Value::Integer(7));
    assert_eq!(called(), [1, 0]);
    // The main thread alone, where it has a call of its own, and only for what is another value.
    view.attend_by(count(&calls[1]));
    for value in [8, 8, 0] {
        view.set(voices, Value::Integer(value));
    }
    assert_eq!(called(), [1, 1]);
    view.call();
    assert_eq!(called(), [2, 1]);
}

#[test]
fn a_setting_with_a_parameter_is_what_that_is() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    for is_active in [false, true] {
        if is_active {
            plugin.activate(RATE).expect("an activation");
        }
        let by = if is_active { 1.0 } else { 2.0 };
        move_to(&mut view, Parameter::Gain, 0.25 * by);
        move_to(&mut view, Parameter::A4, 441.0 * by);
        assert_eq!(plugin.setting("output.gain"), Some(Value::Number(0.25 * by)));
        assert_eq!(plugin.setting("tuning.a4_hz"), Some(Value::Number(441.0 * by)));
        assert_eq!(plugin.setting("voice.count"), Some(Value::Integer(16)));
        let given = saved(&plugin);
        assert_eq!(of(given.settings(), "output.gain"), Value::Number(0.25 * by));
        assert_eq!(of(given.settings(), "tuning.a4_hz"), Value::Number(441.0 * by));
        // Also beside another one that waits for the next activation.
        view.set(number("voice.count"), Value::Integer(if is_active { 9 } else { 16 }));
        move_to(&mut view, Parameter::Gain, 0.75 * by);
        move_to(&mut view, Parameter::A4, 439.0 * by);
        let given = saved(&plugin);
        let count = Value::Integer(if is_active { 9 } else { 16 });
        assert_eq!(of(given.settings(), "voice.count"), count);
        assert_eq!(of(given.settings(), "output.gain"), Value::Number(0.75 * by));
        assert_eq!(of(given.settings(), "tuning.a4_hz"), Value::Number(439.0 * by));
    }
    assert_eq!(plugin.setting("no.setting"), None);
}

#[test]
fn what_is_given_to_a_state_goes_with_it() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    let text = plugin.save().expect("a state");
    view.set(number("voice.count"), Value::Integer(3));
    plugin.load(text.as_bytes()).expect("a state");
    assert!(!asked(&plugin).contains(&Ask::Changed));
    assert_eq!(of(saved(&plugin).settings(), "voice.count"), Value::Integer(16));
    // What has come before that goes as well.
    view.look();
    view.set(number("voice.count"), Value::Integer(3));
    asked(&plugin);
    plugin.load(text.as_bytes()).expect("a state");
    assert_eq!(of(saved(&plugin).settings(), "voice.count"), Value::Integer(16));
}

/// A state of two parts, whose patches have names.
fn two_parts() -> String {
    let mut state = State::new();
    for (part, name) in state.parts_mut().iter_mut().zip(["one", "zwei \u{96f6}"]) {
        part.patch.voice.name = Name::new(name.into());
    }
    state::write(&state)
}

/// The names of the patches of a state's parts, and the level of the first operator of each.
fn parts(state: &State) -> Vec<(String, f64)> {
    let level = |place: usize| {
        let part = &state.parts()[place];
        (
            part.patch.voice.name.as_str().to_owned(),
            part.patch.voice.operators[0].output_level.get(),
        )
    };
    (0..state.parts().len()).map(level).collect()
}

#[test]
fn parts_that_are_taken_away_come_back() {
    let plugin = Plugin::new();
    plugin.load(two_parts().as_bytes()).expect("a state");
    let mut view = plugin.view().expect("a view");
    plugin.activate(RATE).expect("an activation");
    asked(&plugin);
    move_to(&mut view, level(0), 71.0);
    move_to(&mut view, level(1), 72.5);
    asked(&plugin);
    let count = number("part.count");
    let both = [("one".to_owned(), 71.0), ("zwei \u{96f6}".to_owned(), 72.5)];
    assert_eq!(parts(&saved(&plugin)), both);
    // It plays with both until the host has activated it again, and is saved with the one.
    view.set(count, Value::Integer(1));
    assert_eq!(asked(&plugin), [Ask::Changed, Ask::Restart]);
    view.look();
    assert_eq!(
        (view.seen().parts.len(), plugin.shape().expect("a shape").extent.parts()),
        (2, 2)
    );
    assert_eq!(parts(&saved(&plugin)), both[..1]);
    move_to(&mut view, level(1), 73.0);
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    assert_eq!(asked(&plugin), [Ask::Values, Ask::Programs]);
    view.look();
    assert_eq!(
        (view.seen().parts.len(), plugin.shape().expect("a shape").extent.parts()),
        (1, 1)
    );
    assert_eq!(plugin.value(level(1)), None);
    // The next one is that again, as it was by then, wherever the state is saved; and one more is as any that starts.
    view.set(count, Value::Integer(3));
    asked(&plugin);
    let mut three = both.to_vec();
    three[1].1 = 73.0;
    three.push(("INIT VOICE".to_owned(), 99.0));
    assert_eq!(parts(&saved(&plugin)), three);
    plugin.deactivate().expect("an end");
    // Whatever a host then sees has its value at once.
    assert_eq!(plugin.shape().expect("a shape").extent.parts(), 3);
    assert_eq!(
        [0, 1, 2].map(|part| plugin.value(level(part))),
        [71.0, 73.0, 99.0].map(Some)
    );
    plugin.activate(RATE).expect("an activation");
    assert_eq!(parts(&saved(&plugin)), three);
    view.look();
    let names: Vec<&str> = view
        .seen()
        .parts
        .iter()
        .map(|part| part.patch.voice.name.as_str())
        .collect();
    assert_eq!(names, three.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>());
    // What the user has done before can be taken back, and what is done now reaches the new ones.
    assert_eq!(view.steps(), [3, 0]);
    move_to(&mut view, level(2), 12.0);
    plugin.attend();
    assert_eq!(plugin.value(level(2)), Some(12.0));
    for _ in 0..4 {
        view.go_back(false).expect("a step");
    }
    plugin.attend();
    let first: Vec<f64> = parts(&saved(&plugin)).into_iter().map(|(_, level)| level).collect();
    assert_eq!(first, [99.0; 3]);
    // Another state has none of them, nor of those that lie aside.
    view.set(count, Value::Integer(1));
    asked(&plugin);
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    plugin.load(two_parts().as_bytes()).expect("a state");
    view.look();
    view.set(count, Value::Integer(3));
    asked(&plugin);
    assert_eq!(parts(&saved(&plugin))[2], three[2]);
}

#[test]
fn a_step_waits_for_its_part() {
    let plugin = Plugin::new();
    plugin.load(two_parts().as_bytes()).expect("a state");
    let mut view = plugin.view().expect("a view");
    plugin.activate(RATE).expect("an activation");
    // One on each part, and a third on what belongs to none of them.
    let of = [level(0), level(1), Parameter::A4];
    let before = of.map(|own| plugin.value(own).expect("a value"));
    for (own, value) in of.into_iter().zip([71.0, 72.5, 442.0]) {
        move_to(&mut view, own, value);
    }
    let parts = |view: &mut View, count: u64| {
        plugin.attend();
        view.look();
        view.set(number("part.count"), Value::Integer(count));
        plugin.attend();
        plugin.deactivate().expect("an end");
        plugin.activate(RATE).expect("an activation");
        plugin.attend();
        view.look();
    };
    parts(&mut view, 1);
    // The other part's is passed over, one way and the other.
    assert_eq!(view.steps(), [2, 0]);
    let back = |view: &mut View, is_forth: bool| view.go_back(is_forth).map(|step| step.changes()[0].parameter);
    assert_eq!(
        [(); 3].map(|()| back(&mut view, false)),
        [Some(of[2]), Some(of[0]), None]
    );
    assert_eq!(view.steps(), [0, 2]);
    assert_eq!(back(&mut view, true), Some(of[0]));
    assert_eq!(view.steps(), [1, 1]);
    parts(&mut view, 2);
    assert_eq!(view.steps(), [2, 1]);
    assert_eq!(
        [(); 3].map(|()| back(&mut view, false)),
        [Some(of[0]), Some(of[1]), None]
    );
    plugin.attend();
    assert_eq!(of.map(|own| plugin.value(own)), before.map(Some));
    assert_eq!(view.steps(), [0, 3]);
}

#[test]
fn more_parts_than_there_is_memory_for_are_not_there() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    for count in [u64::MAX, 1 << 40] {
        view.set(number("part.count"), Value::Integer(count));
        let told = plugin.attend().expect("the main thread's half");
        assert_eq!(
            told.reports,
            [format!("there is no memory for {count} parts of 6 operators each")]
        );
        view.look();
        assert_eq!(of(&view.seen().next, "part.count"), Value::Integer(2));
        assert_eq!(saved(&plugin).parts().len(), 2);
    }
}

#[test]
fn a_host_sees_the_parameters_of_the_parts_that_have_identifiers() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    for (count, seen) in [(1024, 1024), (1030, 1024), (3, 3)] {
        view.set(number("part.count"), Value::Integer(count));
        let told = plugin.attend().expect("the main thread's half");
        assert_eq!(told.reports, Vec::<String>::new());
        assert_eq!(plugin.coming_shape().expect("a shape").extent.parts(), seen);
        let parts = saved(&plugin).parts().len();
        assert_eq!(u64::try_from(parts).expect("a count"), count);
    }
}

#[test]
fn an_activation_that_is_refused_says_why_until_there_is_another() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    view.set(number("voice.count"), Value::Integer(1 << 50));
    assert_eq!(asked(&plugin), [Ask::Changed]);
    assert_eq!(plugin.activate(RATE), Err(Error::Refused(Refusal::Memory)));
    view.look();
    assert_eq!(view.seen().refused, Some(Refusal::Memory));
    // The host does not know that it could be activated now.
    view.set(number("voice.count"), Value::Integer(4));
    assert_eq!(asked(&plugin), [Ask::Changed, Ask::Restart]);
    plugin.activate(RATE).expect("an activation");
    view.look();
    assert_eq!(view.seen().refused, None);
    // Nor where another state has come, whatever that says.
    plugin.deactivate().expect("an end");
    view.set(number("voice.count"), Value::Integer(1 << 50));
    assert_eq!(asked(&plugin), [Ask::Changed]);
    plugin.activate(RATE).expect_err("no memory");
    let text = state::write(&State::new());
    plugin.load(text.as_bytes()).expect("a state");
    assert!(asked(&plugin).contains(&Ask::Restart));
    plugin.activate(RATE).expect("an activation");
    plugin.deactivate().expect("an end");
    plugin.load(text.as_bytes()).expect("a state");
    assert!(!asked(&plugin).contains(&Ask::Restart));
}
