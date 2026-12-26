// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A part's output against its exact values under everything that moves its voices
//! (docs/MATH.md §0.2, §11.1, §16): scenarios of six operators under every kind of graph, at
//! 44.1, 48 and 96 kHz, and at 384 and 768 kHz, and with kernels of two lengths, with tremolos
//! and EG biases, vibratos whose fade rises after a delay, glides, bends and per-note pitches,
//! pitch envelopes and glides that move the rates' key, envelopes faster than their scales,
//! level scalings that follow the whole pitch, loops whose gain passes 1 or stays where a share
//! of the feedback lags, notes that end by themselves or are choked, volumes, new patches while
//! notes sound, and new values of the parameters, in the notes' own lines or along a host's, on
//! whose way notes start and which begin while others are in lines of their own, their events at
//! any samples. Each output is the integral of the signal times the output's kernel, computed by
//! `scripts/signal_references.py` in another way than the engine's, and lies within the bound that
//! the script follows from the roundings of the engine's pitches and levels
//! (`tests/data/signal.txt`), whether the host asks for the render in one block, sample by sample
//! or in blocks of random lengths (§0.3).

mod common;

use common::Random;
use common::scenario::kind;
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Engine, Event, Kind};
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// A scenario of the references: its rate, its length, its settings, its part, those that
/// its events bring in, its events at samples, each with the samples of a host's line where it goes
/// along one, and its outputs, each the sample whose
/// instant it stands for, its value and its bound.
struct Scenario {
    name: String,
    rate: f64,
    length: u64,
    settings: Settings,
    part: Part,
    patches: Vec<Part>,
    events: Vec<(u64, Kind, Option<f64>)>,
    outputs: Vec<(u64, f64, f64)>,
}

/// A number of the references, its bits in hexadecimal.
fn number(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
}

impl Scenario {
    /// One of its first line's words, a part of VOICE INIT.
    fn new(words: &[&str]) -> Self {
        Self {
            name: words[0].to_owned(),
            rate: words[1].parse().expect("a rate"),
            length: words[2].parse().expect("a length"),
            settings: Settings::new(),
            part: Part::initial(true),
            patches: Vec::new(),
            events: Vec::new(),
            outputs: Vec::new(),
        }
    }

    /// Takes the line that follows, its first word apart.
    fn take(&mut self, name: &str, words: &[&str]) {
        let sample = |word: &str| word.parse().expect("a sample");
        match name {
            "setting" => {
                let value = match (words[1].strip_prefix('='), words[1]) {
                    (Some(bits), _) => Value::Number(number(bits)),
                    (None, "on") => Value::Switch(true),
                    (None, "off") => Value::Switch(false),
                    (None, choice) => Value::Choice(choice.parse().expect("a choice")),
                };
                let setting = settings::number_of(words[0]).expect("a setting");
                assert!(self.settings.set(setting, value), "{}", words[0]);
            }
            "with" => {
                let parameter = PartParameter::of_name(words[0]).expect("a parameter");
                let part = self.patches.last_mut().unwrap_or(&mut self.part);
                assert!(part.set_value(parameter, number(words[1])), "{}", words[0]);
            }
            "patch" => self.patches.push(self.part.clone()),
            "event" => {
                // Along a host's line, whose samples come before the event's own numbers.
                let (name, over, numbers) = match words[1..] {
                    ["line", name, samples, ref numbers @ ..] => (name, Some(number(samples)), numbers),
                    [name, ref numbers @ ..] => (name, None, numbers),
                    [] => panic!("{} has an event of nothing", self.name),
                };
                let numbers: Vec<f64> = numbers.iter().map(|word| number(word)).collect();
                self.events.push((sample(words[0]), kind(name, &numbers), over));
            }
            _ => self
                .outputs
                .push((sample(words[0]), number(words[1]), number(words[2]))),
        }
    }

    /// Its render, the outputs that stand for its samples from 0 on, in blocks of the lengths
    /// that `block` gives.
    fn render(&self, mut block: impl FnMut() -> u64) -> Vec<f64> {
        let index = |samples: u64| usize::try_from(samples).expect("a short render");
        let mut engine = Engine::new(&self.settings, self.rate, std::slice::from_ref(&self.part)).expect("an engine");
        let mut patches: Vec<CompiledPart> = self
            .patches
            .iter()
            .map(|part| CompiledPart::new(part, engine.configuration()))
            .collect();
        let latency = engine.latency();
        let length = self.length + latency + 1;
        let mut out = vec![0.0; index(length)];
        let mut other = out.clone();
        let mut done = 0;
        while done < length {
            let taken = block().clamp(1, length - done);
            let within: Vec<Event> = self
                .events
                .iter()
                .filter(|(at, ..)| (done..done + taken).contains(at))
                .map(|&(at, kind, over)| Event {
                    offset: u32::try_from(at - done).expect("a short block"),
                    kind,
                    over,
                })
                .collect();
            let range = index(done)..index(done + taken);
            engine.render(&within, &mut patches, &mut [&mut out[range.clone()], &mut other[range]]);
            done += taken;
        }
        out.split_off(index(latency))
    }

    /// Asserts that each output of a render lies within its bound of the exact one, but for
    /// the binary64 nearest to it that the reference gives and the subtraction, u of its
    /// magnitude; gives the largest error, and the worst over its bound.
    fn holds(&self, out: &[f64], blocks: &str) -> [f64; 2] {
        let mut worst = [0.0_f64; 2];
        for &(sample, exact, bound) in &self.outputs {
            let given = out[usize::try_from(sample).expect("a short render")];
            let (error, bound) = ((given - exact).abs(), bound + U * exact.abs());
            assert!(
                error <= bound,
                "{} {blocks}, sample {sample}: {given:e} against {exact:e}, {error:e} > {bound:e}",
                self.name
            );
            worst = [worst[0].at_least(error), worst[1].at_least(error / bound)];
        }
        worst
    }
}

/// The references' scenarios of a kind.
fn references(kind: &str) -> Vec<Scenario> {
    let mut scenarios: Vec<Scenario> = Vec::new();
    let lines = include_str!("data/signal.txt").lines();
    for line in lines.filter(|line| !line.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        if words[0] == "scenario" {
            scenarios.push(Scenario::new(&words[1..]));
        } else {
            let scenario = scenarios.last_mut().expect("a scenario first");
            scenario.take(words[0], &words[1..]);
        }
    }
    scenarios.retain(|scenario| scenario.name.split('-').next() == Some(kind));
    scenarios
}

/// The length of a render's next block.
type Length = fn(&mut Random) -> u64;

/// Holds the scenarios of a kind to their exact outputs, each rendered in one block, sample
/// by sample and in blocks of random lengths.
fn scenarios_agree(kind: &str) {
    let lengths: [(&str, Length); 3] = [
        ("in random blocks", |random| 1 + random.below(300)),
        ("in one block", |_| u64::MAX),
        ("sample by sample", |_| 1),
    ];
    let (mut largest, mut worst, mut checked, mut heard) = (0.0_f64, 0.0_f64, 0, 0);
    let scenarios = references(kind);
    assert!(scenarios.len() >= 3, "{kind}");
    for (seed, scenario) in (0..).zip(&scenarios) {
        let mut random = Random(seed);
        for (blocks, block) in &lengths {
            let [error, share] = scenario.holds(&scenario.render(|| block(&mut random)), blocks);
            (largest, worst) = (largest.at_least(error), worst.at_least(share));
        }
        checked += scenario.outputs.len();
        heard += scenario
            .outputs
            .iter()
            .filter(|(_, exact, _)| exact.abs() > 1e-3)
            .count();
    }
    println!(
        "{kind}: {checked} outputs, {heard} of them above 1e-3, within {largest:.1e}, the worst {worst:.3} of its bound"
    );
    assert!(
        checked > 20 * scenarios.len() && 3 * heard > checked,
        "{heard} of {checked} heard"
    );
}

#[test]
fn tremolos_and_biases_agree_with_the_exact_signal() {
    scenarios_agree("tremolo");
}

#[test]
fn vibratos_agree_with_the_exact_signal() {
    scenarios_agree("vibrato");
}

#[test]
fn glides_bends_and_tunes_agree_with_the_exact_signal() {
    scenarios_agree("glides");
}

#[test]
fn moving_rates_agree_with_the_exact_signal() {
    scenarios_agree("rates");
}

#[test]
fn scalings_of_the_whole_pitch_agree_with_the_exact_signal() {
    scenarios_agree("scaling");
}

#[test]
fn loops_beyond_a_gain_of_1_agree_with_the_exact_signal() {
    scenarios_agree("lag");
}

#[test]
fn notes_that_end_agree_with_the_exact_signal() {
    scenarios_agree("ends");
}

#[test]
fn volumes_agree_with_the_exact_signal() {
    scenarios_agree("volumes");
}

#[test]
fn new_patches_agree_with_the_exact_signal() {
    scenarios_agree("changes");
}

#[test]
fn envelopes_faster_than_their_scales_agree_with_the_exact_signal() {
    scenarios_agree("fast");
}

#[test]
fn loops_of_which_a_share_lags_agree_with_the_exact_signal() {
    scenarios_agree("share");
}

#[test]
fn glides_that_move_the_rates_agree_with_the_exact_signal() {
    scenarios_agree("rides");
}

#[test]
fn numbers_on_their_way_agree_with_the_exact_signal() {
    scenarios_agree("numbers");
}

#[test]
fn envelopes_toward_targets_on_their_way_agree_with_the_exact_signal() {
    scenarios_agree("targets");
}

#[test]
fn segments_that_meet_targets_on_their_way_agree_with_the_exact_signal() {
    scenarios_agree("meets");
}

#[test]
fn segments_that_wait_agree_with_the_exact_signal() {
    scenarios_agree("waits");
}

#[test]
fn lfos_and_glides_at_speeds_on_their_way_agree_with_the_exact_signal() {
    scenarios_agree("speeds");
}

#[test]
fn notes_along_a_host_s_lines_agree_with_the_exact_signal() {
    scenarios_agree("hosted");
}

#[test]
fn notes_that_join_a_host_s_curve_agree_with_the_exact_signal() {
    scenarios_agree("joins");
}

#[test]
fn notes_at_384_and_768_khz_agree_with_the_exact_signal() {
    scenarios_agree("high");
}
