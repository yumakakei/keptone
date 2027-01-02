// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What every part of the editor draws by: fields, lines and words in logical pixels, by a theme,
//! on the display's grid (docs/UI.md §2.5, §6b).

use crate::grid::Grid;
use crate::live::{Live, Mark};
use crate::text::{Face, Text};
use crate::theme::{Labels, Meters, Theme};
use crate::words::Language;
use keptone_math::MinMax;
use keptone_render::colour::Colour;
use keptone_render::scene::{Rect, Scene};
use std::borrow::Cow;

/// How words look: their face, their size in logical pixels, how much further apart than the face has
/// them their letters lie, and their colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// The face.
    pub face: Face,
    /// The size.
    pub size: f64,
    /// What lies between two letters beside what the face puts there.
    pub apart: f64,
    /// The colour.
    pub colour: Colour,
}

/// The least size of any letter, in logical pixels (docs/UI.md §2.5).
pub const SMALLEST: f64 = 11.0;

/// What a frame is drawn by. A place is given by its left and its upper edge, its width and its height,
/// and words by where their base line begins.
#[derive(Debug)]
pub struct Paint<'a> {
    /// The frame.
    pub scene: &'a mut Scene,
    /// The letters.
    pub text: &'a mut Text,
    /// Every colour and measure.
    pub theme: &'a Theme,
    /// The display's pixels.
    pub grid: Grid,
    /// What it speaks.
    pub language: Language,
    /// Where what moves while something sounds goes in.
    pub lives: &'a mut Vec<Mark>,
}

/// Whether a sign goes on with what is before it, which it ends: the hiragana behind a word, and what closes a sentence or a
/// part of one.
fn ends_a_phrase(sign: char) -> bool {
    matches!(sign, '\u{3041}'..='\u{309f}' | '\u{3001}'..='\u{3002}' | '\u{ff0c}' | '\u{ff0e}' | '\u{ff09}' | '\u{300d}')
}

/// Whether one is written in Japanese.
fn is_japanese(sign: char) -> bool {
    matches!(sign, '\u{3001}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}' | '\u{ff01}'..='\u{ff60}')
}

/// The pieces of some words between which a line may end, each with whether a space lies before it. In Japanese it ends
/// behind a phrase, whose last signs are hiragana, and a number stays with the word that it counts.
fn pieces(words: &str) -> Vec<(bool, String)> {
    let mut pieces: Vec<(bool, String)> = Vec::new();
    let mut is_apart = false;
    for sign in words.chars() {
        if sign.is_whitespace() {
            is_apart = true;
            continue;
        }
        let goes_on = pieces.last_mut().filter(|(_, piece)| {
            let before = piece.chars().next_back().unwrap_or_default();
            if is_apart {
                let counts = sign.is_ascii_digit() && is_japanese(before) && !ends_a_phrase(before);
                ends_a_phrase(sign) || counts || before.is_ascii_digit() && is_japanese(sign)
            } else {
                ends_a_phrase(sign) || !ends_a_phrase(before)
            }
        });
        match goes_on {
            Some((_, piece)) => {
                if is_apart {
                    piece.push(' ');
                }
                piece.push(sign);
            }
            None => pieces.push((is_apart, sign.to_string())),
        }
        is_apart = false;
    }
    pieces
}

impl Paint<'_> {
    /// The same for a while.
    pub fn again(&mut self) -> Paint<'_> {
        Paint {
            scene: &mut *self.scene,
            text: &mut *self.text,
            theme: self.theme,
            grid: self.grid,
            language: self.language,
            lives: &mut *self.lives,
        }
    }

    /// Leaves out what moves while something sounds, which goes in here.
    pub(crate) fn leave(&mut self, live: Live) {
        self.lives.push(Mark::new(self.scene, self.grid, live));
    }

    /// The same with another grid, for what is drawn smaller.
    pub fn on(&mut self, grid: Grid) -> Paint<'_> {
        Paint { grid, ..self.again() }
    }

    /// Draws something of which nothing is to be seen beyond a place.
    pub fn within(&mut self, place: [f64; 4], draw: impl FnOnce(&mut Paint<'_>)) {
        self.within_pixels(self.grid.rect(place), draw);
    }

    /// The same by the display's pixels.
    pub(crate) fn within_pixels(&mut self, rect: Rect, draw: impl FnOnce(&mut Paint<'_>)) {
        let Self {
            scene,
            text,
            theme,
            grid,
            language,
            lives,
        } = self;
        let (theme, grid, language) = (*theme, *grid, *language);
        scene.within(rect, |scene| {
            draw(&mut Paint {
                scene,
                text,
                theme,
                grid,
                language,
                lives,
            });
        });
    }

    /// A style of the theme's text, for what is read first.
    #[must_use]
    pub const fn style(&self, face: Face, size: f64) -> Style {
        Style {
            face,
            size,
            apart: 0.0,
            colour: self.theme.text,
        }
    }

    /// The same for what stands beside it.
    #[must_use]
    pub const fn beside(&self, face: Face, size: f64) -> Style {
        Style {
            colour: self.theme.text_secondary,
            ..self.style(face, size)
        }
    }

    /// Whether labels are in capitals, which not every language has.
    const fn is_raised(&self) -> bool {
        matches!((self.theme.labels, self.language), (Labels::Upper, Language::English))
    }

    /// The style of a label, whose letters lie further apart where they are capitals.
    #[must_use]
    pub const fn label(&self) -> Style {
        let apart = if self.is_raised() { 0.8 } else { 0.0 };
        Style {
            apart,
            ..self.beside(Face::Sans, 11.0)
        }
    }

    /// What a label or a button says, in its language and as the theme has it.
    #[must_use]
    pub fn named(&self, name: &'static str) -> Cow<'static, str> {
        self.raised(self.language.say(name))
    }

    /// Words as the theme has those of a label: in capitals, or as they are written.
    #[must_use]
    pub fn raised<'t>(&self, words: &'t str) -> Cow<'t, str> {
        if self.is_raised() {
            words.to_uppercase().into()
        } else {
            words.into()
        }
    }

    /// A place of one colour.
    pub fn solid(&mut self, place: [f64; 4], colour: Colour) {
        self.scene.solid(self.grid.rect(place), colour);
    }

    /// A level line, or a bar that is as low as one: from its upper edge on as many of the display's pixels as any other that
    /// is as high, wherever it lies, and one of them at the least.
    pub fn level(&mut self, [left, top, wide, high]: [f64; 4], colour: Colour) {
        let (top, line) = (self.grid.edge(top), self.grid.stroke(high));
        let rect = Rect::new(self.grid.edge(left), top, self.grid.edge(left + wide), top + line);
        self.scene.solid(rect, colour);
    }

    /// The same of one that goes down, from its left edge on.
    pub fn upright(&mut self, [left, top, wide, high]: [f64; 4], colour: Colour) {
        let (left, line) = (self.grid.edge(left), self.grid.stroke(wide));
        let rect = Rect::new(left, self.grid.edge(top), left + line, self.grid.edge(top + high));
        self.scene.solid(rect, colour);
    }

    /// The theme's line from one place to another, below a height.
    pub fn rule(&mut self, y: f64, [left, right]: [f64; 2]) {
        self.level([left, y, right - left, self.theme.stroke[0]], self.theme.rule);
    }

    /// What lies below a value or a plot, with a line of a colour about it.
    pub fn field(&mut self, place: [f64; 4], border: Colour) {
        self.boxed(place, self.theme.field, border);
    }

    /// A box of a colour, with a line of another about it.
    pub fn boxed(&mut self, place: [f64; 4], fill: Colour, border: Colour) {
        let line = self.grid.stroke(self.theme.stroke[0]);
        let radius = self.grid.at(self.theme.radius[0]);
        self.scene.rounded(self.grid.rect(place), radius, line, fill, border);
    }

    /// What shows that the keys are about a place: a line of two logical pixels around it, a pixel away from it and within a
    /// view.
    pub fn ring(&mut self, place: [f64; 4], view: [f64; 4]) {
        const AWAY: f64 = 3.0;
        const LINE: f64 = 2.0;
        let sides = |n: usize| {
            let first = (place[n] - AWAY).at_least(view[n]);
            let last = (place[n] + place[n + 2] + AWAY).at_most(view[n] + view[n + 2]);
            [first, last - first]
        };
        let ([left, wide], [top, high]) = (sides(0), sides(1));
        let (line, whole) = (self.grid.stroke(LINE), self.grid.rect([left, top, wide, high]));
        let Rect {
            left,
            top,
            right,
            bottom,
        } = whole;
        for side in [
            Rect::new(left, top, right, top + line),
            Rect::new(left, bottom - line, right, bottom),
            Rect::new(left, top, left + line, bottom),
            Rect::new(right - line, top, right, bottom),
        ] {
            self.scene.solid(side, self.theme.text);
        }
    }

    /// Words from a place on.
    pub fn words(&mut self, style: Style, [x, y]: [f64; 2], words: &str) {
        let (size, y) = (self.grid.letter(style.size), self.grid.on_edge(y));
        let cut = self.theme.cut(style.face);
        let mut x = self.grid.at(x);
        if style.apart == 0.0 {
            self.text.draw(self.scene, cut, size, [x, y], words, style.colour);
            return;
        }
        let mut letter = [0; 4];
        for character in words.chars() {
            let letter = character.encode_utf8(&mut letter);
            x = self.text.draw(self.scene, cut, size, [x, y], letter, style.colour) + self.grid.at(style.apart);
        }
    }

    /// How long words are, in logical pixels.
    pub fn width(&mut self, style: Style, words: &str) -> f64 {
        let cut = self.theme.cut(style.face);
        let own = self.text.width(cut, self.grid.letter(style.size), words);
        let between = words.chars().map(|_| style.apart).sum::<f64>();
        own / self.grid.0 + between
    }

    /// Words in lines, none of them longer than there is room for but where a single word is.
    pub fn lines(&mut self, style: Style, room: f64, words: &str) -> Vec<String> {
        let (mut lines, mut long): (Vec<String>, f64) = (Vec::new(), 0.0);
        let space = self.width(style, " ");
        for (is_apart, piece) in pieces(words) {
            let own = self.width(style, &piece);
            let longer = long + if is_apart { space } else { 0.0 } + own;
            match lines.last_mut() {
                Some(line) if longer <= room => {
                    if is_apart {
                        line.push(' ');
                    }
                    line.push_str(&piece);
                    long = longer;
                }
                _ => {
                    lines.push(piece);
                    long = own;
                }
            }
        }
        lines
    }

    /// As much of some words as finds room from a place on in so many pixels.
    pub fn cut(&mut self, style: Style, [x, y, room]: [f64; 3], words: &str) {
        const MORE: &str = "\u{2026}";
        let more = self.width(style, MORE);
        // No more of them are looked at than find room, however many there are.
        let (mut wide, mut fits, mut letter) = (0.0, None, [0; 4]);
        let is_longer = words.char_indices().any(|(at, sign)| {
            if wide + more <= room {
                fits = Some(at);
            }
            wide += self.width(style, sign.encode_utf8(&mut letter));
            wide > room
        });
        if !is_longer {
            self.words(style, [x, y], words);
        } else if let Some(own) = fits.and_then(|end| words.get(..end)) {
            self.words(style, [x, y], &format!("{own}{MORE}"));
        }
    }

    /// The same up to a place, at which they end.
    pub fn cut_before(&mut self, style: Style, [right, y, room]: [f64; 3], words: &str) {
        let wide = self.width(style, words).at_most(room);
        self.cut(style, [right - wide, y, room], words);
    }

    /// The same about a place, in as many pixels.
    pub fn centred(&mut self, style: Style, [middle, y, room]: [f64; 3], words: &str) {
        let wide = self.width(style, words).at_most(room);
        self.cut(style, [0.5f64.mul_add(-wide, middle), y, room], words);
    }

    /// A style smaller where some words would not find room else, down to a size at the least, the smallest one of any letter
    /// where nothing is drawn smaller as a whole.
    pub fn fitting(&mut self, style: Style, (room, smallest): (f64, f64), words: &str) -> Style {
        let share = room / self.width(style, words).at_least(room);
        Style {
            size: (style.size * share).at_least(smallest),
            ..style
        }
    }

    /// A disc about a place.
    pub fn disc(&mut self, [x, y]: [f64; 2], radius: f64, colour: Colour) {
        let rect = self.grid.rect([x - radius, y - radius, 2.0 * radius, 2.0 * radius]);
        self.scene.rounded(rect, self.grid.at(radius), 0, colour, colour);
    }

    /// How far something goes along a bar, as the theme shows it: by the bar up to there, or by a dot.
    pub fn meter(&mut self, [left, top, wide, high]: [f64; 4], share: f64, colour: Colour) {
        match self.theme.meters {
            Meters::Bar => self.level([left, top, share * wide, high], colour),
            Meters::Dot => {
                let middle = [share.mul_add(wide, left), 0.5f64.mul_add(high, top)];
                self.disc(middle, 0.5f64.mul_add(high, 1.5), colour);
            }
        }
    }

    /// The ground of a button, whose border says whether the pointer is over it, or has pressed it.
    pub fn button(&mut self, place: [f64; 4], [is_over, is_pressed]: [bool; 2]) {
        let border = match (is_over, is_pressed) {
            (true, true) => self.theme.accent,
            (true, false) => self.theme.text_secondary,
            (false, _) => self.theme.rule,
        };
        self.boxed(place, self.theme.raised, border);
    }

    /// A cross about a place.
    pub fn cross(&mut self, [x, y]: [f64; 2], colour: Colour) {
        const REACH: f64 = 4.0;
        let width = self.grid.at(1.5).at_least(1.0);
        for down in [REACH, -REACH] {
            let ends = [[x - REACH, y - down], [x + REACH, y + down]];
            let ends = ends.map(|end| end.map(|side| self.grid.at(side)));
            self.scene.route(&ends, 0.0, width, colour);
        }
    }

    /// An arrow about a place that turns to the right for 1, as what does something again, and to the left for −1, as what
    /// takes it back.
    pub fn turn(&mut self, [x, y]: [f64; 2], to: f64, colour: Colour) {
        let grid = self.grid;
        let at = |[across, down]: [f64; 2]| [grid.at(to.mul_add(across, x)), grid.at(y + down)];
        let width = grid.at(1.5).at_least(1.0);
        let way = [[-0.5, 4.5], [-5.0, 4.5], [-5.0, -1.5], [5.0, -1.5]].map(at);
        self.scene.route(&way, grid.at(3.0), width, colour);
        self.scene
            .route(&[[2.0, -4.5], [5.0, -1.5], [2.0, 1.5]].map(at), 0.0, width, colour);
    }

    /// A wheel with four teeth about a place, which stands for all that can be set of something.
    pub fn gear(&mut self, [x, y]: [f64; 2], colour: Colour) {
        /// How far from the middle the wheel lies, and where its teeth begin and end.
        const REACH: [f64; 3] = [2.5, 4.25, 6.0];
        let grid = self.grid;
        let line = grid.stroke(1.25);
        let [wheel, from, to] = REACH.map(|reach| grid.stroke(reach));
        // The two lines that cross in the middle: everything lies evenly about them.
        let Rect { left, top, .. } = grid.rect([x, y, 0.0, 0.0]);
        let [left, top] = [left - line / 2, top - line / 2];
        let ring = Rect::new(left - wheel, top - wheel, left + line + wheel, top + line + wheel);
        self.scene.rounded(
            ring,
            f64::from(wheel) + 0.5 * f64::from(line),
            line,
            Colour([0.0; 4]),
            colour,
        );
        for tooth in [
            Rect::new(left, top - to, left + line, top - from),
            Rect::new(left, top + line + from, left + line, top + line + to),
            Rect::new(left - to, top, left - from, top + line),
            Rect::new(left + line + from, top, left + line + to, top + line),
        ] {
            self.scene.solid(tooth, colour);
        }
    }

    /// An angle about a place that points to the right for 1, and to the left for −1.
    pub fn chevron(&mut self, at: [f64; 2], to: f64, colour: Colour) {
        self.angle(at, |across, down| [to * across, down], colour);
    }

    /// The same that points down for 1, and up for −1.
    pub fn chevron_down(&mut self, at: [f64; 2], to: f64, colour: Colour) {
        self.angle(at, |across, down| [down, to * across], colour);
    }

    /// An angle, as one that points to the right is turned.
    fn angle(&mut self, [x, y]: [f64; 2], turn: impl Fn(f64, f64) -> [f64; 2], colour: Colour) {
        const REACH: [f64; 2] = [2.5, 5.0];
        let point = |across: f64, down: f64| {
            let [across, down] = turn(across * REACH[0], down * REACH[1]);
            [self.grid.at(x + across), self.grid.at(y + down)]
        };
        let points = [point(-1.0, -1.0), point(1.0, 0.0), point(-1.0, 1.0)];
        self.scene.route(&points, 0.0, self.grid.at(1.5).at_least(1.0), colour);
    }
}

#[cfg(test)]
mod tests {
    use super::{Paint, pieces};
    use crate::grid::Grid;
    use crate::text::{Hinting, Text};
    use crate::theme::{Labels, Theme};
    use crate::words::Language;
    use keptone_render::outline::Stripes;
    use keptone_render::scene::{Rect, Scene};

    #[test]
    fn labels_are_in_capitals_where_the_theme_and_the_language_have_them() {
        let mut text = Text::new(Hinting::None, Stripes::None);
        for (labels, language, own) in [
            (Labels::Upper, Language::English, "KEY SYNC, DB"),
            (Labels::AsWritten, Language::English, "Key sync, dB"),
            (Labels::Upper, Language::Japanese, "Key sync, dB"),
        ] {
            let mut theme = Theme::membrane();
            theme.labels = labels;
            let paint = Paint {
                scene: &mut Scene::new(Rect::new(0, 0, 1, 1)),
                text: &mut text,
                theme: &theme,
                grid: Grid(1.0),
                language,
                lives: &mut Vec::new(),
            };
            assert_eq!(paint.raised("Key sync, dB"), own);
            // Capitals lie further apart.
            assert_eq!(paint.label().apart > 0.0, own != "Key sync, dB");
        }
    }

    #[test]
    fn a_line_may_end_between_words_and_behind_phrases() {
        for (words, expected) in [
            (
                "How fast  it goes: 1 s.",
                &["How", "fast", "it", "goes:", "1", "s."][..],
            ),
            (
                "オペレーター 3 の出力が，自身の位相を動かす度合いです．0 ではサイン波のままです．",
                &[
                    "オペレーター 3 の",
                    "出力が，",
                    "自身の",
                    "位相を",
                    "動かす",
                    "度合いです．",
                    "0 では",
                    "サイン波のままです．",
                ],
            ),
            (
                "パートのチャンネルが属する MIDI 2.0 のグループです．",
                &["パートの", "チャンネルが", "属する", "MIDI", "2.0 の", "グループです．"],
            ),
            (
                "ない場合は 12 平均律になります．DX7 では 2 倍です．",
                &["ない", "場合は", "12 平均律になります．", "DX7 では", "2 倍です．"],
            ),
            ("", &[]),
            ("  ", &[]),
        ] {
            let own: Vec<String> = pieces(words).into_iter().map(|(_, piece)| piece).collect();
            assert_eq!(own, expected);
        }
        // Where there is a space it stays, where the line does not end there.
        let apart: Vec<bool> = pieces("a b\u{3042}c")
            .into_iter()
            .map(|(is_apart, _)| is_apart)
            .collect();
        assert_eq!(apart, [false, true, false]);
    }
}
