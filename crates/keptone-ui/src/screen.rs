// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The screen of the settings (docs/UI.md §2.8): in sections, one of which is shown, every setting by its name with what it
//! does, what it is by a control, and what takes it back to its default.

use crate::fields::{key, word};
use crate::paint::Paint;
use crate::places::{Places, Region, Target};
use crate::scroll::Scroll;
use crate::settings::Settings;
use crate::store::Look;
use crate::text::Face;
use crate::words::Language;
use crate::writing::Writing;
use keptone_engine::configuration::Refusal;
use keptone_host::text::number;
use keptone_host::view::Seen;
use keptone_math::MinMax;
use keptone_model::json::Value;
use keptone_model::settings::{self, A4_HZ, OUTPUT_GAIN};
use keptone_platform::{Key, Modifiers};
use sections::{Control, Measure, OWN, Row, SECTIONS};

/// How wide the list of the sections is, what stays free at the sides, and how much of the rest the controls have.
const LIST: f64 = 200.0;
const ASIDE: f64 = 24.0;
const CONTROL: f64 = 336.0;
/// What a button takes a setting back to its default by has beside them.
const BACK: f64 = 34.0;
/// How high what a few sections are for is above these.
const HEADING: f64 = 44.0;
/// How high the title of a section is, what lies between two settings, a line of what one does, and a button.
const TITLE: f64 = 58.0;
const BETWEEN: f64 = 26.0;
const LINE: f64 = 17.0;
const HIGH: f64 = 28.0;
/// What lies between two buttons, and at the sides of the words in one.
const GAP: f64 = 6.0;
const WITHIN: f64 = 14.0;

mod measure;
mod sections;

/// A setting of a section, each by its place among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Which {
    section: u8,
    row: u8,
}

/// Whether a setting is the user's, for every editor, and none of the project's.
#[must_use]
pub fn is_own(name: &str) -> bool {
    name.starts_with("ui.")
}

/// The screen.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    /// Which section is shown.
    section: u8,
    /// How far its settings are moved up.
    scroll: Scroll,
    /// The settings as they were in the last frame, with what has been changed since, and that by itself: the user's, and the
    /// project's, of which two have parameters.
    settings: Settings,
    project: settings::Settings,
    changes: Vec<(&'static str, Value)>,
    themes: Vec<(String, String)>,
    language: Language,
    /// What a user writes in a number's field.
    writing: Option<(Which, Writing)>,
    /// Whether the user has asked for the theme as a file.
    exports: bool,
}

/// A setting of the frame that is being drawn: what it says, its buttons with their words, and how high it is.
struct Laid {
    which: Which,
    row: Row,
    lines: Vec<String>,
    /// By their places from the control's own.
    buttons: Vec<(String, [f64; 4])>,
    high: f64,
}

impl Screen {
    /// Whether a user writes in one of its fields.
    #[must_use]
    pub const fn is_written(&self) -> bool {
        self.writing.is_some()
    }

    /// Which one that is.
    #[must_use]
    pub fn written(&self) -> Option<Which> {
        self.writing.as_ref().map(|(which, _)| *which)
    }

    /// What has been changed since this was asked last.
    pub fn changes(&mut self) -> Vec<(&'static str, Value)> {
        core::mem::take(&mut self.changes)
    }

    /// Whether the user has asked for the theme as a file since then.
    pub fn exports(&mut self) -> bool {
        core::mem::take(&mut self.exports)
    }

    /// The setting that a target is about, by its name.
    #[must_use]
    pub fn setting(target: Target) -> Option<&'static str> {
        let (Target::Pick(which, _) | Target::Nudge(which, _) | Target::Entry(which) | Target::Default(which)) = target
        else {
            return None;
        };
        Self::row(which).map(|row| row.name)
    }

    fn row(which: Which) -> Option<Row> {
        let section = SECTIONS.get(usize::from(which.section))?;
        section.rows.get(usize::from(which.row)).copied()
    }

    /// What a setting is.
    fn value(&self, name: &str) -> Value {
        let of = |number| {
            Some(
                settings::SPECS
                    .get(usize::from(number))?
                    .written(self.project.get(number)?),
            )
        };
        settings::number_of(name)
            .and_then(of)
            .unwrap_or_else(|| self.settings.value(name))
    }

    /// Gives a setting a value, where that is one of its own.
    fn give(&mut self, name: &'static str, value: Value) {
        let own =
            settings::number_of(name).and_then(|number| Some((number, settings::SPECS.get(usize::from(number))?)));
        let is_one = match own {
            Some((number, spec)) => spec.read(&value).is_some_and(|value| self.project.set(number, value)),
            None => self.settings.set(name, &value),
        };
        if is_one {
            self.changes.push((name, value));
        }
    }

    /// Takes what is written in the field, where it says anything, and leaves that.
    pub fn enter(&mut self) {
        let Some((which, writing)) = self.writing.take() else {
            return;
        };
        let Some((row, text)) = Self::row(which).zip(writing.text()) else {
            return;
        };
        if let Control::Number(measure) = row.control
            && let Some(value) = measure.typed(&text, self.language)
        {
            self.give(row.name, value);
        }
    }

    /// Leaves the field without that.
    pub fn leave(&mut self) {
        self.writing = None;
    }

    /// Writes a sign or more of them in the field.
    pub fn write(&mut self, text: &str) {
        if let Some((_, writing)) = &mut self.writing {
            writing.write(text, "");
        }
    }

    /// What is selected of what is written there, where anything is.
    #[must_use]
    pub fn selected(&self) -> Option<String> {
        self.writing.as_ref().and_then(|(_, writing)| writing.selected())
    }

    /// Does what a key is there for in the field.
    pub fn press(&mut self, key: Key, keys: Modifiers) {
        let is_heard = self.writing.as_mut().is_some_and(|(_, own)| own.hear(key, keys));
        match key {
            _ if is_heard => {}
            Key::Enter => self.enter(),
            Key::Escape => self.leave(),
            _ => {}
        }
    }

    /// Presses a number's field at a place from the window's left edge.
    pub fn touch(&mut self, which: Which, x: f64, keys: Modifiers) {
        if self.writing.as_ref().is_some_and(|(own, _)| *own != which) {
            self.enter();
        }
        let Some(row) = Self::row(which) else { return };
        let Control::Number(measure) = row.control else {
            return;
        };
        let before = measure.text(&self.value(row.name), self.language);
        let (_, writing) = self.writing.get_or_insert_with(|| (which, Writing::default()));
        writing.touch(x, keys, &before);
    }

    /// The same once it has gone so far to the right.
    pub fn select(&mut self, by: f64) {
        self.writing.iter_mut().for_each(|(_, writing)| writing.select(by));
    }

    /// Clicks one of its buttons.
    pub fn click(&mut self, target: Target) {
        self.enter();
        match target {
            Target::Section(section) => (self.section, self.scroll) = (section, Scroll::default()),
            Target::Pick(which, place) => {
                if let Some((row, value)) = Self::row(which).and_then(|row| Some((row, self.pick(row, place)?))) {
                    self.give(row.name, value);
                }
            }
            Target::Nudge(which, is_up) => {
                if let Some(row) = Self::row(which)
                    && let Control::Number(measure) = row.control
                    && let Some(next) = measure.next(&self.value(row.name), is_up)
                {
                    self.give(row.name, next);
                }
            }
            Target::Default(which) => {
                if let Some(row) = Self::row(which) {
                    self.give(row.name, default_of(row.name));
                }
            }
            Target::Export => self.exports = true,
            _ => {}
        }
    }

    /// The value that a button of a setting gives it.
    fn pick(&self, row: Row, place: u16) -> Option<Value> {
        let place = usize::from(place);
        Some(match row.control {
            Control::Few(every) => Value::String(every.get(place)?.0.to_owned()),
            Control::Switch(_) => Value::Bool(place == 0),
            Control::Themes => Value::String(self.themes.get(place)?.0.clone()),
            Control::Number(_) => return None,
        })
    }

    /// What moves the settings of a section.
    pub const fn scroll(&mut self) -> &mut Scroll {
        &mut self.scroll
    }

    /// Draws it in a place, by what every editor is drawn by and by what the plugin has, and with a cursor where the window
    /// has the keyboard.
    pub fn draw(
        &mut self,
        paint: &mut Paint<'_>,
        places: &mut Places,
        place: [f64; 4],
        (look, seen, drawn_by): (&Look, &Seen, &str),
        has_keys: bool,
    ) {
        self.settings.clone_from(&look.settings);
        self.project.clone_from(&seen.next);
        // These two are what their parameters are.
        for (number, value) in [(OUTPUT_GAIN, seen.gain), (A4_HZ, seen.a4_hz)] {
            self.project.set(number, settings::Value::Number(value));
        }
        self.themes.clone_from(&look.themes);
        self.language = paint.language;
        let before = places.go_to(Region::Sections);
        let [left, top, wide, high] = place;
        let theme = paint.theme;
        places.note(place, Target::Screen);
        paint.solid(place, theme.panel);
        paint.solid([left, top, LIST, high], theme.canvas);
        paint.upright([left + LIST, top, theme.stroke[0], high], theme.rule);
        self.list(paint, places, [left, top]);
        places.go_to(Region::Settings);
        let right = [left + LIST + 1.0, top, wide - LIST - 1.0, high];
        self.rows(paint, places, right, (look, seen, drawn_by), has_keys);
        places.go_to(before);
    }

    /// The names of the sections, under what they are for.
    fn list(&self, paint: &mut Paint<'_>, places: &mut Places, [left, top]: [f64; 2]) {
        let (theme, label) = (paint.theme, paint.label());
        let mut y = top;
        for (n, section) in (0u8..).zip(&SECTIONS) {
            let heading = match usize::from(n) {
                0 => Some("For every editor"),
                OWN => Some("For this project"),
                _ => None,
            };
            if let Some(heading) = heading {
                paint.cut(label, [left + 16.0, y + 30.0, LIST - 24.0], &paint.named(heading));
                y += HEADING;
            }
            let place = [left, y, LIST, 30.0];
            y += 30.0;
            let target = Target::Section(n);
            places.note(place, target);
            let is_shown = self.section == n;
            if is_shown {
                paint.solid(place, theme.row_selected);
                paint.upright([left, place[1], 3.0, 30.0], theme.accent);
            }
            let style = if is_shown || places.touches(target)[0] {
                paint.style(Face::Sans, 13.0)
            } else {
                paint.beside(Face::Sans, 13.0)
            };
            let name = paint.language.say(section.title);
            paint.cut(style, [left + 16.0, place[1] + 20.0, LIST - 24.0], name);
        }
    }

    /// How the settings of the section that is shown lie one below another, in so much room for what they say.
    fn laid(&self, paint: &mut Paint<'_>, room: f64) -> Vec<Laid> {
        let Some(section) = SECTIONS.get(usize::from(self.section)) else {
            return Vec::new();
        };
        let mut every = Vec::new();
        for (n, row) in (0u8..).zip(section.rows) {
            let style = paint.beside(Face::Sans, 12.0);
            let lines = paint.lines(style, room, paint.language.say(row.about));
            let names: Vec<String> = match row.control {
                Control::Few(few) => few.iter().map(|(_, name)| paint.named(name).into_owned()).collect(),
                Control::Switch(sides) => sides.iter().map(|name| paint.named(name).into_owned()).collect(),
                Control::Themes => self.themes.iter().map(|(_, title)| title.clone()).collect(),
                Control::Number(_) => Vec::new(),
            };
            // One beside another as long as there is room, and then in the next line.
            let (mut buttons, mut at): (Vec<(String, [f64; 4])>, [f64; 2]) = (Vec::new(), [0.0; 2]);
            for name in names {
                let word = paint.width(paint.style(Face::Sans, 12.0), &name);
                let wide = 2.0f64.mul_add(WITHIN, word).at_most(CONTROL);
                if at[0] > 0.0 && at[0] + wide > CONTROL {
                    at = [0.0, at[1] + HIGH + GAP];
                }
                buttons.push((name, [at[0], at[1], wide, HIGH]));
                at[0] += wide + GAP;
            }
            let said = lines.iter().map(|_| LINE).sum::<f64>() + 20.0;
            every.push(Laid {
                which: Which {
                    section: self.section,
                    row: n,
                },
                row: *row,
                lines,
                buttons,
                high: said.at_least(at[1] + HIGH),
            });
        }
        every
    }

    /// The settings of the section that is shown, and below them what there is to say of the user's files, and of what draws.
    fn rows(
        &mut self,
        paint: &mut Paint<'_>,
        places: &mut Places,
        [left, top, wide, high]: [f64; 4],
        (look, seen, drawn_by): (&Look, &Seen, &str),
        has_keys: bool,
    ) {
        let title = SECTIONS.get(usize::from(self.section)).map_or("", |own| own.title);
        let name = paint.language.say(title);
        paint.cut(
            paint.style(Face::SansBold, 17.0),
            [left + ASIDE, top + 36.0, wide - 2.0 * ASIDE],
            name,
        );
        let control = left + wide - ASIDE - BACK - CONTROL;
        let room = (control - left - 2.0 * ASIDE).at_least(0.0);
        let every = self.laid(paint, room);
        // Of the user's files behind what lies in them, and of the plugin beside the title, where nothing goes away from
        // the pointer as it comes.
        let is_own = usize::from(self.section) < OWN;
        let has = |name: &str| every.iter().any(|own| own.row.name == name);
        // The button by which the theme is written into a file, where there is a folder for it.
        let button = (has("ui.theme") && look.folder.is_some()).then_some(HIGH + LINE);
        let said = if is_own {
            let drawn_by = Some(drawn_by).filter(|own| has("ui.renderer") && !own.is_empty());
            let mut said = files(paint, (look, drawn_by), wide - 2.0 * ASIDE);
            if has("ui.theme") {
                said.extend(of_the_theme(paint, look, wide - 2.0 * ASIDE));
            }
            said
        } else {
            let notes = notes(paint, seen, CONTROL + BACK);
            // One line of them as high as the title.
            let mut y = top + if notes.len() > 1 { 24.0 } else { 36.0 };
            for line in &notes {
                paint.words(paint.style(Face::Sans, 12.0), [control, y], line);
                y += LINE;
            }
            Vec::new()
        };
        let lines = said.iter().map(|_| LINE).sum::<f64>() + button.unwrap_or(0.0);
        let all = every.iter().map(|own| own.high + BETWEEN).sum::<f64>() + lines + ASIDE;
        let view = [left, top + TITLE, wide, (high - TITLE).at_least(0.0)];
        let mut y = view[1] - self.scroll.fit(all, view[3]);
        paint.within(view, |paint| {
            for own in &every {
                paint.rule(y - 0.5 * BETWEEN + 4.0, [left + ASIDE, left + wide - ASIDE]);
                self.row_at(paint, places, (view, [left + ASIDE, y, control]), own, has_keys);
                y += own.high + BETWEEN;
            }
            for (line, is_wrong) in &said {
                y += LINE;
                let style = if *is_wrong {
                    paint.style(Face::Sans, 12.0)
                } else {
                    paint.beside(Face::Sans, 12.0)
                };
                paint.cut(style, [left + ASIDE, y - 4.0, wide - 2.0 * ASIDE], line);
            }
            if button.is_some() {
                let name = paint.named("Write this theme into a file");
                let word_wide = paint.width(paint.style(Face::Sans, 12.0), &name);
                let place = [left + ASIDE, y + 8.0, 2.0f64.mul_add(WITHIN, word_wide), HIGH];
                let colour = key(paint, places, (view, place), Target::Export, false);
                word(paint, place, &name, colour);
            }
        });
        self.scroll.draw(paint, places, view);
    }

    /// A setting: what it is called and does from one place across on, and its control from another one.
    fn row_at(
        &mut self,
        paint: &mut Paint<'_>,
        places: &mut Places,
        (view, [left, top, control]): ([f64; 4], [f64; 3]),
        own: &Laid,
        has_keys: bool,
    ) {
        let theme = paint.theme;
        let name = paint.language.say(own.row.label);
        paint.cut(
            paint.style(Face::SansMedium, 13.0),
            [left, top + 13.0, control - left - ASIDE],
            name,
        );
        let mut y = top + 20.0;
        for line in &own.lines {
            y += LINE;
            paint.words(paint.beside(Face::Sans, 12.0), [left, y - 4.0], line);
        }
        let value = self.value(own.row.name);
        let is_chosen = |n: usize| match own.row.control {
            Control::Few(few) => value.as_str() == few.get(n).map(|(name, _)| *name),
            Control::Switch(_) => value.as_bool() == Some(n == 0),
            Control::Themes => value.as_str() == self.themes.get(n).map(|(name, _)| name.as_str()),
            Control::Number(_) => false,
        };
        for (n, (words, [x, y, wide, high])) in own.buttons.iter().enumerate() {
            let Ok(number) = u16::try_from(n) else { break };
            let place = [control + x, top + y, *wide, *high];
            let colour = key(
                paint,
                places,
                (view, place),
                Target::Pick(own.which, number),
                is_chosen(n),
            );
            word(paint, place, words, colour);
        }
        if let Control::Number(measure) = own.row.control {
            self.number(paint, places, (view, [control, top]), (own, measure, &value), has_keys);
        }
        if value != default_of(own.row.name) {
            let place = [control + CONTROL + BACK - 26.0, top + 1.0, 26.0, 26.0];
            let target = Target::Default(own.which);
            places.note_within(view, place, target);
            paint.button(place, places.touches(target));
            paint.turn([place[0] + 13.0, place[1] + 13.0], -1.0, theme.text);
        }
    }

    /// The field of a number between its two buttons.
    fn number(
        &mut self,
        paint: &mut Paint<'_>,
        places: &mut Places,
        (view, [left, top]): ([f64; 4], [f64; 2]),
        (own, measure, value): (&Laid, Measure, &Value),
        has_keys: bool,
    ) {
        const FIELD: f64 = 130.0;
        for (is_up, x, sign) in [(false, left, "\u{2212}"), (true, left + HIGH + FIELD + 2.0 * GAP, "+")] {
            let place = [x, top, HIGH, HIGH];
            let colour = key(paint, places, (view, place), Target::Nudge(own.which, is_up), false);
            let is_there = measure.next(value, is_up).is_some();
            word(paint, place, sign, if is_there { colour } else { paint.theme.rule });
        }
        let place = [left + HIGH + GAP, top, FIELD, HIGH];
        let target = Target::Entry(own.which);
        places.note_within(view, place, target);
        let is_own = self.writing.as_ref().is_some_and(|(which, _)| *which == own.which);
        let border = match (is_own, places.touches(target)[0]) {
            (true, _) => paint.theme.accent,
            (false, true) => paint.theme.text_secondary,
            (false, false) => paint.theme.rule,
        };
        paint.field(place, border);
        let text = measure.text(value, paint.language);
        let across = [place[0] + 10.0, place[0] + FIELD - 10.0];
        let style = paint.style(Face::Mono, 13.0);
        let mut still = Writing::default();
        let writing = match &mut self.writing {
            Some((_, writing)) if is_own => writing,
            _ => &mut still,
        };
        writing.draw(paint, (across, [top, top + HIGH], top + 18.5), (style, &text), has_keys);
    }
}

/// What a setting is at first.
fn default_of(name: &str) -> Value {
    let own = settings::number_of(name).and_then(|number| settings::SPECS.get(usize::from(number)));
    own.map_or_else(|| Settings::default().value(name), |spec| spec.written(spec.default))
}

/// What there is to say of the plugin, line by line: why it does not play by the settings, or that it goes by others until
/// the host has done something.
fn notes(paint: &mut Paint<'_>, seen: &Seen, room: f64) -> Vec<String> {
    let language = paint.language;
    let words = match seen.refused {
        Some(Refusal::Setting { name, .. }) => {
            let row = SECTIONS
                .iter()
                .flat_map(|section| section.rows)
                .find(|row| row.name == name);
            let label = row.map_or(name, |row| language.say(row.label));
            language.with("The plugin cannot play by the value of \u{201c}{1}\u{201d}.", &[label])
        }
        Some(Refusal::HostRate(_)) => language
            .say("The plugin cannot play at the host's sample rate.")
            .to_owned(),
        Some(Refusal::Memory) => language
            .say("There is no memory for all of these voices and operators.")
            .to_owned(),
        None if seen.waits() => {
            let words = "What has changed holds once the host has started the plugin anew.";
            language.say(words).to_owned()
        }
        None => return Vec::new(),
    };
    paint.lines(paint.style(Face::Sans, 12.0), room, &words)
}

/// What there is to say of what draws, where that is asked for, and of the user's files, line by line: where they lie, and
/// what is wrong with them, which stands out.
fn files(paint: &mut Paint<'_>, (look, drawn_by): (&Look, Option<&str>), room: f64) -> Vec<(String, bool)> {
    let style = paint.beside(Face::Sans, 12.0);
    let place = look.folder.as_ref().map(|folder| folder.display().to_string());
    let own = place.map(|place| paint.language.with("Your files lie in {1}.", &[&place]));
    let by = drawn_by.map(|by| paint.language.with("What draws this window: {1}", &[by]));
    let mut every: Vec<(String, bool)> = Vec::new();
    for (words, is_wrong) in by
        .iter()
        .chain(&own)
        .map(|own| (own, false))
        .chain(look.wrong.iter().map(|own| (own, true)))
    {
        every.extend(paint.lines(style, room, words).into_iter().map(|line| (line, is_wrong)));
    }
    every
}

/// What there is to say of the theme, in the same way: into which file it has been written, and, as what is wrong, which of
/// its colours are too little told from others, each by its name in that file.
fn of_the_theme(paint: &mut Paint<'_>, look: &Look, room: f64) -> Vec<(String, bool)> {
    let (language, style) = (paint.language, paint.beside(Face::Sans, 12.0));
    let mut every = Vec::new();
    if let Some(file) = &look.written {
        let words = "The theme has been written into {1}, by another name.";
        every.push((language.with(words, &[file]), false));
    }
    let shown = |ratio: f64| format!("{:.2}", (100.0 * ratio).floor() / 100.0);
    let low = look.low.iter().map(|own| {
        let ([fore, below], ratio, least) = (own.names, shown(own.ratio), number(own.least));
        language.with("{1} on {2} {3} ({4})", &[fore, below, ratio.as_str(), least.as_str()])
    });
    let low: Vec<String> = low.collect();
    if !low.is_empty() {
        let words = "Told apart too little in this theme, by the ratio of their light, with what it should be: {1}";
        every.push((language.with(words, &[&language.list(&low)]), true));
    }
    let mut lines = Vec::new();
    for (words, is_wrong) in &every {
        lines.extend(
            paint
                .lines(style, room, words)
                .into_iter()
                .map(|line| (line, *is_wrong)),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::sections::{Control, Measure, OWN, Row, SECTIONS, Section};
    use super::{ASIDE, BACK, CONTROL, LIST, WITHIN, default_of, is_own};
    use crate::inspector::tests::by_each_theme;
    use crate::overview::LEAST;
    use crate::paint::Paint;
    use crate::settings::Settings;
    use crate::text::Face;
    use crate::words::Language;
    use keptone_engine::configuration::{Configuration, Refusal};
    use keptone_host::plugin::Plugin;
    use keptone_model::json::Value;
    use keptone_model::settings::{self, Kind};

    /// The settings of a few sections.
    fn rows_of(sections: &[Section]) -> impl Iterator<Item = &'static Row> {
        sections.iter().flat_map(|section| section.rows)
    }

    #[test]
    fn every_setting_of_the_user_has_a_control_that_has_all_that_it_may_be() {
        let mut names = Vec::new();
        for row in rows_of(&SECTIONS[..OWN]) {
            assert!(is_own(row.name), "{}", row.name);
            names.push(row.name);
            let few = Settings::default().few(row.name);
            match row.control {
                Control::Few(own) => {
                    assert_eq!(own.len(), few.len(), "{}", row.name);
                    assert!(own.iter().all(|(name, _)| few.contains(name)), "{}", row.name);
                }
                Control::Themes | Control::Number(_) => assert!(few.is_empty(), "{}", row.name),
                Control::Switch(_) => assert!(default_of(row.name).as_bool().is_some(), "{}", row.name),
            }
            assert_ne!(default_of(row.name), Value::Null, "{}", row.name);
        }
        // But for the size, which an editor leaves by itself.
        let mut every = Settings::names();
        every.retain(|name| *name != "ui.size");
        names.sort_unstable();
        every.sort_unstable();
        assert_eq!(names, every);
    }

    #[test]
    fn every_setting_of_the_project_has_a_control_that_has_all_by_which_the_engine_plays() {
        let mut names = Vec::new();
        for row in rows_of(&SECTIONS[OWN..]) {
            assert!(!is_own(row.name), "{}", row.name);
            names.push(row.name);
            let number = settings::number_of(row.name).unwrap();
            let spec = settings::SPECS[usize::from(number)];
            let plays_by = |value: &Value| {
                let mut every = settings::Settings::new();
                assert!(every.set(number, spec.read(value).unwrap()), "{}", row.name);
                Configuration::new(&every, 48_000.0).is_ok()
            };
            match (row.control, spec.kind) {
                (Control::Few(own), Kind::Choice(few)) => {
                    for name in few {
                        let is_there = own.iter().any(|(own, _)| own == name);
                        let value = Value::String((*name).to_owned());
                        assert_eq!(plays_by(&value), is_there, "{} as {name}", row.name);
                    }
                    assert!(own.iter().all(|(name, _)| few.contains(name)), "{}", row.name);
                }
                (Control::Switch(_), Kind::Switch) => assert!([false, true].map(Value::Bool).iter().all(plays_by)),
                (Control::Number(measure), kind) => {
                    let is_whole = matches!(measure, Measure::Count | Measure::Whole);
                    assert_eq!(is_whole, matches!(kind, Kind::Count(_) | Kind::Seed), "{}", row.name);
                    assert!(is_whole || matches!(kind, Kind::Number(_)), "{}", row.name);
                }
                (control, kind) => panic!("{} is {kind:?} and has {control:?}", row.name),
            }
            assert!(plays_by(&default_of(row.name)), "{}", row.name);
        }
        // A part has no functions of its own yet that it could play by.
        let every = settings::SPECS.iter().map(|spec| spec.name);
        let mut every: Vec<&str> = every.filter(|name| *name != "part.function_source").collect();
        names.sort_unstable();
        every.sort_unstable();
        assert_eq!(names, every);
    }

    #[test]
    fn it_says_why_the_plugin_does_not_play_by_the_settings() {
        let view = Plugin::new().view().unwrap();
        let still = view.seen().clone();
        let mut other = still.clone();
        let count = settings::number_of("voice.count").unwrap();
        assert!(other.next.set(count, settings::Value::Integer(17)));
        let setting = |name| Refusal::Setting {
            name,
            value: settings::Value::Number(0.0),
        };
        let waits = "What has changed holds once the host has started the plugin anew.";
        let every = [
            (&still, None, ["", ""]),
            (
                &other,
                None,
                [waits, "変更は，ホストがプラグインを再開したときに反映されます．"],
            ),
            (
                &other,
                Some(Refusal::Memory),
                [
                    "There is no memory for all of these voices and operators.",
                    "すべてのボイスとオペレーターに必要なメモリを確保できません．",
                ],
            ),
            (
                &still,
                Some(Refusal::HostRate(0.0)),
                [
                    "The plugin cannot play at the host's sample rate.",
                    "ホストのサンプルレートでは演奏できません．",
                ],
            ),
            (
                &still,
                Some(setting("output.kernel_s")),
                [
                    "The plugin cannot play by the value of \u{201c}Reach of the output's filter\u{201d}.",
                    "「出力フィルターの長さ」の値では演奏できません．",
                ],
            ),
            (
                &still,
                Some(setting("part.function_source")),
                [
                    "The plugin cannot play by the value of \u{201c}part.function_source\u{201d}.",
                    "「part.function_source」の値では演奏できません．",
                ],
            ),
        ];
        by_each_theme(|paint| {
            let place = Language::ALL.iter().position(|own| *own == paint.language).unwrap();
            for (seen, refused, words) in &every {
                let mut seen = (*seen).clone();
                seen.refused = *refused;
                assert_eq!(super::notes(paint, &seen, 1e4).concat(), words[place]);
                // In as many lines as there have to be, for two of which there is room beside the title.
                assert_eq!(super::notes(paint, &seen, 200.0).len() > 1, !words[0].is_empty());
                assert!(super::notes(paint, &seen, CONTROL + BACK).len() <= 2);
            }
        });
    }

    #[test]
    fn every_name_finds_room_by_every_theme() {
        let fits = |paint: &mut Paint<'_>, (face, size): (Face, f64), words: &str, room: f64| {
            let long = paint.width(paint.style(face, size), words);
            assert!(long <= room, "{words}: {long} for {room}");
        };
        by_each_theme(|paint| {
            let language = paint.language;
            for heading in ["For every editor", "For this project"] {
                let heading = paint.named(heading);
                fits(paint, (Face::Sans, 11.0), &heading, LIST - 24.0);
            }
            for section in &SECTIONS {
                fits(paint, (Face::Sans, 13.0), language.say(section.title), LIST - 24.0);
                for row in section.rows {
                    // Beside the control in the least window that a host is asked for.
                    let room = LEAST[0] - LIST - CONTROL - BACK - 3.0 * ASIDE - 1.0;
                    fits(paint, (Face::SansMedium, 13.0), language.say(row.label), room);
                    let buttons: Vec<&str> = match row.control {
                        Control::Few(own) => own.iter().map(|(_, name)| *name).collect(),
                        Control::Switch(own) => own.to_vec(),
                        Control::Themes | Control::Number(_) => Vec::new(),
                    };
                    for name in buttons {
                        let name = paint.named(name);
                        fits(paint, (Face::Sans, 12.0), &name, CONTROL - 2.0 * WITHIN);
                    }
                }
            }
        });
    }
}
