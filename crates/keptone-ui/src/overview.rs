// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the editor shows so far (docs/DESIGN.md §16, M8b): a part's patch by its name, its algorithm and the
//! inspector, and the scope, in the places that they have in the main view (docs/UI.md §2.1).

mod hands;
mod keys;
mod list;
mod name;

use crate::alive::{Activity, Alive};
use crate::backdrop;
use crate::canvas::{self, Laid, Sketch};
use crate::fields::Fields;
use crate::grid::Grid;
use crate::grip::{self, Grip, Wheel};
use crate::inspector::{Inspector, WIDTH};
use crate::live::{Kept, Live, Sounds};
use crate::meaning::{self, Terms, Unit};
use crate::paint::{Paint, Style};
use crate::panel::{Panel, Panels};
use crate::picker::Picker;
use crate::places::{self, Act, Places, Region, Target};
use crate::plot::{Pull, Times, Whose};
use crate::popover::{Popover, has_one, is_algorithm};
use crate::scope::Scope;
use crate::screen::Screen;
use crate::scroll::Scroll;
use crate::settings;
use crate::spectrum::Spectrum;
use crate::store::Look;
use crate::strip::{self, Tab};
use crate::table;
use crate::text::Face;
use crate::theme::Labels;
use crate::thread::{Clip, Content, Frame, Menu, Next, Waker};
use crate::tools;
use crate::writing::Writing;
use hands::Hands;
use keptone_engine::voice::Working;
use keptone_host::edits::Edit;
use keptone_host::parameters::Parameter;
use keptone_host::steps::{Origin, Step};
use keptone_host::text::number;
use keptone_host::view::View;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::json::Value;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings::{self as project, Settings};
use keptone_platform::{Button, Composition, Event, Key, Modifiers, Pointer, Takes};
use keptone_render::scene::Rect;
use keys::Typing;
use list::Listed;
use name::Naming;
use std::time::{Duration, Instant};

pub use keys::Keyboard;

/// The editor's size as it opens, in logical pixels.
pub const SIZE: [f64; 2] = [1200.0, 760.0];

/// The least that it takes.
pub const LEAST: [f64; 2] = [880.0, 560.0];

/// The header's height.
const HEADER: f64 = 52.0;

/// How much there is above the strip at the least where there is the table of the operators.
const TALL: f64 = 540.0;

/// Where the graph lies in a window of a size, beside the inspector where that is open, and the table of a voice's six
/// operators below it where the window has room for that, both of them above the strip.
#[must_use]
pub fn places_of(size: [f64; 2], is_beside: bool) -> ([f64; 4], Option<[f64; 4]>) {
    places_above(size, is_beside, (strip::HIGH, 6))
}

/// The same above a strip of a height, with so many operators.
fn places_above(
    [wide, high]: [f64; 2],
    is_beside: bool,
    (strip, operators): (f64, usize),
) -> ([f64; 4], Option<[f64; 4]>) {
    let wide = if is_beside { wide - WIDTH } else { wide };
    let (top, below) = (HEADER + 1.0, high - strip);
    let table = (below >= TALL).then(|| table::high(operators, below - top));
    let table = table.map(|high| [0.0, below - high, wide, high]);
    ([0.0, top, wide, table.map_or(below, |table| table[1]) - top], table)
}

/// Where the inspector lies in a window of a size above a strip of a height, whether it is open or not.
fn inspector_of([wide, high]: [f64; 2], strip: f64) -> [f64; 4] {
    let top = HEADER + 1.0;
    [wide - WIDTH, top, WIDTH, (high - strip - top).at_least(0.0)]
}

/// Where the panels of the operators may lie in a window of a size: anywhere below the header.
fn room_of([wide, high]: [f64; 2]) -> [f64; 4] {
    let top = HEADER + 1.0;
    [0.0, top, wide, (high - top).at_least(0.0)]
}

/// How soon a second click follows the first one of a double one.
const TWICE: Duration = Duration::from_millis(500);

/// How long after a notch of a wheel, or after a key that is struck, what moves a value is one movement with the next.
const GOES_ON: Duration = Duration::from_secs(1);

/// Where the header has the buttons that take a step back and do it again.
const STEPS: [f64; 2] = [682.0, 710.0];
/// From where on the header has room for how many voices sound.
const VOICES: f64 = 744.0;

/// Where the header has the parts' numbers, how wide one is, and how many it has at the most, beyond which it has the one
/// that is shown and what goes to those beside it.
const PARTS: f64 = 154.0;
const NUMBER: f64 = 28.0;
const NUMBERS: usize = 4;

/// What the inspector is there for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Docks {
    /// Whether it is there as an editor opens and comes as an operator is clicked, `ui.inspector.docked`.
    pub is_docked: bool,
    /// `ui.node_double_click`.
    pub twice: Twice,
}

/// What a double click on an operator opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Twice {
    /// Its panel.
    Panel,
    /// The inspector.
    Inspector,
}

impl Default for Docks {
    fn default() -> Self {
        Self {
            is_docked: true,
            twice: Twice::Panel,
        }
    }
}

/// The editor of a plugin.
#[derive(Debug)]
pub struct Overview {
    view: View,
    scope: Scope,
    spectrum: Spectrum,
    /// What the newest note does while it sounds, as the output had it last, by what its operators did, and how many voices
    /// sounded then.
    alive: Option<Alive>,
    working: Vec<Working>,
    voices: usize,
    places: Places,
    /// The scale of the last frame, by which the places of what the pointer does are its own, and the window's size in
    /// logical pixels.
    scale: f64,
    size: [f64; 2],
    /// In which region lies what the user does, or whose value has the popover in which that lies.
    acts_in: Region,
    /// The part that the user has gone to, and which operators are selected in each, one after another.
    chosen: Option<usize>,
    selected: Vec<Vec<usize>>,
    /// What was clicked last, and when.
    clicked: Option<(Target, Instant)>,
    typing: Typing,
    /// The patch's name while the user writes it.
    naming: Option<Naming>,
    /// How far the table's rows are moved up.
    rows: Scroll,
    inspector: Inspector,
    /// Whether the inspector is there, and what the user has set of it, from the first frame on.
    is_open: bool,
    docks: Docks,
    /// What the strip shows, and whether it is there and not its tabs alone.
    tab: Tab,
    is_unfolded: bool,
    /// The operators' panels, and where the pointer takes the corner of the one that it moves, or its lower edge, whatever
    /// room there is.
    panels: Panels,
    grabbed: Option<[f64; 2]>,
    /// The value whose popover is open, and in which region that value lies.
    popover: Option<Popover>,
    opened_in: Region,
    /// What the others had that are selected with its operator, as it opened.
    others: Vec<(Parameter, f64)>,
    /// The values that a user moves.
    held: Vec<Held>,
    /// The way of one that goes along with the pointer, and that of a plot's point, with the box in which the plot lies, and
    /// the button that takes a value on step by step.
    grip: Option<Grip>,
    pull: Option<(Pull, Region)>,
    stepping: Option<Stepping>,
    wheel: Wheel,
    /// What the user does, until it is a step as a whole, and the value that a wheel or a key has moved last, and when.
    step: Step,
    turned: Option<(Parameter, Instant)>,
    /// What the numbers beside the values take beside the part, and the settings, A4 and the master tune of
    /// which that is made.
    terms: Option<((Settings, f64, f64), Terms)>,
    /// The list of the algorithms.
    list: Listed,
    /// What a user does with the graph, of which patch and part, and how far it is there from one column to the next, and
    /// from one row, in logical pixels.
    hands: Hands,
    hands_of: (Origin, usize),
    pitch: [f64; 2],
    /// The graph as it was drawn last.
    sketch: Sketch,
    /// The screen of the settings, where that is open, and what a user has changed there of those for every editor since
    /// anybody has asked for it.
    screen: Option<Screen>,
    changes: Vec<(&'static str, Value)>,
    /// Whether the user has asked there for the theme as a file.
    exports: bool,
    /// The value of which the user would have the host's menu, and where.
    menu: Option<Menu>,
    /// What the user has done in a field that the system's clipboard is for.
    clip: Option<Clip>,
    /// The last frame but for what moves while something sounds, and by what it went, until anything else happens.
    kept: Kept,
    by: Option<By>,
}

/// What a frame goes by beside what the editor hears and what it sees of the plugin.
#[derive(Debug)]
struct By {
    size: [u32; 2],
    scale: f64,
    look: Look,
    renderer: String,
    /// The letters of which it has the masks.
    text: u64,
    /// The steps that there are to go back and forth, and whether none is being made.
    steps: ([usize; 2], bool),
}

impl By {
    fn new(frame: &Frame<'_>, steps: ([usize; 2], bool)) -> Self {
        Self {
            size: frame.size,
            scale: frame.scale,
            look: frame.look.clone(),
            renderer: frame.drawn_by.to_owned(),
            text: frame.text.number(),
            steps,
        }
    }

    /// Whether another one goes by the same.
    fn is(&self, frame: &Frame<'_>, steps: ([usize; 2], bool)) -> bool {
        (self.size, self.scale.to_bits(), self.text, self.steps)
            == (frame.size, frame.scale.to_bits(), frame.text.number(), steps)
            && self.renderer == frame.drawn_by
            && self.look == *frame.look
    }
}

/// The parameter of a setting by its name, which two of the project's have.
fn parameter_of(name: &str) -> Option<Parameter> {
    match project::number_of(name)? {
        project::OUTPUT_GAIN => Some(Parameter::Gain),
        project::A4_HZ => Some(Parameter::A4),
        _ => None,
    }
}

/// A value that a user holds.
#[derive(Debug, Clone, Copy)]
struct Held {
    parameter: Parameter,
    /// Where it belongs, and the value that it had there.
    origin: Origin,
    from: f64,
    /// Whether it has gone anywhere, of which the host is told as of one movement.
    has_begun: bool,
}

/// A button that a user holds, by which a value goes on.
#[derive(Debug, Clone, Copy)]
struct Stepping {
    parameter: Parameter,
    steps: i8,
    keys: Modifiers,
    /// When it goes on the next time, once a frame has told what time it is.
    next: Option<Instant>,
}

/// How long a button is held before it takes its value on again, and how long from then on.
const AGAIN: [Duration; 2] = [Duration::from_millis(400), Duration::from_millis(60)];

/// Where the header has which algorithm the patch plays.
const ALGORITHM: [f64; 4] = [456.0, 9.0, 150.0, 33.0];

/// The algorithm of a part.
fn algorithm_of(part: usize) -> Option<Parameter> {
    let algorithm = PartParameter::of_name("voice.algorithm")?;
    Some(Parameter::Part(u16::try_from(part).ok()?, algorithm))
}

impl Overview {
    /// What there was to press, to hold or to turn in the last frame, and where, in logical pixels.
    #[must_use]
    pub const fn places(&self) -> &Places {
        &self.places
    }

    /// Of a plugin that is seen by a view.
    #[must_use]
    pub fn new(view: View) -> Self {
        Self {
            view,
            scope: Scope::new(settings::Settings::default().scope_periods),
            spectrum: Spectrum::default(),
            alive: None,
            working: Vec::new(),
            voices: 0,

            places: Places::default(),
            scale: 1.0,
            size: SIZE,
            acts_in: Region::Header,
            chosen: None,
            selected: Vec::new(),
            clicked: None,
            typing: Typing::default(),
            naming: None,
            rows: Scroll::default(),
            inspector: Inspector::default(),
            is_open: Docks::default().is_docked,
            docks: Docks::default(),
            tab: Tab::default(),
            is_unfolded: true,
            panels: Panels::default(),
            grabbed: None,
            popover: None,
            opened_in: Region::Header,
            others: Vec::new(),
            held: Vec::new(),
            grip: None,
            pull: None,
            stepping: None,
            wheel: Wheel::default(),
            step: Step::default(),
            turned: None,
            terms: None,
            list: Listed::default(),
            hands: Hands::default(),
            hands_of: (Origin::default(), 0),
            pitch: [0.0; 2],
            sketch: Sketch::default(),
            screen: None,
            changes: Vec::new(),
            exports: false,
            menu: None,
            clip: None,
            kept: Kept::default(),
            by: None,
        }
    }

    /// The part that is shown: the one to which the user has gone, and until then the first that is on.
    fn shown(&self) -> usize {
        let seen = self.view.seen();
        self.chosen
            .filter(|chosen| *chosen < seen.parts.len())
            .unwrap_or_else(|| seen.first())
    }

    /// The operators that are selected in it.
    fn operators(&self) -> &[usize] {
        self.selected.get(self.shown()).map_or(&[], Vec::as_slice)
    }

    /// The last one of them, whose values are shown.
    fn operator(&self) -> Option<usize> {
        self.operators().last().copied()
    }

    /// Selects some operators of the part that is shown, or none.
    fn select(&mut self, operators: Vec<usize>) {
        let shown = self.shown();
        if self.selected.len() <= shown {
            self.selected.resize(shown + 1, Vec::new());
        }
        self.selected[shown] = operators;
    }

    /// Selects an operator alone, or with these keys held as well as the others, or no longer.
    fn select_one(&mut self, operator: usize, keys: Modifiers) {
        let mut own = Vec::new();
        if keys.shift || keys.control {
            own.extend(self.operators());
        }
        match own.iter().position(|other| *other == operator) {
            Some(at) => _ = own.remove(at),
            None => own.push(operator),
        }
        self.select(own);
        // Its row comes to be seen where it has been clicked elsewhere.
        self.rows.show(table::row_of(operator));
        self.is_open |= self.docks.is_docked;
    }

    /// The same parameter of the other operators that are selected, where one is a selected one's. A panel is there for its
    /// own operator alone.
    fn others_of(&self, parameter: Parameter) -> Vec<Parameter> {
        let is_alone = matches!(self.acts_in, Region::Panel(_));
        let Parameter::Part(part, own) = parameter else {
            return Vec::new();
        };
        if is_alone {
            return Vec::new();
        }
        let others = meaning::others(own, self.operators()).into_iter();
        others.map(|(_, other)| Parameter::Part(part, other)).collect()
    }

    /// Has the inspector there for what the user says, by which it comes or goes where that is something else than before.
    const fn dock(&mut self, docks: Docks) {
        if docks.is_docked != self.docks.is_docked {
            self.is_open = docks.is_docked;
        }
        self.docks = docks;
    }

    /// Opens the panel of an operator of the part that is shown.
    fn open_panel(&mut self, operator: usize) {
        let operators = self.view.seen().operators;
        let (graph, _) = places_above(self.size, self.is_open, (self.strip(), operators));
        self.panels.open(self.shown(), operator, graph);
    }

    /// The height of the strip.
    const fn strip(&self) -> f64 {
        if self.is_unfolded { strip::HIGH } else { strip::NAMES }
    }

    /// Where an operator's panel lies, where that is open.
    fn panel_place(&mut self, operator: usize) -> Option<[f64; 4]> {
        let (shown, room) = (self.shown(), room_of(self.size));
        let whole = Inspector::height(operator, self.view.seen().parts.get(shown)?);
        Some(self.panels.of(shown, operator)?.place(room, whole))
    }

    /// Takes the corner of a panel along with the pointer, or its lower edge.
    fn move_panel(&mut self, operator: usize, by: [f64; 2], is_foot: bool) {
        let (shown, [_, top, _, high]) = (self.shown(), room_of(self.size));
        let Some([x, y, _, own]) = self.panel_place(operator) else {
            return;
        };
        let at = self.grabbed.get_or_insert(if is_foot { [x, y + own] } else { [x, y] });
        *at = [at[0] + by[0], at[1] + by[1]];
        let at = *at;
        if let Some(panel) = self.panels.of(shown, operator) {
            if is_foot {
                panel.stretch(at[1].at_most(top + high) - y);
            } else {
                panel.go_to(at);
            }
        }
    }

    /// What moves in a region: the sections of the inspector, of a panel or of the settings, or the table's rows.
    fn scroll(&mut self, region: Region) -> Option<&mut Scroll> {
        let (shown, operator) = (self.shown(), self.operator());
        match region {
            Region::Panel(operator) => Some(self.panels.of(shown, operator)?.inspector().scroll(Some(operator))),
            Region::Inspector => Some(self.inspector.scroll(operator)),
            Region::Table => Some(&mut self.rows),
            Region::Settings => self.screen.as_mut().map(Screen::scroll),
            // Of the others all is there that there is.
            _ => None,
        }
    }

    /// Ends what the user does as a step, but for as long as a popover is open, which makes one as a whole, or something is
    /// held.
    fn end_step(&mut self) {
        if self.popover.is_none() && self.held.is_empty() {
            self.view.keep(core::mem::take(&mut self.step));
        }
    }

    /// Takes the last step back, or does it again, and shows the part in which it was made. What the pointer holds is the last
    /// one where there is such a thing.
    fn go_back(&mut self, is_forth: bool) {
        self.stop_trying();
        self.let_go();
        self.end_step();
        if let Some(part) = self.view.go_back(is_forth).and_then(|step| step.part()) {
            self.chosen = Some(part);
        }
    }

    /// Moves a value by what has no end of its own, as a notch of a wheel and a key that is struck have none, or does
    /// something else: such movements of one value are one, and one step, for as long as each comes soon after the last.
    fn turn_on(&mut self, parameter: Option<Parameter>, now: Instant) {
        let goes_on = self
            .turned
            .is_some_and(|(own, then)| parameter == Some(own) && now.saturating_duration_since(then) < GOES_ON);
        if !goes_on {
            self.rest();
        }
        self.turned = parameter.map(|own| (own, now));
    }

    /// Ends such a movement, and the step that it is.
    fn rest(&mut self) {
        if self.turned.take().is_some() {
            self.let_go();
        }
        self.end_step();
    }

    /// Ends it where none has come after it for long enough, and says when that will be so.
    fn come_to_rest(&mut self, now: Instant) -> Option<Instant> {
        let at = self.turned?.1 + GOES_ON;
        if now < at {
            return Some(at);
        }
        self.rest();
        None
    }

    /// Does what the user means, at a time, and ends the step that comes of it, but for what a wheel turns.
    fn act(&mut self, act: Act, now: Instant) {
        let turns = match act {
            Act::Scroll(Target::Value(own) | Target::Step(own, _) | Target::Slider(own) | Target::Text(own), ..) => {
                Some(own)
            }
            _ => None,
        };
        // What the pointer holds goes with that alone.
        if matches!(act, Act::Scroll(..)) && self.turned.is_none() && !self.held.is_empty() {
            return;
        }
        self.turn_on(turns, now);
        self.do_so(act, now);
        if turns.is_none() {
            self.end_step();
        }
    }

    /// Has the popover and what the numbers mean be those of the patch and the state that there are by now.
    fn keep_up(&mut self, times: Times) {
        // What a wheel turns ends with its patch: its next notch goes on with the next one's value.
        let has_gone = |held: &Held| held.origin != self.view.seen().origin(held.parameter);
        if self.turned.is_some() && self.held.iter().any(has_gone) {
            self.rest();
        }
        let seen = self.view.seen();
        // A value of a patch or of a state that there is no more has no popover.
        self.popover
            .take_if(|popover| !popover.is_of(seen.origin(popover.parameter())));
        // What the numbers take beside the part changes seldom.
        let own = (seen.settings.clone(), seen.a4_hz, seen.system.master_tune.cents());
        if self.terms.as_ref().is_none_or(|(before, _)| *before != own) {
            self.terms = Terms::new(&own.0, own.1, own.2).map(|terms| (own, terms));
        }
        let operators = seen.operators;
        if let Some((_, terms)) = &mut self.terms {
            (terms.times, terms.operators) = (times, operators);
        }
        // Of those that there are no more none is selected, and none has a panel.
        for own in &mut self.selected {
            own.retain(|operator| *operator < operators);
        }
        self.panels.confine(operators);
        // What has been begun with the graph of another patch is not about this one's.
        let shown = self.shown();
        let own = (seen.origin_of(shown), shown);
        let before = core::mem::replace(&mut self.hands_of, own);
        if before != own {
            self.drop_hands();
        }
        // The list goes with the state and the part: one for another patch of that looks the same.
        if (before.0.state, before.1) != (own.0.state, shown) {
            self.list.picker = None;
        }
    }

    /// Draws a frame but for what moves while something sounds.
    fn draw(&mut self, frame: &mut Frame<'_>) -> Kept {
        let shown = self.shown();
        let seen = self.view.seen();
        let selected = self.selected.get(shown).map_or(&[][..], Vec::as_slice);
        let terms = self.terms.as_ref().map(|(_, terms)| terms);
        let pull = self.pull;
        let pull_in = |region: Region| pull.filter(|(_, own)| *own == region).map(|(pull, _)| pull);
        self.scale = frame.scale;
        self.size = frame.size.map(|side| f64::from(side) / frame.scale);
        let strip = self.strip();
        let mut kept = core::mem::take(&mut self.kept).emptied(frame.scene.clip());
        let mut page = Page {
            size: self.size,
            strip,
            operators: seen.operators,
            paint: Paint {
                scene: &mut kept.scene,
                text: frame.text,
                theme: &frame.look.theme,
                grid: Grid(frame.scale),
                language: frame.look.language,
                lives: &mut kept.lives,
            },
            places: &mut self.places,
        };
        let whole = [0.0, 0.0, page.size[0], page.size[1]];
        page.places.note(whole, Target::Ground);
        let open = self.popover.as_ref().map(Popover::parameter);
        if let Some(part) = seen.parts.get(shown) {
            let voice = &part.patch.voice;
            let writing = self.naming.as_mut().map(|own| &mut own.writing);
            let left = page.header(&seen.parts, shown);
            page.name(left, voice.name.as_str(), writing, self.typing.has_keys);
            page.voices(&seen.settings);
            // What is being done is the next step to go back, after which none is to be done again.
            let ([done, undone], is_done) = (self.view.steps(), self.step.is_none());
            page.steps([done > 0 || !is_done, undone > 0 && is_done]);
            page.algorithm(shown, &part.patch);
            page.settings(self.screen.is_some());
        }
        if let Some(screen) = &mut self.screen {
            let place = room_of(page.size);
            screen.draw(
                &mut page.paint,
                page.places,
                place,
                (frame.look, seen, frame.drawn_by),
                self.typing.has_keys,
            );
            page.ring();
            return kept;
        }
        let mut beside_line = None;
        if let Some(part) = seen.parts.get(shown) {
            let hands = (self.is_open, &self.hands, &mut self.sketch);
            (self.pitch, beside_line) = page.graph((shown, part), (terms, open), selected, hands);
            page.table((shown, part), (terms, open), (selected, &mut self.rows), self.is_open);
            let inspector = &mut self.inspector;
            page.inspector(
                (shown, part),
                (terms, open, pull_in(Region::Inspector)),
                (inspector, selected),
                self.is_open,
            );
        }
        let mut beside = page.beside(self.opened_in, self.is_open);
        if let Some(line) = beside_line.filter(|_| self.opened_in == Region::Graph) {
            beside = line;
        }
        if let Some(part) = seen.parts.get(shown) {
            let tab = self.is_unfolded.then_some(self.tab);
            page.strip((shown, part), (terms, open, pull_in(Region::Strip)), tab);
            for panel in self.panels.of_part(shown) {
                let region = Region::Panel(panel.operator());
                let place = page.panel(panel, (shown, part), (terms, open, pull_in(region)));
                if region == self.opened_in {
                    beside = place;
                }
            }
        }
        if let Some((picker, part)) = self.list.picker.as_ref().zip(seen.parts.get(shown)) {
            page.picker(picker, (shown, part));
        }
        page.ring();
        if let Some((popover, part)) = self.popover.as_mut().zip(seen.parts.get(shown)) {
            let is_alone = matches!(self.opened_in, Region::Panel(_));
            let selected = if is_alone { &[] } else { selected };
            page.popover(
                popover,
                (shown, part),
                (terms, selected),
                (beside, self.opened_in, self.typing.has_keys),
            );
        }
        kept
    }

    /// Puts together the frame that is kept and what sounds.
    fn finish(&self, frame: &mut Frame<'_>) {
        let shown = self.shown();
        let Some(part) = self.view.seen().parts.get(shown) else {
            return;
        };
        let mut paint = Paint {
            scene: &mut frame.scene,
            text: frame.text,
            theme: &frame.look.theme,
            grid: Grid(frame.scale),
            language: frame.look.language,
            lives: &mut Vec::new(),
        };
        let sounds = Sounds {
            part,
            terms: self.terms.as_ref().map(|(_, terms)| terms),
            alive: self.alive.as_ref().filter(|alive| alive.is_of(shown)),
            voices: self.voices,
            scope: &self.scope,
            spectrum: &self.spectrum,
        };
        self.kept.draw(&mut paint, &sounds);
    }

    /// Takes what has sounded since this was called last, and says whether the wave of it moves on.
    fn hear_the_output(&mut self, now: Instant, own: &settings::Settings) -> bool {
        self.view.ask_for_the_loudest(own.activity == Activity::Max);
        self.scope.show(own.scope_periods, own.spectrum);
        let shows_another = self.spectrum.show(own.spectrum);
        let mut last = None;
        let rate = self.view.hear(|piece| {
            self.scope.take(piece);
            last = Some(*piece);
        });
        if let Some((piece, rate)) = last.zip(rate) {
            self.view.hear_operators(|operators| {
                self.working.clear();
                self.working.extend_from_slice(operators);
            });
            self.alive = Alive::of(&piece, &self.working, rate);
            self.voices = piece.voices;
        }
        self.alive.take_if(|_| rate.is_none() || own.activity == Activity::Off);
        if rate.is_none() {
            self.voices = 0;
        }
        let moves = self.scope.go_on(rate, now);
        let (samples, present, own, note) = self.scope.heard();
        // It stays with the wave where the host calls no more.
        if moves || samples.is_empty() || shows_another {
            self.spectrum.take(samples, present, own, note);
        }
        moves
    }

    /// Does what the user means on the screen of the settings.
    fn on_the_screen(&mut self, act: Act) {
        let Some(screen) = &mut self.screen else { return };
        match act {
            Act::Click(target, _) => screen.click(target),
            Act::Press(Target::Entry(which), [x, _], keys) => screen.touch(which, x, keys),
            Act::Drag(Target::Entry(_), [right, _], _) => screen.select(right),
            Act::Drag(Target::Bar, [_, down], _) => screen.scroll().pull(down),
            Act::Scroll(_, notches, _) => screen.scroll().turn(notches),
            Act::Ask(target, at) => {
                let parameter = Screen::setting(target).and_then(parameter_of);
                self.menu = parameter.map(|parameter| Menu { parameter, at });
            }
            Act::Press(..) | Act::Drag(..) | Act::Drop(_) => {}
        }
        self.take_changes();
    }

    /// Takes what has been changed there: the user's settings for whoever has them, and the project's for the plugin, two of
    /// them by their parameters.
    fn take_changes(&mut self) {
        self.exports |= self.screen.as_mut().is_some_and(Screen::exports);
        let every = self.screen.as_mut().map(Screen::changes);
        for (name, value) in every.into_iter().flatten() {
            let Some(number) = project::number_of(name) else {
                self.changes.push((name, value));
                continue;
            };
            let spec = project::SPECS.get(usize::from(number));
            match (parameter_of(name), spec.and_then(|spec| spec.read(&value))) {
                (Some(parameter), Some(project::Value::Number(value))) => self.put(parameter, value),
                (_, Some(value)) => self.view.set(number, value),
                (_, None) => {}
            }
        }
    }

    /// Opens it, or closes it, with what is written there.
    fn open_the_screen(&mut self, is_open: bool) {
        if let Some(screen) = &mut self.screen {
            screen.enter();
            self.take_changes();
        }
        self.screen = is_open.then(Screen::default);
    }

    /// Takes what is written in the field of the patch's name, or in that of an open popover, which closes, where an act lies
    /// beside it; and says whether the act has done with that what it does.
    fn go_beside(&mut self, act: Act) -> bool {
        let (Act::Click(target, _) | Act::Press(target, ..) | Act::Drag(target, ..)) = act else {
            return false;
        };
        if target != Target::Name && self.naming.is_some() {
            self.take_the_name();
            self.end_step();
        }
        let is_beside = self.popover.as_ref().is_some_and(|popover| !popover.has(target));
        if is_beside {
            self.enter();
            self.popover = None;
            self.end_step();
        }
        let is_beside = self.leave_the_list(target) || is_beside;
        is_beside
            && matches!(
                target,
                Target::Canvas | Target::Inspector | Target::Spectrum | Target::Ground
            )
    }

    /// Whether a click is the second one of a double one, on the same thing as the last.
    fn is_second(&mut self, target: Target, now: Instant) -> bool {
        let last = self.clicked.replace((target, now));
        last.is_some_and(|(other, then)| other == target && now.saturating_duration_since(then) < TWICE)
    }

    /// Does what the user means.
    fn do_so(&mut self, act: Act, now: Instant) {
        let is_done = self.go_beside(act);
        if matches!(self.places.acted(), Region::Sections | Region::Settings) {
            self.on_the_screen(act);
            return;
        }
        if let (Region::Panel(operator), Act::Click(..) | Act::Press(..) | Act::Drag(..)) = (self.places.acted(), act) {
            self.panels.raise(self.shown(), operator);
        }
        if is_done || self.do_by_hand(act) {
            return;
        }
        match act {
            // The popover that the first click has opened stays.
            Act::Click(target @ Target::Value(parameter), keys)
                if self.is_second(target, now)
                    && !keys.control
                    && self.popover.as_ref().map(Popover::parameter) == Some(parameter) => {}
            Act::Click(target @ Target::Operator(operator), keys) => {
                if self.is_second(target, now) && !keys.shift && !keys.control {
                    self.clicked = None;
                    match self.docks.twice {
                        Twice::Panel => self.open_panel(operator),
                        Twice::Inspector => self.is_open = true,
                    }
                } else {
                    self.select_one(operator, keys);
                }
            }
            Act::Click(target, keys) => self.click(target, keys),
            Act::Press(Target::Text(parameter), [x, _], keys) => {
                let value = self.view.seen().value(parameter);
                if let Some((popover, value)) = self.popover.as_mut().zip(value) {
                    popover.touch(x, keys, value);
                }
            }
            Act::Drag(Target::Text(_), [right, _], _) => {
                self.popover.iter_mut().for_each(|popover| popover.select(right));
            }
            Act::Press(Target::Name, [x, _], keys) => self.touch_the_name(x, keys),
            Act::Drag(Target::Name, [right, _], _) => {
                self.naming.iter_mut().for_each(|own| own.writing.select(right));
            }
            Act::Press(Target::Step(parameter, steps), _, keys) => {
                self.enter();
                self.stepping = Some(Stepping {
                    parameter,
                    steps,
                    keys,
                    next: None,
                });
                self.step(parameter, steps, keys);
            }
            Act::Press(Target::Slider(parameter), [x, _], keys) => {
                self.slide(parameter, |popover| popover.press(x, keys));
            }
            Act::Drag(Target::Slider(parameter), [right, _], keys) => {
                self.slide(parameter, |popover| popover.pull(right, keys));
            }
            Act::Drag(Target::Value(parameter), [_, down], keys) => self.pull(parameter, down, keys),
            Act::Drag(Target::Point(whose, point), by, keys) => self.reshape((whose, point), by, keys),
            Act::Drag(Target::Bar, [_, down], _) => {
                self.scroll(self.places.acted())
                    .into_iter()
                    .for_each(|own| own.pull(down));
            }
            Act::Drag(Target::Head(operator), by, _) => self.move_panel(operator, by, false),
            Act::Drag(Target::Foot(operator), by, _) => self.move_panel(operator, by, true),
            Act::Drop(target) => {
                self.let_go();
                // The next time it goes from where it is seen.
                if let Target::Head(operator) = target
                    && let Some([x, y, ..]) = self.panel_place(operator)
                {
                    let shown = self.shown();
                    self.panels
                        .of(shown, operator)
                        .into_iter()
                        .for_each(|panel| panel.go_to([x, y]));
                }
            }

            Act::Scroll(
                Target::Value(parameter)
                | Target::Step(parameter, _)
                | Target::Slider(parameter)
                | Target::Text(parameter),
                notches,
                keys,
            ) => {
                let mut wheel = self.wheel;
                self.give(parameter, |value| wheel.turn((parameter, value), notches, keys));
                self.wheel = wheel;
            }
            // Over whatever else there is in what moves, but over no popover.
            Act::Scroll(_, notches, _) => {
                if let Some(own) = self.scroll(self.places.acted()) {
                    own.turn(notches);
                }
            }
            Act::Ask(target, at) => self.menu = target.parameter().map(|parameter| Menu { parameter, at }),
            Act::Press(..) | Act::Drag(..) => {}
        }
    }

    fn click(&mut self, target: Target, keys: Modifiers) {
        match target {
            Target::Value(parameter) if keys.control => {
                for own in self.others_of(parameter).into_iter().chain([parameter]) {
                    self.put(own, own.initial());
                }
            }
            Target::Value(parameter) if is_algorithm(parameter) => self.open_the_list(parameter),
            Target::Value(parameter) => {
                self.enter();
                let is_open = self.popover.take().is_some();
                let seen = self.view.seen();
                let value = seen.value(parameter).filter(|_| !is_open);
                let others = self.others_of(parameter).into_iter();
                let others = others.filter_map(|other| Some((other, seen.value(other)?))).collect();
                self.popover = value.and_then(|value| Popover::new(parameter, seen.origin(parameter), value));
                (self.others, self.opened_in) = (others, self.acts_in);
            }
            Target::Revert => {
                if let Some(popover) = self.popover.take() {
                    let every = core::mem::take(&mut self.others).into_iter();
                    for (parameter, was) in every.chain([(popover.parameter(), popover.was())]) {
                        self.put(parameter, was);
                    }
                }
            }
            Target::Done => {
                if self.enter() {
                    self.popover = None;
                }
            }
            Target::Step(..)
            | Target::Slider(_)
            | Target::Text(_)
            | Target::Name
            | Target::Plot(_)
            | Target::Point(..)
            | Target::Inspector
            | Target::Bar
            | Target::Popover
            | Target::Head(_)
            | Target::Foot(_)
            | Target::Operator(_)
            // What is done by hand.
            | Target::Port(_)
            | Target::Line(..)
            | Target::Output(_)
            | Target::Cut
            | Target::Turn(_)
            | Target::Tidy
            | Target::Adopt
            | Target::Exchange(_)
            | Target::Copy
            | Target::Held
            | Target::List
            | Target::Spectrum
            | Target::Ground
            // Those of the screen lie on that.
            | Target::Screen
            | Target::Section(_)
            | Target::Pick(..)
            | Target::Nudge(..)
            | Target::Entry(_)
            | Target::Default(_)
            | Target::Export => {}
            Target::Choice(parameter, index) => self.choose(parameter, f64::from(index)),
            Target::Switch(parameter) => {
                // Off only where all of them are on.
                let seen = self.view.seen();
                let is_on = |own: Parameter| seen.value(own).is_some_and(|value| value > 0.0);
                let is_all = is_on(parameter) && self.others_of(parameter).into_iter().all(is_on);
                self.give_all(parameter, if is_all { 0.0 } else { 1.0 });
            }
            Target::Panel(operator) => self.open_panel(operator),
            Target::Panels => {
                let mut every = self.operators().to_vec();
                every.sort_unstable();
                for operator in every {
                    self.open_panel(operator);
                }
            }
            Target::Fold(operator) => self.panels.fold(self.shown(), operator),
            Target::Undo => self.go_back(false),
            Target::Redo => self.go_back(true),
            Target::Tab(tab) => {
                self.is_unfolded = !(self.is_unfolded && self.tab == tab);
                self.tab = tab;
            }
            Target::Close(operator) => self.panels.close(self.shown(), operator),
            Target::Every => {
                let (shown, count) = (self.operator().unwrap_or(0), self.view.seen().operators);
                self.select((0..count).filter(|other| *other != shown).chain([shown]).collect());
                self.is_open |= self.docks.is_docked;
            }
            Target::Canvas => self.select(Vec::new()),
            Target::Part(part) => self.chosen = Some(part),
            Target::Open(is_open) => self.is_open = is_open,
            Target::Settings => self.open_the_screen(self.screen.is_none()),
        }
    }

    /// Does what the user means at the place at which that is meant.
    fn do_there(&mut self, act: Act, now: Instant) {
        self.acts_in = match self.places.acted() {
            Region::Popover => self.opened_in,
            own => own,
        };
        self.act(act, now);
    }

    /// Does what a key does while a popover is open: in its field, or to its value.
    fn press(&mut self, key: Key, keys: Modifiers, now: Instant) {
        let shown = self.shown();
        let Some(popover) = &mut self.popover else { return };
        if popover.hear(key, keys) {
            return;
        }
        let parameter = popover.parameter();
        let part = self.view.seen().parts.get(shown);
        if let Some(steps) = part.and_then(|part| popover.steps(key, part)) {
            self.turn_on(Some(parameter), now);
            self.enter();
            self.give(parameter, |value| {
                Wheel::default().turn((parameter, value), steps, keys)
            });
            return;
        }
        self.turn_on(None, now);
        match key {
            Key::Enter => self.click(Target::Done, keys),
            Key::Escape => self.click(Target::Revert, keys),
            Key::Home => self.give_all(parameter, parameter.range().0),
            Key::End => self.give_all(parameter, parameter.range().1),
            _ => {}
        }
    }

    /// Gives the value of the popover what is written in its field, and leaves that; false where it says no value.
    fn enter(&mut self) -> bool {
        let Some(popover) = &self.popover else { return true };
        let parameter = popover.parameter();
        if let Some(text) = popover.text() {
            let part = self.view.seen().parts.get(self.shown());
            let terms = self.terms.as_ref().map(|(_, terms)| terms);
            let value = part
                .zip(terms)
                .and_then(|(part, terms)| meaning::typed(&text, parameter, part, terms));
            let Some(value) = value else { return false };
            self.give_all(parameter, value);
        }
        self.popover.iter_mut().for_each(Popover::leave);
        true
    }

    /// Leaves the field of a value that goes elsewhere.
    fn leave(&mut self, parameter: Parameter) {
        let own = self
            .popover
            .iter_mut()
            .filter(|popover| popover.parameter() == parameter);
        own.for_each(Popover::leave);
    }

    /// Gives a parameter the value that comes from the one that it has, and as much more to the same of the other operators
    /// that are selected with its own, in a movement that others go on with.
    fn give(&mut self, parameter: Parameter, next: impl FnOnce(f64) -> f64) {
        if let Some(value) = self.hold(parameter) {
            self.take(parameter, next(value));
        }
    }

    /// Gives all of them the same value.
    fn give_all(&mut self, parameter: Parameter, next: f64) {
        self.put(parameter, next);
        for other in self.others_of(parameter) {
            self.put(other, next);
        }
    }

    /// Gives a parameter a value, in one movement, before which any other one of it ends.
    fn put(&mut self, parameter: Parameter, next: f64) {
        self.leave(parameter);
        if self.held.iter().any(|held| held.parameter == parameter) {
            self.let_go();
        }
        let value = self.view.seen().value(parameter);
        if value.is_some_and(|value| next.to_bits() != value.to_bits()) {
            self.view.edit(Edit::Begin(parameter));
            self.view.change(&mut self.step, parameter, next);
            self.view.edit(Edit::End(parameter));
            self.view.call();
        }
    }

    /// The value that a user holds from now on, until it is let go: none where another state or another patch of its part has
    /// come meanwhile, whose value is not the one that the pointer holds.
    fn hold(&mut self, parameter: Parameter) -> Option<f64> {
        self.leave(parameter);
        let seen = self.view.seen();
        let (origin, value) = (seen.origin(parameter), seen.value(parameter)?);
        if let Some(held) = self.held.iter().find(|held| held.parameter == parameter) {
            return (held.origin == origin).then_some(value);
        }
        self.held.push(Held {
            parameter,
            origin,
            from: value,
            has_begun: false,
        });
        Some(value)
    }

    /// Takes one of those on to where it goes, and the same of the other operators that are selected with its own as far from
    /// where each has been.
    fn take(&mut self, parameter: Parameter, next: f64) {
        let from = |held: &[Held], own: Parameter| held.iter().find(|held| held.parameter == own).map(|held| held.from);
        let Some(first) = from(&self.held, parameter) else {
            return;
        };
        self.move_on(parameter, next);
        for other in self.others_of(parameter) {
            if self.hold(other).is_some()
                && let Some(own) = from(&self.held, other)
            {
                self.move_on(other, grip::shifted(other, own, next - first));
            }
        }
    }

    /// The same of one alone.
    fn move_on(&mut self, parameter: Parameter, next: f64) {
        let value = self.view.seen().value(parameter);
        let mut own = self.held.iter_mut().filter(|held| held.parameter == parameter);
        let Some(held) = own
            .next()
            .filter(|_| value.is_some_and(|value| next.to_bits() != value.to_bits()))
        else {
            return;
        };
        if !core::mem::replace(&mut held.has_begun, true) {
            self.view.edit(Edit::Begin(parameter));
        }
        self.view.change(&mut self.step, parameter, next);
        self.view.call();
    }

    /// Takes a point of a plot along with the pointer: its level, and the rate of the segment to it.
    fn reshape(&mut self, (whose, point): (Whose, u8), by: [f64; 2], keys: Modifiers) {
        let shown = self.shown();
        let place = self.places.last_of(Target::Plot(whose), self.acts_in);
        let seen = self.view.seen();
        let (Some(part), Some((_, terms))) = (seen.parts.get(shown), &self.terms) else {
            return;
        };
        let (pull, origin) = (self.pull.map(|(pull, _)| pull), seen.origin_of(shown));
        let pull = pull.or_else(|| Pull::new((whose, point), place?, (origin, part), terms));
        let Some(mut pull) = pull.filter(|pull| pull.is_of(origin)) else {
            return;
        };
        let next = pull.go(by, keys, part, terms);
        self.pull = Some((pull, self.acts_in));
        for (own, next) in next {
            let parameter = Parameter::Part(u16::try_from(shown).unwrap_or(u16::MAX), own);
            if self.hold(parameter).is_some() {
                self.take(parameter, next);
            }
        }
    }

    /// Takes a parameter's value along with the pointer, which goes so far down.
    fn pull(&mut self, parameter: Parameter, down: f64, keys: Modifiers) {
        if let Some(value) = self.hold(parameter) {
            let grip = self.grip.get_or_insert_with(|| Grip::new(parameter, value));
            let next = grip.go(down, keys);
            self.take(parameter, next);
        }
    }

    /// The same by the slider of its popover.
    fn slide(&mut self, parameter: Parameter, next: impl FnOnce(&mut Popover) -> f64) {
        if self.hold(parameter).is_some()
            && let Some(popover) = &mut self.popover
        {
            let next = next(popover);
            self.take(parameter, next);
        }
    }

    /// The same by so many steps, from between two of them to the next.
    fn step(&mut self, parameter: Parameter, steps: i8, keys: Modifiers) {
        if let Some(value) = self.hold(parameter) {
            let next = Wheel::default().turn((parameter, value), f64::from(steps), keys);
            self.take(parameter, next);
        }
    }

    /// Has a button that is held take its value on once it is time, and says when it is the next time.
    fn go_on(&mut self, now: Instant) -> Option<Instant> {
        let stepping = self.stepping.as_mut()?;
        let next = *stepping.next.get_or_insert(now + AGAIN[0]);
        let Stepping {
            parameter, steps, keys, ..
        } = *stepping;
        if now < next {
            return Some(next);
        }
        stepping.next = Some(now + AGAIN[1]);
        // For as long as the pointer is over it.
        if self.places.touches(Target::Step(parameter, steps))[0] {
            self.step(parameter, steps, keys);
        }
        Some(now + AGAIN[1])
    }

    /// Lets go of what the pointer holds.
    fn let_go(&mut self) {
        (self.grip, self.pull, self.stepping, self.grabbed) = (None, None, None, None);
        let held = core::mem::take(&mut self.held);
        for held in held.iter().filter(|held| held.has_begun) {
            self.view.edit(Edit::End(held.parameter));
            self.view.call();
        }
    }
}

impl Drop for Overview {
    fn drop(&mut self) {
        self.stop_trying();
        self.let_go();
        self.popover = None;
        self.end_step();
    }
}

impl Content for Overview {
    fn begin(&mut self, waker: Waker) {
        self.view.wake_by(move || waker.wake());
    }

    fn show(&mut self, frame: &mut Frame<'_>) -> Next {
        let moves = self.hear_the_output(frame.now, &frame.look.settings);
        let is_other = self.view.look();
        self.dock(frame.look.settings.docks);
        self.list.is_tried = frame.look.settings.is_tried;
        // What a button that is held takes on ends with that, and what a wheel has moved ends by itself.
        let waits = self.stepping.is_some() || self.turned.is_some();
        let again = self.go_on(frame.now).or_else(|| self.come_to_rest(frame.now));
        self.keep_up(frame.look.settings.times);
        self.keep_the_name();
        // By what is still open, which a state that has come meanwhile may have closed.
        self.show_keys(frame.look.settings.keyboard);
        let steps = (self.view.steps(), self.step.is_none());
        let mut is_settled = true;
        if is_other || waits || !self.by.as_ref().is_some_and(|by| by.is(frame, steps)) {
            self.kept = self.draw(frame);
            self.by = Some(By::new(frame, steps));
            // The pointer may lie over another thing now, by which that looks otherwise, or what is done by hand.
            let before = self.hands.goes_to(&self.places);
            is_settled = !self.places.end() && before == self.hands.goes_to(&self.places);
        }
        self.finish(frame);
        if !is_settled {
            self.by = None;
        }
        if !is_settled || moves || !self.view.sleep() {
            Next::Frame
        } else {
            again.map_or(Next::Change, Next::At)
        }
    }

    fn hear(&mut self, event: Event, now: Instant) -> bool {
        self.by = None;
        let before = self.takes();
        match event {
            Event::Pointer(pointer) => {
                if matches!(pointer, Pointer::Pressed(..)) {
                    self.typing.come(true);
                }
                if matches!(pointer, Pointer::Pressed(Button::Primary, ..)) {
                    // What was held is so no longer, where nobody has said that it was let go.
                    self.let_go();
                }
                // What has been begun with the graph goes to where the pointer is, whatever that does there.
                let before = self.hands.goes_to(&self.places);
                let (act, is_other) = self.places.hear(pointer, self.scale);
                let is_other = is_other || before != self.hands.goes_to(&self.places);
                if let Some(act) = act {
                    self.do_there(act, now);
                }
                self.try_out();
                return is_other;
            }
            // Those that were on their way as the editor gave the keyboard back are nobody's.
            Event::Key(..) | Event::Written(_) if before == Takes::None => return false,
            Event::Key(key, keys) => {
                self.strike(key, keys, now);
                self.try_out();
            }
            Event::Written(sign) => self.write(sign.encode_utf8(&mut [0; 4]), now),
            Event::Focused(has) => {
                self.typing.has_keys = has;
                self.typing.come(has);
            }
            _ => return false,
        }
        before != Takes::None || self.takes() != Takes::None
    }

    fn takes_keys(&self) -> Takes {
        self.takes()
    }

    fn wishes(&mut self, settings: &settings::Settings) -> Option<settings::Settings> {
        if self.changes.is_empty() {
            return None;
        }
        let mut own = settings.clone();
        for (name, value) in core::mem::take(&mut self.changes) {
            own.set(name, &value);
        }
        Some(own).filter(|own| own != settings)
    }

    fn exports(&mut self) -> bool {
        core::mem::take(&mut self.exports)
    }

    fn menu(&mut self) -> Option<Menu> {
        self.menu.take()
    }

    fn clip(&mut self) -> Option<Clip> {
        self.clip.take()
    }

    fn compose(&mut self, composition: Composition) -> bool {
        self.by = None;
        self.compose_the_name(composition)
    }

    fn writes_at(&self) -> Option<[f64; 4]> {
        self.naming.as_ref().and_then(|own| own.writing.place())
    }

    fn paste(&mut self, text: &str, now: Instant) -> bool {
        // The user may have left the field meanwhile.
        let is_written = matches!(self.takes(), Takes::Text | Takes::Words);
        if is_written {
            self.by = None;
            self.write(text, now);
        }
        is_written
    }
}

/// A frame's own: how it is drawn, where the pointer finds what, and the window's size in logical pixels.
#[derive(Debug)]
struct Page<'a> {
    paint: Paint<'a>,
    places: &'a mut Places,
    size: [f64; 2],
    /// The strip's height.
    strip: f64,
    /// How many operators play.
    operators: usize,
}

impl Page<'_> {
    /// Where the graph lies, beside the inspector where that is open, and the table.
    fn graph_and_table(&self, is_beside: bool) -> ([f64; 4], Option<[f64; 4]>) {
        places_above(self.size, is_beside, (self.strip, self.operators))
    }

    /// The product's name and the parts' numbers: from where on the header has room behind them.
    fn header(&mut self, parts: &[Part], shown: usize) -> f64 {
        let (paint, wide) = (&mut self.paint, self.size[0]);
        paint.solid([0.0, 0.0, wide, HEADER], paint.theme.panel);
        paint.rule(HEADER, [0.0, wide]);
        let (sign, accent) = (paint.grid.rect([16.0, 15.0, 22.0, 22.0]), paint.theme.accent);
        let radius = paint.grid.at(paint.theme.radius[1]);
        paint.scene.rounded(sign, radius, 0, accent, accent);
        // The same in every language.
        let (apart, name) = if paint.theme.labels == Labels::Upper {
            (4.0, "KEPTONE")
        } else {
            (0.4, "Keptone")
        };
        let style = Style {
            apart,
            ..paint.style(Face::SansBold, 15.0)
        };
        paint.words(style, [46.0, 31.0], name);
        self.parts(parts, shown) + 10.0
    }

    /// How many voices sound, of how many there are, at the left of the button of the settings, and what that is where there is
    /// room for it.
    fn voices(&mut self, settings: &Settings) {
        let every = project::number_of("voice.count").and_then(|number| settings.get(number));
        let Some(project::Value::Integer(every)) = every else {
            return;
        };
        let (paint, right) = (&mut self.paint, self.size[0] - 56.0);
        let place = [right, 30.0, right - VOICES];
        paint.leave(Live::Voices { every, place });
        // As wide as if all of them sounded, so that it stays where it is.
        let style = paint.style(Face::Mono, 12.0);
        let widest = paint.width(style, &format!("{every} / {every}"));
        let (label, name) = (paint.label(), paint.named("Sounding"));
        let end = right - widest - 10.0;
        if end - paint.width(label, &name) >= VOICES {
            paint.cut_before(label, [end, 30.0, end - VOICES], &name);
        }
    }

    /// The patch's name, in a field in which a user may write it.
    fn name(&mut self, left: f64, name: &str, writing: Option<&mut Writing>, has_keys: bool) {
        let place = [left, 9.0, 440.0 - left, 33.0];
        self.places.note(place, Target::Name);
        let paint = &mut self.paint;
        let border = match self.places.touches(Target::Name) {
            _ if writing.is_some() => paint.theme.accent,
            [_, true] => paint.theme.accent,
            [true, false] => paint.theme.text_secondary,
            _ => paint.theme.rule,
        };
        paint.field(place, border);
        let (from, to, style) = (left + 15.0, 440.0 - 15.0, paint.style(Face::Mono, 14.0));
        if let Some(writing) = writing {
            let (across, down) = ([from, to], [place[1], place[1] + place[3]]);
            writing.draw(paint, (across, down, 30.0), (style, name), has_keys);
        } else if name.trim().is_empty() {
            let none = paint.named("No name");
            paint.cut(paint.beside(Face::Sans, 12.0), [from, 30.0, to - from], &none);
        } else {
            paint.cut(style, [from, 30.0, to - from], name);
        }
    }

    /// The button that opens the screen of the settings, or closes it.
    fn settings(&mut self, is_open: bool) {
        let place = [self.size[0] - 40.0, 9.0, 24.0, 33.0];
        self.places.note(place, Target::Settings);
        let theme = self.paint.theme;
        let colour = if is_open {
            self.paint.boxed(place, theme.accent, theme.accent);
            theme.accent_ink
        } else {
            self.paint.button(place, self.places.touches(Target::Settings));
            theme.text
        };
        self.paint.gear([place[0] + 12.0, 25.5], colour);
    }

    /// The buttons that take the last step back and do it again, where there is one.
    fn steps(&mut self, are_there: [bool; 2]) {
        for (((target, to), left), is_there) in [(Target::Undo, -1.0), (Target::Redo, 1.0)]
            .into_iter()
            .zip(STEPS)
            .zip(are_there)
        {
            let place = [left, 9.0, 24.0, 33.0];
            self.places.note(place, target);
            self.paint.button(place, self.places.touches(target));
            let theme = self.paint.theme;
            let colour = if is_there { theme.text } else { theme.rule };
            self.paint.turn([left + 12.0, 25.5], to, colour);
        }
    }

    /// The numbers of the parts where there are several, the one that is shown standing out, and where they end.
    fn parts(&mut self, parts: &[Part], shown: usize) -> f64 {
        if parts.len() < 2 {
            return PARTS;
        }
        let place = |left: f64, wide: f64| [left, 9.0, wide, 33.0];
        if parts.len() <= NUMBERS {
            let mut left = PARTS;
            for (number, part) in parts.iter().enumerate() {
                self.part(place(left, NUMBER), number, part.on, number == shown);
                left += NUMBER;
            }
            return left;
        }
        // The one before, how many there are, and the next one.
        let (before, next) = (shown.checked_sub(1), Some(shown + 1).filter(|next| *next < parts.len()));
        for (to, left, way) in [(before, PARTS, -1.0), (next, PARTS + 80.0, 1.0)] {
            let place = place(left, 24.0);
            let theme = self.paint.theme;
            let touches = to.map_or([false; 2], |to| self.places.touches(Target::Part(to)));
            self.paint.button(place, touches);
            let colour = if to.is_some() { theme.text } else { theme.rule };
            self.paint.chevron([left + 12.0, 25.5], way, colour);
            if let Some(to) = to {
                self.places.note(place, Target::Part(to));
            }
        }
        let is_on = parts.get(shown).is_some_and(|part| part.on);
        let style = if is_on {
            self.paint.style(Face::Mono, 12.0)
        } else {
            self.paint.beside(Face::Mono, 12.0)
        };
        let words = format!("{}/{}", shown + 1, parts.len());
        self.paint.centred(style, [PARTS + 52.0, 30.0, 54.0], &words);
        PARTS + 104.0
    }

    /// The number of a part: dimmed and with a stroke through it where the part is off.
    fn part(&mut self, place: [f64; 4], number: usize, is_on: bool, is_shown: bool) {
        let target = Target::Part(number);
        self.places.note(place, target);
        let theme = self.paint.theme;
        let colour = if is_shown {
            self.paint.boxed(place, theme.accent, theme.accent);
            theme.accent_ink
        } else {
            self.paint.button(place, self.places.touches(target));
            if is_on { theme.text } else { theme.text_secondary }
        };
        let middle = 0.5f64.mul_add(place[2], place[0]);
        let style = Style {
            colour,
            ..self.paint.style(Face::Mono, 14.0)
        };
        self.paint
            .centred(style, [middle, 30.0, place[2]], &(number + 1).to_string());
        if !is_on {
            self.paint.level([middle - 8.0, 25.0, 16.0, 1.0], colour);
        }
    }

    /// The number of a part's algorithm, or that it plays a graph that the user has drawn, and beside it what goes to the one
    /// before and to the next.
    fn algorithm(&mut self, part: usize, patch: &Patch) {
        const PLACE: [f64; 4] = ALGORITHM;
        let Some(parameter) = algorithm_of(part) else {
            return;
        };
        let (paint, places) = (&mut self.paint, &mut *self.places);
        let is_over = places.touches(Target::Value(parameter))[0];
        let border = if is_over {
            paint.theme.text_secondary
        } else {
            paint.theme.rule
        };
        paint.field(PLACE, border);
        places.note(PLACE, Target::Value(parameter));
        paint.words(paint.label(), [467.0, 30.0], &paint.named("Algorithm"));
        let (least, most) = parameter.range();
        let number = if patch.user_graph.is_played() {
            paint.cut(
                paint.style(Face::SansBold, 13.0),
                [556.0, 30.0, 46.0],
                &paint.named("User"),
            );
            most
        } else {
            let number = patch.voice.algorithm.number();
            paint.words(paint.style(Face::Mono, 16.0), [562.0, 31.0], &number.to_string());
            f64::from(number)
        };
        for (step, left, end) in [(-1, 612.0, least), (1, 640.0, most)] {
            let is_there = number.to_bits() != end.to_bits();
            let (place, target) = ([left, PLACE[1], 24.0, PLACE[3]], Target::Step(parameter, step));
            paint.button(place, places.touches(target));
            places.note(place, target);
            let colour = if is_there { paint.theme.text } else { paint.theme.rule };
            let middle = [left + 0.5 * place[2], place[1] + 0.5 * place[3]];
            paint.chevron(middle, f64::from(step), colour);
        }
    }

    /// The list of the algorithms, below the field that says which one a part's patch plays.
    fn picker(&mut self, picker: &Picker, (number, part): (usize, &Part)) {
        let Some(parameter) = algorithm_of(number) else { return };
        let Parameter::Part(_, own) = parameter else { return };
        let before = self.places.go_to(Region::List);
        let mut fields = Fields {
            paint: &mut self.paint,
            places: &mut *self.places,
            view: room_of(self.size),
            number: u16::try_from(number).unwrap_or(u16::MAX),
            part,
            selected: &[],
            terms: None,
            open: None,
            pull: None,
        };
        picker.draw(&mut fields, ALGORITHM, (parameter, part.value(own).unwrap_or_default()));
        self.places.go_to(before);
    }

    /// The graph, with what its operators do, of which a click selects one, and what a user does with it, beside the inspector
    /// where that is open. How far it is from one column to the next there, and from one row; and where the controls of the
    /// line lie that is selected.
    fn graph(
        &mut self,
        (number, part): (usize, &Part),
        (terms, open): (Option<&Terms>, Option<Parameter>),
        selected: &[usize],
        (is_beside, hands, sketch): (bool, &Hands, &mut Sketch),
    ) -> ([f64; 2], Option<[f64; 4]>) {
        let (place, _) = self.graph_and_table(is_beside);
        let before = self.places.go_to(Region::Graph);
        self.paint.solid(place, self.paint.theme.canvas);
        self.places.note(place, Target::Canvas);
        let graph = hands::graph_of(&part.patch, self.operators);
        let marks = hands.marks(&graph, self.places, selected);
        let mut laid = Laid::default();
        self.paint.within(place, |paint| {
            backdrop::draw(paint, place);
            laid = sketch.draw(paint, place, part, terms, marks);
        });
        for line in &laid.lines {
            self.places
                .note_line(place, line.way.clone(), Target::Line(line.from, line.to));
        }
        if let Some([left, top, wide, high]) = laid.output {
            let aside = 0.5 * (places::LEAST - high);
            let own = [left, top - aside, wide, places::LEAST];
            self.places.note_within(place, own, Target::Output(hands.is_drawing()));
        }
        for (operator, node) in laid.nodes.iter().enumerate() {
            self.places.note_within(place, *node, Target::Operator(operator));
            if let Some(gear) = canvas::gear_of(*node) {
                self.places.note_within(place, gear, Target::Panel(operator));
            }
            self.places
                .note_within(place, canvas::port_of(*node), Target::Port(operator));
        }
        let mut fields = Fields {
            paint: &mut self.paint,
            places: &mut *self.places,
            view: place,
            number: u16::try_from(number).unwrap_or(u16::MAX),
            part,
            selected: &[],
            terms,
            open,
            pull: None,
        };
        tools::draw(&mut fields, place, &laid, selected.len());
        let line = hands.line().and_then(|(from, to)| {
            let own = laid.lines.iter().find(|line| (line.from, line.to) == (from, to))?;
            tools::line(&mut fields, place, (from, to), (&own.way, &laid))
        });
        self.places.go_to(before);
        (laid.pitch, line)
    }

    /// The table of the operators below the graph, where the window has room for it.
    fn table(
        &mut self,
        (number, part): (usize, &Part),
        (terms, open): (Option<&Terms>, Option<Parameter>),
        (selected, rows): (&[usize], &mut Scroll),
        is_beside: bool,
    ) {
        let (_, Some(place)) = self.graph_and_table(is_beside) else {
            return;
        };
        let Ok(number) = u16::try_from(number) else { return };
        let over = match self.places.over() {
            Some(Target::Operator(operator)) => Some(operator),
            _ => None,
        };
        let before = self.places.go_to(Region::Table);
        // Whatever of it does nothing is not the graph's either.
        self.places.note(place, Target::Ground);
        let places = &mut *self.places;
        self.paint.within(place, |paint| {
            let mut fields = Fields {
                paint,
                places,
                view: place,
                number,
                part,
                selected,
                terms,
                open,
                pull: None,
            };
            table::draw(&mut fields, place, over, rows);
        });
        self.places.go_to(before);
    }

    /// The inspector on the right side, or what opens it.
    fn inspector(
        &mut self,
        (number, part): (usize, &Part),
        (terms, open, pull): (Option<&Terms>, Option<Parameter>, Option<Pull>),
        (inspector, selected): (&mut Inspector, &[usize]),
        is_open: bool,
    ) {
        let (wide, top) = (self.size[0], HEADER + 1.0);
        let before = self.places.go_to(Region::Inspector);
        if !is_open {
            let place = [wide - 38.0, top + 12.0, 24.0, 28.0];
            let target = Target::Open(true);
            self.places.note(place, target);
            self.paint.button(place, self.places.touches(target));
            self.paint
                .chevron([wide - 26.0, top + 26.0], -1.0, self.paint.theme.text);
            self.places.go_to(before);
            return;
        }
        let number = u16::try_from(number).unwrap_or(u16::MAX);
        let view = inspector_of(self.size, self.strip);
        let places = &mut *self.places;
        self.paint.within(view, |paint| {
            let mut fields = Fields {
                paint,
                places,
                view,
                number,
                part,
                selected,
                terms,
                open,
                pull,
            };
            inspector.draw(&mut fields);
        });
        self.places.go_to(before);
    }

    /// Shows where the keys are, above whatever may lie over that.
    fn ring(&mut self) {
        let window = [0.0, 0.0, self.size[0], self.size[1]];
        if let Some((place, view)) = self.places.focus_seen() {
            self.paint.ring(place, view.unwrap_or(window));
        }
    }

    /// The panel of an operator, and where it lies.
    fn panel(
        &mut self,
        panel: &mut Panel,
        (number, part): (usize, &Part),
        (terms, open, pull): (Option<&Terms>, Option<Parameter>, Option<Pull>),
    ) -> [f64; 4] {
        let (operator, is_folded) = (panel.operator(), panel.is_folded());
        let view = panel.place(room_of(self.size), Inspector::height(operator, part));
        let Ok(number) = u16::try_from(number) else { return view };
        let places = &mut *self.places;
        let before = places.go_to(Region::Panel(operator));
        self.paint.within(view, |paint| {
            let mut fields = Fields {
                paint,
                places: &mut *places,
                view,
                number,
                part,
                selected: &[operator],
                terms,
                open,
                pull,
            };
            panel.inspector().panel(&mut fields, operator, is_folded);
        });
        self.places.go_to(before);
        view
    }

    /// The popover of a value of the part that is shown.
    fn popover(
        &mut self,
        popover: &mut Popover,
        (number, part): (usize, &Part),
        (terms, selected): (Option<&Terms>, &[usize]),
        (beside, region, has_keys): ([f64; 4], Region, bool),
    ) {
        let Ok(number) = u16::try_from(number) else { return };
        let before = self.places.go_to(Region::Popover);
        let mut fields = Fields {
            paint: &mut self.paint,
            places: &mut *self.places,
            view: room_of(self.size),
            number,
            part,
            selected,
            terms,
            open: None,
            pull: None,
        };
        popover.draw(&mut fields, (beside, region), has_keys);
        self.places.go_to(before);
    }

    /// Where what lies beside which the popover stands of a value in a region, or above which where that is the table or the
    /// strip; a panel says that itself.
    fn beside(&self, region: Region, is_open: bool) -> [f64; 4] {
        let [wide, high] = self.size;
        let table = || self.graph_and_table(is_open).1;
        match region {
            Region::Strip => [0.0, high - self.strip, wide, self.strip],
            Region::Table => table().unwrap_or_else(|| inspector_of(self.size, self.strip)),
            _ => inspector_of(self.size, self.strip),
        }
    }

    /// The strip with its tabs, and what the one shows that is open.
    fn strip(
        &mut self,
        (number, part): (usize, &Part),
        (terms, open, pull): (Option<&Terms>, Option<Parameter>, Option<Pull>),
        tab: Option<Tab>,
    ) {
        let place @ [left, top, wide, _] = self.beside(Region::Strip, false);
        let Ok(number) = u16::try_from(number) else { return };
        let places = &mut *self.places;
        let before = places.go_to(Region::Strip);
        places.note(place, Target::Ground);
        self.paint.within(place, |paint| {
            paint.solid(place, paint.theme.panel);
            paint.rule(top, [left, wide]);
            let mut fields = Fields {
                paint,
                places: &mut *places,
                view: place,
                number,
                part,
                selected: &[],
                terms,
                open,
                pull,
            };
            let end = strip::names(&mut fields, place, tab);
            let own = strip::place_of(place);
            match tab {
                Some(Tab::Output) => {
                    let [_, beside] = beside_one_another(own);
                    fields.places.note(beside, Target::Spectrum);
                    let right = own[0] + own[2];
                    fields.paint.leave(Live::Output {
                        place: own,
                        words: [right, top + 18.5, (right - end).at_least(0.0)],
                        pointer: fields.places.pointer_over(Target::Spectrum).map(|[x, _]| x),
                    });
                }
                Some(tab) => strip::draw(&mut fields, own, tab),
                None => {}
            }
        });
        self.places.go_to(before);
    }
}

/// Where the scope and the spectrum lie in a place.
fn beside_one_another([left, top, wide, high]: [f64; 4]) -> [[f64; 4]; 2] {
    // A third of the width for the one, and the rest for the other.
    let share = (wide / 3.0).round();
    let beside = [left + share + 12.0, top, wide - share - 12.0, high];
    [[left, top, share, high], beside]
}

/// The scope, and beside it the spectrum, with what that says of the partial at the pointer, whose place from the left that is,
/// before a place beside the tabs.
pub(crate) fn output(
    paint: &mut Paint<'_>,
    place: [f64; 4],
    (says, pointer): ([f64; 3], Option<f64>),
    (scope, spectrum): (&Scope, &Spectrum),
) {
    let [field, beside] = beside_one_another(place);
    spectrum.draw(paint, beside);
    let [_, note] = spectrum.ends();
    let words = if let Some(x) = pointer {
        let own @ [hertz, level] = spectrum.read(x, beside);
        spectrum.mark(paint, beside, own);
        let [times, hertz] = [Unit::Ratio.text(hertz / note), Unit::Hertz.text(hertz)];
        let level = if level > spectrum.floor() {
            Unit::Decibel.text(level)
        } else {
            let floor = format!("\u{2212}{} dB", number(-spectrum.floor()));
            paint.language.with("below {1}", &[&floor])
        };
        format!("{times} \u{b7} {hertz} \u{b7} {level}")
    } else {
        format!("1 = {}", Unit::Hertz.text(note))
    };
    paint.cut_before(paint.beside(Face::Mono, 11.0), says, &words);
    paint.field(field, paint.theme.rule);
    let (grid, theme) = (paint.grid, paint.theme);
    let line = grid.stroke(theme.stroke[0]);
    let rect = grid.rect(field);
    let inner = Rect::new(rect.left + line, rect.top + line, rect.right - line, rect.bottom - line);
    let middle = i32::midpoint(inner.top, inner.bottom);
    let level = Rect::new(inner.left, middle, inner.right, middle + line);
    paint.scene.solid(level, theme.rule);
    scope.draw(paint.scene, inner, grid.at(1.5).at_least(1.0), theme.accent);
}
