// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What lies where in a frame, and what a pointer and keys do there (docs/UI.md §6, §7). Whoever draws a
//! frame notes each place on which a pointer acts with what it stands for, which stays the same from one
//! frame to the next though it is drawn elsewhere. So nothing is kept between two frames but what the
//! pointer is over, what it has pressed, and what the keys are about.

use crate::plot::Whose;
use crate::popover::{has_one, is_algorithm};
use crate::routes::{self, End};
use crate::screen::Which;
use crate::strip::Tab;
use crate::ways::{self, Way};
use keptone_host::parameters::Parameter;
use keptone_math::MinMax;
use keptone_platform::{Button, Modifiers, Pointer};

/// How far a pointer goes with its button pressed before it moves what it has pressed, in logical pixels.
const STILL: f64 = 3.0;

/// How near to a line the pointer finds it, and how large what it is to press is at the least.
const NEAR: f64 = 8.0;
pub(crate) const LEAST: f64 = 24.0;

/// What a place stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// A parameter's value.
    Value(Parameter),
    /// A button that takes the value so many steps on.
    Step(Parameter, i8),
    /// A button that gives it one of its few values.
    Choice(Parameter, u8),
    /// A button that turns it on or off.
    Switch(Parameter),
    /// An operator in the graph, or its row in the table.
    Operator(usize),
    /// What names the table's columns, by which every operator is selected.
    Every,
    /// Where its output leaves one in the graph, from which a line is drawn to where that is to go.
    Port(usize),
    /// A line of the graph, by the operator from which it goes and by where it ends.
    Line(usize, End),
    /// The voice's output below the graph, and whether a line is being drawn, which may go there.
    Output(bool),
    /// A button that takes the line away that is selected, and ones that have it be a modulation, or a feedback.
    Cut,
    /// The other two.
    Turn(bool),
    /// A button that has the editor find places for the operators of a graph.
    Tidy,
    /// A button that has the patch play the algorithm that its graph is, by other numbers of its operators or by their own.
    Adopt,
    /// A button by which two operators that are selected change places in the graph, or their values.
    Exchange(bool),
    /// A button that gives the others the values of the one that is shown.
    Copy,
    /// What lies about the controls of the line that is selected.
    Held,
    /// What lies about the graph.
    Canvas,
    /// The number of a part.
    Part(usize),
    /// The field with the name of a part's patch.
    Name,
    /// What lies about the inspector's controls, or those of a panel.
    Inspector,
    /// The bar that says which of them are to be seen.
    Bar,
    /// A button that opens the inspector, or closes it.
    Open(bool),
    /// A button that opens the panel of an operator.
    Panel(usize),
    /// The same for every operator that is selected.
    Panels,
    /// The head of a panel, by which it is moved.
    Head(usize),
    /// Its lower edge, by which it has more to show or less.
    Foot(usize),
    /// A button that leaves nothing of a panel but its head, or has all of it again.
    Fold(usize),
    /// A button that closes a panel.
    Close(usize),
    /// The name of what the strip below the graph can show.
    Tab(Tab),
    /// A button that takes the user's last step back, and one that does it again.
    Undo,
    /// The other one.
    Redo,
    /// The spectrum, which says what is where the pointer is.
    Spectrum,
    /// What lies about everything that there is.
    Ground,
    /// The popover of a value, about its controls.
    Popover,
    /// The slider that has a value where the pointer is.
    Slider(Parameter),
    /// The field in which it is written.
    Text(Parameter),
    /// The plot of an envelope.
    Plot(Whose),
    /// A point in it, 0 to 3.
    Point(Whose, u8),
    /// A button that closes the popover, and before that gives the value back that there was.
    Revert,
    /// The same without that.
    Done,
    /// A button that opens the screen of the settings, or closes it.
    Settings,
    /// What lies about the algorithms in the list of them.
    List,
    /// What lies about its controls.
    Screen,
    /// The name of one of its sections.
    Section(u8),
    /// A button that gives a setting one of the values that it may have.
    Pick(Which, u16),
    /// One that takes a number on to the next one up, or down.
    Nudge(Which, bool),
    /// The field in which one is written.
    Entry(Which),
    /// A button that gives a setting its default.
    Default(Which),
    /// The one by which the theme is written into a file.
    Export,
}

impl Target {
    /// Whether a pointer that has pressed it in a region takes it along: an operator in the graph alone.
    const fn goes_along(self, region: Region) -> bool {
        matches!((self, region), (Self::Operator(_), Region::Graph))
            || matches!(
                self,
                Self::Value(_)
                    | Self::Port(_)
                    | Self::Line(..)
                    | Self::Bar
                    | Self::Slider(_)
                    | Self::Text(_)
                    | Self::Entry(_)
                    | Self::Name
                    | Self::Point(..)
                    | Self::Head(_)
                    | Self::Foot(_)
            )
    }

    /// The parameter whose value it is about, but for those of the settings.
    #[must_use]
    pub const fn parameter(self) -> Option<Parameter> {
        match self {
            Self::Value(own)
            | Self::Step(own, _)
            | Self::Slider(own)
            | Self::Text(own)
            | Self::Choice(own, _)
            | Self::Switch(own) => Some(own),
            _ => None,
        }
    }

    /// Whether it does something as soon as it is pressed, and for as long as it is held.
    const fn is_held(self) -> bool {
        matches!(
            self,
            Self::Step(..) | Self::Slider(_) | Self::Text(_) | Self::Entry(_) | Self::Name
        )
    }

    /// Whether keys go to it, as a click does something there that is not about where it is.
    #[must_use]
    pub fn is_goal(self) -> bool {
        if let Self::Value(parameter) = self {
            return has_one(parameter) || is_algorithm(parameter);
        }
        matches!(
            self,
            Self::Step(..)
                | Self::Choice(..)
                | Self::Switch(_)
                | Self::Operator(_)
                | Self::Port(_)
                | Self::Line(..)
                | Self::Output(true)
                | Self::Cut
                | Self::Turn(_)
                | Self::Tidy
                | Self::Adopt
                | Self::Exchange(_)
                | Self::Copy
                | Self::Every
                | Self::Part(_)
                | Self::Name
                | Self::Open(_)
                | Self::Panel(_)
                | Self::Panels
                | Self::Fold(_)
                | Self::Close(_)
                | Self::Tab(_)
                | Self::Undo
                | Self::Redo
                | Self::Settings
                | Self::Section(_)
                | Self::Pick(..)
                | Self::Nudge(..)
                | Self::Entry(_)
                | Self::Default(_)
                | Self::Export
        )
    }
}

/// The regions of the editor, in each of which the same value may have a place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Region {
    /// The header, and what lies about everything.
    #[default]
    Header,
    /// The graph.
    Graph,
    /// The table of the operators below that.
    Table,
    /// The inspector beside both.
    Inspector,
    /// The strip below them.
    Strip,
    /// The panel of an operator.
    Panel(usize),
    /// The popover of a value.
    Popover,
    /// The list of the algorithms.
    List,
    /// The names of the settings' sections.
    Sections,
    /// The settings of one of them.
    Settings,
}

/// What a user does by a pointer, or by keys at a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// Presses the first button with these keys held, and lets it go at the same place.
    Click(Target, Modifiers),
    /// Presses what does something as soon as it is pressed, at a place of the window.
    Press(Target, [f64; 2], Modifiers),
    /// Moves what it has pressed, by so many pixels to the right and down since the last time, with these keys held.
    Drag(Target, [f64; 2], Modifiers),
    /// Lets go of what it has moved, or what it has held.
    Drop(Target),
    /// Turns a wheel there, by so many notches up.
    Scroll(Target, f64, Modifiers),
    /// Asks what else there is to it, by a click of the second button at a place of the window.
    Ask(Target, [f64; 2]),
}

/// What the pointer holds.
#[derive(Debug, Clone, Copy)]
struct Press {
    target: Target,
    region: Region,
    keys: Modifiers,
    /// Where it has pressed it, or from where on it moves it.
    from: [f64; 2],
    /// Whether it moves it already, or holds it, so that it means no click.
    is_moved: bool,
}

/// A place of a frame, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noted {
    /// What is to be seen of it, which may be nothing, and all of it.
    seen: [f64; 4],
    pub(crate) whole: [f64; 4],
    /// The view in which it lies, where that may move, and how far that has to be moved down to show all of it, or up below
    /// 0.
    pub(crate) view: Option<[f64; 4]>,
    hidden: f64,
    pub(crate) target: Target,
    pub(crate) region: Region,
}

impl Noted {
    /// Its middle, also where nothing of it is to be seen.
    pub(crate) fn middle(&self) -> [f64; 2] {
        [0, 1].map(|n: usize| 0.5f64.mul_add(self.whole[n + 2], self.whole[n]))
    }
}

/// What a user does something by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum By {
    #[default]
    Pointer,
    Keys,
}

/// The places of a frame, each above those before it.
#[derive(Debug, Default)]
pub struct Places {
    /// Those of the last whole frame: by them it is known what the pointer is over, also while the next
    /// frame is drawn, whose own places come one after another.
    last: Vec<Noted>,
    next: Vec<Noted>,
    /// The ways of the graph's lines in both, of which the pointer finds the nearest one where nothing else lies.
    ways: [Vec<(Target, Vec<[f64; 2]>)>; 2],
    /// In which region those lie that are being noted.
    region: Region,
    /// In which one that lay which the last act was about.
    acted: Region,
    /// Where the pointer is, if it is over the window.
    pointer: Option<[f64; 2]>,
    /// What it has pressed, for as long as it holds that.
    press: Option<Press>,
    /// The same by its second button, where the first one holds nothing.
    asked: Option<(Target, Region)>,
    /// What a wheel turns, for as long as the pointer stays where it is: what it moves may take another thing there.
    turned: Option<(Target, Region)>,
    /// What the keys are about, what they have been about before, the last one last, whether they have gone there, and
    /// whether that is to be seen.
    focus: Option<Noted>,
    been: Vec<Noted>,
    by_keys: bool,
    is_shown: bool,
    /// Whether they have gone somewhere since the last frame, so that this is to be seen as a whole in the next one.
    is_new: bool,
    /// Where they are to go once a frame has that.
    wanted: Option<(Target, Region)>,
    /// Which of the two has done something last.
    by: By,
}

impl Places {
    /// Notes a place of the frame that is being drawn, by its left and its upper edge, its width and its
    /// height.
    pub fn note(&mut self, place: [f64; 4], target: Target) {
        self.next.push(Noted {
            seen: place,
            whole: place,
            view: None,
            hidden: 0.0,
            target,
            region: self.region,
        });
    }

    /// Notes a line by its corners, which the pointer finds within a few pixels of it, and by its middle for the keys, as far
    /// as that is to be seen in a view.
    pub fn note_line(&mut self, view: [f64; 4], way: Vec<[f64; 2]>, target: Target) {
        if let Some([x, y]) = routes::middle(&way) {
            let place = [x - 0.5 * LEAST, y - 0.5 * LEAST, LEAST, LEAST];
            self.note_within(view, place, target);
        }
        self.ways[1].push((target, way));
    }

    /// Has those that are noted from now on lie in another region, and says in which they have lain.
    pub const fn go_to(&mut self, region: Region) -> Region {
        core::mem::replace(&mut self.region, region)
    }

    /// In which region that lies which the last act is about.
    #[must_use]
    pub const fn acted(&self) -> Region {
        self.acted
    }

    /// The same of one of which nothing is to be seen beyond another place.
    pub fn note_within(&mut self, view: [f64; 4], place: [f64; 4], target: Target) {
        let sides = |n: usize| {
            let first = place[n].at_least(view[n]);
            let last = (place[n] + place[n + 2]).at_most(view[n] + view[n + 2]);
            [first, (last - first).at_least(0.0)]
        };
        let ([left, wide], [top, high]) = (sides(0), sides(1));
        let below = place[1] + place[3] - view[1] - view[3];
        let hidden = if below > 0.0 {
            below
        } else {
            (place[1] - view[1]).at_most(0.0)
        };
        self.next.push(Noted {
            seen: [left, top, wide, high],
            whole: place,
            view: Some(view),
            hidden,
            target,
            region: self.region,
        });
    }

    /// Ends a frame, whose places are those that there are from now on. True where the pointer is over
    /// something else by them than by those by which it was drawn, so that it is to be drawn again.
    pub fn end(&mut self) -> bool {
        let before = self.touched();
        core::mem::swap(&mut self.last, &mut self.next);
        self.next.clear();
        self.ways.swap(0, 1);
        self.ways[1].clear();
        let wanted = self.wanted.take().and_then(|wanted| {
            let own = self.last.iter().rfind(|own| (own.target, own.region) == wanted);
            own.copied()
        });
        let is_other = if let Some(own) = wanted {
            self.focus_on(own);
            self.by_keys && self.is_shown
        } else {
            self.stay()
        };
        before != self.touched() || is_other
    }

    /// Has the keys be about what they were about, wherever that lies by now, or about something else where it has gone:
    /// true where that is so and is to be seen.
    fn stay(&mut self) -> bool {
        let Some(own) = self.focus else { return false };
        let there = |own: &Noted| {
            let is_own = |other: &&Noted| (other.target, other.region) == (own.target, own.region);
            self.last.iter().rfind(is_own).copied()
        };
        if let Some(own) = there(&own) {
            self.focus = Some(own);
            return false;
        }
        self.been.retain(|own| {
            self.last
                .iter()
                .any(|other| (other.target, other.region) == (own.target, own.region))
        });
        self.focus = ways::instead(&self.last, &own, &self.been);
        self.by_keys && self.is_shown
    }

    /// What lies at a point, and in which region.
    fn at(&self, [x, y]: [f64; 2]) -> Option<(Target, Region)> {
        let is_within =
            |[left, top, wide, high]: [f64; 4]| (left..left + wide).contains(&x) && (top..top + high).contains(&y);
        let own = self.last.iter().rfind(|own| is_within(own.seen))?;
        // Of a plot's points that lie close together the nearest one, and so of the graph's ports and the middles of its
        // lines; the last of those that are as near.
        let is_one = |own: &&Noted| {
            let is_small = matches!(own.target, Target::Point(..) | Target::Port(_) | Target::Line(..));
            is_small && is_within(own.seen)
        };
        let far = |own: &Noted| {
            let [middle_x, middle_y] = own.middle();
            let [aside, down] = [middle_x - x, middle_y - y];
            aside.mul_add(aside, down * down)
        };
        let nearest = is_one(&own).then(|| {
            let others = self.last.iter().filter(|other| other.region == own.region);
            let every = others.filter(is_one);
            every.reduce(|nearest, one| if far(one) <= far(nearest) { one } else { nearest })
        });
        let own = nearest.flatten().unwrap_or(own);
        let is_line = matches!(own.target, Target::Canvas | Target::Line(..));
        let line = is_line.then(|| self.nearest_line([x, y])).flatten();
        Some((line.unwrap_or(own.target), own.region))
    }

    /// The line that lies the nearest to a point, if it lies near to it at all.
    fn nearest_line(&self, [x, y]: [f64; 2]) -> Option<Target> {
        let far = |pair: &[[f64; 2]]| {
            let side = |n: usize, at: f64| {
                let [one, other] = [pair[0][n], pair[1][n]];
                at - at.at_least(one.at_most(other)).at_most(one.at_least(other))
            };
            side(0, x).hypot(side(1, y))
        };
        let every = self.ways[0].iter().map(|(target, way)| {
            let far = way.windows(2).map(far).fold(f64::INFINITY, f64::at_most);
            (*target, far)
        });
        let nearest = every.reduce(|nearest, one| if one.1 < nearest.1 { one } else { nearest });
        nearest.filter(|(_, far)| *far <= NEAR).map(|(target, _)| target)
    }

    /// Everything that the pointer finds in the last whole frame, with all of its place, also where a view hides some of it.
    pub fn every(&self) -> impl Iterator<Item = (Target, [f64; 4])> + '_ {
        self.last.iter().map(|own| (own.target, own.whole))
    }

    /// Where the last whole frame has a target in a region.
    #[must_use]
    pub fn last_of(&self, target: Target, region: Region) -> Option<[f64; 4]> {
        place_of(&self.last, target, region)
    }

    /// Where the frame that is being drawn has one.
    #[must_use]
    pub fn place_of(&self, target: Target, region: Region) -> Option<[f64; 4]> {
        place_of(&self.next, target, region)
    }

    /// What the pointer is over, or holds: that which it has pressed is what it is about until it
    /// lets go.
    #[must_use]
    pub fn over(&self) -> Option<Target> {
        self.touched().map(|(target, _)| target)
    }

    /// Where the user is: where the pointer is, or in the middle of what the keys are about, whichever of them has done
    /// something last.
    #[must_use]
    pub fn hand(&self) -> Option<[f64; 2]> {
        let own = self.focus.filter(|_| self.by == By::Keys);
        own.map(|own| own.middle()).or(self.pointer)
    }

    /// What lies there, whatever the pointer holds.
    #[must_use]
    pub fn under(&self) -> Option<Target> {
        let own = self.focus.filter(|_| self.by == By::Keys);
        own.map(|own| own.target)
            .or_else(|| self.at(self.pointer?).map(|(target, _)| target))
    }

    /// The same with the region in which that lies.
    fn touched(&self) -> Option<(Target, Region)> {
        let over = self.at(self.pointer?)?;
        let is_so = self.press.is_none_or(|press| (press.target, press.region) == over);
        is_so.then_some(over)
    }

    /// Whether the pointer is over a target, and whether it has pressed it.
    #[must_use]
    pub fn touches(&self, target: Target) -> [bool; 2] {
        [self.over() == Some(target), self.pressed() == Some(target)]
    }

    /// Whether it does either to one in the region in which the next one is noted, of several that are the same.
    #[must_use]
    pub fn is_touched_here(&self, target: Target) -> bool {
        let here = (target, self.region);
        self.touched() == Some(here) || self.press.is_some_and(|press| (press.target, press.region) == here)
    }

    /// Where the pointer is over a target, in logical pixels.
    #[must_use]
    pub fn pointer_over(&self, target: Target) -> Option<[f64; 2]> {
        self.pointer.filter(|_| self.over() == Some(target))
    }

    /// What it has pressed.
    #[must_use]
    pub fn pressed(&self) -> Option<Target> {
        self.press.map(|press| press.target)
    }

    /// Has the pointer hold nothing any more, wherever its button is.
    pub const fn let_go(&mut self) {
        self.press = None;
    }

    /// Has the keys be about what the pointer presses, where they go to such a one.
    fn point(&mut self, at: [f64; 2]) {
        let own = self.at(at).and_then(|(target, region)| {
            let is_own = |own: &&Noted| (own.target, own.region) == (target, region);
            self.last.iter().rfind(is_own).copied()
        });
        if let Some(own) = own.filter(|own| own.target.is_goal() && own.region != Region::Popover) {
            self.focus_on(own);
        }
    }

    /// Has the keys go somewhere as soon as a frame has that, whoever takes them there.
    pub const fn want(&mut self, target: Target, region: Region) {
        self.wanted = Some((target, region));
    }

    /// Has the keys be about a place.
    fn focus_on(&mut self, own: Noted) {
        self.been
            .retain(|before| (before.target, before.region) != (own.target, own.region));
        self.been.push(own);
        self.focus = Some(own);
    }

    /// What the keys are about, and in which region that lies.
    #[must_use]
    pub fn focus(&self) -> Option<(Target, Region)> {
        self.focus.map(|own| (own.target, own.region))
    }

    /// Goes where a key goes, from what a pointer has pressed last where it has.
    pub fn go_by(&mut self, way: Way) {
        let to = ways::go(&self.last, self.focus, way, &self.been);
        self.go_there(to);
    }

    /// Goes on to the next value of the region from one of them, or to the one before.
    pub fn go_on(&mut self, target: Target, region: Region, is_forth: bool) {
        let own = self
            .last
            .iter()
            .rfind(|own| (own.target, own.region) == (target, region))
            .copied();
        let is_like = |own: &Noted| core::mem::discriminant(&own.target) == core::mem::discriminant(&target);
        let to = own.and_then(|own| ways::next_of(&self.last, own, is_forth, is_like));
        self.go_there(to);
    }

    fn go_there(&mut self, to: Option<Noted>) {
        (self.by_keys, self.is_new, self.by) = (true, true, By::Keys);
        if let Some(to) = to {
            self.focus_on(to);
        }
    }

    /// How far the view has to be moved down, or up below 0, in which the keys have gone somewhere since the last frame, for
    /// all of that to be seen in the next one: asked once before it is drawn.
    pub fn hidden(&mut self) -> f64 {
        let is_new = core::mem::take(&mut self.is_new);
        self.focus.filter(|_| is_new).map_or(0.0, |own| own.hidden)
    }

    /// Does at the place that the keys are about what a click does there, with these held.
    pub fn press(&mut self, keys: Modifiers) -> Option<Act> {
        let own = self.focus?;
        (self.acted, self.by_keys, self.by) = (own.region, true, By::Keys);
        Some(if own.target.is_held() {
            Act::Press(own.target, own.middle(), keys)
        } else {
            Act::Click(own.target, keys)
        })
    }

    /// Whether the frames show from now on where the keys are.
    pub const fn show_focus(&mut self, is_shown: bool) {
        self.is_shown = is_shown;
    }

    /// Where the frame that is being drawn has what the keys are about, and in which view, where they have gone there and
    /// that is to be seen.
    #[must_use]
    pub fn focus_seen(&self) -> Option<([f64; 4], Option<[f64; 4]>)> {
        let own = self.focus.filter(|_| self.by_keys && self.is_shown)?;
        let is_own = |other: &&Noted| (other.target, other.region) == (own.target, own.region);
        let own = self.next.iter().rfind(is_own)?;
        Some((own.seen, own.view))
    }

    /// What it means that the pointer is somewhere, with these keys held.
    fn go(&mut self, at: [f64; 2], keys: Modifiers) -> Option<Act> {
        self.pointer = Some(at);
        self.turned = None;
        let press = self.press.as_mut();
        let press = press.filter(|press| press.target.goes_along(press.region))?;
        self.acted = press.region;
        let way = |from: [f64; 2]| [at[0] - from[0], at[1] - from[1]];
        let mut by = way(press.from);
        if !press.is_moved {
            let length = by[0].hypot(by[1]);
            if length <= STILL {
                return None;
            }
            // As far as it has gone until then moves nothing.
            by = by.map(|by| by - by * STILL / length);
            press.is_moved = true;
        }
        press.from = at;
        Some(Act::Drag(press.target, by, keys))
    }

    /// Hears what the pointer does, at a window's scale, and says what the user does by it, and whether
    /// there may be another thing to see.
    pub fn hear(&mut self, pointer: Pointer, scale: f64) -> (Option<Act>, bool) {
        let before = (self.touched(), self.pressed());
        self.by = By::Pointer;
        let logical = |[x, y]: [f64; 2]| [x / scale, y / scale];
        let act = match pointer {
            Pointer::Moved(at, keys) => self.go(logical(at), keys),
            Pointer::Left => {
                self.pointer = None;
                None
            }
            Pointer::Pressed(button, at, keys) => {
                self.pointer = Some(logical(at));
                self.by_keys = false;
                if button == Button::Primary {
                    self.point(logical(at));
                    self.press = self.at(logical(at)).map(|(target, region)| Press {
                        target,
                        region,
                        keys,
                        from: logical(at),
                        is_moved: target.is_held(),
                    });
                }
                if button == Button::Secondary {
                    self.asked = self.at(logical(at)).filter(|_| self.press.is_none());
                }
                let held = self.press.filter(|press| button == Button::Primary && press.is_moved);
                held.map(|press| {
                    self.acted = press.region;
                    Act::Press(press.target, press.from, keys)
                })
            }
            Pointer::Released(Button::Secondary, at) => {
                self.pointer = Some(logical(at));
                let asked = self.asked.take();
                let asked = asked.filter(|own| self.at(logical(at)) == Some(*own));
                asked.map(|(target, region)| {
                    self.acted = region;
                    Act::Ask(target, logical(at))
                })
            }
            Pointer::Released(button, at) => {
                self.pointer = Some(logical(at));
                let press = if button == Button::Primary {
                    self.press.take()
                } else {
                    None
                };
                press.and_then(
                    |Press {
                         target,
                         region,
                         keys,
                         is_moved,
                         ..
                     }| {
                        self.acted = region;
                        if is_moved {
                            Some(Act::Drop(target))
                        } else {
                            // What goes along has not been left, wherever its edge lies.
                            (target.goes_along(region) || self.touched() == Some((target, region)))
                                .then_some(Act::Click(target, keys))
                        }
                    },
                )
            }
            Pointer::Scrolled([right, down], at, keys) => {
                if self.pointer != Some(logical(at)) {
                    self.turned = None;
                }
                self.pointer = Some(logical(at));
                // With Shift held macOS has a wheel turn to the side.
                let down = if keys.shift && down == 0.0 { right } else { down };
                let turned = self.turned.or_else(|| self.touched());
                self.turned = turned;
                turned.map(|(target, region)| {
                    self.acted = region;
                    Act::Scroll(target, -down, keys)
                })
            }
        };
        // The spectrum's mark goes along with the pointer.
        let follows = self.over() == Some(Target::Spectrum);
        (
            act,
            act.is_some() || follows || before != (self.touched(), self.pressed()),
        )
    }
}

/// Where a frame's places have a target in a region, as far as it is to be seen.
fn place_of(places: &[Noted], target: Target, region: Region) -> Option<[f64; 4]> {
    let is_seen = |[_, _, wide, high]: [f64; 4]| wide > 0.0 && high > 0.0;
    let own = places
        .iter()
        .rfind(|own| (own.target, own.region) == (target, region) && is_seen(own.seen))?;
    Some(own.seen)
}

#[cfg(test)]
mod tests {
    use super::{Act, Places, Region, Target};
    use crate::plot::Whose;
    use crate::ways::Way;
    use keptone_host::parameters::Parameter;
    use keptone_model::id::PartParameter;
    use keptone_platform::{Button, Modifiers, Pointer};

    const LOWER: Target = Target::Value(Parameter::Gain);
    const UPPER: Target = Target::Switch(Parameter::Gain);

    const NONE: Modifiers = Modifiers {
        shift: false,
        control: false,
        alt: false,
    };

    fn moved(at: [f64; 2]) -> Pointer {
        Pointer::Moved(at, NONE)
    }

    fn pressed(at: [f64; 2]) -> Pointer {
        Pointer::Pressed(Button::Primary, at, NONE)
    }

    fn released(at: [f64; 2]) -> Pointer {
        Pointer::Released(Button::Primary, at)
    }

    fn places() -> Places {
        let mut places = Places::default();
        places.note([10.0, 20.0, 100.0, 30.0], LOWER);
        places.note([90.0, 20.0, 20.0, 30.0], UPPER);
        assert!(!places.end());
        places
    }

    #[test]
    fn the_last_of_the_places_there_is_above_the_others() {
        let mut places = places();
        let mut over = |at| {
            places.hear(moved(at), 1.0);
            places.over()
        };
        assert_eq!(over([10.0, 20.0]), Some(LOWER));
        assert_eq!(over([89.9, 49.9]), Some(LOWER));
        assert_eq!(over([90.0, 49.9]), Some(UPPER));
        for at in [[110.0, 30.0], [9.9, 30.0], [30.0, 19.9], [30.0, 50.0]] {
            assert_eq!(over(at), None);
        }
        places.hear(moved([30.0, 30.0]), 1.0);
        places.hear(Pointer::Left, 1.0);
        assert_eq!(places.over(), None);
    }

    #[test]
    fn nothing_of_a_place_is_there_beyond_its_view() {
        let mut places = Places::default();
        let view = [10.0, 20.0, 100.0, 30.0];
        places.note_within(view, [0.0, 0.0, 50.0, 40.0], LOWER);
        places.note_within(view, [100.0, 45.0, 50.0, 40.0], UPPER);
        for beyond in [
            [0.0, 20.0, 10.0, 10.0],
            [10.0, 50.0, 10.0, 10.0],
            [200.0, 200.0, 5.0, 5.0],
        ] {
            places.note_within(view, beyond, Target::Canvas);
        }
        places.end();
        let mut over = |at| {
            places.hear(moved(at), 1.0);
            places.over()
        };
        assert_eq!([[10.0, 20.0], [49.0, 39.0]].map(&mut over), [Some(LOWER); 2]);
        assert_eq!([[100.0, 45.0], [109.0, 49.0]].map(&mut over), [Some(UPPER); 2]);
        for at in [
            [9.0, 30.0],
            [30.0, 19.0],
            [30.0, 41.0],
            [110.0, 47.0],
            [105.0, 50.0],
            [10.0, 50.0],
        ] {
            assert_eq!(over(at), None, "{at:?}");
        }
    }

    #[test]
    fn a_frame_is_drawn_by_the_places_of_the_last_one() {
        let mut places = places();
        places.hear(moved([95.0, 30.0]), 1.0);
        // The same places again, and then without the upper one, by which the pointer comes to be over the lower.
        places.note([10.0, 20.0, 100.0, 30.0], LOWER);
        assert_eq!(places.over(), Some(UPPER));
        places.note([90.0, 20.0, 20.0, 30.0], UPPER);
        assert!(!places.end());
        for is_other in [true, false] {
            places.note([10.0, 20.0, 100.0, 30.0], LOWER);
            assert_eq!(places.over(), Some(if is_other { UPPER } else { LOWER }));
            assert_eq!(places.end(), is_other);
        }
        // A frame without any.
        assert!(places.end() && !places.end());
        assert_eq!(places.over(), None);
    }

    /// Of two that are the same in two regions, each lights up by itself: where the pointer comes from one to the other, or
    /// the other to lie where the one was, there is another thing to see.
    #[test]
    fn the_same_in_another_region_is_another_thing() {
        let bars = [[0.0, 0.0, 10.0, 100.0], [10.0, 0.0, 10.0, 100.0]];
        let note = |places: &mut Places, [left, right]: [[f64; 4]; 2]| {
            for (region, place) in [(Region::Table, left), (Region::Inspector, right)] {
                let before = places.go_to(region);
                places.note(place, Target::Bar);
                places.go_to(before);
            }
            places.end()
        };
        let mut places = Places::default();
        assert!(!note(&mut places, bars));
        let goes = |places: &mut Places, x: f64| places.hear(moved([x, 50.0]), 1.0).1;
        for (x, is_other) in [(5.0, true), (6.0, false), (15.0, true), (16.0, false), (5.0, true)] {
            assert_eq!(goes(&mut places, x), is_other, "{x}");
        }
        assert!(!note(&mut places, bars));
        let [left, right] = bars;
        assert!(note(&mut places, [right, left]) && !note(&mut places, [right, left]));
    }

    #[test]
    fn what_is_held_answers_as_soon_as_it_is_pressed() {
        const STEP: Target = Target::Step(Parameter::Gain, -1);
        const SLIDER: Target = Target::Slider(Parameter::Gain);
        let mut places = Places::default();
        places.note([0.0, 0.0, 50.0, 20.0], STEP);
        places.note([0.0, 20.0, 50.0, 20.0], SLIDER);
        places.end();
        let keys = Modifiers { shift: true, ..NONE };
        let press = |at| Pointer::Pressed(Button::Primary, at, keys);
        for (target, at) in [(STEP, [10.0, 10.0]), (SLIDER, [10.0, 30.0])] {
            let act = Act::Press(target, [5.0, 0.5 * at[1]], keys);
            // By the window's pixels, of which each of the editor's own has two.
            places.note([0.0, 0.0, 50.0, 10.0], STEP);
            places.note([0.0, 10.0, 50.0, 10.0], SLIDER);
            places.end();
            assert_eq!(places.hear(press(at), 2.0), (Some(act), true));
            // A slider goes along from the first pixel on, and a button stays where it is.
            let moved = places.hear(Pointer::Moved([12.0, at[1]], keys), 2.0).0;
            let along = Act::Drag(SLIDER, [1.0, 0.0], keys);
            assert_eq!(moved, (target == SLIDER).then_some(along));
            // Both are let go wherever the pointer is.
            let released = places.hear(released([900.0, 900.0]), 2.0).0;
            assert_eq!(released, Some(Act::Drop(target)));
            assert_eq!(places.pressed(), None);
        }
        // Another button presses nothing, also while the first one holds something.
        let other = Pointer::Pressed(Button::Secondary, [10.0, 10.0], keys);
        assert_eq!(places.hear(other, 2.0).0, None);
        places.hear(press([10.0, 10.0]), 2.0);
        assert_eq!((places.hear(other, 2.0).0, places.pressed()), (None, Some(STEP)));
    }

    #[test]
    fn a_click_ends_where_it_began() {
        let mut places = places();
        let keys = Modifiers { control: true, ..NONE };
        let held = Pointer::Pressed(Button::Primary, [95.0, 30.0], keys);
        assert_eq!(places.hear(held, 1.0), (None, true));
        assert_eq!(places.pressed(), Some(UPPER));
        // While it is held nothing else is what the pointer is over.
        assert_eq!(places.hear(moved([30.0, 30.0]), 1.0), (None, true));
        assert_eq!(places.over(), None);
        assert_eq!(places.hear(moved([31.0, 30.0]), 1.0), (None, false));
        assert_eq!(places.hear(released([30.0, 30.0]), 1.0), (None, true));
        assert_eq!((places.over(), places.pressed()), (Some(LOWER), None));
        // With the keys that were held as it began, and at twice the scale at twice the pixels.
        places.hear(Pointer::Pressed(Button::Primary, [190.0, 60.0], keys), 2.0);
        let clicked = Some(Act::Click(UPPER, keys));
        assert_eq!(places.hear(released([210.0, 80.0]), 2.0), (clicked, true));
        // The third button presses nothing, and one that is let go beside everything has pressed nothing.
        places.hear(Pointer::Pressed(Button::Middle, [30.0, 30.0], NONE), 1.0);
        assert_eq!(
            places.hear(Pointer::Released(Button::Middle, [30.0, 30.0]), 1.0).0,
            None
        );
        places.hear(pressed([0.0, 0.0]), 1.0);
        assert_eq!(places.hear(released([0.0, 0.0]), 1.0).0, None);
        // Nor do they take what the first one holds.
        places.hear(pressed([95.0, 30.0]), 1.0);
        places.hear(Pointer::Pressed(Button::Secondary, [30.0, 30.0], NONE), 1.0);
        assert_eq!(places.pressed(), Some(UPPER));
        assert_eq!(places.hear(released([30.0, 30.0]), 1.0).0, None);
    }

    #[test]
    fn the_nearest_of_the_points_below_the_pointer_is_taken() {
        let mut places = Places::default();
        let point = |n| Target::Point(Whose::Pitch, n);
        for (region, left, target) in [
            (Region::Inspector, 10.0, point(0)),
            // Another plot above that, whose own points alone are there where it has any.
            (Region::Panel(0), 0.0, point(1)),
            (Region::Panel(0), 16.0, point(2)),
            // As near as the one before it.
            (Region::Panel(0), 16.0, point(3)),
            (Region::Panel(0), 60.0, LOWER),
        ] {
            places.go_to(region);
            places.note([left, 0.0, 24.0, 24.0], target);
        }
        places.end();
        for (x, own) in [
            (1.0, Some(point(1))),
            (19.0, Some(point(1))),
            (21.0, Some(point(3))),
            (23.9, Some(point(3))),
            (39.0, Some(point(3))),
            (61.0, Some(LOWER)),
            (45.0, None),
        ] {
            places.hear(moved([x, 12.0]), 1.0);
            assert_eq!(places.over(), own, "{x}");
        }
    }

    #[test]
    fn the_second_button_asks_for_what_it_has_been_clicked_on() {
        let mut places = places();
        let by = |at| Pointer::Pressed(Button::Secondary, at, NONE);
        let gone = |at| Pointer::Released(Button::Secondary, at);
        places.hear(by([60.0, 60.0]), 2.0);
        assert_eq!((places.over(), places.pressed()), (Some(LOWER), None));
        let asks = Some(Act::Ask(LOWER, [31.0, 30.0]));
        assert_eq!(places.hear(gone([62.0, 60.0]), 2.0).0, asks);
        // Once, and not of what it has not pressed, nor beside everything.
        assert_eq!(places.hear(gone([62.0, 60.0]), 2.0).0, None);
        for (from, to) in [
            ([30.0, 30.0], [95.0, 30.0]),
            ([0.0, 0.0], [30.0, 30.0]),
            ([0.0, 0.0], [0.0, 0.0]),
        ] {
            places.hear(by(from), 1.0);
            assert_eq!(places.hear(gone(to), 1.0).0, None);
        }
        // Nor while the first one holds something, which goes on with that.
        places.hear(pressed([30.0, 30.0]), 1.0);
        places.hear(by([30.0, 30.0]), 1.0);
        assert_eq!(places.hear(gone([30.0, 30.0]), 1.0).0, None);
        let clicked = Some(Act::Click(LOWER, NONE));
        assert_eq!(places.hear(released([30.0, 30.0]), 1.0).0, clicked);
    }

    #[test]
    fn a_pointer_takes_along_what_it_has_pressed() {
        let mut places = places();
        let shift = Modifiers { shift: true, ..NONE };
        // At twice the scale. So far nothing has moved, and letting go is a click, though it is no longer over it.
        places.hear(pressed([22.0, 60.0]), 2.0);
        assert_eq!(places.hear(moved([16.0, 60.0]), 2.0), (None, true));
        assert_eq!(
            places.hear(released([16.0, 60.0]), 2.0).0,
            Some(Act::Click(LOWER, NONE))
        );
        // From three pixels on it does, and counts from there.
        places.hear(pressed([60.0, 60.0]), 2.0);
        assert_eq!(places.hear(moved([64.0, 60.0]), 2.0).0, None);
        let dragged = |by, keys| (Some(Act::Drag(LOWER, by, keys)), true);
        assert_eq!(places.hear(moved([60.0, 80.0]), 2.0), dragged([0.0, 7.0], NONE));
        // By what has come since then, with the keys that are held by now, and wherever the pointer is.
        let further = Pointer::Moved([80.0, 70.0], shift);
        assert_eq!(places.hear(further, 2.0), dragged([10.0, -5.0], shift));
        assert_eq!(places.hear(moved([-100.0, 900.0]), 2.0), dragged([-90.0, 415.0], NONE));
        // Out of the window and in again.
        assert_eq!(places.hear(Pointer::Left, 2.0).0, None);
        assert_eq!(places.pressed(), Some(LOWER));
        assert_eq!(places.hear(moved([-100.0, 890.0]), 2.0), dragged([0.0, -5.0], NONE));
        // Back where it began it is let go of, which is no click.
        assert_eq!(places.hear(released([60.0, 60.0]), 2.0), (Some(Act::Drop(LOWER)), true));
        assert_eq!(places.pressed(), None);
        assert_eq!(places.hear(moved([60.0, 90.0]), 2.0).0, None);
        // A button does not go along.
        places.hear(pressed([95.0, 25.0]), 1.0);
        assert_eq!(places.hear(moved([95.0, 45.0]), 1.0), (None, false));
        let clicked = Some(Act::Click(UPPER, NONE));
        assert_eq!(places.hear(released([95.0, 45.0]), 1.0).0, clicked);
    }

    #[test]
    fn a_wheel_stays_with_what_it_turns_until_the_pointer_moves() {
        let mut places = places();
        let turned = |at| Pointer::Scrolled([0.0, -1.0], at, NONE);
        let act = |target| Some(Act::Scroll(target, 1.0, NONE));
        let at = [30.0, 30.0];
        assert_eq!(places.hear(turned(at), 1.0).0, act(LOWER));
        // What it moves brings another thing there.
        places.note([10.0, 20.0, 100.0, 30.0], UPPER);
        places.end();
        assert_eq!(places.hear(turned(at), 1.0).0, act(LOWER));
        assert_eq!(places.over(), Some(UPPER));
        // By a motion, or by a place that is another one without one.
        assert_eq!(places.hear(moved([30.0, 31.0]), 1.0).0, None);
        assert_eq!(places.hear(turned([30.0, 31.0]), 1.0).0, act(UPPER));
        places.note([10.0, 20.0, 100.0, 30.0], LOWER);
        places.end();
        assert_eq!(places.hear(turned([30.0, 31.0]), 1.0).0, act(UPPER));
        assert_eq!(places.hear(turned([30.0, 32.0]), 1.0).0, act(LOWER));
    }

    #[test]
    fn a_wheel_turns_what_lies_below_the_pointer() {
        let mut places = places();
        let control = Modifiers { control: true, ..NONE };
        let turned = |by, at, keys| Pointer::Scrolled(by, at, keys);
        let up = turned([0.0, -2.0], [30.0, 30.0], control);
        assert_eq!(places.hear(up, 1.0), (Some(Act::Scroll(LOWER, 2.0, control)), true));
        assert_eq!(places.hear(turned([0.0, 1.0], [0.0, 0.0], NONE), 1.0), (None, true));
        // To the side it does so with Shift held alone, by which macOS turns what goes up or down.
        let shift = Modifiers { shift: true, ..NONE };
        for (by, keys, notches) in [
            ([-3.0, 0.0], shift, 3.0),
            ([-3.0, 1.0], shift, -1.0),
            ([-3.0, 0.0], NONE, 0.0),
        ] {
            let act = places.hear(turned(by, [30.0, 30.0], keys), 1.0).0;
            assert_eq!(act, Some(Act::Scroll(LOWER, notches, keys)));
        }
    }

    /// What lies where in a region.
    type Own<'a> = (Region, &'a [([f64; 4], Target)]);

    /// The next frame of some regions, each above a ground to which no key goes.
    fn frame(places: &mut Places, regions: &[Own<'_>]) -> bool {
        for (region, own) in regions {
            let before = places.go_to(*region);
            places.note([0.0, 0.0, 500.0, 500.0], Target::Ground);
            for (place, target) in *own {
                places.note(*place, *target);
            }
            places.go_to(before);
        }
        places.end()
    }

    const HEADER: Own<'_> = (
        Region::Header,
        &[
            ([60.0, 10.0, 20.0, 30.0], Target::Redo),
            ([30.0, 10.0, 20.0, 30.0], Target::Undo),
            // A value that has no popover.
            ([90.0, 10.0, 20.0, 30.0], LOWER),
        ],
    );
    /// Two rows of nodes, the first two of which do not lie level, one with a button in it.
    const NODES: [([f64; 4], Target); 4] = [
        ([10.0, 100.0, 50.0, 40.0], Target::Operator(0)),
        ([40.0, 102.0, 10.0, 10.0], Target::Panel(0)),
        ([90.0, 110.0, 50.0, 40.0], Target::Operator(1)),
        ([60.0, 200.0, 50.0, 40.0], Target::Operator(2)),
    ];
    const GRAPH: Own<'_> = (Region::Graph, &NODES);

    fn values() -> [Target; 3] {
        ["voice.op1.coarse", "voice.op1.fine", "voice.op1.detune"]
            .map(|name| Target::Value(Parameter::Part(0, PartParameter::of_name(name).unwrap())))
    }

    /// Two values in a row, one below them and a switch below that.
    fn fields() -> [([f64; 4], Target); 4] {
        let [one, two, three] = values();
        [
            ([200.0, 100.0, 40.0, 30.0], one),
            ([250.0, 100.0, 40.0, 30.0], two),
            ([200.0, 140.0, 90.0, 30.0], three),
            ([240.0, 180.0, 20.0, 30.0], UPPER),
        ]
    }

    /// The next frame of all three, and of a popover, which has the keys itself.
    fn all(places: &mut Places) -> bool {
        let done = [([0.0, 0.0, 9.0, 9.0], Target::Step(Parameter::Gain, 1))];
        let regions = [HEADER, GRAPH, (Region::Inspector, &fields()), (Region::Popover, &done)];
        frame(places, &regions)
    }

    /// Where the keys are once they have gone each of some ways.
    fn after(places: &mut Places, ways: &[Way]) -> Vec<Target> {
        let step = |way: &Way| {
            places.go_by(*way);
            places.focus().unwrap().0
        };
        ways.iter().map(step).collect()
    }

    #[test]
    fn keys_go_from_one_region_to_the_next_and_back_to_where_they_have_been() {
        let (forth, back) = (Way::Region(true), Way::Region(false));
        let mut places = Places::default();
        places.go_by(forth);
        assert_eq!((places.hidden().to_bits(), places.focus()), (0, None));
        assert!(!all(&mut places));
        // Into each of them at its first place.
        let [undo, gear, value] = [Target::Undo, Target::Panel(0), values()[0]];
        assert_eq!(
            after(&mut places, &[forth, forth, forth, forth]),
            [undo, gear, value, undo]
        );
        assert_eq!(after(&mut places, &[back, back]), [value, gear]);
        // And later at the one where they were.
        after(&mut places, &[Way::End(true)]);
        let last = Target::Operator(2);
        assert_eq!(places.focus(), Some((last, Region::Graph)));
        assert_eq!(after(&mut places, &[forth, back]), [value, last]);
        // Whatever way they go, they begin with the first region, or with the last one backwards.
        for (way, to) in [(back, value), (Way::Across(false), undo), (Way::Along(true), undo)] {
            let mut places = Places::default();
            all(&mut places);
            assert_eq!(after(&mut places, &[way]), [to], "{way:?}");
        }
    }

    #[test]
    fn keys_go_through_a_region_as_it_is_read() {
        let mut places = Places::default();
        all(&mut places);
        let (right, left, down, up) = (
            Way::Along(true),
            Way::Along(false),
            Way::Across(true),
            Way::Across(false),
        );
        after(&mut places, &[Way::Region(true), Way::Region(true)]);
        let nodes = [0, 1, 2].map(Target::Operator);
        let gear = Target::Panel(0);
        // Row by row and not beyond the last one, and back again.
        assert_eq!(
            after(&mut places, &[right; 4]),
            [nodes[0], nodes[1], nodes[2], nodes[2]]
        );
        assert_eq!(after(&mut places, &[left; 4]), [nodes[1], nodes[0], gear, gear]);
        // To the one whose left side is the nearest to its own.
        assert_eq!(after(&mut places, &[down; 3]), [nodes[0], nodes[2], nodes[2]]);
        assert_eq!(after(&mut places, &[up; 3]), [nodes[1], gear, gear]);
        let [one, two, three] = values();
        assert_eq!(
            after(&mut places, &[Way::Region(true), right, down, up, right, down, down]),
            [one, two, three, one, two, three, UPPER]
        );
        assert_eq!(
            after(&mut places, &[up, Way::End(true), Way::End(false)]),
            [three, UPPER, one]
        );
    }

    #[test]
    fn a_field_that_is_left_goes_on_to_the_next_of_its_kind() {
        let mut places = Places::default();
        all(&mut places);
        let [one, two, three] = values();
        for (from, to) in [(one, two), (two, three), (three, one)] {
            for (from, to, is_forth) in [(from, to, true), (to, from, false)] {
                places.go_on(from, Region::Inspector, is_forth);
                assert_eq!(places.focus(), Some((to, Region::Inspector)));
            }
        }
        // There is none of it in another region.
        places.go_on(one, Region::Graph, true);
        assert_eq!(places.focus(), Some((three, Region::Inspector)));
    }

    #[test]
    fn keys_stay_where_they_are_or_nearby() {
        let mut places = Places::default();
        all(&mut places);
        places.show_focus(true);
        let (forth, right) = (Way::Region(true), Way::Along(true));
        after(&mut places, &[right, right, forth, Way::End(true), forth, right]);
        let [one, two, _] = values();
        assert_eq!(places.focus(), Some((two, Region::Inspector)));
        // Wherever it lies by now.
        let moved = fields().map(|([left, top, wide, high], own)| ([left, top + 50.0, wide, high], own));
        assert!(!frame(&mut places, &[HEADER, GRAPH, (Region::Inspector, &moved)]));
        assert_eq!(places.focus(), Some((two, Region::Inspector)));
        // Where it has gone, at the nearest place in its region, which is then to be seen.
        let left = [moved[0], moved[3]];
        assert!(frame(&mut places, &[HEADER, GRAPH, (Region::Inspector, &left)]));
        assert_eq!(places.focus(), Some((one, Region::Inspector)));
        // Where that has gone as well, where they were before, of what there is still.
        assert!(frame(&mut places, &[HEADER, (Region::Graph, &NODES[..3])]));
        assert_eq!(places.focus(), Some((Target::Panel(0), Region::Graph)));
        assert!(frame(&mut places, &[HEADER]));
        assert_eq!(places.focus(), Some((Target::Redo, Region::Header)));
        assert!(frame(&mut places, &[GRAPH]));
        assert_eq!(places.focus(), None);
        assert!(!all(&mut places));
        assert_eq!(places.focus(), None);
        // Nobody sees that where the keyboard is elsewhere.
        after(&mut places, &[forth]);
        places.show_focus(false);
        assert!(!frame(&mut places, &[GRAPH]));
    }

    #[test]
    fn what_the_keys_are_about_is_seen_once_they_have_gone_there() {
        let mut places = Places::default();
        let view = [0.0, 90.0, 400.0, 130.0];
        let shown = |places: &mut Places| {
            for (place, target) in HEADER.1 {
                places.note(*place, *target);
            }
            places.go_to(Region::Graph);
            for (place, target) in NODES {
                places.note_within(view, place, target);
            }
            places.go_to(Region::Header);
            let own = places.focus_seen();
            places.end();
            own
        };
        assert_eq!(shown(&mut places), None);
        // A pointer has them be about what it presses, but that is not to be seen, and nothing else it presses.
        places.show_focus(true);
        places.hear(pressed([100.0, 120.0]), 1.0);
        assert_eq!(places.focus(), Some((Target::Operator(1), Region::Graph)));
        assert_eq!(shown(&mut places), None);
        places.hear(released([400.0, 400.0]), 1.0);
        for at in [[5.0, 5.0], [95.0, 15.0]] {
            places.hear(pressed(at), 1.0);
            assert_eq!(places.focus(), Some((Target::Operator(1), Region::Graph)));
        }
        // As far as its view shows it.
        places.go_by(Way::Along(true));
        let place = Some(([60.0, 200.0, 50.0, 20.0], Some(view)));
        assert_eq!(shown(&mut places), place);
        // Nor while something else has them.
        places.show_focus(false);
        assert_eq!(shown(&mut places), None);
        places.show_focus(true);
        assert_eq!(shown(&mut places), place);
        for button in [Button::Secondary, Button::Primary] {
            places.hear(Pointer::Pressed(button, [400.0, 400.0], NONE), 1.0);
            assert_eq!(shown(&mut places), None);
            places.press(NONE);
            assert_eq!(shown(&mut places), place);
        }
        after(&mut places, &[Way::Region(true)]);
        assert_eq!(shown(&mut places), Some(([30.0, 10.0, 20.0, 30.0], None)));
    }

    #[test]
    fn a_key_does_what_a_click_does() {
        let mut places = Places::default();
        assert_eq!(places.press(NONE), None);
        let shift = Modifiers { shift: true, ..NONE };
        let step = Target::Step(Parameter::Gain, 1);
        frame(
            &mut places,
            &[HEADER, (Region::Strip, &[([100.0, 50.0, 20.0, 40.0], step)])],
        );
        after(&mut places, &[Way::Region(true)]);
        assert_eq!(places.press(shift), Some(Act::Click(Target::Undo, shift)));
        assert_eq!(places.acted(), Region::Header);
        after(&mut places, &[Way::Region(true)]);
        assert_eq!(places.press(NONE), Some(Act::Press(step, [110.0, 70.0], NONE)));
        assert_eq!(places.acted(), Region::Strip);
    }

    #[test]
    fn keys_go_to_what_a_view_does_not_show() {
        let mut places = Places::default();
        let view = [10.0, 100.0, 100.0, 50.0];
        let of = |places: &mut Places, tops: &[f64]| {
            for (number, top) in tops.iter().enumerate() {
                places.note_within(view, [20.0, *top, 30.0, 30.0], Target::Panel(number));
            }
            places.end();
        };
        of(&mut places, &[90.0, 40.0, 110.0, 130.0, 300.0]);
        // By how far the view has to go up or down for all of it, of which it is told once.
        let ways = [Way::Region(true)].into_iter().chain([Way::Across(true); 4]);
        let hidden: Vec<(Target, f64)> = ways
            .map(|way| {
                places.go_by(way);
                let hidden = places.hidden();
                assert_eq!(places.hidden().to_bits(), 0);
                (places.focus().unwrap().0, hidden)
            })
            .collect();
        let own = [(1, -60.0), (0, -10.0), (2, 0.0), (3, 10.0), (4, 180.0)];
        assert_eq!(hidden, own.map(|(number, hidden)| (Target::Panel(number), hidden)));
        // What stands still above the view is read before all that lies in that, wherever that has gone.
        places.note([20.0, 80.0, 30.0, 20.0], Target::Undo);
        of(&mut places, &[20.0, 80.0, 120.0]);
        let down = Way::Across(true);
        let ways = [Way::End(false), down, down, down, Way::End(false)];
        let own = [
            Target::Undo,
            Target::Panel(0),
            Target::Panel(1),
            Target::Panel(2),
            Target::Undo,
        ];
        assert_eq!(after(&mut places, &ways), own);
        // So is what stands in a view of its own.
        for (view, top, target) in [
            ([0.0, 100.0, 90.0, 50.0], 30.0, Target::Undo),
            ([0.0, 20.0, 90.0, 40.0], 40.0, Target::Redo),
        ] {
            places.note_within(view, [20.0, top, 30.0, 20.0], target);
        }
        places.end();
        assert_eq!(
            after(&mut places, &[Way::End(false), down]),
            [Target::Redo, Target::Undo]
        );
    }
}
