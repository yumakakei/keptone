// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How an operator's offset moves over a sample with the key of its level's
//! scaling (docs/MATH.md §2.6, §3.2, §10.10): keys that a line, a glide and the
//! LFO's waves move, drawn at random with laws on the scales and beyond them,
//! split into slides on each of which the offset goes by one grade of its law,
//! whose slopes are the law's own at any instant of it; and the crossings of an
//! end level by an operator whose offset moves so, near the turns of its level
//! and about silence among them, against its level at many instants.

mod common;

use core::f64::consts::LN_2;

use common::Random;
use keptone_engine::eg::RateLaw;
use keptone_engine::eg::envelope::{Corner, Cut, Envelope, OffsetRamp, Parameters, Settings};
use keptone_engine::eg::progress::{Key, Swing};
use keptone_engine::level::{Grade, OffsetLaw, Side};
use keptone_engine::pieces::{KeyPiece, Keys, Shape};
use keptone_engine::slide::{Slide, Slides, slides};
use keptone_engine::time::Instant;
use keptone_math::{MinMax, log2};
use keptone_model::voice::Curve;

/// The engine's sample rate.
const RATE: f64 = 48_000.0;

/// The budget of a sample's parts.
const PIECES: u64 = 256;

/// A small count as a binary64.
fn count(value: usize) -> f64 {
    f64::from(u32::try_from(value).expect("a small count"))
}

/// A number drawn between two.
fn between(random: &mut Random, low: f64, high: f64) -> f64 {
    low + (high - low) * random.unit()
}

/// A law drawn on the scales and a little beyond them, its output level often so
/// low that λ of MATH §3.2 passes 1 and 0 as the key moves, or so high that it
/// meets its limit.
fn drawn_law(random: &mut Random) -> OffsetLaw {
    let curves = [
        Curve::NegativeLinear,
        Curve::NegativeExponential,
        Curve::PositiveExponential,
        Curve::PositiveLinear,
    ];
    let side = |random: &mut Random| Side {
        curve: curves[random.index(4)],
        depth: if random.one_in(5) {
            between(random, 90.0, 150.0)
        } else {
            between(random, 20.0, 99.0)
        },
    };
    OffsetLaw {
        output_level: match random.index(3) {
            0 => between(random, 0.0, 15.0),
            1 => between(random, 90.0, 110.0),
            _ => between(random, 20.0, 99.0),
        },
        break_point: between(random, 20.0, 60.0),
        left: side(random),
        right: side(random),
        sensitivity: between(random, 0.0, 7.0),
        velocity: between(random, 40.0, 127.0),
    }
}

/// A key drawn about a base: a line, up to 40 keys a sample, with a glide that
/// does not arrive within the sample, where a piece would end, and a swing beside
/// it now and then.
fn drawn_key(random: &mut Random) -> Key {
    let fast = |random: &mut Random| match random.index(3) {
        0 => 0.0,
        1 => between(random, -1.0, 1.0),
        _ => between(random, -40.0, 40.0),
    };
    let glide = if random.one_in(3) {
        between(random, 0.5, 20.0) * if random.one_in(2) { 1.0 } else { -1.0 }
    } else {
        0.0
    };
    let shape = match random.index(4) {
        0 => Shape::Linear {
            value: between(random, -1.0, 1.0),
            slope: between(random, -2.0, 2.0),
        },
        _ => Shape::Sine {
            turns: random.unit(),
            step: between(random, 0.0, 1.0),
        },
    };
    let swing = Swing {
        depth: between(random, -12.0, 12.0),
        depth_slope: if random.one_in(3) {
            between(random, -6.0, 6.0)
        } else {
            0.0
        },
        shape,
    };
    Key {
        key: between(random, 36.0, 84.0),
        slope: fast(random),
        glide,
        beyond: Key::BEYOND,
        rate: between(random, 0.01, 0.99) * LN_2 * log2(1.0 + glide.abs() / 3.0),
        swing: random.one_in(2).then_some(swing),
    }
}

/// The pieces of a key over a sample, one to three, the key jumping at the start
/// of each but the first.
fn drawn_pieces(random: &mut Random) -> Vec<KeyPiece> {
    let mut starts = vec![0.0];
    for _ in 0..random.index(3) {
        let start = between(random, 0.05, 0.95);
        if starts.iter().all(|other: &f64| (other - start).abs() > 1e-3) {
            starts.push(start);
        }
    }
    starts.sort_by(f64::total_cmp);
    let ends: Vec<f64> = starts[1..].iter().copied().chain([1.0]).collect();
    starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| KeyPiece {
            start,
            length: end - start,
            key: drawn_key(random),
            jumps: start > 0.0,
        })
        .collect()
}

/// The slides of a law over the pieces of a key, within the budget.
fn sliding(pieces: &[KeyPiece], law: &OffsetLaw) -> Vec<Slide> {
    let mut found = Vec::with_capacity(usize::try_from(PIECES).expect("a count"));
    assert!(slides(pieces, 1.0, law, PIECES, &mut found), "{law:?} over {pieces:?}");
    found
}

/// The key over a sample at so many samples into it, by its pieces, on the side
/// after a piece's start.
fn key_at(pieces: &[KeyPiece], samples: f64) -> f64 {
    let piece = pieces
        .iter()
        .rfind(|piece| piece.start <= samples)
        .unwrap_or_else(|| unreachable!("a piece"));
    piece.key.at(samples - piece.start)
}

#[test]
fn an_offset_goes_by_one_grade_on_each_of_its_slides() {
    let mut random = Random(0x736c_6964_6573);
    let (mut total, mut points, mut most, mut jumps, mut faint) = (0, 0, 0, 0, 0);
    for case in 0..2000 {
        let (pieces, law) = (drawn_pieces(&mut random), drawn_law(&mut random));
        let found = sliding(&pieces, &law);
        // They tile the sample, and the key jumps where a piece says so alone.
        assert_eq!(found[0].start.to_bits(), 0.0_f64.to_bits());
        assert_eq!(found[found.len() - 1].end.to_bits(), 1.0_f64.to_bits());
        for pair in found.windows(2) {
            assert_eq!(pair[0].end.to_bits(), pair[1].start.to_bits(), "case {case}");
        }
        for slide in &found {
            let start = slide.start.to_bits();
            let starts = pieces.iter().any(|piece| piece.start.to_bits() == start && piece.jumps);
            assert_eq!(slide.jumps, starts, "case {case}: {slide:?}");
            jumps += usize::from(slide.jumps);
        }
        for slide in &found {
            let length = slide.end - slide.start;
            for part in 1..16 {
                let samples = slide.start + length * f64::from(part) / 16.0;
                if samples - slide.start < 1e-9 || slide.end - samples < 1e-9 {
                    continue;
                }
                let (key, slope) = slide.key_at(samples);
                assert!((key - key_at(&pieces, samples)).abs() <= 1e-12 * key.abs().at_least(64.0));
                // Beside a corner of the law, where the key rounds or turns, either
                // side's slopes are its own.
                let near = |other: f64| law.corner(key, other).is_some();
                if near(key - 1e-9) || near(key + 1e-9) || law.slopes(key, true) != law.slopes(key, false) {
                    continue;
                }
                let (got, own) = (slide.grade.slopes(key), law.slopes(key, true));
                let same = match (got, own) {
                    (Some(got), Some(own)) => {
                        (got.0 - own.0).abs() <= 1e-6 * own.0.abs() && (got.1 - own.1).abs() <= 1e-6 * own.1.abs()
                    }
                    (got, own) => got == own,
                };
                assert!(same, "case {case} at {samples}: {got:?} against {own:?} on {slide:?}");
                // The offset's slope in time and the key's curvature against their
                // differences over a step.
                let step = 1e-5_f64
                    .at_most((samples - slide.start) / 2.0)
                    .at_most((slide.end - samples) / 2.0);
                let keys = [samples - step, samples, samples + step].map(|at| slide.key_at(at).0);
                let bend = (keys[2] - keys[1] - (keys[1] - keys[0])) / (step * step);
                let bound = slide.curvature(samples - step, samples + step);
                assert!(
                    bend.abs() <= bound * (1.0 + 1e-9) + 1e-12 / (step * step),
                    "case {case} at {samples}: {bend} above {bound}"
                );
                let rise = got.map_or(0.0, |(rise, _)| rise);
                assert!((slide.slope_at(samples) - rise * slope).abs() <= 1e-12 * (rise * slope).abs());
                let moved = (keys[2] - keys[0]) / (2.0 * step);
                assert!(
                    (moved - slope).abs() <= bound * step + 1e-12 / step,
                    "case {case} at {samples}: a slope of {slope} against {moved}"
                );
                faint += usize::from(matches!(slide.grade, Grade::Faint(_)));
                points += 1;
            }
        }
        total += found.len();
        most = most.max(found.len());
    }
    println!(
        "{total} slides, {most} in a sample at most, {jumps} from jumps, {points} instants, {faint} on logarithms"
    );
    assert!(
        total > 8000 && most > 10 && jumps > 1000 && points > 90_000 && faint > 1000,
        "{total} slides, {most}, {jumps}, {points}, {faint}"
    );
}

#[test]
fn a_sample_s_slides_keep_within_their_budget() {
    // A key that a sine of 40 turns moves by 12 keys either way, through 16 corners
    // of the law a half turn: more slides than 100 parts hold, and so none.
    let key = Key {
        key: 60.0,
        slope: 0.0,
        glide: 0.0,
        beyond: Key::BEYOND,
        rate: 0.0,
        swing: Some(Swing {
            depth: 12.0,
            depth_slope: 0.0,
            shape: Shape::Sine { turns: 0.0, step: 3.0 },
        }),
    };
    let law = OffsetLaw {
        output_level: 50.0,
        break_point: 39.0,
        left: Side {
            curve: Curve::NegativeLinear,
            depth: 40.0,
        },
        right: Side {
            curve: Curve::PositiveLinear,
            depth: 40.0,
        },
        sensitivity: 0.0,
        velocity: 64.0,
    };
    let pieces = [KeyPiece {
        start: 0.0,
        length: 1.0,
        key,
        jumps: false,
    }];
    let taken = |limit: u64, room: usize| {
        let mut found = Vec::with_capacity(room);
        let held = slides(&pieces, 1.0, &law, limit, &mut found);
        (held, found.len())
    };
    let (held, all) = taken(1000, 1000);
    assert!(held && all > 60, "{all} slides");
    assert!(!taken(60, 1000).0, "a budget of 60 parts");
    assert!(!taken(1000, all - 1).0, "a room of one too few");
    assert!(taken(1000, all).0, "a room of as many");
}

/// Envelope settings at the engine's rate, with waits and the attack's jump.
fn settings() -> Settings {
    Settings {
        sample_rate: RATE,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    }
}

/// An operator's envelope and its offset over a sample, for the tests of its
/// crossings: the envelope at the sample's start, at a still rates' key, the
/// key's pieces, the law of the offset in it, and a ramp that a change made.
struct Moving {
    parameters: Parameters,
    envelope: Envelope,
    pieces: Vec<KeyPiece>,
    law: OffsetLaw,
    ramp: Option<OffsetRamp>,
}

/// The rates' key.
const RATES_KEY: f64 = 60.0;

/// The sample's start.
fn start() -> Instant {
    Instant::at(1000)
}

impl Moving {
    /// The offset at an instant, none where the operator is silent: the law's at
    /// the key there, less what is left of the ramp's difference; or along the ramp
    /// alone.
    fn offset(&self, at: Instant) -> Option<f64> {
        let samples = at.samples_since(start());
        let law = self.law.at(key_at(&self.pieces, samples));
        match self.ramp {
            Some(ramp) if ramp.end.is_none_or(|end| at < end) => {
                let left = ramp.left - ramp.slope * samples;
                if ramp.silent {
                    Some(ramp.target - left)
                } else {
                    law.map(|law| law - left)
                }
            }
            _ => law,
        }
    }

    /// T at so many samples into the sample, none where the operator is silent.
    fn level(&self, samples: f64) -> Option<f64> {
        let at = start().after(samples).expect("within the sample");
        let mut envelope = self.envelope;
        while let Some(end) = envelope.end().filter(|&end| end <= at) {
            let offset = self.offset(end).unwrap_or(0.0);
            envelope.next(&self.parameters, &settings(), RATES_KEY, offset);
        }
        envelope.level(at, self.offset(at)?)
    }

    /// The corners that its run finds at an end level, and whether it sounds at the
    /// sample's start, its run left as one that finds none.
    fn found(&self, level: f64) -> (bool, Vec<Corner>) {
        let slides = sliding(&self.pieces, &self.law);
        let cut = Cut {
            level,
            ramp: self.ramp,
            slides: Some(Slides {
                from: start(),
                to: start().after(1.0).expect("the sample's end"),
                jumps: false,
                law: &self.law,
                slides: &slides,
            }),
        };
        let mut keys = Keys::new(PIECES).expect("memory");
        keys.hold(RATES_KEY);
        let (mut found, mut run, mut plain) = (Vec::new(), self.envelope, self.envelope);
        let visits = (|_| {}, |corner| found.push(corner));
        let given = (|at| self.offset(at), Some(cut));
        let sounds = run.run_with_corners(start(), &keys, &self.parameters, &settings(), given, visits);
        plain.run(
            start(),
            &keys,
            &self.parameters,
            &settings(),
            |at| self.offset(at).unwrap_or(0.0),
            |_| {},
        );
        // The run that finds the corners leaves the envelope where the other does.
        let end = start().after(1.0).expect("the sample's end");
        let offset = self.offset(end).unwrap_or(0.0);
        let levels = [run, plain].map(|envelope| envelope.level(end, offset));
        let apart = levels[0].zip(levels[1]).map_or(0.0, |(a, b)| (a - b).abs());
        assert!(run.stage() == plain.stage() && apart <= 1e-6, "{levels:?}");
        (sounds.expect("within the room"), found)
    }

    /// Checks what its run finds at an end level against T at many instants of the
    /// sample, and at some given: the operator sounds, as the corners say from the
    /// sample's start on, where T lies at or above the level, but within a margin of
    /// it or of a corner. How many times it crosses the level or jumps across it.
    fn checked(&self, level: f64, more: &[f64], what: &str) -> usize {
        let (mut sounds, corners) = self.found(level);
        let mut last = start();
        let mut changes = Vec::new();
        for corner in &corners {
            assert!(corner.at >= last, "{what}: corners in their order");
            last = corner.at;
            let [before, after] = corner.sounds.expect("whether it sounds");
            assert_eq!(before, sounds, "{what}: {corner:?} goes on from the one before");
            if before != after {
                changes.push((corner.at.samples_since(start()), after));
            }
            sounds = after;
        }
        let first = self.found(level).0;
        let points = (0..=1000_u32).map(|index| f64::from(index) / 1000.0);
        for samples in points.chain(more.iter().copied()).filter(|x| (0.0..=1.0).contains(x)) {
            if changes.iter().any(|(at, _)| (at - samples).abs() < 1e-10) {
                continue;
            }
            let there = self.level(samples);
            if there.is_some_and(|there| (there - level).abs() < 1e-7) {
                continue;
            }
            let expected = there.is_some_and(|there| there >= level);
            let got = changes
                .iter()
                .rfind(|(at, _)| *at < samples)
                .map_or(first, |(_, after)| *after);
            assert_eq!(
                got, expected,
                "{what} at {samples}: T {there:?} against {level}, {changes:?} from {first}"
            );
        }
        changes.len()
    }
}

/// A ramp of an offset that a change made before the sample, over which it ends or
/// goes on: its difference beside what the law gives, or alone up to a target of
/// its own, from which the offset takes what the law gives.
fn drawn_ramp(random: &mut Random, pieces: &[KeyPiece], law: &OffsetLaw) -> OffsetRamp {
    let (left, length) = (between(random, -600.0, 600.0), between(random, 0.1, 2.0));
    let end = start().after(length).expect("a short ramp");
    let silent = random.one_in(3);
    let there = law.at(key_at(pieces, length.at_most(1.0))).unwrap_or(0.0);
    OffsetRamp {
        slope: left / length,
        left,
        end: Some(end),
        target: if silent { between(random, -500.0, 3000.0) } else { there },
        silent,
    }
}

/// An operator drawn: a fall, an attack, a wait or a hold under way at the
/// sample's start, its key's pieces and its law, with a ramp of its offset now and
/// then.
fn drawn(random: &mut Random) -> Moving {
    let rate = |random: &mut Random| between(random, 70.0, 120.0);
    let level = |random: &mut Random| between(random, 40.0, 99.0);
    let parameters = Parameters {
        rates: [rate(random), rate(random), rate(random), rate(random)],
        levels: [level(random), level(random), level(random), level(random)],
        rate_scaling: 0.0,
    };
    let (pieces, law) = (drawn_pieces(random), drawn_law(random));
    let before = 1 + random.below(300);
    let held = Instant::at(1000 - before);
    let offset = law.at(pieces[0].key.key).unwrap_or(0.0);
    let mut envelope = Envelope::new(&parameters, offset, held);
    envelope.key_on(held, &parameters, &settings(), RATES_KEY, offset);
    if random.one_in(3) {
        envelope.key_off(
            Instant::at(1000 - before / 2),
            &parameters,
            &settings(),
            RATES_KEY,
            offset,
        );
    }
    while let Some(_end) = envelope.end().filter(|&end| end <= start()) {
        envelope.next(&parameters, &settings(), RATES_KEY, offset);
    }
    let ramp = random.one_in(3).then(|| drawn_ramp(random, &pieces, &law));
    Moving {
        parameters,
        envelope,
        pieces,
        law,
        ramp,
    }
}

/// A still key.
fn still(key: f64) -> Key {
    Key {
        key,
        slope: 0.0,
        glide: 0.0,
        beyond: Key::BEYOND,
        rate: 0.0,
        swing: None,
    }
}

/// A key that goes by k + a·t + b·t², t samples from its piece's start, as an LFO's
/// line whose depth moves too makes it.
fn bent(key: f64, a: f64, b: f64) -> Key {
    Key {
        swing: Some(Swing {
            depth: 1.0,
            depth_slope: b / a,
            shape: Shape::Linear { value: 0.0, slope: a },
        }),
        ..still(key)
    }
}

/// An operator whose key lowers its level by 256 steps a key above key 60, up to
/// 61, and does not below it to 58 (MATH §3.2).
fn lowered(output_level: f64) -> OffsetLaw {
    let side = |depth| Side {
        curve: Curve::NegativeLinear,
        depth,
    };
    OffsetLaw {
        output_level,
        break_point: 39.0,
        left: side(0.0),
        right: side(99.0),
        sensitivity: 0.0,
        velocity: 64.0,
    }
}

#[test]
fn the_search_goes_by_what_holds_from_a_jump_on_and_along_a_ramp_that_goes_alone() {
    let still_from = |start: f64, length: f64, key: Key| KeyPiece {
        start,
        length,
        key,
        jumps: start > 0.0,
    };
    // A level that holds, its key jumping from 57 to 60.5 a quarter through the
    // sample, up from there by a hundredth of a key and down to 60.09: T falls by
    // 352 steps at the jump, by 2.6 more and rises by 105. An end level half-way down
    // the 2.6 is crossed twice, which the 107 at the sample's end and the 353 before
    // the jump, farther from it than T bends, would pass over.
    let held = |rates: [f64; 4], levels: [f64; 4]| Parameters {
        rates,
        levels,
        rate_scaling: 0.0,
    };
    let parameters = held([99.0; 4], [99.0; 4]);
    let on = |parameters: &Parameters, at: Instant| {
        let mut envelope = Envelope::new(parameters, 4000.0, at);
        envelope.key_on(at, parameters, &settings(), RATES_KEY, 4000.0);
        envelope
    };
    let run = |mut envelope: Envelope, parameters: &Parameters| {
        while envelope.end().is_some_and(|end| end <= start()) {
            envelope.next(parameters, &settings(), RATES_KEY, 4000.0);
        }
        envelope
    };
    let jumping = Moving {
        parameters,
        envelope: run(on(&parameters, Instant::at(0)), &parameters),
        pieces: vec![
            still_from(0.0, 0.25, still(57.0)),
            still_from(0.25, 0.75, bent(60.5, 0.2, -1.0)),
        ],
        law: lowered(99.0),
        ramp: None,
    };
    let after = jumping.level(0.25).expect("a level");
    let found = jumping.checked(after - 1.28, &[0.3, 0.35, 0.4], "a level after its key's jump");
    assert_eq!(found, 2, "crossings after the jump");

    // A fall that ends a quarter through the sample, from whose end T jumps by 180
    // steps to an attack's start and rises, while its key takes it down faster and
    // faster: over a level 6 steps above the attack's start and under it again, 64
    // below it at the sample's end, and 186 before the jump.
    let parameters = held([99.0; 4], [99.0, 20.0, 99.0, 0.0]);
    let falls = {
        let mut envelope = on(&parameters, Instant::at(0));
        envelope.next(&parameters, &settings(), RATES_KEY, 4000.0);
        envelope.end().expect("a fall that ends").samples_since(Instant::at(0))
    };
    let keyed = Instant::at(0)
        .after(1000.25 - falls)
        .expect("a key-on before the sample");
    let rising = Moving {
        parameters,
        envelope: run(on(&parameters, keyed), &parameters),
        pieces: vec![still_from(0.0, 1.0, bent(60.05, 0.01, 0.5))],
        law: lowered(99.0),
        ramp: None,
    };
    let end = rising
        .envelope
        .end()
        .expect("an end inside the sample")
        .samples_since(start());
    assert!((end - 0.25).abs() < 1e-9, "{end}");
    let [before, after] = [end - 1e-9, end + 1e-9].map(|at| rising.level(at).expect("a level"));
    assert!(after - before > 100.0, "T from {before} to {after}");
    let found = rising.checked(after + 6.0, &[], "an attack that its key takes down");
    assert_eq!(found, 2, "crossings after the segment's end");

    // An attack far beyond the scale, 1300 steps a sample and slower and slower, down
    // a ramp that goes alone, faster than it is at the sample's end: up through a
    // level and down again, whatever the operator's law gives meanwhile, which is
    // silent, or falls and rises with the key.
    let parameters = held([120.0; 4], [99.0, 99.0, 99.0, 0.0]);
    for (key, output_level) in [(still(90.0), 0.0), (bent(60.05, 0.8, -0.4), 99.0)] {
        let mut alone = Moving {
            parameters,
            envelope: on(&parameters, start()),
            pieces: vec![still_from(0.0, 1.0, key)],
            law: lowered(output_level),
            ramp: Some(OffsetRamp {
                slope: 0.0,
                left: 0.0,
                end: start().after(2.0),
                target: 1000.0,
                silent: true,
            }),
        };
        let rise = |moving: &Moving, at: f64| {
            let [one, other] = [at, at + 1e-3].map(|at| moving.level(at).expect("a level"));
            (other - one) * 1e3
        };
        let fast = rise(&alone, 0.0);
        let slope = 100.0 - fast;
        alone.ramp = alone.ramp.map(|ramp| OffsetRamp {
            slope,
            left: 2.0 * slope,
            ..ramp
        });
        let first = alone.level(0.0).expect("a level");
        let last = alone.level(1.0).expect("a level");
        assert!(
            fast > 1000.0 && last < first - 50.0,
            "{fast} a sample, T from {first} to {last}"
        );
        let found = alone.checked(first + 2.0, &[], "an attack down a ramp that goes alone");
        assert_eq!(found, 2, "crossings along the ramp, {key:?}");
    }
}

/// What the drawn tests of the crossings count.
#[derive(Debug, Default)]
struct Tally {
    /// The crossings of end levels that T takes at instants drawn.
    crossings: usize,
    /// The levels beside an extreme of T that it crosses twice at least.
    near: usize,
    /// The samples in which the operator is silent at some instants alone.
    silent: usize,
    /// Those under a ramp of the offset.
    ramped: usize,
}

impl Tally {
    /// Checks an operator's crossings of end levels that its T takes at instants
    /// drawn within the sample, and of some just above and below its local extremes
    /// between them, one extreme in so many, where it crosses them twice within a
    /// short time ([`Moving::checked`]).
    fn check(&mut self, moving: &Moving, random: &mut Random, share: u64, case: usize) {
        self.ramped += usize::from(moving.ramp.is_some());
        let values: Vec<Option<f64>> = (0..=400).map(|index| moving.level(f64::from(index) / 400.0)).collect();
        self.silent += usize::from(values.iter().any(Option::is_none) && values.iter().any(Option::is_some));
        for _ in 0..4 {
            if let Some(level) = values[random.index(values.len())] {
                self.crossings += moving.checked(level + 1e-3, &[], &format!("case {case}"));
            }
        }
        for index in 1..values.len() - 1 {
            let [Some(before), Some(there), Some(after)] = [values[index - 1], values[index], values[index + 1]] else {
                continue;
            };
            let (peak, trough) = (there > before && there > after, there < before && there < after);
            if !(peak || trough) || !random.one_in(share) {
                continue;
            }
            // The extreme between the three, by thirds.
            let (mut a, mut b) = (count(index - 1) / 400.0, count(index + 1) / 400.0);
            for _ in 0..80 {
                let (one, other) = ((2.0 * a + b) / 3.0, (a + 2.0 * b) / 3.0);
                let [first, second] = [one, other].map(|at| moving.level(at).unwrap_or(f64::MIN));
                if (first < second) == peak {
                    a = one;
                } else {
                    b = other;
                }
            }
            let at = f64::midpoint(a, b);
            let Some(extreme) = moving.level(at) else {
                continue;
            };
            for away in [1.0, 1e-1, 1e-3, 1e-5] {
                let level = if peak { extreme - away } else { extreme + away };
                let found = moving.checked(level, &[at], &format!("case {case} about {at}, {away} away"));
                self.near += usize::from(found >= 2);
            }
        }
    }
}

#[test]
fn an_operator_crosses_its_end_level_as_its_key_moves_its_offset() {
    // Operators of every kind, drawn (MATH §4.6, §10.10).
    let mut random = Random(0x6372_6f73_7365);
    let mut tally = Tally::default();
    for case in 0..900 {
        let moving = drawn(&mut random);
        tally.check(&moving, &mut random, 4, case);
    }
    println!("{tally:?}");
    assert!(
        tally.crossings > 3000 && tally.near > 700 && tally.silent > 50 && tally.ramped > 200,
        "{tally:?}"
    );
}

#[test]
fn an_operator_about_silence_crosses_its_end_level_as_its_key_moves_its_offset() {
    // Attacks far beyond the scale of operators that their keys hold about silence
    // for the whole sample (MATH §3.2), λ from 0.2 to 1.2 at its start and moving by
    // up to 1.5 with a bend, a ramp of the offset beside it now and then: T climbs
    // by hundreds of steps a sample while its logarithm falls, faster and faster as
    // λ nears 0, and rises where λ does.
    let mut random = Random(0x6661_696e_7421);
    let mut tally = Tally::default();
    // s(2.5) is 11, and λ 4 at key 60 and 8 less at key 61.
    let law = lowered(2.5);
    for case in 0..900 {
        let rate = between(&mut random, 88.0, 125.0);
        let parameters = Parameters {
            rates: [rate; 4],
            levels: [99.0, 99.0, 99.0, 0.0],
            rate_scaling: 0.0,
        };
        let held = Instant::at(1000 - random.below(3));
        let mut envelope = Envelope::new(&parameters, 4000.0, held);
        envelope.key_on(held, &parameters, &settings(), RATES_KEY, 4000.0);
        while envelope.end().is_some_and(|end| end <= start()) {
            envelope.next(&parameters, &settings(), RATES_KEY, 4000.0);
        }
        let (first, slope, bend) = (
            between(&mut random, 0.2, 1.2),
            between(&mut random, -1.5, 0.5),
            between(&mut random, -0.5, 0.5),
        );
        let pieces = vec![KeyPiece {
            start: 0.0,
            length: 1.0,
            key: bent(60.0 + (4.0 - first) / 8.0, -slope / 8.0, -bend / 8.0),
            jumps: false,
        }];
        let ramp = random.one_in(3).then(|| drawn_ramp(&mut random, &pieces, &law));
        let moving = Moving {
            parameters,
            envelope,
            pieces,
            law,
            ramp,
        };
        tally.check(&moving, &mut random, 1, case);
    }
    println!("{tally:?}");
    assert!(
        tally.crossings > 2000 && tally.near > 500 && tally.silent > 200 && tally.ramped > 200,
        "{tally:?}"
    );
}
