// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The conformance patches (docs/MATH.md §16), native states of conformance/patches/ that
//! `keptone-tools` renders: a note of each sounds and is finite, and its renders at 44.1, 48,
//! 96 and 192 kHz are of one signal (§16.1). And the zipper noise of every destination of a
//! controller's steps (§16.2), held to the baselines of bench/baselines.toml.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use keptone_model::settings::{self, Settings, Value};
use keptone_tools::rates;
use keptone_tools::render::{self, Source};
use keptone_tools::zipper::{self, DESTINATIONS, Destination};

/// The zipper noise of a destination's steps that bench/baselines.toml records.
#[derive(Debug)]
struct Zipper {
    /// Its name, after `zipper.`.
    name: String,
    /// What the controller moves, by its name in [`DESTINATIONS`].
    destination: String,
    /// The milliseconds between two steps.
    apart: f64,
    /// Its baselines in decibels, at `control.glide_s`'s default and at 0.
    decibels: [f64; 2],
}

/// The seconds between a controller's steps at which its zipper noise is measured (MATH §16).
const APART: [f64; 3] = [4.0, 8.0, 16.0];

/// How far above its baseline a zipper noise may lie, in decibels: 0.12 % of its amplitude.
const TOLERANCE: f64 = 0.01;

/// How far a note's render at one rate may lie from the one at twice it, in decibels (MATH
/// §16.1): 10⁻¹³ of the note. Its operators turn some hundreds of times over a note held for
/// 0.1 s and what follows it, each within some 10⁻¹⁴ of a turn's share of itself, the roundings
/// of its pitch; a panel that does not resolve what it holds, a law taken otherwise at another
/// rate, or what folds, would lie far above.
const APART_AT_RATES: f64 = -260.0;

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A string of the baselines' TOML, `"…"` without escapes.
fn string(text: &str, line: usize) -> String {
    let inner = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or_else(|| panic!("line {line}: a string wanted, {text}"));
    assert!(
        !inner.contains(['"', '\\']),
        "line {line}: a string without escapes wanted, {text}"
    );
    inner.to_owned()
}

/// The zipper noises of bench/baselines.toml, read in the subset of TOML that it is written in:
/// comments, and `[zipper.NAME]` tables, each with a `destination` string without escapes and
/// the numbers `milliseconds`, `decibels` and `steps`, the last the measure at
/// `control.glide_s` 0; anything else is refused.
fn zippers() -> Vec<Zipper> {
    let text = std::fs::read_to_string(root().join("bench/baselines.toml")).expect("the baselines");
    let mut zippers: Vec<Zipper> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let (number, line) = (index + 1, line.trim());
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("[zipper.").and_then(|rest| rest.strip_suffix(']')) {
            zippers.push(Zipper {
                name: name.to_owned(),
                destination: String::new(),
                apart: f64::NAN,
                decibels: [f64::NAN; 2],
            });
            continue;
        }
        let (key, value) = line
            .split_once(" = ")
            .unwrap_or_else(|| panic!("line {number}: a key and a value wanted"));
        let zipper = zippers.last_mut().expect("a table");
        let real = || {
            value
                .parse()
                .unwrap_or_else(|_| panic!("line {number}: a number wanted, {value}"))
        };
        match key {
            "destination" => zipper.destination = string(value, number),
            "milliseconds" => zipper.apart = real(),
            "decibels" => zipper.decibels[0] = real(),
            "steps" => zipper.decibels[1] = real(),
            _ => panic!("line {number}: no key {key}"),
        }
    }
    zippers
}

/// The path of a conformance patch.
fn patch(state: &str) -> PathBuf {
    root().join("conformance/patches").join(state)
}

/// The conformance patches, by their files' names.
fn patches() -> Vec<String> {
    let mut patches: Vec<String> = std::fs::read_dir(root().join("conformance/patches"))
        .expect("the patches")
        .map(|entry| entry.expect("a patch").file_name().into_string().expect("a name"))
        .collect();
    patches.sort();
    patches
}

/// Does so many pieces of work side by side, on as many threads as there are processors, 8 at
/// most, and gives what each came to, in their order.
fn side_by_side<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let workers = std::thread::available_parallelism().map_or(1, NonZero::get).min(8);
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= count {
                        break;
                    }
                    let given = work(index);
                    done.lock().expect("the work done").push((index, given));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("the work done");
    done.sort_by_key(|&(index, _)| index);
    done.into_iter().map(|(_, given)| given).collect()
}

#[test]
fn every_patch_sounds() {
    // A short note of each patch under its state's settings, in blocks of random lengths:
    // finite and not silent. How near a render lies to its signal is what the measure between
    // rates tells (MATH §16.1), and the engine's tests against exact values.
    let patches = patches();
    assert!(patches.len() > 10, "{patches:?}");
    std::thread::scope(|scope| {
        for name in &patches {
            scope.spawn(move || {
                let bytes = std::fs::read(patch(name)).expect("a patch");
                let mut words = vec![OsString::from("--state"), patch(name).into_os_string()];
                words.extend(["--hold", "0.03", "--max-seconds", "0.06", "--blocks", "random:7"].map(OsString::from));
                let options = render::parse_options(&words).expect("its arguments");
                let frames = render::frames(Source::State(&bytes), &options).expect("a render");
                assert!(frames.findings.is_empty(), "{name}: {:?}", frames.findings);
                let peak = frames.samples.iter().fold(0.0, |peak: f64, sample| {
                    assert!(sample.is_finite(), "{name}: {sample}");
                    if sample.abs() > peak { sample.abs() } else { peak }
                });
                assert!(peak > 0.01, "{name}: a peak of {peak}");
            });
        }
    });
}

#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release alone")]
fn every_patch_is_one_signal_at_every_rate() {
    // Each patch's note at the four rates of MATH §16, against its render at twice the rate, by
    // the measure of §16.1; the highest rates first, which take the longest.
    let patches = patches();
    let cases: Vec<(&String, u32)> = [192_000, 96_000, 48_000, 44_100]
        .into_iter()
        .flat_map(|rate| patches.iter().map(move |name| (name, rate)))
        .collect();
    let measured = side_by_side(cases.len(), |index| {
        let (name, rate) = cases[index];
        let bytes = std::fs::read(patch(name)).expect("a patch");
        let mut words = vec![OsString::from("--state"), patch(name).into_os_string()];
        let rate_given = rate.to_string();
        words.extend(["--hold", "0.1", "--max-seconds", "30", "--rate", &rate_given].map(OsString::from));
        let options = render::parse_options(&words).expect("its arguments");
        rates::measure(Source::State(&bytes), &options, 2.0 * f64::from(rate)).map_err(|error| error.to_string())
    });
    let mut beyond = String::new();
    for ((name, rate), given) in cases.iter().zip(&measured) {
        match given {
            Ok(decibels) if *decibels <= APART_AT_RATES => println!("{name} at {rate} Hz: {decibels:.1} dB"),
            Ok(decibels) => writeln!(beyond, "{name} at {rate} Hz: {decibels} dB").expect("a string"),
            Err(error) => writeln!(beyond, "{name} at {rate} Hz: {error}").expect("a string"),
        }
    }
    assert!(
        beyond.is_empty(),
        "renders further apart than {APART_AT_RATES} dB:\n{beyond}"
    );
}

#[test]
fn every_destination_s_zipper_noise_has_its_baselines() {
    // Each destination at each distance of its steps, once, by a name of both, and numbers at
    // `control.glide_s`'s default and at 0, the second no lower than the first.
    let zippers = zippers();
    let mut expected: Vec<(String, f64)> = Vec::new();
    for (destination, _) in DESTINATIONS {
        for apart in APART {
            expected.push((destination.to_owned(), apart));
        }
    }
    let given: Vec<(String, f64)> = zippers
        .iter()
        .map(|zipper| (zipper.destination.clone(), zipper.apart))
        .collect();
    assert_eq!(given, expected);
    for zipper in &zippers {
        assert_eq!(zipper.name, format!("{}-{}", zipper.destination, zipper.apart));
        let [default, steps] = zipper.decibels;
        assert!(
            zipper::LEAST <= default && default <= steps && steps < 0.0,
            "{zipper:?}"
        );
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release alone")]
fn every_zipper_noise_holds_to_its_baselines() {
    // A measure more than the tolerance above its baseline fails, and one as far below it is
    // printed, to lower the baseline to: only a change of a law of MATH may raise one.
    let zippers = zippers();
    let settings = |glide: Option<f64>| {
        let mut settings = Settings::new();
        if let Some(glide) = glide {
            let number = settings::number_of("control.glide_s").expect("a setting");
            assert!(settings.set(number, Value::Number(glide)));
        }
        settings
    };
    let settings = [settings(None), settings(Some(0.0))];
    let of = |name: &str| -> Destination {
        let (_, destination) = DESTINATIONS
            .into_iter()
            .find(|&(other, _)| other == name)
            .unwrap_or_else(|| panic!("no destination {name}"));
        destination
    };
    let measured = side_by_side(2 * zippers.len(), |index| {
        let zipper = &zippers[index / 2];
        let (destination, apart) = (of(&zipper.destination), zipper.apart / 1000.0);
        zipper::measured(destination, &settings[index % 2], 48_000.0, apart)
            .map(|measured| measured.decibels)
            .map_err(|error| error.to_string())
    });
    let (mut above, mut below) = (String::new(), String::new());
    for (index, given) in measured.into_iter().enumerate() {
        let zipper = &zippers[index / 2];
        let (key, baseline) = (["decibels", "steps"][index % 2], zipper.decibels[index % 2]);
        match given {
            Ok(given) if given > baseline + TOLERANCE => {
                writeln!(above, "[zipper.{}] {key}: {given} dB above {baseline} dB", zipper.name).expect("a string");
            }
            Ok(given) if given < baseline - TOLERANCE => {
                writeln!(below, "[zipper.{}] {key} = {given}", zipper.name).expect("a string");
            }
            Ok(_) => {}
            Err(error) => writeln!(above, "[zipper.{}] {key}: {error}", zipper.name).expect("a string"),
        }
    }
    if !below.is_empty() {
        println!("zipper noises below their baselines, which may be lowered to them:\n{below}");
    }
    assert!(above.is_empty(), "zipper noises above their baselines:\n{above}");
}
