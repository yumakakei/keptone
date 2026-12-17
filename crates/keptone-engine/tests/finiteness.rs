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
//! the output is finite; and so with the band-limited form of the self-loops
//! (MATH §9.5), its taper and blend drawn, wherever it applies, and with the
//! settings at values that only their wider bounds take (§17).

mod common;

use core::fmt::Write as _;

use common::{Drawn, Random, drawn, drawn_with};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Engine, Event, Kind};
use keptone_model::settings::{self, SPECS, Settings, Value};
use keptone_model::sha256;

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
        ..
    } = drawn(seed, samples);
    render_finite(&mut engine, (&events, &mut patches), samples, &mut random, &label);
}

/// Seeds whose renders take the engine where an operation would leave
/// binary64 on the way to a value that it holds, each rendered among the
/// tests: a κ at binary64's largest number and a gain of 0 (1); a pitch's
/// constant and its λ summed past the largest (6); the LFO's depth rising
/// within a sample at a slope beyond it (42); a stretch of an envelope's
/// progress so short that ρ's slope over it leaves binary64 (1266); a
/// relaxation's substep at a beyond 2⁶⁴ with gains near 2⁹⁶⁰ (2292); and a
/// glissando 4.8·10¹⁷² keys from its target whose steps within a sample pass
/// 2⁵² (4539).
const EDGES: [u64; 6] = [1, 6, 42, 1266, 2292, 4539];

#[test]
fn the_renders_at_binary64_s_edges_are_finite() {
    for seed in EDGES {
        drawn_render(seed, 3000);
    }
}

/// A seed of [`EDGES`] takes its render to its edge only while every draw of
/// [`drawn`] is the one with which it was found: [`draws`], pinned here,
/// stands for them.
#[test]
fn the_edges_draw_what_they_were_found_with() {
    let digests = [
        0x62cd_52c4_80fa_3404,
        0xf196_51c2_4153_a2ab,
        0x719a_c686_e8a0_e667,
        0x2f93_4a6a_5155_8e78,
        0x9a7e_7309_2618_286c,
        0xcef4_98ef_6e71_1ea8,
    ];
    for (seed, digest) in EDGES.into_iter().zip(digests) {
        assert_eq!(draws(seed), digest, "seed {seed}");
    }
}

/// The first eight bytes, read big-endian, of the SHA-256 of a seed's draws in
/// [`drawn`] over 3000 samples: of each setting that it draws away from its
/// default, its name and its value, which a setting added at its default
/// leaves out; of its host rate; and of the random source's state after every
/// draw, which, `SplitMix64` moving it by one step a draw, counts them.
fn draws(seed: u64) -> u64 {
    let drawn = drawn(seed, 3000);
    let mut text = String::new();
    for (number, spec) in (0_u16..).zip(&SPECS) {
        let value = drawn.settings.get(number).expect("a setting");
        if value != spec.default {
            write!(text, "{}={value:?};", spec.name).expect("a string");
        }
    }
    write!(text, "{};{:016x}", drawn.label, drawn.random.0).expect("a string");
    let digest = sha256::digest(text.as_bytes());
    u64::from_be_bytes(digest[..8].try_into().expect("eight bytes"))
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

/// The band-limited form's settings drawn from a stream of the seed's own:
/// `feedback.series_beta_max` at 0.3, 0.5 or 0.8, whose tables are quick to
/// build, `feedback.series_epsilon` at its default, the taper and the blend
/// anywhere in [0, 1), and `alias.epsilon` at binary64's least, so that the
/// series stands wherever |β| allows it, whatever its tail.
fn series(seed: u64) -> impl Fn(&mut Settings) {
    move |settings: &mut Settings| {
        let mut random = Random(seed ^ 0xbb67_ae85_84ca_a73b);
        let beta_max = [0.3, 0.5, 0.8][random.index(3)];
        for (name, value) in [
            ("feedback.series_beta_max", Value::Number(beta_max)),
            ("feedback.series_epsilon", Value::Number(f64::EPSILON / 2.0)),
            ("feedback.series_taper", Value::Number(0.999 * random.unit())),
            ("feedback.series_blend", Value::Number(0.999 * random.unit())),
            ("alias.epsilon", Value::Number(f64::MIN)),
        ] {
            assert!(
                settings.set(settings::number_of(name).expect("a setting"), value),
                "{name}"
            );
        }
    }
}

/// The settings whose bounds take values that they did not once (MATH §17),
/// drawn from a stream of the seed's own after [`series`] has drawn the
/// band-limited form's: each, one time in two, at one of the values that only
/// the wider bounds take, binary64's extremes among them, so that every
/// operator can be silent or raised to the largest gain by the amplitude
/// modulation, the clamp can leave no feedback or take the cusp, the solvers
/// can take no iteration, the output can be inverted to its largest
/// magnitude, the relaxation can lag every β, and the taper, the blend and the
/// alias amplitude can leave the series nothing or take it everywhere.
fn widened(seed: u64) -> impl Fn(&mut Settings) {
    let banded = series(seed);
    move |settings: &mut Settings| {
        banded(settings);
        let mut random = Random(seed ^ 0x3c6e_f372_fe94_f82b);
        let values: [(&str, &[f64]); 8] = [
            ("eg.end_db", &[0.0, 6.0, 1e300, f64::MAX]),
            ("am.max_steps", &[-2048.0, -1.0, -1e300, f64::MIN]),
            ("feedback.beta_clamp", &[0.0, 1.0]),
            ("alias.epsilon", &[0.0, 100.0, 1e300, f64::MAX]),
            ("output.gain", &[-0.5, -1e300, f64::MIN]),
            ("feedback.relaxation_onset", &[-0.5, -1e300, f64::MIN]),
            ("feedback.series_taper", &[1.0, 2.0, 1e300, f64::MAX]),
            ("feedback.series_blend", &[0.8, 1.0, 1e300, f64::MAX]),
        ];
        for (name, choices) in values {
            if random.one_in(2) {
                let value = Value::Number(choices[random.index(choices.len())]);
                assert!(
                    settings.set(settings::number_of(name).expect("a setting"), value),
                    "{name}"
                );
            }
        }
        if random.one_in(2) {
            let iterations = settings::number_of("feedback.max_iterations").expect("a setting");
            assert!(settings.set(iterations, Value::Integer(0)));
        }
    }
}

#[test]
fn drawn_renders_with_the_widened_settings_are_finite() {
    for seed in 73..=88 {
        let Drawn {
            mut engine,
            mut patches,
            events,
            label,
            mut random,
            ..
        } = drawn_with(seed, 3000, widened(seed));
        render_finite(&mut engine, (&events, &mut patches), 3000, &mut random, &label);
    }
}

#[test]
fn drawn_renders_with_the_series_are_finite() {
    for seed in 61..=72 {
        let Drawn {
            mut engine,
            mut patches,
            events,
            label,
            mut random,
            ..
        } = drawn_with(seed, 3000, series(seed));
        render_finite(&mut engine, (&events, &mut patches), 3000, &mut random, &label);
    }
}
