// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The conformance patches (docs/MATH.md §16), native states of
//! conformance/patches/ that `keptone-tools` renders: a note of each sounds and is
//! finite. And the alias metrics that bench/baselines.toml records (MATH §16.1):
//! each patch that they measure, at the four rates of MATH §16 with the same
//! arguments but its rate; and, in the conformance job (docs/DESIGN.md §13.2), for
//! its minutes, each metric no more than its tolerance above its baseline, and each
//! patch's spectra at its four rates within the bounds of MATH §16.2. And the zipper noise
//! of every destination of a controller's steps (MATH §16.3), held to its baselines alike.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use keptone_model::settings::{self, Settings, Value};
use keptone_tools::alias;
use keptone_tools::render::{self, Options, Source};
use keptone_tools::spectra::{self, Comparison, Pair, Rated};
use keptone_tools::zipper::{self, DESTINATIONS, Destination};

/// An alias metric that bench/baselines.toml records.
#[derive(Debug)]
struct Baseline {
    /// Its name, after `alias.`.
    name: String,
    /// The state that it plays, in conformance/patches/.
    state: String,
    /// The arguments that it takes beside `--state`.
    arguments: Vec<String>,
    /// Its baseline in decibels, the metric more than [`TOLERANCE`] above which
    /// no render may lie unless MATH changes a law that sets it (MATH §16.1).
    decibels: f64,
}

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

/// How far above its baseline a metric may lie, in decibels (MATH §16.1): 0.12 %
/// of the residual's amplitude, more than another order of a render's roundings
/// moves it by and less than a change of a law does.
const TOLERANCE: f64 = 0.01;

/// The rates at which bench/baselines.toml measures each patch's metric
/// (MATH §16).
const RATES: [f64; 4] = [44_100.0, 48_000.0, 96_000.0, 192_000.0];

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

/// An array of strings of the baselines' TOML, on one line.
fn strings(value: &str, line: usize) -> Vec<String> {
    let inner = value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or_else(|| panic!("line {line}: an array wanted"));
    if inner.is_empty() {
        Vec::new()
    } else {
        inner.split(", ").map(|each| string(each, line)).collect()
    }
}

/// The alias metrics of bench/baselines.toml, read in the subset of TOML that it is
/// written in: comments, and `[alias.NAME]` tables, each with a `state` string, an
/// `arguments` array of strings on one line and a `decibels` number, each string without
/// escapes, up to its first `[zipper.NAME]` table; anything else is refused.
fn baselines() -> Vec<Baseline> {
    let text = std::fs::read_to_string(root().join("bench/baselines.toml")).expect("the baselines");
    let mut baselines: Vec<Baseline> = Vec::new();
    let alias = |line: &str| !line.starts_with("[zipper.");
    for (index, line) in text.lines().take_while(|line| alias(line)).enumerate() {
        let (number, line) = (index + 1, line.trim());
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("[alias.").and_then(|rest| rest.strip_suffix(']')) {
            assert!(
                baselines.iter().all(|baseline| baseline.name != name),
                "line {number}: alias.{name} again"
            );
            baselines.push(Baseline {
                name: name.to_owned(),
                state: String::new(),
                arguments: Vec::new(),
                decibels: f64::NAN,
            });
            continue;
        }
        let (key, value) = line
            .split_once(" = ")
            .unwrap_or_else(|| panic!("line {number}: a key and a value wanted"));
        let baseline = baselines
            .last_mut()
            .unwrap_or_else(|| panic!("line {number}: a value before any table"));
        match key {
            "state" => baseline.state = string(value, number),
            "arguments" => baseline.arguments = strings(value, number),
            "decibels" => {
                baseline.decibels = value
                    .parse()
                    .unwrap_or_else(|_| panic!("line {number}: a number wanted, {value}"));
            }
            _ => panic!("line {number}: no key {key}"),
        }
    }
    for baseline in &baselines {
        assert!(!baseline.state.is_empty(), "alias.{} plays no state", baseline.name);
        assert!(
            baseline.decibels.is_finite(),
            "alias.{}: a finite baseline wanted",
            baseline.name
        );
    }
    baselines
}

/// The zipper noises of bench/baselines.toml, its `[zipper.NAME]` tables after the alias
/// metrics', each with a `destination` string and the numbers `milliseconds`, `decibels` and
/// `steps`, the last the measure at `control.glide_s` 0; anything else is refused.
fn zippers() -> Vec<Zipper> {
    let text = std::fs::read_to_string(root().join("bench/baselines.toml")).expect("the baselines");
    let mut zippers: Vec<Zipper> = Vec::new();
    let first = |(_, line): &(usize, &str)| !line.starts_with("[zipper.");
    for (index, line) in text.lines().enumerate().skip_while(first) {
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

/// A baseline's options, as `keptone-tools alias` reads them from its state
/// and its arguments.
fn options(baseline: &Baseline) -> Options {
    let mut words = vec![OsString::from("--state"), patch(&baseline.state).into_os_string()];
    words.extend(baseline.arguments.iter().map(OsString::from));
    render::parse_options(&words).unwrap_or_else(|message| panic!("alias.{}: {message}", baseline.name))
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

#[test]
fn every_patch_sounds() {
    // A short note of each patch under its state's settings, in blocks of random lengths:
    // finite and not silent. How near a render lies to the ideal is what the metrics
    // measure (MATH §16.1), and the tests of the engine against references.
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
fn every_metric_measures_a_patch_at_the_four_rates() {
    // Each metric plays a patch that is there, its arguments read as the
    // alias command reads them, and each patch that the baselines measure is
    // measured at the four rates of MATH §16 and no other, once each.
    let baselines = baselines();
    assert!(!baselines.is_empty());
    let mut measured: Vec<(&str, f64)> = Vec::new();
    for baseline in &baselines {
        assert!(
            patch(&baseline.state).is_file(),
            "alias.{} plays {}, which is not there",
            baseline.name,
            baseline.state
        );
        let rate = options(baseline).rate;
        assert!(
            RATES.iter().any(|each| each.to_bits() == rate.to_bits()),
            "alias.{} at {rate} Hz",
            baseline.name
        );
        assert!(
            !measured
                .iter()
                .any(|&(state, at)| state == baseline.state && at.to_bits() == rate.to_bits()),
            "alias.{}: {} at {rate} Hz again",
            baseline.name,
            baseline.state
        );
        measured.push((&baseline.state, rate));
    }
    for &(state, _) in &measured {
        let rates = measured.iter().filter(|&&(other, _)| other == state).count();
        assert_eq!(rates, RATES.len(), "{state} at {rates} rates");
    }
    // A patch's four metrics take the same arguments but the rate, so that
    // their spectra compare the same note (MATH §16.2).
    let but_rate = |baseline: &Baseline| {
        let mut words = baseline.arguments.clone();
        let at = words.iter().position(|word| word == "--rate").expect("a rate");
        words.drain(at..at + 2);
        words
    };
    for baseline in &baselines {
        for other in baselines.iter().filter(|other| other.state == baseline.state) {
            assert_eq!(
                but_rate(other),
                but_rate(baseline),
                "alias.{} and alias.{}",
                baseline.name,
                other.name
            );
        }
    }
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

/// The metrics more than [`TOLERANCE`] above their baselines, or that could not be
/// had, and those as far below theirs, a line of the report each (MATH §16.1).
fn judged(baselines: &[Baseline], measured: &[(usize, Result<f64, String>)]) -> (String, String) {
    let (mut above, mut below) = (String::new(), String::new());
    for (index, metric) in measured {
        let baseline = &baselines[*index];
        match metric {
            Ok(decibels) if *decibels > baseline.decibels + TOLERANCE => {
                writeln!(
                    above,
                    "[alias.{}] {decibels} dB above {} dB",
                    baseline.name, baseline.decibels
                )
                .expect("a string");
            }
            Ok(decibels) if *decibels < baseline.decibels - TOLERANCE => {
                writeln!(below, "[alias.{}] decibels = {decibels}", baseline.name).expect("a string");
            }
            Ok(_) => {}
            Err(error) => writeln!(above, "[alias.{}] no metric: {error}", baseline.name).expect("a string"),
        }
    }
    (above, below)
}

#[test]
fn metrics_are_judged_against_their_baselines() {
    // A metric further than the tolerance above its baseline is above it, one within it
    // either way in neither list, one further below it below, and one that cannot be had
    // counts as above.
    let baseline = |name: &str| Baseline {
        name: name.to_owned(),
        state: "init.json".to_owned(),
        arguments: Vec::new(),
        decibels: -100.0,
    };
    let names = ["above", "over", "at", "under", "below", "none"];
    let baselines = names.map(baseline);
    let measured = [
        (0, Ok(-99.75)),
        (1, Ok(-99.992)),
        (2, Ok(-100.0)),
        (3, Ok(-100.008)),
        (4, Ok(-100.25)),
        (5, Err("a render does not end within --max-seconds".to_owned())),
    ];
    let (above, below) = judged(&baselines, &measured);
    assert_eq!(
        above,
        "[alias.above] -99.75 dB above -100 dB\n\
         [alias.none] no metric: a render does not end within --max-seconds\n"
    );
    assert_eq!(below, "[alias.below] decibels = -100.25\n");
}

/// A patch's spectra across rates, compared, a line for each rate and each
/// two rates; and the patches whose spectra could not be compared, or a pair
/// of whose rates lies beyond MATH §16.2's bounds, a line each.
fn spectral(compared: &[(String, Result<Comparison, String>)]) -> (String, String) {
    let (mut report, mut failed) = (String::new(), String::new());
    for (state, comparison) in compared {
        match comparison {
            Ok(comparison) => {
                writeln!(report, "{state}: T {} s, {} bins", comparison.seconds, comparison.bins).expect("a string");
                for Rated { rate, factor, r, e, .. } in &comparison.rates {
                    writeln!(
                        report,
                        "  {rate} Hz at {factor} times: ‖r‖ {:.3e}, ‖e‖ {:.3e}",
                        r.0, e.0
                    )
                    .expect("a string");
                }
                for pair in &comparison.pairs {
                    let Pair {
                        rates,
                        references,
                        renders,
                    } = pair;
                    let line = format!(
                        "{} Hz against {} Hz: the references {:.3e} within {:.3e}, the renders {:.3e} within {:.3e}",
                        rates.0, rates.1, references.0, references.1, renders.0, renders.1
                    );
                    writeln!(report, "  {line}").expect("a string");
                    if !pair.holds() {
                        writeln!(failed, "{state}: {line}").expect("a string");
                    }
                }
            }
            Err(error) => writeln!(failed, "{state}: no spectra: {error}").expect("a string"),
        }
    }
    (report, failed)
}

#[test]
fn spectra_are_judged_against_their_bounds() {
    // A pair within its bounds is reported alone, one beyond either bound and
    // a patch whose spectra could not be compared are listed as failed.
    let pair = |references: f64, renders: f64| Pair {
        rates: (44_100.0, 48_000.0),
        references: (references, 1.0),
        renders: (renders, 2.0),
    };
    let comparison = |pairs: Vec<Pair>| Comparison {
        seconds: 0.5,
        bins: 9923,
        rates: Vec::new(),
        pairs,
    };
    let compared = [
        ("within.json".to_owned(), Ok(comparison(vec![pair(1.0, 2.0)]))),
        ("references.json".to_owned(), Ok(comparison(vec![pair(1.5, 1.0)]))),
        ("renders.json".to_owned(), Ok(comparison(vec![pair(0.5, 2.5)]))),
        ("none.json".to_owned(), Err("a rate has no metric".to_owned())),
    ];
    let (report, failed) = spectral(&compared);
    assert_eq!(
        failed,
        "references.json: 44100 Hz against 48000 Hz: the references 1.500e0 within 1.000e0, the renders 1.000e0 within 2.000e0\n\
         renders.json: 44100 Hz against 48000 Hz: the references 5.000e-1 within 1.000e0, the renders 2.500e0 within 2.000e0\n\
         none.json: no spectra: a rate has no metric\n"
    );
    assert!(report.starts_with("within.json: T 0.5 s, 9923 bins\n"), "{report}");
}

/// What the workers of the conformance job gather: each metric by its
/// baseline's index, each patch's renders until its four rates are in, and
/// each patch's spectra across rates once they are.
#[derive(Default)]
struct Gathered<'a> {
    /// Each metric by its baseline's index, or why it could not be had.
    metrics: Vec<(usize, Result<f64, String>)>,
    /// Each patch's renders, by its state, until its four rates are in.
    renders: BTreeMap<&'a str, Vec<Option<alias::Measured>>>,
    /// Each patch's spectra across rates, or why they could not be compared.
    spectra: Vec<(String, Result<Comparison, String>)>,
}

#[test]
#[ignore = "minutes in release: the conformance job's (docs/DESIGN.md §13.2)"]
fn every_metric_holds_to_its_baseline() {
    // A patch's metric may fall below its baseline, and only a change of a law
    // of MATH may raise it (MATH §16.1): a metric more than its tolerance above its
    // baseline fails, one as far below it is printed, to lower the baseline to. Each
    // metric is measured on
    // a thread of its own, eight at a time at most, as each of its references
    // takes some 200 MB. The worker that brings a patch's fourth rate compares
    // the four rates' spectra (MATH §16.2) and lets their renders go, so that
    // few patches' renders are held at once: a pair beyond §16.2's bounds, or
    // a patch whose spectra cannot be compared, fails.
    let baselines = baselines();
    let workers = std::thread::available_parallelism().map_or(1, NonZero::get).min(8);
    let next = AtomicUsize::new(0);
    let gathered: Mutex<Gathered<'_>> = Mutex::new(Gathered::default());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(baseline) = baselines.get(index) else {
                        break;
                    };
                    let bytes = std::fs::read(patch(&baseline.state)).expect("a patch");
                    let result = alias::measured(Source::State(&bytes), &options(baseline));
                    let metric = result
                        .as_ref()
                        .map(|measured| measured.metric.decibels)
                        .map_err(ToString::to_string);
                    let four = {
                        let mut gathered = gathered.lock().expect("the metrics");
                        gathered.metrics.push((index, metric));
                        let renders = gathered.renders.entry(baseline.state.as_str()).or_default();
                        renders.push(result.ok());
                        if renders.len() == RATES.len() {
                            gathered.renders.remove(baseline.state.as_str())
                        } else {
                            None
                        }
                    };
                    if let Some(four) = four {
                        let comparison = if four.iter().all(Option::is_some) {
                            let mut all: Vec<&alias::Measured> = four.iter().flatten().collect();
                            all.sort_by(|a, b| {
                                a.render
                                    .configuration
                                    .host_rate
                                    .total_cmp(&b.render.configuration.host_rate)
                            });
                            spectra::compare(&all).map_err(|error| error.to_string())
                        } else {
                            Err("a rate has no metric".to_owned())
                        };
                        let mut gathered = gathered.lock().expect("the spectra");
                        gathered.spectra.push((baseline.state.clone(), comparison));
                    }
                }
            });
        }
    });
    let Gathered {
        metrics: mut measured,
        renders,
        spectra: mut compared,
    } = gathered.into_inner().expect("the metrics");
    measured.sort_by_key(|&(index, _)| index);
    compared.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(
        renders.is_empty(),
        "patches not at the four rates: {:?}",
        renders.keys()
    );
    let (above, below) = judged(&baselines, &measured);
    if !below.is_empty() {
        println!("metrics below their baselines, which may be lowered to them:\n{below}");
    }
    let (report, failed) = spectral(&compared);
    println!("spectra across rates (MATH §16.2):\n{report}");
    assert!(above.is_empty(), "metrics above their baselines:\n{above}");
    assert!(failed.is_empty(), "spectra beyond their bounds:\n{failed}");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release alone")]
fn every_zipper_noise_holds_to_its_baselines() {
    // As the metrics': a measure more than the tolerance above its baseline fails, and one as
    // far below it is printed.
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
    let workers = std::thread::available_parallelism().map_or(1, NonZero::get).min(8);
    let next = AtomicUsize::new(0);
    let measured: Mutex<Vec<(usize, Result<f64, String>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(zipper) = zippers.get(index / 2) else {
                        break;
                    };
                    let (destination, apart) = (of(&zipper.destination), zipper.apart / 1000.0);
                    let decibels = zipper::measured(destination, &settings[index % 2], 48_000.0, apart)
                        .map(|measured| measured.decibels)
                        .map_err(|error| error.to_string());
                    measured.lock().expect("the measures").push((index, decibels));
                }
            });
        }
    });
    let mut measured = measured.into_inner().expect("the measures");
    measured.sort_by_key(|&(index, _)| index);
    let (mut above, mut below) = (String::new(), String::new());
    for (index, given) in measured {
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
