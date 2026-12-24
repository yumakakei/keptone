// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How an operator's offset moves over a sample with the key of its level's
//! scaling, under `scaling.key = pitch` (docs/MATH.md §2.6, §3.2, §10.10): the
//! sample split where that key jumps or bends and where it crosses a corner of
//! the offset's law, into stretches on each of which the offset goes by one
//! grade of the law. Where the grade changes from one to the next the offset's
//! slope jumps, a discontinuity of the voice's output that the engine
//! band-limits, and within one it is smooth, which the search of the crossings
//! of the end level takes ([`crate::eg::envelope::Cut`]).

use keptone_math::MinMax;

use crate::binary64::finite;
use crate::eg::progress::{Key, split};
use crate::level::{Grade, OffsetLaw};
use crate::pieces::{Budget, KeyPiece};
use crate::time::Instant;

/// A stretch of a sample on which an operator's scaling key goes by one piece of
/// its law in time, and its offset by one grade of its law in that key (MATH
/// §3.2, §10.10).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slide {
    /// Its start, in samples from the sample's start.
    pub start: f64,
    /// Its end, where the next one starts.
    pub end: f64,
    /// Whether the key jumps at its start, an edge of the LFO's wave or a
    /// glissando's step there, and the offset with it.
    pub jumps: bool,
    /// How the offset goes in the key on it.
    pub grade: Grade,
    /// The start of the key's piece.
    since: f64,
    /// The key's law on that piece.
    key: Key,
}

impl Slide {
    /// The key at so many samples from the sample's start, on it, and its slope
    /// there in keys a sample.
    #[must_use]
    pub fn key_at(&self, samples: f64) -> (f64, f64) {
        let samples = samples - self.since;
        (self.key.at(samples), self.key.derivative(samples))
    }

    /// The offset's slope there in steps a sample, 0 where the operator is
    /// silent there: its slope in the key times the key's.
    #[must_use]
    pub fn slope_at(&self, samples: f64) -> f64 {
        let (key, slope) = self.key_at(samples);
        self.grade.slopes(key).map_or(0.0, |(rise, _)| finite(rise * slope))
    }

    /// A bound of the key's second derivative between two instants of it, in keys
    /// a sample squared.
    #[must_use]
    pub fn curvature(&self, a: f64, b: f64) -> f64 {
        self.key.curvature(a - self.since, b - self.since)
    }

    /// Whether the offset moves on it.
    #[must_use]
    pub fn moves(&self) -> bool {
        self.grade.moves() && self.key.moves()
    }
}

/// The slides of an operator's offset over a sample, from the one that holds an
/// instant on, with the law of the offset in its key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slides<'a> {
    /// The sample's start.
    pub from: Instant,
    /// The sample's end.
    pub to: Instant,
    /// Whether the key jumps at the sample's end, which no slide of it follows.
    pub jumps: bool,
    /// The law.
    pub law: &'a OffsetLaw,
    /// The slides, in their order, each from the end of the one before.
    pub slides: &'a [Slide],
}

impl<'a> Slides<'a> {
    /// The first of them, which holds the instant that they are taken from.
    #[must_use]
    pub const fn first(&self) -> Option<&'a Slide> {
        self.slides.first()
    }

    /// Where the first of them ends and another starts, none for the last.
    #[must_use]
    pub fn turn(&self) -> Option<Instant> {
        let [_, next, ..] = self.slides else {
            return None;
        };
        self.at(next)
    }

    /// The instant at which a slide starts.
    fn at(&self, slide: &Slide) -> Option<Instant> {
        self.from.after(slide.start)
    }

    /// Those that hold an instant or lie after it: without those that end at or
    /// before it, but the last.
    #[must_use]
    pub fn since(&self, at: Instant) -> Self {
        let mut slides = *self;
        while slides.turn().is_some_and(|turn| turn <= at) {
            slides.slides = &slides.slides[1..];
        }
        slides
    }

    /// The offset that its law gives at an instant that the first of them holds,
    /// its ends among them, itself none where the operator is silent there: at the
    /// key that the slide gives there, on its own side of a jump of the key whose
    /// instant rounds. None at the sample's ends, where a voice's own arithmetic
    /// decides, as its output does, but where the key jumps at its end.
    #[must_use]
    pub fn offset(&self, at: Instant) -> Option<Option<f64>> {
        let inside = at > self.from && (at < self.to || self.jumps);
        let slide = self.first().filter(|_| inside)?;
        let samples = at.samples_since(self.from).at_least(slide.start).at_most(slide.end);
        Some(self.law.at(slide.key_at(samples).0))
    }
}

/// Splits a sample, or a span of one of so many samples, into the slides of an
/// operator's offset (MATH §10.10), into `slides`, emptied first and within its
/// room: the key's pieces there, each split where the key crosses a corner of the
/// law ([`OffsetLaw::corner`], [`split`]), each stretch, each halving and each corner
/// passed in no time a part of a budget of `osc.max_pieces` parts; two of one piece
/// whose grades are the same are one, and one so short that the key at its two ends
/// rounds to the same number, which may be a corner, goes by the grade on the side from
/// which the key comes. False where the budget or the room does not hold them.
#[must_use]
pub fn slides(pieces: &[KeyPiece], length: f64, law: &OffsetLaw, limit: u64, slides: &mut Vec<Slide>) -> bool {
    slides.clear();
    let mut budget = Budget::of(limit);
    for (index, piece) in pieces.iter().enumerate() {
        let end = pieces.get(index + 1).map_or(length, |next| next.start);
        let first = slides.len();
        let corner = |from: f64, to: f64| law.corner(from, to);
        let whole = split(&piece.key, piece.length, corner, &mut budget, |(a, _), (from, to)| {
            // A key that moves by less than its rounding there lies on the side
            // from which it comes.
            let grade = law.grade(from, to, piece.key.derivative(a) < 0.0);
            let start = finite(piece.start + a);
            if let Some(last) = slides[first..].last_mut() {
                if last.grade == grade {
                    return true;
                }
                last.end = start;
            }
            if slides.len() >= slides.capacity() {
                return false;
            }
            slides.push(Slide {
                start,
                end,
                jumps: piece.jumps && a <= 0.0,
                grade,
                since: piece.start,
                key: piece.key,
            });
            true
        });
        if !whole {
            return false;
        }
    }
    true
}
