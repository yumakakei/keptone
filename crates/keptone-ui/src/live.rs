// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What of a frame moves while something sounds (docs/DESIGN.md §8.4). All the rest is drawn once, with the places at which
//! this goes in, and kept for as long as nothing else happens. What draws the rest is given nothing of what sounds, so that
//! none of it can go by that.

use crate::alive::Alive;
use crate::axes::Axes;
use crate::canvas::Says;
use crate::grid::Grid;
use crate::meaning::Terms;
use crate::paint::Paint;
use crate::plot::Whose;
use crate::scope::Scope;
use crate::spectrum::Spectrum;
use crate::text::Face;
use crate::{overview, plot};
use keptone_model::part::Part;
use keptone_render::colour::Colour;
use keptone_render::scene::{Rect, Scene};

/// One of these, with everything else that it goes by.
#[derive(Debug, Clone)]
pub(crate) enum Live {
    /// How loud an operator is, along a bar.
    Meter {
        bar: [f64; 4],
        operator: usize,
        hue: Colour,
    },
    /// Where the newest note is in the plot of an envelope, whose key is let go after so many seconds.
    Point { whose: Whose, axes: Axes, until: f64 },
    /// What a feedback comes to.
    Loop(Says),
    /// How many voices sound of how many there are, up to a place from the left.
    Voices { every: u64, place: [f64; 3] },
    /// The scope and the spectrum in a place, with what is said of that where the pointer is, up to another one.
    Output {
        place: [f64; 4],
        words: [f64; 3],
        pointer: Option<f64>,
    },
}

/// What sounds, and the part by whose values some of it is told.
#[derive(Debug, Clone, Copy)]
pub struct Sounds<'a> {
    /// The part.
    pub part: &'a Part,
    /// What the numbers beside its values take.
    pub terms: Option<&'a Terms>,
    /// What its newest note does.
    pub alive: Option<&'a Alive>,
    /// How many voices sound, of every part's.
    pub voices: usize,
    /// The output's wave, and what that is made of.
    pub scope: &'a Scope,
    /// The other one.
    pub spectrum: &'a Spectrum,
}

/// Where one of them goes in.
#[derive(Debug, Clone)]
pub struct Mark {
    /// Above how many shapes, within what and by which pixels.
    at: usize,
    clip: Rect,
    grid: Grid,
    live: Live,
}

impl Mark {
    /// Where something goes into what has been drawn so far.
    pub(crate) const fn new(scene: &Scene, grid: Grid, live: Live) -> Self {
        Self {
            at: scene.shapes().len(),
            clip: scene.clip(),
            grid,
            live,
        }
    }
}

/// A frame without them.
#[derive(Debug, Default)]
pub struct Kept {
    /// All the shapes that stay.
    pub scene: Scene,
    /// Where the others go in, from the lowest to the uppermost.
    pub lives: Vec<Mark>,
}

impl Kept {
    /// One of which nothing has been drawn yet, and of which nothing lies beyond a rectangle.
    #[must_use]
    pub const fn new(clip: Rect) -> Self {
        Self {
            scene: Scene::new(clip),
            lives: Vec::new(),
        }
    }

    /// The same by the memory that this one had.
    #[must_use]
    pub fn emptied(mut self, clip: Rect) -> Self {
        self.lives.clear();
        Self {
            scene: self.scene.emptied(clip),
            ..self
        }
    }

    /// Draws all of it, with what sounds.
    pub fn draw(&self, paint: &mut Paint<'_>, sounds: &Sounds<'_>) {
        let mut before = 0;
        for mark in &self.lives {
            paint.scene.join(&self.scene.shapes()[before..mark.at]);
            before = mark.at;
            paint
                .on(mark.grid)
                .within_pixels(mark.clip, |paint| mark.live.draw(paint, sounds));
        }
        paint.scene.join(&self.scene.shapes()[before..]);
    }
}

impl Live {
    fn draw(&self, paint: &mut Paint<'_>, sounds: &Sounds<'_>) {
        match self {
            Self::Meter { bar, operator, hue } => {
                if let Some(alive) = sounds.alive {
                    paint.meter(*bar, alive.share(*operator), *hue);
                }
            }
            Self::Point { whose, axes, until } => {
                if let Some(alive) = sounds.alive {
                    plot::point(paint, (*whose, axes), alive, *until);
                }
            }
            Self::Loop(says) => {
                if let Some(terms) = sounds.terms {
                    says.draw(paint, (sounds.part, terms), sounds.alive);
                }
            }
            Self::Voices { every, place } => {
                let words = format!("{} / {every}", sounds.voices);
                paint.cut_before(paint.style(Face::Mono, 12.0), *place, &words);
            }
            Self::Output { place, words, pointer } => {
                overview::output(paint, *place, (*words, *pointer), (sounds.scope, sounds.spectrum));
            }
        }
    }
}
