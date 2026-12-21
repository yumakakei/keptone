// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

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
//! within the bounds of the script (§10.10); the values that the envelope
//! gives exactly; and the levels that an end gives on either side of it, which
//! a kernel's jumps take (§10.9).

use keptone_engine::eg::RateLaw;
use keptone_engine::eg::envelope::{Corner, Crossing, Envelope, Parameters, Settings, Stage};
use keptone_engine::jet::Jet;
use keptone_engine::time::Instant;
use keptone_math::MinMax;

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

/// A scenario's lines: each a word and its numbers.
fn lines() -> Vec<(String, Vec<f64>)> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    include_str!("data/envelope.txt")
        .lines()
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
            .inside(self.checked, until, |_| offset, None, |corner| found.push(corner));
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
            } else if before.slope.to_bits() == after.slope.to_bits() {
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
    /// bit for bit, and its slope and curvature within the bounds of the
    /// references, each given as its high and low parts and its bound; the
    /// worst of their errors over their bounds.
    fn jet_within(&self, at: u64, level: f64, x: &[f64]) -> f64 {
        let jet = self
            .envelope
            .jet(Instant::at(at), self.offset)
            .expect("a jet where there is a level");
        assert_eq!(jet.value.to_bits(), level.to_bits(), "the jet's value at {at}");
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
    for (word, x) in lines() {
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

#[test]
fn an_end_gives_the_level_on_either_side_of_it() {
    // A segment's end gives T just before it and just after (MATH §4.5,
    // §10.9): where the next segment rises from below 1716, the jump of §4.3
    // between them; where it falls, and where segment 2 ends into the hold,
    // the same level; and nothing while it holds.
    use keptone_engine::eg::{JUMP, jump};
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
    assert_eq!(second.after, Some(jump(low, target(99.0).expect("a level"))));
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
fn corners_are_found_where_the_key_holds_still_at_the_piece_s() {
    // The corners of an envelope inside a sample are those of its closed form,
    // found where the rates' key holds still over the sample at the key at
    // which its piece's speed was taken; elsewhere the run drives it, and
    // none are found (MATH §10.10).
    use keptone_engine::pieces::Keys;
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
    let found = |keys: &Keys| {
        let mut found = Vec::new();
        let taken = envelope.corners(from, keys, &parameters, &settings, (|_| offset, None), |corner| {
            found.push(corner);
        });
        (taken, found)
    };
    keys.hold(60.0);
    let (taken, corners) = found(&keys);
    assert!(taken);
    assert_eq!(corners.len(), 1, "{corners:?}");
    assert_eq!(corners[0].at, end);
    for key in [61.0, 60.000_000_000_001] {
        keys.hold(key);
        assert_eq!(found(&keys), (false, Vec::new()), "at the key {key}");
    }
}

/// What an envelope run through two notes gives at its corners with an end
/// level (MATH §4.6, §10.10), the count of its crossings, falling and rising,
/// and of the samples in which a crossing and another corner lie: each
/// crossing within a piece of law, T the same on both sides and at the end
/// level within 64u of max(|T|, 4096), its slope falling in a fall and rising
/// in an attack; the corners of each sample in the order of their instants;
/// and none where no end level is given. The run's offset passes the key-on's
/// by `moved`, as a change of the offset moves T, from the key-on's segment on.
fn crossings(parameters: &Parameters, (offset, moved): (f64, f64), end: f64) -> ([usize; 2], usize) {
    use keptone_engine::pieces::Keys;
    let settings = Settings {
        sample_rate: 48_000.0,
        clock_hz: 49_096.0,
        rate_law: RateLaw::Dx7,
        attack_jump: true,
        waits: true,
    };
    let mut keys = Keys::new(16).expect("memory");
    keys.hold(60.0);
    let u = f64::EPSILON / 2.0;
    let running = offset + moved;
    let mut envelope = Envelope::new(parameters, offset, Instant::at(0));
    let (mut ways, mut shared) = ([0, 0], 0);
    for n in 1..=60_000_u64 {
        let from = Instant::at(n - 1);
        let mut none = 0;
        envelope.corners(from, &keys, parameters, &settings, (|_| running, None), |corner| {
            none += usize::from(corner.crossing.is_some());
        });
        assert_eq!(none, 0, "a crossing with no end level at {n}");
        let mut found: Vec<Corner> = Vec::new();
        envelope.corners(from, &keys, parameters, &settings, (|_| running, Some(end)), |corner| {
            found.push(corner);
        });
        assert!(
            found.windows(2).all(|pair| pair[0].at <= pair[1].at),
            "corners out of order at {n}: {found:?}"
        );
        for corner in &found {
            let Some(way) = corner.crossing else {
                continue;
            };
            let (before, after) = (corner.before.expect("a level"), corner.after.expect("a level"));
            assert_eq!(before, after, "T the same on either side at {n}");
            let bound = 64.0 * u * before.value.abs().at_least(4096.0);
            assert!(
                (before.value - end).abs() <= bound,
                "T {} at the end level {end} at {n}",
                before.value
            );
            match way {
                Crossing::Falling => assert!(before.slope < 0.0, "a fall at {n}: {before:?}"),
                Crossing::Rising => assert!(before.slope > 0.0, "an attack at {n}: {before:?}"),
            }
            ways[usize::from(way == Crossing::Rising)] += 1;
            shared += usize::from(found.len() > 1);
        }
        envelope.run(from, &keys, parameters, &settings, |_| running, |_| {});
        if n == 10 || n == 30_000 {
            envelope.key_on(Instant::at(n), parameters, &settings, 60.0, offset);
        }
        if n == 20_000 || n == 50_000 {
            envelope.key_off(Instant::at(n), parameters, &settings, 60.0, offset);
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
