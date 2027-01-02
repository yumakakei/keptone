// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The time that the engine's inner loops take by themselves, `keptone-tools bench --loops` (docs/DESIGN.md §10.4,
//! §11.8): each at every level of instructions that the processor has, its portable form first, on values like those that
//! it is given where it takes the most of a voice's time. By these a loop has a kernel at a level or has none.

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

use keptone_kernels::grid::{self, Cell, Laid};
use keptone_kernels::operator::{self, Operator};
use keptone_kernels::terms::{ORDER, Waves};
use keptone_kernels::{Eight, Level};
use keptone_math::MinMax;
use keptone_math::panel::{COUNT, RULES};

/// How many values a loop's call takes, and the call.
type Call = (f64, Box<dyn FnMut()>);

/// A loop as it is timed.
struct Loop {
    /// What it does, with how many values.
    name: &'static str,
    /// What gives its call at a level.
    call: fn(Level) -> Call,
}

/// The loops, in the order of docs/DESIGN.md §10.4.
const LOOPS: [Loop; 6] = [
    Loop {
        name: "An operator at 128 nodes",
        call: |level| operator(level, 128, &[]),
    },
    Loop {
        name: "An operator at 32 nodes, its pitch on the move",
        call: |level| operator(level, 32, &[0.01, 0.02, -0.003, 0.000_4]),
    },
    Loop {
        name: "The terms of a loop's operator, of eight flows",
        call: terms::<8>,
    },
    Loop {
        name: "The same of four",
        call: terms::<4>,
    },
    Loop {
        name: "The same of one",
        call: terms::<1>,
    },
    Loop {
        name: "128 nodes into 15 cells of the grid",
        call: cells,
    },
];

/// The shortest time, in seconds, that is taken from the clock.
const SHORTEST: f64 = 50e-6;

/// The nanoseconds that a value takes, the least of so many rounds.
fn least(rounds: usize, (count, mut call): Call) -> f64 {
    let (mut calls, mut times) = (1_u32, 1.0);
    let mut round = |calls: u32| {
        let start = Instant::now();
        for _ in 0..calls {
            call();
        }
        start.elapsed().as_secs_f64()
    };
    while round(calls) < SHORTEST && calls < 1 << 30 {
        (calls, times) = (2 * calls, 2.0 * times);
    }
    let least = (0..rounds).fold(f64::INFINITY, |least, _| least.at_most(round(calls)));
    1e9 * least / (times * count)
}

/// The loops' table: a line for each, with the nanoseconds of a value at each level.
#[must_use]
pub fn table(rounds: usize) -> String {
    let levels: Vec<Level> = Level::available().collect();
    let mut table = String::from("| ns a value |");
    for level in &levels {
        let _ = write!(table, " {} |", level.name());
    }
    table.push_str("\n| --- |");
    table.push_str(&" ---: |".repeat(levels.len()));
    for timed in &LOOPS {
        let _ = write!(table, "\n| {} |", timed.name);
        for level in &levels {
            let _ = write!(table, " {:.3} |", least(rounds, (timed.call)(*level)));
        }
    }
    table
}

/// Numbers of [−1, 1) that follow no law, always the same ones.
struct Numbers(u64);

impl Numbers {
    /// The next one.
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        let bits = u32::try_from(self.0 >> 32).unwrap_or(0);
        f64::from(bits) / 2_147_483_648.0 - 1.0
    }

    /// So many eights.
    fn eights(&mut self, count: usize) -> Vec<Eight> {
        (0..count).map(|_| core::array::from_fn(|_| self.next())).collect()
    }
}

/// [`operator::outputs`] by a rule of so many nodes, over some turns, for an operator that hears another one and is bent so.
fn operator(level: Level, nodes: u8, bend: &'static [f64]) -> Call {
    let mut numbers = Numbers(2);
    let rule = RULES.iter().find(|rule| rule.count() == usize::from(nodes));
    let rule = rule.unwrap_or(&RULES[RULES.len() - 1]);
    let heard: Vec<Vec<Eight>> = (0..32).map(|_| numbers.eights(rule.nodes.len())).collect();
    let places = numbers.eights(rule.nodes.len());
    let (mut out, mut turn) = ([[0.0; 8]; COUNT / 8], 0);
    let call = move || {
        turn = (turn + 1) % heard.len();
        let operator = Operator {
            nodes: rule.nodes,
            rests: rule.rests,
            places: &places,
            start: (0.2, 1e-17),
            step: (black_box(3.7), 1e-17),
            bend,
            heard: Some(&heard[turn]),
            gain: &[0.7],
        };
        operator::outputs(level, &operator, black_box(&mut out));
    };
    (f64::from(nodes), Box::new(call))
}

/// [`Waves::go_on`]: the 24 terms after the constants of two operators of which each turns the other's phase.
fn terms<const W: usize>(level: Level) -> Call {
    let mut numbers = Numbers(3);
    let waves = || {
        let mut waves = Waves::<W>::NONE;
        waves.gain.rows[0] = [0.9; W];
        waves
    };
    let (mut one, mut other) = (waves(), waves());
    let mut turn = 0;
    let starts: Vec<[f64; W]> = (0..32).map(|_| core::array::from_fn(|_| numbers.next())).collect();
    let call = move || {
        turn = (turn + 1) % starts.len();
        let cosines = starts[turn].map(|sine| (1.0 - sine * sine).sqrt());
        one.start(&starts[turn], &cosines);
        other.start(&cosines, &starts[turn]);
        for n in 1..=ORDER {
            let phases = other.output()[n - 1].map(|heard| 0.05 * heard);
            one.go_on(level, n, &phases);
            let phases = one.output()[n].map(|heard| 0.05 * heard);
            other.go_on(level, n, &phases);
        }
        black_box(&mut other);
    };
    (
        2.0 * 24.0 * f64::from(u8::try_from(W).unwrap_or(u8::MAX)),
        Box::new(call),
    )
}

/// [`grid::into_cells`]: the longest rule over 3.8 samples, as where the modulation is deep, at other places each time.
fn cells(level: Level) -> Call {
    let mut numbers = Numbers(1);
    let rule = &RULES[RULES.len() - 1];
    let panels: Vec<(f64, Vec<Eight>)> = (0..32)
        .map(|_| (24.0 * (1.0 + numbers.next()), numbers.eights(rule.nodes.len())))
        .collect();
    let (mut cells, mut turn) = ([Cell::EMPTY; 65], 0);
    let call = move || {
        turn = (turn + 1) % panels.len();
        let (start, values) = &panels[turn];
        let laid = Laid {
            nodes: rule.nodes,
            rests: rule.rests,
            weights: rule.weights,
            start: *start,
            length: 15.2,
            share: 3.8,
        };
        grid::into_cells(level, &laid, values, black_box(&mut cells));
    };
    (128.0, Box::new(call))
}

const _: () = assert!(COUNT == 128);
