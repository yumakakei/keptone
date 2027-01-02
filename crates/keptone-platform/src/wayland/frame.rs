// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The frame of a window on a desktop that leaves it to the window (docs/DESIGN.md §8.1): a bar above it, by which its
//! user moves it, closes it and has the desktop's menu of it, and a rim about both, which is not to be seen, by which it
//! takes another size.
//!
//! Each is a surface of its own beside the window's, which so has the same pixels and the same places as where the
//! desktop draws the frame, whoever draws on it. What changes of them is shown with the window's next frame.

use super::client::{Client, Object, WP_VIEWPORT, Word};
use super::{end, still};
use std::ffi::c_void;

/// The bar's height, in the compositor's units.
pub const BAR: i32 = 30;

/// How far the rim reaches beyond the window and its bar.
const RIM: i32 = 8;

/// How far from a corner the rim takes both edges along.
const CORNER: f64 = 24.0;

/// What it is made with.
#[derive(Clone, Copy, Debug)]
pub struct Makes {
    /// What has surfaces, what makes one a part of another, what gives it a size apart from its pixels', and what has
    /// pictures in memory.
    pub surfaces: Object,
    pub parts: Object,
    pub sizes: Object,
    pub shm: Object,
}

/// One of the two.
#[derive(Debug)]
struct Side {
    surface: Object,
    part: Object,
    size: Object,
    picture: Option<Object>,
}

impl Side {
    fn new(client: &Client, makes: &Makes, window: Object) -> Option<Self> {
        let core = client.core;
        let surface = client.make(makes.surfaces, c"create_surface", core.surface, &[Word::New])?;
        let words = [Word::New, Word::Object(Some(surface)), Word::Object(Some(window))];
        let part = client.make(makes.parts, c"get_subsurface", core.subsurface, &words)?;
        let size = client.make(makes.sizes, c"get_viewport", &WP_VIEWPORT, &words[..2])?;
        Some(Self {
            surface,
            part,
            size,
            picture: None,
        })
    }

    /// Lies at a place about the window's upper left corner with a size, and has the picture that it has been given.
    fn place(&self, client: &Client, [left, top, wide, high]: [i32; 4]) {
        client.ask(self.part, c"set_position", &[left, top].map(Word::Int));
        client.ask(self.size, c"set_destination", &[wide, high].map(Word::Int));
        client.ask(self.surface, c"commit", &[]);
    }

    /// Takes another picture, which it has with its next place. Its pixels are of one of the formats that every
    /// compositor has.
    fn show(&mut self, client: &Client, makes: &Makes, format: u32, size: [u32; 2], picture: &[u32]) {
        let Some(next) = still(client, makes.shm, format, size, picture) else {
            return;
        };
        let words = [Word::Object(Some(next)), Word::Int(0), Word::Int(0)];
        client.ask(self.surface, c"attach", &words);
        let [wide, high] = size.map(|side| i32::try_from(side).unwrap_or(i32::MAX));
        client.ask(self.surface, c"damage_buffer", &[0, 0, wide, high].map(Word::Int));
        // Nothing is written to it any more, so that it may go while it is still to be seen.
        if let Some(before) = self.picture.replace(next) {
            end(client, before);
        }
    }

    fn end(&mut self, client: &Client) {
        for object in [self.size, self.part, self.surface]
            .into_iter()
            .chain(self.picture.take())
        {
            end(client, object);
        }
    }
}

/// The frame.
#[derive(Debug)]
pub struct Frame {
    bar: Side,
    rim: Side,
    makes: Makes,
    /// The bar's pixels across and down as it was drawn last.
    drawn: Option<[u32; 2]>,
    /// Where the pointer is, if it is over either.
    over: Option<Over>,
    /// Whether a button has gone down on what closes the window.
    closes: bool,
}

/// Where the pointer is.
#[derive(Clone, Copy, Debug)]
struct Over {
    is_bar: bool,
    at: [f64; 2],
}

/// What a button does to the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Move,
    /// By the edges that go along, as the protocol numbers them.
    Resize(u32),
    /// The desktop's menu of the window, at a place about the window's upper left corner.
    Menu([i32; 2]),
    Close,
}

/// The edges as the protocol numbers them, which are added up at a corner.
const TOP: u32 = 1;
const BOTTOM: u32 = 2;
const LEFT: u32 = 4;
const RIGHT: u32 = 8;

impl Frame {
    /// One of a window, which shows with that one's next frame.
    pub fn new(client: &Client, makes: Makes, window: Object) -> Option<Self> {
        const WITH_WHAT_LIES_BELOW: u32 = 0;
        let (bar, mut rim) = (Side::new(client, &makes, window)?, Side::new(client, &makes, window)?);
        client.ask(rim.part, c"place_below", &[Word::Object(Some(window))]);
        // One pixel that shows whatever lies below, as large as the rim.
        rim.show(client, &makes, WITH_WHAT_LIES_BELOW, [1; 2], &[0]);
        Some(Self {
            bar,
            rim,
            makes,
            drawn: None,
            over: None,
            closes: false,
        })
    }

    /// Lies about a window of so many units.
    pub fn place(&self, client: &Client, [wide, high]: [i32; 2]) {
        self.bar.place(client, [0, -BAR, wide, BAR]);
        let sides = [wide, high + BAR].map(|side| side + 2 * RIM);
        self.rim.place(client, [-RIM, -BAR - RIM, sides[0], sides[1]]);
    }

    /// The bar's pixels as it was drawn last.
    pub const fn drawn(&self) -> Option<[u32; 2]> {
        self.drawn
    }

    /// Takes the bar's picture, which the bar has with its next place.
    pub fn draw(&mut self, client: &Client, size: [u32; 2], picture: &[u32]) {
        const OPAQUE: u32 = 1;
        self.bar.show(client, &self.makes, OPAQUE, size, picture);
        self.drawn = Some(size);
    }

    /// Hears that the pointer has come over a surface, and says whether that is one of its own.
    pub fn enter(&mut self, surface: *mut c_void, at: [f64; 2]) -> bool {
        let is_bar = self.bar.surface.is(surface);
        let is_own = is_bar || self.rim.surface.is(surface);
        self.over = is_own.then_some(Over { is_bar, at });
        is_own
    }

    /// Hears that the pointer has moved, and says whether that is over it.
    pub fn go(&mut self, at: [f64; 2]) -> bool {
        self.over.as_mut().map(|over| over.at = at).is_some()
    }

    /// Hears that the pointer has left what it was over.
    pub const fn leave(&mut self) {
        (self.over, self.closes) = (None, false);
    }

    /// The edges of a window of so many units that the pointer would take along, none over the bar.
    fn edges(&self, [wide, high]: [i32; 2]) -> u32 {
        let Some(Over { is_bar: false, at }) = self.over else {
            return 0;
        };
        let ends = [wide, high + BAR].map(|side| f64::from(side + 2 * RIM) - CORNER);
        let either = |at: f64, end: f64, [first, last]: [u32; 2]| {
            if at < CORNER {
                first
            } else if at >= end {
                last
            } else {
                0
            }
        };
        either(at[0], ends[0], [LEFT, RIGHT]) | either(at[1], ends[1], [TOP, BOTTOM])
    }

    /// The number of the pointer's picture where it is, as the protocol of those has it.
    pub fn picture(&self, window: [i32; 2]) -> u32 {
        match self.edges(window) {
            TOP => 19,
            BOTTOM => 22,
            LEFT => 25,
            RIGHT => 18,
            edges if edges == TOP | LEFT => 21,
            edges if edges == TOP | RIGHT => 20,
            edges if edges == BOTTOM | LEFT => 24,
            edges if edges == BOTTOM | RIGHT => 23,
            // An arrow.
            _ => 1,
        }
    }

    /// Whether the pointer is over what closes the window, the last square of the bar.
    fn is_over_the_close(&self, wide: i32) -> bool {
        let is_there = |over: &Over| over.is_bar && over.at[0] >= f64::from(wide - BAR);
        self.over.as_ref().is_some_and(is_there)
    }

    /// Hears a button, by its number and whether it goes down, over a window of so many units.
    pub fn press(&mut self, button: u32, is_down: bool, window: [i32; 2]) -> Option<Act> {
        const PRIMARY: u32 = 0x110;
        const SECONDARY: u32 = 0x111;
        let (over, on_the_close) = (self.over?, self.is_over_the_close(window[0]));
        match (button, is_down) {
            (PRIMARY, true) if on_the_close => {
                self.closes = true;
                None
            }
            (PRIMARY, true) if over.is_bar => Some(Act::Move),
            (PRIMARY, true) => Some(Act::Resize(self.edges(window))).filter(|act| *act != Act::Resize(0)),
            // It closes as the button comes up where it went down.
            (PRIMARY, false) => (std::mem::take(&mut self.closes) && on_the_close).then_some(Act::Close),
            (SECONDARY, true) if over.is_bar => {
                let [x, y] = over.at.map(super::units);
                Some(Act::Menu([x, y - BAR]))
            }
            _ => None,
        }
    }

    /// Lets go of everything.
    pub fn end(&mut self, client: &Client) {
        self.bar.end(client);
        self.rim.end(client);
    }
}
