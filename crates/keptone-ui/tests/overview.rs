// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What the editor shows so far: the parts of its first view in their places at any size and
//! scale of the window, what each of them follows, and nothing drawn anew once nothing changes.

mod drawn;

use drawn::{Drawn, Unheard, pixels, state_of};
use keptone_engine::engine::{Key, Notes};
use keptone_host::edits::Edit;
use keptone_host::io::Message;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings};
use keptone_model::state::{self, State};
use keptone_model::voice::{Algorithm, Mode, Value};
use keptone_platform::{Button, Event, Modifiers, Pointer};
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene, Shape};
use keptone_ui::canvas::{self, Laid, Marks};
use keptone_ui::grid::Grid;
use keptone_ui::live::{Kept, Sounds};
use keptone_ui::meaning::{Quantity, Terms};
use keptone_ui::overview::{LEAST, Overview, SIZE};
use keptone_ui::paint::{Paint, Style};
use keptone_ui::places::Target;
use keptone_ui::routes::Ways;
use keptone_ui::scope::Scope;
use keptone_ui::spectrum::Spectrum;
use keptone_ui::text::{Face, Hinting, Text};
use keptone_ui::theme::{Numbers, Theme};
use keptone_ui::thread::Next;
use keptone_ui::words::Language;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The least rectangle about some shapes.
fn about<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Rect {
    let mut every = shapes.into_iter().map(Shape::bounds);
    let first = every.next().unwrap();
    every.fold(first, |all, one| {
        Rect::new(
            all.left.min(one.left),
            all.top.min(one.top),
            all.right.max(one.right),
            all.bottom.max(one.bottom),
        )
    })
}

/// The canvas beside the inspector in the least window, without it, in the window as it opens and as high as it is beside
/// the operators' table, and without the inspector there.
const CANVASES: [[f64; 4]; 5] = [
    [0.0, 53.0, 540.0, 367.0],
    [0.0, 53.0, 880.0, 367.0],
    [0.0, 53.0, 860.0, 567.0],
    [0.0, 53.0, 860.0, 400.0],
    [0.0, 53.0, 1_200.0, 567.0],
];

/// The shapes of a graph within a place, with what its operators do.
fn graph(text: &mut Text, scene: Rect, scale: f64, place: [f64; 4], part: &Part) -> Vec<Shape> {
    laid_out(text, scene, scale, place, part).0
}

/// The same with where its nodes lie.
fn laid_out(text: &mut Text, scene: Rect, scale: f64, place: [f64; 4], part: &Part) -> (Vec<Shape>, Vec<[f64; 4]>) {
    let (shapes, laid) = laid(text, scene, scale, place, part);
    (shapes, laid.nodes)
}

/// The same with where everything of it lies.
fn laid(text: &mut Text, scene: Rect, scale: f64, place: [f64; 4], part: &Part) -> (Vec<Shape>, Laid) {
    let (mut kept, mut scene, theme) = (Kept::new(scene), Scene::new(scene), Theme::membrane());
    let mut paint = Paint {
        scene: &mut kept.scene,
        text,
        theme: &theme,
        grid: Grid(scale),
        language: Language::English,
        lives: &mut kept.lives,
    };
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let laid = canvas::draw(&mut paint, place, part, Some(&terms), Marks::default());
    // While nothing sounds.
    let sounds = Sounds {
        part,
        terms: Some(&terms),
        alive: None,
        voices: 0,
        scope: &Scope::new(2.0),
        spectrum: &Spectrum::default(),
    };
    let mut paint = Paint {
        scene: &mut scene,
        text,
        theme: &theme,
        grid: Grid(scale),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    kept.draw(&mut paint, &sounds);
    (scene.shapes().to_vec(), laid)
}

/// An initial part with another algorithm.
fn with(algorithm: Algorithm) -> Part {
    let mut part = Part::initial(true);
    part.patch.voice.algorithm = algorithm;
    part
}

#[test]
fn every_algorithm_lies_within_the_canvas() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let far = Rect::new(-10_000, -10_000, 20_000, 20_000);
    for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
        let others = [[100.0, 20.0, 300.0, 900.0], [0.0, 0.0, 3_000.0, 160.0]];
        for place in CANVASES.into_iter().chain(others) {
            for algorithm in (1..=32).map(|number| Algorithm::new(number).unwrap()) {
                let (shapes, nodes) = laid_out(&mut text, far, scale, place, &with(algorithm));
                let (drawn, room) = (about(&shapes), Grid(scale).rect(place));
                let number = algorithm.number();
                // Something stays free on every side, but for what a pixel's edge takes of it.
                let inner = Grid(scale).rect([place[0] + 11.0, place[1] + 11.0, place[2] - 22.0, place[3] - 22.0]);
                let mut outside = shapes
                    .iter()
                    .filter(|shape| shape.bounds().within(inner) != shape.bounds());
                assert_eq!(outside.next(), None, "{number} at {scale} in {place:?}: {inner:?}");
                // The nodes lie in its middle, or as near to that as what is beside them, up to its edge, lets them:
                // there is room for 21 characters of a feedback's, which has 18 at the least.
                assert_eq!(nodes.len(), 6);
                let left = nodes.iter().map(|node| node[0]).fold(f64::MAX, MinMax::at_most);
                let ends = nodes.iter().map(|node| node[0] + node[2]);
                let right = ends.fold(f64::MIN, MinMax::at_least);
                let apart = (left - place[0]) - (place[0] + place[2] - right);
                let free = [drawn.left - room.left, room.right - drawn.right];
                let toward = f64::from(free[usize::from(apart < 0.0)]) / scale;
                assert!(
                    apart.abs() < 1.0 || toward < 16.0 + 21.0,
                    "{number} in {place:?}: {apart}, {toward}"
                );
            }
        }
        // No room at all.
        let nothing = graph(
            &mut text,
            far,
            scale,
            [5.0, 5.0, 30.0, 30.0],
            &with(Algorithm::new(1).unwrap()),
        );
        assert_eq!(nothing, []);
    }
}

/// The outputs of a `SplitMix64` generator, below a number.
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((z ^ (z >> 31)) >> 33).unwrap() % count
    }

    /// A graph that a user may have drawn: each operator hears others at random, along edges by which loops may close.
    fn graph(&mut self) -> Graph {
        let pairs = (0..6).flat_map(|from| (0..6).map(move |to| (from, to)));
        let edges = pairs.filter_map(|(from, to)| {
            let kind = if from > to && self.below(4) > 0 {
                Kind::Modulation
            } else {
                Kind::Feedback
            };
            (self.below(4) == 0).then_some(Edge { from, to, kind })
        });
        let edges: Vec<Edge> = edges.collect();
        Graph::new(6, edges, (0..6).filter(|_| self.below(3) == 0)).unwrap()
    }
}

/// An initial part that plays a graph of its own.
fn with_graph(graph: &Graph, places: &[[f64; 2]]) -> Part {
    let mut part = Part::initial(true);
    assert!(part.patch.user_graph.draw(graph) && part.patch.user_graph.put(places));
    part.patch.play_user_graph();
    part
}

#[test]
fn whatever_a_user_has_drawn_lies_within_the_canvas() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let far = Rect::new(-10_000, -10_000, 20_000, 20_000);
    let mut random = Random(0x6772_6170_6873);
    for case in 0..200 {
        let graph = random.graph();
        // For all of them, for some of them, or for none.
        let count = [6, 0, 3, 0][case % 4];
        let place = |_| [random.below(9), random.below(4)].map(|n| f64::from(u32::try_from(n).unwrap()));
        let places: Vec<[f64; 2]> = (0..count).map(place).collect();
        let part = with_graph(&graph, &places);
        let place = CANVASES[case % CANVASES.len()];
        let (shapes, nodes) = laid_out(&mut text, far, 1.5, place, &part);
        let inner = Grid(1.5).rect([place[0] + 11.0, place[1] + 11.0, place[2] - 22.0, place[3] - 22.0]);
        let outside = shapes
            .iter()
            .find(|shape| shape.bounds().within(inner) != shape.bounds());
        assert_eq!(outside, None, "case {case}: {graph:?} at {places:?}");
        assert_eq!(nodes.len(), 6, "case {case}: {graph:?} at {places:?}");
        // No two of them lie upon one another.
        for (n, [x, y, wide, high]) in nodes.iter().enumerate() {
            let upon = |[a, b, ..]: &[f64; 4]| (a - x).abs() < *wide && (b - y).abs() < *high;
            assert!(!nodes[n + 1..].iter().any(upon), "case {case}: {nodes:?}");
        }
    }
}

/// The rows lie as far apart as the lanes between them need, the output as far below the lowest one, and what is said of a
/// graph's one feedback upon no operator and no line.
#[test]
fn lines_and_words_have_room_of_their_own() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let far = Rect::new(-10_000, -10_000, 20_000, 20_000);
    let mut random = Random(0x726f_6f6d);
    let (mut wider, mut lower, mut said) = (0, 0, 0);
    for case in 0..600 {
        let graph = random.graph();
        // Every other one has one feedback alone, of whichever operator's output to itself.
        let own = random.below(6);
        let forth = graph
            .edges()
            .iter()
            .copied()
            .filter(|edge| edge.kind == Kind::Modulation);
        let back = Edge {
            from: own,
            to: own,
            kind: Kind::Feedback,
        };
        let graph = if case % 2 == 0 {
            let edges: Vec<Edge> = forth.chain([back]).collect();
            Graph::new(6, edges, graph.carriers().to_vec()).unwrap()
        } else {
            graph
        };
        let (_, laid) = laid(
            &mut text,
            far,
            1.5,
            CANVASES[case % CANVASES.len()],
            &with_graph(&graph, &[]),
        );
        let zoom = laid.nodes[0][2] / 112.0;
        let left = laid.nodes.iter().map(|node| node[0]).fold(f64::MAX, MinMax::at_most);
        let lefts: Vec<f64> = laid
            .nodes
            .iter()
            .map(|node| ((node[0] - left) / zoom).round())
            .collect();
        let mut tops: Vec<f64> = laid.nodes.iter().map(|node| node[1]).collect();
        tops.sort_by(|a, b| b.total_cmp(a));
        tops.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        let row = |node: &[f64; 4]| tops.iter().position(|top| (top - node[1]).abs() < 1.0).unwrap();
        let rows: Vec<usize> = laid.nodes.iter().map(row).collect();
        let rooms = Ways::new(&graph, &lefts, &rows, None).rooms();
        let label = format!("case {case}: {graph:?}");
        for (n, pair) in tops.windows(2).enumerate() {
            let between = (pair[0] - pair[1]) / zoom - 60.0;
            assert!(between >= rooms[n + 1] - 1e-6, "{label}: {between} {rooms:?}");
            wider += usize::from(rooms[n + 1] > 44.0);
        }
        let below = (laid.output.unwrap()[1] + 2.0 * zoom - tops[0]) / zoom - 60.0;
        assert!(below >= rooms[0] - 1e-6, "{label}: {below} {rooms:?}");
        lower += usize::from(rooms[0] > 30.0);
        let Some([x, y, wide, high]) = laid.words else { continue };
        said += 1;
        let meets = |[left, top, right, bottom]: [f64; 4]| left < x + wide && x < right && top < y + high && y < bottom;
        let nodes = laid.nodes.iter().map(|[x, y, wide, high]| [*x, *y, x + wide, y + high]);
        let lines = laid.lines.iter().flat_map(|line| line.way.windows(2));
        let lines = lines.map(|pair| {
            let side = |n: usize| [pair[0][n].at_most(pair[1][n]), pair[0][n].at_least(pair[1][n])];
            let ([left, right], [top, bottom]) = (side(0), side(1));
            [left, top, right, bottom]
        });
        assert!(!nodes.chain(lines).any(meets), "{label}: {:?}", laid.words);
    }
    assert!(wider > 20 && lower > 5 && said > 200, "{wider} {lower} {said}");
}

#[test]
fn every_part_of_a_graph_that_has_loops_has_its_line() {
    // OP1 and OP3 hear themselves, and OP4, OP5 and OP6 one another; OP2 is on no loop.
    let modulation = |(from, to)| Edge {
        from,
        to,
        kind: Kind::Modulation,
    };
    let feedback = |(from, to)| Edge {
        from,
        to,
        kind: Kind::Feedback,
    };
    let edges = [(1, 0), (4, 3), (5, 4)].map(modulation);
    let backs = [(0, 0), (2, 2), (3, 5), (3, 4)].map(feedback);
    let graph = Graph::new(6, [&edges[..], &backs].concat(), [0, 2, 3]).unwrap();
    let mut part = with_graph(&graph, &[]);
    part.patch.voice.feedback = Value::new(3.0).unwrap();
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let said = |part: &Part, language| {
        let mut every = canvas::loops_words((part, &terms), None, (Numbers::Compact, language));
        // Of parts that do not hear one another neither comes before the other.
        every[1..].sort();
        every
    };
    // With OP1 alone at 2 turns and κ at 2⁻⁵: B = 2π · 2/32.
    assert_eq!(
        said(&part, Language::English),
        [
            "Feedback 3",
            "1: \u{3b2} 0.393, full level \u{3b2} 0.393",
            "3: \u{3b2} 0.000, full level \u{3b2} 0.393",
            // From OP4 back by way of OP5 alone and of OP6 as well: 4π(4π)²(1 + 1/4π)/32.
            "4, 5, 6: \u{3b2} 0.000, full level \u{3b2} 66.947",
        ]
    );
    // The feedback itself comes to the largest of them.
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let largest = Quantity::FullLoop.of(&part, &terms);
    assert!((largest - 66.947).abs() < 5.1e-4, "{largest}");
    // An edge that carries more brings it beyond 1, and by several outputs to where no number tells it.
    assert!(part.patch.factors.set((0, 0), -5.0));
    let edges = [&edges[..], &backs, &[feedback((4, 4))]].concat();
    assert!(part.patch.user_graph.draw(&Graph::new(6, edges, [0, 2, 3]).unwrap()));
    let every = said(&part, Language::Japanese);
    assert_eq!(every[0], "\u{30d5}\u{30a3}\u{30fc}\u{30c9}\u{30d0}\u{30c3}\u{30af} 3");
    assert!(
        every[1].contains("\u{3b2} 1.963") && every[3].ends_with("\u{3b2} \u{2265} 1"),
        "{every:?}"
    );
}

/// What the canvas and the inspector say of a graph of the user's own, in the window as it opens, where it has all of its
/// size.
#[test]
fn a_graph_of_the_user_s_own_says_what_it_is() {
    let edge = |from, to, kind| Edge { from, to, kind };
    // OP2 and OP3 modulate OP1, which is heard, OP5 and OP6 hear themselves, and nobody hears OP4.
    let edges = [(1, 0), (2, 0), (4, 1), (5, 2)].map(|(from, to)| edge(from, to, Kind::Modulation));
    let backs = [(4, 4), (5, 5)].map(|(from, to)| edge(from, to, Kind::Feedback));
    let graph = Graph::new(6, [&edges[..], &backs].concat(), [0]).unwrap();
    let put = [[0.5, 0.0], [0.0, 1.0], [1.0, 1.0], [2.0, 0.0], [0.0, 2.0], [1.0, 2.0]];
    for places in [&[][..], &put] {
        let mut state = State::new();
        assert!(state.set_patch(0, with_graph(&graph, places).patch));
        let plugin = Plugin::new();
        plugin.load(state::write(&state).as_bytes()).unwrap();
        let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
        drawn.show(0);
        let nodes: Vec<[f64; 4]> = (0..6)
            .map(|operator| {
                let of = |own: &(Target, [f64; 4])| own.0 == Target::Operator(operator) && own.1[3] > 30.0;
                drawn.editor.places().every().find(of).unwrap().1
            })
            .collect();
        let [left, top, wide, high] = nodes[0];
        assert!(
            (wide - 112.0).abs() < 1e-9 && (high - 60.0).abs() < 1e-9,
            "{wide} {high}"
        );
        if !places.is_empty() {
            // Where the user has put them, by the pitch that there is from one column to the next, and from one row.
            let pitch = [nodes[2][0] - nodes[1][0], nodes[0][1] - nodes[1][1]];
            for (node, [column, row]) in nodes.iter().zip(put) {
                let expected = [(column - 0.5).mul_add(pitch[0], left), row.mul_add(-pitch[1], top)];
                assert!(
                    (node[0] - expected[0]).abs() < 1e-6 && (node[1] - expected[1]).abs() < 1e-6,
                    "{nodes:?}"
                );
            }
        }
        // The output lies below the one that is heard, and goes no further than 40 px beyond it.
        let bar = [left - 40.0, top + high + 30.0 - 2.0, wide + 80.0, 4.0];
        assert!(drawn.has(|paint| paint.level(bar, paint.theme.bus)), "{bar:?}");
        // Two feedbacks are told of at the lower left corner, and none of them above its own operator.
        assert!(drawn.has(|paint| {
            let label = Style {
                colour: paint.theme.accent,
                ..paint.label()
            };
            paint.cut(label, [12.0, 452.0 - 3.0 * 16.0, 836.0], "FEEDBACK 0");
        }));
        let unheard = |paint: &mut Paint<'_>, operator: usize| {
            let [left, top, ..] = nodes[operator];
            paint.cut(
                paint.beside(Face::Mono, 11.0),
                [left + 38.0, top + 41.0, 70.0],
                "Not heard",
            );
        };
        // Its number is in the colour of what is beside the point, and the others' in their own.
        let number = |paint: &mut Paint<'_>, operator: usize, is_heard: bool| {
            let [left, top, ..] = nodes[operator];
            let style = Style {
                colour: if is_heard {
                    paint.theme.operators[operator]
                } else {
                    paint.theme.text_secondary
                },
                ..paint.style(Face::SansBold, 26.0)
            };
            paint.words(style, [left + 11.0, top + 39.0], &(operator + 1).to_string());
        };
        for operator in 0..6 {
            let is_heard = operator != 3;
            assert_eq!(drawn.has(|paint| unheard(paint, operator)), !is_heard, "{operator}");
            assert!(drawn.has(|paint| number(paint, operator, is_heard)), "{operator}");
        }
        // The inspector's head has the name of what is selected, and behind it what that is there for.
        let says = |paint: &mut Paint<'_>, [name, role]: [&str; 2], aside: f64| {
            let title = paint.style(Face::SansBold, 14.0);
            let from = 874.0 + aside + paint.width(title, name) + 10.0;
            paint.cut(paint.label(), [from, 80.0, 200.0], role);
        };
        assert!(drawn.has(|paint| says(paint, ["Patch", "YOUR OWN GRAPH"], 0.0)));
        drawn.click([nodes[3][0] + 30.0, nodes[3][1] + 30.0]);
        drawn.go([1.0, 1.0]);
        assert!(drawn.has(|paint| says(paint, ["Operator 4", "NOT HEARD"], 20.0)));
    }
}

#[test]
fn a_graph_has_its_size_wherever_there_is_room_for_it() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let far = Rect::new(-10_000, -10_000, 20_000, 20_000);
    for (place, least) in CANVASES.into_iter().zip([0.6, 0.85, 1.0, 0.95, 1.0]) {
        for algorithm in (1..=32).map(|number| Algorithm::new(number).unwrap()) {
            let (_, nodes) = laid_out(&mut text, far, 1.5, place, &with(algorithm));
            let zoom = nodes[0][2] / 112.0;
            let number = algorithm.number();
            assert!((least..=1.0).contains(&zoom), "{number} in {place:?}: {zoom}");
            // From one column, or row, to the next before the graph becomes smaller.
            let apart = |side: usize| {
                let first = nodes.iter().map(|node| node[side]).fold(f64::MAX, MinMax::at_most);
                let every = nodes.iter().map(|node| (node[side] - first) / zoom);
                every.filter(|apart| *apart > 1.0).fold(f64::MAX, MinMax::at_most)
            };
            let [across, down] = [apart(0), apart(1)];
            assert!(across > 131.9 && down > 91.9, "{number} in {place:?}: {across}, {down}");
            // The last one has no second row, and all have all the room in the largest canvas.
            let is_near = |apart: f64, most: f64| (apart - most).abs() < 0.1;
            let is_wide = is_near(across, 160.0) && (number == 32 || is_near(down, 104.0));
            assert!(is_wide || place[2] < 1_000.0, "{number}: {across}, {down}");
        }
    }
}

#[test]
fn what_an_operator_does_is_read_in_its_node() {
    let far = Rect::new(-10_000, -10_000, 20_000, 20_000);
    let (scale, grid) = (1.5, Grid(1.5));
    for (place, algorithm) in CANVASES
        .into_iter()
        .flat_map(|place| (1..=32).map(move |number| (place, Algorithm::new(number).unwrap())))
    {
        let mut part = with(algorithm);
        for (n, operator) in part.patch.voice.operators.iter_mut().enumerate() {
            operator.output_level = Value::new(74.0).unwrap();
            // `×17.78` in every other one.
            if n % 2 == 1 {
                (operator.coarse, operator.fine) = (Value::new(14.0).unwrap(), Value::new(27.0).unwrap());
            }
        }
        let mut text = Text::new(Hinting::None, Stripes::None);
        let (shapes, nodes) = laid_out(&mut text, far, scale, place, &part);
        // However small the graph is, what is to be read is as large as it is in one of its whole size.
        assert!(text.smallest().is_some_and(|size| size >= 16.5));
        for node in nodes {
            let (all, zoom) = (grid.rect(node), node[2] / 112.0);
            let beside = grid.edge(38.0f64.mul_add(zoom, node[0]));
            // What begins within it beside its number and is as large as a letter.
            let is_letter = |bounds: &Rect| {
                let [wide, high] = [bounds.right - bounds.left, bounds.bottom - bounds.top];
                (beside..all.right).contains(&bounds.left)
                    && (all.top + 1..all.bottom).contains(&bounds.top)
                    && (4..16).contains(&wide)
                    && (6..16).contains(&high)
            };
            let letters: Vec<Rect> = shapes.iter().map(Shape::bounds).filter(is_letter).collect();
            let says = format!("{} in {place:?} at {zoom}: {letters:?}", algorithm.number());
            assert!(letters.iter().all(|letter| letter.within(all) == *letter), "{says}");
            // In two lines where each has 13 pixels, and in one alone where they have not.
            let mut ends: Vec<i32> = letters.iter().map(|letter| letter.bottom).collect();
            ends.sort_unstable();
            let lines: Vec<&[i32]> = ends.chunk_by(|one, next| next - one <= 5).collect();
            assert_eq!(lines.len(), if 18.0 * zoom >= 13.0 { 2 } else { 1 }, "{says}");
            assert!(lines.iter().all(|line| line.len() >= 3), "{says}");
        }
    }
}

#[test]
fn what_a_feedback_comes_to_lies_clear_of_everything() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let far = Rect::new(-10_000, -10_000, 20_000, 20_000);
    for (scale, place) in [1.0, 1.5, 1.0, 1.25, 1.5].into_iter().zip(CANVASES) {
        for algorithm in (1..=32).map(|number| Algorithm::new(number).unwrap()) {
            let mut drawn = |feedback: f64| {
                let mut part = with(algorithm);
                let voice = &mut part.patch.voice;
                voice.feedback = Value::new(feedback).unwrap();
                for operator in &mut voice.operators {
                    operator.output_level = Value::new(99.0).unwrap();
                }
                graph(&mut text, far, scale, place, &part)
            };
            // The letters that are others with another feedback, and all the rest.
            let (own, other) = (drawn(5.0), drawn(6.0));
            let (rest, words): (Vec<Shape>, Vec<Shape>) = own.iter().partition(|shape| other.contains(shape));
            assert!(words.len() >= 5, "{}: {}", algorithm.number(), words.len());
            for (word, shape) in words
                .iter()
                .flat_map(|word| rest.iter().map(move |shape| (word, shape)))
            {
                let both = word.bounds().within(shape.bounds());
                let is_clear = both.left >= both.right || both.top >= both.bottom;
                assert!(is_clear, "{} at {scale}: {word:?} on {shape:?}", algorithm.number());
            }
        }
    }
}

#[test]
fn what_a_feedback_comes_to_stands_above_where_there_is_room() {
    let far = Rect::new(-10_000, -10_000, 20_000, 20_000);
    let mut text = Text::new(Hinting::None, Stripes::None);
    // OP6 lies above all others in the first algorithm, and a loop goes round its right side.
    let mut words = |place: [f64; 4]| {
        let mut drawn = |feedback: f64| {
            let mut part = with(Algorithm::new(1).unwrap());
            part.patch.voice.feedback = Value::new(feedback).unwrap();
            laid_out(&mut text, far, 1.0, place, &part)
        };
        let ((own, nodes), (other, _)) = (drawn(5.0), drawn(6.0));
        let changed: Vec<Shape> = own.into_iter().filter(|shape| !other.contains(shape)).collect();
        let node = Grid(1.0).rect(nodes[5]);
        (about(&changed), node)
    };
    let (own, node) = words(CANVASES[4]);
    assert!(
        own.bottom < node.top && own.left < node.right && own.right > node.left,
        "{own:?}, {node:?}"
    );
    // Beside it where the graph would have to become smaller for them.
    let (own, node) = words(CANVASES[3]);
    assert!(own.left > node.right && own.bottom > node.top, "{own:?}, {node:?}");
}

#[test]
fn a_node_says_what_its_own_operator_does() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let place = [0.0, 53.0, 1_200.0, 567.0];
    let mut nodes = Vec::new();
    for own in 0..6 {
        let mut drawn = |coarse: f64| {
            let mut part = with(Algorithm::new(32).unwrap());
            part.patch.voice.operators[own].coarse = Value::new(coarse).unwrap();
            graph(&mut text, Rect::new(0, 0, 1_200, 760), 1.0, place, &part)
        };
        let (one, other) = (drawn(1.0), drawn(3.0));
        let changed: Vec<Shape> = one.into_iter().filter(|shape| !other.contains(shape)).collect();
        nodes.push(about(&changed));
    }
    // In a node each, one beside the other.
    for (own, node) in nodes.iter().enumerate() {
        assert!(
            node.right - node.left < 60 && node.bottom - node.top < 20,
            "{own}: {node:?}"
        );
        assert!(own == 0 || nodes[own - 1].right + 50 < node.left, "{own}: {nodes:?}");
    }
}

#[test]
fn the_view_follows_the_patch() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let (first, next) = drawn.show(0);
    assert_eq!(next, Next::Change);
    let mut before = first;
    for state in [
        state_of("INIT VOICE", 2),
        state_of("今の音色", 2),
        state_of("今の音色", 32),
    ] {
        plugin.load(state.as_bytes()).unwrap();
        let (now, next) = drawn.show(10);
        assert_eq!(next, Next::Change);
        assert_ne!(now, before);
        assert_eq!(drawn.show(20).0, now);
        before = now;
    }
}

/// The letters that lie whole within a part of the window, the first on the left: neither the ground nor the line about
/// a field, of which one is wider than any letter and the other thinner.
fn letters(shapes: &[Shape], part: Rect) -> Vec<Rect> {
    let mut letters: Vec<Rect> = shapes
        .iter()
        .map(Shape::bounds)
        .filter(|bounds| (3..20).contains(&(bounds.right - bounds.left)) && bounds.within(part) == *bounds)
        .collect();
    letters.sort_unstable_by_key(|letter| letter.left);
    letters
}

#[test]
fn the_header_says_what_there_is() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let mut show = |name: &str, algorithm: u8| {
        plugin.load(state_of(name, algorithm).as_bytes()).unwrap();
        drawn.show(0).0
    };
    // A name that is longer than its field ends within it by three dots, and one that is not is whole.
    let field = Rect::new(221, 10, 439, 41);
    let long = letters(&show(&"長い音色の名前 ".repeat(9), 32), field);
    let last = long.last().unwrap();
    assert!(
        (400..=425).contains(&last.right) && last.bottom - last.top <= 3,
        "{last:?}"
    );
    let short = letters(&show("OK", 32), field);
    let last = short.last().unwrap();
    assert!(short.len() == 2 && (240..=255).contains(&last.right), "{short:?}");
    assert!(last.bottom - last.top >= 8, "{last:?}");
    // The algorithm's number, a letter for each digit, and what draws, a letter for each of its words' own.
    let number = |shapes: &[Shape]| letters(shapes, Rect::new(545, 10, 604, 41));
    assert_eq!([2, 12, 32].map(|n| number(&show("OK", n)).len()), [1, 2, 2]);
    assert_ne!(number(&show("OK", 21)), number(&show("OK", 14)));
    let by = letters(&show("OK", 1), Rect::new(680, 10, 1_190, 41));
    assert!(by.len() >= 30, "{}", by.len());
}

#[test]
fn one_part_alone_has_no_number() {
    let plugin = Plugin::new();
    // What lies between the product's name and the patch's, of one part and of two.
    let between = |count: u64| {
        let mut state = State::new();
        let number = settings::number_of("part.count").unwrap();
        assert!(state.set_setting(number, settings::Value::Integer(count)));
        plugin.load(state::write(&state).as_bytes()).unwrap();
        let shapes = Drawn::new(&plugin, SIZE, 1.0).show(0).0;
        let place = Rect::new(150, 9, 163, 42);
        let own = shapes.iter().map(Shape::bounds);
        own.filter(|bounds| !bounds.within(place).is_empty() && bounds.right < 500)
            .count()
    };
    assert_eq!(between(1), 0);
    assert!(between(2) > 0);
}

#[test]
fn the_header_has_a_number_for_each_part() {
    let shown = |is_on: bool| {
        let plugin = Plugin::new();
        let mut state = State::new();
        for part in state.parts_mut() {
            part.on = is_on;
        }
        plugin.load(state::write(&state).as_bytes()).unwrap();
        let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
        let shapes = drawn.show(0).0;
        [154, 182].map(|left| {
            let place = Rect::new(left, 9, left + 28, 42);
            let within = |shape: &&Shape| shape.bounds().within(place) == shape.bounds();
            shapes.iter().filter(within).copied().collect::<Vec<Shape>>()
        })
    };
    let ([first, second], [_, off]) = (shown(true), shown(false));
    assert!(!first.is_empty() && !second.is_empty());
    // One that is off has a stroke through its number: a level line of the least height.
    let stroke = |shapes: &[Shape]| {
        let strokes = shapes.iter().map(Shape::bounds);
        strokes
            .filter(|bounds| bounds.bottom - bounds.top == 1 && bounds.top == 25)
            .count()
    };
    assert_eq!([&second, &off].map(|shapes| stroke(shapes)), [0, 1]);
}

#[test]
fn the_header_takes_the_algorithm_on() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.5);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    drawn.show(0);
    let there = || plugin.value(algorithm).unwrap();
    let place = |[x, y]: [f64; 2]| [1.5 * x, 1.5 * y];
    let (field, before, next) = (place([500.0, 25.0]), place([624.0, 25.0]), place([652.0, 25.0]));
    let pointer = |drawn: &mut Drawn, pointer: Pointer| drawn.event(Event::Pointer(pointer));
    let none = Modifiers::default();
    let click = |drawn: &mut Drawn, at: [f64; 2]| {
        assert!(pointer(drawn, Pointer::Pressed(Button::Primary, at, none)));
        assert!(pointer(drawn, Pointer::Released(Button::Primary, at)));
        drawn.show(0);
    };
    // The one before the first is none.
    for (at, number) in [(next, 2.0), (next, 3.0), (before, 2.0), (before, 1.0), (before, 1.0)] {
        click(&mut drawn, at);
        assert_eq!(there(), number);
    }
    // The host is told of each that there is, as one movement, on the main thread.
    let told = plugin.attend().unwrap().edits;
    let movement = [
        Edit::Begin(algorithm),
        Edit::Value(algorithm, 1.0),
        Edit::End(algorithm),
    ];
    assert_eq!(told, movement);
    click(&mut drawn, before);
    assert_eq!(plugin.attend().unwrap().edits, []);
    // What the pointer is over is seen, and what it has pressed, and nothing else than before is drawn once it has left.
    pointer(&mut drawn, Pointer::Left);
    let first = Drawn::new(&plugin, SIZE, 1.5).show(0).0;
    assert_eq!(drawn.show(0).0, first);
    assert!(pointer(&mut drawn, Pointer::Moved(next, none)));
    let over = drawn.show(0).0;
    assert!(pointer(&mut drawn, Pointer::Pressed(Button::Primary, next, none)));
    let pressed = drawn.show(0).0;
    assert!(over != first && pressed != over && pressed != first);
    // It has gone on as soon as it was pressed, wherever it is let go.
    assert_eq!(there(), 2.0);
    pointer(&mut drawn, Pointer::Released(Button::Primary, [10.0, 900.0]));
    click(&mut drawn, before);
    assert_eq!(there(), 1.0);
    // A wheel takes it on by whole notches, as many as make one, over the field and the buttons alike.
    let turn = |drawn: &mut Drawn, up: f64, at: [f64; 2]| {
        pointer(drawn, Pointer::Scrolled([0.0, -up], at, none));
        drawn.show(0);
    };
    for (up, at, number) in [
        (1.0, field, 2.0),
        (0.5, field, 2.0),
        (0.75, next, 3.0),
        (0.75, before, 4.0),
        (-0.5, field, 4.0),
        (-0.5, field, 3.0),
        // The last one is the graph that the user has drawn.
        (40.0, field, 33.0),
        (-1.0, place([20.0, 300.0]), 33.0),
    ] {
        turn(&mut drawn, up, at);
        assert_eq!(there(), number, "{up}");
    }
    let last = drawn.show(0).0;
    click(&mut drawn, next);
    assert_eq!(there(), 33.0);
    assert_ne!(last, first);
    for (at, number) in [(before, 32.0), (next, 33.0)] {
        click(&mut drawn, at);
        assert_eq!(there(), number);
    }
}

/// An editor over whose algorithm the pointer has been pressed, at one pixel for each logical one, and that parameter.
fn holding(plugin: &Plugin) -> (Drawn, Parameter) {
    let mut drawn = Drawn::new(plugin, SIZE, 1.0);
    drawn.show(0);
    let pressed = Pointer::Pressed(Button::Primary, HELD, Modifiers::default());
    drawn.event(Event::Pointer(pressed));
    let algorithm = PartParameter::of_name("voice.algorithm").unwrap();
    (drawn, Parameter::Part(0, algorithm))
}

/// Where that is.
const HELD: [f64; 2] = [500.0, 25.0];

/// Moves the pointer on by so many steps of the algorithm from where it began to move what it holds, 3 pixels above that.
fn pull(drawn: &mut Drawn, steps: f64) {
    let [x, y] = HELD;
    let to = (200.0f64 / 32.0).mul_add(-steps, y - 3.0);
    let moved = Pointer::Moved([x, to], Modifiers::default());
    drawn.event(Event::Pointer(moved));
}

#[test]
fn a_value_goes_with_the_pointer_in_one_movement() {
    let plugin = Plugin::new();
    let (mut drawn, algorithm) = holding(&plugin);
    let there = || plugin.value(algorithm).unwrap();
    let told = || plugin.attend().unwrap().edits;
    // Nothing has moved yet.
    assert_eq!(told(), []);
    pull(&mut drawn, 0.0);
    assert_eq!((told(), there()), (Vec::new(), 1.0));
    let mut last = drawn.show(1).0;
    for (steps, number) in [(1.0, 2.0), (7.2, 8.0), (3.0, 4.0)] {
        pull(&mut drawn, steps);
        assert_eq!(there(), number);
        // Its beginning comes with the first.
        let begun = [Edit::Begin(algorithm), Edit::Value(algorithm, number)];
        assert_eq!(told(), begun[usize::from(number > 2.0)..]);
        let shapes = drawn.show(1).0;
        assert_ne!(shapes, last);
        last = shapes;
    }
    let released = Event::Pointer(Pointer::Released(Button::Primary, HELD));
    drawn.event(released);
    assert_eq!((told(), there()), (vec![Edit::End(algorithm)], 4.0));
    // Another click is none of it, but with Control held brings back what it is from the start.
    let keys = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    for (keys, number) in [(Modifiers::default(), 4.0), (keys, 1.0), (keys, 1.0)] {
        drawn.event(Event::Pointer(Pointer::Pressed(Button::Primary, HELD, keys)));
        drawn.event(released);
        assert_eq!(there(), number);
    }
    let movement = [
        Edit::Begin(algorithm),
        Edit::Value(algorithm, 1.0),
        Edit::End(algorithm),
    ];
    assert_eq!(told(), movement);
}

#[test]
fn a_press_ends_what_nobody_has_let_go() {
    let plugin = Plugin::new();
    let (mut drawn, algorithm) = holding(&plugin);
    pull(&mut drawn, 5.0);
    let told = || plugin.attend().unwrap().edits;
    let mut press = |button| {
        told();
        let elsewhere = Pointer::Pressed(button, [5.0, 700.0], Modifiers::default());
        drawn.event(Event::Pointer(elsewhere));
        let first = told();
        pull(&mut drawn, 9.0);
        (first, told())
    };
    // It goes on while another button is pressed, but not past a press of its own whose end the system has kept to itself.
    let nothing = Vec::new;
    assert_eq!(
        press(Button::Secondary),
        (nothing(), vec![Edit::Value(algorithm, 10.0)])
    );
    assert_eq!(press(Button::Primary), (vec![Edit::End(algorithm)], nothing()));
    assert_eq!(press(Button::Primary), (nothing(), nothing()));
}

#[test]
fn a_wheel_does_nothing_to_what_is_held() {
    let plugin = Plugin::new();
    let (mut drawn, algorithm) = holding(&plugin);
    let told = || plugin.attend().unwrap().edits;
    let turn = |drawn: &mut Drawn| {
        let up = Pointer::Scrolled([0.0, -2.0], HELD, Modifiers::default());
        drawn.event(Event::Pointer(up));
    };
    let [begun, ended] = [Edit::Begin(algorithm), Edit::End(algorithm)];
    let to = |number| Edit::Value(algorithm, number);
    // It is not held before it goes along, by which the wheel's movement is over.
    turn(&mut drawn);
    assert_eq!(told(), [begun, to(3.0)]);
    drawn.rest();
    assert_eq!(told(), [ended]);
    pull(&mut drawn, 5.0);
    assert_eq!(told(), [begun, to(8.0)]);
    turn(&mut drawn);
    drawn.rest();
    assert_eq!(told(), []);
    pull(&mut drawn, 6.0);
    assert_eq!(told(), [to(9.0)]);
    drawn.event(Event::Pointer(Pointer::Released(Button::Primary, HELD)));
    assert_eq!(told(), [ended]);
    turn(&mut drawn);
    assert_eq!(told(), [begun, to(11.0)]);
}

#[test]
fn an_editor_that_goes_lets_go_of_what_it_holds() {
    let plugin = Plugin::new();
    let (mut drawn, algorithm) = holding(&plugin);
    pull(&mut drawn, 5.0);
    let begun = [Edit::Begin(algorithm), Edit::Value(algorithm, 6.0)];
    assert_eq!(plugin.attend().unwrap().edits, begun);
    drop(drawn);
    assert_eq!(plugin.attend().unwrap().edits, [Edit::End(algorithm)]);
    // Nothing is told where nothing is held.
    drop(Drawn::new(&plugin, SIZE, 1.0));
    assert_eq!(plugin.attend().unwrap().edits, []);
}

#[test]
fn whoever_takes_what_a_user_does_is_called_each_time() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let count = Arc::new(AtomicU32::new(0));
    let mut view = plugin.view().unwrap();
    let counts = Arc::clone(&count);
    view.call_by(move || {
        counts.fetch_add(1, Ordering::Relaxed);
    });
    drawn.editor = Overview::new(view);
    drawn.show(0);
    let (pressed, released) = (
        Pointer::Pressed(Button::Primary, HELD, Modifiers::default()),
        Pointer::Released(Button::Primary, HELD),
    );
    let mut hear = |pointer: Pointer| {
        drawn.event(Event::Pointer(pointer));
        count.swap(0, Ordering::Relaxed)
    };
    // A press does nothing yet, and then each motion, the end, and a wheel's notch.
    assert_eq!(hear(pressed), 0);
    let [x, y] = HELD;
    for down in [40.0, 80.0] {
        assert_eq!(hear(Pointer::Moved([x, y - down], Modifiers::default())), 1);
    }
    assert_eq!(hear(released), 1);
    assert_eq!(hear(released), 0);
    let turned = Pointer::Scrolled([0.0, -1.0], HELD, Modifiers::default());
    assert_eq!(hear(turned), 1);
    // Whatever comes next ends that.
    assert_eq!(
        [hear(pressed), hear(Pointer::Moved([x, y - 40.0], Modifiers::default()))],
        [1, 1]
    );
    assert_eq!(hear(released), 1);
    // A button that is pressed at once, and as it is let go; and one that goes nowhere never.
    let press = |at: [f64; 2]| Pointer::Pressed(Button::Primary, at, Modifiers::default());
    let release = |at: [f64; 2]| Pointer::Released(Button::Primary, at);
    let (before, next) = ([624.0, 25.0], [652.0, 25.0]);
    assert_eq!([hear(press(next)), hear(release(next))], [1, 1]);
    for _ in 0..32 {
        hear(press(next));
        hear(release(next));
    }
    assert_eq!([hear(press(next)), hear(release(next))], [0, 0]);
    assert_eq!([hear(press(before)), hear(release(before))], [1, 1]);
}

#[test]
fn another_patch_is_not_what_the_pointer_holds() {
    let mut voice = Patch::init().voice;
    voice.algorithm = Algorithm::new(20).unwrap();
    for is_state in [true, false] {
        let plugin = Plugin::new();
        plugin.activate(48_000.0).unwrap();
        let (mut drawn, algorithm) = holding(&plugin);
        pull(&mut drawn, 5.0);
        plugin.attend().unwrap();
        drawn::bring(&plugin, &voice, is_state);
        drawn.show(1);
        pull(&mut drawn, 9.0);
        assert_eq!(plugin.value(algorithm).unwrap(), 20.0, "{is_state}");
        let released = Event::Pointer(Pointer::Released(Button::Primary, HELD));
        drawn.event(released);
        plugin.attend().unwrap();
        // From then on it is.
        let pressed = Pointer::Pressed(Button::Primary, HELD, Modifiers::default());
        drawn.event(Event::Pointer(pressed));
        pull(&mut drawn, 1.0);
        assert_eq!(plugin.value(algorithm).unwrap(), 21.0);
    }
}

/// A wheel that turns while another patch comes goes on with that one's value at the next notch.
#[test]
fn a_wheel_goes_on_with_another_patch() {
    let mut voice = Patch::init().voice;
    voice.algorithm = Algorithm::new(20).unwrap();
    for is_state in [true, false] {
        let plugin = Plugin::new();
        plugin.activate(48_000.0).unwrap();
        let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
        drawn.show(0);
        let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
        drawn.turn(HELD, 1.0);
        assert_eq!(plugin.value(algorithm), Some(2.0));
        drawn::bring(&plugin, &voice, is_state);
        drawn.show(1);
        drawn.turn(HELD, 1.0);
        assert_eq!(plugin.value(algorithm), Some(21.0), "{is_state}");
        // And that alone is a step of this one's.
        drawn.rest();
        assert_eq!(plugin.view().unwrap().steps(), [1, 0]);
    }
}

/// The text of a state whose first operator has a frequency of its own and all of its detune, by a law.
fn detuned(law: u8) -> String {
    let mut state = State::new();
    let mut patch = Patch::init();
    let own = &mut patch.voice.operators[0];
    (own.mode, own.coarse) = (Mode::Fixed, Value::new(3.0).unwrap());
    own.detune = Value::new(14.0).unwrap();
    assert!(state.set_patch(0, patch));
    let number = settings::number_of("osc.fixed_detune").unwrap();
    assert!(state.set_setting(number, settings::Value::Choice(law)));
    state::write(&state)
}

#[test]
fn the_numbers_go_by_the_settings() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    // 1003.9 Hz by the first law, and 1000 by the last, of none.
    let frames = [0, 2, 0].map(|law| {
        plugin.load(detuned(law).as_bytes()).unwrap();
        drawn.show(0).0
    });
    assert!(frames[0] == frames[2] && frames[0] != frames[1]);
}

#[test]
fn a_button_that_goes_nowhere_looks_so() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    // What lies on the button that goes back and on the one that goes on, by the algorithm.
    let mut on = |number: u8| {
        plugin.load(state_of("INIT VOICE", number).as_bytes()).unwrap();
        let shapes = drawn.show(0).0;
        [612, 640].map(|left| {
            let button = Rect::new(left, 9, left + 24, 42);
            let within = |shape: &&Shape| shape.bounds().within(button) == shape.bounds();
            shapes.iter().filter(within).copied().collect::<Vec<Shape>>()
        })
    };
    // And beyond the last of them by the graph that the user has drawn.
    let [first, second, third, last] = [1, 2, 3, 33].map(&mut on);
    assert_eq!(second, third);
    assert!(first[0] != second[0] && first[1] == second[1]);
    assert!(last[0] == second[0] && last[1] != second[1]);
}

#[test]
fn a_frame_in_which_the_pointer_finds_something_is_drawn_again() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let still = drawn.show(0);
    assert_eq!(still.1, Next::Change);
    // The pointer is there before the first frame of another editor says what is.
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.event(Event::Pointer(Pointer::Moved([652.0, 25.0], Modifiers::default())));
    let first = drawn.show(0);
    assert_eq!((first.1, &first.0), (Next::Frame, &still.0));
    let second = drawn.show(8);
    assert!(second.1 == Next::Change && second.0 != still.0);
}

#[test]
fn the_graph_lies_between_the_header_and_the_scope() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, LEAST, 1.0);
    let shapes = drawn.show(0).0;
    let (clip, place) = (Rect::new(0, 53, 540, 420), [0.0, 53.0, 540.0, 367.0]);
    let graph = graph(&mut drawn.text, clip, 1.0, place, &with(Algorithm::new(1).unwrap()));
    assert!(shapes.windows(graph.len()).any(|shapes| shapes == graph));
}

#[test]
fn the_scope_moves_while_something_sounds() {
    let plugin = Plugin::new();
    plugin.activate(48_000.0).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let key = Key::new(57).unwrap();
    let on = Message::NoteOn {
        channel: 0,
        key,
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    };
    let block = |message: Option<Message<'_>>| {
        let messages: Vec<(u32, Message<'_>)> = message.into_iter().map(|message| (0, message)).collect();
        let (mut left, mut right) = ([0.0; 480], [0.0; 480]);
        let mut channels = [&mut left[..], &mut right[..]];
        plugin
            .process(&messages.as_slice(), &mut Unheard, &mut channels)
            .unwrap()
    };
    // Silence, until there is nothing more of it to come.
    block(None);
    let mut now = 0;
    let (mut still, mut next) = drawn.show(now);
    while next != Next::Change {
        now += 10;
        let before = still;
        (still, next) = drawn.show(now);
        assert_eq!(still, before);
        assert!(now < 100);
    }
    assert!(!block(None).attend);
    // The main thread has the editor drawn again as a note begins, and from there on the display does.
    assert!((0..3).any(|n| block((n == 0).then_some(on)).attend));
    let mut frames = Vec::new();
    for _ in 0..20 {
        block(None);
        now += 10;
        let (shapes, next) = drawn.show(now);
        assert_eq!(next, Next::Frame);
        frames.push(shapes);
    }
    assert!(frames.iter().all(|shapes| *shapes != still));
    // Once it has ended, and the wave has gone out of sight, everything is as it was.
    let mut status = block(Some(Message::NoteOff(Notes::on(0, key))));
    let mut next = Next::Frame;
    let mut count = 0;
    while next != Next::Change {
        if !status.quiet {
            status = block(None);
        }
        now += 10;
        let shapes;
        (shapes, next) = drawn.show(now);
        if next == Next::Change {
            assert_eq!(shapes, still);
        }
        count += 1;
        assert!(count < 100);
    }
}

#[test]
fn nothing_is_drawn_twice() {
    let plugin = Plugin::new();
    plugin.load(state_of("A name", 5).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let shapes = drawn.show(0).0;
    for (n, shape) in shapes.iter().enumerate() {
        // But for the lines that two buttons side by side share.
        let bounds = shape.bounds();
        let is_line = bounds.right - bounds.left <= 1 || bounds.bottom - bounds.top <= 1;
        assert!(is_line || !shapes[..n].contains(shape), "{shape:?}");
    }
}

#[test]
fn any_size_and_scale_are_drawn() {
    let plugin = Plugin::new();
    plugin.load(state_of("A name", 5).as_bytes()).unwrap();
    let sizes = [
        SIZE,
        LEAST,
        [0.0, 0.0],
        [1.0, 1.0],
        [30.0, 2_000.0],
        [5_000.0, 60.0],
        [200.0, 141.0],
    ];
    // From the least scale that there is, and once at the largest, by which a letter is as high as a window.
    let scales = [1.0 / 64.0, 0.5, 1.0, 1.3, 4.0];
    let every = sizes.into_iter().flat_map(|size| scales.map(|scale| (size, scale)));
    for (size, scale) in every.chain([(SIZE, 64.0)]) {
        let mut drawn = Drawn::new(&plugin, size, scale);
        let (shapes, next) = drawn.show(0);
        assert_eq!(next, Next::Change);
        let [wide, high] = size.map(|side| i32::try_from(pixels(side * scale)).unwrap());
        if wide == 0 || high == 0 {
            assert_eq!(shapes, []);
            continue;
        }
        // The window has a ground everywhere.
        let ground = |x: i32, y: i32| {
            let there = |shape: &&Shape| {
                let bounds = shape.bounds();
                (bounds.left..bounds.right).contains(&x) && (bounds.top..bounds.bottom).contains(&y)
            };
            shapes.iter().any(|shape| there(&shape))
        };
        for (x, y) in [
            (0, 0),
            (wide - 1, 0),
            (0, high - 1),
            (wide - 1, high - 1),
            (wide / 2, high / 2),
        ] {
            assert!(ground(x, y), "{x}, {y} of {wide} by {high} at {scale}");
        }
    }
}
