// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The zipper noise of a controller's steps (docs/MATH.md §16.2): the measure against its
//! definition, summed at each bin by itself; none where the engine moves the position for as
//! long as the steps lie apart, or for longer; and what gives no measure.

use keptone_math::kernel::Kernel;
use keptone_math::{cos2pi, log2, sin2pi};
use keptone_model::settings::{self, Settings, Value};
use keptone_tools::zipper::{DESTINATIONS, Destination, Error, LEAST, measured};

/// The host's rate, so low that the definition's sums are short.
const RATE: f64 = 8000.0;

/// The half length of the output's kernel in seconds, 160 samples.
const KERNEL: f64 = 0.02;

/// Settings of a `control.glide_s` and of the kernel.
fn settings(glide: f64) -> Settings {
    let mut settings = Settings::new();
    for (name, value) in [("control.glide_s", glide), ("output.kernel_s", KERNEL)] {
        let number = settings::number_of(name).expect("a setting");
        assert!(settings.set(number, Value::Number(value)), "{name}");
    }
    settings
}

/// |a|².
fn norm(a: (f64, f64)) -> f64 {
    a.0 * a.0 + a.1 * a.1
}

#[test]
fn the_measure_is_its_definition() {
    // The transforms at the bins of the kernel's passband of the least power of two at least
    // twice as long as the renders, each summed as it is defined.
    let passband = RATE * Kernel::new(KERNEL * RATE).expect("a kernel").passband();
    assert!(passband > 3000.0 && passband < 0.5 * RATE, "{passband} Hz");
    for (glide, apart) in [(0.0, 0.001), (0.000_25, 0.001)] {
        let given = measured(Destination::CarrierAmplitude, &settings(glide), RATE, apart).expect("a measure");
        let count = given.steps.len();
        // From the first step to the 127th, 8 samples apart.
        assert_eq!((count, given.line.len()), (126 * 8, 126 * 8));
        let length = (2 * count).next_power_of_two();
        let real = |value: usize| f64::from(u32::try_from(value).expect("a few thousand"));
        let turns: Vec<(f64, f64)> = (0..length)
            .map(|k| real(k) / real(length))
            .map(|turn| (cos2pi(turn), -sin2pi(turn)))
            .collect();
        let at = |samples: &[f64], bin: usize| {
            samples.iter().enumerate().fold((0.0, 0.0), |sum: (f64, f64), (n, &x)| {
                let (re, im) = turns[n * bin % length];
                (sum.0 + x * re, sum.1 + x * im)
            })
        };
        let (mut apart, mut whole) = (0.0, 0.0);
        for bin in (0..length).take_while(|&bin| real(bin) / real(length) * RATE <= passband) {
            let (ours, line) = (at(&given.steps, bin), at(&given.line, bin));
            apart += norm((ours.0 - line.0, ours.1 - line.1));
            whole += norm(line);
        }
        let expected = 10.0 * log2(apart / whole) / log2(10.0);
        assert!(
            (given.decibels - expected).abs() <= 1e-9,
            "{} against {expected}",
            given.decibels
        );
        assert!(expected < -40.0, "{expected}");
    }
}

#[test]
fn a_movement_that_the_engine_follows_has_no_zipper_noise() {
    // Every destination, its steps as far apart as the position takes to each, nearer and
    // farther apart: the first two go in one line, and the last does not.
    let settings = settings(0.004);
    for (name, destination) in DESTINATIONS {
        let decibels = |apart| {
            measured(destination, &settings, RATE, apart)
                .expect("a measure")
                .decibels
        };
        assert_eq!([0.004, 0.002].map(decibels), [LEAST; 2], "{name}");
        let farther = decibels(0.008);
        assert!(farther > -100.0 && farther < -20.0, "{name}: {farther}");
    }
}

#[test]
fn each_destination_is_moved_where_its_name_says() {
    // The power of the note as its movement begins and as it ends. A carrier's amplitude
    // modulation and its OL take its level away, and its bias, from all to none, gives it back;
    // a modulator's level, the pitch and the feedback change the waveform, and the power by
    // little.
    let settings = settings(0.0);
    for (name, destination) in DESTINATIONS {
        let given = measured(destination, &settings, RATE, 0.004).expect("a measure");
        let part = given.line.len() / 8;
        let power = |samples: &[f64]| samples.iter().map(|x| x * x).sum::<f64>();
        let ratio = power(&given.line[7 * part..]) / power(&given.line[..part]);
        let expected = match destination {
            Destination::CarrierAmplitude | Destination::CarrierLevel => ratio < 0.1,
            Destination::CarrierBias => ratio > 10.0,
            _ => ratio > 0.5 && ratio < 2.0,
        };
        assert!(expected, "{name}: {ratio}");
    }
}

#[test]
fn what_cannot_be_measured_is_refused() {
    // Steps, and a line's start, between two host samples; settings that the engine refuses;
    // and a line that is not heard.
    let of = |settings: &Settings, apart| measured(Destination::Bend, settings, RATE, apart).err();
    assert_eq!(of(&settings(0.0), 0.0015), None);
    assert_eq!(of(&settings(0.0), 0.0016), Some(Error::Apart));
    assert_eq!(of(&settings(0.000_625), 0.00125), Some(Error::Apart));
    let mut refused = settings(0.0);
    let number = settings::number_of("tuning.source").expect("a setting");
    assert!(refused.set(number, Value::Choice(2)));
    assert!(matches!(of(&refused, 0.001), Some(Error::Refused(_))));
    let mut mute = settings(0.0);
    let number = settings::number_of("output.gain").expect("a setting");
    assert!(mute.set(number, Value::Number(0.0)));
    assert_eq!(of(&mute, 0.001), Some(Error::Silent));
    let shown = Error::Apart.to_string();
    assert!(shown.contains("between two host samples"), "{shown}");
}
