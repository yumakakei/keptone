// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The LFO and the random source (docs/MATH.md §6) against the exact values of
//! their laws at binary64 inputs and the scenarios that
//! `scripts/lfo_references.py` ran in exact arithmetic (`tests/data/lfo.txt`):
//! the random source's values, a part's streams, and the sample-and-hold values
//! and phases of its outputs exactly; the frequency, the waves and the delay's
//! stages within the bounds that their functions document; and at every sample
//! of a scenario, in the order of its time, the phase and the fade within the
//! bounds of their errors that the script followed, the count of the values
//! drawn and the value that the sample and hold holds exactly, and each wave
//! its shape at the phase; the same of an LFO whose speed and DELAY go to new values in lines (§0.8), and
//! to others while they are on their way; and the values that the LFO gives exactly.

use std::collections::HashSet;

use keptone_engine::lfo::{Clock, Lfo, frequency, shape, stages};
use keptone_engine::positions::Pace;
use keptone_engine::random::{self, Streams};
use keptone_engine::time::Instant;
use keptone_math::MinMax;
use keptone_model::voice::Wave;

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// The bounds below are first order in u; their terms of the order of u² are
/// far below this share of them.
const SECOND_ORDER: f64 = 1.0 + 1e-6;

/// The least subnormal, 2⁻¹⁰⁷⁴, beside a relative bound, for a result in the
/// subnormal range.
const SUBNORMAL: f64 = f64::from_bits(1);

/// 2⁻⁹⁰⁰, below which a sine may be 4u or four of the least subnormals off.
const TINY: f64 = f64::from_bits((1023 - 900) << 52);

/// The rate F of the firmware's timer, 9.4265 MHz/(8·3165), within u.
const TICK: f64 = 9_426_500.0 / 25_320.0;

/// The waves in the order of the references.
const WAVES: [Wave; 6] = [
    Wave::Triangle,
    Wave::SawDown,
    Wave::SawUp,
    Wave::Square,
    Wave::Sine,
    Wave::SampleAndHold,
];

/// The lines of the references: each a word and its numbers' bits, u64 values
/// or binary64 ones as the file's header says.
fn lines() -> Vec<(String, Vec<u64>)> {
    let number = |word: &str| u64::from_str_radix(word, 16).expect("hexadecimal digits");
    include_str!("data/lfo.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split(' ');
            let word = words.next().expect("a word").to_owned();
            (word, words.map(number).collect())
        })
        .collect()
}

/// The binary64 of these bits.
const fn float(bits: u64) -> f64 {
    f64::from_bits(bits)
}

/// |y − (hi + lo)|: y − hi is exact where the two are close (Sterbenz), and
/// the subtraction of lo rounds at the order of u² of the result.
fn error(y: f64, hi: f64, lo: f64) -> f64 {
    ((y - hi) - lo).abs()
}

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

/// The wave of an index of the references.
fn wave(index: f64) -> Wave {
    WAVES[usize::try_from(sample(index)).expect("an index")]
}

#[test]
fn the_random_source_is_splitmix64_read_at_counters() {
    let (mut values, mut streams, mut units) = (0, 0, 0);
    for (word, x) in lines() {
        match word.as_str() {
            "value" => {
                assert_eq!(random::value(x[0], x[1]), x[2], "value({:#x}, {})", x[0], x[1]);
                values += 1;
            }
            "streams" => {
                let expected = Streams {
                    part: x[2],
                    voices: x[3],
                    phases: x[4],
                };
                assert_eq!(Streams::of(x[0], x[1]), expected, "streams({:#x}, {})", x[0], x[1]);
                streams += 1;
            }
            "unit" => {
                assert_eq!(random::sample_hold(x[0]).to_bits(), x[1], "S&H of {:#x}", x[0]);
                assert_eq!(random::phase(x[0]).to_bits(), x[2], "phase of {:#x}", x[0]);
                units += 1;
            }
            _ => {}
        }
    }
    assert!(
        values > 200 && streams > 40 && units > 100,
        "{values} {streams} {units}"
    );
    // The indices and seeds of MATH §6.3: c + 1 for the part's LFO, and for
    // its m-th note the value of index m + 1 of a part's stream as the seed of
    // the note's own, whose values of index c + 1 and k its LFO and its
    // operators take, so that no two notes and no two operators of a note take
    // the same value, at more operators than eight and more draws than 2³².
    for (stream, note) in [(0, 0), (0x0123_4567_89ab_cdef, 41), (u64::MAX, u64::MAX)] {
        assert_eq!(Streams::note(stream, note), random::value(stream, note.wrapping_add(1)));
    }
    let mut drawn = HashSet::new();
    for note in 0..1000 {
        let own = Streams::note(0x0123_4567_89ab_cdef, note);
        for index in (1..=64).chain([1 << 32, (1 << 32) + 1, u64::MAX]) {
            assert!(drawn.insert(random::value(own, index)), "{note} {index}");
        }
    }
    // The extremes of the outputs: −1 and 1 − 2⁻⁵², 0 and 1 − 2⁻⁵³.
    assert_eq!(random::sample_hold(0), -1.0);
    assert_eq!(random::sample_hold(u64::MAX), 1.0 - 2.0 * U);
    assert_eq!(random::phase(0), 0.0);
    assert_eq!(random::phase(u64::MAX), 1.0 - U);
    println!("{values} values, {streams} streams, {units} outputs");
}

#[test]
fn the_frequency_the_waves_and_the_stages_within_their_bounds() {
    let (mut frequencies, mut shapes, mut delays, mut worst) = (0, 0, 0, 0.0_f64);
    for (word, x) in lines() {
        let x: Vec<f64> = x.into_iter().map(float).collect();
        let checks: Vec<(f64, f64, f64, f64)> = match word.as_str() {
            "frequency" => {
                frequencies += 1;
                vec![(frequency(x[0]), x[1], x[2], x[3] * x[1] + SUBNORMAL)]
            }
            "shape" => {
                shapes += 1;
                let wave = wave(x[0]);
                // The triangle within u, the saws within u/2, the square and
                // the held value exact, and the sine within 1.01u, or 4u or four
                // of the least subnormals below 2⁻⁹⁰⁰.
                let limit = match wave {
                    Wave::Triangle => U,
                    Wave::SawDown | Wave::SawUp => U / 2.0,
                    Wave::Square | Wave::SampleAndHold => 0.0,
                    Wave::Sine if x[3].abs() < TINY => (4.0 * U * x[3].abs()).at_least(4.0 * SUBNORMAL),
                    Wave::Sine => 1.01 * U * x[3].abs(),
                };
                vec![(shape(wave, x[1], x[2]), x[3], x[4], limit)]
            }
            "stages" => {
                delays += 1;
                let (wait, rise) = stages(x[0]).expect("a delay");
                // 3u at whole DELAYs and 5u between them, and half the least
                // subnormal where a stage is subnormal.
                let relative = if x[0].fract() == 0.0 { 3.0 * U } else { 5.0 * U };
                vec![
                    (wait, x[1], x[2], relative * x[1] + SUBNORMAL),
                    (rise, x[3], x[4], relative * x[3] + SUBNORMAL),
                ]
            }
            "nodelay" => {
                delays += 1;
                assert_eq!(stages(x[0]), None, "stages({:e})", x[0]);
                continue;
            }
            _ => continue,
        };
        for (y, hi, lo, limit) in checks {
            let limit = limit * SECOND_ORDER;
            let e = error(y, hi, lo);
            assert!(
                e <= limit,
                "{word}({:e}, ...): {y:e}, exactly {hi:e}, error {e:e} > {limit:e}",
                x[0]
            );
            if limit > 0.0 {
                worst = worst.at_least(e / limit);
            }
        }
    }
    assert!(
        frequencies > 800 && shapes > 1500 && delays > 400,
        "{frequencies} {shapes} {delays}"
    );
    println!("{frequencies} frequencies, {shapes} shapes, {delays} delays, the worst error {worst:.3} of its bound");
}

/// An LFO's settings at a rate.
fn clock(sample_rate: f64) -> Clock {
    Clock {
        sample_rate,
        steps: 1 << 20,
    }
}

/// A line over so many samples.
const fn over(samples: f64) -> Pace {
    Pace { samples, hosted: false }
}

/// An LFO from sample 0 on at a rate, a speed, a stream's seed and an index before its values, whose numbers are at
/// their new values at once.
fn lfo(rate: f64, speed: f64, stream: u64, base: u64) -> Lfo {
    Lfo::new(Instant::at(0), (speed, 0.0), clock(rate), stream, base)
}

/// A key-on at a DELAY that it has from there on.
fn key_on(lfo: &mut Lfo, at: Instant, sync: bool, delay: f64) {
    lfo.set_delay(at, delay, Pace::AT_ONCE);
    lfo.key_on(at, sync);
}

#[test]
fn the_lfo_runs_its_scenarios_as_the_references_do() {
    let (mut scenarios, mut samples, mut worst_phase, mut worst_fade) = (0, 0, 0.0_f64, 0.0_f64);
    let mut run: Option<Lfo> = None;
    for (word, bits) in lines() {
        let x: Vec<f64> = bits.iter().copied().map(float).collect();
        match word.as_str() {
            "value" | "streams" | "unit" | "frequency" | "shape" | "stages" | "nodelay" | "lines" | "toward"
            | "read" => {}
            "scenario" => {
                run = Some(lfo(x[0], x[1], bits[2], bits[3]));
                scenarios += 1;
            }
            "key_on" => {
                let state = run.as_mut().expect("a scenario first");
                let at = Instant::at(sample(x[0]));
                key_on(state, at, x[1] != 0.0, x[2]);
            }
            "speed" => {
                let state = run.as_mut().expect("a scenario first");
                state.set_speed(Instant::at(sample(x[0])), x[1], Pace::AT_ONCE);
            }
            "delay" => {
                let state = run.as_mut().expect("a scenario first");
                state.set_delay(Instant::at(sample(x[0])), x[1], Pace::AT_ONCE);
            }
            "sample" => {
                let state = run.as_ref().expect("a scenario first");
                let n = sample(x[0]);
                let at = Instant::at(n);
                let turns = state.turns(at);
                let e = error(turns, x[1], x[2]);
                let limit = x[3] * SECOND_ORDER;
                assert!(e <= limit, "phase at {n}: {turns}, exactly {}: {e:e} > {limit:e}", x[1]);
                worst_phase = worst_phase.at_least(e / limit);
                assert_eq!(state.draws(at), bits[4], "values drawn by {n}");
                assert_eq!(state.wave(at, Wave::SampleAndHold), x[5], "S&H at {n}");
                for wave in &WAVES[..5] {
                    // Each within 1.01u of itself, of 1 at the most.
                    let apart = (state.wave(at, *wave) - shape(*wave, turns, 0.0)).abs();
                    assert!(apart <= 2.0 * f64::EPSILON, "{wave:?} at {n}");
                }
                let fade = state.fade(at);
                let e = error(fade, x[6], x[7]);
                let limit = x[8] * SECOND_ORDER;
                assert!(e <= limit, "fade at {n}: {fade}, exactly {}: {e:e} > {limit:e}", x[6]);
                if limit > 0.0 {
                    worst_fade = worst_fade.at_least(e / limit);
                }
                samples += 1;
            }
            other => panic!("a line of {other}"),
        }
    }
    assert!(
        scenarios >= 100 && samples > 3000,
        "{scenarios} scenarios, {samples} samples"
    );
    println!(
        "{scenarios} scenarios, {samples} samples: the worst error of the phase {worst_phase:.3} of its bound, of the fade {worst_fade:.3}"
    );
}

#[test]
fn an_lfo_goes_along_the_lines_of_its_speed_and_its_delay() {
    // As its engine has it, which takes it on at the end of every quantum, and as it goes on from its last
    // event alone.
    let mut run: Option<[Lfo; 2]> = None;
    let (mut now, mut pace) = (0, Pace::AT_ONCE);
    let (mut read, mut fading, mut worst_phase, mut worst_fade) = (0, 0, 0.0_f64, 0.0_f64);
    for (word, bits) in lines() {
        let x: Vec<f64> = bits.iter().copied().map(float).collect();
        if word == "lines" {
            let mut lfo = Lfo::new(Instant::at(0), (x[2], x[3]), clock(x[0]), bits[4], 0);
            lfo.key_on(Instant::at(0), true);
            (run, now, pace) = (Some([lfo; 2]), 0, over(x[1]));
            continue;
        }
        if !matches!(word.as_str(), "toward" | "read") {
            continue;
        }
        let [settled, alone] = run.as_mut().expect("an LFO first");
        let (n, at) = (sample(x[0]), Instant::at(sample(x[0])));
        while now + 16 <= n {
            now += 16;
            settled.settle(Instant::at(now));
        }
        for lfo in [settled, alone] {
            if word == "toward" {
                lfo.set_speed(at, x[1], pace);
                lfo.set_delay(at, x[2], pace);
                continue;
            }
            // The first key-on drew a value.
            assert_eq!(lfo.draws(at), bits[4] + 1, "values drawn by {n}");
            let (phase, fade) = (error(lfo.turns(at), x[1], x[2]), error(lfo.fade(at), x[5], x[6]));
            assert!(
                phase <= x[3],
                "phase at {n}: {} for {}, {phase:e} > {:e}",
                lfo.turns(at),
                x[1],
                x[3]
            );
            assert!(
                fade <= x[7],
                "fade at {n}: {} for {}, {fade:e} > {:e}",
                lfo.fade(at),
                x[5],
                x[7]
            );
            (worst_phase, worst_fade) = (worst_phase.at_least(phase / x[3]), worst_fade.at_least(fade / x[7]));
            read += 1;
            fading += u32::from(x[5] > 0.0 && x[5] < 1.0);
        }
    }
    println!(
        "{read} read, {fading} of them fading, the worst phase {worst_phase:.3} of its bound, fade {worst_fade:.3}"
    );
    assert!(read > 3000 && fading > 400, "{read}, {fading}");
}

/// More whole steps than it may follow leave it where it is, and it goes on from there once they are
/// passed.
#[test]
fn an_lfo_stands_still_over_more_steps_than_it_may_follow() {
    let clock = Clock {
        sample_rate: 48_000.0,
        steps: 1000,
    };
    let run = |to: f64| {
        let mut lfo = Lfo::new(Instant::at(0), (0.0, 0.0), clock, 1, 0);
        lfo.set_speed(Instant::at(0), to, over(100.0));
        lfo
    };
    // Ten steps a sample are followed for a hundred samples, and a few more for less.
    let (within, beyond) = (run(999.0), run(1100.0));
    assert!(within.turns(Instant::at(100)) > 0.0 && within.passed(Instant::at(100)) == 999);
    assert!(beyond.turns(Instant::at(90)) > 0.0);
    assert_eq!(
        (beyond.turns(Instant::at(100)), beyond.draws(Instant::at(100))),
        (0.0, 0)
    );
    assert_eq!(beyond.passed(Instant::at(100)), 1100);
    // Of a way of its own and a host's line beside it both count, though they take the speed up and back: it passes
    // the steps from 0 to 500 and those from there to 0.
    let mut turning = lfo(48_000.0, 0.0, 7, 0);
    turning.set_speed(Instant::at(0), 1000.0, over(8.0));
    turning.set_speed(Instant::at(0), 0.0, Pace::hosted(16.0));
    assert_eq!(turning.passed(Instant::at(16)), 2000);
    assert!(beyond.turns(Instant::at(101)) > 0.0 && beyond.wave(Instant::at(101), Wave::Sine).is_finite());
}

/// A voice's own LFO has the speed to which the part's is on its way from its start on, as its note
/// has every new value; without LFO SYNC it goes along with the part's.
#[test]
fn a_voice_s_own_lfo_starts_at_the_new_speed() {
    let clock = Clock {
        sample_rate: 48_000.0,
        steps: 1000,
    };
    let mut part = Lfo::new(Instant::at(0), (60.0, 0.0), clock, 1, 0);
    part.set_speed(Instant::at(0), 99.0, over(1000.0));
    let (start, later) = (Instant::at(500), Instant::at(900));
    let own = |sync| Lfo::of_voice(&part, start, sync, (99.0, 0.0), 2, 3);
    let gone = frequency(99.0) * 400.0 / 48_000.0;
    let turns = own(true).turns(later);
    assert!((turns - gone).abs() <= 1e-15, "{turns}, {gone}");
    assert_eq!(own(false).turns(later).to_bits(), part.turns(later).to_bits());
}

/// Where the part's speed and its DELAY go along a host's lines, a voice's own LFO goes along them from its
/// start on: as one that starts there at what they are at that instant and has as many samples left to
/// their ends, or to its own, which lies as far from the part's all the way; and without LFO SYNC from
/// the part's phase there.
#[test]
fn a_voice_s_own_lfo_goes_along_a_host_s_lines() {
    let clock = Clock {
        sample_rate: 48_000.0,
        steps: 1000,
    };
    let hosted = Pace {
        samples: 1000.0,
        hosted: true,
    };
    let (first, start) = (Instant::at(0), Instant::at(400));
    let mut part = Lfo::new(first, (60.0, 5.0), clock, 1, 0);
    part.set_speed(first, 99.0, hosted);
    part.set_delay(first, 15.0, hosted);
    for (speed, delay) in [(99.0, 15.0), (80.0, 12.0)] {
        let [own, along] = [true, false].map(|sync| Lfo::of_voice(&part, start, sync, (speed, delay), 2, 3));
        let there = (60.0 + 0.4 * 39.0 + (speed - 99.0), 5.0 + 0.4 * 10.0 + (delay - 15.0));
        let mut expected = Lfo::new(start, there, clock, 1, 0);
        expected.key_on(start, true);
        expected.set_speed(start, speed, over(600.0));
        expected.set_delay(start, delay, over(600.0));
        let mut fading = 0;
        for sample in (400..20_000).step_by(7).map(Instant::at) {
            let turns = expected.turns(sample);
            for apart in [
                own.turns(sample) - turns,
                along.turns(sample) - part.turns(start) - turns,
            ] {
                assert!((apart - apart.round()).abs() <= 1e-12, "{sample:?}: {apart}");
            }
            let [a, b] = [&own, &expected].map(|lfo| lfo.fade(sample));
            assert!((a - b).abs() <= 1e-12, "{sample:?}: {a}, {b}");
            fading += u32::from(a > 0.0 && a < 1.0);
        }
        assert!(fading > 0, "never fades");
    }
}

/// What a fade says at an instant of where its stages end is where they do, though its DELAY has come to rest by two ways
/// at once, a jump's and that of a host's line after it, of which either is over first.
#[test]
fn a_fade_that_rests_after_two_ways_says_where_its_stages_end() {
    for line in [300.0, 476.0, 700.0] {
        let mut lfo = Lfo::new(Instant::at(0), (60.0, 5.0), clock(48_000.0), 1, 0);
        lfo.key_on(Instant::at(0), true);
        lfo.set_delay(Instant::at(100), 14.0, over(480.0));
        lfo.set_delay(Instant::at(100), 18.0, Pace::hosted(line));
        let from = Instant::at(900);
        let says = lfo.fading(from);
        let (rise, full) = (says.rise.expect("it waits"), says.full.expect("it waits"));
        let at = |samples: f64| lfo.fade(from.after(samples).expect("an instant"));
        assert!(says.depth.to_bits() == 0 && (full - rise - says.length).abs() < 1e-9);
        assert!(
            at(rise - 1e-6).to_bits() == 0 && at(rise + 1e-6) > 0.0,
            "{line}: {rise}"
        );
        assert!((at(rise.midpoint(full)) - 0.5).abs() < 1e-12, "{line}: {rise}, {full}");
        assert!(at(full - 1e-6) < 1.0 && at(full + 1e-6).to_bits() == 1.0_f64.to_bits());
    }
}

/// What a legato on such a line gives a voice's own LFO, another key's speed and DELAY, has it go along the
/// line too, from as far beside where the part's is there as they lie from the part's ends; and a whole
/// patch, which ends the lines, has both there at once. Its phase and its fade go on.
#[test]
fn a_legato_and_a_whole_patch_give_a_voice_s_own_lfo_its_speeds() {
    let clock = Clock {
        sample_rate: 48_000.0,
        steps: 1000,
    };
    let hosted = Pace {
        samples: 1000.0,
        hosted: true,
    };
    let (first, then) = (Instant::at(0), Instant::at(400));
    let mut part = Lfo::new(first, (60.0, 25.0), clock, 1, 0);
    part.set_speed(first, 99.0, hosted);
    part.set_delay(first, 35.0, hosted);
    let mut before = Lfo::new(first, (70.0, 30.0), clock, 1, 0);
    before.key_on(first, true);
    // One that is on its way to the values that it is given, of which each has to be there at once.
    before.set_speed(first, 80.0, over(700.0));
    before.set_delay(first, 32.0, over(700.0));
    for shared in [Some(&part), None] {
        let mut given = before;
        given.take(then, shared, (80.0, 32.0));
        let mut expected = before;
        if shared.is_some() {
            expected.set_speed(then, 60.0 + 0.4 * 39.0 - 19.0, Pace::AT_ONCE);
            expected.set_delay(then, 25.0 + 0.4 * 10.0 - 3.0, Pace::AT_ONCE);
            expected.set_speed(then, 80.0, over(600.0));
            expected.set_delay(then, 32.0, over(600.0));
        } else {
            // By way of others, since a value that is given again leaves it on its way.
            for (speed, delay) in [(1.0, 1.0), (80.0, 32.0)] {
                expected.set_speed(then, speed, Pace::AT_ONCE);
                expected.set_delay(then, delay, Pace::AT_ONCE);
            }
        }
        let mut fading = 0;
        for sample in (400..30_000).step_by(7).map(Instant::at) {
            let apart = given.turns(sample) - expected.turns(sample);
            assert!((apart - apart.round()).abs() <= 1e-12, "{sample:?}: {apart}");
            let [a, b] = [&given, &expected].map(|lfo| lfo.fade(sample));
            assert!((a - b).abs() <= 1e-12, "{sample:?}: {a}, {b}");
            fading += u32::from(a > 0.0 && a < 1.0);
        }
        assert!(fading > 0, "never fades");
    }
}

/// A key-on starts the delay again and leaves DELAY on its way: from there on the fade is that of an
/// LFO whose DELAY sets out from there for as long as is left.
#[test]
fn a_key_on_starts_a_delay_on_its_way() {
    let clock = Clock {
        sample_rate: 48_000.0,
        steps: 1000,
    };
    let start = Instant::at(400);
    let mut given = Lfo::new(Instant::at(0), (30.0, 10.0), clock, 1, 0);
    given.set_delay(Instant::at(0), 40.0, over(1000.0));
    given.key_on(start, true);
    let mut expected = Lfo::new(start, (30.0, 22.0), clock, 1, 0);
    expected.key_on(start, true);
    expected.set_delay(start, 40.0, over(600.0));
    let (mut fading, mut full) = (0, 0);
    for sample in (400..60_000).step_by(7) {
        let [a, b] = [&given, &expected].map(|lfo| lfo.fade(Instant::at(sample)));
        assert!((a - b).abs() <= 1e-12, "{sample}: {a}, {b}");
        fading += u32::from(a > 0.0 && a < 1.0);
        full += u32::from(a >= 1.0);
    }
    assert!(fading > 0 && full > 0, "{fading} fading, {full} full");
}

/// From 2⁵³ on, where binary64 tells no whole step from the next, a number on its way has none to
/// follow: so fast an LFO stands still, a delay so long goes on waiting, and one as far below 0 has
/// none.
#[test]
fn numbers_beyond_2_53_have_no_steps_to_follow() {
    let clock = Clock {
        sample_rate: 48_000.0,
        steps: 1000,
    };
    for (far, way) in [(2e16, 64.0), (2e16, -64.0), (1e300, 0.0), (-2e16, 64.0), (-1e300, 0.0)] {
        let mut lfo = Lfo::new(Instant::at(0), (far, far), clock, 1, 0);
        lfo.key_on(Instant::at(0), false);
        lfo.set_speed(Instant::at(0), far + way, over(1000.0));
        lfo.set_delay(Instant::at(0), far + way, over(1000.0));
        for at in [1, 500, 1000, 2000].map(Instant::at) {
            let expected = if far > 0.0 { 0.0 } else { 1.0 };
            assert_eq!(
                (lfo.turns(at), lfo.fade(at)),
                (0.0, expected),
                "{far:e} by {way} at {at:?}"
            );
            lfo.settle(at);
        }
    }
}

#[test]
fn the_lfo_gives_these_exactly() {
    // The frequency: 11 increments a tick at speed 0, a period of 16.0 s,
    // halving at each step below 0; 8670 at speed 99, 49.25 Hz; binary64's
    // largest finite number far beyond the scale.
    let zero = TICK * 11.0 / 65536.0;
    assert!((frequency(0.0) - zero).abs() <= 3.0 * U * zero);
    assert!((frequency(-1.0) - zero / 2.0).abs() <= 6.0 * U * zero);
    assert!((frequency(99.0) - TICK * 8670.0 / 65536.0).abs() <= 3.0 * U * frequency(99.0));
    assert!((frequency(1.5) - zero * 2.0 * 2.5_f64.sqrt()).abs() <= 8.0 * U * frequency(1.5));
    assert_eq!(frequency(1e300), f64::MAX);
    assert_eq!(frequency(f64::MAX), f64::MAX);
    // The waves at the quarters of a turn.
    for (wave, values) in [
        (Wave::Triangle, [1.0, 0.0, -1.0, 0.0]),
        (Wave::SawDown, [1.0, 0.5, 0.0, -0.5]),
        (Wave::SawUp, [-1.0, -0.5, 0.0, 0.5]),
        (Wave::Square, [-1.0, -1.0, 1.0, 1.0]),
        (Wave::Sine, [0.0, -1.0, 0.0, 1.0]),
    ] {
        for (quarter, value) in values.into_iter().enumerate() {
            let turns = [0.0, 0.25, 0.5, 0.75][quarter];
            assert_eq!(shape(wave, turns, 0.0), value, "{wave:?} at {turns}");
        }
    }
    assert_eq!(shape(Wave::Square, 0.5 - U, 0.0), -1.0);
    assert_eq!(shape(Wave::SampleAndHold, 0.3, -0.25), -0.25);
    // The delay: none at or below 0; DELAY 99 2.75 s and 0.69 s, DELAY 1 38 ms
    // each; t₁ at binary64's largest finite number from DELAY 16 461 on.
    assert_eq!(stages(0.0), None);
    assert_eq!(stages(-1.0), None);
    let (wait, rise) = stages(99.0).expect("a delay");
    assert!((wait - 1024.0 / TICK).abs() <= 4.0 * U * wait);
    assert!((rise - 256.0 / TICK).abs() <= 4.0 * U * rise);
    let (wait, rise) = stages(1.0).expect("a delay");
    assert!((wait - 65536.0 / (4608.0 * TICK)).abs() <= 4.0 * U * wait);
    assert!((rise - 256.0 / (18.0 * TICK)).abs() <= 4.0 * U * rise);
    assert_eq!(stages(16_461.0).expect("a delay").0, f64::MAX);
    assert!(stages(16_460.0).expect("a delay").0 < f64::MAX);
    // An LFO starts at phase 0, its first value drawn, at the full depth.
    let rate = 48_000.0;
    let seed = 0x5eed;
    let start = |speed| lfo(rate, speed, seed, 0);
    let mut lfo = start(99.0);
    assert_eq!(lfo.turns(Instant::at(0)), 0.0);
    assert_eq!(lfo.draws(Instant::at(0)), 0);
    let first = random::sample_hold(random::value(seed, 1));
    assert_eq!(lfo.wave(Instant::at(0), Wave::SampleAndHold), first);
    assert_eq!(lfo.fade(Instant::at(500)), 1.0);
    // A key-on with LFO SYNC resets its phase to 0, where it draws a new value,
    // and restarts its delay, with no depth at first.
    key_on(&mut lfo, Instant::at(100), true, 99.0);
    assert_eq!(lfo.turns(Instant::at(100)), 0.0);
    assert_eq!(lfo.draws(Instant::at(100)), 1);
    assert_eq!(lfo.fade(Instant::at(100)), 0.0);
    assert_eq!(lfo.fade(Instant::at(100 + 132_000)), 0.0);
    assert!(lfo.fade(Instant::at(100 + 132_024 + 16_506)) > 0.49);
    assert_eq!(lfo.fade(Instant::at(100 + 200_000)), 1.0);
    // A change to DELAY 0 ends the delay at once; a key-on with DELAY 0 has
    // none; a key-on without LFO SYNC leaves the phase as it was.
    key_on(&mut lfo, Instant::at(300_000), false, 99.0);
    assert_eq!(lfo.fade(Instant::at(300_001)), 0.0);
    lfo.set_delay(Instant::at(300_002), 0.0, Pace::AT_ONCE);
    assert_eq!(lfo.fade(Instant::at(300_002)), 1.0);
    key_on(&mut lfo, Instant::at(300_003), false, 0.0);
    assert_eq!(lfo.fade(Instant::at(300_003)), 1.0);
    let synced = Lfo::new(Instant::at(100), (99.0, 0.0), clock(rate), seed, 0);
    assert_eq!(lfo.turns(Instant::at(300_004)), synced.turns(Instant::at(300_004)));
    // A change of speed carries the phase over without a jump.
    let before = lfo.turns(Instant::at(400_000));
    lfo.set_speed(Instant::at(400_000), 0.0, Pace::AT_ONCE);
    assert_eq!(lfo.turns(Instant::at(400_000)), before);
    // Where a sample's advance is whole, from 2⁵² up to 2⁵³ turns, the phase
    // stays at 0 and the count is the advance times the samples, modulo 2⁶⁴,
    // exactly; from 2⁵³ turns on the phase stands still, and so do its wraps.
    let step = frequency(1.8e11) / rate;
    assert!((4_503_599_627_370_496.0..9_007_199_254_740_992.0).contains(&step));
    let moving = start(1.8e11);
    for n in [1_u64, 3, (1 << 20) + 7, 1 << 40] {
        assert_eq!(moving.turns(Instant::at(n)), 0.0);
        let count = (whole(step) * u128::from(n)) & u128::from(u64::MAX);
        assert_eq!(u128::from(moving.draws(Instant::at(n))), count, "{n}");
    }
    for speed in [2.5e11, 1e300] {
        let step = frequency(speed) / rate;
        assert!(step >= 9_007_199_254_740_992.0);
        let still = start(speed);
        assert_eq!(still.turns(Instant::at(12_345)), 0.0);
        assert_eq!(still.draws(Instant::at(12_345)), 0);
    }
}

/// A whole binary64 of [0, 2¹²⁸) as an integer.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2¹²⁸) converts exactly"
)]
fn whole(value: f64) -> u128 {
    assert!(value >= 0.0 && value.fract() == 0.0, "a whole number: {value}");
    value as u128
}
