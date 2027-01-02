// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What an editor does with anything that a user, a window and a host may do to it and to its plugin, held to what it
//! promises: a property of an input of any bytes, which panics where the editor breaks its promise. The mutation tests of
//! keptone-ui (`any_acts.rs`) check it on inputs made at random, and a fuzz target of fuzz/libfuzzer, which takes this file
//! by its path, on what libFuzzer makes up: the two check the same.

#![allow(dead_code, unreachable_pub, reason = "each of the two takes some of it")]

#[path = "../../../keptone-clap/tests/bytes/mod.rs"]
pub mod bytes;

use core::cell::Cell;
use core::sync::atomic::{AtomicBool, Ordering};
use core::time::Duration;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bytes::{Bytes, parameter_at};
use keptone_engine::engine::Key as Pitch;
use keptone_engine::random;
use keptone_host::edits::Edit;
use keptone_host::io::Message;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Error, Plugin};
use keptone_host::view::{Seen, View};
use keptone_math::room;
use keptone_model::graph::{Edge, Graph, Kind as EdgeKind, Refusal};
use keptone_model::id::{Area, Kind, PartParameter};
use keptone_model::json::{self, Number};
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State};
use keptone_model::syx::{self, Channel, Export};
use keptone_model::voice::{self, Algorithm, Voice};
use keptone_platform::{Button, Composition, Event, Key, Modifiers, Pointer};
use keptone_render::outline::Stripes;
use keptone_ui::overview::{LEAST, Overview, SIZE};
use keptone_ui::settings::Settings;
use keptone_ui::text::{Hinting, Text};
use keptone_ui::theme::{Theme, Variant};
use keptone_ui::thread::{Content, Next};
use keptone_ui::words::Language;

use crate::drawn::{Drawn, Unheard};

/// The most work that an input may ask for, by what a frame takes: some seconds under the address sanitizer.
const MOST: u32 = 300;

/// The memory that a plugin has for whatever its settings ask for, which is some tens of times what those need that a
/// plugin starts with.
const ROOM: u64 = 1 << 26;

/// The most that an input may have of the settings by which a plugin may compute for as long as it likes: the default of the
/// first one, by which the heaviest patch takes some seconds, and ten times that of the second.
const RESTRAINED: [(&str, Value); 2] = [
    ("voice.max_panels", Value::Integer(1 << 20)),
    ("output.kernel_s", Value::Number(0.05)),
];

/// The most shapes that a frame may have, half as many again as the fullest that has been seen: of twelve operators in a
/// window of 9020 by 4504 pixels, in which each of their envelopes has some thousands.
const FULL: usize = 120_000;

/// Where the header has the arrows that take a step back and do it again, and where it has nothing, which closes a popover.
const ARROWS: [[f64; 2]; 2] = [[694.0, 25.0], [722.0, 25.0]];
const NOWHERE: [f64; 2] = [5.0, 5.0];

/// Scales that a host may say: the least by which there is anything to see, those of displays, and a large one.
const SCALES: [f64; 6] = [1.0 / 64.0, 0.1, 0.5, 1.0, 1.5, 8.0];

/// How many words the letters' masks take before they are made anew: 16 MiB, as where a process draws its editors.
const WORDS: usize = 1 << 22;

thread_local! {
    /// The letters, for all the editors of the thread, as a process has them for all of its own.
    static TEXT: Cell<Option<Text>> = const { Cell::new(None) };
}

/// The letters that there are, or new ones.
fn letters() -> Text {
    let kept = TEXT.take().filter(|text| text.masks().words().len() < WORDS);
    kept.unwrap_or_else(|| Text::new(Hinting::None, Stripes::None))
}

/// A plugin, an editor of it, and what is known of the two.
struct Session {
    plugin: Plugin,
    drawn: Drawn,
    /// What another one sees of the plugin's values.
    view: View,
    /// The movements that the host has heard the beginning of, and not yet the end.
    begun: HashSet<Parameter>,
    /// The values from before the first step, for as long as nobody but the user has moved any.
    before: Option<Seen>,
    is_active: bool,
    /// Whether the editor has been woken since it was asked last.
    woken: Arc<AtomicBool>,
    spent: u32,
}

/// An editor that says there when it is woken.
fn opened(plugin: &Plugin, woken: &Arc<AtomicBool>) -> Overview {
    let (view, woken) = (plugin.view().expect("a view"), Arc::clone(woken));
    view.wake_by(move || woken.store(true, Ordering::Relaxed));
    Overview::new(view)
}

/// Whether two have the same values and the same names.
fn is_same(one: &Seen, other: &Seen) -> bool {
    let bits = |seen: &Seen| [seen.gain, seen.a4_hz, seen.system.master_tune.cents()].map(f64::to_bits);
    bits(one) == bits(other) && one.parts == other.parts
}

impl Session {
    fn new(state: &State) -> Self {
        let plugin = Plugin::new();
        plugin.load(state::write(state).as_bytes()).expect("a state");
        let view = plugin.view().expect("a view");
        let before = Some(view.seen().clone());
        let woken = Arc::new(AtomicBool::new(false));
        let mut drawn = Drawn::with(&plugin, letters(), SIZE, 1.0);
        drawn.editor = opened(&plugin, &woken);
        Self {
            drawn,
            woken,
            plugin,
            view,
            begun: HashSet::new(),
            before,
            is_active: false,
            spent: 0,
        }
    }

    /// Whatever has been done, the host hears whole movements, of values that there are, and everybody has the last ones.
    fn check(&mut self) {
        // The host is asked for its menu of what there is alone, and within the window.
        for menu in self.drawn.menus.drain(..) {
            assert!(self.view.seen().value(menu.parameter).is_some(), "{menu:?}");
            let is_within = |(at, side): (f64, f64)| (0.0..=side).contains(&at);
            assert!(menu.at.into_iter().zip(self.drawn.size).all(is_within), "{menu:?}");
        }
        let mut told = self.plugin.attend().expect("the main thread's half");
        for (name, most) in RESTRAINED {
            let is_more = match (self.plugin.setting(name), most) {
                (Some(Value::Integer(own)), Value::Integer(most)) => own > most,
                (Some(Value::Number(own)), Value::Number(most)) => own > most,
                own => panic!("{name}: {own:?}"),
            };
            if is_more {
                self.view.look();
                self.view.set(settings::number_of(name).expect("a setting"), most);
                told.edits
                    .extend(self.plugin.attend().expect("the main thread's half").edits);
            }
        }
        self.view.look();
        // Other parts are no step of a user's.
        if self.before.as_ref().map(|seen| seen.parts.len()) != Some(self.view.seen().parts.len()) {
            self.before = None;
        }
        let mut last = HashMap::new();
        for edit in told.edits {
            match edit {
                Edit::Begin(own) => assert!(self.begun.insert(own), "{own:?} begins twice"),
                Edit::Value(own, value) => {
                    assert!(self.begun.contains(&own), "{own:?} goes to {value} in no movement");
                    assert!(own.is_taken(value), "{own:?} takes {value}");
                    last.insert(own, value);
                }
                Edit::End(own) => assert!(self.begun.remove(&own), "{own:?} ends that has not begun"),
            }
        }
        for (own, value) in last {
            let there = [self.view.seen().value(own), self.plugin.value(own)];
            assert_eq!(
                there.map(|own| own.map(f64::to_bits)),
                [Some(value.to_bits()); 2],
                "{own:?} is {there:?} after {value}"
            );
        }
    }

    /// Has somebody else than the user do something, by which the picture is another one only where the editor has been
    /// woken, or is to be drawn again by itself.
    fn behind(&mut self, act: impl FnOnce(&mut Self)) {
        let before = self.drawn.settled();
        self.woken.store(false, Ordering::Relaxed);
        act(self);
        self.check();
        if before.1 == Next::Change && !self.woken.load(Ordering::Relaxed) {
            let after = self.drawn.settled().0;
            let other = after.iter().zip(&before.0).find(|(one, other)| one != other);
            assert!(after == before.0, "nobody has woken the editor: {other:?}");
        }
        self.spent += 2;
    }

    /// Draws a frame, in which nothing is without bounds.
    fn show(&mut self) {
        let (shapes, _) = self.drawn.frame();
        assert!(!shapes.is_empty() && shapes.len() < FULL, "{} shapes", shapes.len());
        self.spent += 2;
    }

    /// Gives it another size and scale: some that a user may, or any that a host might, of a pixel or of thousands.
    fn resize(&mut self, by: [u8; 3], is_usual: bool) {
        let [wide, high, scale] = by.map(|byte| f64::from(byte) / 255.0);
        if is_usual {
            self.drawn.size = [1_600.0f64.mul_add(wide, LEAST[0]), 1_000.0f64.mul_add(high, LEAST[1])];
            self.drawn.scale = 3.5f64.mul_add(scale, 0.5);
        } else {
            self.drawn.scale = SCALES[usize::from(by[2]) % SCALES.len()];
            self.drawn.size = [wide, high].map(|side| 4_000.0f64.mul_add(side, 1.0) / self.drawn.scale);
        }
        self.show();
    }

    /// Has the editor drawn by another theme, and speak a language.
    fn dress(&mut self, theme: &Theme, language: Language) {
        self.drawn.dress(theme);
        self.drawn.speak(language);
        self.show();
    }

    /// Has the window hear something, once it has shown what there is, or before that.
    fn hear(&mut self, event: Event) {
        if self.spent / 2 % 2 == 0 {
            self.drawn.event(event);
        } else {
            self.drawn.event_as_said(event);
            self.spent += 2;
        }
    }

    /// Has the pointer do one thing, at any place or in the middle of one that the last frame has.
    fn point(&mut self, bytes: &mut Bytes<'_>, call: u8) {
        let button = matches!(call, 0x88..=0x8f).then(|| bytes.button());
        let at = if matches!(call, 0x84..=0x87 | 0x98..=0x9f) {
            self.one(bytes)
        } else {
            bytes.place(self.drawn.size).map(|side| side * self.drawn.scale)
        };
        self.hear(Event::Pointer(match (call, button) {
            (..=0x8b, Some(button)) => Pointer::Pressed(button, at, bytes.keys()),
            (_, Some(button)) => Pointer::Released(button, at),
            (..=0x87, None) => Pointer::Moved(at, bytes.keys()),
            (_, None) => {
                let keys = bytes.keys();
                let notches = [bytes.name(), bytes.name()].map(|by| f64::from(by) / 16.0);
                Pointer::Scrolled(notches, at, keys)
            }
        }));
    }

    /// Clicks at a place of a window as it opens, of which the last frame was.
    fn click(&mut self, at: [f64; 2]) {
        self.drawn
            .hear(Pointer::Pressed(Button::Primary, at, Modifiers::default()));
        self.drawn.hear(Pointer::Released(Button::Primary, at));
    }

    /// Ends whatever the user is doing.
    fn end(&mut self) {
        (self.drawn.size, self.drawn.scale) = (SIZE, 1.0);
        self.show();
        self.click(NOWHERE);
        self.show();
        self.check();
        assert!(self.begun.is_empty(), "{:?}", self.begun);
    }

    /// Takes back every step that there is, and does all of them again.
    fn go_back_and_forth(&mut self) {
        self.end();
        let last = self.view.seen().clone();
        let [done, undone] = self.view.steps();
        for n in 0..done {
            self.click(ARROWS[0]);
            assert_eq!(self.view.steps(), [done - n - 1, undone + n + 1]);
        }
        self.check();
        if let Some(before) = &self.before {
            assert!(
                is_same(before, self.view.seen()),
                "{before:?}, and now {:?}",
                self.view.seen()
            );
        }
        for _ in 0..done {
            self.click(ARROWS[1]);
        }
        self.check();
        assert_eq!(self.view.steps(), [done, undone]);
        if self.before.is_some() {
            assert!(
                is_same(&last, self.view.seen()),
                "{last:?}, and now {:?}",
                self.view.seen()
            );
        }
        self.show();
        self.spent += u32::try_from(done).unwrap_or(MOST);
    }

    /// Activates the plugin, or takes it down. The settings may ask for more than there is, or for what no engine can do.
    fn turn_on_or_off(&mut self) {
        self.is_active = if self.is_active {
            self.plugin.deactivate().expect("nobody else in it");
            false
        } else {
            match self.plugin.activate(48_000.0) {
                Ok(()) => true,
                Err(Error::Refused(_)) => false,
                Err(error) => panic!("{error}"),
            }
        };
        self.spent += 30;
    }

    /// Gives the plugin a message, in a block of so many samples where it is active.
    fn play(&mut self, messages: &[(u32, Message<'_>)], samples: usize) {
        if self.is_active {
            let mut channels = [(); 2].map(|()| vec![0.0; samples]);
            let [left, right] = &mut channels;
            self.plugin
                .process(&messages, &mut Unheard, &mut [left, right])
                .expect("an active plugin");
            self.spent += u32::try_from(samples / 16).unwrap_or(MOST);
        } else {
            self.plugin.flush(&messages).expect("nobody else in it");
        }
        self.before = None;
    }

    /// Has an instrument give a part another patch, by the dump of a voice.
    fn receive(&mut self, bytes: &mut Bytes<'_>) {
        let mut voice = Voice::init();
        voice.algorithm = Algorithm::new(1 + bytes.byte() % 32).expect("one of 32");
        for operator in &mut voice.operators {
            operator.output_level = voice::Value::new(f64::from(bytes.byte() % 100)).expect("a level");
        }
        let channel = Channel::new(bytes.byte() % 2).expect("a channel");
        let (dump, _) = syx::write_voice(&voice, channel, Export::default());
        let dump = Message::Sysex { group: 0, bytes: &dump };
        self.forgets(|own| own.play(&[(0, dump)], 16));
    }

    /// Has another patch come to a part, or to all of them, and the user end what has been begun before: the pointer goes
    /// away and lets go, and a key takes back what is open. That patch stays as it has come.
    fn forgets(&mut self, comes: impl FnOnce(&mut Self)) {
        let (at, none) = (NOWHERE.map(|side| side * self.drawn.scale), Modifiers::default());
        // What has been pressed is held once the pointer has moved, and else it is the next patch's.
        self.drawn.hear(Pointer::Moved(at.map(|side| 2.0 * side), none));
        self.show();
        self.check();
        let before = self.view.seen().clone();
        comes(self);
        self.check();
        self.show();
        let after = self.view.seen().clone();
        self.drawn.hear(Pointer::Moved(at, none));
        self.drawn.hear(Pointer::Released(Button::Primary, at));
        self.drawn.event(Event::Key(Key::Escape, none));
        self.show();
        self.check();
        let now = self.view.seen().parts.iter();
        for (part, (own, now)) in after.parts.iter().zip(now).enumerate() {
            let is_another = before.origin_of(part) != after.origin_of(part);
            let others = PartParameter::all(12).filter(|name| own.value(*name) != now.value(*name));
            let others: Vec<String> = others.map(PartParameter::name).collect();
            assert!(
                !is_another || own == now,
                "part {part} is not as it has come: {others:?}"
            );
        }
    }

    /// Has the audio thread come to what the user has just done before the main one does, where the plugin is active, and
    /// with something to tell of its own, by which no value moves: another bank of a channel's.
    fn render(&mut self) {
        if self.is_active {
            let bank = Message::Midi {
                group: 0,
                bytes: [0xbf, 0, u8::try_from(self.spent % 128).expect("below 128")],
            };
            let mut channels = [[0.0; 16]; 2];
            let [left, right] = &mut channels;
            self.plugin
                .process(&&[(0, bank)][..], &mut Unheard, &mut [left, right])
                .expect("an active plugin");
        }
    }

    /// The middle of one of the places that the last frame has, in the window's pixels.
    fn one(&self, bytes: &mut Bytes<'_>) -> [f64; 2] {
        let every: Vec<[f64; 4]> = self.drawn.editor.places().every().map(|(_, place)| place).collect();
        let own = every[usize::from(u16::from_le_bytes(bytes.array())) % every.len()];
        [0, 1].map(|n: usize| self.drawn.scale * 0.5f64.mul_add(own[n + 2], own[n]))
    }

    /// Presses such a place, and lets it go there, or at another one.
    fn drag(&mut self, bytes: &mut Bytes<'_>, is_click: bool) {
        let (keys, mut at) = (bytes.keys(), self.one(bytes));
        self.drawn.hear(Pointer::Pressed(Button::Primary, at, keys));
        if !is_click {
            at = self.one(bytes);
            self.drawn.hear(Pointer::Moved(at, keys));
            self.show();
        }
        self.drawn.hear(Pointer::Released(Button::Primary, at));
        self.show();
    }

    /// Loads the state that there is now with some numbers of its own; and by two bits of a byte with a part more, or only
    /// one again, and with operators of which a voice has none, or without them.
    fn load_another(&mut self, bytes: &mut Bytes<'_>, by: u8) {
        let saved = self.plugin.save().expect("a state");
        let (mut state, _) = state::read(saved.as_bytes(), 64).expect("a state");
        bytes.puts(&mut state);
        for (bit, name, counts) in [(1, "part.count", [1, 2, 3, 4]), (2, "graph.operators", [6, 9, 6, 12])] {
            let number = settings::number_of(name).expect("a setting");
            let now = state.settings().get(number);
            let place = counts.iter().position(|count| now == Some(Value::Integer(*count)));
            if by & bit != 0 {
                let next = counts[place.map_or(0, |place| (place + 1) % counts.len())];
                assert!(state.set_setting(number, Value::Integer(next)));
            }
        }
        // What is under way goes on with the next acts, or ends at once.
        if self.spent / 2 % 2 == 0 {
            self.behind(|own| own.load(&state));
        } else {
            self.forgets(|own| own.load(&state));
        }
    }

    /// Has a text come of the clipboard, or be about to be written by the input method, with a place in it: in the field of
    /// the patch's name, which is clicked before, or in whichever is open.
    fn write(&mut self, bytes: &mut Bytes<'_>) {
        let which = bytes.byte();
        if which >= 0x80 {
            self.click([300.0, 25.0].map(|side| side * self.drawn.scale));
        }
        let text: String = (0..which % 8).map(|_| bytes.sign()).collect();
        if which & 0x40 == 0 {
            let ends = [(); 2].map(|()| usize::from(bytes.byte() % 12));
            let at = (which & 0x20 == 0).then(|| ends[0].min(ends[1])..ends[0].max(ends[1]));
            self.drawn.editor.compose(Composition { text, at });
        } else {
            self.drawn.board = Some(text);
            self.drawn.paste();
        }
        self.show();
        let place = self.drawn.editor.writes_at();
        assert!(
            place.is_none_or(|place| place.iter().all(|side| side.is_finite())),
            "{place:?}"
        );
    }

    fn load(&mut self, state: &State) {
        self.plugin.load(state::write(state).as_bytes()).expect("a state");
        // The movements on the one before end with it.
        self.check();
        self.before = Some(self.view.seen().clone());
        self.spent += 4;
    }
}

impl Bytes<'_> {
    /// A place in a window of this size, or somewhat beyond it.
    fn place(&mut self, size: [f64; 2]) -> [f64; 2] {
        size.map(|side| side * (f64::from(self.byte()) - 8.0) / 240.0)
    }

    /// One not further from there than some hundred pixels.
    fn near(&mut self, place: [f64; 2]) -> [f64; 2] {
        place.map(|side| side + f64::from(self.name()))
    }

    /// The keys that a byte holds.
    fn keys(&mut self) -> Modifiers {
        let held = self.byte();
        Modifiers {
            shift: held & 7 == 1 || held & 7 == 4,
            control: held & 7 == 2 || held & 7 == 4,
            alt: held & 7 == 3,
        }
    }

    fn button(&mut self) -> Button {
        match self.byte() {
            0..=0xdf => Button::Primary,
            0xe0..=0xef => Button::Secondary,
            _ => Button::Middle,
        }
    }

    fn key(&mut self) -> Key {
        let every = [
            Key::Up,
            Key::Down,
            Key::Enter,
            Key::Escape,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::PageDown,
            Key::Left,
            Key::Right,
            Key::Backspace,
            Key::Delete,
            Key::Letter('a'),
            Key::Letter('z'),
            Key::Tab,
            Key::Letter('y'),
        ];
        let own = usize::from(self.byte());
        every.get(own % every.len()).copied().expect("one of them")
    }

    /// A sign, most often one of a number's or of a unit's.
    fn sign(&mut self) -> char {
        const SIGNS: &[u8] = b"0123456789.,-+eE kHzdBstcradmx%/";
        match self.byte() {
            own @ 0..=0xdf => char::from(SIGNS[usize::from(own) % SIGNS.len()]),
            _ => char::from_u32(u32::from(u16::from_le_bytes(self.array()))).unwrap_or('\u{fffd}'),
        }
    }

    /// A built-in theme with lengths of its own, which may be far longer than anything is.
    fn theme(&mut self) -> Theme {
        let every: Vec<&str> = Theme::names().collect();
        let which = usize::from(self.byte());
        let variant = [Variant::Dark, Variant::Light][which % 2];
        let mut theme = Theme::built_in(every[which / 2 % every.len()], variant).expect("a built-in theme");
        for length in theme.radius.iter_mut().chain(&mut theme.stroke) {
            let own = self.number(0.0, 60.0).abs();
            *length = if own <= f64::MAX { own } else { 0.0 };
        }
        theme
    }

    /// What the graph, the plots, the scope and the spectrum show, by numbers of any size, and what a user does it by.
    fn views(&mut self) -> Settings {
        let mut settings = Settings::default();
        for name in [
            "ui.eg_plot.hold",
            "ui.scope.periods",
            "ui.spectrum.periods",
            "ui.spectrum.harmonics",
            "ui.spectrum.floor_db",
        ] {
            let (least, most) = if name == "ui.spectrum.floor_db" {
                (-200.0, 0.0)
            } else {
                (0.0, 60.0)
            };
            // One that it does not have leaves it at its default.
            if let Some(number) = Number::from_f64(self.number(least, most)) {
                settings.set(name, &json::Value::Number(number));
            }
        }
        let which = usize::from(self.byte());
        let mut pick = |name: &str, place: usize| {
            let every = settings.few(name);
            settings.set(name, &json::Value::String(every[place % every.len()].to_owned()));
        };
        pick("ui.activity", which % 3);
        pick("ui.eg_plot.time", which / 3);
        pick("ui.keyboard_focus", which / 6);
        pick("ui.node_double_click", which / 12);
        settings.set("ui.inspector.docked", &json::Value::Bool(which / 24 % 2 == 0));
        settings.set("ui.algorithm_preview_sound", &json::Value::Bool(which / 48 % 2 == 1));
        if which >= 0xf0 {
            settings.set("ui.eg_plot.hold", &json::Value::String("sustain".to_owned()));
        }
        settings
    }

    /// A parameter of one of two parts, or one of none.
    fn moved(&mut self) -> Parameter {
        parameter_at(u16::from_le_bytes(self.array()) % 2_100).unwrap_or(Parameter::A4)
    }

    /// Draws a graph that a patch plays from then on, any of its first six operators' edges by a bit each, those of up to
    /// six more by a byte each, and where they are drawn, or that the editor is to find places for them.
    fn draw(&mut self, patch: &mut Patch) {
        let bits = u64::from_le_bytes(self.array());
        let operators = 6 + 2
            * (36..38)
                .map(|n| usize::from(bits >> n & 1 == 1) << (n - 36))
                .sum::<usize>();
        let pairs = (0..36).filter(|n| bits >> n & 1 == 1);
        let mut edges: Vec<Edge> = pairs
            .map(|n| Edge {
                from: n / 6,
                to: n % 6,
                kind: EdgeKind::Modulation,
            })
            .collect();
        let mut carriers: Vec<usize> = (0..6).filter(|n| bits >> (40 + n) & 1 == 1).collect();
        for from in 6..operators {
            let own = usize::from(self.byte());
            if own % 4 > 0 {
                let (to, kind) = (own / 4 % operators, EdgeKind::Modulation);
                edges.push(Edge { from, to, kind });
            }
            carriers.extend((own >= 0xc0).then_some(from));
        }
        let graph = loop {
            match Graph::new(operators, edges.iter().copied(), carriers.iter().copied()) {
                Ok(graph) => break graph,
                // A loop closes by a feedback.
                Err(Refusal::Loop(round)) => {
                    let own = edges.iter_mut().find(|edge| **edge == round[0]);
                    own.expect("an edge of the graph's").kind = EdgeKind::Feedback;
                }
                Err(refusal) => panic!("{refusal}"),
            }
        };
        assert!(patch.user_graph.draw(&graph));
        let places = (0..operators).map(|_| [(); 2].map(|()| f64::from(self.name()) / 16.0));
        let places: Vec<[f64; 2]> = places.collect();
        assert!(patch.user_graph.put(if bits >> 63 == 1 { &places } else { &[] }));
        patch.play_user_graph();
    }

    /// Puts numbers into a state, a parameter's each, which may lie beyond its scale; those that it does not take change
    /// nothing.
    fn puts(&mut self, state: &mut State) {
        for _ in 0..self.byte() % 8 {
            let parameter = self.moved();
            let (least, most) = parameter.range();
            let number = self.number(least, most);
            if let Parameter::Part(part, parameter) = parameter {
                if let Some(part) = state.parts_mut().get_mut(usize::from(part)) {
                    part.set_value(parameter, number);
                }
            } else if let Some(setting) = parameter.setting() {
                state.set_setting(setting, Value::Number(number));
            }
        }
    }

    /// A message of a host's or a player's.
    fn message(&mut self) -> Message<'static> {
        let channel = self.byte() % 2;
        match self.byte() % 8 {
            0 | 1 => {
                let parameter = self.moved();
                let (least, most) = parameter.range();
                Message::Set {
                    parameter,
                    value: self.number(least, most),
                }
            }
            2 | 3 => {
                let key = Pitch::new(self.byte() % 128).expect("a key");
                Message::NoteOn {
                    channel,
                    key,
                    velocity: 100.0,
                    id: None,
                    tuning: 0.0,
                }
            }
            4 => Message::Midi {
                group: 0,
                bytes: [0x80 | channel, self.byte() % 128, 64],
            },
            5 => Message::Midi {
                group: 0,
                bytes: [0xc0 | channel, self.byte() % 128, 0],
            },
            _ => Message::Midi {
                group: 0,
                bytes: [0xb0 | channel, self.byte() % 128, self.byte() % 128],
            },
        }
    }
}

/// Has each value of a state's parts anywhere on its scale, so that it can go up and down, by numbers that are always the same
/// for one seed.
fn scatter(state: &mut State, seed: u64) {
    let mut count = 0;
    let mut draw = || {
        count += 1;
        f64::from(u32::try_from(random::value(seed, count) >> 32).expect("32 bits")) / f64::from(u32::MAX)
    };
    for part in state.parts_mut() {
        for own in PartParameter::all(6) {
            let share = draw();
            let value = match own.kind() {
                Kind::Number(most) => share * most,
                Kind::Signed(most) => most * 2.0f64.mul_add(share, -1.0),
                Kind::Integer(least, most) => (share * f64::from(most - least)).round() + f64::from(least),
                Kind::Choice(names) => {
                    let last = u32::try_from(names.len()).expect("a few names") - 1;
                    (share * f64::from(last)).round()
                }
                // Each of the numbers from 1 on, and the one that has a name.
                Kind::Numbered(most, _) => 1.0 + (share * f64::from(most)).round(),
                Kind::Switch => share.round(),
                Kind::Count => (share * 20.0).round(),
            };
            // A patch without a supplement has none of its values.
            assert!(
                own.area() == Area::Supplement || part.set_value(own, value),
                "{}",
                own.name()
            );
        }
    }
}

/// Does to an editor what an input's bytes say, 0 after the last: four for the settings, some for the first values, and then
/// a byte for each act with what it needs after it. Whatever is done, the host hears whole movements, of values that the
/// parameters take; everybody sees the last ones; no frame has more than it can have; nothing is held any more once the
/// pointer has let go; and each step that is taken back and done again is one, by all of which the values come back to those
/// from before the first and from after the last, where nobody but the user has moved any.
pub fn drive(input: &[u8]) {
    room::within(Some(ROOM), || act_by(input));
}

/// The same in whatever memory there is.
fn act_by(input: &[u8]) {
    let mut bytes = Bytes(input);
    let mut state = bytes.state();
    let (graph, seed) = (bytes.byte(), bytes.byte());
    if seed > 0 {
        scatter(&mut state, u64::from(seed));
    }
    for part in state.parts_mut() {
        if graph < 0xc0 {
            part.patch.play(Algorithm::new(1 + graph % 32).expect("one of 32"));
        } else {
            bytes.draw(&mut part.patch);
        }
    }
    bytes.puts(&mut state);
    let mut own = Session::new(&state);
    own.show();
    while !bytes.0.is_empty() && own.spent < MOST {
        act(&mut own, &mut bytes);
        // Either of the two threads may be the first to hear of it.
        if own.spent % 2 == 0 {
            own.render();
        }
        own.check();
        own.spent += 1;
    }
    own.go_back_and_forth();
    TEXT.set(Some(own.drawn.text));
}

/// Does what the next bytes say.
fn act(own: &mut Session, bytes: &mut Bytes<'_>) {
    let (size, scale) = (own.drawn.size, own.drawn.scale);
    let pixels = |place: [f64; 2]| place.map(|side| side * scale);
    match bytes.byte() {
        0..=0x2f => {
            let (at, keys) = (bytes.place(size), bytes.keys());
            own.drawn.hear(Pointer::Pressed(Button::Primary, pixels(at), keys));
            own.drawn.hear(Pointer::Released(Button::Primary, pixels(at)));
            own.show();
        }
        call @ 0x30..=0x4f => own.drag(bytes, call % 4 == 0),
        call @ 0x50..=0x7f => {
            let (at, keys) = (bytes.place(size), bytes.keys());
            own.drawn.hear(Pointer::Pressed(Button::Primary, pixels(at), keys));
            let mut to = at;
            for _ in 0..=call & 3 {
                to = bytes.near(to);
                let keys = if call & 4 == 0 { keys } else { bytes.keys() };
                own.drawn.hear(Pointer::Moved(pixels(to), keys));
                own.show();
            }
            // Or it goes on with the next acts.
            if call >= 0x58 {
                own.drawn.hear(Pointer::Released(Button::Primary, pixels(to)));
                own.show();
            }
        }
        call @ 0x80..=0x9f => own.point(bytes, call),
        0xa0..=0xaf => {
            let (key, keys) = (bytes.key(), bytes.keys());
            own.hear(Event::Key(key, keys));
        }
        0xb0..=0xbf => {
            let sign = bytes.sign();
            own.hear(Event::Written(sign));
        }
        0xc0..=0xcb => {
            own.drawn.wait(Duration::from_millis(20 * u64::from(bytes.byte())));
            own.show();
        }
        0xcc => own.hear(Event::Pointer(Pointer::Left)),
        call @ 0xcd..=0xce => {
            own.hear(Event::Focused(call == 0xcd));
        }
        call @ 0xcf..=0xd3 => {
            own.resize([(); 3].map(|()| bytes.byte()), call < 0xd2);
        }
        0xd4..=0xd7 => {
            // Closed, with whatever is held and open, and opened again.
            own.drawn.editor = opened(&own.plugin, &own.woken);
            own.check();
            assert!(own.begun.is_empty(), "{:?}", own.begun);
            own.show();
        }
        0xd8..=0xe7 => {
            let messages = [(0, bytes.message()), (0, bytes.message())];
            own.behind(|own| own.play(&messages, 64));
        }
        0xe8..=0xeb => {
            let count = usize::from(bytes.byte()) * 8;
            let messages = [(0, bytes.message())];
            own.behind(|own| own.play(&messages, count));
        }
        call @ 0xec..=0xef => own.load_another(bytes, call),
        0xf0..=0xf3 => own.behind(Session::turn_on_or_off),
        0xf4..=0xf5 => own.go_back_and_forth(),
        0xf6..=0xf7 => own.receive(bytes),
        call @ 0xf8..=0xf9 => own.dress(&bytes.theme(), Language::ALL[usize::from(call - 0xf8)]),
        0xfc..=0xfd => {
            own.drawn.look.settings = bytes.views();
            own.show();
        }
        0xfe => {
            let (at, keys) = (bytes.place(size), bytes.keys());
            own.drawn.hear(Pointer::Pressed(Button::Secondary, pixels(at), keys));
            own.drawn.hear(Pointer::Released(Button::Secondary, pixels(at)));
        }
        0xfa..=0xfb => {
            // The screen of the settings opens, or goes.
            own.click(pixels([size[0] - 28.0, 25.0]));
            own.show();
        }
        0xff => own.write(bytes),
    }
}
