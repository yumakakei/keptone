// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The alignment of a graph's operators (docs/MATH.md §10.5, and §16's delay
//! alignment): for the 32 algorithms under no kernel, ADAA-1 and ADAA-2, the
//! outputs that modulate averaged or not, each operator evaluated once, nothing
//! taken back, and every path to the output of one delay, 4Dᵣ at most; for
//! random graphs of up to 12 operators, each component's evaluations at the
//! latest of the instants that its paths to the output give, found by a walk
//! of every such path, each input stamped at its operator's instant and each
//! carrier's output at the output's, a component evaluated twice at most and
//! once where every offset is a whole number of samples; an output's offset
//! below the need refused; and sₒᵤₜ and Nₗₐₜ by their definition for every
//! rate, oversampling, filter and kernel.

use keptone_engine::configuration::{Configuration, Filter};
use keptone_engine::graph::alignment::{Alignment, Kernel, need};
use keptone_engine::graph::{Component, components};
use keptone_engine::resample::Design;
use keptone_math::{halfband, kaiser};
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::Algorithm;

/// Every kernel: no kernel, ADAA-1 and ADAA-2, each averaging the outputs
/// that modulate and not.
const KERNELS: [Kernel; 6] = [
    Kernel {
        order: 0,
        modulators: true,
    },
    Kernel {
        order: 0,
        modulators: false,
    },
    Kernel {
        order: 1,
        modulators: true,
    },
    Kernel {
        order: 1,
        modulators: false,
    },
    Kernel {
        order: 2,
        modulators: true,
    },
    Kernel {
        order: 2,
        modulators: false,
    },
];

/// The delay of an output in half samples: r where it is averaged.
fn delay(kernel: Kernel, averaged: bool) -> u64 {
    if averaged { u64::from(kernel.order) } else { 0 }
}

/// The least whole number of samples at least the need of `operators`
/// operators, in half samples.
fn least(operators: usize, kernel: Kernel) -> u64 {
    2 * need(operators, kernel).expect("a need").div_ceil(2)
}

/// Each operator's component.
fn owners(graph: &Graph, parts: &[Component]) -> Vec<usize> {
    let mut owner = vec![usize::MAX; graph.operators()];
    for (c, part) in parts.iter().enumerate() {
        for &k in part.operators() {
            owner[k] = c;
        }
    }
    owner
}

/// Checks an alignment's stamps: every input that an evaluation takes is the
/// output of an edge into one of its operators from another component, given
/// by an evaluation before it of that component, from an instant that,
/// `back` samples before, lies the output's delay after the taker's, so that
/// the stamp is the taker's instant; every edge of the kind is taken once by
/// each evaluation; and every carrier's output is stamped at the output's
/// instant.
fn check(graph: &Graph, parts: &[Component], alignment: &Alignment, kernel: Kernel, output: u64) {
    let owner = owners(graph, parts);
    let evaluations = alignment.evaluations();
    let modulating = kernel.order > 0 && kernel.modulators;
    let mut start = 0;
    for (e, evaluation) in evaluations.iter().enumerate() {
        assert_eq!(evaluation.inputs.start, start, "the inputs in the evaluations' order");
        start = evaluation.inputs.end;
        let taken = &alignment.inputs()[evaluation.inputs.clone()];
        let edges: Vec<(usize, usize)> = parts[evaluation.component]
            .operators()
            .iter()
            .flat_map(|&k| graph.edges_to(k))
            .filter(|edge| owner[edge.from] != evaluation.component)
            .map(|edge| (edge.from, edge.to))
            .collect();
        let pairs: Vec<(usize, usize)> = taken.iter().map(|input| (input.from, input.to)).collect();
        assert_eq!(pairs, edges, "evaluation {e}: its inputs are its edges from outside");
        for input in taken {
            assert!(input.evaluation < e, "evaluation {e}: given by an earlier evaluation");
            let giver = &evaluations[input.evaluation];
            assert_eq!(giver.component, owner[input.from]);
            assert_eq!(input.averaged, modulating);
            assert_eq!(
                giver.offset + 2 * input.back + delay(kernel, input.averaged),
                evaluation.offset,
                "evaluation {e}: an input stamped at its instant"
            );
        }
    }
    assert_eq!(start, alignment.inputs().len());
    let carriers: Vec<usize> = alignment.outputs().iter().map(|input| input.from).collect();
    assert_eq!(carriers, graph.carriers());
    for input in alignment.outputs() {
        assert_eq!(input.to, input.from);
        assert_eq!(input.averaged, kernel.order > 0);
        let giver = &evaluations[input.evaluation];
        assert_eq!(giver.component, owner[input.from]);
        assert_eq!(giver.offset + 2 * input.back + delay(kernel, input.averaged), output);
    }
}

#[test]
fn every_algorithm_evaluates_each_operator_once() {
    for number in 1..=32 {
        let graph = Graph::of_algorithm(Algorithm::new(number).expect("an algorithm"), true);
        let parts = components(&graph);
        for kernel in KERNELS {
            let output = least(6, kernel);
            let alignment = Alignment::new(&graph, &parts, kernel, output).expect("aligned");
            check(&graph, &parts, &alignment, kernel, output);
            // Every component once, so that every path from an operator to
            // the output delays alike, and nothing taken back.
            let mut evaluated: Vec<usize> = alignment.evaluations().iter().map(|e| e.component).collect();
            evaluated.sort_unstable();
            assert_eq!(evaluated, (0..parts.len()).collect::<Vec<_>>(), "algorithm {number}");
            assert_eq!(alignment.back(), 0, "algorithm {number}");
            let r = u64::from(kernel.order);
            let deepest = alignment.deepest();
            let shallowest = alignment.evaluations().iter().map(|e| e.offset).min().expect("one");
            if kernel.modulators {
                // A path passes four operators at most: 4D_r.
                assert!(output - shallowest <= 4 * r, "algorithm {number}: {shallowest}");
            } else {
                // Every operator at the carriers' instant.
                assert_eq!(shallowest, output - r, "algorithm {number}");
                assert_eq!(deepest, output - r, "algorithm {number}");
            }
        }
    }
}

/// `SplitMix64`, as the engine's random streams are.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A whole number of [0, n).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A graph of 1 to 12 operators, each edge, a self-loop among them, there in
/// one case in four and of either kind, and each operator a carrier in one
/// case in three, one at least.
fn drawn(random: &mut Random) -> Graph {
    let operators = usize::try_from(1 + random.below(12)).expect("few");
    let mut edges = Vec::new();
    for from in 0..operators {
        for to in 0..operators {
            if random.below(4) == 0 {
                let kind = if random.below(2) == 0 {
                    Kind::Modulation
                } else {
                    Kind::Feedback
                };
                edges.push(Edge { from, to, kind });
            }
        }
    }
    let mut carriers: Vec<usize> = (0..operators).filter(|_| random.below(3) == 0).collect();
    if carriers.is_empty() {
        carriers.push(usize::try_from(random.below(u64::try_from(operators).expect("few"))).expect("few"));
    }
    Graph::new(operators, edges, carriers).expect("a graph")
}

/// Every offset at which each component is needed, by its own walk from the
/// output back: a carrier's output r half samples before the output, and an
/// output that modulates the delay of its kind before each instant at which
/// the component it modulates is evaluated, the latest of that component's
/// offsets of each class, whose earlier ones take its past outputs and need
/// nothing of its modulators (MATH §10.5).
fn needed(graph: &Graph, parts: &[Component], kernel: Kernel, output: u64) -> Vec<Vec<u64>> {
    let owner = owners(graph, parts);
    let mut needed: Vec<Vec<u64>> = vec![Vec::new(); parts.len()];
    for &carrier in graph.carriers() {
        needed[owner[carrier]].push(output - delay(kernel, kernel.order > 0));
    }
    let step = delay(kernel, kernel.order > 0 && kernel.modulators);
    for c in (0..parts.len()).rev() {
        needed[c].sort_unstable();
        needed[c].dedup();
        let evaluated: Vec<u64> = (0..2)
            .filter_map(|parity| needed[c].iter().copied().filter(|o| o % 2 == parity).min())
            .collect();
        for edge in graph.edges() {
            let (from, to) = (owner[edge.from], owner[edge.to]);
            if to == c && from != c {
                for &offset in &evaluated {
                    needed[from].push(offset - step);
                }
            }
        }
    }
    needed
}

#[test]
fn drawn_graphs_evaluate_each_component_at_its_latest_instants() {
    let mut random = Random(0x616c_6967_6e65_6421);
    let (mut graphs, mut twice, mut taken_back) = (0_u32, 0_u32, 0_u32);
    for _ in 0..3000 {
        let graph = drawn(&mut random);
        let parts = components(&graph);
        for kernel in KERNELS {
            let output = least(graph.operators(), kernel) + 2 * random.below(3);
            let alignment = Alignment::new(&graph, &parts, kernel, output).expect("aligned");
            check(&graph, &parts, &alignment, kernel, output);
            let needed = needed(&graph, &parts, kernel, output);
            let mut back = 0;
            for (c, offsets) in needed.iter().enumerate() {
                let mut expected = Vec::new();
                for parity in 0..2 {
                    let class: Vec<u64> = offsets.iter().copied().filter(|o| o % 2 == parity).collect();
                    if let (Some(&low), Some(&high)) = (class.iter().min(), class.iter().max()) {
                        expected.push(low);
                        back = back.max((high - low) / 2);
                    }
                }
                let given: Vec<u64> = alignment
                    .evaluations()
                    .iter()
                    .filter(|e| e.component == c)
                    .map(|e| e.offset)
                    .collect();
                assert_eq!(given, expected, "component {c} of {graph:?} under {kernel:?}");
                if kernel.order != 1 {
                    assert!(given.len() <= 1, "whole samples alone");
                }
                twice += u32::from(given.len() == 2);
            }
            assert_eq!(alignment.back(), back, "{graph:?} under {kernel:?}");
            taken_back += u32::from(back > 0);
            graphs += 1;
        }
    }
    println!("{graphs} alignments, {twice} components evaluated twice, {taken_back} taking outputs back");
    assert!(twice > 100 && taken_back > 100, "{twice}, {taken_back}");
}

#[test]
fn an_output_below_the_need_is_refused() {
    // A chain of N operators, each modulating the next, the last a carrier:
    // under ADAA-2 with its modulators averaged its first operator is N
    // samples before the output.
    for operators in 1..=12 {
        let edges = (1..operators).map(|k| Edge {
            from: k - 1,
            to: k,
            kind: Kind::Modulation,
        });
        let graph = Graph::new(operators, edges, [operators - 1]).expect("a chain");
        let parts = components(&graph);
        let kernel = Kernel {
            order: 2,
            modulators: true,
        };
        let output = least(operators, kernel);
        assert_eq!(output, 2 * u64::try_from(operators).expect("few"));
        let alignment = Alignment::new(&graph, &parts, kernel, output).expect("aligned");
        assert_eq!(alignment.deepest(), output - 2);
        assert_eq!(alignment.evaluations().iter().map(|e| e.offset).min(), Some(0));
        assert!(Alignment::new(&graph, &parts, kernel, output - 2).is_none());
    }
    // Components that are not the graph's, and the graph's in an order in
    // which an operator comes before its modulators.
    let graph = Graph::of_algorithm(Algorithm::new(1).expect("an algorithm"), true);
    let small = Graph::new(2, [], [0]).expect("a graph");
    let kernel = KERNELS[4];
    assert!(Alignment::new(&graph, &components(&small), kernel, 12).is_none());
    let mut reversed = components(&graph);
    reversed.reverse();
    assert!(Alignment::new(&graph, &reversed, kernel, 12).is_none());
}

/// Settings at their defaults but `adaa.order` at 0, which the engine refuses
/// above it, an oversampling and a filter.
fn settings(oversampling: u64, filter: u8) -> Settings {
    let mut settings = Settings::new();
    for (name, value) in [
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("engine.oversampling", Value::Integer(oversampling)),
        ("resample.filter", Value::Choice(filter)),
    ] {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// The decimators' delay in engine samples: their group delay at 0 Hz in
/// whole host samples times M for elliptic halfbands, Σⱼ dⱼ2^(j−1) for
/// windowed ones, and 0 with no stage.
fn decimators(configuration: &Configuration) -> u64 {
    let (host, stages) = (configuration.host_rate, configuration.stages);
    let (passband, attenuation) = (configuration.passband_hz, configuration.stopband_db);
    if stages == 0 {
        return 0;
    }
    match configuration.filter {
        Filter::Elliptic => {
            let cascade = halfband::cascade(host, stages, passband, attenuation).expect("a cascade");
            let whole = cascade.whole_delay();
            assert!(whole >= 0.0 && whole.fract() == 0.0 && whole < 1e6);
            format!("{whole}").parse::<u64>().expect("whole") << stages
        }
        Filter::Windowed => {
            let cascade = kaiser::cascade(host, stages, passband, attenuation).expect("a cascade");
            (0_u32..)
                .zip(&cascade.stages)
                .map(|(j, stage)| u64::try_from(stage.taps.len() - 1).expect("few") << j)
                .sum()
        }
    }
}

#[test]
fn the_output_offset_meets_its_definition() {
    for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for oversampling in [1, 2, 4] {
            for filter in [0, 1] {
                let base = Configuration::new(&settings(oversampling, filter), rate).expect("a configuration");
                assert_eq!(base.kernel.order, 0);
                for kernel in KERNELS {
                    let configuration = Configuration { kernel, ..base };
                    let design = Design::new(&configuration).expect("a design");
                    let least = need(6, kernel).expect("a need").div_ceil(2);
                    let (s, m) = (design.delay(), oversampling);
                    let delay = decimators(&configuration);
                    // The least whole number of engine samples at least the
                    // need for which the output's latency is whole.
                    assert!(s >= least, "{rate} Hz, M {m}, filter {filter}, {kernel:?}: {s}");
                    assert_eq!((s + delay) % m, 0);
                    assert!(s < least + m, "{rate} Hz, M {m}, filter {filter}, {kernel:?}: {s}");
                    assert_eq!(design.latency(), (s + delay) / m);
                    // MATH §10.5: under ADAA-2 at M = 2 sₒᵤₜ is 6 engine
                    // samples, where the decimators' delay is whole.
                    if kernel == KERNELS[4] && m == 2 && filter == 0 {
                        assert_eq!(s, 6);
                    }
                }
            }
        }
    }
}
