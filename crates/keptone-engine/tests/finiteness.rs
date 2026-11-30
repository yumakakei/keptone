// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! Finiteness (docs/MATH.md §0.5, §16): parts whose every number is drawn on
//! its scale, between its steps, beyond its ends or of any magnitude up to
//! binary64's largest finite number, of either sign, under settings drawn
//! within their bounds, at host rates from 8 kHz to 384 kHz, played by random
//! input whose numbers are drawn so too and that brings in new compiled
//! patches drawn so, rendered in blocks of random lengths: every sample of
//! the output is finite.

mod common;

use common::{Drawn, Random, drawn};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Engine, Event, Kind};

/// Renders the events over so many samples from the engine's next, in blocks
/// of random lengths, the compiled parts given, and asserts that every sample
/// of both channels is finite.
fn render_finite(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    samples: u64,
    random: &mut Random,
    label: &str,
) {
    let mut done = 0;
    while done < samples {
        let length = (1 + random.below(700)).min(samples - done);
        let within: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (done..done + length).contains(at))
            .map(|&(at, kind)| Event {
                offset: u32::try_from(at - done).expect("a short block"),
                kind,
            })
            .collect();
        let size = usize::try_from(length).expect("a short block");
        let (mut left, mut right) = (vec![0.0; size], vec![0.0; size]);
        engine.render(&within, patches, &mut [&mut left, &mut right]);
        for (n, (a, b)) in left.iter().zip(&right).enumerate() {
            assert!(
                a.is_finite() && b.is_finite(),
                "{label}, sample {}: {a:e}, {b:e}",
                done + u64::try_from(n).expect("a short block")
            );
        }
        done += length;
    }
}

/// One drawn render ([`drawn`]), rendered as [`render_finite`] renders.
fn drawn_render(seed: u64, samples: u64) {
    let Drawn {
        mut engine,
        mut patches,
        events,
        label,
        mut random,
    } = drawn(seed, samples);
    render_finite(&mut engine, (&events, &mut patches), samples, &mut random, &label);
}

/// Seeds whose renders take the engine where an operation would leave
/// binary64 on the way to a value that it holds, each rendered among the
/// tests: a κ at binary64's largest number and a gain of 0 (1); a pitch's
/// constant and its λ summed past the largest (6); the LFO's depth rising
/// within a sample at a slope beyond it (42); and a relaxation's substep at a
/// beyond 2⁶⁴ with gains near 2⁹⁶⁰ (2292).
const EDGES: [u64; 4] = [1, 6, 42, 2292];

#[test]
fn the_renders_at_binary64_s_edges_are_finite() {
    for seed in EDGES {
        drawn_render(seed, 3000);
    }
}

#[test]
fn drawn_renders_are_finite() {
    for seed in 1..=20 {
        drawn_render(seed, 3000);
    }
}

#[test]
fn more_drawn_renders_are_finite() {
    for seed in 21..=40 {
        drawn_render(seed, 3000);
    }
}

#[test]
fn still_more_drawn_renders_are_finite() {
    for seed in 41..=60 {
        drawn_render(seed, 3000);
    }
}
