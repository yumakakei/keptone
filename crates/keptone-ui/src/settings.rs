// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a user has set for every editor, whatever the project (docs/DESIGN.md §7.6): each setting by its name, as the file has
//! it, and what it is until the user says something else.

use keptone_model::json::{Number, Object, Value};
use keptone_render::outline::Stripes;

use crate::alive::Activity;
use crate::members::{Error, Named, Whole};
use crate::overview::{Docks, Keyboard, SIZE, Twice};
use crate::plot::{Axis, Times, Until};
use crate::spectrum::{Extent, Floor};
use crate::text::Hinting;
use crate::theme::Variant;
use crate::thread::Renderer;
use crate::words::Language;

/// What a file has a setting by.
trait Field {
    /// Takes a value of a file's, and says whether it is one that the setting has.
    fn take(&mut self, value: &Value) -> bool;

    /// The value as a file has it.
    fn give(&self) -> Value;

    /// What it may be, for whoever has written something else.
    fn may_be(&self) -> String;

    /// The names of all that it may be, where there are a few.
    fn few(&self) -> Vec<&'static str> {
        Vec::new()
    }
}

impl<T: Named> Field for T {
    fn take(&mut self, value: &Value) -> bool {
        value.as_str().and_then(T::of).map(|own| *self = own).is_some()
    }

    fn give(&self) -> Value {
        Value::String(self.name().to_owned())
    }

    fn may_be(&self) -> String {
        let every: Vec<String> = T::ALL.iter().map(|(_, name)| format!("`{name}`")).collect();
        format!("one of {}", every.join(", "))
    }

    fn few(&self) -> Vec<&'static str> {
        T::ALL.iter().map(|(_, name)| *name).collect()
    }
}

/// One that is on or off.
impl Field for bool {
    fn take(&mut self, value: &Value) -> bool {
        value.as_bool().map(|own| *self = own).is_some()
    }

    fn give(&self) -> Value {
        Value::Bool(*self)
    }

    fn may_be(&self) -> String {
        "`true` or `false`".to_owned()
    }
}

/// A text of a letter or more.
impl Field for String {
    fn take(&mut self, value: &Value) -> bool {
        let own = value.as_str().filter(|text| !text.is_empty());
        own.map(|text| text.clone_into(self)).is_some()
    }

    fn give(&self) -> Value {
        Value::String(self.clone())
    }

    fn may_be(&self) -> String {
        "a text".to_owned()
    }
}

/// What a bound is called that there is not.
const UNLIMITED: &str = "unlimited";

/// A bound above 0, or none.
impl Field for Option<f64> {
    fn take(&mut self, value: &Value) -> bool {
        let (is_none, number) = (value.as_str() == Some(UNLIMITED), above_0(value));
        if is_none || number.is_some() {
            *self = number;
        }
        is_none || number.is_some()
    }

    fn give(&self) -> Value {
        self.map_or_else(|| Value::String(UNLIMITED.to_owned()), number)
    }

    fn may_be(&self) -> String {
        format!("a number above 0, or `{UNLIMITED}`")
    }
}

/// A number that a length or a size may be.
fn above_0(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| *number > 0.0 && *number <= f64::MAX)
}

fn number(number: f64) -> Value {
    Number::from_f64(number).map_or(Value::Null, Value::Number)
}

/// How many times something is there.
impl Field for f64 {
    fn take(&mut self, value: &Value) -> bool {
        above_0(value).map(|own| *self = own).is_some()
    }

    fn give(&self) -> Value {
        number(*self)
    }

    fn may_be(&self) -> String {
        "a number above 0".to_owned()
    }
}

/// A level below another one, in decibels.
impl Field for Floor {
    fn take(&mut self, value: &Value) -> bool {
        let own = value.as_f64().filter(|number| *number < 0.0 && *number >= f64::MIN);
        own.map(|own| self.0 = own).is_some()
    }

    fn give(&self) -> Value {
        number(self.0)
    }

    fn may_be(&self) -> String {
        "a number below 0".to_owned()
    }
}

/// What the time is called at which a key is let go once the envelope has come to its third level.
const SUSTAIN: &str = "sustain";

/// So many seconds, or that time.
impl Field for Until {
    fn take(&mut self, value: &Value) -> bool {
        let is_sustain = value.as_str() == Some(SUSTAIN);
        let seconds = value.as_f64().filter(|number| *number >= 0.0 && *number <= f64::MAX);
        if is_sustain || seconds.is_some() {
            self.0 = seconds;
        }
        is_sustain || seconds.is_some()
    }

    fn give(&self) -> Value {
        self.0.map_or_else(|| Value::String(SUSTAIN.to_owned()), number)
    }

    fn may_be(&self) -> String {
        format!("a number of 0 or more, or `{SUSTAIN}`")
    }
}

/// How far something goes across and down.
impl Field for [f64; 2] {
    fn take(&mut self, value: &Value) -> bool {
        let sides = value
            .as_array()
            .map(|sides| sides.iter().map(above_0).collect::<Option<Vec<f64>>>());
        let own = sides.flatten().and_then(|sides| sides.try_into().ok());
        own.map(|own| *self = own).is_some()
    }

    fn give(&self) -> Value {
        Value::Array(self.map(number).into())
    }

    fn may_be(&self) -> String {
        "two numbers above 0".to_owned()
    }
}

/// The one that a user has said, or none, where it is the system's.
impl Named for Option<Language> {
    const ALL: &'static [(Self, &'static str)] = &[
        (None, "auto"),
        (Some(Language::English), "en"),
        (Some(Language::Japanese), "ja"),
    ];
}

/// The same of the two variants.
impl Named for Option<Variant> {
    const ALL: &'static [(Self, &'static str)] = &[
        (None, "auto"),
        (Some(Variant::Dark), "dark"),
        (Some(Variant::Light), "light"),
    ];
}

impl Named for Activity {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Latest, "latest"), (Self::Max, "max"), (Self::Off, "off")];
}

impl Named for Keyboard {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Editing, "editing"), (Self::Editor, "editor")];
}

impl Named for Twice {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Panel, "panel"), (Self::Inspector, "inspector")];
}

impl Named for Axis {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Root, "sqrt"), (Self::Linear, "linear")];
}

impl Named for Renderer {
    const ALL: &'static [(Self, &'static str)] = &[
        (Self::Automatic, "auto"),
        (Self::Processor, "cpu"),
        (Self::Graphics, "gpu"),
    ];
}

impl Named for Hinting {
    const ALL: &'static [(Self, &'static str)] =
        &[(Self::None, "none"), (Self::Slight, "slight"), (Self::Full, "full")];
}

impl Named for Stripes {
    const ALL: &'static [(Self, &'static str)] = &[
        (Self::None, "none"),
        (Self::Rgb, "rgb"),
        (Self::Bgr, "bgr"),
        (Self::VerticalRgb, "vrgb"),
        (Self::VerticalBgr, "vbgr"),
    ];
}

/// All of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// `ui.theme`: the name of the theme.
    pub theme: String,
    /// `ui.variant`: which of the two it is that go by its name, none where that is the system's word.
    pub variant: Option<Variant>,
    /// `ui.renderer`: what draws, from when the first editor of a process opens until the last one has closed.
    pub renderer: Renderer,
    /// `ui.frame_rate`: the most frames a second, where there is a bound but the display's own.
    pub frame_rate: Option<f64>,
    /// `ui.text.hinting`: how far letters are moved to the display's pixels.
    pub hinting: Hinting,
    /// `ui.text.subpixel`: how the stripes of colour lie in the display's pixels, where letters are to go by them.
    pub stripes: Stripes,
    /// `ui.language`: what the editor speaks, where that is not the system's language.
    pub language: Option<Language>,
    /// `ui.scale`: how many times as large as the system has things everything is.
    pub scale: f64,
    /// `ui.size`: how large an editor is that opens first, in logical pixels: as the one that was closed last.
    pub size: [f64; 2],
    /// `ui.activity`: whose loudness is shown while notes sound.
    pub activity: Activity,
    /// `ui.eg_plot.hold` and `ui.eg_plot.time`: how the plots of the envelopes have the time.
    pub times: Times,
    /// `ui.scope.periods`: how many periods of the newest note the scope shows, and a second at the most.
    pub scope_periods: f64,
    /// `ui.spectrum.periods`, `ui.spectrum.harmonics` and `ui.spectrum.floor_db`: what the spectrum shows.
    pub spectrum: Extent,
    /// `ui.inspector.docked` and `ui.node_double_click`: what the inspector is there for.
    pub docks: Docks,
    /// `ui.keyboard_focus`: when the editor has the keyboard.
    pub keyboard: Keyboard,
    /// `ui.algorithm_preview_sound`: whether the patch plays an algorithm as soon as the user is at it in the list of them.
    pub is_tried: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "membrane".to_owned(),
            variant: Some(Variant::Dark),
            renderer: Renderer::default(),
            frame_rate: None,
            hinting: Hinting::default(),
            stripes: Stripes::default(),
            language: None,
            scale: 1.0,
            size: SIZE,
            activity: Activity::default(),
            times: Times::default(),
            scope_periods: 2.0,
            spectrum: Extent::default(),
            docks: Docks::default(),
            keyboard: Keyboard::default(),
            is_tried: false,
        }
    }
}

impl Settings {
    /// Each by its name.
    fn every(&mut self) -> [(&'static str, &mut dyn Field); 20] {
        [
            ("ui.theme", &mut self.theme),
            ("ui.variant", &mut self.variant),
            ("ui.renderer", &mut self.renderer),
            ("ui.frame_rate", &mut self.frame_rate),
            ("ui.text.hinting", &mut self.hinting),
            ("ui.text.subpixel", &mut self.stripes),
            ("ui.language", &mut self.language),
            ("ui.scale", &mut self.scale),
            ("ui.size", &mut self.size),
            ("ui.activity", &mut self.activity),
            ("ui.eg_plot.hold", &mut self.times.until),
            ("ui.eg_plot.time", &mut self.times.axis),
            ("ui.scope.periods", &mut self.scope_periods),
            ("ui.spectrum.periods", &mut self.spectrum.periods),
            ("ui.spectrum.harmonics", &mut self.spectrum.harmonics),
            ("ui.spectrum.floor_db", &mut self.spectrum.floor),
            ("ui.inspector.docked", &mut self.docks.is_docked),
            ("ui.node_double_click", &mut self.docks.twice),
            ("ui.keyboard_focus", &mut self.keyboard),
            ("ui.algorithm_preview_sound", &mut self.is_tried),
        ]
    }

    /// The names of all of them.
    #[must_use]
    pub fn names() -> Vec<&'static str> {
        Self::default().every().into_iter().map(|(name, _)| name).collect()
    }

    /// Something of the one of a name, where there is one.
    fn of<T>(&mut self, name: &str, with: impl FnOnce(&mut dyn Field) -> T) -> Option<T> {
        let mut every = self.every().into_iter();
        every.find(|(own, _)| *own == name).map(|(_, field)| with(field))
    }

    /// What the one of a name is, as a file has it: null where there is none.
    #[must_use]
    pub fn value(&self, name: &str) -> Value {
        self.clone().of(name, |field| field.give()).unwrap_or(Value::Null)
    }

    /// Gives the one of a name a value, and says whether that is one of its own.
    pub fn set(&mut self, name: &str, value: &Value) -> bool {
        self.of(name, |field| field.take(value)).unwrap_or_default()
    }

    /// The names of all that the one of a name may be, where there are a few.
    #[must_use]
    pub fn few(&self, name: &str) -> Vec<&'static str> {
        self.clone().of(name, |field| field.few()).unwrap_or_default()
    }

    /// Those that a file has, each of the others at its default, and what is wrong with it: a value that its setting does
    /// not have leaves that at its default as well.
    ///
    /// # Errors
    ///
    /// Where the file is no object of the JSON subset that [`keptone_model::json`] reads.
    pub fn read(file: &[u8]) -> Result<(Self, Vec<Error>), Error> {
        let whole = Whole::read(file)?;
        let (mut own, mut wrong) = (Self::default(), Vec::new());
        for (name, field) in own.every() {
            if whole.members().any(|(own, value)| own == name && !field.take(value)) {
                wrong.push(whole.part().wrong(name, format!("not {}", field.may_be())));
            }
        }
        Ok((own, wrong))
    }

    /// What a file that has these members is to have once these settings have come into the place of others: only what the two
    /// have otherwise is another one's, or goes where it is what it would be without. The rest stays as somebody has it,
    /// what no setting has among it.
    #[must_use]
    pub fn put_into<'a>(&self, members: impl Iterator<Item = (&'a str, &'a Value)>, before: &Self) -> Object {
        let (mut own, mut before, mut default) = (self.clone(), before.clone(), Self::default());
        let every = own.every().into_iter().zip(before.every()).zip(default.every());
        let mut changed: Vec<(&str, Option<Value>)> = every
            .filter_map(|(((name, own), (_, before)), (_, default))| {
                let (own, before, default) = (own.give(), before.give(), default.give());
                (own != before).then(|| (name, Some(own).filter(|own| *own != default)))
            })
            .collect();
        let mut put = Object::new();
        for (name, value) in members {
            match changed.iter().position(|(changed, _)| *changed == name) {
                Some(place) => {
                    if let Some(own) = changed.remove(place).1 {
                        put.push(name, own);
                    }
                }
                None => put.push(name, value.clone()),
            }
        }
        // What the file has not had yet comes last.
        for (name, own) in changed {
            if let Some(own) = own {
                put.push(name, own);
            }
        }
        put
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;
    use crate::alive::Activity;
    use crate::overview::{Docks, Keyboard, Twice};
    use crate::plot::{Axis, Times, Until};
    use crate::spectrum::{Extent, Floor};
    use crate::text::Hinting;
    use crate::theme::Variant;
    use crate::thread::Renderer;
    use crate::words::Language;
    use keptone_model::json::Value;
    use keptone_render::outline::Stripes;

    #[test]
    fn each_takes_any_of_its_values_in_the_place_of_any_other_and_nothing_else() {
        let others = Settings {
            theme: "city-night".to_owned(),
            variant: Some(Variant::Light),
            renderer: Renderer::Processor,
            frame_rate: Some(60.0),
            hinting: Hinting::Full,
            stripes: Stripes::Bgr,
            language: Some(Language::Japanese),
            scale: 1.5,
            size: [900.0, 600.5],
            activity: Activity::Max,
            times: Times {
                until: Until(None),
                axis: Axis::Linear,
            },
            scope_periods: 3.5,
            spectrum: Extent {
                periods: 24.0,
                harmonics: 12.5,
                floor: Floor(-60.0),
            },
            docks: Docks {
                is_docked: false,
                twice: Twice::Inspector,
            },
            keyboard: Keyboard::Editor,
            is_tried: true,
        };
        for (from, to) in [(Settings::default(), others.clone()), (others, Settings::default())] {
            let (mut own, mut to) = (from, to);
            for ((name, own), (_, to)) in own.every().into_iter().zip(to.every()) {
                let before = own.give();
                assert!(before != to.give() && !own.take(&Value::Null), "{name}");
                let is_one = matches!(before, Value::Bool(_));
                assert_eq!(own.take(&Value::Bool(true)), is_one, "{name}");
                assert!(own.take(&before), "{name}");
                assert_eq!(own.give(), before, "{name}");
                assert!(own.take(&to.give()), "{name}");
                assert_eq!(own.give(), to.give(), "{name}");
            }
            assert_eq!(own, to);
        }
    }
}
