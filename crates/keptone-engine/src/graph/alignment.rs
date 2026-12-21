// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The instants at which a voice evaluates its operators (docs/MATH.md §10.5).
//! A kernel of order r averages an operator's output about an instant r/2
//! engine samples before the one at which the operator is evaluated, so that
//! each operator is evaluated as far before the sample's instant as its paths
//! to the output need: the outputs that modulate an operator are stamped at
//! its own instant, and every carrier's at the output's, sₒᵤₜ before the
//! sample's. Nothing is delayed and nothing approximated: each operator takes
//! its laws at its own instant.
//!
//! Offsets count half engine samples, so that ADAA-1's half sample is a whole
//! number. The alignment holds for any graph (MATH §8.4). A component, an
//! operator or the operators that MATH §9 solves together, is evaluated as
//! one, its operators sharing their instant. A component needed at instants
//! that lie whole samples apart is evaluated once, at the latest of them, and
//! an instant m samples before that takes the output that the evaluation gave
//! m samples before; instants half a sample apart are evaluated each, so that
//! a component is evaluated twice at most, and once where every offset is a
//! whole number of samples. A component on no path to the output has no
//! instant and is not evaluated: nothing takes its outputs.

use core::ops::Range;

use keptone_model::graph::Graph;

use super::Component;

/// The kernel of MATH §10, as the alignment takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kernel {
    /// r, `adaa.order`: 0 for no kernel, 1 for ADAA-1's box and 2 for
    /// ADAA-2's tent. An output that the kernel averages is stamped r half
    /// engine samples before the instant at which its operator is evaluated.
    pub order: u8,
    /// `adaa.modulators`: whether the kernel averages the outputs that
    /// modulate, as it averages every carrier's.
    pub modulators: bool,
}

impl Kernel {
    /// Whether the outputs that modulate are averaged: where there is a
    /// kernel and it averages them.
    const fn averages_modulators(self) -> bool {
        self.order > 0 && self.modulators
    }

    /// The delay of a carrier's output to the output, in half engine
    /// samples: r.
    fn to_output(self) -> u64 {
        u64::from(self.order)
    }

    /// The delay of an output that modulates, in half engine samples: r where
    /// the kernel averages it, and 0 for the operator's value at its instant.
    fn to_operator(self) -> u64 {
        if self.averages_modulators() {
            self.to_output()
        } else {
            0
        }
    }
}

/// The least offset of the output, in half engine samples, that every graph
/// of `operators` operators takes under a kernel (MATH §10.5): N·r, as a path
/// to the output passes N components at most, each delaying its output by r,
/// or r where the kernel does not average the outputs that modulate, which
/// then delay nothing; none where it passes 2⁶⁴ − 1.
#[must_use]
pub fn need(operators: usize, kernel: Kernel) -> Option<u64> {
    if kernel.averages_modulators() {
        u64::try_from(operators).ok()?.checked_mul(kernel.to_output())
    } else {
        Some(kernel.to_output())
    }
}

/// An evaluation of a component at an instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    /// The component, by its index in the order of [`super::components`].
    pub component: usize,
    /// Its instant's offset, in half engine samples before the sample's.
    pub offset: u64,
    /// Its operators' inputs from outside the component, the indices of
    /// [`Alignment::inputs`] that it takes.
    pub inputs: Range<usize>,
}

/// An operator's output as an operator that it modulates, or the output,
/// takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Input {
    /// The operator that takes it: the one it modulates, or for the output
    /// the carrier itself.
    pub to: usize,
    /// The operator whose output it is.
    pub from: usize,
    /// The evaluation of that operator's component that gave it, by its
    /// index in [`Alignment::evaluations`].
    pub evaluation: usize,
    /// Whether it is the kernel's average, stamped r half samples before the
    /// evaluation's instant, rather than the operator's value at that instant.
    pub averaged: bool,
    /// The samples before the present one at which that evaluation gave it:
    /// 0 where the instant that gives the stamp needed is the evaluation's,
    /// and m where it lies m samples before the evaluation's.
    pub back: u64,
}

/// The alignment of a graph's operators (MATH §10.5): its evaluations, each
/// after those that give its inputs, the inputs that each takes from outside
/// its component, and the carriers' outputs at the output's instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alignment {
    /// The evaluations, in the components' order, and for a component the
    /// one at a whole number of samples first.
    evaluations: Vec<Evaluation>,
    /// The inputs of the evaluations' operators: for each evaluation, its
    /// operators in ascending order, and for each the edges into it from
    /// outside its component, in the order of the graph's edges.
    inputs: Vec<Input>,
    /// The carriers' outputs, in ascending order of the carriers.
    outputs: Vec<Input>,
}

impl Alignment {
    /// The alignment of a graph whose components are `components`, in their
    /// order (MATH §8.2), under a kernel, with the output `output` half engine
    /// samples before the sample's instant, 2sₒᵤₜ: none where an instant would
    /// come after the sample's, as an output's offset below the graph's
    /// [`need`] can make it, or where `components` are not the graph's.
    ///
    /// From the last component back, each takes the instants at which the
    /// operators that its operators modulate are evaluated, and for a carrier
    /// the output's: an output that the kernel averages is stamped r half
    /// samples before its evaluation's instant, and a value at that instant.
    /// The latest of a component's instants at whole samples' offsets is an
    /// evaluation's, and the latest at half samples' another's.
    #[must_use]
    pub fn new(graph: &Graph, components: &[Component], kernel: Kernel, output: u64) -> Option<Self> {
        let count = components.len();
        // Each operator's component.
        let mut owner = vec![None; graph.operators()];
        for (c, component) in components.iter().enumerate() {
            for &k in component.operators() {
                *owner.get_mut(k)? = Some(c);
            }
        }
        let owner: Vec<usize> = owner.into_iter().collect::<Option<_>>()?;
        // The latest instant needed of each component, at whole samples' offsets
        // and at half samples', from the output back: a component's modulators
        // come before it, so that every instant needed of a component is known
        // once the components after it are done.
        let mut latest: Vec<[Option<u64>; 2]> = vec![[None; 2]; count];
        let at_output = output.checked_sub(kernel.to_output())?;
        for &carrier in graph.carriers() {
            note(&mut latest, *owner.get(carrier)?, at_output);
        }
        let modulation = kernel.to_operator();
        for c in (0..count).rev() {
            for offset in latest[c].into_iter().flatten() {
                for &k in components[c].operators() {
                    for edge in graph.edges_to(k) {
                        let from = owner[edge.from];
                        if from != c {
                            note(&mut latest, from, offset.checked_sub(modulation)?);
                        }
                    }
                }
            }
        }
        // The evaluations in the components' order, each with its inputs, which
        // an evaluation before it gives: none where the components' order puts
        // a modulator after the operator it modulates.
        let mut index: Vec<[Option<usize>; 2]> = vec![[None; 2]; count];
        let (mut evaluations, mut inputs) = (Vec::new(), Vec::new());
        let averaged = kernel.averages_modulators();
        for c in 0..count {
            for parity in 0..2 {
                let Some(offset) = latest[c][parity] else {
                    continue;
                };
                let start = inputs.len();
                for &k in components[c].operators() {
                    for edge in graph.edges_to(k).iter().filter(|edge| owner[edge.from] != c) {
                        // The modulator's instant whose output is stamped at
                        // k's, noted above.
                        let wanted = offset - modulation;
                        let from = owner[edge.from];
                        inputs.push(taken(k, edge.from, wanted, averaged, index[from], latest[from])?);
                    }
                }
                index[c][parity] = Some(evaluations.len());
                evaluations.push(Evaluation {
                    component: c,
                    offset,
                    inputs: start..inputs.len(),
                });
            }
        }
        let outputs = graph
            .carriers()
            .iter()
            .map(|&carrier| {
                let c = owner[carrier];
                taken(carrier, carrier, at_output, kernel.order > 0, index[c], latest[c])
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            evaluations,
            inputs,
            outputs,
        })
    }

    /// The evaluations, in an order in which each comes after the evaluations
    /// that give its inputs.
    #[must_use]
    pub fn evaluations(&self) -> &[Evaluation] {
        &self.evaluations
    }

    /// The inputs of the evaluations' operators from outside their
    /// components, as [`Evaluation::inputs`] ranges them.
    #[must_use]
    pub fn inputs(&self) -> &[Input] {
        &self.inputs
    }

    /// The carriers' outputs at the output's instant, in ascending order of
    /// the carriers, the order in which the voice adds them (MATH §8.2).
    #[must_use]
    pub fn outputs(&self) -> &[Input] {
        &self.outputs
    }

    /// The largest offset of an evaluation, in half engine samples, 0 where
    /// there is none: how far back the voice's laws are taken, beside what
    /// each kernel takes before its instant.
    #[must_use]
    pub fn deepest(&self) -> u64 {
        self.evaluations
            .iter()
            .map(|evaluation| evaluation.offset)
            .max()
            .unwrap_or(0)
    }

    /// The most samples back at which an evaluation's output is taken, 0
    /// where every input is the present one's.
    #[must_use]
    pub fn back(&self) -> u64 {
        self.inputs
            .iter()
            .chain(&self.outputs)
            .map(|input| input.back)
            .max()
            .unwrap_or(0)
    }
}

/// An offset's class: 0 at a whole number of samples, 1 at half a sample.
fn parity(offset: u64) -> usize {
    usize::from(offset % 2 == 1)
}

/// A component needed at an offset: the latest of its class, kept.
fn note(latest: &mut [[Option<u64>; 2]], component: usize, offset: u64) {
    let slot = &mut latest[component][parity(offset)];
    *slot = Some(slot.map_or(offset, |kept| kept.min(offset)));
}

/// The input that an operator `to` takes from operator `from`, whose output it
/// needs from `from`'s instant at the offset `wanted`: from the evaluation of
/// `from`'s component of that offset's class, the samples that lie between
/// the two instants back; none where there is none.
fn taken(
    to: usize,
    from: usize,
    wanted: u64,
    averaged: bool,
    index: [Option<usize>; 2],
    latest: [Option<u64>; 2],
) -> Option<Input> {
    let parity = parity(wanted);
    let (evaluation, given) = (index[parity]?, latest[parity]?);
    Some(Input {
        to,
        from,
        evaluation,
        averaged,
        back: wanted.checked_sub(given)? / 2,
    })
}
