// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Notes whose bend, own pitch and glide take them through the keys of a tuning
//! (`tuning.modulation = keys`, docs/MATH.md §2.1): the pitch of an operator in the ratio
//! mode and of one in the fixed mode, and their phases since the note's start, against
//! their exact values, which `scripts/keyed_references.py` computed with mpmath
//! (`tests/data/keyed.txt`), by an engine whose steady stretches take many samples at once
//! and by one that walks each sample; and the pitches of the same notes in a mono part, to
//! which a legato glides.

mod common;

use core::f64::consts::{LN_2, LOG2_E};

use common::tunings::uneven_steps;
use common::{Host, Random, on_circle};
use keptone_engine::configuration::Modulation;
use keptone_engine::engine::{Engine, Key, Kind, Notes, To};
use keptone_engine::keyed::Through;
use keptone_engine::time::Instant;
use keptone_engine::tuning::{Place, Tuning};
use keptone_math::{MinMax, exp2, log2};
use keptone_model::function::Polyphony;
use keptone_model::part::Part;
use keptone_model::scala::{parse_kbm, parse_scl};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Mode, Value as Parameter};

/// u = 2⁻⁵³, binary64's unit roundoff.
const U: f64 = f64::EPSILON / 2.0;

/// The bound of a pitch's error, 512u octaves: it is a sum of some four of the tuning's
/// pitches, each within some 40u of its value and up to 8u of the largest magnitude about it
/// between two keys, 14 octaves at most.
const OCTAVES: f64 = 512.0 * U;

/// The bound of a phase's error relatively to its turns: each sample's increment within 20u
/// by its rule or its closed form, and within ln 2 times the pitch's error that λ takes.
const TURNS: f64 = 20.0 * U + LN_2 * OCTAVES;

/// A number of the file.
fn number(field: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(field, 16).expect("a number"))
}

/// A text of the file, none where it has none.
fn text(field: &str) -> Option<Vec<u8>> {
    let byte = |at: usize| u8::from_str_radix(&field[at..at + 2], 16).expect("a byte");
    (field != "-").then(|| (0..field.len()).step_by(2).map(byte).collect())
}

/// A small whole number of the file.
fn whole(field: &str) -> u8 {
    let value = number(field);
    (0..=127)
        .find(|&key| (f64::from(key) - value).abs() < 0.5)
        .expect("a small number")
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// How a note of the file is played: by a poly part, its steady stretches at once or each
/// sample walked, or by a mono part's legato, whose phases go on from the key before.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Playing {
    Steady,
    Walked,
    Mono,
}

/// A note of the file: its engines, of a poly part and of a mono one, its tuning and its
/// input, and what it is to be at samples.
struct Scenario {
    engines: [Engine; 2],
    tuning: Tuning,
    key: Key,
    events: Vec<(u64, Kind)>,
    checks: Vec<(u64, Vec<f64>)>,
}

impl Scenario {
    /// That of a line's fields.
    fn new(fields: &[&str]) -> Self {
        let scale = text(fields[2]).map(|text| parse_scl(&text).expect("a scale"));
        let mapping = text(fields[3]).map(|text| parse_kbm(&text).expect("a mapping"));
        let [rate, glide] = [4, 5].map(|at| number(fields[at]));
        let mut settings = Settings::new();
        for (name, value) in [
            ("engine.oversampling", Value::Integer(1)),
            ("feedback.series_beta_max", Value::Number(0.0)),
            ("tuning.modulation", Value::Choice(1)),
            ("control.glide_s", Value::Number(glide)),
        ] {
            let number = settings::number_of(name).expect("a setting");
            assert!(settings.set(number, value), "{name}");
        }
        let mut part = Part::initial(true);
        let operator = &mut part.patch.voice.operators[1];
        operator.mode = Mode::Fixed;
        operator.coarse = value(2.0);
        part.function.portamento_time = value(number(fields[8]));
        part.function.pitch_bend_range = value(number(fields[9]));
        part.function.pitch_bend_step = value(number(fields[10]));
        let key = |at: usize| Key::new(whole(fields[at])).expect("a key");
        let on = |key: Key| Kind::NoteOn {
            channel: 0,
            key,
            velocity: 100.0,
            id: None,
        };
        let start = (0..1000_u32)
            .find(|&at| f64::from(at) >= number(fields[11]))
            .expect("a sample");
        let pedal = Kind::Portamento {
            to: To::Channel(0),
            on: true,
        };
        let engines = [Polyphony::Poly, Polyphony::Mono].map(|polyphony| {
            part.function.polyphony = polyphony;
            Engine::new(&settings, rate, &[part.clone()]).expect("an engine")
        });
        Self {
            engines,
            tuning: Tuning::scala(scale.as_ref(), mapping.as_ref(), number(fields[1])),
            key: key(6),
            events: vec![
                (0, Kind::Tuning),
                (0, pedal),
                (0, on(key(7))),
                (u64::from(start), on(key(6))),
            ],
            checks: Vec::new(),
        }
    }

    /// Takes a line of its time.
    fn take(&mut self, fields: &[&str]) {
        let sample = fields[1].parse().expect("a sample");
        let kind = match fields[0] {
            "bend" => Kind::Bend {
                to: To::Channel(0),
                position: number(fields[2]),
            },
            "own" => Kind::PerNote {
                notes: Notes::on(0, self.key),
                keys: number(fields[2]),
            },
            _ => {
                let values = fields[2..].iter().map(|field| number(field)).collect();
                self.checks.push((sample, values));
                return;
            }
        };
        self.events.push((sample, kind));
    }

    /// Renders it, and gives the worst errors of its pitches and of its phases over their
    /// bounds, the latter 0 for a legato's.
    fn worst(&mut self, playing: Playing, label: &str) -> [f64; 2] {
        let mono = playing == Playing::Mono;
        let mut engine = self.engines[usize::from(mono)].clone();
        if playing == Playing::Walked {
            engine.walk();
        }
        // The second key's in a poly part.
        let slot = usize::from(!mono);
        self.events.sort_by_key(|&(at, _)| at);
        let mut host = Host::tuned(vec![self.tuning.clone()]);
        let mut worst = [0.0_f64; 2];
        for (sample, values) in &self.checks {
            let count = sample + 1 - engine.sample();
            host.render(&mut engine, (&self.events, &[]), &mut [], count);
            let voice = engine.voice(0, slot).expect("the note's slot");
            let context = engine.context_of(0, slot).expect("its part");
            for (k, values) in values.chunks(5).enumerate() {
                let probe = voice.probe(k, Instant::at(*sample), &context).expect("the note");
                let [high, low, phase, _, turns] = values[..] else {
                    panic!("five numbers of an operator")
                };
                let apart = if mono { 0.0 } else { on_circle(probe.phase, phase) };
                let errors = [
                    ((probe.pitch - high) - low).abs() / OCTAVES,
                    apart / (TURNS * turns + 8.0 * U),
                ];
                assert!(
                    errors.iter().all(|&error| error <= 1.0),
                    "{label}, OP{} at {sample}: {probe:?} against {high} and {phase} after {turns} turns, {errors:?} \
                     of the bounds",
                    k + 1
                );
                worst = [0, 1].map(|n| worst[n].at_least(errors[n]));
            }
        }
        worst
    }
}

/// The way of a note at key 60 through the keys of a tuning.
fn way(tuning: &Tuning) -> Through<'_> {
    Through::new(Place::new(60.0, tuning), 0.0, Modulation::Keys).expect("a way through its keys")
}

#[test]
fn a_way_that_turns_within_a_rounding_goes_on_past_its_turn() {
    // A bend up and a glide down to its target, which falls as fast as the bend rises where a
    // walk of a sample or of half of one has come, or an instant later, before the next number
    // of samples that binary64 has: the walk goes on, up to where the note, which rises from
    // there, passes the next key, before the bend alone passes one.
    let tuning = uneven_steps(&mut Random(7));
    let through = way(&tuning);
    let mut soon = 0;
    for rate in [1.0, 8.0, 1e3] {
        // The glide's slope at its offset of 4.75 keys, −ρ(4.75 + 3), and a bend's as steep or
        // less by some steps of binary64.
        let mut slope = 7.75 * rate;
        for _ in 0..200 {
            for samples in [0.5, 1.0] {
                let bent = through.over([0.24, slope], 0.0, (4.75, rate), (samples, 1.0));
                assert!(samples + bent.length > samples, "{slope} at {rate}: {bent:?}");
                // From 64.99 on, the key rises by half its curvature, ρ²(4.75 + 3), times τ².
                let next = (2.0 * 0.01 / (7.75 * rate * rate)).sqrt();
                let turn = -log2(slope / (7.75 * rate)) * LN_2 / rate;
                if samples + turn <= samples {
                    soon += 1;
                    assert!(
                        bent.length > next && bent.length < 1.1 * next,
                        "{slope} at {rate}: {bent:?} against {next}"
                    );
                }
            }
            slope = f64::next_down(slope);
        }
    }
    assert!(soon > 100, "{soon}");
}

#[test]
fn a_stretch_ends_where_its_way_turns() {
    // A glide down that a bend up turns back before the note has come to the next key below,
    // and the bend alone to the next one above: the stretch goes up to there, along the line on
    // which the note began.
    let tuning = uneven_steps(&mut Random(8));
    let through = way(&tuning);
    for rate in [0.25, 1.0, 2.0] {
        for turn in [0.02, 0.05, 0.09].map(|share| share / rate) {
            let slope = 7.75 * rate * exp2(-rate * turn * LOG2_E);
            let bent = through.over([0.24, slope], 0.0, (4.75, rate), (0.0, 1.0));
            assert!((bent.length - turn).abs() < 1e-13, "{rate}, {turn}: {bent:?}");
            assert!((bent.per_key - (tuning.pitch(65.0) - tuning.pitch(64.0))).abs() < OCTAVES);
        }
    }
}

#[test]
fn a_key_reached_within_a_rounding_is_passed() {
    // A bend of a million keys a sample from 10⁻¹² of a key before one, which it reaches before
    // the next number of samples that binary64 has: the stretch lies on that key's far side, up
    // to the key after it.
    let tuning = uneven_steps(&mut Random(9));
    let through = way(&tuning);
    for (keys, slope, whole) in [(-1e-12, 1e6, 60.0), (1e-12, -1e6, 59.0)] {
        let bent = through.over([keys, slope], 0.0, (0.0, 0.0), (0.75, 0.25));
        let step = tuning.pitch(whole + 1.0) - tuning.pitch(whole);
        assert!((bent.length - 1e-6).abs() < 1e-15, "{bent:?}");
        assert!(
            (bent.slide_slope - slope * step).abs() < 1e6 * OCTAVES,
            "{bent:?}, {step} octaves a key"
        );
    }
}

#[test]
fn a_note_through_the_keys_of_a_tuning_has_its_exact_phase() {
    let mut scenarios: Vec<Scenario> = Vec::new();
    for line in include_str!("data/keyed.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields[0] == "note" {
            scenarios.push(Scenario::new(&fields));
        } else {
            scenarios.last_mut().expect("a note first").take(&fields);
        }
    }
    for playing in [Playing::Steady, Playing::Walked, Playing::Mono] {
        let mut worst = [0.0_f64; 2];
        for (place, scenario) in scenarios.iter_mut().enumerate() {
            let seen = scenario.worst(playing, &format!("note {place}, {playing:?}"));
            worst = [0, 1].map(|n| worst[n].at_least(seen[n]));
        }
        println!("{playing:?}: the worst pitch and phase {worst:?} of their bounds");
    }
    let checks: usize = scenarios.iter().map(|scenario| scenario.checks.len()).sum();
    assert!(checks > 500, "{checks}");
}
