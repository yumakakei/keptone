// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user moves in an editor, on its way to the sound, to what is saved and to the host
//! (docs/DESIGN.md §5): under hosts that send it back late, rounded, in part or not at all, change
//! values of their own and load states meanwhile.

use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::collections::{BTreeMap, VecDeque};

use keptone_engine::engine::Played;
use keptone_host::edits::Edit;
use keptone_host::io::{Input, Message, Output};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::plugin::{Plugin, Telling};
use keptone_host::values::Values;
use keptone_host::view::View;
use keptone_model::id::PartParameter;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State};

const RATE: f64 = 48_000.0;

/// What the plugin has said of the edits with a block or a flush.
#[derive(Debug, Default)]
struct Told(Vec<(u32, Edit)>);

impl Output for Told {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn edited(&mut self, sample: u32, edit: Edit) {
        self.0.push((sample, edit));
    }

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

/// A parameter of a part, by its name.
fn of(part: u16, name: &str) -> Parameter {
    Parameter::Part(part, PartParameter::of_name(name).expect("a parameter"))
}

fn level() -> Parameter {
    of(0, "voice.op1.output_level")
}

/// A block of so many samples of messages, and what the plugin said of the edits.
fn block(plugin: &Plugin, messages: &[(u32, Message<'_>)], samples: usize) -> Vec<(u32, Edit)> {
    let (mut left, mut right, mut told) = (vec![0.0; samples], vec![0.0; samples], Told::default());
    plugin
        .process(&messages, &mut told, &mut [&mut left, &mut right])
        .expect("an active plugin");
    told.0
}

/// The value that sounds.
fn sounds(plugin: &Plugin, parameter: Parameter) -> f64 {
    plugin
        .sounding(|values, _| values.value(parameter))
        .flatten()
        .expect("a value")
}

/// A value of a movement in one go.
fn move_to(view: &mut View, parameter: Parameter, value: f64) {
    view.edit(Edit::Begin(parameter));
    view.edit(Edit::Value(parameter, value));
    view.edit(Edit::End(parameter));
}

/// What the main thread is to tell the host of edits.
fn attend(plugin: &Plugin) -> Vec<Edit> {
    plugin.attend().expect("the main thread's half").edits
}

#[test]
fn an_edit_is_everywhere_as_it_is() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    // One that no way of a host's has as it is, while the plugin is not active: it is seen, asked for and saved.
    let value = 50.123_456_789_012_34;
    move_to(&mut view, level(), value);
    assert_eq!(view.seen().value(level()), Some(value));
    assert_eq!(plugin.value(level()), Some(value));
    let saved = plugin.save().expect("a state");
    let (saved, _) = state::read(saved.as_bytes(), 64).expect("a state");
    assert_eq!(saved.parts()[0].patch.voice.operators[0].output_level.get(), value);
    // An engine that is prepared then has it, and one made while it is there takes it with its next block, or with a
    // flush.
    plugin.activate(RATE).expect("an activation");
    assert_eq!(sounds(&plugin, level()), value);
    for (n, next) in [0.1 + 0.2, 98.999_999_999_999_9].into_iter().enumerate() {
        move_to(&mut view, level(), next);
        assert_eq!(plugin.value(level()), Some(next));
        assert_ne!(sounds(&plugin, level()), next);
        if n == 0 {
            block(&plugin, &[], 16);
        } else {
            plugin.flush(&&[][..]).expect("a flush");
        }
        assert_eq!(sounds(&plugin, level()), next);
    }
    // Beyond its scale, and from there to the scale's end, which from a host would be its own number come back.
    for next in [120.5, 99.0, -3.0, 0.0] {
        move_to(&mut view, level(), next);
        block(&plugin, &[], 16);
        assert_eq!(
            [sounds(&plugin, level()), view.seen().value(level()).expect("a value")],
            [next; 2]
        );
    }
    attend(&plugin);
    // What takes whole values alone takes nothing else, and nothing takes what is no number.
    let algorithm = of(0, "voice.algorithm");
    for (parameter, wrong) in [
        (algorithm, 4.5),
        (algorithm, 34.0),
        (algorithm, 0.0),
        (level(), f64::NAN),
        (level(), f64::INFINITY),
        (Parameter::A4, 0.0),
    ] {
        let before = view.seen().value(parameter);
        move_to(&mut view, parameter, wrong);
        block(&plugin, &[], 16);
        assert_eq!(view.seen().value(parameter), before);
        assert_eq!(Some(sounds(&plugin, parameter)), before);
        assert_eq!(attend(&plugin), [Edit::Begin(parameter), Edit::End(parameter)]);
    }
    move_to(&mut view, algorithm, 33.0);
    move_to(&mut view, of(1, "part.on"), 1.0);
    move_to(&mut view, Parameter::A4, 442.25);
    move_to(&mut view, Parameter::MasterTune, -12.5);
    move_to(&mut view, Parameter::Gain, 0.75);
    block(&plugin, &[], 16);
    let there = [
        algorithm,
        of(1, "part.on"),
        Parameter::A4,
        Parameter::MasterTune,
        Parameter::Gain,
    ];
    assert_eq!(
        there.map(|parameter| sounds(&plugin, parameter)),
        [33.0, 1.0, 442.25, -12.5, 0.75]
    );
    plugin.deactivate().expect("the end of it");
    assert_eq!(plugin.value(Parameter::Gain), Some(0.75));
}

#[test]
fn the_host_is_told_of_movements() {
    use Edit::{Begin, End, Value};
    let (one, other) = (level(), of(1, "function.pitch_bend_range"));
    for telling in [Telling::Main, Telling::Blocks] {
        let plugin = Plugin::telling(telling);
        let mut view = plugin.view().expect("a view");
        // Where the format has it: with a flush while there are no blocks, or on the main thread.
        let hear = |is_active: bool| match telling {
            Telling::Main => {
                if is_active {
                    assert_eq!(block(&plugin, &[], 16), []);
                }
                attend(&plugin)
            }
            Telling::Blocks => {
                assert_eq!(attend(&plugin), []);
                let mut told = Told::default();
                if is_active {
                    told.0 = block(&plugin, &[], 16);
                } else {
                    plugin.flush_to(&&[][..], &mut told).expect("a flush");
                }
                assert!(told.0.iter().all(|(sample, _)| *sample == 0));
                told.0.into_iter().map(|(_, edit)| edit).collect()
            }
        };
        for is_active in [false, true] {
            if is_active {
                plugin.activate(RATE).expect("an activation");
            }
            assert_eq!(hear(is_active), []);
            view.edit(Begin(one));
            assert_eq!(hear(is_active), [Begin(one)]);
            // Of what moves faster than it is told there is where it has come to.
            for value in [1.0, 2.0, 3.5] {
                view.edit(Value(one, value));
            }
            view.edit(Begin(other));
            view.edit(Value(other, 7.25));
            assert_eq!(hear(is_active), [Value(one, 3.5), Begin(other), Value(other, 7.25)]);
            view.edit(End(one));
            assert_eq!(hear(is_active), [End(one)]);
            // Movements that follow one another meanwhile are one, whether one of them is under way or none is.
            view.edit(End(other));
            view.edit(Begin(other));
            assert_eq!(hear(is_active), []);
            view.edit(End(other));
            move_to(&mut view, one, 10.0);
            move_to(&mut view, one, 11.0);
            assert_eq!(hear(is_active), [Begin(one), Value(one, 11.0), End(one), End(other)]);
            // The same value again is an edit as well.
            move_to(&mut view, one, 11.0);
            assert_eq!(hear(is_active), [Begin(one), Value(one, 11.0), End(one)]);
        }
        // A movement goes on from one activation to the next, and ends with the state on which it began.
        view.edit(Begin(one));
        assert_eq!(hear(true), [Begin(one)]);
        plugin.deactivate().expect("the end of it");
        assert_eq!(hear(false), []);
        plugin.activate(44_100.0).expect("an activation");
        view.edit(Value(one, 40.0));
        assert_eq!(hear(true), [Value(one, 40.0)]);
        plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
        assert_eq!(hear(true), [End(one)]);
        // What is done to the values of a state that has gone goes with it.
        view.edit(Value(one, 41.0));
        view.edit(End(one));
        move_to(&mut view, other, 3.0);
        assert_eq!(hear(true), []);
        assert_eq!(plugin.value(one), Some(99.0));
        assert_eq!(view.seen().value(one), Some(41.0));
        assert!(view.look());
        assert_eq!(view.seen().value(one), Some(99.0));
        // The same while a state waits for a block as the plugin's activation ends.
        view.edit(Begin(one));
        view.edit(Value(one, 60.0));
        assert_eq!(hear(true), [Begin(one), Value(one, 60.0)]);
        plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
        view.look();
        view.edit(Begin(one));
        plugin.deactivate().expect("the end of it");
        assert_eq!(hear(false), [End(one), Begin(one)]);
        view.edit(End(one));
        assert_eq!(hear(false), [End(one)]);
    }
}

/// How a host sends back what it is told of an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Back {
    /// Each value as it was told.
    Whole,
    /// In 32 bits.
    Rounded,
    /// Of those of one block the last.
    Last,
    /// Not at all.
    Never,
}

/// How a format has a host give values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Plain,
    Normalized,
    Narrowed,
}

impl Format {
    /// The number that a host is given for a value.
    fn told(self, parameter: Parameter, value: f64) -> f64 {
        match self {
            Self::Plain => parameter.shown(value),
            Self::Normalized => parameter.normalized(value),
            Self::Narrowed => f64::from(parameter.narrowed(value)),
        }
    }

    /// The value that a number is where nothing knows of an edit.
    fn plain(self, parameter: Parameter, number: f64) -> f64 {
        match self {
            Self::Plain | Self::Narrowed => number,
            Self::Normalized => parameter.plain(number),
        }
    }

    fn message(self, parameter: Parameter, value: f64) -> Message<'static> {
        match self {
            Self::Plain => Message::Set { parameter, value },
            Self::Normalized => Message::Normalized {
                parameter,
                value,
                over: None,
            },
            Self::Narrowed => Message::Narrowed {
                parameter,
                value,
                over: None,
            },
        }
    }
}

/// A host that the plugin tells of edits, and that sends them on with what it changes itself.
struct Host {
    format: Format,
    back: Back,
    /// What it has yet to send, each with how many blocks it still waits: in its own order.
    queue: VecDeque<(u32, Parameter, f64)>,
    /// The last word on each parameter in that order: an edit's value, or a number of its own.
    last: BTreeMap<u32, (Parameter, f64)>,
    /// Which parameters are held, as far as it has been told.
    held: BTreeMap<u32, bool>,
}

impl Host {
    fn hear(&mut self, edits: impl IntoIterator<Item = Edit>, wait: u32) {
        for edit in edits {
            let parameter = edit.parameter();
            let held = self.held.entry(parameter.id().bits()).or_default();
            match edit {
                Edit::Begin(_) => assert!(!core::mem::replace(held, true)),
                Edit::End(_) => assert!(core::mem::replace(held, false)),
                Edit::Value(_, value) => {
                    assert!(*held);
                    let mut number = self.format.told(parameter, value);
                    if self.back == Back::Never {
                        continue;
                    }
                    if self.back == Back::Rounded {
                        #[expect(
                            clippy::as_conversions,
                            clippy::cast_possible_truncation,
                            reason = "as such a host does"
                        )]
                        let rounded = number as f32;
                        number = f64::from(rounded);
                    }
                    self.queue.push_back((wait, parameter, number));
                    self.last.insert(parameter.id().bits(), (parameter, value));
                }
            }
        }
    }

    /// Changes a value of its own accord.
    fn change(&mut self, parameter: Parameter, value: f64, wait: u32) {
        let number = self.format.told(parameter, value);
        self.queue.push_back((wait, parameter, number));
        self.last
            .insert(parameter.id().bits(), (parameter, self.format.plain(parameter, number)));
    }

    /// What it sends with a block.
    fn send(&mut self) -> Vec<(u32, Message<'static>)> {
        self.queue
            .iter_mut()
            .for_each(|waits| waits.0 = waits.0.saturating_sub(1));
        let ready = self.queue.iter().take_while(|waits| waits.0 == 0).count();
        let mut sent: Vec<(u32, Parameter, f64)> = self.queue.drain(..ready).collect();
        if self.back == Back::Last {
            let all = sent.clone();
            let mut place = 0;
            sent.retain(|(_, parameter, _)| {
                place += 1;
                !all[place..].iter().any(|(_, other, _)| other == parameter)
            });
        }
        sent.into_iter()
            .map(|(_, parameter, number)| (0, self.format.message(parameter, number)))
            .collect()
    }
}

/// `SplitMix64`.
struct Random(u64);

impl Random {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Of so many numbers from 0 on one.
fn pick(random: &mut Random, count: u64) -> u64 {
    random.next() % count
}

/// A number between 0 and 1.
fn share(random: &mut Random) -> f64 {
    #[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "53 bits")]
    let bits = (random.next() >> 11) as f64;
    bits / 9_007_199_254_740_992.0
}

/// A plugin with an editor whose user moves five parameters, under a host.
struct Session {
    random: Random,
    telling: Telling,
    plugin: Plugin,
    view: View,
    host: Host,
    parameters: [Parameter; 5],
    moving: [bool; 5],
}

impl Session {
    fn new(seed: u64) -> Self {
        let mut random = Random::new(seed);
        let telling = [Telling::Main, Telling::Blocks][index(&mut random, 2)];
        let plugin = Plugin::telling(telling);
        plugin.activate(RATE).expect("an activation");
        Self {
            telling,
            view: plugin.view().expect("a view"),
            plugin,
            host: Host {
                format: [Format::Plain, Format::Normalized, Format::Narrowed][index(&mut random, 3)],
                back: [Back::Whole, Back::Rounded, Back::Last, Back::Never][index(&mut random, 4)],
                queue: VecDeque::new(),
                last: BTreeMap::new(),
                held: BTreeMap::new(),
            },
            parameters: [
                level(),
                of(0, "voice.op6.eg.rate.1"),
                of(1, "voice.lfo.speed"),
                of(0, "function.portamento_time"),
                Parameter::MasterTune,
            ],
            moving: [false; 5],
            random,
        }
    }

    /// One of the parameters, and a value on its scale.
    fn value(&mut self) -> (usize, f64) {
        let place = index(&mut self.random, 5);
        let (least, most) = self.parameters[place].range();
        (place, share(&mut self.random).mul_add(most - least, least))
    }

    /// The user moves some, the host may change one and may load another state.
    fn go_on(&mut self) {
        for _ in 0..index(&mut self.random, 5) {
            let (place, value) = self.value();
            let parameter = self.parameters[place];
            if !core::mem::replace(&mut self.moving[place], true) {
                self.view.edit(Edit::Begin(parameter));
            }
            self.view.edit(Edit::Value(parameter, value));
            if index(&mut self.random, 3) == 0 {
                self.moving[place] = false;
                self.view.edit(Edit::End(parameter));
            }
        }
        if index(&mut self.random, 6) == 0 {
            let (place, value) = self.value();
            let wait = self.wait();
            self.host.change(self.parameters[place], value, wait);
        }
        if index(&mut self.random, 25) == 0 {
            // What the host has yet to send of the state before is not sent any more.
            let state = state::write(&State::new());
            self.plugin.load(state.as_bytes()).expect("a state");
            self.host.hear(attend(&self.plugin), 1);
            self.host.queue.clear();
            self.host.last.clear();
            self.moving = [false; 5];
            self.view.look();
        }
    }

    /// The user lets go of everything.
    fn let_go(&mut self) {
        for (moving, parameter) in self.moving.iter_mut().zip(self.parameters) {
            if core::mem::take(moving) {
                self.view.edit(Edit::End(parameter));
            }
        }
    }

    /// For how many blocks the host keeps what it sends.
    fn wait(&mut self) -> u32 {
        1 + u32::try_from(index(&mut self.random, 3)).expect("a few")
    }

    /// The host calls the plugin, on both threads or on one or none, and how many messages it sent.
    fn call(&mut self, is_over: bool) -> usize {
        let (wait, mut sent) = (self.wait(), Vec::new());
        if is_over || index(&mut self.random, 3) > 0 {
            self.host.hear(attend(&self.plugin), wait);
        }
        if is_over || index(&mut self.random, 4) > 0 {
            sent = self.host.send();
            let told = block(&self.plugin, &sent, 16);
            self.host.hear(told.into_iter().map(|(_, edit)| edit), wait);
        }
        if index(&mut self.random, 2) == 0 {
            self.view.look();
        }
        sent.len()
    }
}

/// Of so many places one.
fn index(random: &mut Random, count: u64) -> usize {
    usize::try_from(pick(random, count)).expect("a place")
}

#[test]
fn everyone_ends_at_the_last_word() {
    let mut returned = 0;
    for seed in 0..400 {
        let mut session = Session::new(seed);
        for _ in 0..40 + index(&mut session.random, 60) {
            session.go_on();
            returned += session.call(false);
        }
        session.let_go();
        for _ in 0..30 {
            returned += session.call(true);
        }
        let Session {
            plugin,
            mut view,
            host,
            telling,
            ..
        } = session;
        plugin.attend().expect("the main thread's half");
        view.look();
        assert!(host.held.values().all(|held| !held), "{seed}");
        for parameter in session.parameters {
            let own = [
                sounds(&plugin, parameter),
                plugin.value(parameter).expect("a value"),
                view.seen().value(parameter).expect("a value"),
            ];
            let about = format!("{seed}, {parameter:?}, {:?}, {:?}, {telling:?}", host.format, host.back);
            assert_eq!(own, [own[0]; 3], "{about}");
            let last = host.last.get(&parameter.id().bits());
            if let Some((_, last)) = last.filter(|_| host.back != Back::Never) {
                assert_eq!(own[0], *last, "{about}");
            }
        }
    }
    assert!(returned > 10_000, "{returned}");
}

#[test]
fn an_edit_that_comes_back_moves_nothing() {
    for (telling, samples) in [(Telling::Main, 16_usize), (Telling::Blocks, 64)] {
        let plugin = Plugin::telling(telling);
        plugin.activate(RATE).expect("an activation");
        let mut view = plugin.view().expect("a view");
        let hear = || match telling {
            Telling::Main => attend(&plugin),
            Telling::Blocks => Vec::new(),
        };
        let normalized = |value: f64| Message::Normalized {
            parameter: level(),
            value: level().normalized(value),
            over: None,
        };
        // Values whose way there and back rounds.
        let values = [31.7, 64.3, 31.7, 54.98];
        assert_ne!(level().plain(level().normalized(54.98)), 54.98);
        view.edit(Edit::Begin(level()));
        for value in values {
            view.edit(Edit::Value(level(), value));
            hear();
            block(&plugin, &[], samples);
        }
        // They come back one after another, the first of them once more than it was told, which is the host's own word.
        for value in values {
            block(&plugin, &[(3, normalized(value))], samples);
            assert_eq!(sounds(&plugin, level()), 54.98);
        }
        block(&plugin, &[(3, normalized(31.7))], samples);
        assert_eq!(sounds(&plugin, level()), level().plain(level().normalized(31.7)));
        // The last one's number is that edit whenever it comes.
        block(&plugin, &[], 60_000);
        block(&plugin, &[(3, normalized(54.98))], samples);
        assert_eq!(sounds(&plugin, level()), 54.98);
        // An earlier one's is the host's own a second after the host was told of it, or after a block of none.
        for value in [20.1, 22.1, 21.1] {
            view.edit(Edit::Value(level(), value));
            hear();
            block(&plugin, &[], samples);
        }
        let set = |value: f64| {
            let parameter = level();
            block(&plugin, &[(0, Message::Set { parameter, value })], 0);
            sounds(&plugin, level())
        };
        block(&plugin, &[], 47_999 - 3 * samples);
        assert_eq!(set(20.1), 21.1);
        block(&plugin, &[], samples + 1);
        assert_eq!(set(22.1), 22.1);
    }
}

#[test]
fn a_number_that_comes_back_twice_is_the_host_s_own_the_second_time() {
    let plugin = Plugin::telling(Telling::Blocks);
    let mut view = plugin.view().expect("a view");
    // While the plugin is not active the main thread knows it as well, by the last edit alone.
    let last = 54.98;
    move_to(&mut view, level(), last);
    let normalized = Message::Normalized {
        parameter: level(),
        value: level().normalized(last),
        over: None,
    };
    // Whether the host has moved it since or not.
    for since in [None, Some(40.0)] {
        if let Some(value) = since {
            let parameter = level();
            plugin
                .flush(&&[(0, Message::Set { parameter, value })][..])
                .expect("a flush");
            assert_eq!(plugin.value(level()), since);
        }
        plugin.flush(&&[(0, normalized)][..]).expect("a flush");
        assert_eq!(plugin.value(level()), Some(last));
    }
    plugin.activate(RATE).expect("an activation");
    for value in [10.5, 20.5] {
        move_to(&mut view, level(), value);
        block(&plugin, &[], 16);
    }
    let set = |value: f64| {
        let parameter = level();
        block(&plugin, &[(0, Message::Set { parameter, value })], 16);
        sounds(&plugin, level())
    };
    assert_eq!([set(10.5), set(10.5)], [20.5, 10.5]);
    // Where one is left out, those before it do not come any more.
    for value in [11.5, 21.5, 31.5] {
        move_to(&mut view, level(), value);
        block(&plugin, &[], 16);
    }
    assert_eq!([set(21.5), set(11.5)], [31.5, 11.5]);
    // Of a value beyond the scale the host is told the scale's end, and gives that back.
    move_to(&mut view, level(), 120.5);
    block(&plugin, &[], 16);
    assert_eq!([set(99.0), set(98.0)], [120.5, 98.0]);
    // Also after the user has moved on.
    for value in [-7.5, 50.5] {
        move_to(&mut view, level(), value);
        block(&plugin, &[], 16);
    }
    assert_eq!([set(0.0), set(0.0)], [50.5, 0.0]);
}

/// Messages of which something else is done as the first is read, once.
struct During<'a, F: FnOnce()> {
    does: Cell<Option<F>>,
    message: Message<'a>,
}

impl<F: FnOnce()> Input for During<'_, F> {
    fn count(&self) -> usize {
        1
    }

    fn message(&self, _: usize) -> (u32, Option<Message<'_>>) {
        if let Some(does) = self.does.take() {
            does();
        }
        (0, Some(self.message))
    }
}

#[test]
fn an_edit_that_comes_during_a_block_stands_above_what_the_block_leaves() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an activation");
    let mut view = plugin.view().expect("a view");
    let other = of(0, "voice.op2.output_level");
    move_to(&mut view, other, 5.0);
    block(&plugin, &[], 16);
    // The block has taken the edits that there were as the user moves another parameter and the main thread looks.
    let does = || {
        move_to(&mut view, level(), 62.3);
        assert_eq!(plugin.value(level()), Some(62.3));
    };
    let input = During {
        does: Cell::new(Some(does)),
        message: Message::Set {
            parameter: other,
            value: 7.0,
        },
    };
    let (mut left, mut right) = ([0.0; 16], [0.0; 16]);
    let status = plugin.process(&input, &mut Told::default(), &mut [&mut left, &mut right]);
    assert!(status.is_some());
    let there = [other, level()].map(|parameter| plugin.value(parameter));
    assert_eq!(there, [Some(7.0), Some(62.3)]);
}

#[test]
fn the_edits_of_another_state_are_counted_anew() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    for n in 0..5 {
        move_to(&mut view, level(), f64::from(n));
        assert_eq!(plugin.value(level()), Some(f64::from(n)));
    }
    // One of the state before, whose values the editor still has, goes with it.
    let state = state::write(&State::new());
    plugin.load(state.as_bytes()).expect("a state");
    move_to(&mut view, level(), 80.5);
    assert_eq!(plugin.value(level()), Some(99.0));
    // Fewer on the next state than there were on the one before, of which nobody looks for any meanwhile.
    for n in 0..5 {
        assert!(view.look());
        move_to(&mut view, level(), 12.5 + f64::from(n));
        assert_eq!(plugin.value(level()), Some(12.5 + f64::from(n)));
        plugin.load(state.as_bytes()).expect("a state");
    }
}

#[test]
fn a_movement_goes_on_as_others_where_the_parameters_become_others() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an activation");
    let mut view = plugin.view().expect("a view");
    view.edit(Edit::Begin(level()));
    view.edit(Edit::Value(level(), 31.0));
    assert_eq!(attend(&plugin), [Edit::Begin(level()), Edit::Value(level(), 31.0)]);
    // The host activates the plugin with a part more while the user holds the value.
    let count = settings::number_of("part.count").expect("a setting");
    view.set(count, Value::Integer(3));
    attend(&plugin);
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    assert_eq!(attend(&plugin), [Edit::End(level())]);
    view.look();
    for value in [32.0, 33.0] {
        view.edit(Edit::Value(level(), value));
        let told = [Edit::Begin(level()), Edit::Value(level(), value), Edit::End(level())];
        assert_eq!(attend(&plugin), told);
    }
    view.edit(Edit::End(level()));
    assert_eq!(attend(&plugin), []);
    move_to(&mut view, level(), 34.0);
    let told = [Edit::Begin(level()), Edit::Value(level(), 34.0), Edit::End(level())];
    assert_eq!(attend(&plugin), told);
}

#[test]
fn values_take_no_edit_that_is_none() {
    let mut values = Values::of(&State::new());
    for (parameter, wrong) in [
        (Parameter::A4, 0.0),
        (Parameter::Gain, f64::NAN),
        (of(0, "voice.algorithm"), 4.5),
        (of(0, "voice.algorithm"), 34.0),
    ] {
        let before = values.value(parameter);
        assert!(!values.edit(parameter, wrong));
        assert_eq!(values.value(parameter), before);
    }
    assert!(values.edit(level(), 120.0) && !values.edit(level(), 120.0));
    assert_eq!(values.value(level()), Some(120.0));
}

#[test]
fn a_movement_is_told_once_whatever_moves_beside_it() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    // Two that are neighbours.
    let beside = of(0, "voice.op1.velocity_sensitivity");
    let place = |parameter: Parameter| parameter.place(Extent::new(2, 6)).expect("a place");
    assert_eq!(place(beside) + 1, place(level()));
    for (parameter, value) in [(level(), 3.5), (beside, 4.5), (level(), 5.5)] {
        move_to(&mut view, parameter, value);
        let movement = [
            Edit::Begin(parameter),
            Edit::Value(parameter, value),
            Edit::End(parameter),
        ];
        assert_eq!(attend(&plugin), movement);
    }
}

#[test]
fn more_edits_than_are_kept_end_at_the_last_one() {
    let plugin = Plugin::telling(Telling::Blocks);
    plugin.activate(RATE).expect("an activation");
    let mut view = plugin.view().expect("a view");
    let value = |n: u32| f64::from(n) * 0.017 + 0.3;
    for n in 0..1_000 {
        move_to(&mut view, level(), value(n));
        block(&plugin, &[], 1);
    }
    // One of those that are kept is known for what it is, and one from before them is the host's own word.
    let set = |n: u32| {
        let (parameter, value) = (level(), value(n));
        block(&plugin, &[(0, Message::Set { parameter, value })], 1);
        sounds(&plugin, level())
    };
    assert_eq!([set(990), set(500)], [value(999), value(500)]);
    let messages: Vec<(u32, Message<'_>)> = (0..1_000)
        .map(|n| {
            let (parameter, value) = (level(), value(n));
            (0, Message::Set { parameter, value })
        })
        .collect();
    block(&plugin, &messages, 16);
    assert_eq!(sounds(&plugin, level()), value(999));
}

#[test]
fn what_is_no_edit_stays_the_host_s_word() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an activation");
    let mut view = plugin.view().expect("a view");
    let (one, other) = (level(), of(0, "voice.op2.output_level"));
    move_to(&mut view, one, 40.0);
    // Of another parameter, and with the edit, after it.
    let set = |parameter, value| (0, Message::Set { parameter, value });
    block(&plugin, &[set(other, 40.0), set(one, 41.0)], 16);
    assert_eq!([one, other].map(|parameter| sounds(&plugin, parameter)), [41.0, 40.0]);
    assert_eq!(attend(&plugin).len(), 3);
    view.look();
    assert_eq!(view.seen().value(one), Some(41.0));
    // An edit after it stands before the host has heard of it.
    move_to(&mut view, one, 42.0);
    assert_eq!(view.seen().value(one), Some(42.0));
    assert_eq!(plugin.value(one), Some(42.0));
    view.look();
    assert_eq!(view.seen().value(one), Some(42.0));
}

/// Says that something is over as it goes, so that nobody waits for a thread that has failed.
struct Ends<'a>(&'a AtomicBool);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[test]
fn three_threads_come_to_the_same_values() {
    for telling in [Telling::Main, Telling::Blocks] {
        let plugin = Plugin::telling(telling);
        plugin.activate(RATE).expect("an activation");
        let mut view = plugin.view().expect("a view");
        let (ended, blocks) = (AtomicBool::new(false), AtomicU64::new(0));
        let parameters: Vec<Parameter> = (0..Parameter::count(Extent::new(2, 6)))
            .filter_map(|place| Parameter::at(place, Extent::new(2, 6)))
            .collect();
        let numbers: Vec<Parameter> = parameters
            .into_iter()
            .filter(|parameter| parameter.is_number())
            .collect();
        let check = |held: &mut BTreeMap<u32, bool>, edit: Edit| {
            let held = held.entry(edit.parameter().id().bits()).or_default();
            match edit {
                Edit::Begin(_) => assert!(!core::mem::replace(held, true)),
                Edit::Value(..) => assert!(*held),
                Edit::End(_) => assert!(core::mem::replace(held, false)),
            }
        };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut held = BTreeMap::new();
                loop {
                    let is_over = ended.load(Ordering::Acquire);
                    for (_, edit) in block(&plugin, &[], 16) {
                        check(&mut held, edit);
                    }
                    blocks.fetch_add(1, Ordering::Relaxed);
                    if is_over {
                        break;
                    }
                }
                assert!(held.values().all(|held| !held));
            });
            scope.spawn(|| {
                let (mut held, seen) = (BTreeMap::new(), Cell::new(0));
                loop {
                    let is_over = ended.load(Ordering::Acquire);
                    for edit in attend(&plugin) {
                        seen.set(seen.get() + 1);
                        check(&mut held, edit);
                    }
                    if is_over {
                        break;
                    }
                }
                assert!(held.values().all(|held| !held));
                assert_eq!(seen.get() > 0, telling == Telling::Main);
            });
            let _ends = Ends(&ended);
            let mut random = Random::new(7);
            let count = u64::try_from(numbers.len()).expect("a few");
            let least = if cfg!(debug_assertions) { 20_000 } else { 200_000 };
            // And until the others have had their turns, however busy the machine is.
            let is_over = |n: u32| n >= least && blocks.load(Ordering::Relaxed) > 10;
            for _ in (0..).take_while(|n| !is_over(*n)) {
                let parameter = numbers[usize::try_from(pick(&mut random, count)).expect("a place")];
                view.edit(Edit::Begin(parameter));
                let before = view.seen().value(parameter);
                for _ in 0..=pick(&mut random, 2) {
                    let value = share(&mut random) * 50.0;
                    view.edit(Edit::Value(parameter, value));
                    // Nothing goes back to where it was, whatever has come of it meanwhile.
                    view.look();
                    let there = view.seen().value(parameter);
                    assert!(there == Some(value) || before.is_none(), "{there:?}");
                }
                view.edit(Edit::End(parameter));
            }
        });
        plugin.attend().expect("the main thread's half");
        view.look();
        for parameter in numbers {
            let own = [
                plugin.sounding(|values, _| values.value(parameter)).flatten(),
                plugin.value(parameter),
                view.seen().value(parameter),
            ];
            assert_eq!(own, [own[0]; 3], "{parameter:?}");
        }
    }
}
