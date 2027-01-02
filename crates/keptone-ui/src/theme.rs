// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What gives the editor its colours, its lengths, its faces and some of its manners (docs/UI.md §6b): a theme, read from a
//! file, which the built-in ones are as well.

use keptone_model::json::{self, Number, Object, Value};
use keptone_render::colour::Colour;

use crate::members::{Error, Named, Part, Whole, one_of};
use crate::text::{Cut, Face, Weight};

/// The built-in themes: the name of each, and the files of its dark variant and of its light one.
const BUILT_IN: [(&str, [&[u8]; 2]); 3] = [
    (
        "membrane",
        [
            include_bytes!("../../../assets/themes/membrane.keptone-theme"),
            include_bytes!("../../../assets/themes/membrane-light.keptone-theme"),
        ],
    ),
    (
        "city-night",
        [
            include_bytes!("../../../assets/themes/city-night.keptone-theme"),
            include_bytes!("../../../assets/themes/city-night-light.keptone-theme"),
        ],
    ),
    (
        "ideal-compute",
        [
            include_bytes!("../../../assets/themes/ideal-compute.keptone-theme"),
            include_bytes!("../../../assets/themes/ideal-compute-light.keptone-theme"),
        ],
    ),
];

/// Whether light stands on dark or the other way round.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Variant {
    /// Light on dark.
    #[default]
    Dark,
    /// Dark on light.
    Light,
}

impl Named for Variant {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Dark, "dark"), (Self::Light, "light")];
}

/// A family of letters that the editor has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Family {
    /// IBM Plex Sans.
    #[default]
    PlexSans,
    /// IBM Plex Sans JP.
    PlexSansJp,
    /// IBM Plex Mono.
    PlexMono,
    /// Manrope.
    Manrope,
    /// DM Mono.
    DmMono,
    /// Space Grotesk.
    SpaceGrotesk,
    /// The mono of `JetBrains`.
    JetBrainsMono,
}

impl Named for Family {
    const ALL: &'static [(Self, &'static str)] = &[
        (Self::PlexSans, "IBM Plex Sans"),
        (Self::PlexSansJp, "IBM Plex Sans JP"),
        (Self::PlexMono, "IBM Plex Mono"),
        (Self::Manrope, "Manrope"),
        (Self::DmMono, "DM Mono"),
        (Self::SpaceGrotesk, "Space Grotesk"),
        (Self::JetBrainsMono, "JetBrains Mono"),
    ];
}

/// How the names of values are written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Labels {
    /// In capitals.
    #[default]
    Upper,
    /// As they are.
    AsWritten,
}

impl Named for Labels {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Upper, "upper"), (Self::AsWritten, "as-written")];
}

/// What lies behind the graph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Backdrop {
    /// Nothing.
    #[default]
    Plain,
    /// Dots at the corners of a grid.
    Dots,
    /// The roofs of a town along its lower edge.
    Skyline,
}

impl Named for Backdrop {
    const ALL: &'static [(Self, &'static str)] =
        &[(Self::Plain, "plain"), (Self::Dots, "dots"), (Self::Skyline, "skyline")];
}

/// How many figures a loop's gain has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Numbers {
    /// As many as are read at a glance.
    #[default]
    Compact,
    /// As many as binary64 holds.
    Full,
}

impl Named for Numbers {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Compact, "compact"), (Self::Full, "full")];
}

/// How a level that sounds is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Meters {
    /// By a bar that reaches as far.
    #[default]
    Bar,
    /// By a dot that lies there.
    Dot,
}

impl Named for Meters {
    const ALL: &'static [(Self, &'static str)] = &[(Self::Bar, "bar"), (Self::Dot, "dot")];
}

/// What a theme says, in light and in logical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// What it is known by, together with its variant.
    pub name: String,
    /// What it is called where a user chooses one.
    pub title: String,
    /// Which of the two it is that go by its name.
    pub variant: Variant,
    /// Below everything.
    pub ground: Colour,
    /// Below the header and the strips.
    pub panel: Colour,
    /// Below a button.
    pub raised: Colour,
    /// Below a value or a plot.
    pub field: Colour,
    /// Below the graph.
    pub canvas: Colour,
    /// Between them.
    pub rule: Colour,
    /// What is read first.
    pub text: Colour,
    /// What stands beside it.
    pub text_secondary: Colour,
    /// The one colour that stands out.
    pub accent: Colour,
    /// What is written on it.
    pub accent_ink: Colour,
    /// A modulation.
    pub edge: Colour,
    /// The voice's output.
    pub bus: Colour,
    /// A carrier, and the line about it.
    pub carrier: [Colour; 2],
    /// A modulator, and the line about it.
    pub modulator: [Colour; 2],
    /// Below the row of what is selected.
    pub row_selected: Colour,
    /// What lies between two curves of a plot.
    pub plot_fill: Colour,
    /// The operators, OP1 first.
    pub operators: [Colour; 6],
    /// The radius of a field's corners, and of a node's.
    pub radius: [f64; 2],
    /// How wide a line is, and one that stands out.
    pub stroke: [f64; 2],
    /// The families of its words and of its figures.
    pub families: [Family; 2],
    /// How the names of values are written.
    pub labels: Labels,
    /// What lies behind the graph.
    pub backdrop: Backdrop,
    /// How many figures a loop's gain has.
    pub numbers: Numbers,
    /// How a level that sounds is shown.
    pub meters: Meters,
    /// What its file has beside these, which is written again: the object that has it, the name and the value.
    rest: Vec<(&'static str, String, Value)>,
}

/// The names of the members that a file has, but for those that a theme fills in by itself.
const WHOLE: [&str; 9] = [
    "format", "name", "title", "variant", "base", "colors", "geometry", "type", "style",
];

impl Theme {
    /// A built-in theme, none where there is none of the name.
    ///
    /// # Panics
    ///
    /// Not for the files that are bundled, all of which a test reads.
    #[must_use]
    pub fn built_in(name: &str, variant: Variant) -> Option<Self> {
        let (_, files) = BUILT_IN.iter().find(|(own, _)| *own == name)?;
        let file = files[usize::from(variant == Variant::Light)];
        let (theme, _) = Self::read(file, name).expect("the themes are bundled as they were tested");
        Some(theme)
    }

    /// The names of the built-in themes.
    pub fn names() -> impl Iterator<Item = &'static str> {
        BUILT_IN.iter().map(|(name, _)| *name)
    }

    /// The built-in theme by which an editor is drawn first.
    ///
    /// # Panics
    ///
    /// Not for the files that are bundled.
    #[must_use]
    pub fn membrane() -> Self {
        Self::built_in("membrane", Variant::Dark).expect("one of the built-in themes")
    }

    /// The theme of a file, which has a name that it goes by where it gives none itself; and the members of the file that no
    /// theme has, as JSON Pointers, which are kept with it. What the file leaves out is as in the built-in theme that it
    /// names as its `base`. A byte order mark at its start is passed over, as a state's is.
    ///
    /// # Errors
    ///
    /// Where the file is no JSON of the subset that [`keptone_model::json`] reads, has a value of another kind or beyond
    /// its range, or leaves out something and has no `base`.
    pub fn read(file: &[u8], name: &str) -> Result<(Self, Vec<String>), Error> {
        let whole = Whole::read(file)?;
        let whole = whole.part();
        whole.member("format", "1, the only format that there is", |value| {
            value.as_u64().filter(|format| *format == 1)
        })?;
        let variant = whole.member("variant", "`dark` or `light`", one_of)?;
        let base = whole.member("base", "the name of a built-in theme", |value| {
            Self::built_in(value.as_str()?, variant.unwrap_or_default())
        })?;
        let goes_by_another = base.is_some();
        let mut theme = base.unwrap_or_else(Self::blank);
        let text = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        theme.name = whole.member("name", "a text", text)?.unwrap_or_else(|| name.to_owned());
        theme.title = whole
            .member("title", "a text", text)?
            .unwrap_or_else(|| theme.name.clone());
        theme.variant = variant.unwrap_or(theme.variant);
        theme.rest.clear();
        let parts = [
            whole.part("colors")?,
            whole.part("geometry")?,
            whole.part("type")?,
            whole.part("style")?,
        ];
        theme.fill(&parts, goes_by_another)?;
        let mut others = Vec::new();
        for part in [&whole].into_iter().chain(&parts) {
            for (name, value) in part.members() {
                if !Self::has(part.name(), name) {
                    others.push(part.pointer(name));
                    theme.rest.push((part.name(), name.to_owned(), value.clone()));
                }
            }
        }
        Ok((theme, others))
    }

    /// Takes what the objects within a file say.
    fn fill(&mut self, [colours, geometry, faces, style]: &[Part<'_>; 4], goes_by_another: bool) -> Result<(), Error> {
        for place in self.colours() {
            colours.fill(
                place,
                goes_by_another,
                "a colour, as #RRGGBB or #RRGGBBAA has it",
                colour,
            )?;
        }
        let hues = |value: &Value| {
            let hues: Option<Vec<Colour>> = value.as_array()?.iter().map(colour).collect();
            hues?.try_into().ok()
        };
        colours.fill(
            ("operators", &mut self.operators),
            goes_by_another,
            "six colours, as #RRGGBB or #RRGGBBAA has one",
            hues,
        )?;
        if self.ground.0[3] < 1.0 {
            return Err(colours.wrong("ground", "lets something through, where nothing lies below it"));
        }
        for place in self.lengths() {
            geometry.fill(
                place,
                goes_by_another,
                "a length, of 0 logical pixels or more",
                |value| value.as_f64().filter(|length| (0.0..=f64::MAX).contains(length)),
            )?;
        }
        let [words, figures] = &mut self.families;
        faces.fill(("ui", words), goes_by_another, "one of the bundled families", one_of)?;
        faces.fill(
            ("numerals", figures),
            goes_by_another,
            "one of the bundled families",
            one_of,
        )?;
        let kind = "one that there is";
        style.fill(("labels", &mut self.labels), goes_by_another, kind, one_of)?;
        style.fill(("canvas", &mut self.backdrop), goes_by_another, kind, one_of)?;
        style.fill(("numbers", &mut self.numbers), goes_by_another, kind, one_of)?;
        style.fill(("meters", &mut self.meters), goes_by_another, kind, one_of)
    }

    /// Which font a face is.
    #[must_use]
    pub const fn cut(&self, face: Face) -> Cut {
        let [words, figures] = self.families;
        let (family, weight) = match face {
            Face::Sans => (words, Weight::Regular),
            Face::SansMedium => (words, Weight::Medium),
            Face::SansBold => (words, Weight::Bold),
            Face::Mono => (figures, Weight::Regular),
            Face::MonoMedium => (figures, Weight::Medium),
        };
        Cut { family, weight }
    }

    /// The text of its file, which says all of it, with what it was read with beside that.
    #[must_use]
    pub fn write(&self) -> String {
        let text = |text: &str| Value::String(text.to_owned());
        let mut own = self.clone();
        let mut colours = Object::new();
        for (name, colour) in own.colours() {
            colours.push(name, text(&hash(*colour)));
        }
        let operators = own.operators.iter().map(|colour| text(&hash(*colour)));
        colours.push("operators", Value::Array(operators.collect()));
        let mut geometry = Object::new();
        for (name, length) in own.lengths() {
            geometry.push(name, Number::from_f64(*length).map_or(Value::Null, Value::Number));
        }
        let mut faces = Object::new();
        faces.push("ui", text(self.families[0].name()));
        faces.push("numerals", text(self.families[1].name()));
        let mut style = Object::new();
        style.push("labels", text(self.labels.name()));
        style.push("canvas", text(self.backdrop.name()));
        style.push("numbers", text(self.numbers.name()));
        style.push("meters", text(self.meters.name()));
        let mut whole = Object::new();
        whole.push("format", Value::Number(Number::from_u64(1)));
        whole.push("name", text(&self.name));
        whole.push("title", text(&self.title));
        whole.push("variant", text(self.variant.name()));
        for (name, mut object) in [
            ("colors", colours),
            ("geometry", geometry),
            ("type", faces),
            ("style", style),
        ] {
            self.add_rest(name, &mut object);
            whole.push(name, Value::Object(object));
        }
        self.add_rest("", &mut whole);
        json::write(&Value::Object(whole))
    }

    fn add_rest(&self, part: &str, object: &mut Object) {
        for (_, name, value) in self.rest.iter().filter(|(own, ..)| *own == part) {
            object.push(name.clone(), value.clone());
        }
    }

    /// Each colour but the operators', by its name in a file.
    fn colours(&mut self) -> [(&'static str, &mut Colour); 18] {
        let [carrier, about_a_carrier] = &mut self.carrier;
        let [modulator, about_a_modulator] = &mut self.modulator;
        [
            ("ground", &mut self.ground),
            ("panel", &mut self.panel),
            ("panel_raised", &mut self.raised),
            ("field", &mut self.field),
            ("canvas", &mut self.canvas),
            ("rule", &mut self.rule),
            ("text", &mut self.text),
            ("text_secondary", &mut self.text_secondary),
            ("accent", &mut self.accent),
            ("accent_ink", &mut self.accent_ink),
            ("edge", &mut self.edge),
            ("bus", &mut self.bus),
            ("node_carrier_fill", carrier),
            ("node_modulator_fill", modulator),
            ("node_carrier_border", about_a_carrier),
            ("node_modulator_border", about_a_modulator),
            ("row_selected", &mut self.row_selected),
            ("plot_fill", &mut self.plot_fill),
        ]
    }

    /// Each length by its name in a file.
    fn lengths(&mut self) -> [(&'static str, &mut f64); 4] {
        let ([radius, of_a_node], [stroke, strong]) = (&mut self.radius, &mut self.stroke);
        [
            ("radius", radius),
            ("node_radius", of_a_node),
            ("stroke", stroke),
            ("stroke_strong", strong),
        ]
    }

    /// Whether a theme has a member of an object of its file.
    fn has(part: &str, name: &str) -> bool {
        let mut own = Self::blank();
        match part {
            "colors" => name == "operators" || own.colours().iter().any(|(own, _)| *own == name),
            "geometry" => own.lengths().iter().any(|(own, _)| *own == name),
            "type" => ["ui", "numerals"].contains(&name),
            "style" => ["labels", "canvas", "numbers", "meters"].contains(&name),
            _ => WHOLE.contains(&name),
        }
    }

    /// One that says nothing yet.
    fn blank() -> Self {
        let none = Colour::CLEAR;
        Self {
            name: String::new(),
            title: String::new(),
            variant: Variant::Dark,
            ground: none,
            panel: none,
            raised: none,
            field: none,
            canvas: none,
            rule: none,
            text: none,
            text_secondary: none,
            accent: none,
            accent_ink: none,
            edge: none,
            bus: none,
            carrier: [none; 2],
            modulator: [none; 2],
            row_selected: none,
            plot_fill: none,
            operators: [none; 6],
            radius: [0.0; 2],
            stroke: [0.0; 2],
            families: [Family::PlexSans; 2],
            labels: Labels::Upper,
            backdrop: Backdrop::Plain,
            numbers: Numbers::Compact,
            meters: Meters::Bar,
            rest: Vec::new(),
        }
    }
}

/// A colour as `#RRGGBB` has it, or with its opacity as `#RRGGBBAA` does.
fn colour(value: &Value) -> Option<Colour> {
    let digits = value.as_str()?.strip_prefix('#')?;
    let is_one = [6, 8].contains(&digits.len()) && digits.bytes().all(|digit| digit.is_ascii_hexdigit());
    let code = |n: usize| u8::from_str_radix(digits.get(2 * n..2 * n + 2)?, 16).ok();
    let codes = is_one.then_some([code(0), code(1), code(2)])?;
    let [Some(red), Some(green), Some(blue)] = codes else {
        return None;
    };
    let opacity = if digits.len() == 8 { code(3)? } else { u8::MAX };
    Some(Colour::of_srgb([red, green, blue], f32::from(opacity) / 255.0))
}

/// The same the other way round.
fn hash(colour: Colour) -> String {
    let [red, green, blue, opacity] = colour.srgb();
    let opacity = if opacity == u8::MAX {
        String::new()
    } else {
        format!("{opacity:02X}")
    };
    format!("#{red:02X}{green:02X}{blue:02X}{opacity}")
}
