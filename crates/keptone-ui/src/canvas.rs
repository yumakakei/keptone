// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The graph of operators as the editor draws it (docs/UI.md §3.1): an algorithm's nodes where the
//! printed chart has them, and those of a graph that a user has drawn where the user has put them or where
//! [`arranged`] does; its lines by the ways that [`Ways`] finds for them; and the voice's output below
//! them all. Each node has its operator's number, its frequency, and how loud it is or by how much it modulates; loops
//! have their feedback and their gain.

use crate::alive::Alive;
use crate::arrange::{arranged, f64_of, nearest, placed, settled};
use crate::grid::Grid;
use crate::live::Live;
use crate::meaning::{self, Quantity, Terms};
use crate::paint::{Paint, SMALLEST, Style};
use crate::places::LEAST;
use crate::routes::{End, NODE, ROUND, Route, Ways};
use crate::text::Face;
use crate::theme::{Numbers, Theme};
use crate::words::Language;
use core::cell::OnceCell;
use keptone_engine::graph::evaluation::{Closing, Plan};
use keptone_host::text::number;
use keptone_math::MinMax;
use keptone_model::graph::{Graph, Kind};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::voice::{Algorithm, Mode};
use keptone_render::colour::Colour;
use keptone_render::scene::{Rect, Scene};
use std::borrow::Cow;

/// From one column to the next, and from one row to the next, in logical pixels, at the least and at the most.
const PITCH: [[f64; 2]; 2] = [[132.0, 160.0], [92.0, 104.0]];
/// How far below the carriers' lower sides the output lies.
const OUTPUT: f64 = 30.0;
/// How far beyond them it goes, at the least and at the most.
const BAR: [f64; 2] = [10.0, 40.0];
/// How far beside it its name stands, how long that is, and how far below the output's middle its letters go there, or
/// below it where there is no room beside it.
const NAME: [f64; 4] = [12.0, 26.0, 4.0, 14.0];
/// Where the words in a node begin, beside its number.
const WORDS: f64 = 38.0;
/// Where the middle of the wheel lies that opens an operator's panel, how much of its node's upper right corner is the
/// pointer's to find it, however small the graph is, and the least size of the graph that has it.
const GEAR: [f64; 2] = [102.0, 12.0];
const CORNER: f64 = 24.0;
const LARGE: f64 = 0.75;
/// How far beside a loop what it comes to is said, and how much room that takes, of which half lies on either side where
/// it is said above.
const GAP: f64 = 10.0;
const SAYS: f64 = 140.0;
/// How many lines say what a feedback comes to, and how high each is.
const LINES: f64 = 3.0;
const LINE: f64 = 16.0;
/// What stays free about the graph.
const MARGIN: f64 = 12.0;
/// How much of its colour an operator's level has beside what it does.
const FAINT: f32 = 0.4;

/// How large the port is from which a line may be drawn, whatever size the graph has.
const PORT: f64 = 5.0;
/// How high the line of an operator's level is, at the lower edge of its node.
const BELOW: f64 = 3.0;
/// In how many steps the graph becomes smaller where there is no room for it.
const STEPS: u8 = 64;

/// What is drawn of a patch.
#[derive(Debug, PartialEq)]
enum Subject {
    /// An algorithm, and how many operators play.
    Algorithm(Algorithm, usize),
    /// A graph of the user's own, with the places that operators of it have been given.
    Own(Graph, Vec<[f64; 2]>),
}

impl Subject {
    /// That of a patch of which so many operators play.
    fn of(patch: &Patch, operators: usize) -> Self {
        let own = &patch.user_graph;
        if own.is_played() {
            Self::Own(own.graph().of(operators), own.places().to_vec())
        } else {
            Self::Algorithm(patch.voice.algorithm, operators)
        }
    }
}

/// A graph, where its operators lie, and the loops about which something is said.
#[derive(Debug, Clone)]
struct Shape {
    graph: Graph,
    /// Each operator's column, from 0 on the left, and its row, from 0 at the bottom.
    columns: Vec<f64>,
    rows: Vec<usize>,
    /// On which side of its operators a feedback goes up, where something says so.
    is_left: Option<bool>,
    /// Of the one feedback by which a loop closes, where there is no other, its number among the edges and the operator
    /// that it goes to.
    says: Option<(usize, usize)>,
    /// How many of its parts have loops about which something is said.
    loops: usize,
}

impl Shape {
    /// That of what is drawn: an algorithm, as the printed chart has it, or a graph that a user has drawn.
    fn of(subject: &Subject, says: bool) -> Self {
        match subject {
            Subject::Algorithm(algorithm, operators) => Self::of_algorithm(*algorithm, *operators, says),
            Subject::Own(graph, places) => {
                let places = match &**places {
                    [] => arranged(graph),
                    own => settled(&placed(own, graph.operators())),
                };
                Self::new(graph.clone(), &places, None, says)
            }
        }
    }

    /// That of an algorithm as the printed chart has it, with the operators beside it that it does not have, and without
    /// those that there are not.
    fn of_algorithm(algorithm: Algorithm, operators: usize, says: bool) -> Self {
        let (graph, places) = (Graph::of_algorithm(algorithm, true), charted(algorithm, operators));
        Self::new(
            graph.of(operators),
            &places,
            Some(Graph::chart(algorithm).is_left),
            says,
        )
    }

    fn new(graph: Graph, places: &[[f64; 2]], is_left: Option<bool>, says: bool) -> Self {
        let plan = Plan::new(&graph).filter(|_| says);
        let rings = || plan.iter().flat_map(Plan::loops);
        let closing: Vec<&Closing> = rings().flat_map(|ring| ring.closing).collect();
        let edges = graph.edges().iter().enumerate();
        let mut backs = edges.filter(|(_, edge)| edge.kind == Kind::Feedback);
        let mut only = |own: &Closing| backs.find(|(_, edge)| (edge.from, edge.to) == (own.from, own.to));
        let says = <[&Closing; 1]>::try_from(closing).ok().and_then(|[own]| only(own));
        Self {
            says: says.map(|(n, edge)| (n, edge.to)),
            loops: rings().count(),
            columns: places.iter().map(|[column, _]| *column).collect(),
            rows: places.iter().map(|[_, row]| nearest(*row)).collect(),
            is_left,
            graph,
        }
    }

    fn across(&self, pitch: f64) -> Across {
        let lefts: Vec<f64> = self.columns.iter().map(|column| pitch * column).collect();
        let ways = Ways::new(&self.graph, &lefts, &self.rows, self.is_left);
        let wide = lefts.iter().copied().fold(0.0, f64::at_least) + NODE[0];
        let [from, to] = ways.sides().unwrap_or([0.0, wide]);
        // Where the carriers are and where their lines come down; below all of them where there is none.
        let carriers = self
            .graph
            .carriers()
            .iter()
            .flat_map(|k| [lefts[*k], lefts[*k] + NODE[0]]);
        let joined = carriers.chain(ways.outputs()).map(|x| [x, x]);
        let bar = joined.reduce(|[from, to], [x, _]| [from.at_most(x), to.at_least(x)]);
        let bar = bar.unwrap_or([0.0, wide]);
        Across {
            rooms: ways.rooms(),
            sides: [
                (from - 2.0).at_most(bar[0] - BAR[0]).at_most(0.0),
                (to + 2.0).at_least(bar[1] + BAR[0]).at_least(wide),
            ],
            bar,
            wide,
            lefts,
            ways,
        }
    }
}

impl Shape {
    /// Whether an operator or a line lies in a place, or nearer to it than lines are to one another.
    fn is_in_the_way(
        &self,
        across: &Across,
        (tops, output): (&[f64], f64),
        [left, top, right, bottom]: [f64; 4],
    ) -> bool {
        let meets = |[[x, y], [end, last]]: [[f64; 2]; 2]| {
            let ([from, to], [high, low]) = ([x.at_most(end), x.at_least(end)], [y.at_most(last), y.at_least(last)]);
            from < right && left < to && high < bottom && top < low
        };
        let nodes = across.lefts.iter().zip(&self.rows).map(|(x, row)| [*x, tops[*row]]);
        let mut nodes = nodes.map(|[x, y]| [[x, y], [x + NODE[0], y + NODE[1]]]);
        let ways = across.ways.at(tops, output);
        let mut lines = ways
            .iter()
            .flat_map(|route| route.way.windows(2).map(|pair| [pair[0], pair[1]]));
        // A line has no breadth here.
        nodes.any(meets) || lines.any(|[[x, y], [end, last]]| meets([[x - 1.0, y - 1.0], [end + 1.0, last + 1.0]]))
    }
}

/// A graph from side to side, where it is so far from one column to the next, from the left edge of the first one on.
#[derive(Debug, Clone)]
struct Across {
    /// The left edge of each operator, and how wide they are together.
    lefts: Vec<f64>,
    wide: f64,
    ways: Ways,
    /// From where to where anything goes, and what the output has to reach, beyond which it goes.
    sides: [f64; 2],
    bar: [f64; 2],
    /// How high each way between two rows is at the least.
    rooms: Vec<f64>,
}

impl Across {
    /// How high the rows lie, each one's upper edge, the lowest one's first, from the uppermost one's on, and the output,
    /// where it is so far from one row to the next, or as far as the lanes between these need.
    fn heights(&self, pitch: f64) -> (Vec<f64>, f64) {
        let [outer, inner @ .., _] = &*self.rooms else {
            return (Vec::new(), 0.0);
        };
        let mut tops = vec![0.0; inner.len() + 1];
        for (row, room) in inner.iter().enumerate().rev() {
            tops[row] = tops[row + 1] + NODE[1] + room.at_least(pitch - NODE[1]);
        }
        let output = tops[0] + NODE[1] + outer.at_least(OUTPUT);
        (tops, output)
    }

    /// Where it stands what a feedback comes to, which goes to an operator whose upper edge is so high: above that one, or
    /// beside the loop; from where to where it goes, and how high.
    fn says(&self, (edge, to): (usize, usize), top: f64, is_beside: bool, zoom: f64) -> Option<(Said, [f64; 4])> {
        // The words stay as large as they are.
        let (long, high) = (SAYS / zoom, LINES * LINE / zoom);
        let middle = 0.5f64.mul_add(NODE[0], self.lefts[to]);
        if is_beside {
            let loops = self.ways.goes_up(edge)?;
            let is_left = loops < middle;
            let from = if is_left { loops - GAP - long } else { loops + GAP };
            return Some((
                Said::Beside(is_left, [loops, top]),
                [from, top, from + long, top + high],
            ));
        }
        let (from, last) = (0.5f64.mul_add(-long, middle), top - ROUND - 6.0);
        Some((Said::Above([middle, last]), [from, last - high, from + long, last]))
    }
}

/// A shape at each whole number of pixels from one column to the next, as far as anything has asked for it.
struct Kept<'a> {
    shape: &'a Shape,
    every: Vec<OnceCell<Across>>,
}

impl<'a> Kept<'a> {
    fn new(shape: &'a Shape) -> Self {
        let count = (0..=count(PITCH[0][1] - PITCH[0][0])).map(|_| OnceCell::new());
        Self {
            shape,
            every: count.collect(),
        }
    }

    fn at(&self, pitch: f64) -> &Across {
        let number = usize::try_from(count(pitch - PITCH[0][0])).unwrap_or(usize::MAX);
        self.every[number.min(self.every.len() - 1)].get_or_init(|| self.shape.across(pitch))
    }
}

/// Where the nodes of a graph lie, and how much smaller than they are meant everything but the words is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    zoom: f64,
    /// From one column to the next, and from one row to the next at the least, before that.
    pitch: [f64; 2],
    /// Where the left edge of the first column and the upper one of the uppermost row lie, from the place's corner on.
    from: [f64; 2],
    /// What is said of a feedback.
    says: Option<Says>,
    /// Where that lies if it does so at the loop itself, from side to side and from top to bottom.
    at_the_loop: Option<[f64; 4]>,
    /// How far the output goes beyond the carriers on either side, and whether its name stands beside it, and not below.
    over: f64,
    is_named_beside: bool,
}

/// The largest of so many whole numbers of pixels, up to the last, by which a length is within a room that grows with them,
/// found by halves, as each takes the ways of all lines anew.
fn widest([least, most]: [f64; 2], room: f64, length: impl Fn(f64) -> f64) -> Option<f64> {
    let fits = |n: u32| length(least + f64::from(n)) <= room;
    let every = count(most - least);
    if fits(every) {
        return Some(most);
    }
    // One that fits, and one that does not.
    let (mut low, mut high) = (fits(0).then_some(0)?, every);
    while high - low > 1 {
        let middle = low.midpoint(high);
        if fits(middle) { low = middle } else { high = middle }
    }
    Some(least + f64::from(low))
}

impl Layout {
    /// Of a shape in a place, as large as it finds room there with everything that is said on it, what its loops come to too:
    /// of a single feedback above the operator that it goes to or beside the loop, and else, or where no such place is free
    /// at any size, below the graph; or without that, where it has no such room either.
    fn new(kept: &Kept<'_>, place: [f64; 2]) -> Option<Self> {
        let of = |ways: &[Saying]| {
            (1..=STEPS).rev().find_map(|n| {
                let zoom = f64::from(n) / f64::from(STEPS);
                ways.iter().find_map(|saying| Self::at(zoom, *saying, kept, place))
            })
        };
        let Shape { says, loops, .. } = kept.shape;
        let at_the_loop = says.and_then(|_| of(&[Saying::Above, Saying::Beside]));
        let below = || {
            Some(*loops)
                .filter(|loops| *loops > 0)
                .and_then(|_| of(&[Saying::Below]))
        };
        at_the_loop.or_else(below).or_else(|| of(&[Saying::Nothing]))
    }

    /// The same at a zoom, with what the loops come to said so: none where there is no room for it so, or something is in
    /// its way.
    fn at(zoom: f64, saying: Saying, kept: &Kept<'_>, place: [f64; 2]) -> Option<Self> {
        let Shape { rows, says, loops, .. } = kept.shape;
        let words = |across: &Across, tops: &[f64]| {
            let own = says.filter(|_| matches!(saying, Saying::Above | Saying::Beside));
            let own = own.and_then(|own| across.says(own, *tops.get(rows[own.1])?, saying == Saying::Beside, zoom));
            own.map_or_default(|(said, place)| (Some(said), Some(place)))
        };
        // A line for the feedback and one for each part that has loops, below everything else.
        let lines = if saying == Saying::Below {
            f64_of(loops + 1)
        } else {
            0.0
        };
        let list = lines * LINE / zoom;
        let room = place.map(|side| 2.0f64.mul_add(-MARGIN, side) / zoom);
        // From where to where everything goes at a pitch.
        let sides = |across: &Across| {
            let (tops, _) = across.heights(PITCH[1][1]);
            let (_, place) = words(across, &tops);
            let [from, to] = across.sides;
            place.map_or([from, to], |[left, _, right, _]| {
                [from.at_most(left), to.at_least(right)]
            })
        };
        let wide = widest(PITCH[0], room[0], |pitch| {
            let [from, to] = sides(kept.at(pitch));
            to - from
        })?;
        let across = kept.at(wide);
        // The nodes in the middle, as far as what is beside them leaves them there.
        let whole = place.map(|side| side / zoom);
        let margin = MARGIN / zoom;
        let [from, to] = sides(across);
        let x = (0.5 * (whole[0] - across.wide))
            .at_most(whole[0] - margin - to)
            .at_least(margin - from);
        // The output, as far as there is room on both sides, and its name.
        let (before, after) = (x + across.bar[0], whole[0] - across.bar[1] - x);
        let over = (before.at_most(after) - margin).at_least(BAR[0]).at_most(BAR[1]);
        let [beside, long, down, under] = NAME.map(|side| side / zoom);
        let is_named_beside = over + beside + long + margin <= after;
        let name = if is_named_beside { down } else { under };
        // How far everything goes above the uppermost row, and how far down from there.
        let heights = |pitch: f64| {
            let (tops, output) = across.heights(pitch);
            let (_, place) = words(across, &tops);
            let lines = across.rooms.last().map_or(0.0, |room| room + 2.0);
            let above = place.map_or(lines, |[_, top, ..]| lines.at_least(-top));
            [above, output + name + list]
        };
        let high = widest(PITCH[1], room[1], |pitch| {
            let [above, below] = heights(pitch);
            above + below
        })?;
        let [above, below] = heights(high);
        let (tops, output) = across.heights(high);
        let (said, place) = words(across, &tops);
        if place.is_some_and(|place| kept.shape.is_in_the_way(across, (&tops, output), place)) {
            return None;
        }
        let from = [x, 0.5f64.mul_add(whole[1] - above - below, above)];
        // As far to the left as anything goes, in as many lines from the lower edge, above which the last one has room for
        // what goes below its letters' feet.
        let first = whole[1] - margin - list + 0.75 * LINE / zoom;
        let listed = Said::Below([margin - from[0], first - from[1], 2.0f64.mul_add(-margin, whole[0])]);
        let said = said.or((saying == Saying::Below).then_some(listed));
        Some(Self {
            zoom,
            pitch: [wide, high],
            from,
            says: said.map(|said| Says { said, zoom }),
            at_the_loop: place,
            over,
            is_named_beside,
        })
    }
}

/// Which operators stand out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Marks<'a> {
    /// Those that are selected.
    pub selected: &'a [usize],
    /// The one that the pointer is over.
    pub over: Option<usize>,
    /// Whether it is over what opens the panel of that one.
    pub is_gear: bool,
    /// The operator of which the port is to be seen from which a line may be drawn, and whether the pointer is over that.
    pub port: Option<(usize, bool)>,
    /// The line that the pointer is over, and the one that is selected, each by where it begins and ends.
    pub lines: [Option<(usize, End)>; 2],
    /// A line that is being drawn, from an operator to a place of the window.
    pub wire: Option<(usize, [f64; 2])>,
    /// The line that it is to take the place of, if it is.
    pub taken: Option<(usize, End)>,
    /// Where it would go to from there, or what an operator would meet that is being moved.
    pub meets: Option<End>,
    /// That one, and how far it has gone.
    pub moved: Option<(usize, [f64; 2])>,
}

/// Where everything lies of a graph that has been drawn, in the window's logical pixels: nothing where the place had no room
/// for it.
#[derive(Debug, Clone, Default)]
pub struct Laid {
    /// Each operator, OP1 first.
    pub nodes: Vec<[f64; 4]>,
    /// The lines.
    pub lines: Vec<Route>,
    /// The output.
    pub output: Option<[f64; 4]>,
    /// What is said at a loop.
    pub words: Option<[f64; 4]>,
    /// How far it is from one column to the next, and from one row.
    pub pitch: [f64; 2],
}

/// An algorithm's graph as the canvas has it, as near together as it ever does, for whoever draws it smaller: in logical
/// pixels of the canvas, from its left and its upper edge on.
#[derive(Debug, Clone)]
pub struct Outline {
    /// Each operator's left and upper edge, OP1 first.
    pub nodes: Vec<[f64; 2]>,
    /// The lines.
    pub lines: Vec<Route>,
    /// From where to where the output goes.
    pub output: [[f64; 2]; 2],
    /// How wide everything is, and how high.
    pub size: [f64; 2],
}

impl Outline {
    /// That of an algorithm.
    #[must_use]
    pub fn of(algorithm: Algorithm) -> Self {
        let shape = Shape::of_algorithm(algorithm, VOICE, false);
        let across = shape.across(PITCH[0][0]);
        let (tops, output) = across.heights(PITCH[1][0]);
        // Above the uppermost row there is room for what comes back to it.
        let [left, right] = across.sides;
        let above = across.rooms.last().copied().unwrap_or_default();
        let corners = across.lefts.iter().zip(&shape.rows);
        let mut lines = across.ways.at(&tops, output);
        for place in lines.iter_mut().flat_map(|route| &mut route.way) {
            *place = [place[0] - left, place[1] + above];
        }
        Self {
            nodes: corners.map(|(x, row)| [x - left, tops[*row] + above]).collect(),
            lines,
            output: [across.bar[0] - BAR[0], across.bar[1] + BAR[0]].map(|x| [x - left, output + above]),
            size: [right - left, output + above],
        }
    }
}

/// How many operators a voice has, and each of the 32 algorithms.
const VOICE: usize = 6;

/// The column and the row of each of so many operators, OP1 first, while a patch plays an algorithm: as the printed chart
/// has it, and those beside it that it does not have.
pub(crate) fn charted(algorithm: Algorithm, operators: usize) -> Vec<[f64; 2]> {
    let places = Graph::chart(algorithm).places.map(|place| place.map(f64::from));
    if operators < places.len() {
        settled(&places[..operators])
    } else {
        placed(&places, operators)
    }
}

/// A graph as it has been drawn last, with where everything of it lies, which is found anew where it is another graph or
/// has another place.
#[derive(Debug, Default)]
pub struct Sketch(Option<(Subject, Given, Option<Fitted>)>);

/// By what it is laid out beside the graph: whether anything is said of its loops, and the size of its place.
type Given = (bool, [f64; 2]);

/// A graph that finds room in its place, with the ways of its lines there.
#[derive(Debug)]
struct Fitted {
    shape: Shape,
    layout: Layout,
    across: Across,
}

impl Sketch {
    /// The column and the row of each of a patch's so many operators, OP1 first, as they are drawn.
    pub(crate) fn places_of(&self, patch: &Patch, operators: usize) -> Vec<[f64; 2]> {
        let subject = Subject::of(patch, operators);
        let last = self.0.as_ref().filter(|(own, ..)| *own == subject);
        let shape = last.and_then(|(.., fitted)| Some(Cow::Borrowed(&fitted.as_ref()?.shape)));
        let shape = shape.unwrap_or_else(|| Cow::Owned(Shape::of(&subject, false)));
        let places = shape.columns.iter().zip(&shape.rows);
        places.map(|(column, row)| [*column, f64_of(*row)]).collect()
    }

    /// Where everything of a graph lies, which is the last one or takes its place.
    fn fit(&mut self, subject: Subject, given @ (says, place): Given) -> Option<&Fitted> {
        let is_last = self
            .0
            .as_ref()
            .is_some_and(|last| (&last.0, last.1) == (&subject, given));
        if !is_last {
            let shape = Shape::of(&subject, says);
            let kept = Kept::new(&shape);
            let layout = Layout::new(&kept, place);
            let across = layout.map(|layout| (layout, kept.at(layout.pitch[0]).clone()));
            let fitted = across.map(|(layout, across)| Fitted { shape, layout, across });
            self.0 = Some((subject, given, fitted));
        }
        self.0.as_ref()?.2.as_ref()
    }

    /// Draws the graph of a part's patch within a place of the window, with what its operators do where it is known what
    /// that takes, and says where everything lies.
    pub fn draw(
        &mut self,
        paint: &mut Paint<'_>,
        place: [f64; 4],
        part: &Part,
        terms: Option<&Terms>,
        marks: Marks<'_>,
    ) -> Laid {
        let operators = terms.map_or(VOICE, |terms| terms.operators);
        let given = (terms.is_some(), [place[2], place[3]]);
        let fitted = self.fit(Subject::of(&part.patch, operators), given);
        fitted.map_or_default(|fitted| fitted.draw(paint, place, part, terms, marks))
    }
}

/// Draws a graph as [`Sketch`] does that has drawn none yet.
pub fn draw(paint: &mut Paint<'_>, place: [f64; 4], part: &Part, terms: Option<&Terms>, marks: Marks<'_>) -> Laid {
    Sketch::default().draw(paint, place, part, terms, marks)
}

impl Fitted {
    fn draw(
        &self,
        paint: &mut Paint<'_>,
        [left, top, ..]: [f64; 4],
        part: &Part,
        terms: Option<&Terms>,
        marks: Marks<'_>,
    ) -> Laid {
        let Self { shape, layout, across } = self;
        let layout = *layout;
        let Layout { zoom, pitch, from, .. } = layout;
        let stroke = paint.grid.stroke(paint.theme.stroke[1]);
        let paint = &mut paint.on(Grid(paint.grid.0 * zoom));
        let shift = [left / zoom + from[0], top / zoom + from[1]];
        let (tops, output) = across.heights(pitch[1]);
        let corners = across.lefts.iter().zip(&shape.rows);
        let drawing = Drawing {
            stroke,
            marks,
            is_on: (0..shape.graph.operators())
                .map(|operator| part.patch.operator(operator).on)
                .collect(),
            is_heard: shape.graph.heard(),
            layout,
            corners: corners.map(|(x, row)| [x + shift[0], tops[*row] + shift[1]]).collect(),
        };
        let mut ways = across.ways.at(&tops, output);
        for place in ways.iter_mut().flat_map(|route| &mut route.way) {
            *place = [place[0] + shift[0], place[1] + shift[1]];
        }
        let bar = across.bar.map(|side| side + shift[0]);
        let output = drawing.output(paint, &ways, (bar, output + shift[1]));
        let is_edge = |route: &&Route| route.to != End::Output;
        ways.iter()
            .filter(|route| is_edge(route) && !route.is_back)
            .for_each(|route| drawing.edge(paint, route));
        for operator in 0..drawing.corners.len() {
            drawing.node(paint, operator, shape.graph.carriers().contains(&operator));
            if let Some(terms) = terms {
                drawing.says(paint, operator, part, terms);
            }
        }
        for route in ways.iter().filter(|route| route.is_back) {
            // Where another line goes down from the same operator it begins on that one's way.
            let begins = ways.iter().any(|other| other.from == route.from && !other.is_back);
            let way = route.way[usize::from(begins)..].to_vec();
            drawing.edge(paint, &Route { way, ..*route });
        }
        if let Some(says) = layout.says {
            paint.leave(Live::Loop(says.moved(shift)));
        }
        drawing.hands(paint);
        let of_window = |place: [f64; 2]| place.map(|side| side * zoom);
        for place in ways.iter_mut().flat_map(|route| &mut route.way) {
            *place = of_window(*place);
        }
        let node = |[left, top]: &[f64; 2]| [*left, *top, NODE[0], NODE[1]].map(|side| side * zoom);
        Laid {
            nodes: drawing.corners.iter().map(node).collect(),
            lines: ways,
            output: Some(output.map(|side| side * zoom)),
            words: layout.at_the_loop.map(|[left, top, right, bottom]| {
                [left + shift[0], top + shift[1], right - left, bottom - top].map(|side| side * zoom)
            }),
            pitch: of_window(pitch),
        }
    }
}

/// What a node says beside its operator's number: its frequency, over the key's or its own, and how loud it is or by how
/// much it modulates others.
pub(crate) fn says(operator: usize, part: &Part) -> [Quantity; 2] {
    let frequency = match part.patch.operator(operator).mode {
        Mode::Fixed => Quantity::Frequency(operator),
        Mode::Ratio => Quantity::Ratio(operator),
    };
    let [level, _] = Quantity::of_level(operator, part);
    [frequency, level]
}

/// The same as it is written.
#[must_use]
pub fn words(operator: usize, part: &Part, terms: &Terms, language: Language) -> [String; 2] {
    says(operator, part).map(|quantity| quantity.text(part, terms, language))
}

/// What stands above a feedback: the parameter, the loop's gain by its operators' levels, which are those of a note while one
/// sounds, with as many figures as a theme has there, and its gain at full level.
#[must_use]
pub fn loop_words(
    part: &Part,
    terms: &Terms,
    alive: Option<&Alive>,
    (numbers, language): (Numbers, Language),
) -> [String; 3] {
    let now = alive.map(|alive| meaning::loop_gain((part, terms), |operator| alive.index(operator)));
    let now = now.unwrap_or_else(|| Quantity::Loop.of(part, terms));
    [
        feedback_words(part, language),
        gain_words(now, (numbers, language)),
        Quantity::FullLoop.text(part, terms, language),
    ]
}

/// What is said of more than one: the parameter, and of each part of the graph that has loops its operators on these and
/// the same of their gain.
#[must_use]
pub fn loops_words(
    own @ (part, _): (&Part, &Terms),
    alive: Option<&Alive>,
    (numbers, language): (Numbers, Language),
) -> Vec<String> {
    let now = alive.map(|alive| meaning::loops(own, |operator| alive.index(operator)));
    let now = now.unwrap_or_else(|| meaning::loops_of(Quantity::Loop, own));
    let most = meaning::loops_of(Quantity::FullLoop, own).into_iter();
    let every = now.into_iter().zip(most).map(|((operators, now), (_, most))| {
        let operators: Vec<String> = operators.iter().map(|operator| (operator + 1).to_string()).collect();
        let words = [
            language.list(&operators),
            gain_words(now, (numbers, language)),
            Quantity::FullLoop.text_of(most, language),
        ];
        language.with("{1}: {2}, {3}", &words.each_ref().map(String::as_str))
    });
    core::iter::once(feedback_words(part, language)).chain(every).collect()
}

/// The feedback's value with its name.
fn feedback_words(part: &Part, language: Language) -> String {
    language.with("Feedback {1}", &[&number(part.patch.voice.feedback.get())])
}

/// A loop gain with as many figures as a theme has there.
fn gain_words(gain: f64, (numbers, language): (Numbers, Language)) -> String {
    match numbers {
        Numbers::Full if gain.is_finite() => format!("\u{3b2} {}", meaning::full(gain)),
        _ => Quantity::Loop.text_of(gain, language),
    }
}

/// What every part of a graph is drawn by.
#[derive(Debug)]
struct Drawing<'a> {
    layout: Layout,
    /// How many of the display's pixels a line takes.
    stroke: i32,
    marks: Marks<'a>,
    /// Which operators are switched on.
    is_on: Vec<bool>,
    /// Which are heard, as carriers or through others.
    is_heard: Vec<bool>,
    /// Each node's left and upper edge.
    corners: Vec<[f64; 2]>,
}

impl Drawing<'_> {
    /// A line through logical places, its middle on the display's pixels wherever it goes upright or level.
    fn line(&self, paint: &mut Paint<'_>, places: &[[f64; 2]], colour: Colour) {
        let on = |place: &[f64; 2]| place.map(|place| paint.grid.middle(place, self.stroke));
        let places: Vec<[f64; 2]> = places.iter().map(on).collect();
        let radius = paint.grid.at(4.0);
        paint.scene.route(&places, radius, f64::from(self.stroke), colour);
    }

    /// The voice's output, so high and beyond what it reaches from side to side, and the carriers' ways to it; and where it
    /// lies.
    fn output(&self, paint: &mut Paint<'_>, ways: &[Route], ([left, right], y): ([f64; 2], f64)) -> [f64; 4] {
        for route in ways.iter().filter(|route| route.to == End::Output) {
            self.line(paint, &route.way, self.hue(paint.theme, route));
        }
        let Layout {
            zoom,
            over,
            is_named_beside,
            ..
        } = self.layout;
        let bar = [left - over, y - 2.0, 2.0f64.mul_add(over, right - left), 4.0];
        let is_met = self.marks.meets == Some(End::Output);
        paint.level(bar, if is_met { paint.theme.text } else { paint.theme.bus });
        let style = self.words(paint.beside(Face::Sans, 11.0));
        let [beside, long, down, under] = NAME.map(|side| side / zoom);
        let at = if is_named_beside {
            [right + over + beside, y + down]
        } else {
            [right + over - long, y + under]
        };
        paint.words(style, at, &paint.named("Out"));
        bar
    }

    /// The colour of a line: a feedback's, or another one's, and that of text where the pointer is over it or has selected
    /// it. One that the pointer has taken away from where it goes is as faint as if it were not there any more.
    fn hue(&self, theme: &Theme, route: &Route) -> Colour {
        let own = Some((route.from, route.to));
        let colour = match route.is_back {
            _ if self.marks.lines.contains(&own) => theme.text,
            true => theme.accent,
            false => theme.edge,
        };
        if self.marks.taken == own {
            colour.faint(FAINT)
        } else {
            colour
        }
    }

    /// A style as large as it is whatever the zoom is.
    fn words(&self, style: Style) -> Style {
        as_large(style, self.layout.zoom)
    }

    /// An edge, a line from one node to another with an arrow's head at its end.
    fn edge(&self, paint: &mut Paint<'_>, route: &Route) {
        let colour = self.hue(paint.theme, route);
        self.line(paint, &route.way, colour);
        if let Some(end) = route.way.last() {
            self.arrow(paint, *end, colour);
        }
    }

    /// The head of an arrow that points down to a place.
    fn arrow(&self, paint: &mut Paint<'_>, [x, y]: [f64; 2], colour: Colour) {
        let grid = paint.grid;
        let tip = [grid.middle(x, self.stroke), grid.on_edge(y)];
        let [half, high] = [5.0, 7.0].map(|side| grid.at(side));
        let left = (tip[0] - half).floor();
        let count = 8 * count((tip[0] + half).ceil() - left);
        let places = (0..=count).map(|n| f64::from(n) / 8.0 + left);
        let lower: Vec<f64> = places
            .map(|x| {
                (1.0 - (x - tip[0]).abs() / half)
                    .at_least(0.0)
                    .mul_add(high, tip[1] - high)
            })
            .collect();
        let upper = vec![tip[1] - high; lower.len()];
        paint.scene.between(whole(left), &upper, &lower, colour);
    }

    /// A node: a box with a solid line about it for a carrier, a broken one for a modulator, and one that stands out for the
    /// operators that are selected; and its number, in its own colour where it is heard. One that is switched off is hollow.
    fn node(&self, paint: &mut Paint<'_>, operator: usize, is_carrier: bool) {
        let [left, top] = self.corners[operator];
        let (grid, theme) = (paint.grid, paint.theme);
        let rect = grid.rect([left, top, NODE[0], NODE[1]]);
        let radius = grid.at(theme.radius[1]);
        let line = grid.stroke(theme.stroke[0]);
        let [fill, border] = if is_carrier { theme.carrier } else { theme.modulator };
        let is_on = self.is_on[operator];
        let fill = if is_on { fill } else { theme.canvas };
        let border = if self.marks.over == Some(operator) {
            theme.text_secondary
        } else {
            border
        };
        if self.marks.meets == Some(End::Operator(operator)) {
            paint.scene.rounded(rect, radius, 2 * self.stroke, fill, theme.text);
        } else if self.marks.selected.contains(&operator) {
            paint.scene.rounded(rect, radius, self.stroke, fill, theme.accent);
        } else if is_carrier {
            paint.scene.rounded(rect, radius, line, fill, border);
        } else {
            paint.scene.rounded(rect, radius, 0, fill, fill);
            broken(paint.scene, rect, radius, line, border);
        }
        let number = Style {
            colour: if is_on && self.is_heard[operator] {
                theme.operators[operator % theme.operators.len()]
            } else {
                theme.text_secondary
            },
            ..paint.style(Face::SansBold, 26.0)
        };
        // As large as leaves room for what the operator does, where it has several figures.
        let words = (operator + 1).to_string();
        let number = paint.fitting(number, (WORDS - 18.0, 0.0), &words);
        paint.words(number, [left + 11.0, top + 39.0], &words);
        if self.layout.zoom >= LARGE {
            let is_over = self.marks.over == Some(operator) && self.marks.is_gear;
            let colour = if is_over { theme.text } else { theme.text_secondary };
            paint.gear([left + GEAR[0], top + GEAR[1]], colour);
        }
    }

    /// What a user does with the graph, above all of it: the port from which a line may be drawn, a line on its way to where
    /// the pointer is, and an operator on its own.
    fn hands(&self, paint: &mut Paint<'_>) {
        let (theme, zoom) = (paint.theme, self.layout.zoom);
        let port = |operator: usize| {
            let [left, top] = *self.corners.get(operator)?;
            Some([0.5f64.mul_add(NODE[0], left), top + NODE[1]])
        };
        if let Some((from, to)) = self.marks.wire
            && let Some([x, y]) = port(from)
        {
            let [end, last] = to.map(|side| side / zoom);
            // Down to where it goes, or round below the operator to what lies above its lower edge.
            let level = if last > y + 2.0 * ROUND {
                f64::midpoint(y, last)
            } else {
                y + ROUND
            };
            self.line(paint, &[[x, y], [x, level], [end, level], [end, last]], theme.text);
        }
        if let Some((operator, is_over)) = self.marks.port
            && let Some(port) = port(operator)
        {
            let fill = if is_over { theme.text } else { theme.canvas };
            paint.disc(port, PORT / zoom, theme.text);
            paint.disc(port, (PORT - 1.5) / zoom, fill);
        }
        if let Some((operator, by)) = self.marks.moved
            && let Some([left, top]) = self.corners.get(operator)
        {
            let [aside, down] = by.map(|side| side / zoom);
            let rect = paint.grid.rect([left + aside, top + down, NODE[0], NODE[1]]);
            let radius = paint.grid.at(theme.radius[1]);
            paint
                .scene
                .rounded(rect, radius, self.stroke, theme.modulator[0].faint(0.5), theme.accent);
        }
    }

    /// What an operator does, beside its number: its frequency, how loud it is or by how much it modulates others, or that
    /// it is not heard, and as a faint bar at its lower edge its level on its scale, with how loud it is now in the note
    /// that sounds.
    fn says(&self, paint: &mut Paint<'_>, operator: usize, part: &Part, terms: &Terms) {
        let [left, top] = self.corners[operator];
        let zoom = self.layout.zoom;
        let is_on = self.is_on[operator];
        let first = if is_on {
            paint.style(Face::Mono, 12.0)
        } else {
            paint.beside(Face::Mono, 12.0)
        };
        let styles = [first, paint.beside(Face::Mono, 11.0)].map(|style| self.words(style));
        // The upper one ends where the wheel begins.
        let room = NODE[0] - WORDS - 4.0;
        let rooms = [if zoom >= LARGE { GEAR[0] - 6.0 - WORDS } else { room }, room];
        // One below the other where they find room so, each whole, or without its unit, or with fewer decimals.
        let lines = if 18.0 * zoom >= 13.0 {
            [Some(23.0), Some(41.0)]
        } else {
            [Some(0.5f64.mul_add(NODE[1], 4.0 / zoom)), None]
        };
        // The last of them tells of one that is not heard.
        let unheard = lines
            .iter()
            .rposition(Option::is_some)
            .filter(|_| !self.is_heard[operator]);
        let every = says(operator, part).into_iter().zip(styles).zip(lines).zip(rooms);
        for (n, (((quantity, style), line), room)) in every.enumerate() {
            if let Some(line) = line.filter(|_| unheard == Some(n)) {
                // Where there is no room for that its number's colour says it alone.
                let words = Some(paint.language.say("Not heard")).filter(|words| paint.width(style, words) <= room);
                if let Some(words) = words {
                    paint.words(style, [left + WORDS, top + line], words);
                }
                continue;
            }
            let value = quantity.of(part, terms);
            let unit = quantity.unit();
            let short = (0..4).rev().map(|decimals| unit.short(value, decimals));
            let (every, language) = (
                [unit.text(value), unit.number(value)].into_iter().chain(short),
                paint.language,
            );
            let mut every = every.map(|words| language.known(words));
            let words = every.find(|words| paint.width(style, words) <= room);
            if let Some((words, line)) = words.zip(line) {
                paint.words(style, [left + WORDS, top + line], &words);
            }
        }
        let output = part.patch.operator(operator).output_level.get();
        let share = (output / 99.0).at_least(0.0).at_most(1.0);
        if is_on {
            // Between the corners, where those are rounder than it is high.
            let aside = Some(paint.theme.radius[1].at_most(0.5 * NODE[1]) / zoom).filter(|radius| *radius > BELOW);
            let (from, long) = (
                left + aside.unwrap_or(0.0),
                2.0f64.mul_add(-aside.unwrap_or(0.0), NODE[0]),
            );
            let bar = [from, top + NODE[1] - BELOW, long, BELOW];
            let own = paint.theme.operators[operator % paint.theme.operators.len()];
            paint.level([from, bar[1], share * long, BELOW], own.faint(FAINT));
            let hue = own;
            paint.leave(Live::Meter { bar, operator, hue });
        }
    }
}

/// A style as large as it is whatever the zoom is.
fn as_large(style: Style, zoom: f64) -> Style {
    Style {
        size: style.size / zoom,
        apart: style.apart / zoom,
        ..style
    }
}

/// Where what the loops come to may be said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Saying {
    Above,
    Beside,
    Below,
    Nothing,
}

/// Where it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Said {
    /// Above the operator that a feedback goes to: about so far from the left, and up from so high.
    Above([f64; 2]),
    /// Beside the loop, at its left or at its right, which goes up there, from the upper edge of that operator on.
    Beside(bool, [f64; 2]),
    /// A line for the feedback and one for each part of the graph that has loops: from there on to the right, the first
    /// one so high, and no longer than so.
    Below([f64; 3]),
}

/// What the loops come to, as it stands on the graph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Says {
    said: Said,
    zoom: f64,
}

impl Says {
    /// The same so far to the right and down.
    fn moved(self, [x, y]: [f64; 2]) -> Self {
        let said = match self.said {
            Said::Above([middle, last]) => Said::Above([middle + x, last + y]),
            Said::Beside(is_left, [at, top]) => Said::Beside(is_left, [at + x, top + y]),
            Said::Below([from, first, long]) => Said::Below([from + x, first + y, long]),
        };
        Self { said, ..self }
    }

    /// Draws it, by the note that sounds, where one does.
    pub(crate) fn draw(self, paint: &mut Paint<'_>, (part, terms): (&Part, &Terms), alive: Option<&Alive>) {
        let (Self { said, zoom }, theme) = (self, paint.theme);
        let own = Style {
            colour: theme.accent,
            ..paint.label()
        };
        let how = (theme.numbers, paint.language);
        let (mono, beside) = (paint.style(Face::Mono, 12.0), paint.beside(Face::Mono, 11.0));
        if let Said::Below([from, first, long]) = said {
            let words = loops_words((part, terms), alive, how).into_iter().enumerate();
            for (line, words) in words {
                let (style, words) = if line == 0 {
                    (own, paint.raised(&words).into_owned())
                } else {
                    (mono, words)
                };
                let y = f64_of(line).mul_add(LINE / zoom, first);
                paint.cut(as_large(style, zoom), [from, y, long], &words);
            }
            return;
        }
        let [name, its_gain, at_most] = loop_words(part, terms, alive, how);
        let words = [&*paint.raised(&name), &its_gain, &at_most];
        for (line, (style, words)) in (0..).zip([own, mono, beside].into_iter().zip(words)) {
            let line = f64::from(line);
            let room = SAYS / zoom;
            let style = paint.fitting(as_large(style, zoom), (room, SMALLEST / zoom), words);
            match said {
                Said::Above([middle, last]) => {
                    let y = (line + 1.0 - LINES).mul_add(LINE / zoom, last);
                    paint.centred(style, [middle, y, room], words);
                }
                Said::Beside(is_left, [at, top]) => {
                    let y = (line + 1.0).mul_add(LINE / zoom, top);
                    if is_left {
                        paint.cut_before(style, [at - GAP, y, room], words);
                    } else {
                        paint.cut(style, [at + GAP, y, room], words);
                    }
                }
                Said::Below(_) => {}
            }
        }
    }
}

/// Draws the broken line about a box, whose corners are whole.
fn broken(scene: &mut Scene, rect: Rect, radius: f64, line: i32, colour: Colour) {
    let half = [rect.right - rect.left, rect.bottom - rect.top].map(|side| 0.5 * f64::from(side));
    let radius = radius.at_most(half[0]).at_most(half[1]);
    let (dash, middle) = (3 * line, 0.5 * f64::from(line));
    // Where a corner is hardly round it is one of the dashes.
    let round = if radius > 3.0 * f64::from(line) {
        whole(radius.ceil())
    } else {
        0
    };
    let [left, top, right, bottom] = [rect.left, rect.top, rect.right, rect.bottom];
    if round > 0 {
        let far = f64::from(round) - middle;
        let across = [(f64::from(left) + middle, far), (f64::from(right) - middle, -far)];
        let down = [(f64::from(top) + middle, far), (f64::from(bottom) - middle, -far)];
        for ((x, aside), (y, along)) in across.into_iter().flat_map(|x| down.map(|y| (x, y))) {
            let way = [[x, y + along], [x, y], [x + aside, y]];
            scene.route(&way, radius - middle, f64::from(line), colour);
        }
    }
    let first = if round > 0 { round + dash } else { 0 };
    let every = usize::try_from(2 * dash).unwrap_or(1);
    for x in (left + first..right - round).step_by(every) {
        let end = (x + dash).min(right - round);
        for y in [top, bottom - line] {
            scene.solid(Rect::new(x, y, end, y + line), colour);
        }
    }
    for y in (top + first..bottom - round).step_by(every) {
        let end = (y + dash).min(bottom - round);
        for x in [left, right - line] {
            scene.solid(Rect::new(x, y, x + line, end), colour);
        }
    }
}

/// Where the wheel lies that opens an operator's panel, in the place that its node has: nowhere where the graph is too
/// small for that.
#[must_use]
pub fn gear_of([left, top, wide, _]: [f64; 4]) -> Option<[f64; 4]> {
    (wide >= LARGE * NODE[0]).then_some([left + wide - CORNER, top, CORNER, CORNER])
}

/// Where the port is pressed from which a line may be drawn, by the place that its node has: from its own upper edge in the
/// middle of the node's lower one on, and for the most part below that, so that whoever presses the node means it.
#[must_use]
pub fn port_of([left, top, wide, high]: [f64; 4]) -> [f64; 4] {
    [0.5f64.mul_add(wide - LEAST, left), top + high - PORT, LEAST, LEAST]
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

/// The same, 0 or more.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0 below 0"
)]
fn count(value: f64) -> u32 {
    value as u32
}

#[cfg(test)]
mod tests {
    use super::{Kept, LINE, Layout, MARGIN, OUTPUT, Said, Shape};
    use crate::arrange::arranged;
    use crate::routes::NODE;
    use keptone_engine::random;
    use keptone_math::MinMax;
    use keptone_model::graph::{Edge, Graph, Kind};

    /// A graph of so many operators, each of which modulates about so many of those before it at the most, with up to so
    /// many feedbacks.
    fn drawn(seed: u64, operators: usize, most: usize, backs: usize) -> Graph {
        let mut count = 0;
        let mut below = |most: usize| {
            count += 1;
            usize::try_from(random::value(seed, count) % u64::try_from(most).unwrap()).unwrap()
        };
        let pairs = (0..operators).flat_map(|from| (0..from).map(move |to| (from, to)));
        let edge = |from, to, kind| Edge { from, to, kind };
        let some = pairs.filter(|_| below(operators) < most);
        let mut edges: Vec<Edge> = some.map(|(from, to)| edge(from, to, Kind::Modulation)).collect();
        for _ in 0..backs {
            let to = below(operators);
            let back = edge(below(to + 1), to, Kind::Feedback);
            if !edges.contains(&back) {
                edges.push(back);
            }
        }
        let carriers: Vec<usize> = (0..operators).filter(|_| below(3) == 0).collect();
        Graph::new(operators, edges, carriers).unwrap()
    }

    /// The same as it is laid out, with something to say about its feedback.
    fn shape(graph: Graph) -> Shape {
        let (places, last) = (arranged(&graph), graph.edges().len() - 1);
        let row = |row: f64| (0..64).position(|n| f64::from(n) >= row).unwrap();
        Shape {
            columns: places.iter().map(|[column, _]| *column).collect(),
            rows: places.iter().map(|[_, own]| row(*own)).collect(),
            is_left: None,
            says: Some((last, graph.edges()[last].to)),
            loops: 1,
            graph,
        }
    }

    /// Everything of a graph finds room in a place, whatever lines go between its rows, beside it and above it: no line
    /// goes level through a row of operators or below the output, and what is said of a feedback lies upon nothing.
    #[test]
    fn a_graph_of_any_kind_has_room_for_its_lines_and_for_what_is_said() {
        let places = [[900.0, 700.0], [700.0, 900.0], [1_200.0, 500.0]];
        let (mut said, mut lanes, mut beside, mut crowded) = (0, 0, 0, [0; 2]);
        for seed in 0..400 {
            let sizes = [4 + seed % 11, 1 + seed % 7, 1 + seed % 8, seed % 3];
            let [operators, most, backs, which] = sizes.map(|n| usize::try_from(n).unwrap());
            let (shape, place) = (shape(drawn(seed, operators, most, backs)), places[which]);
            let kept = Kept::new(&shape);
            let Some(layout) = Layout::new(&kept, place) else {
                continue;
            };
            let across = kept.at(layout.pitch[0]);
            let (tops, output) = across.heights(layout.pitch[1]);
            let rows = shape.rows.iter().map(|row| tops[*row]);
            let node = |(x, y): (&f64, f64)| [*x, y, x + NODE[0], y + NODE[1]];
            let nodes: Vec<[f64; 4]> = across.lefts.iter().zip(rows).map(node).collect();
            let ways = across.ways.at(&tops, output);
            let parts = ways.iter().flat_map(|route| route.way.windows(2)).map(|pair| {
                let [[x, y], [a, b]] = [pair[0], pair[1]];
                [x.at_most(a), y.at_most(b), x.at_least(a), y.at_least(b)]
            });
            let parts: Vec<[f64; 4]> = parts.collect();
            let is_level = |part: &&[f64; 4]| part[3] - part[1] < 1e-9 && part[0] < part[2];
            let levels: Vec<&[f64; 4]> = parts.iter().filter(is_level).collect();
            lanes += levels.len();
            for (n, [left, level, right, _]) in levels.iter().enumerate() {
                // Not in the operators' rows or below the output, and as far from one another as lanes are, or the same one.
                let is_through = tops
                    .iter()
                    .any(|top| *level > top - 1.0 && *level < top + NODE[1] + 1.0);
                assert!(!is_through && *level < output - 1.0, "{seed}: {level}");
                let beside = levels[..n].iter().filter(|other| other[0] < *right && *left < other[2]);
                let mut apart = beside.map(|other| (level - other[1]).abs());
                let near = apart.find(|apart| *apart > 1e-6 && *apart < 8.0 - 1e-6);
                assert_eq!(near, None, "{seed}: {level}");
            }
            let own = layout.says.zip(shape.says).map(|(says, own)| {
                let (top, line) = (tops[shape.rows[own.1]], LINE / layout.zoom);
                match says.said {
                    // Two lines, the first one's letters a quarter of a line above its foot.
                    Said::Below([left, first, wide]) => {
                        let high = 0.75f64.mul_add(-line, first);
                        [left, high, left + wide, 2.0f64.mul_add(line, high)]
                    }
                    said => {
                        let is_beside = matches!(said, Said::Beside(..));
                        across.says(own, top, is_beside, layout.zoom).unwrap().1
                    }
                }
            });
            if let Some([left, high, right, low]) = own {
                said += 1;
                let upon = |part: &&[f64; 4]| part[0] < right && left < part[2] && part[1] < low && high < part[3];
                assert_eq!(nodes.iter().chain(&parts).find(upon), None, "{seed}");
            }
            for [left, high, right, low] in nodes.iter().chain(&parts).chain(&own) {
                let within = |at: f64, n: usize| {
                    let at = (at + layout.from[n]) * layout.zoom;
                    (MARGIN - 1e-9..=place[n] - MARGIN + 1e-9).contains(&at)
                };
                let is_in = [within(*left, 0), within(*right, 0), within(*high, 1), within(*low, 1)];
                assert_eq!(is_in, [true; 4], "{seed}");
            }
            // More lines than find room between two rows that are as near to one another as they may be, and than do above
            // the output.
            let [outer, inner @ .., _] = &*across.rooms else {
                panic!("no rows")
            };
            crowded[0] += usize::from(inner.iter().any(|room| *room > layout.pitch[1] - NODE[1]));
            crowded[1] += usize::from(*outer > OUTPUT);
            let wide = across.wide;
            beside += usize::from(parts.iter().any(|part| part[0] < -12.0 || part[2] > wide + 12.0));
        }
        let [rows, output] = crowded;
        let counts = [said, lanes, beside, rows, output];
        assert!(
            said > 100 && lanes > 1_000 && beside > 100 && rows > 50 && output > 5,
            "{counts:?}"
        );
    }
}
