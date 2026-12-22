// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The conformance renders (docs/MATH.md §0.2, §16): every render that
//! bench/baselines.toml names, a native state of conformance/patches/ that
//! `keptone-tools render` plays with its arguments, writes the WAV file whose
//! SHA-256 the baseline gives, bit for bit, on every system, processor and
//! build that runs the tests; every patch plays in a render; and the binary
//! renders one of them in two processes, in blocks of two kinds, to those
//! bytes. And the alias metrics of the baselines (MATH §16.1): each patch that
//! they measure, at the four rates of MATH §16 with the same arguments but its
//! rate; and, in the conformance job (docs/DESIGN.md §13.2), for its minutes,
//! each metric at or below its baseline, and each patch's spectra at its four
//! rates within the bounds of MATH §16.2.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use keptone_model::sha256;
use keptone_tools::alias;
use keptone_tools::render::{self, Options, Source};
use keptone_tools::spectra::{self, Comparison, Pair, Rated};

/// A render that bench/baselines.toml names.
#[derive(Debug, Default)]
struct Case {
    /// Its name, after `render.`.
    name: String,
    /// The state that it plays, in conformance/patches/.
    state: String,
    /// The arguments that it takes beside `--state` and `-o`.
    arguments: Vec<String>,
    /// The SHA-256 of its WAV file, in lowercase hexadecimal.
    sha256: String,
}

/// An alias metric that bench/baselines.toml records.
#[derive(Debug)]
struct Baseline {
    /// Its name, after `alias.`.
    name: String,
    /// The state that it plays, in conformance/patches/.
    state: String,
    /// The arguments that it takes beside `--state`.
    arguments: Vec<String>,
    /// Its baseline in decibels, the metric above which no render may lie
    /// unless MATH changes a law that sets it (MATH §16.1).
    decibels: f64,
}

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

/// The renders and the metrics of bench/baselines.toml, read in the subset of
/// TOML that it is written in: comments, `[render.NAME]` tables, each with
/// `state` and `sha256` strings and an `arguments` array of strings on one
/// line, and `[alias.NAME]` tables, each with a `state` string, an `arguments`
/// array and a `decibels` number, each string without escapes; anything else
/// is refused.
fn tables() -> (Vec<Case>, Vec<Baseline>) {
    let text = std::fs::read_to_string(root().join("bench/baselines.toml")).expect("the baselines");
    let (mut cases, mut baselines): (Vec<Case>, Vec<Baseline>) = (Vec::new(), Vec::new());
    let mut metric = false;
    for (index, line) in text.lines().enumerate() {
        let (number, line) = (index + 1, line.trim());
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("[render.").and_then(|rest| rest.strip_suffix(']')) {
            assert!(
                cases.iter().all(|case| case.name != name),
                "line {number}: render.{name} again"
            );
            cases.push(Case {
                name: name.to_owned(),
                ..Case::default()
            });
            metric = false;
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
            metric = true;
            continue;
        }
        let (key, value) = line
            .split_once(" = ")
            .unwrap_or_else(|| panic!("line {number}: a key and a value wanted"));
        if metric {
            let baseline = baselines.last_mut().expect("a table");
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
        } else {
            let case = cases
                .last_mut()
                .unwrap_or_else(|| panic!("line {number}: a value before any table"));
            match key {
                "state" => case.state = string(value, number),
                "sha256" => case.sha256 = string(value, number),
                "arguments" => case.arguments = strings(value, number),
                _ => panic!("line {number}: no key {key}"),
            }
        }
    }
    for case in &cases {
        assert!(!case.state.is_empty(), "render.{} plays no state", case.name);
        assert!(
            case.sha256.len() == 64
                && case
                    .sha256
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "render.{}: a SHA-256 in lowercase hexadecimal wanted",
            case.name
        );
    }
    for baseline in &baselines {
        assert!(!baseline.state.is_empty(), "alias.{} plays no state", baseline.name);
        assert!(
            baseline.decibels.is_finite(),
            "alias.{}: a finite baseline wanted",
            baseline.name
        );
    }
    (cases, baselines)
}

/// The renders of bench/baselines.toml.
fn cases() -> Vec<Case> {
    tables().0
}

/// The alias metrics of bench/baselines.toml.
fn baselines() -> Vec<Baseline> {
    tables().1
}

/// A baseline's options, as `keptone-tools alias` reads them from its state
/// and its arguments.
fn options(baseline: &Baseline) -> Options {
    let mut words = vec![OsString::from("--state"), patch(&baseline.state).into_os_string()];
    words.extend(baseline.arguments.iter().map(OsString::from));
    render::parse_options(&words).unwrap_or_else(|message| panic!("alias.{}: {message}", baseline.name))
}

/// A digest in lowercase hexadecimal.
fn hex(digest: &[u8; 32]) -> String {
    digest.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").expect("a string");
        text
    })
}

/// The path of a conformance patch.
fn patch(state: &str) -> PathBuf {
    root().join("conformance/patches").join(state)
}

#[test]
fn every_render_writes_the_bytes_of_its_baseline() {
    // A render that differs gives the digest that it wrote, to put in the
    // baselines where the change to the sound is meant.
    let cases = cases();
    assert!(!cases.is_empty());
    let mut differing = String::new();
    for case in &cases {
        let path = patch(&case.state);
        let bytes = std::fs::read(&path).expect("a patch");
        let mut words = vec![
            OsString::from("--state"),
            path.into_os_string(),
            OsString::from("-o"),
            OsString::from("out.wav"),
        ];
        words.extend(case.arguments.iter().map(OsString::from));
        let options = render::parse(&words).expect("its arguments");
        let rendered = render::render(Source::State(&bytes), &options).expect("a render");
        assert!(
            rendered.findings.is_empty(),
            "render.{}: {:?}",
            case.name,
            rendered.findings
        );
        let digest = hex(&sha256::digest(&rendered.wav));
        if digest != case.sha256 {
            writeln!(differing, "[render.{}] sha256 = \"{digest}\"", case.name).expect("a string");
        }
    }
    assert!(
        differing.is_empty(),
        "renders whose bytes are not their baselines':\n{differing}"
    );
}

#[test]
fn every_patch_plays_in_a_render() {
    let cases = cases();
    let directory = root().join("conformance/patches");
    let mut patches: Vec<String> = std::fs::read_dir(&directory)
        .expect("the patches")
        .map(|entry| entry.expect("a patch").file_name().into_string().expect("a name"))
        .collect();
    patches.sort();
    for name in &patches {
        assert!(
            cases.iter().any(|case| case.state == *name),
            "{name} plays in no render"
        );
    }
    for case in &cases {
        assert!(
            patches.contains(&case.state),
            "render.{} plays {}, which is not there",
            case.name,
            case.state
        );
    }
}

#[test]
fn a_render_in_two_processes_writes_the_same_bytes() {
    // The engine runs on the thread that calls it, with none of its own: two
    // processes, the second in blocks drawn at random, and the bytes of the
    // render in this one, the table of the Kapteyn coefficients built in each.
    let case = cases()
        .into_iter()
        .find(|case| case.name == "feedback-series")
        .expect("render.feedback-series");
    let binary = env!("CARGO_BIN_EXE_keptone-tools");
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    for (blocks, file) in [("512", "conformance-512.wav"), ("random:11", "conformance-random.wav")] {
        let output = directory.join(file);
        let status = Command::new(binary)
            .arg("render")
            .arg("--state")
            .arg(patch(&case.state))
            .arg("-o")
            .arg(&output)
            .args(&case.arguments)
            .args(["--blocks", blocks])
            .status()
            .expect("the binary");
        assert!(status.success(), "blocks {blocks}: {status}");
        let digest = hex(&sha256::digest(&std::fs::read(&output).expect("the file")));
        assert_eq!(digest, case.sha256, "blocks {blocks}");
    }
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

/// The metrics above their baselines, or that could not be had, and those
/// below theirs, a line of the report each; a metric at its baseline, the
/// same binary64, is in neither (MATH §16.1).
fn judged(baselines: &[Baseline], measured: &[(usize, Result<f64, String>)]) -> (String, String) {
    let (mut above, mut below) = (String::new(), String::new());
    for (index, metric) in measured {
        let baseline = &baselines[*index];
        match metric {
            Ok(decibels) if *decibels > baseline.decibels => {
                writeln!(
                    above,
                    "[alias.{}] {decibels} dB above {} dB",
                    baseline.name, baseline.decibels
                )
                .expect("a string");
            }
            Ok(decibels) if *decibels < baseline.decibels => {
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
    // A metric a binary64's step above its baseline is above it, one at it
    // the same binary64 is in neither list, one a step below is below it,
    // and one that cannot be had counts as above.
    let baseline = |name: &str| Baseline {
        name: name.to_owned(),
        state: "init.json".to_owned(),
        arguments: Vec::new(),
        decibels: -100.0,
    };
    let baselines = [baseline("above"), baseline("at"), baseline("below"), baseline("none")];
    let at = -100.0_f64;
    let measured = [
        (0, Ok(f64::from_bits(at.to_bits() - 1))),
        (1, Ok(at)),
        (2, Ok(f64::from_bits(at.to_bits() + 1))),
        (3, Err("a render does not end within --max-seconds".to_owned())),
    ];
    let (above, below) = judged(&baselines, &measured);
    assert_eq!(
        above,
        "[alias.above] -99.99999999999999 dB above -100 dB\n\
         [alias.none] no metric: a render does not end within --max-seconds\n"
    );
    assert_eq!(below, "[alias.below] decibels = -100.00000000000001\n");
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
fn every_metric_lies_at_or_below_its_baseline() {
    // A patch's metric may fall below its baseline, and only a change of a law
    // of MATH may raise it (MATH §16.1): a metric above its baseline fails, one
    // below it is printed, to lower the baseline to. Each metric is measured on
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
