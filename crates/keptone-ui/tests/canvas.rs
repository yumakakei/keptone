// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! Themes and the display's grid (docs/UI.md §2.5, §6b).
//! The graph of each algorithm as it is seen (docs/UI.md §3.3): whatever the eye follows from one
//! node to another on the picture is what modulates what, and nothing else is.

use keptone_model::graph::{Graph, Kind};
use keptone_model::part::Part;
use keptone_model::voice::Algorithm;
use keptone_render::colour::Colour;
use keptone_render::cpu::Canvas;
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene};
use keptone_ui::canvas::{self, Marks};
use keptone_ui::grid::Grid;
use keptone_ui::paint::Paint;
use keptone_ui::text::{Face, Hinting, Text};
use keptone_ui::theme::Theme;
use keptone_ui::words::Language;
use std::collections::BTreeSet;

/// The canvas, in logical pixels and in the display's, two for each.
const PART: [f64; 4] = [0.0, 0.0, 1_200.0, 560.0];
const SCALE: i32 = 2;
const WIDE: i32 = 2_400;
const HIGH: i32 = 1_120;

/// Colours that are told apart wherever one covers a pixel whole.
const EDGE: [u8; 3] = [255, 0, 0];
const LOOP: [u8; 3] = [0, 255, 0];
const BUS: [u8; 3] = [0, 0, 255];
const CARRIER: [[u8; 3]; 2] = [[40, 40, 40], [80, 80, 80]];
const MODULATOR: [[u8; 3]; 2] = [[20, 20, 20], [60, 60, 60]];
const NUMBERS: [[u8; 3]; 6] = [
    [255, 255, 0],
    [255, 0, 255],
    [0, 255, 255],
    [255, 128, 0],
    [128, 0, 255],
    [0, 128, 255],
];

/// A theme by which each of what there is has another colour, with corners of a node that are so round.
fn round(radius: f64) -> Theme {
    let colour = |codes: [u8; 3]| Colour::of_srgb(codes, 1.0);
    let mut theme = Theme::membrane();
    theme.edge = colour(EDGE);
    theme.accent = colour(LOOP);
    theme.bus = colour(BUS);
    theme.carrier = CARRIER.map(colour);
    theme.modulator = MODULATOR.map(colour);
    theme.operators = NUMBERS.map(colour);
    theme.canvas = colour([0; 3]);
    theme.text_secondary = colour(OVER);
    theme.radius[1] = radius;
    theme
}

/// The same with those of the built-in one.
fn theme() -> Theme {
    round(2.0)
}

/// A picture of a graph.
struct Picture(Vec<u32>);

/// The line about what the pointer is over, and the number of what is switched off.
const OVER: [u8; 3] = [200, 100, 50];

impl Picture {
    fn of(algorithm: Algorithm) -> Self {
        Self::with(algorithm, Marks::default(), |_| ()).0
    }

    /// With some of the operators standing out, of a part of which something is changed, and where its nodes are said to
    /// be.
    fn with(algorithm: Algorithm, marks: Marks, change: impl FnOnce(&mut Part)) -> (Self, Vec<Rect>) {
        Self::by(&theme(), algorithm, marks, change)
    }

    /// The same by another theme.
    fn by(theme: &Theme, algorithm: Algorithm, marks: Marks, change: impl FnOnce(&mut Part)) -> (Self, Vec<Rect>) {
        let whole = Rect::new(0, 0, WIDE, HIGH);
        let (mut scene, mut text) = (Scene::new(whole), Text::new(Hinting::None, Stripes::None));
        let mut part = Part::initial(true);
        part.patch.voice.algorithm = algorithm;
        change(&mut part);
        let mut paint = Paint {
            scene: &mut scene,
            text: &mut text,
            theme,
            grid: Grid(f64::from(SCALE)),
            language: Language::English,
            lives: &mut Vec::new(),
        };
        // The nodes and the ways alone, whose colours nothing covers.
        let laid = canvas::draw(&mut paint, PART, &part, None, marks);
        let nodes = laid.nodes.into_iter().map(|node| Grid(f64::from(SCALE)).rect(node));
        let nodes = nodes.collect();
        (Self::drawn(&scene, &text), nodes)
    }

    fn drawn(scene: &Scene, text: &Text) -> Self {
        let [wide, high] = [WIDE, HIGH].map(|side| usize::try_from(side).unwrap());
        let mut canvas = Canvas::new(wide, high);
        canvas.draw(scene.shapes(), text.masks().words(), Rect::new(0, 0, WIDE, HIGH));
        Self(canvas.pixels().to_vec())
    }

    /// The colour of a pixel, black where nothing is.
    fn at(&self, [x, y]: [i32; 2]) -> [u8; 3] {
        let [_, codes @ ..] = self.0[place([x, y])].to_be_bytes();
        codes
    }

    fn is(&self, at: [i32; 2], colour: [u8; 3]) -> bool {
        self.at(at) == colour
    }

    /// How many pixels in a row about one have a colour.
    fn run(&self, [x, y]: [i32; 2], colour: [u8; 3]) -> i32 {
        let left = (0..x).rev().take_while(|x| self.is([*x, y], colour)).count();
        let right = (x..WIDE).take_while(|x| self.is([*x, y], colour)).count();
        i32::try_from(left + right).unwrap()
    }

    /// The pixels of a colour, each with the number of the patch in which it lies, from 1 on, and how many patches there are.
    fn patches(&self, colour: [u8; 3]) -> (Vec<u32>, u32) {
        let (mut numbers, mut count) = (vec![0; self.0.len()], 0);
        for start in (0..HIGH).flat_map(|y| (0..WIDE).map(move |x| [x, y])) {
            if numbers[place(start)] > 0 || !self.is(start, colour) {
                continue;
            }
            count += 1;
            numbers[place(start)] = count;
            let mut front = vec![start];
            while let Some([x, y]) = front.pop() {
                for next in [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]] {
                    let within = (0..WIDE).contains(&next[0]) && (0..HIGH).contains(&next[1]);
                    if within && numbers[place(next)] == 0 && self.is(next, colour) {
                        numbers[place(next)] = count;
                        front.push(next);
                    }
                }
            }
        }
        (numbers, count)
    }

    /// The box about an operator's number, once it has been found by its colour.
    fn node(&self, operator: usize) -> Rect {
        let every = (0..HIGH).flat_map(|y| (0..WIDE).map(move |x| [x, y]));
        let number: Vec<[i32; 2]> = every.filter(|at| self.is(*at, NUMBERS[operator])).collect();
        let ends = |n: usize| {
            let along = number.iter().map(|at| at[n]);
            [along.clone().min().unwrap(), along.max().unwrap()]
        };
        let ([left, _], [top, bottom]) = (ends(0), ends(1));
        let (x, y) = (left - 4 * SCALE, i32::midpoint(top, bottom));
        // From there to where nothing is.
        let empty = |at: &[i32; 2]| self.is(*at, [0; 3]);
        let go = |step: [i32; 2]| {
            let mut every = (0..).map(|n| [x + n * step[0], y + n * step[1]]);
            every.find(empty).unwrap()
        };
        let rect = Rect::new(go([-1, 0])[0] + 1, go([0, -1])[1] + 1, go([1, 0])[0], go([0, 1])[1]);
        // The number lies at its left side, in the middle from above to below.
        let apart = [left - rect.left - 11 * SCALE, y - i32::midpoint(rect.top, rect.bottom)];
        assert!((0..=6).contains(&apart[0]) && apart[1].abs() <= 2 * SCALE, "{apart:?}");
        rect
    }
}

/// Where a pixel lies in a picture.
fn place([x, y]: [i32; 2]) -> usize {
    usize::try_from(y * WIDE + x).unwrap()
}

#[test]
fn a_node_has_its_operator_s_number() {
    let picture = Picture::of(Algorithm::new(5).unwrap());
    for (operator, hue) in NUMBERS.into_iter().enumerate() {
        let (node, mut text) = (picture.node(operator), Text::new(Hinting::None, Stripes::None));
        // The digit of which the node's picture differs the least, drawn at the number's place.
        let whole = Rect::new(0, 0, WIDE, HIGH);
        let differs = (0..=9).map(|digit: u32| {
            let (digit, mut scene) = (digit.to_string(), Scene::new(whole));
            let at = [node.left + 11 * SCALE, node.top + 39 * SCALE].map(f64::from);
            text.draw(
                &mut scene,
                theme().cut(Face::SansBold),
                52.0,
                at,
                &digit,
                Colour::of_srgb(hue, 1.0),
            );
            let alone = Picture::drawn(&scene, &text);
            let Rect {
                left,
                top,
                right,
                bottom,
            } = node;
            let every = (top..bottom).flat_map(|y| (left..right).map(move |x| [x, y]));
            every.filter(|at| picture.is(*at, hue) != alone.is(*at, hue)).count()
        });
        let nearest = differs.enumerate().min_by_key(|(_, count)| *count).unwrap();
        assert_eq!(nearest.0, operator + 1, "{nearest:?}");
    }
}

#[test]
fn what_is_followed_on_the_graph_is_what_modulates_what() {
    for algorithm in (1..=32).map(|number| Algorithm::new(number).unwrap()) {
        let (picture, said) = Picture::with(algorithm, Marks::default(), |_| ());
        let graph = Graph::of_algorithm(algorithm, true);
        let number = algorithm.number();
        let nodes: Vec<Rect> = (0..6).map(|operator| picture.node(operator)).collect();
        assert_eq!(nodes, said);
        let middle = |operator: usize| i32::midpoint(nodes[operator].left, nodes[operator].right);
        let (ways, _) = picture.patches(EDGE);
        let edge = |operator: usize, y: i32| ways[place([middle(operator), y])];
        let above = |operator: usize| edge(operator, nodes[operator].top - 2);
        let below = |operator: usize| edge(operator, nodes[operator].bottom + 1);
        let is = |kind: Kind, from: usize, to: usize| {
            let edges = graph.edges().iter();
            edges
                .filter(|edge| edge.kind == kind)
                .any(|edge| (edge.from, edge.to) == (from, to))
        };
        for from in 0..6 {
            // Every one has a way down, as wide as a line.
            assert!(below(from) > 0, "{number}: {from}");
            assert_eq!(picture.run([middle(from), nodes[from].bottom + 3], EDGE), 2 * SCALE);
            for (to, node) in nodes.iter().enumerate() {
                let is_followed = above(to) > 0 && above(to) == below(from);
                assert_eq!(is_followed, is(Kind::Modulation, from, to), "{number}: {from} to {to}");
                // An arrow's head.
                let head = picture.run([middle(to), node.top - 5 * SCALE], EDGE);
                assert!(!is_followed || head > 4 * SCALE, "{number}: {head} to {to}");
            }
            // Nothing lies over a node.
            let Rect {
                left,
                top,
                right,
                bottom,
            } = nodes[from];
            for at in (top..bottom).flat_map(|y| (left..right).map(move |x| [x, y])) {
                assert!(
                    ![EDGE, LOOP, BUS].contains(&picture.at(at)),
                    "{number}: {from} at {at:?}"
                );
            }
            // A carrier has a whole line about it, whose way goes to the output, and a modulator a broken one.
            let (is_carrier, along) = (graph.carriers().contains(&from), left + 4 * SCALE..right - 4 * SCALE);
            let [_, line] = if is_carrier { CARRIER } else { MODULATOR };
            for y in [top, bottom - 1] {
                let count = along.clone().filter(|x| picture.is([*x, y], line)).count();
                let share = f64::from(u32::try_from(count).unwrap()) / f64::from(along.end - along.start);
                let right = if is_carrier { 1.0..=1.0 } else { 0.4..=0.6 };
                assert!(right.contains(&share), "{number}: {share} of {from}");
            }
            // A loop may begin on the way.
            let goes_on = |y: &i32| [EDGE, LOOP].contains(&picture.at([middle(from), *y]));
            let end = (bottom..HIGH).find(|y| !goes_on(y)).unwrap();
            assert_eq!(picture.is([middle(from), end], BUS), is_carrier, "{number}: {from}");
            assert!(!is_carrier || picture.run([middle(from), end], BUS) > right - left);
        }
        // Every feedback goes from below one round to above another, and there are no others.
        let (loops, count) = picture.patches(LOOP);
        let mut feedbacks = 0;
        for (from, to) in (0..6).flat_map(|from| (0..6).map(move |to| (from, to))) {
            let end = loops[place([middle(to), nodes[to].top - 2])];
            // On the side on which the chart has it.
            let side = if Graph::chart(algorithm).is_left { -SCALE } else { SCALE };
            let start = [middle(from) + 3 * side, nodes[from].bottom + 12 * SCALE];
            let is_followed = end > 0 && loops[place(start)] == end;
            assert_eq!(is_followed, is(Kind::Feedback, from, to), "{number}: {from} to {to}");
            let head = picture.run([middle(to), nodes[to].top - 5 * SCALE], LOOP);
            assert!(!is_followed || head > 4 * SCALE, "{number}: {head} to {to}");
            feedbacks += u32::from(is_followed);
        }
        assert_eq!(count, feedbacks, "{number}");
        // Ways that do not belong together keep apart.
        let every = (0..HIGH).flat_map(|y| (0..WIDE).map(move |x| [x, y]));
        for at in every.filter(|at| ways[place(*at)] > 0) {
            for [x, y] in [[1, 0], [0, 1], [1, 1], [1, -1]] {
                for n in 1..=4 * SCALE {
                    let other = ways[place([at[0] + n * x, at[1] + n * y])];
                    assert!(other == 0 || other == ways[place(at)], "{number}: at {at:?}");
                }
            }
        }
    }
}

#[test]
fn a_broken_line_goes_round_a_node_s_corners() {
    // Corners of 28 pixels, by a line of two.
    let (corner, algorithm) = (28i32, Algorithm::new(5).unwrap());
    let (picture, nodes) = Picture::by(&round(14.0), algorithm, Marks::default(), |_| ());
    let is_line = |at: [i32; 2]| picture.at(at)[0].abs_diff(MODULATOR[1][0]) < 12;
    for own in [1, 3, 5] {
        let Rect {
            left,
            top,
            right,
            bottom,
        } = nodes[own];
        for (x, across) in [(left, 1), (right - 1, -1)] {
            for (y, down) in [(top, 1), (bottom - 1, -1)] {
                // The middle of its corner's circle, and places so far from that toward the corner.
                let place = |far: f64, turn: f64| {
                    let (sine, cosine) = turn.sin_cos();
                    [(x, across, cosine), (y, down, sine)].map(|(side, way, share)| {
                        let from_the_side: i32 =
                            format!("{:.0}", f64::from(corner) - 0.5 - far * share).parse().unwrap();
                        side + way * from_the_side
                    })
                };
                // Nothing goes on along the sides into the corner.
                for along in 0..10 {
                    assert!(picture.is([x + across * along, y], [0; 3]), "{own}: {along}");
                    assert!(picture.is([x, y + down * along], [0; 3]), "{own}: {along}");
                }
                for n in 1..18u8 {
                    let turn = f64::from(n) * core::f64::consts::PI / 36.0;
                    assert!(is_line(place(27.0, turn)), "{own}: {n} of {across} {down}");
                    assert!(picture.is(place(30.0, turn), [0; 3]), "{own}: {n} of {across} {down}");
                }
            }
        }
        // Between them there are pieces as long as what is left out.
        let along = |row: i32| (left + corner..right - corner).filter(|x| is_line([*x, row])).count();
        let long = usize::try_from(right - left - 2 * corner).unwrap();
        for row in [top, top + 1, bottom - 1] {
            let pieces = along(row);
            assert!(pieces.abs_diff(long / 2) <= 6, "{own}: {pieces} of {long}");
        }
        assert_eq!(along(top + 3), 0);
    }
}

#[test]
fn an_operator_that_stands_out_is_seen() {
    // OP1 is a carrier, and OP2 and OP3 are not.
    let algorithm = Algorithm::new(18).unwrap();
    for own in 0..3 {
        let line = |picture: &Picture, node: Rect, y: i32| {
            let along = node.left + 4 * SCALE..node.right - 4 * SCALE;
            let colours: BTreeSet<[u8; 3]> = along.map(|x| picture.at([x, y])).collect();
            colours
        };
        // The one that is selected has a whole line about it, as wide as a way, whatever it is.
        let selected = Marks {
            selected: &[own],
            ..Marks::default()
        };
        let (picture, nodes) = Picture::with(algorithm, selected, |_| ());
        for (operator, node) in nodes.iter().enumerate() {
            let is_own = operator == own;
            for y in [node.top, node.top + 2 * SCALE - 1, node.bottom - 1] {
                let is_so = line(&picture, *node, y) == BTreeSet::from([LOOP]);
                assert_eq!(is_so, is_own, "{operator} of {own}");
            }
        }
        // The one that the pointer is over has its own in another colour.
        let over = Marks {
            over: Some(own),
            ..Marks::default()
        };
        let (picture, nodes) = Picture::with(algorithm, over, |_| ());
        for (operator, node) in nodes.iter().enumerate() {
            let is_so = line(&picture, *node, node.top).contains(&OVER);
            assert_eq!(is_so, operator == own, "{operator} of {own}");
        }
        // One that is switched off has no ground, and its number no colour of its own.
        let off = |part: &mut Part| part.patch.voice.operators[own].on = false;
        let (picture, nodes) = Picture::with(algorithm, Marks::default(), off);
        for (operator, node) in nodes.iter().enumerate() {
            // But for the wheel in its corner, which has the colour of what stands beside the text.
            let within = (node.top..node.bottom).flat_map(|y| (node.left..node.right).map(move |x| [x, y]));
            let within = within.filter(|[x, y]| *x < node.right - 20 * SCALE || *y > node.top + 20 * SCALE);
            let colours: BTreeSet<[u8; 3]> = within.map(|at| picture.at(at)).collect();
            let [ground, _] = if operator == 0 { CARRIER } else { MODULATOR };
            let is_on = operator != own;
            assert_eq!(colours.contains(&ground), is_on, "{operator} of {own}");
            assert_eq!(colours.contains(&NUMBERS[operator]), is_on);
            assert_eq!(colours.contains(&OVER), !is_on);
        }
    }
}
