// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The operator envelope (docs/MATH.md §4) against the scenarios that
//! `scripts/envelope_references.py` ran in exact arithmetic
//! (`tests/data/envelope.txt`): at every event, end of a segment and level of
//! a scenario, in the order of its time, the envelope's ends at their instants
//! and its levels within the bounds of their errors that the script followed
//! from those that the engine's functions document; the form in which its level goes on
//! from an instant, whose value is the level, up to the next change of form, where a fall or an
//! attack reaches its target and where an attack passes its knee, at their instants; the values
//! that the envelope gives exactly; and an envelope that passes its ends at the places of a quantum
//! as one that ends its segments at their instants.

mod common;

use common::near;
use keptone_engine::eg::RateLaw;
use keptone_engine::eg::envelope::{Envelope, Going, Parameters, Settings, Stage};
use keptone_engine::time::{Instant, Quantum};
use keptone_math::{MinMax, exp2};

/// The bounds below are first order in u; their terms of the order of u² are
/// far below this share of them.
const SECOND_ORDER: f64 = 1.0 + 1e-6;

/// A whole sample of the references, which they write as a binary64, as a
/// count.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁵³) converts exactly"
)]
fn sample(value: f64) -> u64 {
    assert!(
        (0.0..9_007_199_254_740_992.0).contains(&value) && value.fract() == 0.0,
        "a whole sample: {value}"
    );
    value as u64
}

/// A count of samples below 2⁵³ as a binary64, exactly.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count below 2⁵³ converts exactly"
)]
fn count(value: u64) -> f64 {
    value as f64
}

/// The time of an instant in samples, n + η.
fn time(instant: Instant) -> f64 {
    count(instant.sample()) + instant.fraction()
}

/// The lines of a script's scenarios: each a word and its numbers.
fn lines(data: &str) -> Vec<(String, Vec<f64>)> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    data.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split(' ');
            let word = words.next().expect("a word").to_owned();
            (word, words.map(number).collect())
        })
        .collect()
}

/// An envelope's parameters from nine numbers: R1 to R4, L1 to L4 and KRS.
fn parameters(x: &[f64]) -> Parameters {
    Parameters {
        rates: [x[0], x[1], x[2], x[3]],
        levels: [x[4], x[5], x[6], x[7]],
        rate_scaling: x[8],
    }
}

/// A scenario's state as the test drives it.
struct Run {
    envelope: Envelope,
    settings: Settings,
    parameters: Parameters,
    key: f64,
    offset: f64,
    /// The instant up to which its changes of form have been compared.
    checked: Instant,
    /// Those that the references give after it, each one's instant.
    pending: Vec<Vec<f64>>,
}

/// Asserts that an instant lies within the bound of the references' exact one,
/// given as its high and low parts and its bound; its error over its bound.
fn instant_within(at: Instant, x: &[f64], what: &str) -> f64 {
    // n − hi is exact where the two are close (Sterbenz), so that the fraction
    // meets the difference unrounded by n's magnitude.
    let error = (((count(at.sample()) - x[0]) + at.fraction()) - x[1]).abs();
    let limit = x[2] * SECOND_ORDER;
    assert!(
        error <= limit,
        "{what} at {}, exactly {}: {error:e} > {limit:e}",
        time(at),
        x[0]
    );
    if limit > 0.0 { error / limit } else { 0.0 }
}

/// The level that a form gives at a progress, the envelope's own part of it.
fn level_of(going: Going, progress: f64) -> Option<f64> {
    match going {
        Going::Still(level) => level,
        Going::Line { level, up: true } => Some(level + progress),
        Going::Line { level, up: false } => Some(level - progress),
        Going::Curve { top, distance } => Some(top - distance * exp2(-progress / (256.0 * core::f64::consts::LN_2))),
    }
}

impl Run {
    /// Asserts an end that the references give, numbers after its word, and starts what
    /// follows it: the changes of form before it and its instant; the error of its instant over
    /// its bound.
    fn end_within(&mut self, x: &[f64]) -> f64 {
        let end = self.envelope.end().expect("an end that the references have");
        self.changes_up_to(end);
        let segment = u8::try_from(sample(x[0])).expect("a segment");
        assert_eq!(self.envelope.stage(), Stage::Segment(segment));
        let error = instant_within(end, &x[1..4], &format!("end of segment {segment}"));
        assert!(
            self.envelope
                .next(&self.parameters, &self.settings, self.key, self.offset)
        );
        self.checked = end;
        error
    }

    /// Asserts that the form of the envelope's level changes after the instant compared last and
    /// up to another where the references say, but at its segment's end; the worst error over its
    /// bound, and how many there were.
    fn changes_up_to(&mut self, until: Instant) -> (f64, usize) {
        let (mut worst, mut at) = (0.0_f64, self.checked);
        for x in &self.pending {
            let (_, progress, next) = self.envelope.going(at);
            let next = next.unwrap_or_else(|| panic!("a change of form after {}", time(at)));
            at = at.after((next - progress) / self.envelope.step()).expect("an instant");
            worst = worst.at_least(instant_within(at, x, "a change of form"));
        }
        // Another lies beyond the instant, or is the segment's end there.
        let (_, progress, next) = self.envelope.going(at);
        let next = next.and_then(|next| at.after((next - progress) / self.envelope.step()));
        let (left, last) = (next.map(time), time(until));
        assert!(
            left.is_none_or(|next| next >= last - 1e-6),
            "a change of form at {left:?}, before {last}"
        );
        self.checked = until;
        (worst, self.pending.drain(..).count())
    }

    /// Asserts the envelope's level at a sample, none where the references have it silent and else
    /// within their bound, and that the form in which it goes on from there gives that level; its
    /// error over its bound.
    fn level_within(&self, at: u64, silent: bool, x: &[f64]) -> f64 {
        self.nothing_ends(at, true);
        let level = self.envelope.level(Instant::at(at), self.offset);
        let (going, progress, _) = self.envelope.going(Instant::at(at));
        let formed = level_of(going, progress).map(|level| level + self.offset);
        if silent {
            assert_eq!((level, formed), (None, None), "silent at {at}");
            return 0.0;
        }
        let level = level.expect("a level that the references have");
        let error = ((level - x[1]) - x[2]).abs();
        let limit = x[3] * SECOND_ORDER;
        assert!(
            error <= limit,
            "level at {at}: {level}, exactly {}: {error:e} > {limit:e}",
            x[1]
        );
        // Of the same progress, some roundings of numbers up to 4096 apart.
        let formed = formed.expect("a form that sounds");
        let apart = (formed - level).abs();
        assert!(
            apart <= 1e-11 + 16.0 * f64::EPSILON * level.abs(),
            "at {at}: {formed}, not {level}"
        );
        if limit > 0.0 { error / limit } else { 0.0 }
    }

    /// Asserts that the envelope has no end before a sample, or at it too, which
    /// the references would have ended before the events or the level there.
    fn nothing_ends(&self, at: u64, at_it_too: bool) {
        if let Some(end) = self.envelope.end() {
            let pending = if at_it_too {
                end <= Instant::at(at)
            } else {
                end < Instant::at(at)
            };
            assert!(!pending, "an end at {} by {at}", time(end));
        }
    }
}

#[test]
fn the_envelope_runs_its_scenarios_as_the_references_do() {
    let (mut scenarios, mut ends, mut levels, mut changes, mut worst) = (0, 0, 0, 0, [0.0_f64; 2]);
    let mut run: Option<Run> = None;
    for (word, x) in lines(include_str!("data/envelope.txt")) {
        if word == "scenario" {
            assert!(run.is_none_or(|last| last.pending.is_empty()), "a change not compared");
            let settings = Settings {
                sample_rate: x[0],
                clock_hz: x[1],
                rate_law: if x[2] > 0.0 { RateLaw::Exponential } else { RateLaw::Dx7 },
                attack_jump: x[3] > 0.0,
                waits: x[4] > 0.0,
            };
            let parameters = parameters(&x[5..14]);
            let (key, offset) = (x[14], x[15]);
            let envelope = Envelope::new(&parameters, offset, Instant::at(0));
            run = Some(Run {
                envelope,
                settings,
                parameters,
                key,
                offset,
                checked: Instant::at(0),
                pending: Vec::new(),
            });
            scenarios += 1;
            continue;
        }
        let state = run.as_mut().expect("a scenario first");
        match word.as_str() {
            "corner" => state.pending.push(x),
            "end" => {
                changes += state.pending.len();
                worst[0] = worst[0].at_least(state.end_within(&x));
                ends += 1;
            }
            "key_on" | "key_off" | "offset" | "change" => {
                let at = sample(x[0]);
                state.nothing_ends(at, false);
                let (error, found) = state.changes_up_to(Instant::at(at));
                (worst[0], changes) = (worst[0].at_least(error), changes + found);
                let instant = Instant::at(at);
                match word.as_str() {
                    "key_on" => {
                        state
                            .envelope
                            .key_on(instant, &state.parameters, &state.settings, state.key, state.offset);
                    }
                    "key_off" => {
                        state
                            .envelope
                            .key_off(instant, &state.parameters, &state.settings, state.key, state.offset);
                    }
                    "offset" => state.offset = x[1],
                    _ => {
                        state.parameters = parameters(&x[1..10]);
                        state.key = x[10];
                        state
                            .envelope
                            .change(instant, &state.parameters, &state.settings, state.key);
                    }
                }
            }
            "level" | "silent" => {
                let (error, found) = state.changes_up_to(Instant::at(sample(x[0])));
                (worst[0], changes) = (worst[0].at_least(error), changes + found);
                worst[1] = worst[1].at_least(state.level_within(sample(x[0]), word == "silent", &x));
                levels += 1;
            }
            other => panic!("a line of {other}"),
        }
    }
    assert!(run.is_some_and(|last| last.pending.is_empty()), "a change left");
    assert!(
        scenarios >= 100 && ends > 200 && levels > 1000 && changes > 50,
        "{scenarios} scenarios, {ends} ends, {levels} levels, {changes} changes"
    );
    println!(
        "{scenarios} scenarios: {ends} ends and {changes} changes of form within pieces, the worst error {:.3} of its \
         bound; {levels} levels, {:.3}",
        worst[0], worst[1]
    );
}

/// An envelope that passes its ends at places of a quantum, each at once where its progress has
/// come to it, goes on as one whose segments end at their instants, as far as the places of a
/// quantum lie apart.
#[test]
fn an_envelope_passes_its_ends_at_the_places_of_a_quantum() {
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [99.0, 95.0, 90.0, 50.0],
        levels: [99.0, 80.0, 95.0, 0.0],
        rate_scaling: 0.0,
    };
    let offset = 4064.0;
    let start = Envelope::new(&parameters, offset, Instant::at(0));
    let (mut placed, mut exact) = (start, start);
    for envelope in [&mut placed, &mut exact] {
        envelope.key_on(Instant::at(5), &parameters, &settings, 60.0, offset);
    }
    let mut ends = 0;
    for first in (0..4096).step_by(16) {
        let quantum = Quantum::of(first);
        let mut place = 0.0;
        while let Some(end) = exact.end().filter(|&end| quantum.place(end) < Quantum::END) {
            place = quantum.place(end).at_least(place);
            // Not before it.
            let before = quantum.at((place - 1e-6).at_least(0.0));
            assert!(!placed.clone().pass(before, &parameters, &settings, 60.0, || offset) || place < 1e-6);
            assert!(placed.pass(quantum.at(place), &parameters, &settings, 60.0, || offset));
            assert!(exact.next(&parameters, &settings, 60.0, offset));
            assert_eq!(placed.stage(), exact.stage());
            ends += 1;
        }
        let there = quantum.at(Quantum::END);
        let levels = [&placed, &exact].map(|envelope| envelope.level(there, offset).expect("a level"));
        // Ends moved by up to a place, 2⁻⁴⁹ samples, each, at speeds up to 2¹⁵ steps a sample.
        assert!((levels[0] - levels[1]).abs() <= 1e-9, "{first}: {levels:?}");
    }
    assert_eq!(ends, 3);
    assert_eq!(placed.stage(), Stage::Held);
}

#[test]
fn instants_count_their_samples() {
    let start = Instant::new(10, 0.25).expect("a fraction below 1");
    assert_eq!(Instant::new(10, 1.0), None);
    assert_eq!(start.after(2.5), Instant::new(12, 0.75));
    assert_eq!(start.after(0.75), Some(Instant::at(11)));
    assert_eq!(start.after(-3.0), Some(start));
    assert_eq!(Instant::at(12).samples_since(start), 1.75);
    // Of the host's samples, one by itself and eight in one.
    assert_eq!(Instant::of(37, 1), Instant::at(37));
    assert_eq!(Some(Instant::of(37, 8)), Instant::new(4, 0.625));
    assert_eq!(Instant::of(40, 8), Instant::at(5));
    assert_eq!(start.samples_since(Instant::at(12)), -1.75);
    assert_eq!(start.after(f64::INFINITY), None);
    assert_eq!(Instant::at(u64::MAX).after(1.0), None);
    assert!(Instant::at(3) < Instant::new(3, 0.5).expect("a fraction below 1"));
    assert!(Instant::new(3, 0.5).expect("a fraction below 1") < Instant::at(4));
}

#[test]
fn the_envelope_gives_these_exactly() {
    use keptone_engine::eg::{END, FLOOR, JUMP, WAIT, rate, speed};
    assert_eq!(FLOOR, 16.0);
    // 320 dB below the level of unity gain, 3584: 16/log₁₀ 2 octaves of 256 steps.
    assert!((END + 10_022.617_476_658_637).abs() <= 1e-11, "{END}");
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [99.0, 40.0, 40.0, 60.0],
        levels: [99.0, 99.0, 99.0, 0.0],
        rate_scaling: 0.0,
    };
    // A voice that has had no note rests at L4's level, −∞ for L4 = 0.
    let mut envelope = Envelope::new(&parameters, 4064.0, Instant::at(0));
    assert_eq!(envelope.stage(), Stage::Resting);
    assert_eq!(envelope.end(), None);
    assert_eq!(envelope.level(Instant::at(0), 4064.0), None);
    // A key-on rises from the floor, jumping to 1716; a change of the offset
    // moves the level by its difference.
    envelope.key_on(Instant::at(0), &parameters, &settings, 60.0, 4064.0);
    assert_eq!(envelope.stage(), Stage::Segment(0));
    assert_eq!(envelope.level(Instant::at(0), 4064.0), Some(JUMP));
    assert_eq!(envelope.level(Instant::at(0), 4164.0), Some(JUMP + 100.0));
    // Segment 0 reaches full scale, 3840, and segment 1, which does not move,
    // waits 480 steps of its progress at its speed.
    let end = envelope.end().expect("segment 0 ends");
    envelope.next(&parameters, &settings, 60.0, 4064.0);
    assert_eq!(envelope.stage(), Stage::Segment(1));
    assert_eq!(envelope.level(end, 4064.0), Some(3840.0));
    let step = speed(rate(40.0, 0.0, 60.0), 49_096.0, RateLaw::Dx7) / 48_000.0;
    let wait = envelope.end().expect("segment 1 ends").samples_since(end);
    assert!((wait - WAIT / step).abs() <= 1e-9 * wait, "a wait of {wait} samples");
    // A key-off ends the wait: segment 3 falls from 3840 at its own speed, and
    // a second key-off changes nothing.
    envelope.key_off(Instant::at(7000), &parameters, &settings, 60.0, 4064.0);
    assert_eq!(envelope.stage(), Stage::Segment(3));
    let release = envelope;
    envelope.key_off(Instant::at(8000), &parameters, &settings, 60.0, 4064.0);
    assert_eq!(envelope, release);
    assert_eq!(envelope.level(Instant::at(7000), 4064.0), Some(3840.0));
    // It ends where the DX7's level reaches its floor, 3824 steps below, and
    // rests there, its own level falling on toward −∞.
    let end = envelope.end().expect("segment 3 ends");
    envelope.next(&parameters, &settings, 60.0, 4064.0);
    assert_eq!(envelope.stage(), Stage::Resting);
    let level = envelope.level(end, 4064.0).expect("a level");
    assert!((level - FLOOR).abs() <= 1e-9, "{level}");
    let later = envelope.level(Instant::at(1_000_000), 4064.0).expect("a level");
    assert!(later < -100_000.0, "{later}");
}

/// The envelope's own part of T, E − 4256, `samples` after a level at which it moves so far
/// a sample toward another.
fn toward(from: f64, to: f64, step: f64, samples: f64) -> f64 {
    let moved = step * samples;
    if to > from {
        (from + moved).at_most(to)
    } else {
        (from - moved).at_least(to)
    }
}

/// An offset, the envelope's own level there by the samples since its key-on, and the samples
/// at which its segments end, the last's since its key-off.
type Case<'a> = (f64, &'a dyn Fn(f64) -> f64, [f64; 4]);

#[test]
fn an_offset_however_large_takes_nothing_from_the_envelope_s_own_level() {
    // Segments that start at an offset far beyond the scales, and T at an ordinary one, as a
    // change of the output level back to its scale leaves it (MATH §4.7): the envelope's own
    // part of T and its ends are those that its laws give, whatever the offset was. The
    // rates' speeds are 1 and 1/16 of a step a sample.
    let settings = Settings {
        sample_rate: 65_536.0,
        clock_hz: 65_536.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [75.0, 50.0, 75.0, 50.0],
        levels: [99.0, 60.0, 80.0, 50.0],
        rate_scaling: 0.0,
    };
    let (slow, released) = (1.0 / 16.0, 30_000_u64);
    // E(L) − 4256 of the levels 99, 60, 80 and 50.
    let [first, second, third, last] = [4032.0, 2816.0, 3456.0, 2496.0].map(|level| level - 4256.0);
    for magnitude in [70_000.0, 1e6, 1e12, 1e18, 1e40, 1e300] {
        // Far above the knee an attack climbs as its progress does. Far below the floor the DX7
        // sees no level move: each segment waits 480 steps, a twentieth of that in segment 0,
        // while the level itself takes a target above it at once and falls to one below it.
        let above = |samples: f64| match samples {
            n if n < 1536.0 => toward(last, first, 1.0, n),
            n if n < 20_992.0 => toward(first, second, slow, n - 1536.0),
            n => toward(second, third, 1.0, n - 20_992.0),
        };
        let below = |samples: f64| match samples {
            n if n < 24.0 => first,
            n if n < 7704.0 => toward(first, second, slow, n - 24.0),
            n => toward(first - 480.0, third, 1.0, n - 7704.0),
        };
        let cases: [Case; 2] = [
            (magnitude, &above, [1536.0, 20_992.0, 21_632.0, 15_360.0]),
            (-magnitude, &below, [24.0, 7704.0, 8184.0, 7680.0]),
        ];
        for (offset, own, ends) in cases {
            let mut envelope = Envelope::new(&parameters, offset, Instant::at(0));
            envelope.key_on(Instant::at(0), &parameters, &settings, 60.0, offset);
            let mut ended = Vec::new();
            for n in (0..50_000)
                .step_by(97)
                .chain([released])
                .collect::<std::collections::BTreeSet<u64>>()
            {
                let at = Instant::at(n);
                while let Some(end) = envelope.end().filter(|&end| end <= at) {
                    envelope.next(&parameters, &settings, 60.0, offset);
                    ended.push(time(end));
                }
                if n == released {
                    envelope.key_off(at, &parameters, &settings, 60.0, offset);
                }
                let expected = if n < released {
                    own(count(n))
                } else {
                    toward(third, last, slow, count(n - released))
                };
                let level = envelope.level(at, 3000.5).expect("a level");
                let bound = 4.0 * f64::EPSILON * (expected.abs() + 3000.5);
                assert!(
                    (level - (expected + 3000.5)).abs() <= bound,
                    "{offset:e}, sample {n}: {level}, not {}",
                    expected + 3000.5
                );
            }
            let ends = [ends[0], ends[1], ends[2], count(released) + ends[3]];
            assert_eq!(ended.len(), 4, "{offset:e}: {ended:?}");
            for (got, expected) in ended.iter().zip(ends) {
                assert!((got - expected).abs() <= 1e-9, "{offset:e}: {ended:?}, not {ends:?}");
            }
        }
    }
}

#[test]
fn an_end_gives_the_level_on_either_side_of_it() {
    // A segment's end gives T just before it and just after (MATH §4.5): where the next segment rises from below 1716, the jump of §4.3
    // between them; where it falls, and where segment 2 ends into the hold,
    // the same level; and nothing while it holds.
    use keptone_engine::eg::JUMP;
    use keptone_engine::level::{envelope as envelope_level, total};
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [99.0, 70.0, 60.0, 50.0],
        levels: [99.0, 20.0, 99.0, 0.0],
        rate_scaling: 0.0,
    };
    let offset = 4064.0;
    let target = |level: f64| envelope_level(level).map(|envelope| total(envelope, offset));
    let mut envelope = Envelope::new(&parameters, offset, Instant::at(0));
    envelope.key_on(Instant::at(0), &parameters, &settings, 60.0, offset);
    // Segment 0 reaches full scale, and segment 1 falls from there.
    let mut end = |stage| {
        let at = envelope.end().expect("a segment that ends");
        let before = envelope.level(at, offset);
        assert!(envelope.next(&parameters, &settings, 60.0, offset));
        assert_eq!(envelope.stage(), stage);
        (before, envelope.level(at, offset))
    };
    let agree = |given: Option<f64>, expected: Option<f64>| {
        let pair = given.zip(expected);
        assert!(
            pair.is_some_and(|(given, expected)| near(given, expected, 64.0)),
            "{given:?}, not {expected:?}"
        );
    };
    let (before, after) = end(Stage::Segment(1));
    agree(before, target(99.0));
    agree(after, target(99.0));
    // Segment 1 falls to L2's level, below 1716, and segment 2 rises from there, jumping to 1716.
    let (before, after) = end(Stage::Segment(2));
    let low = target(20.0).expect("a level");
    assert!(low < JUMP, "{low}");
    agree(before, Some(low));
    agree(after, Some(JUMP));
    // Segment 2 ends into the hold, where the level goes on as it was, and which does not end.
    let (before, after) = end(Stage::Held);
    agree(before, target(99.0));
    agree(after, target(99.0));
    assert_eq!(envelope.end(), None);
    assert!(!envelope.next(&parameters, &settings, 60.0, offset));
}
