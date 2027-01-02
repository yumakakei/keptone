// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! An editor of the tests' own, drawn into nothing but its shapes, and what a user does to it.
#![allow(dead_code, reason = "each program of the tests uses some of it")]

use keptone_engine::engine::Played;
use keptone_engine::level;
use keptone_host::edits::Edit;
use keptone_host::io::{Message, Output};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::{MinMax, room};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings::Settings;
use keptone_model::state::{self, State};
use keptone_model::syx::{self, Channel, Export};
use keptone_model::voice::{Algorithm, Name, Voice};
use keptone_platform::{Button, Composition, Event, Key, Modifiers, Pointer, Takes};
use keptone_render::colour::Colour;
use keptone_render::cpu::Canvas;
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene, Shape};
use keptone_ui::course::Course;
use keptone_ui::fields::Fields;
use keptone_ui::grid::Grid;
use keptone_ui::meaning::Terms;
use keptone_ui::overview::Overview;
use keptone_ui::paint::Paint;
use keptone_ui::places::Places;
use keptone_ui::store::{Desktop, Look, Store};
use keptone_ui::text::{Hinting, Text};
use keptone_ui::theme::Theme;
use keptone_ui::thread::{Clip, Content, Frame, Menu, Next};
use keptone_ui::words::Language;
use std::time::{Duration, Instant};

/// Operator 3 in the graph of algorithm 18, in a window as it opens, operator 1 below that, and the canvas beside them.
pub const OPERATOR: [f64; 2] = [430.0, 282.0];
pub const LOWER: [f64; 2] = [430.0, 375.0];
pub const CANVAS: [f64; 2] = [20.0, 430.0];

/// A host that hears nothing of what the plugin says.
pub struct Unheard;

impl Output for Unheard {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

/// The state of a patch with a name and an algorithm.
pub fn state_of(name: &str, algorithm: u8) -> String {
    let (mut state, mut patch) = (State::new(), Patch::init());
    patch.voice.name = Name::new(name.into());
    match Algorithm::new(algorithm) {
        Some(algorithm) => patch.voice.algorithm = algorithm,
        None => patch.play_user_graph(),
    }
    assert!(state.set_patch(0, patch));
    state::write(&state)
}

/// Gives the first part of a plugin that is active another voice: with a state of its own, or by a dump, as an instrument
/// sends it.
pub fn bring(plugin: &Plugin, voice: &Voice, is_state: bool) {
    if is_state {
        let (mut state, mut patch) = (State::new(), Patch::init());
        patch.voice.clone_from(voice);
        assert!(state.set_patch(0, patch));
        plugin.load(state::write(&state).as_bytes()).unwrap();
        return;
    }
    let bytes = syx::write_voice(voice, Channel::new(0).unwrap(), Export::default()).0;
    let message = Message::Sysex {
        group: 0,
        bytes: &bytes,
    };
    let mut channels = [[0.0; 64]; 2];
    let mut channels = channels.each_mut().map(|own| &mut own[..]);
    let block = [(0, message)];
    plugin.process(&&block[..], &mut Unheard, &mut channels).unwrap();
    plugin.attend();
}

/// An editor, and what it is drawn by.
pub struct Drawn {
    pub editor: Overview,
    pub look: Look,
    pub text: Text,
    pub size: [f64; 2],
    pub scale: f64,
    /// By what it is said to be drawn.
    pub by: &'static str,
    /// How many times its user has asked for the theme as a file.
    pub exports: usize,
    /// The values of which its user has asked for the host's menu, and where.
    pub menus: Vec<Menu>,
    /// The text on the clipboard, which comes at once where it is asked for.
    pub board: Option<String>,
    /// Whether each frame is held against one that is laid out anew.
    pub is_checked: bool,
    desktop: Desktop,
    begin: Instant,
    /// How long after that the pointer and the keyboard do what they do.
    clock: Duration,
}

impl Drawn {
    pub fn new(plugin: &Plugin, size: [f64; 2], scale: f64) -> Self {
        Self::with(plugin, Text::new(Hinting::None, Stripes::None), size, scale)
    }

    /// One that is drawn with letters that there are already.
    pub fn with(plugin: &Plugin, text: Text, size: [f64; 2], scale: f64) -> Self {
        Self {
            editor: Overview::new(plugin.view().unwrap()),
            look: Look::default(),
            text,
            size,
            scale,
            by: "a graphics processor of the tests' own",
            exports: 0,
            menus: Vec::new(),
            board: None,
            is_checked: true,
            desktop: Desktop::default(),
            begin: Instant::now(),
            clock: Duration::ZERO,
        }
    }

    /// Has it drawn by another theme.
    pub fn dress(&mut self, theme: &Theme) {
        self.look.theme = theme.clone();
    }

    /// Has it speak a language, as the system's.
    pub fn speak(&mut self, language: Language) {
        (self.look.language, self.desktop.language) = (language, language);
    }

    /// Does nothing for a while.
    pub fn wait(&mut self, wait: Duration) {
        self.clock += wait;
    }

    /// Does nothing for so long that what a wheel or a key has moved is over, which the next frame finds.
    pub fn rest(&mut self) {
        self.wait(Duration::from_secs(1));
        self.frame();
    }

    /// The time at which it is, and so long after that.
    pub fn after(&self, wait: Duration) -> Instant {
        self.begin + self.clock + wait
    }

    /// Hears an event, and says whether there may be another thing to see. What a user sets there holds at once.
    pub fn event(&mut self, event: Event) -> bool {
        // Whatever memory its plugin may take, the editor has what there is.
        let is_other = room::within(None, || self.editor.hear(event, self.begin + self.clock));
        if let Some(settings) = self.editor.wishes(&self.look.settings) {
            self.look = Store::default().look(settings, Vec::new(), self.desktop);
        }
        self.exports += usize::from(self.editor.exports());
        self.menus.extend(self.editor.menu());
        match self.editor.clip() {
            Some(Clip::Copy(text)) => self.board = Some(text),
            Some(Clip::Paste) => return self.paste() || is_other,
            None => {}
        }
        is_other
    }

    /// A frame at the time at which the pointer and the keyboard are, or the next one where something else lies below the
    /// pointer since.
    pub fn settled(&mut self) -> (Vec<Shape>, Next) {
        let at = u64::try_from(self.clock.as_millis()).unwrap();
        let mut own = self.show_once(at);
        for _ in 0..3 {
            if own.1 == Next::Frame {
                own = self.show_once(at);
            }
        }
        own
    }

    /// The same, held to what it says: where nothing is to be seen otherwise, the picture is the one that there was.
    pub fn event_as_said(&mut self, event: Event) -> bool {
        let (at, before) = (u64::try_from(self.clock.as_millis()).unwrap(), self.settled());
        let said = format!("{event:?}");
        let is_other = self.event(event);
        if !is_other {
            let after = self.show_once(at).0;
            let other = after.iter().zip(&before.0).find(|(one, other)| one != other);
            assert!(
                after == before.0,
                "another picture by {said}, which has asked for none: {other:?}"
            );
        }
        is_other
    }

    /// Has the clipboard's text come, if there is any, as it does where it is asked for, and says the same.
    pub fn paste(&mut self) -> bool {
        let (text, now) = (self.board.clone(), self.begin + self.clock);
        text.is_some_and(|text| self.editor.paste(&text, now))
    }

    /// Has the system's input method be about to write something, with its cursor or what it has the user choose for, and
    /// says whether anybody writes there.
    pub fn compose(&mut self, text: &str, at: Option<[usize; 2]>) -> bool {
        let is_heard = self.editor.compose(Composition {
            text: text.to_owned(),
            at: at.map(|[from, to]| from..to),
        });
        self.show(0);
        is_heard
    }

    /// Whether it would have the keyboard.
    pub fn takes_keys(&self) -> bool {
        self.editor.takes_keys() != Takes::None
    }

    /// Has the pointer do something, by the window's pixels, and draws what comes of it; whether that was to be drawn.
    pub fn point(&mut self, pointer: Pointer) -> bool {
        let is_other = self.event(Event::Pointer(pointer));
        self.show(0);
        is_other
    }

    /// The same without a frame after it.
    pub fn hear(&mut self, pointer: Pointer) {
        self.event(Event::Pointer(pointer));
    }

    /// Presses the first button at a logical place with these keys held, a second after what was done before.
    pub fn press(&mut self, at: [f64; 2], keys: Modifiers) {
        self.press_after(Duration::from_secs(1), at, keys);
    }

    /// The same so long after that.
    pub fn press_after(&mut self, wait: Duration, at: [f64; 2], keys: Modifiers) {
        self.clock += wait;
        self.point(Pointer::Pressed(
            Button::Primary,
            at.map(|side| side * self.scale),
            keys,
        ));
    }

    /// Lets it go there.
    pub fn release(&mut self, at: [f64; 2]) {
        self.point(Pointer::Released(Button::Primary, at.map(|side| side * self.scale)));
    }

    /// Does both.
    pub fn click(&mut self, at: [f64; 2]) {
        self.press(at, Modifiers::default());
        self.release(at);
    }

    /// Moves the pointer there.
    pub fn go(&mut self, at: [f64; 2]) {
        self.point(Pointer::Moved(at.map(|side| side * self.scale), Modifiers::default()));
    }

    /// Writes a text, sign by sign.
    pub fn write(&mut self, text: &str) {
        for sign in text.chars() {
            self.event(Event::Written(sign));
        }
        self.show(0);
    }

    /// Presses a key with these held.
    pub fn key(&mut self, key: Key, keys: Modifiers) {
        self.event(Event::Key(key, keys));
        self.show(0);
    }

    /// Turns a wheel there by so many notches up.
    pub fn turn(&mut self, at: [f64; 2], up: f64) {
        let at = at.map(|side| side * self.scale);
        self.point(Pointer::Scrolled([0.0, -up], at, Modifiers::default()));
    }

    /// The shapes of a frame at the time at which the pointer and the keyboard are, and when it is to be asked again.
    pub fn frame(&mut self) -> (Vec<Shape>, Next) {
        self.show(u64::try_from(self.clock.as_millis()).unwrap())
    }

    /// The shapes of a frame so many milliseconds after the first, and when it is to be asked again. The next one, for which
    /// the editor has kept what it can, is as one that it draws from the ground up.
    pub fn show(&mut self, at: u64) -> (Vec<Shape>, Next) {
        let shown = self.show_once(at);
        if !self.is_checked {
            return shown;
        }
        let kept = self.show_once(at).0;
        // An event by which nothing is another thing: a frame says its scale by itself.
        let now = self.begin + Duration::from_millis(at);
        self.editor.hear(Event::Rescaled(self.scale), now);
        assert!(self.show_once(at).0 == kept, "what is kept is not what there is by now");
        shown
    }

    /// The same without the others.
    pub fn show_once(&mut self, at: u64) -> (Vec<Shape>, Next) {
        let size = self.size.map(|side| pixels(side * self.scale));
        let sides = size.map(|side| i32::try_from(side).unwrap());
        let mut frame = Frame {
            scene: Scene::new(Rect::new(0, 0, sides[0], sides[1])),
            text: &mut self.text,
            size,
            scale: self.scale,
            now: self.begin + Duration::from_millis(at),
            drawn_by: self.by,
            look: &self.look,
        };
        let next = room::within(None, || self.editor.show(&mut frame));
        (frame.scene.shapes().to_vec(), next)
    }
}

/// The nearest whole number of pixels.
pub fn pixels(side: f64) -> u32 {
    let whole = format!("{:.0}", side.round());
    whole.parse().unwrap()
}

/// The pixels of a frame, how many there are in a row, and the scale by which it was drawn.
pub struct Picture(Vec<u32>, usize, f64);

impl Picture {
    /// All of them, a row after another.
    pub fn every(&self) -> &[u32] {
        &self.0
    }

    /// The one at a logical place.
    pub fn at(&self, at: [f64; 2]) -> u32 {
        let [x, y] = at.map(|side| usize::try_from(pixels((side * self.2).floor())).unwrap());
        self.0[self.1 * y + x]
    }
}

/// The level of an operator at a key, over the highest that there is, by the engine's own laws.
pub fn level_at(part: &Part, operator: usize, key: f64) -> f64 {
    /// The decibels of a step of it.
    const STEP: f64 = 20.0 * core::f64::consts::LOG10_2 / 256.0;
    let own = &part.patch.voice.operators[operator];
    let side = |curve, depth| level::Side { curve, depth };
    let left = side(own.left_curve, own.left_depth.get());
    let right = side(own.right_curve, own.right_depth.get());
    let scaling = level::keyboard_scaling(level::distance(key, own.break_point.get()), left, right);
    let none = level::Scaling {
        value: 0.0,
        on_scale: 0.0,
    };
    let highest = level::offset(99.0, none, 0.0, 127.0).unwrap();
    let there = level::offset(own.output_level.get(), scaling, 0.0, 127.0);
    there.map_or(f64::NEG_INFINITY, |there| STEP * (there - highest))
}

/// Something of a part by itself at a scale.
pub struct Alone {
    pub text: Text,
    pub shapes: Vec<Shape>,
    scale: f64,
}

impl Alone {
    pub fn new(part: &Part, scale: f64, draw: impl FnOnce(&mut Fields<'_, '_>)) -> Self {
        let mut text = Text::new(Hinting::None, Stripes::None);
        let shapes = shapes_of(&mut text, &Theme::membrane(), part, scale, draw);
        Self { text, shapes, scale }
    }

    /// Its picture, of so many logical pixels from the window's corner on.
    pub fn picture(&self, size: [f64; 2]) -> Picture {
        rastered(&self.shapes, &self.text, size, self.scale)
    }
}

/// The shapes by which something of a part is drawn.
fn shapes_of(
    text: &mut Text,
    theme: &Theme,
    part: &Part,
    scale: f64,
    draw: impl FnOnce(&mut Fields<'_, '_>),
) -> Vec<Shape> {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let (mut scene, mut places) = (
        Scene::new(Rect::new(-100_000, -100_000, 100_000, 100_000)),
        Places::default(),
    );
    let mut paint = Paint {
        scene: &mut scene,
        text,
        theme,
        grid: Grid(scale),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    draw(&mut Fields {
        paint: &mut paint,
        places: &mut places,
        view: [0.0, 0.0, 1e4, 1e4],
        number: 0,
        part,
        selected: &[],
        terms: Some(&terms),
        open: None,
        pull: None,
    });
    scene.shapes().to_vec()
}

/// The picture of shapes in a window.
fn rastered(shapes: &[Shape], text: &Text, size: [f64; 2], scale: f64) -> Picture {
    let [wide, high] = size.map(|side| pixels((side * scale).round()));
    let [right, bottom] = [wide, high].map(|side| i32::try_from(side).unwrap());
    let [wide, high] = [wide, high].map(|side| usize::try_from(side).unwrap());
    let mut canvas = Canvas::new(wide, high);
    canvas.draw(shapes, text.masks().words(), Rect::new(0, 0, right, bottom));
    Picture(canvas.pixels().to_vec(), wide, scale)
}

/// The codes in a picture of some of the colours by which an editor is drawn first.
pub fn codes<const N: usize>(of: impl Fn(&Theme) -> [Colour; N]) -> [u32; N] {
    codes_of(&Theme::membrane(), of)
}

/// Those of a theme's.
pub fn codes_of<const N: usize>(theme: &Theme, of: impl Fn(&Theme) -> [Colour; N]) -> [u32; N] {
    of(theme).map(|colour| {
        let [red, green, blue, _] = colour.srgb();
        u32::from_be_bytes([0xff, red, green, blue])
    })
}

/// Whether a pixel has a colour, or nearly so at an edge.
pub fn is_like(pixel: u32, colour: u32) -> bool {
    let parts = |colour: u32| colour.to_be_bytes();
    let apart = parts(pixel).into_iter().zip(parts(colour));
    apart.map(|(one, other)| one.abs_diff(other)).max() < Some(48)
}

impl Drawn {
    /// The picture of a frame.
    pub fn picture(&mut self) -> Picture {
        let shapes = self.show(0).0;
        rastered(&shapes, &self.text, self.size, self.scale)
    }

    /// The shapes by which something is drawn.
    pub fn shapes_of(&mut self, draw: impl FnOnce(&mut Paint<'_>)) -> Vec<Shape> {
        shapes_of(
            &mut self.text,
            &self.look.theme,
            &Part::initial(true),
            self.scale,
            |fields| {
                draw(fields.paint);
            },
        )
    }

    /// Whether a frame has all those by which something of a part is drawn.
    pub fn has_of(&mut self, part: &Part, draw: impl FnOnce(&mut Fields<'_, '_>)) -> bool {
        let shapes = self.show(0).0;
        let own = shapes_of(&mut self.text, &self.look.theme, part, self.scale, draw);
        !own.is_empty() && own.iter().all(|shape| shapes.contains(shape))
    }

    /// Whether a frame has all of them.
    pub fn has(&mut self, draw: impl FnOnce(&mut Paint<'_>)) -> bool {
        let (shapes, own) = (self.show(0).0, self.shapes_of(draw));
        !own.is_empty() && own.iter().all(|shape| shapes.contains(shape))
    }

    /// Whether there is a point of a plot, of a colour of its own unless the pointer has chosen it.
    pub fn has_point(&mut self, at: [f64; 2], is_chosen: bool, own: Colour) -> bool {
        self.has(|paint| {
            let (radius, colour) = if is_chosen { (5.0, paint.theme.text) } else { (3.5, own) };
            paint.disc(at, radius, colour);
        })
    }
}

/// What the user has moved since this was asked last.
pub fn told(plugin: &Plugin) -> Vec<Edit> {
    plugin.attend().map_or_else(Vec::new, |attended| attended.edits)
}

/// The parameters that were moved, each of them in one movement.
pub fn moved(plugin: &Plugin) -> Vec<Parameter> {
    let edits = told(plugin);
    let mut moved = Vec::new();
    for edit in &edits {
        let own = edit.parameter();
        let of_its_own = edits.iter().filter(|edit| edit.parameter() == own);
        let kinds: Vec<u8> = of_its_own
            .map(|edit| match edit {
                Edit::Begin(_) => 0,
                Edit::Value(..) => 1,
                Edit::End(_) => 2,
            })
            .collect();
        let is_one = kinds[0] == 0 && kinds.last() == Some(&2) && kinds.is_sorted();
        assert!(is_one, "{edits:?}");
        if !moved.contains(&own) {
            moved.push(own);
        }
    }
    moved
}

/// What a plugin has, as the plots take it.
pub fn part(plugin: &Plugin) -> Part {
    let mut view = plugin.view().unwrap();
    view.look();
    view.seen().parts[0].clone()
}

/// The envelope of a part, held and let go after a second.
pub fn courses(part: &Part, is_pitch: bool, key: f64) -> [Course; 2] {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let voice = &part.patch.voice;
    let held = if is_pitch {
        Course::of_pitch(&voice.pitch_envelope)
    } else {
        Course::of_operator(&voice.operators[2], key, &terms)
    };
    let released = held.released(1.0);
    [held, released]
}

/// Where its points lie in time and level: the first two where their segments end, and the last two where the envelope comes
/// to their levels, or to the lower edge.
pub fn points(part: &Part, is_pitch: bool) -> [[f64; 2]; 4] {
    let [held, released] = courses(part, is_pitch, 69.0);
    [0, 1, 2, 3].map(|point: u8| {
        let course = if point < 3 { &held } else { &released };
        if point < 2 {
            course.end(point).unwrap()
        } else {
            let level = course.target(point);
            [course.arrival(point, level.at_least(-96.0)).unwrap(), level]
        }
    })
}

/// The last second of a plot with these points.
pub fn end_of(points: &[[f64; 2]]) -> f64 {
    round_from(points.iter().fold(1.0f64, |last, [time, _]| last.at_least(*time)))
}

/// The round number of seconds from one on.
pub fn round_from(last: f64) -> f64 {
    let round = [0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1e3, 2e3, 5e3];
    round.into_iter().find(|end| *end >= last).unwrap()
}
