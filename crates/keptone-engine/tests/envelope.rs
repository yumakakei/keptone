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
//! from those that the engine's functions document, and at each level its jet,
//! its value the level itself and its slope and curvature in time on the side
//! after the sample within the bounds that the script gives them (§10.10);
//! the corners of its level, each end's and those within its pieces of law up
//! to each of these, where a fall or an attack reaches its target and where
//! an attack passes its knee, at their instants and with T on either side
//! within the bounds of the script (§10.10); where its level crosses an end
//! level (§4.6), its offset holding still or ramped as a change ramps it
//! (§4.7), against those that `scripts/crossing_references.py` found
//! (`tests/data/crossing.txt`), and that each is found once however near a
//! ramp's end it lies; the corners of its level inside samples over which its
//! rates' key moves with a pitch envelope and a glide (§4.7), where its speed or
//! the speed's slope changes among them, against those that
//! `scripts/bend_references.py` found (`tests/data/bend.txt`), and between them
//! its level and its slope as the integrals of its jets, so that none is
//! missed; the values that the envelope gives exactly; and the levels that an
//! end gives on either side of it, which a kernel's jumps take (§10.9).

mod common;

use core::f64::consts::LOG2_10;
use std::collections::VecDeque;

use common::{Offset, Ramped, Random, levels_near, near, pitch_rate};
use keptone_engine::eg::envelope::{CORNERS, Corner, Cut, Envelope, Parameters, Settings, Stage};
use keptone_engine::eg::{RateLaw, rate, speed};
use keptone_engine::jet::Jet;
use keptone_engine::peg::{self, PitchEnvelope};
use keptone_engine::pieces::{Keys, Portamento, advance};
use keptone_engine::pitch::phase::gauss_instants;
use keptone_engine::portamento::{self, Glide, Glissando, Unit};
use keptone_engine::time::Instant;
use keptone_math::quadrature::Rule;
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
    /// The instant up to which its corners have been compared.
    checked: Instant,
    /// The corners that the references give after it, each line's numbers.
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

/// Asserts that a side of a corner is the references', ten numbers: 1 and T, its
/// slope and its curvature, each as its high and low parts and its bound; or 0
/// where it is silent. Its worst error over its bound.
fn side_within(got: Option<Jet>, x: &[f64], what: &str) -> f64 {
    if x[0] == 0.0 {
        assert_eq!(got, None, "{what}: silent");
        return 0.0;
    }
    let jet = got.unwrap_or_else(|| panic!("{what}: a level"));
    let mut worst = 0.0_f64;
    for (name, value, at) in [
        ("T", jet.value, 1),
        ("slope", jet.slope, 4),
        ("curvature", jet.curvature, 7),
    ] {
        let (high, low, bound) = (x[at], x[at + 1], x[at + 2]);
        let error = ((value - high) - low).abs();
        let limit = bound * SECOND_ORDER;
        assert!(
            error <= limit,
            "{what}, {name}: {value:e}, exactly {high:e}: {error:e} > {limit:e}"
        );
        if limit > 0.0 {
            worst = worst.at_least(error / limit);
        }
    }
    worst
}

/// Asserts that a corner is the references', a line's numbers after its word:
/// its instant, then T before and after it; its worst error over its bound.
fn corner_within(corner: &Corner, x: &[f64], what: &str) -> f64 {
    instant_within(corner.at, &x[0..3], what)
        .at_least(side_within(corner.before, &x[3..13], &format!("{what}, before")))
        .at_least(side_within(corner.after, &x[13..23], &format!("{what}, after")))
}

/// What the corners compared add up to: how many are arrivals and knees, and
/// the worst error of theirs and the ends' sides over its bound.
#[derive(Default)]
struct Tally {
    corners: [usize; 2],
    worst: f64,
}

impl Tally {
    /// Adds a comparison's worst error and its counts.
    fn add(&mut self, (worst, found): (f64, [usize; 2])) {
        self.worst = self.worst.at_least(worst);
        self.corners = [self.corners[0] + found[0], self.corners[1] + found[1]];
    }
}

impl Run {
    /// Asserts an end that the references give, numbers after its word: the
    /// corners before it, its instant, and its two sides; the error of its
    /// instant over its bound.
    fn end_within(&mut self, x: &[f64], tally: &mut Tally) -> f64 {
        let end = self.envelope.end().expect("an end that the references have");
        tally.add(self.corners_up_to(end));
        let segment = u8::try_from(sample(x[0])).expect("a segment");
        assert_eq!(self.envelope.stage(), Stage::Segment(segment));
        let what = format!("end of segment {segment}");
        let error = instant_within(end, &x[1..4], &what);
        let corner = self
            .envelope
            .next_corner(&self.parameters, &self.settings, self.key, self.offset)
            .expect("the end's corner");
        assert_eq!(corner.at, end);
        tally.add((corner_within(&corner, &x[1..24], &what), [0, 0]));
        self.checked = end;
        error
    }

    /// Asserts that the corners of the envelope's piece of law after the
    /// instant compared last and up to another are those that the references
    /// give there; their worst error over its bound, and how many are
    /// arrivals, the slope 0 after them, and knees, the slope the same on
    /// either side.
    fn corners_up_to(&mut self, until: Instant) -> (f64, [usize; 2]) {
        let mut found = Vec::new();
        let offset = self.offset;
        self.envelope
            .inside(self.checked, until, |_| Some(offset), None, |corner| found.push(corner));
        assert_eq!(
            found.len(),
            self.pending.len(),
            "corners up to {}: {found:?}",
            time(until)
        );
        let mut kinds = [0, 0];
        let mut worst = 0.0_f64;
        for (corner, x) in found.iter().zip(&self.pending) {
            worst = worst.at_least(corner_within(corner, x, &format!("a corner at {}", time(corner.at))));
            let (Some(before), Some(after)) = (corner.before, corner.after) else {
                continue;
            };
            if after.slope == 0.0 {
                kinds[0] += 1;
            } else if near(before.slope, after.slope, 64.0) {
                kinds[1] += 1;
            }
        }
        self.pending.clear();
        self.checked = until;
        (worst, kinds)
    }

    /// Asserts the envelope's level at a sample, none where the references have
    /// it silent and else within their bound, and there its jet
    /// ([`Run::jet_within`]); the worst of the level's error and of the jet's
    /// over their bounds.
    fn level_within(&self, at: u64, silent: bool, x: &[f64]) -> (f64, f64) {
        self.nothing_ends(at, true);
        let level = self.envelope.level(Instant::at(at), self.offset);
        if silent {
            assert_eq!(level, None, "silent at {at}");
            return (0.0, 0.0);
        }
        let level = level.expect("a level that the references have");
        let error = ((level - x[1]) - x[2]).abs();
        let limit = x[3] * SECOND_ORDER;
        assert!(
            error <= limit,
            "level at {at}: {level}, exactly {}: {error:e} > {limit:e}",
            x[1]
        );
        let ratio = if limit > 0.0 { error / limit } else { 0.0 };
        (ratio, self.jet_within(at, level, &x[4..10]))
    }

    /// Asserts that the envelope's jet at a sample has the level as its value,
    /// and its slope and curvature within the bounds of the
    /// references, each given as its high and low parts and its bound; the
    /// worst of their errors over their bounds.
    fn jet_within(&self, at: u64, level: f64, x: &[f64]) -> f64 {
        let jet = self
            .envelope
            .jet(Instant::at(at), self.offset)
            .expect("a jet where there is a level");
        // The level's own roundings, in steps, some of them of up to 4096.
        let apart = (jet.value - level).abs();
        assert!(
            apart <= 8.0 * f64::EPSILON * level.abs().at_least(4096.0),
            "the jet's value at {at}"
        );
        let mut worst = 0.0_f64;
        for (name, got, (high, low, bound)) in [
            ("slope", jet.slope, (x[0], x[1], x[2])),
            ("curvature", jet.curvature, (x[3], x[4], x[5])),
        ] {
            let error = ((got - high) - low).abs();
            let limit = bound * SECOND_ORDER;
            assert!(
                error <= limit,
                "{name} at {at}: {got:e}, exactly {high:e}: {error:e} > {limit:e}"
            );
            if limit > 0.0 {
                worst = worst.at_least(error / limit);
            }
        }
        worst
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
    let (mut scenarios, mut ends, mut levels, mut worst, mut jets_worst) = (0, 0, 0, 0.0_f64, 0.0_f64);
    let mut tally = Tally::default();
    let mut run: Option<Run> = None;
    for (word, x) in lines(include_str!("data/envelope.txt")) {
        if word == "scenario" {
            if let Some(last) = &run {
                assert!(
                    last.pending.is_empty(),
                    "corners that the scenario's end has not compared"
                );
            }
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
                worst = worst.at_least(state.end_within(&x, &mut tally));
                ends += 1;
            }
            "key_on" | "key_off" | "offset" | "change" => {
                let at = sample(x[0]);
                state.nothing_ends(at, false);
                tally.add(state.corners_up_to(Instant::at(at)));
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
                tally.add(state.corners_up_to(Instant::at(sample(x[0]))));
                let (level, jet) = state.level_within(sample(x[0]), word == "silent", &x);
                worst = worst.at_least(level);
                jets_worst = jets_worst.at_least(jet);
                levels += 1;
            }
            other => panic!("a line of {other}"),
        }
    }
    assert!(run.is_some_and(|last| last.pending.is_empty()), "corners left");
    assert!(
        scenarios >= 100 && ends > 200 && levels > 1000 && tally.corners[0] > 50 && tally.corners[1] > 0,
        "{scenarios} scenarios, {ends} ends, {levels} levels, corners {:?}",
        tally.corners
    );
    println!(
        "{scenarios} scenarios: {ends} ends, {} arrivals and {} knees within pieces, {levels} levels, the worst \
         error {worst:.3} of its bound, the jets' {jets_worst:.3}, the corners' and the ends' sides' \
         {:.3}",
        tally.corners[0], tally.corners[1], tally.worst
    );
}

#[test]
fn instants_count_their_samples() {
    let start = Instant::new(10, 0.25).expect("a fraction below 1");
    assert_eq!(Instant::new(10, 1.0), None);
    assert_eq!(start.after(2.5), Instant::new(12, 0.75));
    assert_eq!(start.after(0.75), Some(Instant::at(11)));
    assert_eq!(start.after(-3.0), Some(start));
    assert_eq!(Instant::at(12).samples_since(start), 1.75);
    assert_eq!(start.samples_since(Instant::at(12)), -1.75);
    assert_eq!(start.after(f64::INFINITY), None);
    assert_eq!(Instant::at(u64::MAX).after(1.0), None);
    assert!(Instant::at(3) < Instant::new(3, 0.5).expect("a fraction below 1"));
    assert!(Instant::new(3, 0.5).expect("a fraction below 1") < Instant::at(4));
}

#[test]
fn the_envelope_gives_these_exactly() {
    use keptone_engine::eg::{FLOOR, JUMP, WAIT, end_level, rate, speed};
    assert_eq!(FLOOR, 16.0);
    assert!((end_level(-200.0) + 4_920.135_922_911_648).abs() <= 1e-11);
    // At 0 dB the level of unity gain; beyond binary64, its largest number.
    assert_eq!(end_level(0.0), 3584.0);
    assert_eq!(end_level(f64::MAX), f64::MAX);
    assert_eq!(end_level(f64::MIN), -f64::MAX);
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
    // A segment's end gives T just before it and just after (MATH §4.5,
    // §10.9): where the next segment rises from below 1716, the jump of §4.3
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
    let first = envelope
        .next(&parameters, &settings, 60.0, offset)
        .expect("segment 0 ends");
    assert_eq!(first.before, target(99.0));
    assert_eq!(first.after, first.before);
    // Segment 1 falls to L2's level, below 1716, and segment 2 rises from
    // there, jumping to 1716.
    let second = envelope
        .next(&parameters, &settings, 60.0, offset)
        .expect("segment 1 ends");
    let low = target(20.0).expect("a level");
    assert!(low < JUMP, "{low}");
    assert_eq!(second.before, Some(low));
    assert_eq!(second.after, Some(JUMP));
    assert_eq!(envelope.level(second.at, offset), Some(JUMP));
    // Segment 2 ends into the hold, where the level goes on as it was.
    let third = envelope
        .next(&parameters, &settings, 60.0, offset)
        .expect("segment 2 ends");
    assert_eq!(third.before, target(99.0));
    assert_eq!(third.after, third.before);
    assert_eq!(envelope.stage(), Stage::Held);
    assert_eq!(envelope.next(&parameters, &settings, 60.0, offset), None);
}

#[test]
fn corners_are_found_at_the_run_s_own_ends_whatever_the_key() {
    // An envelope finds its corners inside a sample as it runs it (MATH §10.10):
    // in closed form where the rates' key holds still over the sample at the key
    // at which its piece's speed was taken, and driven where it holds still at
    // another; a segment's end at the instant at which a run that finds none
    // ends it, T on either side as that run gives it and its slopes
    // at the key's speed.
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [60.0, 50.0, 40.0, 50.0],
        levels: [99.0, 80.0, 70.0, 0.0],
        rate_scaling: 3.0,
    };
    let offset = 4064.0;
    let mut envelope = Envelope::new(&parameters, offset, Instant::at(0));
    envelope.key_on(Instant::at(0), &parameters, &settings, 60.0, offset);
    let end = envelope.end().expect("segment 0 ends");
    let from = Instant::at(end.sample());
    let mut keys = Keys::new(16).expect("memory");
    // Below an end level that it never reaches, it sounds throughout.
    let cut = Cut {
        level: -5000.0,
        ramp: None,
        slides: None,
    };
    // Each run that finds them leaves the envelope as one that does not.
    let found = |keys: &Keys, cut: Option<Cut<'_>>| {
        let (mut run, mut plain) = (envelope, envelope);
        let (mut found, mut ends, mut plain_ends) = (Vec::new(), Vec::new(), Vec::new());
        let visits = (|end| ends.push(end), |corner| found.push(corner));
        let given = (|_| Some(offset), cut);
        let sounds = run.run_with_corners(from, keys, &parameters, &settings, given, visits);
        plain.run(
            from,
            keys,
            &parameters,
            &settings,
            |_| offset,
            |end| plain_ends.push(end),
        );
        assert_left_alike(&run, &plain, (from.after(1.0).expect("an instant"), offset));
        assert_eq!(ends.len(), plain_ends.len());
        assert!(ends.iter().zip(&plain_ends).all(|(a, b)| together(a.at, b.at)));
        (sounds, found)
    };
    keys.hold(60.0);
    let (sounds, corners) = found(&keys, Some(cut));
    assert_eq!(sounds, Some(true));
    assert_eq!(corners.len(), 1, "{corners:?}");
    assert!(together(corners[0].at, end) && corners[0].sounds == Some([true, true]));
    let (sounds, corners) = found(&keys, None);
    assert_eq!(sounds, Some(false), "with no end level");
    assert_eq!(corners.len(), 1, "{corners:?}");
    assert!(together(corners[0].at, end) && corners[0].sounds.is_none());
    for key in [72.0, 60.000_000_000_001] {
        keys.hold(key);
        let (sounds, corners) = found(&keys, Some(cut));
        let (mut run, mut ends) = (envelope, Vec::new());
        run.run(from, &keys, &parameters, &settings, |_| offset, |end| ends.push(end));
        assert_eq!(
            (sounds, corners.len(), ends.len()),
            (Some(true), 1, 1),
            "at the key {key}"
        );
        let values = [corners[0].before, corners[0].after].map(|jet| jet.map(|jet| jet.value));
        assert!(together(corners[0].at, ends[0].at));
        assert!(levels_near(values[0], ends[0].before, 1e-9) && levels_near(values[1], ends[0].after, 1e-9));
        let slopes = [corners[0].before, corners[0].after].map(|jet| jet.expect("a level").slope);
        let step = |index: usize| {
            let rate = rate(parameters.rates[index], parameters.rate_scaling, key);
            speed(rate, settings.clock_hz, settings.rate_law) / settings.sample_rate
        };
        // The attack ends above its knee's 3840 + 256 less 256, at 3840, where
        // its law rises at twice its speed, and segment 1 falls.
        assert!(
            near(slopes[0], 2.0 * step(0), 64.0) && near(slopes[1], -step(1), 64.0),
            "at the key {key}"
        );
    }
}

/// Asserts that a run that finds an envelope's corners leaves it where one does that
/// does not, at a sample's end: in the same stage and at the same level, within the
/// roundings of a progress over a sample.
#[track_caller]
fn assert_left_alike(run: &Envelope, plain: &Envelope, (at, offset): (Instant, f64)) {
    assert_eq!(run.stage(), plain.stage(), "at {at:?}");
    let levels = [run, plain].map(|envelope| envelope.level(at, offset));
    assert!(levels_near(levels[0], levels[1], 1e-6), "at {at:?}: {levels:?}");
}

/// Whether two instants are one, within 10⁻⁹ of a sample.
fn together(a: Instant, b: Instant) -> bool {
    a.samples_since(b).abs() <= 1e-9
}

/// An envelope with what it takes over its samples, its offset moving, and an
/// end level.
struct Crossed {
    envelope: Envelope,
    keys: Keys,
    parameters: Parameters,
    settings: Settings,
    offset: Offset,
    end: f64,
}

impl Crossed {
    /// Runs it over the sample from an instant and gives its corners there. It
    /// asserts that they come in the order of their instants, after the first
    /// and up to the sample's end; that whether the operator sounds goes on from
    /// each to the next, at the sample's start and at its end as its level there
    /// says ([`Envelope::level`]), which the output takes, and on either side of
    /// each corner as T there says, but within 10⁻⁶ of the end level; and that a
    /// crossing lies after the sample's start, where the output has taken T
    /// already.
    fn advance(&mut self, from: Instant) -> Vec<Corner> {
        let to = from.after(1.0).expect("an instant");
        let (offset, end) = (self.offset, self.end);
        let sounds = |level: Option<f64>| level.is_some_and(|level| level >= end);
        let at = |at| offset.at(at).unwrap_or(0.0);
        let cut = offset.cut(from, end);
        let first = offset.at(from).and_then(|offset| self.envelope.level(from, offset));
        // Its run finds them, which leaves it as a run that does not.
        let (mut found, mut plain) = (Vec::new(), self.envelope);
        let start = self.envelope.run_with_corners(
            from,
            &self.keys,
            &self.parameters,
            &self.settings,
            (|instant| Some(at(instant)), cut),
            (|_| {}, |corner| found.push(corner)),
        );
        plain.run(from, &self.keys, &self.parameters, &self.settings, at, |_| {});
        let end_of_it = from.after(1.0).expect("an instant");
        assert_left_alike(&self.envelope, &plain, (end_of_it, at(end_of_it)));
        let Some(start) = start else {
            assert!(found.is_empty(), "{found:?}");
            return found;
        };
        assert_eq!(start, sounds(first), "at the sample's start {from:?}");
        // The instant from which a ramp leaves the operator silent.
        let silent = offset.ramp.filter(|ramp| ramp.silent).map(|ramp| ramp.end());
        let (mut last, mut state) = (from, start);
        for corner in &found {
            assert!(last <= corner.at && corner.at <= to, "{corner:?} after {last:?}");
            let again = last == corner.at;
            last = corner.at;
            let Some([before, after]) = corner.sounds else {
                // None once the operator is silent, at a second corner where it
                // falls silent too.
                let sounding = offset.before(corner.at).is_some() && !again;
                assert!(!sounding, "{corner:?} of an operator that sounds");
                continue;
            };
            assert_eq!(before, state, "{corner:?} goes on from the one before");
            state = after;
            let levels = [corner.before, corner.after].map(|jet| jet.map(|jet| jet.value));
            if before != after && levels[0] == levels[1] {
                assert!(corner.at > from, "a crossing at the sample's start: {corner:?}");
            }
            // Just after a ramp to silence T is none, whatever the envelope gives.
            let levels = [levels[0], levels[1].filter(|_| silent != Some(corner.at))];
            for (level, side) in levels.into_iter().zip([before, after]) {
                if level.is_none_or(|level| (level - end).abs() > 1e-6) {
                    assert_eq!(sounds(level), side, "{corner:?}");
                }
            }
        }
        // A corner at the sample's end where the operator falls silent leaves it so.
        let falls = silent == Some(to) && last == to;
        if silent.is_none_or(|silent| silent >= to) && !falls || offset.at(from).is_none() {
            let level = offset.before(to).and_then(|offset| self.envelope.level(to, offset));
            assert_eq!(state, sounds(level), "at the sample's end {to:?}, {found:?}");
        }
        found
    }

    /// Whether a corner of its is a crossing of the end level within a piece of
    /// law, T the same on either side: where it is, whether it rises.
    fn crossing(corner: &Corner) -> Option<bool> {
        let [before, after] = corner.sounds?;
        (before != after && corner.before.map(|jet| jet.value) == corner.after.map(|jet| jet.value)).then_some(after)
    }
}

#[test]
fn crossings_of_the_end_level_lie_where_the_references_have_them() {
    // The crossings of the end level by an envelope whose offset changes ramp,
    // up, down, turned back, to silence and from it (MATH §4.6, §4.7, §10.10),
    // over notes of a few thousand samples: each that the references have, in
    // their order, falling or rising as they say, at its instant and with T on
    // either side within their bounds, and no other.
    let mut lines: VecDeque<_> = lines(include_str!("data/crossing.txt")).into();
    let (mut scenarios, mut ways, mut worst, mut ramped, mut shared) = (0, [0, 0], 0.0_f64, 0, 0);
    while let Some((word, x)) = lines.pop_front() {
        assert_eq!(word, "scenario");
        let settings = Settings {
            sample_rate: x[0],
            clock_hz: x[1],
            rate_law: if x[2] > 0.0 { RateLaw::Exponential } else { RateLaw::Dx7 },
            attack_jump: x[3] > 0.0,
            waits: x[4] > 0.0,
        };
        let parameters = parameters(&x[5..14]);
        let (key, still) = (x[14], x[15]);
        let mut keys = Keys::new(16).expect("memory");
        keys.hold(key);
        let mut run = Crossed {
            envelope: Envelope::new(&parameters, still, Instant::at(0)),
            keys,
            parameters,
            settings,
            offset: Offset {
                still: Some(still),
                ramp: None,
            },
            end: x[16],
        };
        for n in 0..=sample(x[17]) {
            let at = Instant::at(n);
            if let Some(from) = n.checked_sub(1) {
                let found = run.advance(Instant::at(from));
                let crossings: Vec<_> = found
                    .iter()
                    .filter_map(|corner| Some((corner, Crossed::crossing(corner)?)))
                    .collect();
                shared += usize::from(crossings.len() > 1);
                for (corner, rises) in crossings {
                    let (word, x) = lines.pop_front().expect("a crossing that the references have");
                    assert_eq!(word, "crossing", "at {n}: {corner:?}");
                    assert_eq!(rises, x[0] > 0.0, "the way of the crossing at {n}: {corner:?}");
                    worst = worst.at_least(corner_within(corner, &x[1..24], &format!("a crossing at {n}")));
                    ways[usize::from(rises)] += 1;
                    ramped += usize::from(run.offset.ramp.is_some_and(|ramp| corner.at < ramp.end()));
                }
            }
            while let Some((word, x)) = lines.front()
                && ["key_on", "key_off", "ramp"].contains(&word.as_str())
                && sample(x[0]) == n
            {
                let offset = run.offset.at(at).unwrap_or(0.0);
                match word.as_str() {
                    "key_on" => run.envelope.key_on(at, &run.parameters, &run.settings, key, offset),
                    "key_off" => run.envelope.key_off(at, &run.parameters, &run.settings, key, offset),
                    _ => {
                        run.offset.ramp = Some(Ramped {
                            start: at,
                            target: x[1],
                            difference: x[2],
                            glide: x[3],
                            silent: x[4] > 0.0,
                        });
                    }
                }
                lines.pop_front();
            }
        }
        scenarios += 1;
    }
    assert!(
        scenarios >= 100 && ways.iter().all(|&count| count > 100) && ramped > 200 && shared > 0,
        "{scenarios} scenarios, {ways:?} crossings, {ramped} under a ramp, {shared} samples with two"
    );
    println!(
        "{scenarios} scenarios: {} falling crossings and {} rising ones, {ramped} of them while a ramp moves the \
         offset, {shared} samples with two, the worst error {worst:.3} of its bound",
        ways[0], ways[1]
    );
}

#[test]
fn a_ramp_that_ends_at_the_end_level_crosses_it_once() {
    // A change that silences an operator whose level holds still ramps its T to
    // the end level itself, and one that brings it back ramps it from there
    // (MATH §4.7): T lies at the end level but for roundings at the ramp's end
    // and at the change. Whichever way they fall, the operator sounds up to the
    // ramp's end or to a crossing just before it, and from the change or from
    // a crossing just after it, once: at instants drawn at random, a glide of
    // whole samples in one case of two.
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: false,
    };
    let mut random = Random(0x656e_6473);
    // A number from 0 up to 1 of more bits than the sums of the ramps keep.
    let mut unit = || random.unit() + random.unit() / 16_777_216.0;
    // At the ends of ramps to silence and at the starts of ramps from it: how
    // many operators sound there, and how many have crossed the level before
    // the end or cross it after the start.
    let mut counts = [[0, 0]; 2];
    for case in 0..1500_u32 {
        let level = 40.0 + 59.0 * unit();
        let parameters = Parameters {
            rates: [99.0; 4],
            levels: [level, level, level, 0.0],
            rate_scaling: 0.0,
        };
        let still = 3000.0 + 1500.0 * unit();
        let mut keys = Keys::new(16).expect("memory");
        keys.hold(60.0);
        let glide = 2.0 + 60.0 * unit();
        let glide = if case % 2 == 0 { glide.ceil() } else { glide };
        let mut run = Crossed {
            envelope: Envelope::new(&parameters, still, Instant::at(0)),
            keys,
            parameters,
            settings,
            offset: Offset {
                still: Some(still),
                ramp: None,
            },
            end: 0.0,
        };
        let change = Instant::at(100);
        run.envelope.key_on(Instant::at(0), &parameters, &settings, 60.0, still);
        for n in 0..100 {
            run.advance(Instant::at(n));
        }
        assert_eq!(run.envelope.stage(), Stage::Held);
        let there = run.envelope.level(change, still).expect("a level");
        run.end = there - 1500.0 * unit() - 1.0;
        let rising = usize::from(case % 4 > 1);
        let next = if rising == 1 {
            run.offset.still = None;
            Some(still)
        } else {
            None
        };
        let envelope = run.envelope;
        let level = |offset| envelope.level(change, offset);
        run.offset.change(change, next, level, (run.end, glide));
        let end = run.offset.ramp.expect("a ramp").end();
        let mut crossings = Vec::new();
        for n in 100..=end.sample() + 1 {
            let found = run.advance(Instant::at(n));
            crossings.extend(
                found
                    .iter()
                    .filter_map(|corner| Some((corner.at, Crossed::crossing(corner)?))),
            );
        }
        let edge = if rising == 1 { change } else { end };
        let at_edge = run
            .offset
            .before(edge)
            .and_then(|offset| run.envelope.level(edge, offset));
        let sounds = at_edge.is_some_and(|level| level >= run.end);
        assert_eq!(crossings.len(), usize::from(!sounds), "case {case}: {crossings:?}");
        for (at, rises) in crossings {
            assert_eq!(rises, rising == 1, "case {case}");
            let distance = at.samples_since(edge).abs();
            assert!(distance <= 1e-9, "case {case}: {distance:e} from the ramp's edge");
        }
        counts[rising][usize::from(!sounds)] += 1;
    }
    assert!(
        counts.iter().flatten().all(|&count| count > 20),
        "sounding and crossed at the ends and the starts: {counts:?}"
    );
    println!(
        "ramps to silence: {} sounding at their end, {} silent since a crossing just before it; ramps from it: {} \
         sounding at once, {} from a crossing just after",
        counts[0][0], counts[0][1], counts[1][0], counts[1][1]
    );
}

#[test]
fn crossings_that_coincide_with_other_corners_are_taken_in_their_order() {
    // Segments that fall and rise by whole steps above the knee, ramps of
    // whole steps over powers of 2 samples and an end level among them, the
    // envelope's clock at the engine's rate and its rates' q multiples of 4, so
    // that every sum is exact and T meets the end level at samples' instants,
    // at segments' ends and at ramps' ends, silent or not, as often as between
    // them: whether the operator sounds goes on from each corner to the next,
    // and at each sample's instant as its level there says (MATH §4.6, §10.10).
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 48_000.0,
        rate_law: RateLaw::Dx7,
        attack_jump: false,
        waits: false,
    };
    let mut random = Random(0x6d65_6574);
    // Crossings at samples' instants, with another corner or a ramp's end at
    // theirs, and elsewhere; and segments' ends at the ends of ramps to silence.
    let (mut counts, mut silenced) = ([0; 3], 0);
    for _ in 0..400 {
        let mut pick = |choices: &[f64]| choices[random.index(choices.len())];
        // q of 44, 48, 52 and 56: 1/2, 1, 2 and 4 steps a sample.
        let parameters = Parameters {
            rates: core::array::from_fn(|_| pick(&[69.0, 75.0, 81.5, 88.0])),
            // T from 4256 to 4576 at the offset 4800, above the knee, 4096.
            levels: core::array::from_fn(|_| pick(&[99.0, 97.0, 95.0, 93.0, 91.0, 89.0])),
            rate_scaling: 0.0,
        };
        let still = 4800.0;
        let mut keys = Keys::new(16).expect("memory");
        keys.hold(0.0);
        let mut run = Crossed {
            envelope: Envelope::new(&parameters, still, Instant::at(0)),
            keys,
            parameters,
            settings,
            offset: Offset {
                still: Some(still),
                ramp: None,
            },
            end: pick(&[4320.0, 4336.0, 4384.0, 4416.0, 4448.0, 4512.0, 4576.0]),
        };
        for n in 0..800_u64 {
            let at = Instant::at(n);
            if n > 0 {
                let found = run.advance(Instant::at(n - 1));
                for (index, corner) in found.iter().enumerate() {
                    if Crossed::crossing(corner).is_none() {
                        let there = |ramp: Ramped| ramp.silent && ramp.end() == corner.at;
                        silenced += usize::from(run.offset.ramp.is_some_and(there));
                        continue;
                    }
                    let shared = run.offset.ramp.is_some_and(|ramp| ramp.end() == corner.at)
                        || found
                            .iter()
                            .enumerate()
                            .any(|(other, there)| other != index && there.at == corner.at);
                    counts[if shared {
                        1
                    } else if corner.at == at {
                        0
                    } else {
                        2
                    }] += 1;
                }
            }
            if n == 0 {
                run.envelope.key_on(at, &parameters, &settings, 0.0, still);
            }
            if n == 512 {
                let offset = run.offset.at(at).unwrap_or(0.0);
                run.envelope.key_off(at, &parameters, &settings, 0.0, offset);
            }
            if n % 80 == 48 {
                let next = pick(&[4736.0, 4768.0, 4800.0, 4832.0, 4864.0, 4928.0, -1.0, -1.0]);
                let glide = pick(&[16.0, 32.0, 64.0, 16.5]);
                let envelope = run.envelope;
                let level = |offset| envelope.level(at, offset);
                let next = (next > 0.0).then_some(next);
                run.offset.change(at, next, level, (run.end, glide));
            }
        }
    }
    assert!(
        counts.iter().all(|&count| count > 50) && silenced > 10,
        "crossings at samples' instants, shared and elsewhere: {counts:?}, and {silenced} ends at silence"
    );
    println!(
        "crossings on the grid: {} at a sample's instant, {} at another corner's or a ramp's end's, {} elsewhere; \
         {silenced} segments' ends at the ends of ramps to silence",
        counts[0], counts[1], counts[2]
    );
}

#[test]
fn a_corner_where_the_operator_falls_silent_sounds_before_it_alone() {
    // A release from 3840 at 4 steps a sample from sample 512 on, whose own
    // level goes on below the DX7's floor and reaches L4's, −64, at 1488 (MATH
    // §4.6): the arrival there, at the end of a ramp to silence, sounds just
    // before it, T at −164 above the end level, −200, and not just after.
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 48_000.0,
        rate_law: RateLaw::Dx7,
        attack_jump: false,
        waits: false,
    };
    let parameters = Parameters {
        rates: [99.0, 99.0, 99.0, 88.0],
        levels: [99.0, 99.0, 99.0, 1.0],
        rate_scaling: 0.0,
    };
    let still = 4064.0;
    let mut keys = Keys::new(16).expect("memory");
    keys.hold(0.0);
    let mut run = Crossed {
        envelope: Envelope::new(&parameters, still, Instant::at(0)),
        keys,
        parameters,
        settings,
        offset: Offset {
            still: Some(still),
            ramp: None,
        },
        end: -200.0,
    };
    run.envelope.key_on(Instant::at(0), &parameters, &settings, 0.0, still);
    for n in 0..1487 {
        if n == 512 {
            run.envelope.key_off(Instant::at(n), &parameters, &settings, 0.0, still);
        }
        if n == 1424 {
            run.offset.ramp = Some(Ramped {
                start: Instant::at(n),
                target: still - 100.0,
                difference: -100.0,
                glide: 64.0,
                silent: true,
            });
        }
        run.advance(Instant::at(n));
    }
    let found = run.advance(Instant::at(1487));
    assert_eq!(run.envelope.stage(), Stage::Resting);
    let [corner] = found[..] else {
        panic!("one corner at the arrival: {found:?}");
    };
    assert_eq!((corner.at, corner.sounds), (Instant::at(1488), Some([true, false])));
    let before = corner.before.expect("a level");
    assert_eq!((before.value, before.slope), (-164.0, -4.0));
}

/// What an envelope run through two notes gives at its corners with an end
/// level (MATH §4.6, §10.10), its offset holding still: the count of its
/// crossings, falling and rising, and of those that share their sample with
/// another corner, each crossing's T at the end level within 64u of max(|T|,
/// 4096), its slope falling in a fall and rising in an attack. The run's offset
/// passes the key-on's by `moved`, as a change of the offset moves T, from the
/// key-on's segment on.
fn crossings(parameters: &Parameters, (offset, moved): (f64, f64), end: f64) -> ([usize; 2], usize) {
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let mut keys = Keys::new(16).expect("memory");
    keys.hold(60.0);
    let mut run = Crossed {
        envelope: Envelope::new(parameters, offset, Instant::at(0)),
        keys,
        parameters: *parameters,
        settings,
        offset: Offset {
            still: Some(offset + moved),
            ramp: None,
        },
        end,
    };
    let u = f64::EPSILON / 2.0;
    let (mut ways, mut shared) = ([0, 0], 0);
    for n in 1..=60_000_u64 {
        let found = run.advance(Instant::at(n - 1));
        for corner in &found {
            let Some(rises) = Crossed::crossing(corner) else {
                continue;
            };
            let there = corner.before.expect("a level");
            let bound = 64.0 * u * there.value.abs().at_least(4096.0);
            assert!(
                (there.value - end).abs() <= bound,
                "T {} at the end level {end} at {n}",
                there.value
            );
            assert_eq!(there.slope > 0.0, rises, "a crossing's way at {n}: {there:?}");
            ways[usize::from(rises)] += 1;
            shared += usize::from(found.len() > 1);
        }
        let at = Instant::at(n);
        if n == 10 || n == 30_000 {
            run.envelope.key_on(at, parameters, &settings, 60.0, offset);
        }
        if n == 20_000 || n == 50_000 {
            run.envelope.key_off(at, parameters, &settings, 60.0, offset);
        }
    }
    (ways, shared)
}

#[test]
fn an_envelope_s_level_crosses_the_end_level_where_its_laws_do() {
    // An envelope whose attacks rise from the jump's level 1716 to about
    // 3840, whose segment 1 falls to about 1952 and segment 2 rises to about
    // 2912, and which falls toward −∞ after each key-off: 3000 is crossed by
    // each attack and by segment 1; 2000 by each attack, segment 1, segment 2
    // and each release; 1000 by each release alone; 5000 never.
    let parameters = Parameters {
        rates: [60.0, 55.0, 50.0, 70.0],
        levels: [99.0, 40.0, 70.0, 0.0],
        rate_scaling: 0.0,
    };
    let counts = [3000.0, 2000.0, 1000.0, 5000.0].map(|end| crossings(&parameters, (4064.0, 0.0), end).0);
    assert_eq!(counts, [[2, 2], [4, 4], [2, 0], [0, 0]], "falling and rising crossings");
    // Its offset moved by 64 steps since the key-on: each attack crosses 3000
    // where its law lies 64 steps below it.
    assert_eq!(crossings(&parameters, (4064.0, 64.0), 3000.0).0, [2, 2]);
    // Segment 2 falling to about 3232 and holding there: 3000 is crossed by
    // each attack and each release alone, not where the hold's law would
    // reach it had it gone on.
    let holding = Parameters {
        levels: [99.0, 99.0, 80.0, 0.0],
        ..parameters
    };
    assert_eq!(crossings(&holding, (4064.0, 0.0), 3000.0).0, [2, 2]);
    // An attack at R1 99 to about 4176, above the knee, crossing an end level
    // a hundredth of a step below the knee and passing the knee within one
    // sample, in their order.
    let fast = Parameters {
        rates: [99.0, 55.0, 50.0, 70.0],
        ..parameters
    };
    let (ways, shared) = crossings(&fast, (4400.0, 0.0), 4095.99);
    assert_eq!(ways, [2, 2]);
    assert!(shared > 0, "no sample with a crossing and another corner");
}

/// What moves the rates' key of an envelope under `scaling.rate_key =
/// frequency` (MATH §2.6), as it is at a sample's start: a pitch envelope and a
/// portamento, from a key.
#[derive(Clone, Copy)]
struct Moved {
    key: f64,
    pitch: PitchEnvelope,
    parameters: peg::Parameters,
    portamento: Portamento,
    rate: f64,
}

impl Moved {
    /// The rates' key over a span of so many samples from the sample's start.
    fn over(&self, keys: &mut Keys, from: Instant, samples: f64) {
        let Self {
            key,
            pitch,
            ref parameters,
            portamento,
            rate,
        } = *self;
        keys.span(from, samples, key, pitch, parameters, portamento, rate);
    }

    /// It taken to an instant, its changes made there.
    fn to(mut self, at: Instant) -> Self {
        advance(&mut self.pitch, &self.parameters, &mut self.portamento, at, self.rate);
        self
    }

    /// The rates' key at an instant with its slope a sample there, by its laws as
    /// they are: k′ and twelve keys an octave of the pitch envelope's level, and
    /// the portamento's offset in keys, a glide's falling at its rate toward 3
    /// keys beyond its target (MATH §5, §7.3).
    fn at(&self, at: Instant) -> (f64, f64) {
        let moving = self.pitch.corner().is_some_and(|corner| corner > at);
        let slope = if moving { 12.0 * self.pitch.slope() } else { 0.0 };
        let (offset, glided) = match self.portamento {
            Portamento::Still => (0.0, 0.0),
            Portamento::Glide(glide) => {
                let offset = 12.0 * glide.offset(at);
                let falling = -glide.rate() * (offset + 3.0_f64.copysign(offset));
                (offset, if offset == 0.0 { 0.0 } else { falling })
            }
            Portamento::Glissando(glissando) => (glissando.offset(), 0.0),
        };
        (
            12.0_f64.mul_add(self.pitch.level(at), self.key) + offset,
            slope + glided,
        )
    }
}

/// A corner that jumps nowhere but in rounding, as a corner of ρ that the key
/// passes by a rounding before it stops there: T the same on either side, and
/// its slope and its curvature within 64u of the magnitudes of their terms.
fn trivial(corner: &Corner) -> bool {
    let [Some(before), Some(after)] = [corner.before, corner.after] else {
        return corner.before == corner.after;
    };
    let close = |one: f64, other: f64, size: f64| (one - other).abs() <= 32.0 * f64::EPSILON * size;
    let slopes = before.slope.abs().at_least(after.slope.abs());
    let bends = before.curvature.abs().at_least(after.curvature.abs());
    close(before.value, after.value, before.value.abs())
        && close(before.slope, after.slope, slopes)
        && close(before.curvature, after.curvature, bends + slopes)
}

/// Whether a corner goes on from another that a rounding parts from it, where one corner
/// found twice would not: T's jet just before it that just after the other, each part
/// within 10⁻⁶ of the two, as nothing moves far in so short a time. Corners at one instant
/// are one, from the first's before to the last's after.
fn goes_on(from: Option<Jet>, before: Option<Jet>) -> bool {
    let (Some(from), Some(before)) = (from, before) else {
        return from == before;
    };
    let close = |one: f64, other: f64| (one - other).abs() <= 1e-6 * (1.0 + one.abs() + other.abs());
    close(from.value, before.value) && close(from.slope, before.slope) && close(from.curvature, before.curvature)
}

/// A scenario of the references of driven corners from its head, keyed on at
/// sample 0: its envelope with its offset and its end level, and what moves its
/// rates' key.
fn driven(x: &[f64]) -> (Crossed, Moved) {
    let settings = Settings {
        sample_rate: x[0],
        clock_hz: x[1],
        rate_law: if x[2] > 0.0 { RateLaw::Exponential } else { RateLaw::Dx7 },
        attack_jump: x[3] > 0.0,
        waits: x[4] > 0.0,
    };
    let (rate, still, start) = (settings.sample_rate, x[6], Instant::at(0));
    let parameters = parameters(&x[9..18]);
    let pitch = peg::Parameters {
        rates: [x[18], x[19], x[20], x[21]],
        levels: [x[22], x[23], x[24], x[25]],
    };
    let mut moved = Moved {
        key: x[5],
        pitch: PitchEnvelope::new(&pitch, start),
        parameters: pitch,
        portamento: portamento::speed(x[27]).map_or(Portamento::Still, |speed| {
            Portamento::Glide(Glide::new(start, x[26], speed, Unit::Octaves, rate))
        }),
        rate,
    };
    moved.pitch.key_on(start, &pitch, rate);
    let mut run = Crossed {
        envelope: Envelope::new(&parameters, still, start),
        keys: Keys::new(256).expect("memory"),
        parameters,
        settings,
        offset: Offset {
            still: Some(still),
            ramp: None,
        },
        end: x[7],
    };
    run.envelope
        .key_on(start, &parameters, &settings, moved.at(start).0, still);
    (run, moved)
}

/// A corner of the references against those that an envelope found, from the
/// first on, which lie before it but for those at which nothing jumps: the
/// one or the few that lie there a rounding apart, their instant, T on either
/// side of them and whether the operator sounds. The greatest share of its
/// bounds that an error takes, and how many at which nothing jumps came before.
fn referred(found: &mut VecDeque<Corner>, x: &[f64], what: &str) -> (f64, u32) {
    let near = |corner: &Corner| (((count(corner.at.sample()) - x[0]) + corner.at.fraction()) - x[1]).abs();
    let mut slight = 0;
    while let Some(corner) = found.front().filter(|corner| near(corner) > 1e-7) {
        assert!(near(corner) < 1.0 && trivial(corner), "{what}, before it {corner:?}");
        found.pop_front();
        slight += 1;
    }
    let first = found.pop_front().unwrap_or_else(|| panic!("{what}: none found"));
    let (mut last, mut nearest) = (first, first);
    while let Some(corner) = found.front().filter(|corner| near(corner) <= 1e-7).copied() {
        found.pop_front();
        assert!(
            corner.at == last.at || goes_on(last.after, corner.before),
            "{what}: {corner:?} after {last:?}"
        );
        last = corner;
        if near(&corner) < near(&nearest) {
            nearest = corner;
        }
    }
    let sounds = [
        first.sounds.map(|sounds| sounds[0]),
        last.sounds.map(|sounds| sounds[1]),
    ];
    assert_eq!(sounds, [Some(x[3] > 0.0), Some(x[4] > 0.0)], "{what}");
    let worst = instant_within(nearest.at, &x[0..3], what)
        .at_least(side_within(first.before, &x[5..15], &format!("{what}, before")))
        .at_least(side_within(last.after, &x[15..25], &format!("{what}, after")));
    (worst, slight)
}

#[test]
fn a_driven_envelope_s_corners_lie_where_the_references_have_them() {
    // The corners of an envelope inside samples over which its rates' key moves
    // with a pitch envelope and a glide (MATH §4.7, §10.10), its offset ramped
    // by changes: each that the references have, the ends of its segments, where
    // its level reaches its target and passes its knee, where its speed or the
    // speed's slope changes, the key turning, stopping or crossing a corner of ρ,
    // and where T crosses an end level, in their order, at its instant, whether
    // the operator sounds and T on either side within their bounds; and no other
    // but where nothing jumps but by a rounding.
    let mut lines: VecDeque<_> = lines(include_str!("data/bend.txt")).into();
    let kinds = ["end", "knee", "arrival", "bend", "crossing"];
    let (mut scenarios, mut counts, mut worst, mut slight, mut most) = (0, [0; 5], 0.0_f64, 0, 0);
    while let Some((word, x)) = lines.pop_front() {
        assert_eq!(word, "scenario");
        let (mut run, mut moved) = driven(&x);
        for n in 1..=sample(x[8]) {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            moved.over(&mut run.keys, from, 1.0);
            let mut found: VecDeque<_> = run.advance(from).into();
            // A silent operator's corners, which the references do not give.
            found.retain(|corner| run.offset.before(corner.at).is_some());
            let mut expected = 0;
            while let Some((word, x)) = lines.front()
                && let Some(kind) = kinds.iter().position(|kind| kind == word)
                && x[0] <= count(n)
            {
                let what = format!("scenario {scenarios}, {word} at {}", x[0]);
                let (error, passed) = referred(&mut found, x, &what);
                (worst, slight) = (worst.at_least(error), slight + passed);
                counts[kind] += 1;
                expected += 1;
                lines.pop_front();
            }
            for corner in found {
                assert!(
                    trivial(&corner),
                    "scenario {scenarios} at {n}: {corner:?} in none of the references"
                );
                slight += 1;
            }
            most = most.max(expected);
            moved = moved.to(at);
            while let Some((word, x)) = lines.front()
                && ["key_off", "ramp"].contains(&word.as_str())
                && sample(x[0]) == n
            {
                if word == "key_off" {
                    let pitch = moved.parameters;
                    moved.pitch.key_off(at, &pitch, moved.rate);
                    let offset = run.offset.at(at).unwrap_or(0.0);
                    run.envelope
                        .key_off(at, &run.parameters, &run.settings, moved.at(at).0, offset);
                } else {
                    run.offset.ramp = Some(Ramped {
                        start: at,
                        target: x[1],
                        difference: x[2],
                        glide: x[3],
                        silent: x[4] > 0.0,
                    });
                }
                lines.pop_front();
            }
        }
        scenarios += 1;
    }
    println!(
        "{scenarios} scenarios: {} ends, {} knees, {} arrivals, {} changes of the speed and {} crossings of the end \
         level, {most} in a sample at most, {slight} corners where nothing jumps, the worst error {worst:.3} of its \
         bound",
        counts[0], counts[1], counts[2], counts[3], counts[4]
    );
    assert!(
        scenarios >= 100 && counts.iter().all(|&count| count >= 20) && counts[3] > 200 && most > 3 && slight < 5,
        "{scenarios} scenarios, {counts:?}, {most} in a sample at most, {slight} where nothing jumps"
    );
}

/// An envelope whose rates' key moves, drawn for the test of its integrals: its
/// parameters, its settings, its offset and what moves its key, on their
/// scales and beyond them, the pitch envelope up to a thousand times faster
/// than its scale, the portamento none, a glide or a glissando.
fn drawn_moving(random: &mut Random) -> (Parameters, Settings, f64, Moved) {
    let between = |random: &mut Random, low: f64, high: f64| low + (high - low) * random.unit();
    let start = Instant::at(0);
    let settings = Settings {
        sample_rate: [44_100.0, 48_000.0, 96_000.0][random.index(3)],
        clock_hz: 49_096.0,
        rate_law: [RateLaw::Dx7, RateLaw::Dx7, RateLaw::Exponential][random.index(3)],
        attack_jump: random.index(4) > 0,
        waits: random.index(4) > 0,
    };
    let rate = settings.sample_rate;
    let parameters = Parameters {
        rates: core::array::from_fn(|_| between(random, 55.0, 120.0)),
        levels: core::array::from_fn(|_| between(random, 0.0, 99.0)),
        rate_scaling: between(random, -6.0, 24.0),
    };
    let pitch = peg::Parameters {
        rates: core::array::from_fn(|_| {
            if random.index(3) == 0 {
                between(random, 80.0, 99.0)
            } else {
                exp2(LOG2_10 * between(random, 2.0, 5.0))
            }
        }),
        levels: core::array::from_fn(|_| [50.0, between(random, 0.0, 99.0)][random.index(2)]),
    };
    let time = exp2(LOG2_10 * between(random, -3.0, 0.5));
    let speed = portamento::speed(time).expect("a speed");
    let offset = between(random, -2.5, 2.5);
    let mut moved = Moved {
        key: (between(random, 24.0, 108.0) * 2.0).round() / 2.0,
        pitch: PitchEnvelope::new(&pitch, start),
        parameters: pitch,
        portamento: match random.index(3) {
            0 => Portamento::Still,
            1 => Portamento::Glide(Glide::new(start, offset, speed, Unit::Octaves, rate)),
            _ => Portamento::Glissando(Glissando::new(start, 12.0 * offset, speed, rate)),
        },
        rate,
    };
    moved.pitch.key_on(start, &pitch, rate);
    (parameters, settings, between(random, 3500.0, 4400.0), moved)
}

/// The two sides of a driven envelope's level at the corners of a sample and at
/// its ends, in their order: each instant's samples into the sample with T's jet
/// before and after it, those at one instant or a rounding apart as one.
type Sides = Vec<(f64, [Option<Jet>; 2])>;

/// The jets of an envelope's level inside the sample from an instant between two
/// neighbouring corners, at the 16-point rule's instants, against T's and its
/// slope's differences between the two, their integrals: their errors over
/// their bounds, and whether anything moves.
fn integrals_within(
    (envelope, moved): (&Envelope, &Moved),
    (from, offset): (Instant, f64),
    (parameters, settings): (&Parameters, &Settings),
    keys: &mut Keys,
    [(a, start), (b, end)]: [(f64, Jet); 2],
) -> [f64; 2] {
    let rule = Rule::new(16).expect("a rule");
    let instants = gauss_instants(rule, b - a);
    let jets: Vec<Jet> = instants[..rule.order()]
        .iter()
        .map(|instant| {
            let samples = a + instant;
            let at = from.after(samples).expect("an instant");
            moved.over(keys, from, samples);
            let mut there = *envelope;
            there.run(from, keys, parameters, settings, |_| offset, |_| {});
            let (key, slope) = moved.to(at).at(at);
            there
                .jet_moving((at, offset), parameters, settings, (key, slope, false))
                .expect("a level")
        })
        .collect();
    let integral = |part: fn(&Jet) -> f64| {
        let values: Vec<f64> = jets.iter().map(part).collect();
        (b - a) * rule.sum(&values)
    };
    let largest = |part: fn(&Jet) -> f64| jets.iter().chain([&start, &end]).map(part).fold(0.0, f64::at_least);
    // T within a few u of 4096 and of its move, and its slope within the errors
    // of the speed's and of the key's at which it is taken, some hundreds of u
    // of itself, and of its own move.
    let u = f64::EPSILON / 2.0;
    let (slope, bend) = (largest(|jet| jet.slope.abs()), largest(|jet| jet.curvature.abs()));
    let bounds = [64.0 * u * (4096.0 + 16.0 * slope), 2048.0 * u * (slope + bend) + 1e-300];
    [
        (end.value - start.value - integral(|jet| jet.slope)).abs() / bounds[0],
        (end.slope - start.slope - integral(|jet| jet.curvature)).abs() / bounds[1],
    ]
}

#[test]
fn between_its_corners_a_driven_envelope_s_level_is_the_integral_of_its_jets() {
    // Envelopes whose rates' key a pitch envelope and a glide or a glissando move
    // through the corners of ρ (MATH §4.1, §4.7), drawn on the scales and beyond
    // them: within each sample, from each of the corners that the search finds to
    // the next, T moves by the integral of its slope and its slope by that of its
    // curvature, as its jets there give them, by the 16-point rule, exact but for
    // roundings where nothing jumps between the two (§10.10). A corner that the
    // search missed, whichever of the three it moves, would leave a difference.
    let mut random = Random(0x696e_7465_6772_616c);
    let (mut spans, mut corners, mut worst, mut kinks, mut fallbacks) = (0, 0, [0.0_f64; 2], [0; 3], 0);
    let (mut keys, mut span) = (Keys::new(256).expect("memory"), Keys::new(256).expect("memory"));
    for _ in 0..400 {
        let (parameters, settings, offset, mut moved) = drawn_moving(&mut random);
        let mut envelope = Envelope::new(&parameters, offset, Instant::at(0));
        let key = moved.at(Instant::at(0)).0;
        envelope.key_on(Instant::at(0), &parameters, &settings, key, offset);
        for n in 1..=60_u64 {
            let (from, to) = (Instant::at(n - 1), Instant::at(n));
            moved.over(&mut keys, from, 1.0);
            let (mut found, mut after, mut plain) = (Vec::new(), envelope, envelope);
            let visits = (|_| {}, |corner| found.push(corner));
            let given = (|_| Some(offset), None);
            let walked = after.run_with_corners(from, &keys, &parameters, &settings, given, visits);
            plain.run(from, &keys, &parameters, &settings, |_| offset, |_| {});
            assert_left_alike(&after, &plain, (to, offset));
            let jet = |envelope: &Envelope, moved: Moved, at: Instant, before: bool| {
                let (key, slope) = moved.at(at);
                envelope.jet_moving((at, offset), &parameters, &settings, (key, slope, before))
            };
            if walked.is_some() {
                let mut sides: Sides = vec![(0.0, [None, jet(&envelope, moved, from, false)])];
                for corner in &found {
                    let samples = corner.at.samples_since(from);
                    match sides.last_mut().filter(|(last, _)| samples - *last <= 1e-10) {
                        Some((last, [_, side])) => {
                            assert!(
                                samples <= *last || goes_on(*side, corner.before),
                                "at {n}: {corner:?} after {side:?}"
                            );
                            *side = corner.after;
                        }
                        None => sides.push((samples, [corner.before, corner.after])),
                    }
                }
                // The laws just before the sample's end, whose changes there are the
                // next sample's.
                let last = from.after(1.0 - 1e-9).expect("an instant");
                let (key, slope) = moved.to(last).at(to);
                let end = after.jet_moving((to, offset), &parameters, &settings, (key, slope, true));
                if sides.last().is_some_and(|(last, _)| 1.0 - last > 1e-9) {
                    sides.push((1.0, [end, None]));
                }
                for pair in sides.windows(2) {
                    let [(a, [_, start]), (b, [end, _])] = pair else {
                        unreachable!("two")
                    };
                    let (Some(start), Some(end)) = (start, end) else {
                        assert_eq!(start, end, "a level that falls silent or sounds between two corners");
                        continue;
                    };
                    let given = (&envelope, &moved);
                    let errors = integrals_within(
                        given,
                        (from, offset),
                        (&parameters, &settings),
                        &mut span,
                        [(*a, *start), (*b, *end)],
                    );
                    for (worst, error) in worst.iter_mut().zip(errors) {
                        assert!(
                            error <= 1.0,
                            "at {n} from {a} to {b}: {errors:?} of the bounds, {found:?}, {parameters:?}, {settings:?}"
                        );
                        *worst = worst.at_least(error);
                    }
                    spans += 1;
                }
                corners += found.len();
                for corner in &found {
                    if let (Some(before), Some(after)) = (corner.before, corner.after) {
                        kinks[if (before.value - after.value).abs() > 1e-9 {
                            0
                        } else if (before.slope - after.slope).abs() > 1e-9 {
                            1
                        } else {
                            2
                        }] += 1;
                    }
                }
            } else {
                fallbacks += 1;
            }
            envelope = after;
            moved = moved.to(to);
            if n == 40 {
                moved.pitch.key_off(to, &moved.parameters, moved.rate);
                envelope.key_off(to, &parameters, &settings, moved.at(to).0, offset);
            }
        }
    }
    println!(
        "{spans} spans between {corners} corners, {} jumps of the level, {} of its slope and {} of its curvature, \
         {fallbacks} samples past the budget, the worst errors {:.3} and {:.3} of their bounds",
        kinks[0], kinks[1], kinks[2], worst[0], worst[1]
    );
    assert!(
        corners > 1500 && kinks.iter().all(|&count| count > 50),
        "{corners} corners, {kinks:?}"
    );
}

#[test]
fn a_sample_with_more_corners_than_the_search_may_give_gives_none() {
    // A pitch envelope that takes the rates' key up by 100 keys a sample and a
    // glissando that steps it down as fast, between 59.5 and 60.5, so that a
    // segment falls faster and slower a hundred times within a sample, while a
    // ramp raises its offset as fast on average (MATH §4.7, §10.10): T swings up
    // and down through an end level, a corner at each key 60 and at each step but
    // the last, at the sample's end, and two crossings between, 399 in all. A
    // search over 1000 pieces gives them; one over 256, in whose room of as many
    // and those of the segments they do not lie, says that it gives none.
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [300.0, 60.0, 60.0, 60.0],
        levels: [99.0, 0.0, 0.0, 0.0],
        rate_scaling: 7.0,
    };
    let (rate, still, from) = (settings.sample_rate, 4064.0, Instant::at(5));
    let mut envelope = Envelope::new(&parameters, still, Instant::at(0));
    envelope.key_on(Instant::at(0), &parameters, &settings, 59.5, still);
    let mut held = Keys::new(16).expect("memory");
    held.hold(59.5);
    for n in 0..5 {
        envelope.run(Instant::at(n), &held, &parameters, &settings, |_| still, |_| {});
    }
    assert_eq!(envelope.stage(), Stage::Segment(1));
    // The pitch envelope rising by 100 keys a sample, and the portamento's speed
    // at which its glissando steps so.
    let pitch = peg::Parameters {
        rates: [pitch_rate(100.0, rate); 4],
        levels: [1e6, 50.0, 50.0, 50.0],
    };
    let first = Glissando::new(from, 1000.0, 1.0, rate).end().expect("a step");
    let speed = 100.0 * first.samples_since(from);
    let mut moved = Moved {
        key: 59.5 - 1000.0,
        pitch: PitchEnvelope::new(&pitch, from),
        parameters: pitch,
        portamento: Portamento::Glissando(Glissando::new(from, 1000.0, speed, rate)),
        rate,
    };
    moved.pitch.key_on(from, &pitch, rate);
    let level = |samples: f64| {
        let mut keys = Keys::new(1000).expect("memory");
        moved.over(&mut keys, from, samples);
        let mut there = envelope;
        there.run(from, &keys, &parameters, &settings, |_| still, |_| {});
        there
            .level(from.after(samples).expect("an instant"), still)
            .expect("a level")
    };
    // The ramp's slope, T's fall over the sample; and T's lowest and highest over
    // its first swing, the end level between them.
    let start = envelope.level(from, still).expect("a level");
    let slope = start - level(1.0);
    let swung: Vec<f64> = (1..10)
        .map(|k| f64::from(k) * 1e-3)
        .map(|t| level(t) + slope * t)
        .collect();
    let highest = swung.iter().copied().fold(start, f64::at_least);
    assert!(highest - start > 1e-5, "{swung:?} from {start}");
    let offset = Offset {
        still: Some(still),
        ramp: Some(Ramped {
            start: from,
            target: slope.mul_add(1000.0, still),
            difference: slope * 1000.0,
            glide: 1000.0,
            silent: false,
        }),
    };
    let end = f64::midpoint(start, highest);
    let found = |limit: u64| {
        let mut keys = Keys::new(limit).expect("memory");
        moved.over(&mut keys, from, 1.0);
        let (mut found, mut run) = (Vec::new(), envelope);
        let at = |at| Some(offset.at(at).unwrap_or(0.0));
        let cut = offset.cut(from, end);
        let visits = (|_| {}, |corner| found.push(corner));
        let sounds = run.run_with_corners(from, &keys, &parameters, &settings, (at, cut), visits);
        (sounds, found)
    };
    let (sounds, corners) = found(1000);
    assert_eq!(sounds, Some(false));
    let crossings: Vec<bool> = corners.iter().filter_map(Crossed::crossing).collect();
    assert_eq!((crossings.len(), corners.len()), (200, 399));
    assert!(
        crossings
            .iter()
            .enumerate()
            .all(|(index, &rises)| rises == (index % 2 == 0))
    );
    assert!(corners.windows(2).all(|pair| pair[0].at < pair[1].at));
    let (sounds, corners) = found(256);
    assert_eq!(sounds, None);
    assert_eq!(corners.len(), CORNERS + 256);
}

/// An envelope that has fallen in its segment 1 since sample 5, where its
/// rates' key 60.5 starts to move, under a rate law, and a pitch envelope that
/// raises the key from there by 30 keys a sample and lowers it by 20 from
/// within the sample on: with its settings, its offset, and the instants within
/// the sample at which its speed's slope changes, the sample's ends among them.
fn falling_under(rate_law: RateLaw) -> (Crossed, Moved, Vec<f64>) {
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [300.0, 60.0, 60.0, 60.0],
        levels: [99.0, 0.0, 0.0, 0.0],
        rate_scaling: 7.0,
    };
    let (rate, still, from) = (settings.sample_rate, 4064.0, Instant::at(5));
    let mut envelope = Envelope::new(&parameters, still, Instant::at(0));
    envelope.key_on(Instant::at(0), &parameters, &settings, 60.5, still);
    let mut keys = Keys::new(256).expect("memory");
    keys.hold(60.5);
    for n in 0..5 {
        envelope.run(Instant::at(n), &keys, &parameters, &settings, |_| still, |_| {});
    }
    assert_eq!(envelope.stage(), Stage::Segment(1));
    let pitch = peg::Parameters {
        rates: [pitch_rate(30.0, rate), pitch_rate(20.0, rate), 60.0, 60.0],
        levels: [84.0, 20.0, 50.0, 50.0],
    };
    let mut moved = Moved {
        key: 60.5,
        pitch: PitchEnvelope::new(&pitch, from),
        parameters: pitch,
        portamento: Portamento::Still,
        rate,
    };
    moved.pitch.key_on(from, &pitch, rate);
    moved.over(&mut keys, from, 1.0);
    let (mut bends, mut run) = (vec![0.0], envelope);
    let visits = (|_| {}, |corner: Corner| bends.push(corner.at.samples_since(from)));
    let given = (|_| Some(still), None);
    let sounds = run.run_with_corners(from, &keys, &parameters, &settings, given, visits);
    assert_eq!(sounds, Some(false));
    bends.push(1.0);
    let crossed = Crossed {
        envelope,
        keys,
        parameters,
        settings,
        offset: Offset {
            still: Some(still),
            ramp: None,
        },
        end: -1e6,
    };
    (crossed, moved, bends)
}

#[test]
fn a_ramp_turns_a_fall_whose_speed_changes_where_it_rises_as_fast() {
    // A fall whose rates' key moves falls faster and faster or slower and slower
    // between two corners of its speed (MATH §4.7), so that a ramp that raises
    // its offset as fast as it falls midway between them turns T there: T crosses
    // an end level between its turn and its values at the two twice, once on
    // either side of the turn, and lies at it at both (§10.10). Under either rate
    // law, and in either piece of a sample in which the key turns, whose second
    // starts within the sample.
    let from = Instant::at(5);
    let (mut counts, mut worst) = ([0; 2], 0.0_f64);
    for law in [RateLaw::Dx7, RateLaw::Exponential] {
        let (crossed, moved, bends) = falling_under(law);
        let (parameters, settings) = (crossed.parameters, crossed.settings);
        let still = crossed.offset.still.expect("an offset");
        let turn = moved.pitch.corner().expect("a turn").samples_since(from);
        assert!(turn > 0.2 && turn < 0.6, "the key turns at {turn}");
        for pair in bends.windows(2) {
            let middle = f64::midpoint(pair[0], pair[1]);
            let there = from.after(middle).expect("an instant");
            let key = moved.to(there).at(there).0;
            let q = rate(parameters.rates[1], parameters.rate_scaling, key);
            let slope = speed(q, settings.clock_hz, law) / settings.sample_rate;
            let offset = Offset {
                still: Some(still),
                ramp: Some(Ramped {
                    start: from,
                    target: slope.mul_add(1024.0, still),
                    difference: slope * 1024.0,
                    glide: 1024.0,
                    silent: false,
                }),
            };
            let mut keys = Keys::new(256).expect("memory");
            let mut level = |samples: f64| {
                moved.over(&mut keys, from, samples);
                let mut there = crossed.envelope;
                there.run(from, &keys, &parameters, &settings, |_| still, |_| {});
                let at = from.after(samples).expect("an instant");
                there.level(at, offset.at(at).expect("an offset")).expect("a level")
            };
            let [first, last] = [pair[0], pair[1]].map(|samples| level(samples.at_least(1e-300)));
            let turned = level(middle);
            let nearest = if (first - turned).abs() < (last - turned).abs() {
                first
            } else {
                last
            };
            // Nowhere where q is flat, T holding still there.
            if (turned - nearest).abs() < 1e-6 {
                continue;
            }
            let end = 0.8_f64.mul_add(turned - nearest, nearest);
            let mut keys = Keys::new(256).expect("memory");
            moved.over(&mut keys, from, 1.0);
            let mut run = Crossed {
                envelope: crossed.envelope,
                keys,
                parameters,
                settings,
                offset,
                end,
            };
            let found = run.advance(from);
            let crossings: Vec<(f64, bool)> = found
                .iter()
                .filter_map(|corner| Some((corner.at.samples_since(from), Crossed::crossing(corner)?)))
                .filter(|(at, _)| (pair[0]..pair[1]).contains(at))
                .collect();
            let peak = turned > nearest;
            let [(up, rises), (down, falls)] = crossings[..] else {
                panic!("two crossings around {middle}, not {crossings:?}")
            };
            assert_eq!([rises, falls], [peak, !peak], "around {middle}");
            assert!(up < middle && middle < down, "{up} and {down} around {middle}");
            for at in [up, down] {
                worst = worst.at_least((level(at) - end).abs());
            }
            counts[usize::from(pair[0] >= turn)] += 1;
        }
    }
    println!(
        "{} turns in the first piece and {} in the second, T within {worst:e} of the end level at the crossings",
        counts[0], counts[1]
    );
    assert!(worst <= 1e-10, "{worst:e} from the end level");
    assert!(counts.iter().all(|&count| count >= 6), "{counts:?} turns");
}

#[test]
fn a_ramp_to_silence_that_ends_where_the_speed_changes_silences_there() {
    // The end of a ramp to silence at the very instant of a corner of the
    // envelope's speed (MATH §4.7, §10.10): the operator sounds before that
    // corner alone, and at none after it ([`Crossed::advance`]).
    let from = Instant::at(5);
    let (_, moved, bends) = falling_under(RateLaw::Dx7);
    assert!(bends.len() > 10, "{bends:?}");
    for &bend in &bends[1..bends.len() - 1] {
        let (mut run, _, _) = falling_under(RateLaw::Dx7);
        moved.over(&mut run.keys, from, 1.0);
        let still = run.offset.still.expect("an offset");
        run.offset.ramp = Some(Ramped {
            start: from,
            target: still + 10.0,
            difference: 10.0,
            glide: bend,
            silent: true,
        });
        let end = run.offset.ramp.expect("a ramp").end();
        let found = run.advance(from);
        for corner in &found {
            let sounds = match corner.at.partial_cmp(&end).expect("instants") {
                core::cmp::Ordering::Less => Some([true, true]),
                core::cmp::Ordering::Equal => Some([true, false]),
                core::cmp::Ordering::Greater => None,
            };
            assert_eq!(corner.sounds, sounds, "{corner:?} of a ramp that ends at {end:?}");
        }
        assert!(found.iter().any(|corner| corner.at == end), "no corner at {end:?}");
    }
}

#[test]
fn a_ramp_to_silence_from_below_the_end_level_never_sounds() {
    // A ramp to silence that raises an operator's level, which holds still below
    // the end level, up to that level, as no change of a voice does, which
    // silences such an operator at once (MATH §4.7), but a cut can say: T lies at
    // the end level or a rounding from it at the ramp's end, where the operator
    // falls silent, so that no corner says that it sounds before it or after it.
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: false,
    };
    let mut random = Random(0x0062_656c_6f77);
    let mut met = 0;
    for case in 0..300_u32 {
        let parameters = Parameters {
            rates: [99.0; 4],
            levels: [60.0, 60.0, 60.0, 0.0],
            rate_scaling: 0.0,
        };
        let still = 3000.0 + 1500.0 * random.unit();
        let mut keys = Keys::new(16).expect("memory");
        keys.hold(60.0);
        let mut run = Crossed {
            envelope: Envelope::new(&parameters, still, Instant::at(0)),
            keys,
            parameters,
            settings,
            offset: Offset {
                still: Some(still),
                ramp: None,
            },
            end: 1e6,
        };
        run.envelope.key_on(Instant::at(0), &parameters, &settings, 60.0, still);
        for n in 0..100 {
            run.advance(Instant::at(n));
        }
        let change = Instant::at(100);
        let there = run.envelope.level(change, still).expect("a level");
        run.end = there + 1.0 + 900.0 * random.unit();
        let glide = 2.0 + 60.0 * random.unit();
        let glide = if case % 2 == 0 { glide.ceil() } else { glide };
        let difference = run.end - there;
        let ramp = Ramped {
            start: change,
            target: still + difference,
            difference,
            glide,
            silent: true,
        };
        run.offset.ramp = Some(ramp);
        for n in 100..=ramp.end().sample() + 1 {
            for corner in run.advance(Instant::at(n)) {
                assert!(
                    corner.sounds.is_none_or(|[before, after]| !before && !after),
                    "case {case}: {corner:?} sounds"
                );
                met += 1;
            }
        }
    }
    assert!(met > 50, "{met} ramps that reach the end level itself");
}

#[test]
fn a_driven_level_at_the_end_level_at_a_sample_s_instant_sounds_there() {
    // The end level at T itself at a sample's instant, as the run of an envelope
    // whose rates' key moves leaves it there: the operator sounds at that instant
    // as its output there does, on the sample that ends there and on the one that
    // starts there alike ([`Crossed::advance`]), though the progress of each is
    // the sum of many (MATH §4.7, §10.10).
    let mut random = Random(0x006d_6565_7469_6e67);
    let mut met = 0;
    for _ in 0..300 {
        let (parameters, settings, offset, moved) = drawn_moving(&mut random);
        let samples = 2 + u64::try_from(random.index(40)).expect("a few");
        // Its run over so many samples under an end level, and T after them.
        let run = |end: f64, samples: u64| {
            let mut moved = moved;
            let mut run = Crossed {
                envelope: Envelope::new(&parameters, offset, Instant::at(0)),
                keys: Keys::new(256).expect("memory"),
                parameters,
                settings,
                offset: Offset {
                    still: Some(offset),
                    ramp: None,
                },
                end,
            };
            let key = moved.at(Instant::at(0)).0;
            run.envelope.key_on(Instant::at(0), &parameters, &settings, key, offset);
            for n in 1..=samples {
                moved.over(&mut run.keys, Instant::at(n - 1), 1.0);
                run.advance(Instant::at(n - 1));
                moved = moved.to(Instant::at(n));
            }
            run.envelope.level(Instant::at(samples), offset)
        };
        if let Some(level) = run(-1e6, samples) {
            assert_eq!(run(level, samples), Some(level));
            run(level, samples + 2);
            met += 1;
        }
    }
    assert!(met > 200, "{met} levels met");
}

#[test]
fn a_knee_and_an_arrival_within_one_sample_come_in_their_order() {
    // Segment 1 rises by 0.64 of a step across the knee, 4096, within the sample
    // in which it starts, and waits at its target (MATH §4.3, §4.4): the end of
    // segment 0, the knee, where the curvature falls by a 256th of the speed's
    // square, and the arrival, where the slope falls to 0, in that order; in
    // closed form where the rates' key holds still, and driven where it moves
    // under a rate scaling of 0, which leaves the speed as it is, alike.
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [99.0, 99.0, 60.0, 60.0],
        levels: [97.0, 97.01, 90.0, 0.0],
        rate_scaling: 0.0,
    };
    let (sample_rate, start) = (settings.sample_rate, Instant::at(0));
    let below = keptone_engine::level::envelope(97.0).expect("a level");
    let offset = 4095.9 + 4256.0 - below;
    let step = speed(rate(99.0, 0.0, 60.0), settings.clock_hz, settings.rate_law) / sample_rate;
    let pitch = peg::Parameters {
        rates: [pitch_rate(0.01, sample_rate); 4],
        levels: [99.0, 50.0, 50.0, 50.0],
    };
    let found = [false, true].map(|moving| {
        let mut moved = Moved {
            key: 60.0,
            pitch: PitchEnvelope::new(&pitch, start),
            parameters: pitch,
            portamento: Portamento::Still,
            rate: sample_rate,
        };
        if moving {
            moved.pitch.key_on(start, &pitch, sample_rate);
        }
        let mut run = Crossed {
            envelope: Envelope::new(&parameters, offset, start),
            keys: Keys::new(16).expect("memory"),
            parameters,
            settings,
            offset: Offset {
                still: Some(offset),
                ramp: None,
            },
            end: -1e6,
        };
        run.envelope.key_on(start, &parameters, &settings, 60.0, offset);
        let end = run.envelope.end().expect("segment 0 ends").sample();
        let mut found = Vec::new();
        for n in 0..=end {
            let from = Instant::at(n);
            moved.over(&mut run.keys, from, 1.0);
            assert_eq!(run.keys.still().is_none(), moving);
            found = run.advance(from);
            moved = moved.to(Instant::at(n + 1));
        }
        found
    });
    for corners in &found {
        let [ended, knee, arrival] = corners[..] else {
            panic!("the end of segment 0, the knee and the arrival, not {corners:?}")
        };
        assert!(ended.at < knee.at && knee.at < arrival.at, "{corners:?}");
        let sides = |corner: &Corner| [corner.before, corner.after].map(|jet| jet.expect("a level"));
        let [before, after] = sides(&knee);
        assert!((before.value - 4096.0).abs() <= 1e-9 && (after.value - 4096.0).abs() <= 1e-9);
        assert!((after.curvature - before.curvature - step * step / 256.0).abs() <= 1e-12);
        let [before, after] = sides(&arrival);
        assert!(
            (before.slope - step).abs() <= 1e-12 && after.slope == 0.0,
            "{arrival:?}"
        );
    }
    let near = |one: &Corner, other: &Corner| one.at.samples_since(other.at).abs() <= 1e-11;
    let [closed, driven] = &found;
    assert!(
        closed.iter().zip(driven).all(|(one, other)| near(one, other)),
        "{found:?}"
    );
}

#[test]
fn a_moving_key_gives_the_level_s_curvature_on_the_side_that_is_asked_for() {
    // The jet of a fall whose rates' key moves through a whole key at which ρ
    // bends (MATH §4.1, §10.10): its curvature the speed's slope in time on the
    // side from which the key comes just before the instant, and on the side
    // toward which it goes just after it, by the rate law half a key away on
    // that side, ρ being linear up to there.
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let parameters = Parameters {
        rates: [99.0, 60.0, 60.0, 60.0],
        levels: [99.0, 0.0, 0.0, 0.0],
        rate_scaling: 7.0,
    };
    let offset = 4064.0;
    let mut envelope = Envelope::new(&parameters, offset, Instant::at(0));
    envelope.key_on(Instant::at(0), &parameters, &settings, 60.0, offset);
    let mut keys = Keys::new(16).expect("memory");
    keys.hold(60.0);
    let mut at = Instant::at(0);
    while envelope.stage() == Stage::Segment(0) {
        envelope.run(at, &keys, &parameters, &settings, |_| offset, |_| {});
        at = at.after(1.0).expect("an instant");
    }
    let step = |key: f64| speed(rate(60.0, 7.0, key), settings.clock_hz, settings.rate_law) / settings.sample_rate;
    let mut bends = 0;
    for key in 57..66_u8 {
        let key = f64::from(key);
        let sides = [step(key) - step(key - 0.5), step(key + 0.5) - step(key)].map(|rise| 2.0 * rise);
        bends += u32::from((sides[0] - sides[1]).abs() > 1e-6);
        for slope in [2.5, -2.5] {
            for before in [true, false] {
                let jet = envelope
                    .jet_moving((at, offset), &parameters, &settings, (key, slope, before))
                    .expect("a level");
                let quickening = slope * sides[usize::from((slope > 0.0) != before)];
                let what = format!("at {key}, moving by {slope}, before: {before}");
                assert!((jet.slope + step(key)).abs() <= 1e-12, "{what}: {jet:?}");
                assert!(
                    (jet.curvature + quickening).abs() <= 1e-12,
                    "{what}: {jet:?} for {quickening}"
                );
            }
        }
    }
    assert!(bends >= 5, "{bends} keys at which ρ bends");
}

#[test]
fn a_search_out_of_halvings_takes_the_rest_as_monotone() {
    // The attacks that a ramp turns within a sample, crossing an end level 0.02
    // or 0.001 below their peak on either side of it (MATH §4.7, §10.10), the
    // first of the references' scenarios: their pairs of crossings are found by
    // halving the sample a few times, and left where the search has one halving
    // alone, both of a pair, so that whether the operator sounds goes on from
    // corner to corner and from sample to sample as its level at each sample's
    // instant says ([`Crossed::advance`]).
    let mut counts = [0, 0];
    for (count, limit) in counts.iter_mut().zip([256, 1]) {
        let mut lines: VecDeque<_> = lines(include_str!("data/crossing.txt")).into();
        for _ in 0..4 {
            let (word, x) = lines.pop_front().expect("a scenario");
            assert_eq!(word, "scenario");
            let settings = Settings {
                sample_rate: x[0],
                clock_hz: x[1],
                rate_law: RateLaw::Dx7,
                attack_jump: x[3] > 0.0,
                waits: x[4] > 0.0,
            };
            let parameters = parameters(&x[5..14]);
            let (key, still) = (x[14], x[15]);
            let mut keys = Keys::new(limit).expect("memory");
            keys.hold(key);
            let mut run = Crossed {
                envelope: Envelope::new(&parameters, still, Instant::at(0)),
                keys,
                parameters,
                settings,
                offset: Offset {
                    still: Some(still),
                    ramp: None,
                },
                end: x[16],
            };
            for n in 0..200 {
                let at = Instant::at(n);
                if let Some(from) = n.checked_sub(1) {
                    let found = run.advance(Instant::at(from));
                    *count += found.iter().filter_map(Crossed::crossing).count();
                }
                while let Some((word, x)) = lines.front()
                    && word != "scenario"
                    && x[usize::from(word == "crossing")] <= f64::from(u32::try_from(n).expect("a few"))
                {
                    if word == "key_on" {
                        run.envelope.key_on(at, &run.parameters, &run.settings, key, still);
                    } else if word == "ramp" {
                        run.offset.ramp = Some(Ramped {
                            start: at,
                            target: x[1],
                            difference: x[2],
                            glide: x[3],
                            silent: x[4] > 0.0,
                        });
                    }
                    lines.pop_front();
                }
            }
            while lines.front().is_some_and(|(word, _)| word != "scenario") {
                lines.pop_front();
            }
        }
    }
    assert!(
        counts[0] >= counts[1] + 2 && (counts[0] - counts[1]) % 2 == 0,
        "{counts:?} crossings with 256 halvings and with one"
    );
}
