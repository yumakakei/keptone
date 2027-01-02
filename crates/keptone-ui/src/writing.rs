// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user writes in a field (docs/UI.md §4.1.1): the line, where each of its signs lies, and how both are drawn.

use crate::line::Line;
use crate::paint::{Paint, Style};
use keptone_math::MinMax;
use keptone_platform::{Composition, Key, Modifiers};
use std::ops::Range;

/// What a user writes in a field.
#[derive(Debug, Clone, Default)]
pub struct Writing {
    /// The line, and what stood there before: none while nobody writes in it.
    own: Option<(Line, String)>,
    /// Where each sign begins, and where the last one ends, by places from the window's left edge.
    edges: Vec<f64>,
    /// Where the pointer has its end of what it selects.
    at: f64,
    /// What the system's input method is about to write where the cursor stands.
    composition: Composition,
    /// Where the user writes, as it has been drawn last: none before that, and once anything but the method has ended what
    /// that was about to write, until it is drawn again.
    place: Option<[f64; 4]>,
}

impl Writing {
    /// Whether anybody writes in it.
    #[must_use]
    pub const fn is_there(&self) -> bool {
        self.own.is_some()
    }

    /// The line, which begins with what stands there, all of it selected.
    fn line(&mut self, before: &str) -> &mut Line {
        let (line, _) = self.own.get_or_insert_with(|| (Line::new(before), before.to_owned()));
        line
    }

    /// Writes a sign or more of them, where something stands until then.
    pub fn write(&mut self, text: &str, before: &str) {
        self.line(before).write(text);
    }

    /// Has the input method be about to write something else, where something stands until then: it takes the place of what
    /// is selected.
    pub fn compose(&mut self, composition: Composition, before: &str) {
        if !composition.text.is_empty() {
            let line = self.line(before);
            if !line.selected().is_empty() {
                line.write("");
            }
        }
        self.composition = composition;
    }

    /// Where the user writes, by which the input method lays what it has to choose from: from the window's left edge and
    /// from its upper one, across and down. None where the method is to begin anew.
    #[must_use]
    pub const fn place(&self) -> Option<[f64; 4]> {
        self.place
    }

    /// Takes what the input method was about to write as written, since the user goes on with something else.
    fn settle(&mut self) {
        let Composition { text, .. } = std::mem::take(&mut self.composition);
        if let Some((line, _)) = self.own.as_mut().filter(|_| !text.is_empty()) {
            line.write(&text);
            self.place = None;
        }
    }

    /// What is selected of it, where anything is.
    #[must_use]
    pub fn selected(&self) -> Option<String> {
        let (line, _) = self.own.as_ref()?;
        Some(line.signs()[line.selected()].iter().collect()).filter(|text: &String| !text.is_empty())
    }

    /// Does what a key is there for in it, and says whether it is there for anything: not while nobody writes in it.
    pub fn hear(&mut self, key: Key, keys: Modifiers) -> bool {
        self.settle();
        self.own.as_mut().is_some_and(|(line, _)| line.hear(key, keys))
    }

    /// Takes the cursor to where the pointer has pressed the field, by a place from the window's left edge. The first time
    /// all that stands there is selected.
    pub fn touch(&mut self, x: f64, keys: Modifiers, before: &str) {
        self.settle();
        self.at = x;
        let (is_first, to) = (!self.is_there(), self.sign_at(x));
        let line = self.line(before);
        if !is_first {
            line.go(to, keys.shift);
        }
    }

    /// The same once it has gone so far to the right, with what lies between selected.
    pub fn select(&mut self, by: f64) {
        let from = self.sign_at(self.at);
        self.at += by;
        let to = self.sign_at(self.at);
        if let Some((line, _)) = &mut self.own {
            if line.selected() == (0..line.signs().len()) {
                // From where it was pressed the first time.
                line.go(from, false);
            }
            line.go(to, true);
        }
    }

    /// Before which sign a place lies.
    fn sign_at(&self, x: f64) -> usize {
        let middles = self.edges.windows(2).map(|edges| f64::midpoint(edges[0], edges[1]));
        middles.take_while(|middle| *middle <= x).count()
    }

    /// The text, where another one has been written than stood there before, none that is blank.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        self.words().filter(|text| !text.trim().is_empty())
    }

    /// The same of a field in which a blank text is one as any other. What the input method is about to write belongs to it,
    /// as the user sees it there.
    #[must_use]
    pub fn words(&self) -> Option<String> {
        let (line, before) = self.own.as_ref()?;
        let (line, _) = self.composed(line.clone());
        Some(line.text()).filter(|text| text != before)
    }

    /// The line with what the input method is about to write, and which of its signs those are.
    fn composed(&self, mut line: Line) -> (Line, Range<usize>) {
        let from = line.cursor();
        if !self.composition.text.is_empty() {
            line.write(&self.composition.text);
        }
        let to = line.cursor();
        (line, from..to)
    }

    /// Leaves it, in which something else stands from then on.
    pub fn leave(&mut self) {
        *self = Self::default();
    }

    /// Draws it, or what stands there while nobody writes in it, from one place across to another and between two down, on
    /// a base line: with a cursor where the window has the keyboard.
    pub fn draw(
        &mut self,
        paint: &mut Paint<'_>,
        ([from, end], [top, bottom], y): ([f64; 2], [f64; 2], f64),
        (style, before): (Style, &str),
        has_keys: bool,
    ) {
        let line = self
            .own
            .as_ref()
            .map_or_else(|| Line::new(before), |(line, _)| line.clone());
        let (line, composed) = self.composed(line);
        // The method's own cursor, or the signs for which the user is choosing others, if it shows either.
        let within = |own: &Range<usize>| {
            let place = |at: usize| composed.end.min(composed.start + at);
            place(own.start)..place(own.end)
        };
        let chosen = if composed.is_empty() {
            Some(line.cursor()..line.cursor())
        } else {
            self.composition.at.as_ref().map(within)
        };
        let seen = chosen.as_ref().map_or(line.cursor(), |chosen| chosen.end);
        let mut edges = vec![0.0];
        for sign in line.signs() {
            let wide = paint.width(style, sign.encode_utf8(&mut [0; 4]));
            edges.push(edges.last().unwrap_or(&0.0) + wide);
        }
        // As far to the left as the cursor takes to be seen.
        let shift = from - (edges[seen] - (end - from)).at_least(0.0);
        self.edges = edges.into_iter().map(|edge| edge + shift).collect();
        let (edges, is_there, theme) = (&self.edges, self.is_there(), paint.theme);
        self.place = is_there.then(|| {
            let chosen = chosen.clone().unwrap_or(seen..seen);
            let wide = edges[chosen.end] - edges[chosen.start];
            [edges[chosen.start], top, wide.at_least(1.0), bottom - top]
        });
        let selected = if is_there { line.selected() } else { 0..0 };
        paint.within([from, top, end - from + 2.0, bottom - top], |paint| {
            let place = |from: f64, to: f64| [from, top + 7.0, to - from, bottom - top - 14.0];
            if !selected.is_empty() {
                paint.solid(place(edges[selected.start], edges[selected.end]), theme.accent);
            }
            for (n, sign) in line.signs().iter().enumerate() {
                if edges[n + 1] < from || edges[n] > end {
                    continue;
                }
                let colour = if selected.contains(&n) {
                    theme.accent_ink
                } else {
                    theme.text
                };
                paint.words(Style { colour, ..style }, [edges[n], y], sign.encode_utf8(&mut [0; 4]));
            }
            // What is not written yet has a line below it, and a thicker one where the user is choosing.
            let mut below = |signs: &Range<usize>, high: f64| {
                let (left, right) = (edges[signs.start], edges[signs.end]);
                paint.level([left, y + 4.0, right - left, high], theme.text);
            };
            if !composed.is_empty() {
                below(&composed, 1.0);
            }
            let chosen = chosen.filter(|_| is_there && has_keys && selected.is_empty());
            match chosen {
                Some(chosen) if chosen.is_empty() => {
                    let at = edges[chosen.start];
                    paint.upright(place(at, at + 1.0), theme.text);
                }
                Some(chosen) => below(&chosen, 2.0),
                None => {}
            }
        });
    }
}
