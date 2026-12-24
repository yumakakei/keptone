// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tunings of Scala's files (docs/MATH.md §2.1). Each function of a tuning against
//! exact arithmetic on what the files say and mpmath's logarithms
//! (`scripts/tuning_references.py`). An engine that plays in one, beside one in 12-TET
//! that reaches the same pitches by other laws, one signal within the bounds of both
//! renders' roundings ([`common::beside`]): a tuning of twelve equal steps a few keys
//! off, beside notes with that per-note pitch, and one of twice as many steps to an
//! octave, whose keys twice as far from the reference have the same pitches, beside the
//! same notes in 12-TET, their scalings, glides, transpositions and bends with them
//! (§2.4, §2.6, §7.3). Glissandos over keys that have no pitch, against the last that has
//! one of those that a glissando in 12-TET passes, and through a new tuning. The notes
//! that do not sound, and those that go on. A tuning that comes while notes sound. Drawn
//! input in drawn tunings, their numbers of any magnitude, every sample finite; and on
//! their scales, beside voices that walk each sample.

mod common;

use std::collections::BTreeMap;

use common::beside::{Beside, Input, assert_one_signal};
use common::tunings::{audible_tuning, drawn_tuning, equal_steps, mapping, scale, uneven_steps};
use common::{Host, Random, drawn_with, near, scales, sounding_part};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Engine, Event, Key, Kind, Notes, Player, To};
use keptone_engine::pieces::Portamento;
use keptone_engine::portamento::{Glissando, speed};
use keptone_engine::time::Instant;
use keptone_engine::tuning::{Place, Tuning};
use keptone_math::MinMax;
use keptone_model::function::{Polyphony, PortamentoMode};
use keptone_model::part::{NoteShift, Part};
use keptone_model::scala::{parse_kbm, parse_scl};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Mode, Value as Parameter};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// 12-TET five keys higher: twelve equal steps, key 64 at 440 Hz.
fn five_higher() -> Tuning {
    Tuning::scala(
        None,
        Some(&mapping("12 0 127 60 64 440.0 12 0 1 2 3 4 5 6 7 8 9 10 11")),
        440.0,
    )
}

/// Quarter tones: twenty-four equal steps, key 69 at 440 Hz, so that the key 69 + 2j has
/// the pitch of 12-TET's 69 + j.
fn quarter_tones() -> Tuning {
    equal_steps(24, 50)
}

/// The keys of an octave from C on, by their semitones.
type Keys = &'static [u8];

/// All of them, the white ones, and those from C to E with A.
const EVERY: Keys = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const WHITES: Keys = &[0, 2, 4, 5, 7, 9, 11];
const LOWS: Keys = &[0, 1, 2, 3, 4, 9];

/// 12-TET on some keys of each octave alone, the others without a pitch.
fn alone(keys: Keys) -> Tuning {
    if keys.len() == EVERY.len() {
        return Tuning::equal(440.0);
    }
    let entries: Vec<String> = EVERY
        .iter()
        .map(|key| {
            if keys.contains(key) {
                key.to_string()
            } else {
                "x".to_owned()
            }
        })
        .collect();
    let pattern = format!("12 0 127 60 69 440.0 12 {}", entries.join(" "));
    Tuning::scala(None, Some(&mapping(&pattern)), 440.0)
}

/// Whether a key is one of some keys of each octave.
fn among(keys: Keys, key: f64) -> bool {
    keys.iter().any(|&of| near(key.rem_euclid(12.0), f64::from(of), 0.0))
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// Settings under which an engine is prepared at once, without its table of the band-limited
/// self-loop, and gives its voices' samples as they are.
const BARE: [(&str, Value); 2] = [
    ("engine.oversampling", Value::Integer(1)),
    ("feedback.series_beta_max", Value::Number(0.0)),
];

/// An engine for some changes of its settings.
fn prepared(changes: &[(&str, Value)], parts: &[Part]) -> Engine {
    prepared_at(RATE, changes, parts)
}

/// An engine whose positions are there at once, for some changes of its settings at a host's
/// rate.
fn prepared_at(rate: f64, changes: &[(&str, Value)], parts: &[Part]) -> Engine {
    let mut settings = Settings::new();
    for &(name, value) in [("control.glide_s", Value::Number(0.0))].iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    Engine::new(&settings, rate, parts).expect("an engine")
}

/// A note's start on the first channel.
fn on(number: u8) -> Kind {
    Kind::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 90.0,
        id: None,
    }
}

/// A key's release on the first channel.
fn off(number: u8) -> Kind {
    Kind::NoteOff {
        notes: Notes::on(0, key(number)),
    }
}

/// The per-note pitch of every note.
const fn all(keys: f64) -> Kind {
    Kind::PerNote {
        notes: Notes::ALL,
        keys,
    }
}

/// How many cases a test draws.
const CASES: u64 = if cfg!(debug_assertions) { 12 } else { 40 };

#[test]
fn a_tuning_is_what_its_files_say() {
    let number = |field: &str| f64::from_bits(u64::from_str_radix(field, 16).expect("a number"));
    let text = |field: &str| -> Option<Vec<u8>> {
        let byte = |at: usize| u8::from_str_radix(&field[at..at + 2], 16).expect("a byte");
        (field != "-").then(|| (0..field.len()).step_by(2).map(byte).collect())
    };
    let mut tuning = Tuning::equal(440.0);
    let mut worst: BTreeMap<&str, (f64, u32)> = BTreeMap::new();
    for line in include_str!("data/tuning.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields: Vec<&str> = line.split(' ').collect();
        let x = number(fields[1]);
        if fields[0] == "tuning" {
            let scale = text(fields[3]).map(|text| parse_scl(&text).expect("a scale"));
            let mapping = text(fields[4]).map(|text| parse_kbm(&text).expect("a mapping"));
            tuning = Tuning::scala(scale.as_ref(), mapping.as_ref(), x);
            assert!(near(tuning.period(), number(fields[2]), 0.0), "{line}");
            // Its keys have a pitch each, or one of them has none.
            let every = (0..128).all(|key| tuning.sounds(f64::from(key)));
            assert_eq!(tuning.full(), every, "{line}");
            continue;
        }
        let place = Place::new(x, &tuning);
        let given = match fields[0] {
            "sounds" => {
                assert_eq!(tuning.sounds(x), fields[2] == "1", "{line}");
                assert_eq!(place.sounds(0.0), fields[2] == "1", "{line}");
                continue;
            }
            "pitch" => tuning.pitch(x),
            "measured" => place.measured(),
            "octaves" => place.octaves(number(fields[2])),
            "keys" => place.keys(number(fields[2])),
            other => panic!("{other}"),
        };
        let [high, low, bound] = [3, 2, 1].map(|back| number(fields[fields.len() - back]));
        let share = ((given - high) - low).abs() / bound;
        assert!(
            share <= 1.0,
            "{} {x}: {given:e}, {share} of its bound off {high:e}",
            fields[0]
        );
        let of = worst.entry(fields[0]).or_insert((0.0, 0));
        *of = (of.0.at_least(share), of.1 + 1);
        if fields[0] == "octaves" {
            let keys = number(fields[2]);
            assert!(near(place.semitones(keys), 12.0 * given, 2.0), "{line}");
        }
    }
    println!("the largest shares of their bounds: {worst:?}");
    assert!(worst.values().all(|&(_, count)| count > 700), "{worst:?}");
}

#[test]
fn a_place_in_12_tet_is_its_key_alone() {
    let equal = Tuning::equal(432.0);
    let mut random = Random(0x0065_7175_616C);
    for _ in 0..10_000 {
        let (of, keys) = (random.wild(127.0), random.wild(48.0));
        for place in [Place::new(of, &equal), Place::from(of)] {
            assert_eq!(place, Place::from(of));
            let twelve = (12.0 * keys).clamp(-f64::MAX, f64::MAX);
            for (given, expected) in [
                (place.key(), of),
                (place.measured(), of),
                (place.octaves(keys), keys / 12.0),
                (place.semitones(keys), keys),
                (place.keys(keys), twelve),
            ] {
                assert!(
                    near(given, expected, 2.0),
                    "{given}, not {expected}, from {of} by {keys}"
                );
            }
            assert!(place.sounds(keys) && place.full());
        }
    }
    // Neither file is 12-TET itself.
    let neither = Tuning::scala(None, None, 432.0);
    assert_eq!(neither, equal);
    assert!(near(neither.period(), 12.0, 0.0));
}

#[test]
fn a_new_a4_moves_what_goes_by_it() {
    // Every key without a mapping; and with one the keys outside it alone, those next to
    // them that have no pitch with them.
    let just = scale(&["9/8", "5/4", "4/3", "3/2", "5/3", "15/8", "2/1"]);
    let partial = mapping("4 40 80 60 60 300.0 7 0 x x 2");
    for given in [None, Some(&partial)] {
        let mut moved = Tuning::scala(Some(&just), given, 440.0);
        let before = moved.clone();
        moved.set_a4(466.0);
        assert_eq!(moved, Tuning::scala(Some(&just), given, 466.0));
        for number in 0..128 {
            let key = f64::from(number);
            let by = moved.pitch(key) - before.pitch(key);
            let whole = keptone_math::log2(466.0 / 440.0);
            let within = given.is_some() && (40..=80).contains(&number);
            // Key 80 plays the pattern's first entry; no key from 40 on is without a pitch
            // outside those that have one within the mapping.
            assert!(
                if within {
                    by.abs() < 1e-15
                } else {
                    (by - whole).abs() < 1e-14
                },
                "key {number}: {by}"
            );
        }
    }
}

/// The settings that a case of notes in two tunings draws: where a voice takes its LFO and
/// its keys of the scalings from, at a reach at which its discontinuities are band-limited
/// or none, and within which budget its samples are walked.
fn case(random: &mut Random, scaling: &[u8]) -> Vec<(&'static str, Value)> {
    let mut choice = |of: &[u8]| Value::Choice(of[random.index(of.len())]);
    vec![
        ("lfo.scope", choice(&[0, 1])),
        ("scaling.key", choice(scaling)),
        ("scaling.rate_key", choice(&[0, 1])),
        ("feedback.series_beta_max", Value::Number(0.0)),
        ("output.discontinuity_reach", Value::Integer([0, 16][random.index(2)])),
        // One in four walks every sample that a corner divides on the rule's equal parts.
        ("osc.max_pieces", Value::Integer([1, 256, 256, 256][random.index(4)])),
    ]
}

/// A part whose notes glide, in one of the modes of the portamento, or do not.
fn gliding(random: &mut Random, mut part: Part) -> Part {
    let function = &mut part.function;
    function.polyphony = [Polyphony::Poly, Polyphony::Mono][random.index(2)];
    function.portamento_mode = [PortamentoMode::Retain, PortamentoMode::Follow][random.index(2)];
    function.portamento_time = value([0.0, 30.0, 45.5, 60.0][random.index(4)]);
    function.pitch_bend_range = value(7.0);
    part
}

/// Input of notes on the keys 69 + `spread`·j, j drawn from −12 to 12, with their
/// releases, the bend, the pedals and the notes' own pitches, whose offset by `keys` each
/// of them takes from its start.
fn notes(random: &mut Random, samples: u64, spread: i64) -> Vec<(u64, Kind)> {
    let mut events = vec![(
        0,
        Kind::Portamento {
            to: To::Channel(0),
            on: true,
        },
    )];
    let mut at = 50;
    let mut held: Vec<u8> = Vec::new();
    while at < samples {
        let number = 69 + spread * (i64::try_from(random.below(25)).expect("a step") - 12);
        let number = u8::try_from(number).expect("a key");
        let kind = match random.below(10) {
            0..=4 if held.len() < 5 && !held.contains(&number) => {
                held.push(number);
                on(number)
            }
            5 | 6 if !held.is_empty() => off(held.swap_remove(random.index(held.len()))),
            7 => Kind::Bend {
                to: To::Channel(0),
                position: random.unit().mul_add(2.0, -1.0),
            },
            8 => Kind::Sustain {
                to: To::Channel(0),
                on: random.one_in(2),
            },
            _ => Kind::Portamento {
                to: To::Channel(0),
                on: random.one_in(4),
            },
        };
        events.push((at, kind));
        at += 200 + random.below(900);
    }
    events
}

/// Asserts that a part's notes in a tuning, which their events bring in, and others in
/// 12-TET give one signal ([`assert_one_signal`]), sixteen voices at once at most, the part
/// exchanged for a second at two samples; counts the cases whose outputs' bound told
/// something, and those that sound; gives the tunings that the first leaves.
fn assert_tuned(
    settings: &[(&str, Value)],
    parts: [&Part; 2],
    tuned: (Tuning, &[(u64, Kind)]),
    others: &[(u64, Kind)],
    counted: (u64, &mut [u64; 2]),
) -> Vec<Tuning> {
    assert_plays_as(settings, [parts; 2], tuned, others, counted)
}

/// [`assert_tuned`], the notes in 12-TET of parts of their own.
fn assert_plays_as(
    settings: &[(&str, Value)],
    [[part, second], [own, own_second]]: [[&Part; 2]; 2],
    (tuning, tuned): (Tuning, &[(u64, Kind)]),
    others: &[(u64, Kind)],
    (seed, told): (u64, &mut [u64; 2]),
) -> Vec<Tuning> {
    let mut engines = [part, own].map(|part| prepared(settings, core::slice::from_ref(part)));
    let exchanged = |events: &[(u64, Kind)]| {
        let exchange = Kind::Patch { part: 0, index: 0 };
        let mut events = events.to_vec();
        events.extend([(3021, exchange), (6310, exchange)]);
        events
    };
    let events = [exchanged(tuned), exchanged(others)];
    let [compiled, beside] = [second, own_second].map(|part| CompiledPart::new(part, engines[0].configuration()));
    let mut inputs = [
        Input {
            host: Host::tuned(vec![tuning]),
            events: &events[0],
            parts: vec![compiled],
            ..Input::default()
        },
        Input {
            events: &events[1],
            parts: vec![beside],
            ..Input::default()
        },
    ];
    let label = format!("seed {seed}, algorithm {:?}, {settings:?}", part.patch.voice.algorithm);
    let parts = [part, second, own, own_second];
    let (compared, peak) = assert_one_signal(engines.each_mut(), inputs.each_mut(), (0, 9000), (&parts, 16), &label);
    *told = [told[0] + u64::from(compared), told[1] + u64::from(peak > 1e-3)];
    let [Input { host, .. }, _] = inputs;
    host.tunings
}

#[test]
fn notes_in_a_tuning_some_keys_higher_play_as_notes_so_much_higher() {
    // The scalings take the key, and the rates' key under `frequency` the pitch's distance
    // from the reference key's, neither of which a tuning of 12-TET's intervals moves, as
    // the per-note pitch moves neither; without a detune, whose law takes the pitch.
    let mut random = Random(0x6869_6768_6572);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let parts = [(); 2].map(|()| {
            let mut part = sounding_part(&mut random, algorithm);
            for operator in &mut part.patch.voice.operators {
                operator.detune = value(7.0);
            }
            gliding(&mut random, part)
        });
        let settings = case(&mut random, &[0]);
        let events = notes(&mut random, 9000, 1);
        let mut tuned = vec![(0, Kind::Tuning)];
        tuned.extend(&events);
        let higher: Vec<(u64, Kind)> = events
            .iter()
            .flat_map(|&(at, kind)| {
                let starts = matches!(kind, Kind::NoteOn { .. });
                [Some((at, kind)), starts.then_some((at, all(5.0)))]
            })
            .flatten()
            .collect();
        let left = assert_tuned(
            &settings,
            parts.each_ref(),
            (five_higher(), &tuned),
            &higher,
            (seed, &mut told),
        );
        assert_eq!(left, [Tuning::equal(440.0)], "the one before it, given back");
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn notes_in_quarter_tones_play_as_those_of_12_tet_at_their_pitches() {
    // Twice as many keys from the reference to the same pitch: the detune, the scalings that
    // take the pitch, the glides and the octaves of a transposition, which move by the
    // tuning's period, all go by the pitch.
    let mut random = Random(0x0071_7561_7274_6572);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let parts = [(); 2].map(|()| {
            let mut part = sounding_part(&mut random, algorithm);
            // An octave at most in all, so that the keys stay among MIDI's, outside which
            // the tuning is 12-TET.
            let [whole, own] = [(); 2].map(|()| [-12.0, 0.0, 12.0][random.index(3)]);
            part.patch.voice.transpose = value(24.0 + own);
            part.note_shift = NoteShift::new(whole - own).expect("a shift");
            gliding(&mut random, part)
        });
        let mut settings = case(&mut random, &[1, 2]);
        settings.push(("tuning.transpose_octave", Value::Choice(1)));
        let start = random.0;
        let events = notes(&mut random, 9000, 1);
        // The same draws, on keys twice as far apart.
        let mut tuned = vec![(0, Kind::Tuning)];
        tuned.extend(notes(&mut Random(start), 9000, 2));
        assert_tuned(
            &settings,
            parts.each_ref(),
            (quarter_tones(), &tuned),
            &events,
            (seed, &mut told),
        );
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn notes_through_the_keys_of_twelve_equal_steps_play_as_those_of_12_tet() {
    // `tuning.modulation = keys`: the bend, the notes' own pitches and the glides go through
    // the scale's keys one after another, and give the pitches that 12-TET gives them at
    // once, also where they go past MIDI's keys, into 12-TET itself.
    let mut random = Random(0x6B65_7973_3132);
    let mut told = [0; 2];
    for seed in 0..2 * CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let parts = [(); 2].map(|()| {
            let part = sounding_part(&mut random, algorithm);
            let mut part = gliding(&mut random, part);
            part.function.glissando = random.one_in(3);
            part.function.pitch_bend_range = value([7.0, 2.0, 12.0][random.index(3)]);
            part.function.pitch_bend_step = value([0.0, 0.0, 1.0][random.index(3)]);
            part
        });
        let mut settings = case(&mut random, &[0, 1, 2]);
        settings.push(("tuning.modulation", Value::Choice(1)));
        settings.push(("control.glide_s", Value::Number([0.0, 0.003, 0.03][random.index(3)])));
        let spread = [1, 4][random.index(2)];
        let mut events = notes(&mut random, 9000, spread);
        for _ in 0..6 {
            let far = [3.0, 40.0][random.index(2)];
            events.push((random.below(9000), all(far * random.unit().mul_add(2.0, -1.0))));
        }
        events.sort_by_key(|&(at, _)| at);
        let mut tuned = vec![(0, Kind::Tuning)];
        tuned.extend(&events);
        assert_tuned(
            &settings,
            parts.each_ref(),
            (equal_steps(12, 100), &tuned),
            &events,
            (seed, &mut told),
        );
    }
    println!("{told:?}");
    assert!(4 * told[0] >= 2 * CASES && 10 * told[1] > 16 * CASES, "{told:?}");
}

#[test]
fn notes_through_the_keys_of_whole_tones_go_twice_as_far() {
    // `tuning.modulation = keys` in a scale of six steps an octave: a bend and a note's own
    // pitch of so many keys are twice as many semitones, for the fixed operators too, and
    // the keys of the scalings that take the pitch go by it.
    let mut random = Random(0x7768_6F6C_6573);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let parts = [(); 2].map(|()| {
            let mut part = sounding_part(&mut random, algorithm);
            let own = [-12.0, 0.0, 12.0][random.index(3)];
            part.patch.voice.transpose = value(24.0 + own);
            part.note_shift = NoteShift::new(0.0).expect("a shift");
            let mut part = gliding(&mut random, part);
            part.function.portamento_time = value(0.0);
            part.function.pitch_bend_step = value(0.0);
            part
        });
        // Twice the bend's range.
        let further = parts.clone().map(|mut part| {
            part.function.pitch_bend_range = value(14.0);
            part
        });
        let mut settings = case(&mut random, &[1, 2]);
        settings.push(("tuning.modulation", Value::Choice(1)));
        settings.push(("tuning.transpose_octave", Value::Choice(1)));
        settings.push(("control.glide_s", Value::Number([0.0, 0.003, 0.03][random.index(3)])));
        let start = random.0;
        let mut events = notes(&mut random, 9000, 2);
        let mut tuned = vec![(0, Kind::Tuning)];
        tuned.extend(notes(&mut Random(start), 9000, 1));
        for _ in 0..6 {
            let (at, keys) = (random.below(9000), 3.0 * random.unit().mul_add(2.0, -1.0));
            tuned.push((at, all(keys)));
            events.push((at, all(2.0 * keys)));
        }
        tuned.sort_by_key(|&(at, _)| at);
        events.sort_by_key(|&(at, _)| at);
        assert_plays_as(
            &settings,
            [parts.each_ref(), further.each_ref()],
            (equal_steps(6, 200), &tuned),
            &events,
            (seed, &mut told),
        );
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn a_tuning_that_comes_while_notes_sound_moves_them_as_their_own_pitch_does() {
    // And one that goes: at the instants of the events, whatever the voices do there.
    let mut random = Random(0x636F_6D65_7320);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let parts = [(); 2].map(|()| {
            let mut part = sounding_part(&mut random, algorithm);
            for operator in &mut part.patch.voice.operators {
                operator.detune = value(7.0);
            }
            gliding(&mut random, part)
        });
        let settings = case(&mut random, &[0]);
        let events = notes(&mut random, 9000, 1);
        let [comes, goes] = [2000 + random.below(1500), 5000 + random.below(1500)];
        let mut tuned = events.clone();
        tuned.extend([(comes, Kind::Tuning), (goes, Kind::Tuning)]);
        let mut higher: Vec<(u64, Kind)> = events
            .iter()
            .flat_map(|&(at, kind)| {
                let starts = matches!(kind, Kind::NoteOn { .. }) && (comes..goes).contains(&at);
                [Some((at, kind)), starts.then_some((at, all(5.0)))]
            })
            .flatten()
            .collect();
        higher.extend([(comes, all(5.0)), (goes, all(0.0))]);
        let left = assert_tuned(
            &settings,
            parts.each_ref(),
            (five_higher(), &tuned),
            &higher,
            (seed, &mut told),
        );
        assert_eq!(left, [five_higher()], "back where it was");
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn a_new_a4_moves_notes_as_the_master_tune_does() {
    // By the same interval at the same instants, whatever the voices do there: it moves every
    // pitch that goes by it, and neither a fixed operator nor a scaling; without a detune,
    // whose law takes the key's pitch.
    let mut random = Random(0x6134_2061_3420);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let mut part = sounding_part(&mut random, algorithm);
        for operator in &mut part.patch.voice.operators {
            operator.detune = value(7.0);
        }
        part.patch.voice.operators[1].mode = Mode::Fixed;
        let part = gliding(&mut random, part);
        let settings = case(&mut random, &[0, 1, 2]);
        let events = notes(&mut random, 9000, 1);
        let (mut moved, mut tuned) = (events.clone(), events);
        for _ in 0..3 {
            let (at, cents) = (random.below(9000), random.unit().mul_add(400.0, -200.0));
            let hz = 440.0 * keptone_math::exp2(cents / 1200.0);
            moved.push((at, Kind::A4 { hz }));
            tuned.push((at, Kind::MasterTune { cents }));
        }
        let equal = (Tuning::equal(440.0), &moved[..]);
        assert_tuned(&settings, [&part; 2], equal, &tuned, (seed, &mut told));
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn a_new_a4_is_a_new_tuning_of_the_same_files() {
    let mut random = Random(0x6669_6C65_7361);
    let mut told = 0;
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let part = sounding_part(&mut random, algorithm);
        let part = gliding(&mut random, part);
        let settings = case(&mut random, &[0, 1, 2]);
        let first = drawn_tuning(&mut random, false);
        let mut second = first.clone();
        second.set_a4(466.0);
        let at = 2000 + random.below(4000);
        let mut events = vec![(0, Kind::Tuning)];
        events.extend(notes(&mut random, 9000, 1));
        let (mut moved, mut tuned) = (events.clone(), events);
        // No frequency changes nothing.
        moved.extend([0.0, -440.0, f64::NAN, f64::INFINITY].map(|hz| (at / 2, Kind::A4 { hz })));
        moved.push((at, Kind::A4 { hz: 466.0 }));
        tuned.push((at, Kind::Tuning));
        let mut engines = [(); 2].map(|()| prepared(&settings, core::slice::from_ref(&part)));
        let mut inputs = [
            Input {
                host: Host::tuned(vec![first.clone()]),
                events: &moved,
                ..Input::default()
            },
            Input {
                host: Host::tuned(vec![first, second]),
                events: &tuned,
                ..Input::default()
            },
        ];
        let label = format!("seed {seed}, {settings:?}");
        let (compared, _) = assert_one_signal(engines.each_mut(), inputs.each_mut(), (0, 9000), (&[&part], 16), &label);
        told += u64::from(compared);
    }
    assert!(4 * told >= CASES, "{told}");
}

/// A part of VOICE INIT whose notes glide by glissando.
fn stepping(polyphony: Polyphony, mode: PortamentoMode, time: f64) -> Part {
    let mut part = Part::initial(true);
    part.function.polyphony = polyphony;
    part.function.portamento_mode = mode;
    part.function.portamento_time = value(time);
    part.function.glissando = true;
    part
}

/// The key of 12-TET's scale that the voice of the first part's first slots sound at, by
/// their slots, at the engine's last sample.
fn heard(engine: &Engine, slot: usize) -> f64 {
    let at = Instant::at(engine.sample() - 1);
    let context = engine.context_of(0, slot).expect("a part");
    let voice = engine.voice(0, slot).expect("a slot");
    voice.heard(at, &context).expect("a note")
}

/// The two TIMEs between which a glissando's part goes at samples.
const TIMES: [f64; 2] = [55.0, 48.0];

/// Renders a mono part of VOICE INIT whose glissandos go to keys at samples, in tunings of
/// some keys alone that come at samples, its TIME the other of [`TIMES`] from each of some
/// samples on, and asserts of every sample the key that sounds: that of the same glissando
/// in 12-TET, or the last of those that have a pitch in the tuning; one that comes to have
/// none while it sounds goes on (MATH §2.1, §7.3). How many keys it passes over, and how
/// many go on.
fn assert_glissando(tunings: &[(u64, Keys)], exchanges: &[u64], keys: &[(u64, u8)], samples: u64) -> (usize, u64) {
    let [part, other] = TIMES.map(|time| stepping(Polyphony::Mono, PortamentoMode::Retain, time));
    let mut engine = prepared(&BARE, &[part]);
    let mut patches = [CompiledPart::new(&other, engine.configuration())];
    let mut host = Host::tuned(tunings.iter().map(|&(_, keys)| alone(keys)).collect());
    let mut events: Vec<(u64, Kind)> = tunings.iter().map(|&(at, _)| (at, Kind::Tuning)).collect();
    events.extend(exchanges.iter().map(|&at| (at, Kind::Patch { part: 0, index: 0 })));
    // The keys go up, each held under the next, and down by their releases.
    let mut held: Vec<u8> = Vec::new();
    for &(at, to) in keys {
        if held.contains(&to) {
            while let Some(from) = held.pop_if(|last| *last != to) {
                events.push((at, off(from)));
            }
        } else {
            held.push(to);
            events.push((at, on(to)));
        }
    }
    let mut kappas = TIMES.map(|time| speed(time).expect("a speed"));
    let mut mirror = Glissando::new(Instant::at(0), 0.0, kappas[0], RATE);
    let mut target = f64::from(keys[0].1);
    let (mut sounding, mut have) = (target, EVERY);
    let (mut passed, mut gone_on) = (Vec::new(), 0);
    for n in 0..samples {
        host.render(&mut engine, (&events, &[]), &mut patches, 1);
        let at = Instant::at(n);
        for &(when, to) in keys.iter().filter(|&&(when, _)| when == n) {
            let to = f64::from(to);
            if when == keys[1].0 {
                mirror = Glissando::new(at, target - to, kappas[0], RATE);
            } else {
                mirror.advance(at);
                mirror.retarget(at, target - to, Place::from(target));
            }
            target = to;
        }
        if exchanges.contains(&n) {
            kappas.swap(0, 1);
            mirror.advance(at);
            mirror.set_speed(at, kappas[0], RATE, Place::from(target));
        }
        let on_the_way = target + mirror.offset_at(at);
        if let Some(&(_, now)) = tunings.iter().find(|&&(when, _)| when == n) {
            // A step since the sample before was made in the tuning before.
            if among(have, on_the_way) {
                sounding = on_the_way;
            }
            have = now;
        }
        if among(have, on_the_way) {
            sounding = on_the_way;
        } else if (on_the_way - sounding).abs() < 0.5 {
            gone_on += 1;
        } else {
            passed.push(on_the_way.round().to_bits());
        }
        let given = heard(&engine, 0);
        assert!((given - sounding).abs() < 1e-12, "sample {n}: {given}, not {sounding}");
    }
    assert!((heard(&engine, 0) - target).abs() < 1e-12, "at its target");
    passed.dedup();
    (passed.len(), gone_on)
}

#[test]
fn a_glissando_passes_over_the_keys_that_have_no_pitch() {
    // A mono part that goes up from 60 to 62 and to 76, back to 62 on its way, and up again,
    // by the white keys alone, in each of which it sounds until it comes to the next.
    let keys = [(0, 60), (100, 62), (6000, 76), (14_000, 62), (20_000, 76)];
    let (passed, gone_on) = assert_glissando(&[(0, WHITES)], &[], &keys, 36_000);
    assert!(passed > 6, "{passed} black keys passed");
    assert_eq!(gone_on, 0);
    // And from C to E alone, at speeds that change on the way, whatever sounds then.
    let exchanges: Vec<u64> = (1..60).map(|n| 601 * n).collect();
    let (passed, gone_on) = assert_glissando(&[(0, LOWS)], &exchanges, &keys, 36_000);
    assert!(passed > 6, "{passed} keys passed");
    assert_eq!(gone_on, 0);
}

#[test]
fn a_glissando_finds_the_key_that_sounds_however_far_it_has_come() {
    // Glissandos up to a key and down to it, from some keys away and from 2⁵³ to 2⁶² of them,
    // in a tuning that has the pitches of C to E and A alone and in one that has that of the
    // key 0 alone of MIDI's: at each key that they come to, the last before it that has a pitch
    // sounds, up to 127 keys back, among keys that a count of the steps from where they
    // began tells apart no more.
    let lone: Vec<String> = (0..128_u8)
        .map(|key| if key == 0 { key.to_string() } else { "x".to_owned() })
        .collect();
    let lone = mapping(&format!("128 0 127 0 0 8.175798915643707 12 {}", lone.join(" ")));
    let (mut unheard, mut far, mut most) = (0, 0, 0.0_f64);
    for tuning in [alone(LOWS), Tuning::scala(None, Some(&lone), 440.0)] {
        for (key, from, rate) in [0.0, 64.0, 127.0].into_iter().flat_map(|key| {
            let afar = (53..=62).flat_map(|power| [-1.0, 1.0].map(|side| side * keptone_math::exp2(f64::from(power))));
            let near = [(key, -40.0, 1.0), (key, 50.0, 1.0)];
            near.into_iter().chain(afar.map(move |from| (key, from, 0.0)))
        }) {
            let place = Place::new(key, &tuning);
            // Its speed: a key a sample, or all of its way in 1000 samples.
            let keys = if rate > 0.0 { rate } else { f64::abs(from) / 1000.0 };
            let mut glissando = Glissando::new(Instant::at(0), from, keys * RATE / 36.0, RATE);
            let way = f64::abs(from) / keys;
            for before in (1..=60_u32).rev().map(f64::from) {
                // Before its end by so many keys, as near as an instant tells them.
                let at = Instant::at(0).after(way - before / keys).expect("an instant");
                if at < Instant::at(0) {
                    continue;
                }
                glissando.advance(at);
                let heard = glissando.offset();
                let mut expected = heard;
                while !near(heard, 0.0, 0.0) && !near(expected, from, 0.0) && !tuning.sounds(key + expected) {
                    expected += from.signum();
                }
                let sounding = glissando.sounding(place);
                assert_eq!(sounding.to_bits(), expected.to_bits(), "{heard} from {from:e} to {key}");
                let passed = !near(heard, expected, 0.0);
                unheard += u32::from(passed);
                far += u32::from(passed && f64::abs(from) > 1e15);
                most = most.at_least((heard - expected).abs());
            }
        }
    }
    println!("{unheard} keys passed over, {far} of them from afar, {most} at once at the most");
    assert!(unheard > 200 && far > 100 && most > 120.0, "{unheard}, {far}, {most}");
}

#[test]
fn a_new_tuning_leaves_a_glissando_the_key_that_it_has_come_to() {
    // The tuning loses the black keys, or those above E, and has them again on the way, at
    // speeds that change too: the one that sounds when it loses them goes on to the next
    // that has a pitch, and the one that the glissando has come to unheard sounds as soon
    // as it has one again, whether every key has or not.
    let mut random = Random(0x7265_7475_6E65);
    let keys = [(0, 60), (100, 62), (2000, 86), (26_000, 60)];
    let (mut passed, mut gone_on) = (0, 0);
    for _ in 0..CASES {
        let mut at = 0;
        let (mut tunings, mut exchanges) = (vec![(0, EVERY)], Vec::new());
        while at < 45_000 {
            at += 1 + random.below(2500);
            tunings.push((at, [EVERY, WHITES, LOWS][random.index(3)]));
            at += 1 + random.below(200);
            exchanges.push(at);
        }
        // None at the instant of a key, where the two would act in one order or the other.
        exchanges.retain(|at| keys.iter().all(|(when, _)| when != at));
        tunings.retain(|(at, _)| keys.iter().skip(1).all(|(when, _)| when != at));
        let seen = assert_glissando(&tunings, &exchanges, &keys, 52_000);
        (passed, gone_on) = (passed + seen.0, gone_on + seen.1);
    }
    let cases = usize::try_from(CASES).expect("a few");
    assert!(passed > 5 * cases && gone_on > 100 * CASES, "{passed}, {gone_on}");
}

/// A glissando that goes from one key to another from [`Steps::START`] on, in a tuning
/// and at a rate at which each of its steps lies at a sample's instant.
struct Steps {
    part: Part,
    tuning: Tuning,
    keys: [u8; 2],
    rate: f64,
    /// The samples at which another key sounds, with the key.
    heard: Vec<(u64, u8)>,
}

impl Steps {
    /// The sample of the second key.
    const START: u64 = 100;

    /// One of a drawn part of an algorithm, without a detune, whose law takes the pitch of
    /// the key that the glissando goes to.
    fn drawn(random: &mut Random, algorithm: u8) -> Self {
        let mut part = sounding_part(random, algorithm);
        part.patch.voice.transpose = value(24.0);
        for operator in &mut part.patch.voice.operators {
            operator.detune = value(7.0);
        }
        part.function.portamento_time = value([30.0, 45.5, 52.0][random.index(3)]);
        part.function.glissando = true;
        let kappa = speed(part.function.portamento_time.get()).expect("a speed");
        let samples = [256_u32, 300, 512][random.index(3)];
        let tuning = [quarter_tones(), alone(WHITES), alone(LOWS)][random.index(3)].clone();
        // On keys that have a pitch in each.
        let mut pick = || 48 + 12 * random.below(4) + [0, 2, 4, 9][random.index(4)];
        let [from, to] = [pick(), pick()].map(|key| u8::try_from(key).expect("a key"));
        let heard = (1..=from.abs_diff(to))
            .map(|step| {
                let key = if from < to { from + step } else { from - step };
                (Self::START + u64::from(step) * u64::from(samples), key)
            })
            .filter(|&(_, key)| tuning.sounds(f64::from(key)))
            .collect();
        Self {
            part,
            tuning,
            keys: [from, to],
            // 36 keys a second at an octave a second.
            rate: 36.0 * kappa * f64::from(samples),
            heard,
        }
    }

    /// Asserts that its engine, in its tuning, gives the signal of another's input, in 12-TET.
    fn assert_plays(
        &self,
        (scalings, other): (u8, &Part),
        others: &[(u64, Kind)],
        parts: &[Part],
        label: &str,
    ) -> [u64; 2] {
        let settings = [
            BARE.as_slice(),
            &[
                ("scaling.rate_key", Value::Choice(scalings)),
                ("output.discontinuity_reach", Value::Integer(0)),
            ],
        ]
        .concat();
        let [mut engine, mut beside] =
            [&self.part, other].map(|part| prepared_at(self.rate, &settings, core::slice::from_ref(part)));
        let tuned = [
            (0, Kind::Tuning),
            (
                0,
                Kind::Portamento {
                    to: To::Channel(0),
                    on: true,
                },
            ),
            (0, on(self.keys[0])),
            (Self::START, on(self.keys[1])),
        ];
        let compiled = parts.iter().map(|part| CompiledPart::new(part, engine.configuration()));
        let mut inputs = [
            Input {
                host: Host::tuned(vec![self.tuning.clone()]),
                events: &tuned,
                ..Input::default()
            },
            Input {
                events: others,
                parts: compiled.collect(),
                ..Input::default()
            },
        ];
        let label = format!("{label}, {:?} at {} Hz", self.keys, self.rate);
        let played: Vec<&Part> = core::iter::once(&self.part).chain(parts).collect();
        let (compared, peak) = assert_one_signal(
            [&mut engine, &mut beside],
            inputs.each_mut(),
            (0, 9000),
            (&played, 16),
            &label,
        );
        [u64::from(compared), u64::from(peak > 1e-3)]
    }
}

#[test]
fn a_glissando_sounds_as_a_note_that_moves_by_its_own_pitch() {
    // Its note in 12-TET goes to the pitch of each key that sounds, the scalings and the
    // rates' key taking the key that both go to.
    let mut random = Random(0x6B65_7973_2070);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let steps = Steps::drawn(&mut random, algorithm);
        let [from, to] = steps.keys;
        // The own pitch of a note of a key, in keys, at which it has another key's pitch.
        let own = |number: u8, sounds: u8| Kind::PerNote {
            notes: Notes::on(0, key(number)),
            keys: 12.0 * (steps.tuning.pitch(f64::from(sounds)) - Tuning::equal(440.0).pitch(f64::from(number))),
        };
        let mut others = vec![
            (0, on(from)),
            (0, own(from, from)),
            (Steps::START, on(to)),
            (Steps::START, own(to, from)),
        ];
        others.extend(steps.heard.iter().map(|&(at, heard)| (at, own(to, heard))));
        let label = format!("seed {seed}, algorithm {algorithm}");
        let seen = steps.assert_plays((1, &steps.part), &others, &[], &label);
        told = [told[0] + seen[0], told[1] + seen[1]];
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn a_glissando_takes_the_rates_key_to_the_keys_that_sound() {
    // Its note in 12-TET goes there by patches that transpose it, which move the rates' key
    // with its pitch, the levels' scalings without a depth.
    let mut random = Random(0x7261_7465_7320);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let mut steps = Steps::drawn(&mut random, algorithm);
        steps.part.function.polyphony = Polyphony::Mono;
        for operator in &mut steps.part.patch.voice.operators {
            [operator.left_depth, operator.right_depth] = [value(0.0); 2];
            operator.rate_scaling = value(1.0 + 6.0 * random.unit());
        }
        let [from, to] = steps.keys;
        // The part whose note of a key sounds at another's pitch, without a glide.
        let transposed = |number: u8, sounds: u8| {
            let mut part = steps.part.clone();
            let keys = 12.0 * (steps.tuning.pitch(f64::from(sounds)) - Tuning::equal(440.0).pitch(f64::from(number)));
            // To a sixteenth of a key, of which every pitch here is a whole number.
            part.patch.voice.transpose = value(24.0 + (16.0 * keys).round() / 16.0);
            part.function.portamento_time = value(0.0);
            part
        };
        let mut parts = vec![transposed(to, from)];
        let mut others = vec![(0, on(from)), (Steps::START, on(to))];
        parts.extend(steps.heard.iter().map(|&(_, heard)| transposed(to, heard)));
        let instants = core::iter::once(Steps::START).chain(steps.heard.iter().map(|&(at, _)| at));
        others.extend(
            instants
                .enumerate()
                .map(|(index, at)| (at, Kind::Patch { part: 0, index })),
        );
        let label = format!("seed {seed}, algorithm {algorithm}");
        let seen = steps.assert_plays((0, &transposed(from, from)), &others, &parts, &label);
        told = [told[0] + seen[0], told[1] + seen[1]];
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn a_glissando_turned_off_and_on_goes_on_from_the_pitch_that_sounds() {
    // At every sample of a glissando and of the glide in its place, in tunings whose keys
    // lie at drawn pitches, the pitch just before the part's new patch is the one just
    // after it, whichever of the two it turns on.
    let mut random = Random(0x6F66_6620_6F6E);
    let glides = stepping(Polyphony::Poly, PortamentoMode::Retain, 60.0);
    let mut smooth = glides.clone();
    smooth.function.glissando = false;
    for seed in 0..4 * CASES {
        let tuning = drawn_tuning(&mut random, false);
        let mut keys = (0..128_u8).filter(|&key| tuning.sounds(f64::from(key)));
        let count = (0..128_u8).filter(|&key| tuning.sounds(f64::from(key))).count();
        let mut pick = || keys.nth(random.index((count / 2).max(1)));
        let (Some(from), Some(to)) = (pick(), pick()) else {
            continue;
        };
        let mut engine = prepared(&BARE, core::slice::from_ref(&glides));
        let mut patches = [CompiledPart::new(&smooth, engine.configuration())];
        let mut host = Host::tuned(vec![tuning]);
        let start = [
            (0, Kind::Tuning),
            (
                0,
                Kind::Portamento {
                    to: To::Channel(0),
                    on: true,
                },
            ),
            (0, on(from)),
            (100, on(to)),
        ];
        host.render(&mut engine, (&start, &[]), &mut patches, 101);
        let slot = 1;
        for turn in 0..6 {
            host.render(&mut engine, (&[], &[]), &mut patches, 30 + random.below(900));
            // The event is the next sample's, to which the voice as it is now goes on.
            let next = engine.sample();
            let context = engine.context_of(0, slot).expect("a part");
            let before = engine
                .voice(0, slot)
                .expect("a slot")
                .heard(Instant::at(next), &context)
                .expect("a note");
            let exchange = [(next, Kind::Patch { part: 0, index: 0 })];
            host.render(&mut engine, (&exchange, &[]), &mut patches, 1);
            let after = heard(&engine, slot);
            assert!(
                (after - before).abs() <= 1e-9 * before.abs().at_least(1.0),
                "seed {seed}, turn {turn}, {from} to {to}: {before} to {after}"
            );
        }
    }
}

#[test]
fn a_note_sounds_where_its_key_has_a_pitch() {
    let sounds = |part: &Part, number: u8| {
        let mut engine = prepared(&BARE, core::slice::from_ref(part));
        let mut host = Host::tuned(vec![alone(WHITES)]);
        let events = [(0, Kind::Tuning), (10, on(number))];
        host.render(&mut engine, (&events, &[]), &mut [], 200);
        // A note that no part takes ends where it starts (§13.3).
        assert_eq!(host.over.len(), usize::from(engine.sounding() == 0));
        assert!(host.over.iter().all(|&(at, note)| at == 10 && note.key == key(number)));
        engine.sounding() == 1
    };
    let mut part = Part::initial(true);
    for number in 0..128 {
        assert_eq!(sounds(&part, number), among(WHITES, f64::from(number)), "key {number}");
    }
    // The key is the one after transposition and the note shift; between two keys every
    // note sounds.
    part.patch.voice.transpose = value(25.0);
    for number in 48..72 {
        assert_eq!(
            sounds(&part, number),
            among(WHITES, f64::from(number) + 1.0),
            "key {number}"
        );
    }
    part.note_shift = NoteShift::new(1.0).expect("a shift");
    for number in 48..72 {
        assert_eq!(
            sounds(&part, number),
            among(WHITES, f64::from(number) + 2.0),
            "key {number}"
        );
    }
    part.patch.voice.transpose = value(24.5);
    for number in 48..72 {
        assert!(sounds(&part, number), "key {number}");
    }
}

#[test]
fn a_mono_part_holds_the_keys_that_have_a_pitch() {
    let part = stepping(Polyphony::Mono, PortamentoMode::Retain, 0.0);
    let mut engine = prepared(&BARE, core::slice::from_ref(&part));
    let mut host = Host::tuned(vec![alone(WHITES)]);
    // 61 is not held, so that 60 is alone, and 64 the second key, below which 62 is held in
    // silence; 65 ends with a tuning in which 62 has no pitch, which leaves with it.
    let events = [
        (0, Kind::Tuning),
        (0, on(61)),
        (10, on(60)),
        (20, on(63)),
        (30, on(64)),
        (40, on(62)),
        (100, off(61)),
    ];
    host.render(&mut engine, (&events, &[]), &mut [], 200);
    assert!((heard(&engine, 0) - 64.0).abs() < 1e-12);
    let over: Vec<(u64, u8)> = host.over.iter().map(|&(at, note)| (at, note.key.get())).collect();
    assert_eq!(over, [(0, 61), (20, 63)]);
    // Without 62, then without 64: 60 sounds, the last key left.
    host.tunings = vec![Tuning::scala(
        None,
        Some(&mapping("12 0 127 60 69 440.0 12 0 x x x 4 5 x 7 x 9 x 11")),
        440.0,
    )];
    let events = [(200, Kind::Tuning), (210, off(64))];
    host.render(&mut engine, (&events, &[]), &mut [], 100);
    assert!((heard(&engine, 0) - 60.0).abs() < 1e-12);
    let over: Vec<(u64, u8)> = host.over.iter().map(|&(at, note)| (at, note.key.get())).collect();
    // The voice keeps 64 until it plays 60.
    assert_eq!(over[2..], [(210, 62), (210, 64)]);
}

#[test]
fn a_note_goes_on_where_its_key_comes_to_have_no_pitch() {
    // A transposition of a key takes 62 to 63, between 62 and 64, whose pitches lie a whole
    // tone apart.
    let mut part = Part::initial(true);
    let mut engine = prepared(&BARE, core::slice::from_ref(&part));
    let mut host = Host::tuned(vec![alone(WHITES)]);
    part.patch.voice.transpose = value(25.0);
    let mut patches = [CompiledPart::new(&part, engine.configuration())];
    let events = [(0, Kind::Tuning), (0, on(62)), (100, Kind::Patch { part: 0, index: 0 })];
    host.render(&mut engine, (&events, &[]), &mut patches, 200);
    assert!((heard(&engine, 0) - 63.0).abs() < 1e-12);
    assert_eq!(host.over, []);
}

#[test]
fn a_reset_keeps_the_tuning() {
    let mut random = Random(0x7265_7365_7431);
    let part = sounding_part(&mut random, 6);
    let mut engine = prepared(&BARE, core::slice::from_ref(&part));
    let mut host = Host::tuned(vec![five_higher()]);
    let first = host.render(&mut engine, (&[(0, Kind::Tuning), (0, on(60))], &[]), &mut [], 3000);
    engine.reset();
    let again = Host::default().render(&mut engine, (&[(0, on(60))], &[]), &mut [], 3000);
    let bounds = Beside::anywhere(&[&part.patch.voice], engine.configuration(), 3000, 1);
    assert!(bounds.output().is_some());
    for (&first, &again) in first.iter().zip(&again) {
        bounds.assert_outputs([again, first], "the same note after a reset");
    }
}

#[test]
fn no_tuning_leaves_the_engine_s() {
    // A player that has none.
    struct Empty;
    impl Player for Empty {}
    let mut engine = prepared(&BARE, &[Part::initial(true)]);
    let mut other = engine.clone();
    let start = Event {
        offset: 0,
        kind: on(60),
    };
    let none = Event {
        offset: 5,
        kind: Kind::Tuning,
    };
    let [mut given, mut expected] = [[0.0; 400]; 2];
    engine.render_notes(&[start, none], &mut [], &mut [&mut given], &mut Empty);
    other.render_notes(&[start], &mut [], &mut [&mut expected], &mut Empty);
    let bounds = Beside::anywhere(&[&Part::initial(true).patch.voice], engine.configuration(), 400, 1);
    assert!(bounds.output().is_some());
    for (given, expected) in given.into_iter().zip(expected) {
        bounds.assert_outputs([given, expected], "an event without a tuning");
    }
}

/// Three samples below a count at which another tuning comes, and one at the start.
fn retunings(random: &mut Random, samples: u64) -> Vec<(u64, Kind)> {
    let mut events = vec![(0, Kind::Tuning)];
    events.extend((0..3).map(|_| (random.below(samples), Kind::Tuning)));
    events
}

#[test]
fn drawn_input_in_drawn_tunings_is_finite() {
    // Settings, parts and input drawn up to binary64's ends, whose tuning a drawn one takes
    // at the start and at three instants, half of them of numbers of any magnitude.
    const SAMPLES: u64 = 2500;
    for seed in 0..2 * CASES {
        let mut drawn = drawn_with(seed, SAMPLES, |settings| {
            for (name, value) in [
                ("tuning.source", Value::Choice(1)),
                ("tuning.modulation", Value::Choice(u8::from(seed % 4 < 2))),
                ("feedback.series_beta_max", Value::Number(0.0)),
            ] {
                assert!(settings.set(settings::number_of(name).expect("a setting"), value));
            }
        });
        let mut random = Random(seed ^ 0x7475_6E69_6E67);
        let mut events = retunings(&mut random, SAMPLES);
        events.append(&mut drawn.events);
        let tunings = (0..4).map(|_| drawn_tuning(&mut random, seed % 2 == 0));
        let mut host = Host::tuned(tunings.collect());
        let given = host.render(&mut drawn.engine, (&events, &[]), &mut drawn.patches, SAMPLES);
        for (n, given) in given.into_iter().enumerate() {
            assert!(given.is_finite(), "{}, sample {n}: {given}", drawn.label);
        }
    }
}

#[test]
fn drawn_voices_in_drawn_tunings_agree_steady_and_walked() {
    // Parts and input drawn on the instruments' scales, in tunings of up to some octaves a
    // period, some keys without a pitch, beside the same voices made to walk every sample.
    const SAMPLES: u64 = 4000;
    let mut told = 0;
    for seed in 0..CASES {
        let mut random = Random(seed ^ 0x7761_6C6B_6564);
        let mut settings = scales::settings(&mut random);
        let modulation = settings::number_of("tuning.modulation").expect("a setting");
        assert!(settings.set(modulation, Value::Choice(u8::from(seed % 4 < 3))));
        let mut parts: Vec<Part> = (0..3).map(|_| scales::part(&mut random)).collect();
        for part in &mut parts {
            part.function.glissando = random.one_in(2);
        }
        let mut engine = Engine::new(&settings, RATE, &parts[..1]).expect("an engine");
        let mut walked = engine.clone();
        walked.walk();
        let mut events = retunings(&mut random, SAMPLES);
        events.extend([(
            0,
            Kind::Portamento {
                to: To::Channel(0),
                on: true,
            },
        )]);
        events.extend(scales::events(&mut random, SAMPLES, 2));
        let tunings: Vec<Tuning> = (0..4).map(|_| audible_tuning(&mut random)).collect();
        let compiled = [1, 2].map(|part| CompiledPart::new(&parts[part], engine.configuration()));
        let mut inputs = [(); 2].map(|()| Input {
            host: Host::tuned(tunings.clone()),
            events: &events,
            parts: compiled.to_vec(),
            ..Input::default()
        });
        let voices = engine.configuration().voice_count;
        let played: Vec<&Part> = parts.iter().collect();
        let (compared, _) = assert_one_signal(
            [&mut engine, &mut walked],
            inputs.each_mut(),
            (0, SAMPLES),
            (&played, voices),
            &format!("seed {seed}, {settings:?}"),
        );
        told += u64::from(compared);
    }
    assert!(6 * told >= CASES, "{told}");
}

#[test]
fn a_bent_glide_s_rates_key_passes_the_keys_of_its_own_way() {
    // A bend that rests between two keys, over which the rates' key does not go with the note
    // (MATH §2.6): the two pass the keys of a glide through a scale of uneven steps at instants
    // of their own, and an envelope whose speed follows the one goes in steady stretches as in
    // a voice that walks every sample.
    const SAMPLES: u64 = 6000;
    let mut random = Random(0x6170_6172_7421);
    let mut told = 0;
    for seed in 0..CASES / 4 {
        let tuning = uneven_steps(&mut random);
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let mut part = sounding_part(&mut random, algorithm);
        let voice = &mut part.patch.voice;
        voice.pitch_envelope.levels = [value(50.0); 4];
        voice.lfo.pitch_depth = value(0.0);
        voice.lfo.amplitude_depth = value(0.0);
        for operator in &mut voice.operators {
            operator.envelope.rates = [(); 4].map(|()| value(20.0 + 30.0 * random.unit()));
            operator.rate_scaling = value(7.0);
        }
        part.function.pitch_bend_range = value(12.0);
        part.function.portamento_time = value(30.0 + 40.0 * random.unit());
        let mut engine = prepared(
            &[BARE[0], BARE[1], ("tuning.modulation", Value::Choice(1))],
            &[part.clone()],
        );
        let mut walked = engine.clone();
        walked.walk();
        let [from, to] = [(); 2].map(|()| 40 + u8::try_from(random.below(40)).expect("a key"));
        let bend = (0.2 + 0.6 * random.unit()) / 12.0;
        let events = [
            (0, Kind::Tuning),
            (
                0,
                Kind::Portamento {
                    to: To::Channel(0),
                    on: true,
                },
            ),
            (
                0,
                Kind::Bend {
                    to: To::Channel(0),
                    position: bend,
                },
            ),
            (0, on(from)),
            (100, on(to)),
        ];
        let mut inputs = [(); 2].map(|()| Input {
            host: Host::tuned(vec![tuning.clone()]),
            events: &events,
            ..Input::default()
        });
        let (compared, _) = assert_one_signal(
            [&mut engine, &mut walked],
            inputs.each_mut(),
            (0, SAMPLES),
            (&[&part], 2),
            &format!("seed {seed}, {from} to {to}, bent by {bend}"),
        );
        told += u64::from(compared);
    }
    assert!(16 * told >= CASES, "{told}");
}

#[test]
fn a_still_portamento_moves_nothing() {
    let tuning = alone(WHITES);
    for number in [59.0, 60.5, 61.0] {
        let place = Place::new(number, &tuning);
        assert!(near(Portamento::Still.octaves(Instant::at(3), place), 0.0, 0.0));
    }
}
