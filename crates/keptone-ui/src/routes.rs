// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The ways of a graph's lines between its operators (docs/UI.md §3.4), whatever the graph is and wherever its operators
//! lie in their rows: each leaves one from the middle of its lower side and enters another by the middle of its upper
//! one, goes upright and level alone, and over no operator.
//!
//! Lines that leave one operator or enter one may lie upon one another, and no others, but where that says nothing false.
//! Where each of two lines goes to the operator below the other's they would do so for a bit, whichever of them went
//! above the other: one of them enters its own beside the middle there.
//!
//! A line that has rows to pass goes upright beside or between their operators, as near its ends as it finds room. Level
//! parts lie in the ways between the rows, those that would lie upon one another in lanes of their own, in an order in
//! which few lines cross.

use crate::arrange::{ascend, f64_of};
use core::iter::once;
use core::ops::RangeInclusive;
use keptone_math::MinMax;
use keptone_model::graph::{Graph, Kind};

/// An operator's width and height, in logical pixels.
pub const NODE: [f64; 2] = [112.0, 60.0];
/// How far from an operator's sides a line goes beside it where there is room, and how near it goes at the least.
pub const BESIDE: f64 = 18.0;
const NEAR: f64 = 8.0;
/// How far below or above an operator a line goes that goes round it, and how far down the way between two rows one goes
/// that does not.
pub const ROUND: f64 = 12.0;
const DOWN: f64 = 0.6;
/// How far lines are from one another that go beside each other.
const APART: f64 = 8.0;
/// How near the first lane between two rows is to the operators above at the least, and the last one to those below, where
/// an arrow's head finds room.
const ENDS: [f64; 2] = [6.0, 10.0];

/// How far from the middle of an operator a line enters it where it cannot do so there.
const ASIDE: f64 = 12.0;

/// Where a line goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum End {
    /// Into an operator, which it modulates.
    Operator(usize),
    /// Into the voice's output.
    Output,
}

/// A line of a graph.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// The operator that it leaves.
    pub from: usize,
    /// Where it goes.
    pub to: End,
    /// Whether it is a feedback edge.
    pub is_back: bool,
    /// Its corners, from its start to its end, in logical pixels.
    pub way: Vec<[f64; 2]>,
}

/// What a line joins.
#[derive(Debug, Clone, Copy)]
struct Line {
    from: usize,
    to: End,
    is_back: bool,
}

impl Line {
    /// Whether two lines meet somewhere anyway: where they begin, or where they end.
    fn joins(&self, other: &Self) -> bool {
        self.from == other.from || self.to == other.to
    }

    /// Whether they may lie upon one another: those of one kind that join, or that say nothing false together, as they may
    /// then be taken for two others that there are, from where each begins to where the other ends.
    fn shares(&self, other: &Self, lines: &[Self]) -> bool {
        let is = |from: &Self, to: &Self| {
            let mut every = lines.iter();
            every.any(|line| (line.from, line.to, line.is_back) == (from.from, to.to, self.is_back))
        };
        self.is_back == other.is_back && (self.joins(other) || (is(self, other) && is(other, self)))
    }
}

/// Where a level part is to lie in the way between two rows, where nothing else is in its way: as near as it goes to the
/// operators above, some way down, or as near as it goes to those below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Wish {
    Above,
    Down,
    Below,
}

/// A level part of a line.
#[derive(Debug, Clone, Copy)]
struct Level {
    line: usize,
    /// The way between two rows that it lies in, by the number of the row above: that of the lowest row is the one between
    /// it and the output.
    between: usize,
    /// Where the line comes to it and where it leaves it.
    ends: [f64; 2],
    /// Whether it comes there from above, and whether it goes down from there.
    from_above: bool,
    goes_down: bool,
    wish: Wish,
    /// Which lane it lies in: of which of the groups of those that meet in that way, and which of theirs.
    lane: [usize; 2],
}

impl Level {
    /// Where the line goes on upward from it, and where downward.
    fn upward(&self) -> impl Iterator<Item = f64> {
        let is = [self.from_above, !self.goes_down];
        self.ends.into_iter().zip(is).filter(|(_, is)| *is).map(|(x, _)| x)
    }

    fn downward(&self) -> impl Iterator<Item = f64> {
        let is = [!self.from_above, self.goes_down];
        self.ends.into_iter().zip(is).filter(|(_, is)| *is).map(|(x, _)| x)
    }

    /// From where to where it lies.
    fn span(&self) -> [f64; 2] {
        let [one, other] = self.ends;
        [one.at_most(other), one.at_least(other)]
    }

    fn holds(&self, x: f64) -> bool {
        let [from, to] = self.span();
        from <= x && x <= to
    }

    /// Whether it lies over another one, or as near beside it as no two may at one height.
    fn meets(&self, other: &Self) -> bool {
        let [[from, to], [start, end]] = [self.span(), other.span()];
        from <= end + NEAR && start <= to + NEAR
    }
}

/// Where the operators lie from side to side, each one's left edge, and in which rows, from 0 at the bottom; and on which
/// side of them a feedback goes up, where something says so.
#[derive(Debug)]
struct Nodes<'a> {
    lefts: &'a [f64],
    rows: &'a [usize],
    is_left: Option<bool>,
}

impl Nodes<'_> {
    fn middle(&self, operator: usize) -> f64 {
        0.5f64.mul_add(NODE[0], self.lefts[operator])
    }

    /// Where a line begins and where it ends, the output being right below wherever it comes from.
    fn ends(&self, line: &Line) -> [f64; 2] {
        let start = self.middle(line.from);
        match line.to {
            End::Operator(to) => [start, self.middle(to)],
            End::Output => [start, start],
        }
    }

    /// The rows that a line passes, and the ways between two rows in which it comes to them and leaves them: none where it
    /// has one such way alone.
    fn passed(&self, line: &Line) -> Option<(RangeInclusive<usize>, [usize; 2])> {
        let from = self.rows[line.from];
        match line.to {
            End::Output => from.checked_sub(1).map(|last| (0..=last, [from, 0])),
            End::Operator(to) if self.rows[to] < from => {
                let first = self.rows[to] + 1;
                (first < from).then(|| (first..=from - 1, [from, first]))
            }
            End::Operator(to) => Some((from..=self.rows[to], [from, self.rows[to] + 1])),
        }
    }

    /// Where an upright line whose ends are at two places may go past the operators of some rows: as near to these as every
    /// room between two operators and the one on either side of them all lets it, and up to so many steps aside from there.
    fn places(&self, rows: &RangeInclusive<usize>, ends: [f64; 2], steps: usize) -> Vec<f64> {
        let own = self.rows.iter().zip(self.lefts).filter(|(row, _)| rows.contains(row));
        let mut lefts: Vec<f64> = own.map(|(_, left)| *left).collect();
        lefts.sort_by(f64::total_cmp);
        let from = once(f64::NEG_INFINITY).chain(lefts.iter().map(|left| left + NODE[0]));
        let to = lefts.iter().copied().chain(once(f64::INFINITY));
        let mut places = Vec::new();
        for (from, to) in from.zip(to) {
            let aside = BESIDE.at_most(0.5 * (to - from));
            for end in ends {
                let first = end.at_least(from + aside).at_most(to - aside);
                let every = (0..=steps).map(f64_of).flat_map(|n| [n, -n]);
                let every = every.map(|n| APART.mul_add(n, first));
                places.extend(every.filter(|x| from + NEAR <= *x && *x <= to - NEAR));
            }
        }
        places
    }

    /// Where each line goes past the rows that it passes, where it does.
    fn passes(&self, lines: &[Line]) -> Vec<Option<f64>> {
        let middles = (0..self.lefts.len()).map(|operator| self.middle(operator));
        let (least, most) = middles.fold((f64::INFINITY, f64::NEG_INFINITY), |(least, most), x| {
            (least.at_most(x), most.at_least(x))
        });
        let own = lines
            .iter()
            .enumerate()
            .filter_map(|(n, line)| Some((n, line, self.passed(line)?)));
        let mut own: Vec<_> = own.collect();
        // Those that pass the fewest rows first, so that the others go round them.
        own.sort_by_key(|(_, _, (rows, _))| rows.end() - rows.start());
        let steps = own.len();
        let mut passes = vec![None; lines.len()];
        let mut before: Vec<(&Line, [usize; 2], f64)> = Vec::new();
        for (n, line, (rows, between)) in own {
            let ends = self.ends(line);
            let [start, end] = ends;
            // On the side that is asked for, or else on the outer one, which has the most room.
            let is_left = self.is_left.unwrap_or(start + end < least + most);
            let aside = |x: f64| if is_left { x } else { -x };
            let is_on_it = |x: f64| aside(x) < aside(start).at_most(aside(end));
            let is_wrong = |x: f64| line.is_back && self.is_left.is_some() && !is_on_it(x);
            let meets = |x: f64| {
                let [from, to] = ascending(between);
                before.iter().any(|(other, own, at)| {
                    let [low, high] = ascending(*own);
                    from <= high && low <= to && same(x, *at, APART) && !line.shares(other, lines)
                })
            };
            let far = |x: f64| (((x - start).abs() + (x - end).abs()) / HAIR).round();
            let bends = |x: f64| ends.iter().filter(|end| !same(x, **end, HAIR)).count();
            let every = self.places(&rows, ends, steps).into_iter();
            let mut every: Vec<(bool, f64, usize, f64)> =
                every.map(|x| (is_wrong(x), far(x), bends(x), aside(x))).collect();
            every.sort_unstable_by(|a, b| {
                let first = a.0.cmp(&b.0).then(a.1.total_cmp(&b.1));
                first.then(a.2.cmp(&b.2)).then(a.3.total_cmp(&b.3))
            });
            // Rather upon another line than on the wrong side.
            let side = every.first().map(|best| best.0);
            let mut places = every
                .iter()
                .take_while(|own| Some(own.0) == side)
                .map(|own| aside(own.3));
            let free = places.find(|x| !meets(*x));
            passes[n] = free.or_else(|| Some(aside(every.first()?.3)));
            before.extend(passes[n].map(|x| (line, between, x)));
        }
        passes
    }

    /// The level parts of a line, which passes the rows between its ends at a place where there are any.
    fn levels(&self, n: usize, line: &Line, pass: Option<f64>) -> Vec<Level> {
        let [start, end] = self.ends(line);
        let level = |between: usize, ends: [f64; 2], from_above: bool, goes_down: bool, wish: Wish| Level {
            line: n,
            between,
            ends,
            from_above,
            goes_down,
            wish,
            lane: [0; 2],
        };
        let Some(((_, [first, last]), x)) = self.passed(line).zip(pass) else {
            let own = level(self.rows[line.from], [start, end], true, true, Wish::Down);
            return Vec::from_iter((!same(start, end, HAIR)).then_some(own));
        };
        // One that goes up goes round its operators as near as it can.
        let is_up = last > first;
        let wishes = if is_up {
            [Wish::Above, Wish::Below]
        } else {
            [Wish::Down; 2]
        };
        let begins = level(first, [start, x], true, !is_up, wishes[0]);
        let ends = level(last, [x, end], !is_up, true, wishes[1]);
        let own = [begins, ends]
            .into_iter()
            .take(if line.to == End::Output { 1 } else { 2 });
        own.filter(|level| !same(level.ends[0], level.ends[1], HAIR)).collect()
    }
}

/// Two numbers, the smaller one first.
fn ascending([one, other]: [usize; 2]) -> [usize; 2] {
    [one.min(other), one.max(other)]
}

/// The middle of the longest part of a line: none of one that has no parts.
pub(crate) fn middle(way: &[[f64; 2]]) -> Option<[f64; 2]> {
    let long = |pair: &[[f64; 2]]| (pair[0][0] - pair[1][0]).abs() + (pair[0][1] - pair[1][1]).abs();
    let longest = way
        .windows(2)
        .reduce(|most, pair| if long(pair) > long(most) { pair } else { most })?;
    Some([0, 1].map(|n| f64::midpoint(longest[0][n], longest[1][n])))
}

/// How near to one another two places are one.
const HAIR: f64 = 1e-6;

/// Whether two places are nearer to one another than so far.
fn same(one: f64, other: f64, apart: f64) -> bool {
    (one - other).abs() < apart - 0.5 * HAIR
}

/// The lines of a graph between its operators, wherever its rows are: where each goes upright, and which lanes the level
/// parts have.
#[derive(Debug, Clone)]
pub struct Ways {
    lines: Vec<Line>,
    /// The middle of each operator from side to side, and its row.
    middles: Vec<f64>,
    rows: Vec<usize>,
    levels: Vec<Level>,
    /// What each way between two rows has, from the one below the lowest row on: for each group of lines that meet there
    /// where its lanes are to lie, from above.
    between: Vec<Vec<Vec<Wish>>>,
}

impl Ways {
    /// Those of a graph whose operators have some left edges and lie in some rows, from 0 at the bottom: of its edges in
    /// their order, and then of its carriers to the output. A feedback goes up on the side of its operators that is given,
    /// or on the one that is further from the graph's middle.
    #[must_use]
    pub fn new(graph: &Graph, lefts: &[f64], rows: &[usize], is_left: Option<bool>) -> Self {
        let edges = graph.edges().iter().map(|edge| Line {
            from: edge.from,
            to: End::Operator(edge.to),
            is_back: edge.kind == Kind::Feedback,
        });
        let carriers = graph.carriers().iter().map(|from| Line {
            from: *from,
            to: End::Output,
            is_back: false,
        });
        let lines: Vec<Line> = edges.chain(carriers).collect();
        let nodes = Nodes { lefts, rows, is_left };
        let passes = nodes.passes(&lines);
        let own = lines.iter().zip(passes).enumerate();
        let mut levels: Vec<Level> = own.flat_map(|(n, (line, pass))| nodes.levels(n, line, pass)).collect();
        let most = rows.iter().max().map_or(0, |row| row + 1);
        let between = (0..=most).map(|between| lanes(&mut levels, between, &lines)).collect();
        // Where one is to go down from its lane to an operator, and another from above to a lane below it.
        let is_upon = |own: &Level, other: &Level| {
            let is_below = own.between == other.between && own.lane[0] == other.lane[0] && own.lane[1] < other.lane[1];
            let [one, next] = [own, other].map(|level| &lines[level.line]);
            let tells = is_below && !one.joins(next) && !one.shares(next, &lines);
            tells && other.upward().any(|x| same(x, own.ends[1], NEAR))
        };
        for n in 0..levels.len() {
            let own = levels[n];
            if own.goes_down && levels.iter().any(|other| is_upon(&own, other)) {
                levels[n].ends[1] += ASIDE.copysign(own.ends[0] - own.ends[1]);
            }
        }
        Self {
            middles: (0..lefts.len()).map(|operator| nodes.middle(operator)).collect(),
            rows: rows.to_vec(),
            lines,
            levels,
            between,
        }
    }

    /// How high each way between two rows has to be at the least for its lanes to lie apart, from the one between the
    /// lowest row and the output on; and, as the last one, how far the lines go above the uppermost row.
    #[must_use]
    pub fn rooms(&self) -> Vec<f64> {
        let last = self.between.len() - 1;
        let room = |(n, groups): (usize, &Vec<Vec<Wish>>)| {
            let most = groups.iter().map(Vec::len).max()?;
            let ends = if n == last { ROUND } else { ENDS[0] + ENDS[1] };
            Some(APART.mul_add(f64_of(most - 1), ends))
        };
        self.between
            .iter()
            .enumerate()
            .map(|own| room(own).unwrap_or(0.0))
            .collect()
    }

    /// Where a line goes up, by its number: a feedback, by that of its edge.
    #[must_use]
    pub fn goes_up(&self, line: usize) -> Option<f64> {
        let first = self.levels.iter().find(|level| level.line == line)?;
        (first.from_above && !first.goes_down).then_some(first.ends[1])
    }

    /// Where each line to the output comes down to it.
    pub fn outputs(&self) -> impl Iterator<Item = f64> + '_ {
        let own = self.lines.iter().enumerate().filter(|(_, line)| line.to == End::Output);
        own.map(|(n, line)| {
            let last = self.levels.iter().rfind(|level| level.line == n);
            last.map_or(self.middles[line.from], |level| level.ends[1])
        })
    }

    /// From where to where the lines go from side to side: nowhere where there is none that goes level.
    #[must_use]
    pub fn sides(&self) -> Option<[f64; 2]> {
        let every = self.levels.iter().map(Level::span);
        every.reduce(|[from, to], [start, end]| [from.at_most(start), to.at_least(end)])
    }

    /// The lines where each row's upper edge is at some height, that of the lowest row first, and the output at another.
    #[must_use]
    pub fn at(&self, tops: &[f64], output: f64) -> Vec<Route> {
        let heights = self.heights(tops, output);
        let of = |(n, line): (usize, &Line)| {
            let mut way = vec![[self.middles[line.from], tops[self.rows[line.from]] + NODE[1]]];
            for level in self.levels.iter().filter(|level| level.line == n) {
                let [group, lane] = level.lane;
                way.extend(level.ends.map(|x| [x, heights[level.between][group][lane]]));
            }
            let low = match line.to {
                End::Operator(to) => tops[self.rows[to]],
                End::Output => output,
            };
            way.push([way[way.len() - 1][0], low]);
            Route {
                from: line.from,
                to: line.to,
                is_back: line.is_back,
                way,
            }
        };
        self.lines.iter().enumerate().map(of).collect()
    }

    /// How high the lanes lie: as near as the others let them be to where they are to.
    fn heights(&self, tops: &[f64], output: f64) -> Vec<Vec<Vec<f64>>> {
        let of = |(between, groups): (usize, &Vec<Vec<Wish>>)| -> Vec<Vec<f64>> {
            let to = between.checked_sub(1).map_or(output, |row| tops[row]);
            let above = tops.get(between).map(|top| top + NODE[1]);
            // Above the uppermost row there is as much room as it takes.
            let from = above.unwrap_or(to - 2.0 * ROUND);
            let heights = |lanes: &Vec<Wish>| {
                let wish = |wish: &Wish| match wish {
                    Wish::Above => from + ROUND,
                    Wish::Down => DOWN.mul_add(to - from, from),
                    Wish::Below => to - ROUND,
                };
                let others = f64_of(lanes.len() - 1);
                let room = to - from - ENDS[0] - ENDS[1];
                let side = if above.is_some() && others > 0.0 {
                    APART.at_most(room / others)
                } else {
                    APART
                };
                // Less the distances between them the lanes ascend, and so they do where none goes further than that.
                let before = |n: usize| side * f64_of(n);
                let least = above.map_or(f64::NEG_INFINITY, |above| above + ENDS[0]);
                let most = to - ENDS[1] - side * others;
                let mut heights: Vec<f64> = (0..).zip(lanes).map(|(n, own)| wish(own) - before(n)).collect();
                ascend(&mut heights);
                let every = (0..).zip(heights);
                every
                    .map(|(n, height)| height.at_least(least).at_most(most) + before(n))
                    .collect()
            };
            groups.iter().map(heights).collect()
        };
        self.between.iter().enumerate().map(of).collect()
    }
}

/// What is to be said against a level part's place among others: how often two lines would lie upon one another for a
/// bit, how often two cross, and how many of them are to lie the other way about.
type Against = (usize, usize, usize);

/// The level parts in one way between two rows from above to below, each put where the least is to be said against its place
/// among those before it.
fn ordered(levels: &[Level], between: usize, lines: &[Line]) -> Vec<usize> {
    let over = |upper: usize, lower: usize| -> Against {
        let [upper, lower] = [&levels[upper], &levels[lower]];
        let disorder = usize::from(upper.wish > lower.wish);
        let (one, other) = (&lines[upper.line], &lines[lower.line]);
        if one.joins(other) || one.shares(other, lines) {
            return (0, 0, disorder);
        }
        let upon = upper.downward().flat_map(|x| lower.upward().map(move |at| (x, at)));
        let crossed = upper.downward().filter(|x| lower.holds(*x)).count();
        let crossing = lower.upward().filter(|x| upper.holds(*x)).count();
        (
            upon.filter(|(x, at)| same(*x, *at, NEAR)).count(),
            crossed + crossing,
            disorder,
        )
    };
    let mut order: Vec<usize> = Vec::new();
    for n in (0..levels.len()).filter(|n| levels[*n].between == between) {
        // Above all of them, and then below one more after another.
        let mut sum = order.iter().fold((0, 0, 0), |sum: Against, other| {
            let own = over(n, *other);
            (sum.0 + own.0, sum.1 + own.1, sum.2 + own.2)
        });
        let mut best = (sum, 0);
        for (place, other) in (1..).zip(&order) {
            let (was, now) = (over(n, *other), over(*other, n));
            sum = (sum.0 - was.0 + now.0, sum.1 - was.1 + now.1, sum.2 - was.2 + now.2);
            best = best.min((sum, place));
        }
        order.insert(best.1, n);
    }
    order
}

/// The level parts in one way between two rows, from above to below, in groups: those that meet one another, one that meets
/// one of them, and so on.
fn groups(levels: &[Level], order: &[usize]) -> Vec<Vec<usize>> {
    let mut starts = order.to_vec();
    starts.sort_by(|a, b| levels[*a].span()[0].total_cmp(&levels[*b].span()[0]));
    // One that begins beyond all before it begins another group.
    let (mut group, mut end) = (vec![0; levels.len()], f64::NEG_INFINITY);
    let mut count = 0;
    for n in starts {
        let [from, to] = levels[n].span();
        count += usize::from(from > end + NEAR);
        (group[n], end) = (count, end.at_least(to));
    }
    let mut groups = vec![Vec::new(); count + 1];
    for n in order {
        groups[group[*n]].push(*n);
    }
    groups.retain(|group| !group.is_empty());
    groups
}

/// Puts the level parts in one way between two rows into lanes: for each group of those that meet there where its lanes
/// are to lie, from above.
fn lanes(levels: &mut [Level], between: usize, lines: &[Line]) -> Vec<Vec<Wish>> {
    let order = ordered(levels, between, lines);
    let mut groups = Vec::new();
    for group in self::groups(levels, &order) {
        let mut own_lanes: Vec<(Wish, Vec<usize>)> = Vec::new();
        for n in group {
            let own = &levels[n];
            let is_upon = |other: &usize| {
                let other = &levels[*other];
                own.meets(other) && !lines[own.line].shares(&lines[other.line], lines)
            };
            // Below the last one that it would lie upon, with others that are to lie as high.
            let last = own_lanes.iter().rposition(|(_, lane)| lane.iter().any(is_upon));
            let first = last.map_or(0, |last| last + 1);
            let after = own_lanes[first..].iter().position(|(wish, _)| *wish >= own.wish);
            let at = after.map_or(own_lanes.len(), |after| first + after);
            if own_lanes.get(at).is_none_or(|(wish, _)| *wish != own.wish) {
                own_lanes.insert(at, (own.wish, Vec::new()));
            }
            own_lanes[at].1.push(n);
        }
        for (lane, (_, own)) in own_lanes.iter().enumerate() {
            for n in own {
                levels[*n].lane = [groups.len(), lane];
            }
        }
        groups.push(own_lanes.into_iter().map(|(wish, _)| wish).collect());
    }
    groups
}
