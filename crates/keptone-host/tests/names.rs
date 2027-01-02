// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user calls a patch in an editor (docs/DESIGN.md §5): who has it from when on, how it is taken back, and what
//! becomes of it where messages, programs and states come.

use keptone_engine::engine::Played;
use keptone_host::edits::Edit;
use keptone_host::io::{Message, Output};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Ask, Plugin};
use keptone_host::steps::Step;
use keptone_host::view::View;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::syx::{self, Channel, Export};
use keptone_model::voice::Name;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// A name that no message can hold.
const LONG: &str = "E. Piano 1 \u{2014} 音色 \u{1f3b9}, brighter";

/// Who hears nothing.
struct Nobody;

impl Output for Nobody {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn edited(&mut self, _: u32, _: Edit) {}

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

/// A plugin whose two parts, on the first two channels, have the patches One and Two, of the first of which a later version
/// has written more, and whose memory has a voice, Memory.
fn plugin() -> Plugin {
    let mut state = State::new();
    for ((part, channel), name) in state.parts_mut().iter_mut().zip([0.0, 1.0]).zip(["One", "Two"]) {
        for (parameter, value) in [("part.on", 1.0), ("part.omni", 0.0), ("part.channel", channel)] {
            assert!(part.set_value(PartParameter::of_name(parameter).expect("a parameter"), value));
        }
        part.patch.voice.name = Name::new(name.to_owned());
    }
    let mut patch = Part::initial(true).patch;
    patch.voice.name = Name::new("Memory".to_owned());
    state.memory.push(Stored::new(patch));
    let text = state::write(&state);
    let (begin, end) = text.split_once("\"voice.name\": \"One\"").expect("the first patch");
    let text = format!("{begin}\"voice.name\": \"One\", \"voice.later\": 7{end}");
    let plugin = Plugin::new();
    plugin.load(text.as_bytes()).expect("a state");
    plugin.attend();
    plugin
}

/// Has the first part's patch be called by a name, as a user does.
fn rename(view: &mut View, part: usize, name: &str) {
    let mut step = Step::default();
    view.rename(&mut step, part, Name::new(name.to_owned()));
    view.keep(step);
}

/// What the parts' patches are called in the state that is saved now.
fn saved(plugin: &Plugin) -> Vec<String> {
    let state = state::read(plugin.save().expect("a state").as_bytes(), 64)
        .expect("a state")
        .0;
    let names = state
        .parts()
        .iter()
        .map(|part| part.patch.voice.name.as_str().to_owned());
    names.collect()
}

/// The same as an editor sees them.
fn seen(view: &mut View) -> Vec<String> {
    view.look();
    let parts = view.seen().parts.iter();
    parts.map(|part| part.patch.voice.name.as_str().to_owned()).collect()
}

/// Plays a block with some messages, and has the main thread and an editor hear of it.
fn play(plugin: &Plugin, view: &mut View, messages: &[Message<'_>]) {
    let every: Vec<(u32, Message<'_>)> = messages.iter().map(|message| (0, *message)).collect();
    let mut channels = [[0.0; 64]; 2];
    let mut channels = channels.each_mut().map(|own| &mut own[..]);
    plugin
        .process(&every.as_slice(), &mut Nobody, &mut channels)
        .expect("a block");
    plugin.attend();
    view.look();
}

/// A dump of a patch that is called INIT VOICE, for a channel.
fn dump(channel: u8) -> Vec<u8> {
    let channel = Channel::new(channel).expect("a channel");
    syx::write_voice(&Part::initial(true).patch.voice, channel, Export::default()).0
}

const fn raw(bytes: &[u8]) -> Message<'_> {
    Message::Sysex { group: 0, bytes }
}

/// The change by a message of the character at a place of the name of the first part's patch.
const fn character(place: u8, code: u8) -> [u8; 7] {
    // The name's first character is the parameter 145.
    [0xf0, 0x43, 0x10, 0x01, 0x11 + place, code, 0xf7]
}

#[test]
fn a_patch_is_called_what_its_user_writes() {
    for is_active in [false, true] {
        let plugin = plugin();
        if is_active {
            plugin.activate(48_000.0).expect("an activation");
        }
        let mut view = plugin.view().expect("a view");
        let mut other = plugin.view().expect("a view");
        // The main thread leaves something at which the editor has not looked yet.
        other.edit(Edit::Value(Parameter::A4, 441.0));
        plugin.attend();
        rename(&mut view, 0, LONG);
        assert_eq!(view.seen().parts[0].patch.voice.name.as_str(), LONG);
        // The editor has it on that as well, and whoever saves the state at once, with what a later version has written of the
        // patch.
        assert_eq!(seen(&mut view), [LONG, "Two"]);
        assert_eq!(saved(&plugin), [LONG, "Two"]);
        assert!(plugin.save().expect("a state").contains("\"voice.later\": 7"));
        // The host hears once that the state is another one, whenever the audio thread takes the name.
        let asks = || plugin.attend().expect("the main thread's half").asks;
        assert_eq!((asks(), asks()), (vec![Ask::Changed], vec![]));
        if is_active {
            play(&plugin, &mut view, &[]);
            assert_eq!(asks(), []);
        }
        for view in [&mut view, &mut other] {
            assert_eq!(seen(view), [LONG, "Two"]);
        }
        // Another one, and the second part's.
        rename(&mut other, 1, "");
        rename(&mut other, 0, "One");
        assert_eq!((asks(), asks()), (vec![Ask::Changed], vec![]));
        assert_eq!(
            (saved(&plugin), seen(&mut view)),
            (vec!["One".into(), String::new()], seen(&mut other))
        );
        // The one that it has is no other, and a part that there is not has none.
        rename(&mut other, 0, "One");
        rename(&mut other, 2, "None");
        assert_eq!((asks(), other.steps()), (vec![], [3, 0]));
    }
}

#[test]
fn the_main_thread_is_called_for_a_name() {
    let plugin = plugin();
    let mut view = plugin.view().expect("a view");
    let calls = Arc::new(AtomicU8::new(0));
    view.attend_by({
        let calls = Arc::clone(&calls);
        move || {
            calls.fetch_add(1, Ordering::Relaxed);
        }
    });
    // For another one alone, and for one that is taken back.
    for (name, count) in [(LONG, 1), (LONG, 1), ("Two", 2)] {
        rename(&mut view, 0, name);
        assert_eq!(calls.load(Ordering::Relaxed), count);
    }
    view.go_back(false);
    assert_eq!(calls.load(Ordering::Relaxed), 3);
}

#[test]
fn a_name_is_taken_back_and_written_again() {
    for is_active in [false, true] {
        let plugin = plugin();
        if is_active {
            plugin.activate(48_000.0).expect("an activation");
        }
        let mut view = plugin.view().expect("a view");
        let names = ["One", LONG, "", "Last"];
        for name in &names[1..] {
            rename(&mut view, 0, name);
        }
        let mut step = Step::default();
        view.change(&mut step, Parameter::A4, 442.0);
        view.keep(step);
        assert_eq!(view.go_back(false).and_then(|step| step.part()), None);
        for ways in [[2, 1, 0], [2, 1, 0]] {
            for own in ways {
                let step = view.go_back(false).expect("a step");
                assert_eq!((step.part(), step.is_none(), step.changes().len()), (Some(0), false, 0));
                if is_active {
                    play(&plugin, &mut view, &[]);
                }
                assert_eq!(
                    (saved(&plugin), seen(&mut view)),
                    (vec![names[own].to_owned(), "Two".into()], seen(&mut view))
                );
            }
            assert_eq!(view.steps(), [0, 4]);
            for name in &names[1..] {
                view.go_back(true);
                assert_eq!(saved(&plugin)[0], *name);
            }
        }
        // Nothing of it is a value of the host's.
        assert!(
            plugin
                .attend()
                .expect("the main thread's half")
                .edits
                .iter()
                .all(|edit| edit.parameter() == Parameter::A4)
        );
    }
}

#[test]
fn a_name_goes_with_its_patch() {
    let plugin = plugin();
    plugin.activate(48_000.0).expect("an activation");
    let mut view = plugin.view().expect("a view");
    let program = Message::Midi {
        group: 0,
        bytes: [0xc0, 0, 0],
    };
    rename(&mut view, 0, LONG);
    // What a message writes over it, before the audio thread has heard of it and after that.
    play(&plugin, &mut view, &[raw(&character(0, b'e'))]);
    play(&plugin, &mut view, &[raw(&character(9, b'2'))]);
    let written = LONG.replacen('E', "e", 1).replacen('1', "2", 1);
    assert_eq!(
        (seen(&mut view), saved(&plugin)),
        (vec![written.clone(), "Two".into()], vec![written, "Two".into()])
    );
    // The user's own takes the place of all of that, and ten characters by messages are a whole name.
    rename(&mut view, 0, "Mine");
    play(&plugin, &mut view, &[]);
    assert_eq!(seen(&mut view)[0], "Mine");
    let whole: Vec<[u8; 7]> = (0..10).map(|place| character(place, b'0' + place)).collect();
    let messages: Vec<Message<'_>> = whole.iter().map(|bytes| raw(bytes)).collect();
    rename(&mut view, 0, LONG);
    play(&plugin, &mut view, &messages);
    assert_eq!(
        (seen(&mut view), saved(&plugin)[0].as_str()),
        (vec!["0123456789".into(), "Two".into()], "0123456789")
    );
    // Another patch has its own, and nothing is taken back of what was done to the one before.
    rename(&mut view, 0, "Mine");
    rename(&mut view, 1, "Yours");
    let before = view.steps();
    play(&plugin, &mut view, &[raw(&dump(0))]);
    assert_eq!((before, view.steps()), ([5, 0], [1, 0]));
    assert_eq!(
        (seen(&mut view), saved(&plugin)),
        (vec!["INIT VOICE".into(), "Yours".into()], seen(&mut view))
    );
    // A voice of the memory's keeps what it is called there, whatever a user calls the part's.
    let name = || plugin.program_name(0, 0);
    for _ in 0..2 {
        play(&plugin, &mut view, &[program]);
        assert_eq!((seen(&mut view)[0].as_str(), name()), ("Memory", Some("Memory".into())));
        rename(&mut view, 0, "Mine");
        play(&plugin, &mut view, &[]);
        assert_eq!((saved(&plugin)[0].as_str(), name()), ("Mine", Some("Memory".into())));
    }
    // One that comes to the audio thread with a program change is that of the patch before.
    rename(&mut view, 0, "Late");
    play(&plugin, &mut view, &[program]);
    assert_eq!(
        (seen(&mut view)[0].as_str(), saved(&plugin)[0].as_str()),
        ("Memory", "Memory")
    );
}

#[test]
fn a_name_stays_as_parts_go_and_come() {
    let parts = settings::number_of("part.count").expect("a setting");
    for is_active in [false, true] {
        let plugin = plugin();
        // Has so many parts from now on, which an active one has once the host has activated it again.
        let count = |view: &mut View, count: u64| {
            view.set(parts, Value::Integer(count));
            plugin.attend();
            if is_active {
                plugin.deactivate().expect("no other call");
                plugin.activate(48_000.0).expect("an activation");
            }
        };
        if is_active {
            plugin.activate(48_000.0).expect("an activation");
        }
        let mut view = plugin.view().expect("a view");
        rename(&mut view, 0, LONG);
        rename(&mut view, 1, "Second");
        // The last part goes with its name and comes back with it, and what is done meanwhile is there as well, of which the
        // host hears though nothing has happened since.
        count(&mut view, 1);
        assert_eq!(seen(&mut view), [LONG]);
        rename(&mut view, 0, "Alone");
        let asks = plugin.attend().expect("the main thread's half").asks;
        assert!(asks.contains(&Ask::Changed));
        assert_eq!(saved(&plugin), ["Alone"]);
        count(&mut view, 3);
        let expected = ["Alone", "Second", "INIT VOICE"];
        assert_eq!(
            (seen(&mut view), saved(&plugin)),
            (expected.map(Into::into).to_vec(), expected.map(Into::into).to_vec())
        );
        // The steps go on over that.
        for (own, name) in [(2, "Alone"), (1, LONG)] {
            assert_eq!((view.steps()[0], seen(&mut view)[0].as_str()), (own + 1, name));
            view.go_back(false);
        }
        assert_eq!(seen(&mut view)[..2], [LONG, "Two"]);
    }
}

#[test]
fn a_name_goes_with_its_state() {
    let plugin = plugin();
    let mut view = plugin.view().expect("a view");
    rename(&mut view, 0, LONG);
    let asks = || plugin.attend().expect("the main thread's half").asks;
    // What is written for a state that another one has taken the place of is nobody's.
    plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
    rename(&mut view, 0, "Gone");
    assert_eq!(
        (saved(&plugin), seen(&mut view)),
        (vec!["INIT VOICE".to_owned(); 2], vec!["INIT VOICE".to_owned(); 2])
    );
    assert_eq!(view.steps(), [0, 0]);
    asks();
    rename(&mut view, 1, "New");
    assert_eq!(
        (saved(&plugin), asks()),
        (vec!["INIT VOICE".into(), "New".to_owned()], vec![Ask::Changed])
    );
    // It hears of the first name of all that a user writes in a state.
    plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
    view.look();
    rename(&mut view, 1, "First");
    assert_eq!(asks(), [Ask::Values, Ask::Programs, Ask::Changed]);
}
