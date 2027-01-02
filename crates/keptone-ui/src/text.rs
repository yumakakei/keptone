// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The editor's text (docs/DESIGN.md §8.5): letters from the bundled fonts, set one
//! after another by the fonts' own advances, each as a mask that is worked out once.
//!
//! Sizes and places are in pixels of the display. A letter lies at the nearest
//! quarter of a pixel along its line, and the line on whole pixels. An advance is the
//! font's for the size, whatever is done to the outlines, so that a line is as long
//! however its letters are hinted.

use core::sync::atomic::{AtomicU64, Ordering};
use keptone_render::colour::Colour;
use keptone_render::outline::{Outline, Stripes};
use keptone_render::scene::{Masks, Placed, Scene};
use skrifa::instance::{Location, LocationRef, Size};
use skrifa::outline::{DrawSettings, Engine, GlyphStyles, HintingInstance, HintingOptions, OutlinePen, SmoothMode};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use std::collections::{BTreeSet, HashMap};
use std::fmt;

use crate::theme::Family;

/// A face of the editor's text, for which a theme has a family ([`Theme::cut`]).
///
/// [`Theme::cut`]: crate::theme::Theme::cut
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    /// That of words.
    Sans,
    /// The same, heavier.
    SansMedium,
    /// The same, bold.
    SansBold,
    /// That of figures.
    Mono,
    /// The same, heavier.
    MonoMedium,
}

/// How heavy a font is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    /// 400.
    Regular,
    /// 500.
    Medium,
    /// 600.
    Bold,
}

/// A family at a weight. What it has no letter for is taken from IBM Plex Mono first, for a family of letters that are all
/// as wide as one another, then from IBM Plex Sans, each at that weight, and from IBM Plex Sans JP at last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cut {
    /// The family.
    pub family: Family,
    /// How heavy it is, where the family has a font of that weight, or as heavy as its next one.
    pub weight: Weight,
}

impl Cut {
    /// The font's file, and how heavy it is to be where that has every weight.
    fn file(self) -> (&'static [u8], f32) {
        const PLEX_SANS: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexSans[wdth,wght].ttf");
        const PLEX_SANS_JP: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexSansJP-Regular.ttf");
        const PLEX_MONO: [&[u8]; 2] = [
            include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf"),
            include_bytes!("../../../assets/fonts/IBMPlexMono-Medium.ttf"),
        ];
        const MANROPE: &[u8] = include_bytes!("../../../assets/fonts/Manrope[wght].ttf");
        const DM_MONO: [&[u8]; 2] = [
            include_bytes!("../../../assets/fonts/DMMono-Regular.ttf"),
            include_bytes!("../../../assets/fonts/DMMono-Medium.ttf"),
        ];
        const SPACE_GROTESK: &[u8] = include_bytes!("../../../assets/fonts/SpaceGrotesk[wght].ttf");
        const JETBRAINS_MONO: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono[wght].ttf");
        let [regular, medium] = match self.family {
            Family::PlexSans => [PLEX_SANS; 2],
            Family::PlexSansJp => [PLEX_SANS_JP; 2],
            Family::PlexMono => PLEX_MONO,
            Family::Manrope => [MANROPE; 2],
            Family::DmMono => DM_MONO,
            Family::SpaceGrotesk => [SPACE_GROTESK; 2],
            Family::JetBrainsMono => [JETBRAINS_MONO; 2],
        };
        match self.weight {
            Weight::Regular => (regular, 400.0),
            Weight::Medium => (medium, 500.0),
            Weight::Bold => (medium, 600.0),
        }
    }

    /// The ones that may have a letter for it, itself first.
    const fn every(self) -> [Self; 4] {
        let family = match self.family {
            Family::PlexMono | Family::DmMono | Family::JetBrainsMono => Family::PlexMono,
            Family::PlexSans | Family::PlexSansJp | Family::Manrope | Family::SpaceGrotesk => Family::PlexSans,
        };
        let like_it = Self { family, ..self };
        let words = Self {
            family: Family::PlexSans,
            ..self
        };
        let rest = Self {
            family: Family::PlexSansJp,
            weight: Weight::Regular,
        };
        [self, like_it, words, rest]
    }
}

/// How far outlines are moved to the display's pixels, `ui.text.hinting`: by Skrifa's
/// automatic hinter, since the fonts' own instructions move few of the Japanese
/// letters and none of any to a side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Hinting {
    /// Not at all: letters are shaped as the font has them.
    #[default]
    None,
    /// Up and down alone, but for a little.
    Slight,
    /// Both ways. A letter then lies on whole pixels along its line as well.
    Full,
}

/// A bundled font at a place on its axes.
struct Font {
    cut: Cut,
    read: FontRef<'static>,
    location: Location,
    /// What its letters are hinted by, once one is.
    styles: Option<GlyphStyles>,
}

impl Font {
    fn new(cut: Cut) -> Self {
        let (bytes, weight) = cut.file();
        let read = FontRef::new(bytes).expect("the fonts are bundled as they were tested");
        let location = read.axes().location([("wght", weight)]);
        Self {
            cut,
            read,
            location,
            styles: None,
        }
    }
}

/// Which font has a letter, and how far the next one lies from it.
#[derive(Clone, Copy, Debug)]
struct Glyph {
    font: usize,
    id: GlyphId,
    advance: f32,
}

/// The fonts and every mask that has been made of them, for all the editors of a
/// process.
pub struct Text {
    /// By which it is told from every other one.
    number: u64,
    /// Those of which there has been a letter, or might have been.
    fonts: Vec<Font>,
    hinting: Hinting,
    stripes: Stripes,
    glyphs: HashMap<(Cut, u32, char), Glyph>,
    hinters: HashMap<(usize, u32), Option<HintingInstance>>,
    found: HashMap<(usize, u32, GlyphId, u8), Option<Placed>>,
    masks: Masks,
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Text")
            .field("hinting", &self.hinting)
            .field("stripes", &self.stripes)
            .field("masks", &self.found.len())
            .finish_non_exhaustive()
    }
}

impl Text {
    /// Of no letters yet, by whose fonts it reads those.
    #[must_use]
    pub fn new(hinting: Hinting, stripes: Stripes) -> Self {
        static NUMBERS: AtomicU64 = AtomicU64::new(0);
        Self {
            number: NUMBERS.fetch_add(1, Ordering::Relaxed),
            fonts: Vec::new(),
            hinting,
            stripes,
            glyphs: HashMap::new(),
            hinters: HashMap::new(),
            found: HashMap::new(),
            masks: Masks::default(),
        }
    }

    /// Which one it is, of all that there have been: the shapes of a scene have the masks of one alone.
    #[must_use]
    pub const fn number(&self) -> u64 {
        self.number
    }

    /// The masks of the letters drawn so far.
    #[must_use]
    pub const fn masks(&self) -> &Masks {
        &self.masks
    }

    /// The size of the smallest letters that it has drawn or measured, none before the first.
    #[must_use]
    pub fn smallest(&self) -> Option<f32> {
        let sizes = self.glyphs.keys().map(|(_, size, _)| f32::from_bits(*size));
        sizes.reduce(|smallest, size| if size < smallest { size } else { smallest })
    }

    /// Every character that it has drawn or measured.
    #[must_use]
    pub fn characters(&self) -> BTreeSet<char> {
        self.glyphs.keys().map(|(_, _, character)| *character).collect()
    }

    /// Whether there is a letter for a character, by the family itself or by those that it goes by for the rest.
    pub fn has(&mut self, cut: Cut, character: char) -> bool {
        self.find(cut, character).1 != GlyphId::NOTDEF
    }

    /// How long a line of text is.
    pub fn width(&mut self, cut: Cut, size: f32, text: &str) -> f64 {
        text.chars()
            .map(|character| f64::from(self.glyph(cut, size, character).advance))
            .sum()
    }

    /// Draws a line of text from a place on its base line, and gives the place after
    /// it.
    pub fn draw(&mut self, scene: &mut Scene, cut: Cut, size: f32, at: [f64; 2], text: &str, colour: Colour) -> f64 {
        let [mut x, y] = at;
        let steps = if self.hinting == Hinting::Full { 1.0 } else { 4.0 };
        for character in text.chars() {
            let glyph = self.glyph(cut, size, character);
            let place = (x * steps).round() / steps;
            let pixel = place.floor();
            if let Some(mask) = self.mask(glyph, size, quarter(place - pixel)) {
                scene.mask(mask, [whole(pixel), whole(y.round())], colour);
            }
            x += f64::from(glyph.advance);
        }
        x
    }

    /// Where the font of a cut lies among those that have been read, which it is now where it was not.
    fn font(&mut self, cut: Cut) -> usize {
        self.fonts.iter().position(|font| font.cut == cut).unwrap_or_else(|| {
            self.fonts.push(Font::new(cut));
            self.fonts.len() - 1
        })
    }

    /// The font that has a character for a cut, and its glyph: the one that stands
    /// for any other where none has.
    fn find(&mut self, cut: Cut, character: char) -> (usize, GlyphId) {
        let mut last = 0;
        for cut in cut.every() {
            last = self.font(cut);
            if let Some(glyph) = self.fonts[last].read.charmap().map(character) {
                return (last, glyph);
            }
        }
        (last, GlyphId::NOTDEF)
    }

    fn glyph(&mut self, cut: Cut, size: f32, character: char) -> Glyph {
        let key = (cut, size.to_bits(), character);
        if let Some(glyph) = self.glyphs.get(&key) {
            return *glyph;
        }
        let (font, id) = self.find(cut, character);
        let Font { read, location, .. } = &self.fonts[font];
        let metrics = read.glyph_metrics(Size::new(size), LocationRef::from(location));
        let glyph = Glyph {
            font,
            id,
            advance: metrics.advance_width(id).unwrap_or(0.0),
        };
        self.glyphs.insert(key, glyph);
        glyph
    }

    /// The mask of a glyph so many quarters of a pixel into a pixel, or none where it
    /// covers nothing.
    fn mask(&mut self, glyph: Glyph, size: f32, quarters: u8) -> Option<Placed> {
        let key = (glyph.font, size.to_bits(), glyph.id, quarters);
        if let Some(placed) = self.found.get(&key) {
            return *placed;
        }
        let outline = self.outline(glyph, size);
        let mask = outline.mask([0.25 * f64::from(quarters), 0.0], self.stripes);
        let placed = (mask.width > 0).then(|| self.masks.keep(&mask));
        self.found.insert(key, placed);
        placed
    }

    /// A glyph's outline, hinted as is asked, or as the font has it where that fails.
    fn outline(&mut self, glyph: Glyph, size: f32) -> Outline {
        let Font {
            read, location, styles, ..
        } = &mut self.fonts[glyph.font];
        let (outlines, location) = (read.outline_glyphs(), LocationRef::from(&*location));
        let hinter = self.hinters.entry((glyph.font, size.to_bits())).or_insert_with(|| {
            let mode = mode(self.hinting, self.stripes)?;
            let styles = styles.get_or_insert_with(|| GlyphStyles::new(&outlines));
            let options = HintingOptions {
                engine: Engine::Auto(Some(styles.clone())),
                target: mode.into(),
            };
            HintingInstance::new(&outlines, Size::new(size), location, options).ok()
        });
        let Some(outline) = outlines.get(glyph.id) else {
            return Outline::default();
        };
        let mut pen = Pen::default();
        if let Some(hinter) = hinter
            && outline.draw(DrawSettings::hinted(hinter, false), &mut pen).is_ok()
        {
            return pen.0;
        }
        let mut pen = Pen::default();
        let unhinted = DrawSettings::unhinted(Size::new(size), location);
        outline.draw(unhinted, &mut pen).map_or_default(|_| pen.0)
    }
}

/// How Skrifa is to hint, if at all.
const fn mode(hinting: Hinting, stripes: Stripes) -> Option<SmoothMode> {
    Some(match (hinting, stripes) {
        (Hinting::None, _) => return None,
        (Hinting::Slight, _) => SmoothMode::Light,
        (Hinting::Full, Stripes::None) => SmoothMode::Normal,
        (Hinting::Full, Stripes::Rgb | Stripes::Bgr) => SmoothMode::Lcd,
        (Hinting::Full, Stripes::VerticalRgb | Stripes::VerticalBgr) => SmoothMode::VerticalLcd,
    })
}

/// Takes Skrifa's outlines, whose y goes up.
#[derive(Default)]
struct Pen(Outline);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to([x, -y].map(f64::from));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to([x, -y].map(f64::from));
    }

    fn quad_to(&mut self, by_x: f32, by_y: f32, x: f32, y: f32) {
        self.0.quad_to([by_x, -by_y].map(f64::from), [x, -y].map(f64::from));
    }

    /// No bundled font has cubic curves, which a test asks of them all.
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, x: f32, y: f32) {
        self.line_to(x, y);
    }

    fn close(&mut self) {
        self.0.close();
    }
}

/// A part of a pixel in quarters, of which there are none to three.
fn quarter(part: f64) -> u8 {
    [0.125, 0.375, 0.625]
        .into_iter()
        .map(|least| u8::from(part >= least))
        .sum()
}

/// A whole number of pixels.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the nearest that an i32 holds"
)]
fn whole(value: f64) -> i32 {
    value as i32
}
