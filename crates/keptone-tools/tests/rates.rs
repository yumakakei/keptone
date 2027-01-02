// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How far two renders of one signal lie from each other (docs/MATH.md §16.1): the measure
//! against its definition, each bin summed by itself; next to nothing between a note's
//! renders at two rates, and as much as two notes differ by between theirs; and what gives no
//! measure.

use std::ffi::OsString;

use keptone_math::kernel::Kernel;
use keptone_math::{cos2pi, log2, sin2pi};
use keptone_model::syx::{self, Channel};
use keptone_model::voice::{Value as Parameter, Voice};
use keptone_tools::rates::{Error, apart, measure};
use keptone_tools::render::{self, Frames, Options, Source};

/// A dump of a voice whose first operator is modulated by the second.
fn source() -> Vec<u8> {
    let mut voice = Voice::init();
    voice.operators[1].output_level = Parameter::new(75.0).expect("a value");
    voice.operators[1].velocity_sensitivity = Parameter::new(4.0).expect("a value");
    syx::write_voice(&voice, Channel::new(0).expect("a channel"), syx::Export::default()).0
}

/// The options of a note of 20 ms at a rate, with more arguments.
fn options(rate: &str, more: &[&str]) -> Options {
    let words = [&["in.syx", "--hold", "0.02", "--rate", rate], more].concat();
    let words: Vec<OsString> = words.iter().map(OsString::from).collect();
    render::parse_options(&words).expect("options")
}

/// The frames of the note.
fn frames(rate: &str, more: &[&str]) -> Frames {
    render::frames(Source::Syx(&source()), &options(rate, more)).expect("frames")
}

/// An index as binary64.
fn real(value: usize) -> f64 {
    f64::from(u32::try_from(value).expect("a few thousand"))
}

/// |a|².
fn norm(a: (f64, f64)) -> f64 {
    a.0 * a.0 + a.1 * a.1
}

/// A bin of a channel's transform over T seconds as it is defined, 1/fₛ Σ x[n] e^(−2πikn/N) over
/// the samples' instants n, those before the latency below 0, on the circle of N samples.
fn bin(frames: &Frames, channel: usize, (length, rate): (usize, f64), k: usize) -> (f64, f64) {
    let channels = usize::from(frames.channels);
    let samples = frames.samples.iter().skip(channel).step_by(channels);
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &x) in samples.enumerate() {
        let place = (n + length - frames.latency) * k % length;
        let turn = real(place) / real(length);
        re += x * cos2pi(turn);
        im -= x * sin2pi(turn);
    }
    (re / rate, im / rate)
}

#[test]
fn the_measure_is_its_definition() {
    // Two notes that differ by a step of their velocity, at 9 and 12 kHz, both multiples of
    // 300 Hz: over T, the least multiple of 1/300 s that holds both, up to the passband of the
    // lower rate, over both channels.
    let (one, other) = (frames("9000", &["--velocity", "99"]), frames("12000", &[]));
    let (low, high) = (9000.0, 12_000.0);
    let steps = |frames: &Frames, grid: usize| (frames.samples.len() / usize::from(frames.channels)).div_ceil(grid);
    let steps = steps(&one, 30).max(steps(&other, 40));
    let kernel = Kernel::new(one.configuration.kernel_half()).expect("a kernel");
    let (passband, seconds) = (kernel.passband() * low, real(steps) / 300.0);
    assert!(passband > 2000.0 && passband < low / 2.0, "{passband} Hz");
    let (mut residual, mut whole) = (0.0, 0.0);
    for channel in 0..2 {
        for k in (0..).take_while(|&k| real(k) <= passband * seconds) {
            let a = bin(&one, channel, (30 * steps, low), k);
            let b = bin(&other, channel, (40 * steps, high), k);
            residual += norm((a.0 - b.0, a.1 - b.1));
            whole += norm(b);
        }
    }
    let expected = 10.0 * log2(residual / whole) / log2(10.0);
    let given = apart(&one, &other).expect("a measure");
    assert!((given - expected).abs() <= 1e-8, "{given} against {expected}");
    assert!(expected > -80.0 && expected < -20.0, "{expected}");
}

#[test]
fn two_rates_hold_one_signal() {
    // 10⁻¹³ of the note at most between its renders at two rates, one no multiple of the other
    // among them.
    let bytes = source();
    for (rate, other) in [("44100", 48_000.0), ("48000", 96_000.0), ("9000", 44_100.0)] {
        let given = measure(Source::Syx(&bytes), &options(rate, &[]), other).expect("a measure");
        assert!(given < -260.0, "{rate} Hz against {other} Hz: {given} dB");
    }
}

#[test]
fn what_cannot_be_measured_is_refused() {
    let whole = frames("9000", &[]);
    // A render cut before its end, a rate that is no multiple of 300 Hz, and a render of nothing.
    let cut = frames("9000", &["--max-seconds", "0.03"]);
    assert_eq!(apart(&cut, &whole), Err(Error::Unended));
    assert_eq!(apart(&whole, &cut), Err(Error::Unended));
    let between = frames("9100", &[]);
    assert_eq!(apart(&between, &whole), Err(Error::Rate(9100.0)));
    let silent = frames("9000", &["--set", "output.gain=0"]);
    assert_eq!(apart(&whole, &silent), Err(Error::Silent));
    // A render that the engine refuses.
    let refused = options("9000", &["--set", "tuning.source=mts-esp"]);
    let given = measure(Source::Syx(&source()), &refused, 18_000.0);
    assert!(
        matches!(given, Err(Error::Render(render::Error::Refused(_)))),
        "{given:?}"
    );
    for error in [Error::Unended, Error::Rate(9100.0), Error::Silent, Error::Memory] {
        assert_ne!(error.to_string(), "");
    }
}
