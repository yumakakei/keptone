// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Notes that have a pitch in the place of their keys' (docs/MATH.md §2.1), as MIDI 2.0
//! gives one: notes whose keys only name them beside notes of the keys that have those
//! pitches, in 12-TET and in a tuning of a scale's, in parts of every mode of the
//! portamento, whose range of keys and filter take them by the key nearest to the pitch, one
//! signal within the bounds of both renders' roundings ([`common::beside`]); a pitch that
//! comes while a note sounds beside the per-note pitch that goes as far; that such a note
//! sounds where its own key has no pitch; and the key at which a tuning has a pitch, against
//! the tuning's pitches.

mod common;

use common::beside::{Input, assert_one_signal};
use common::{Host, Random, near, sounding_part};
use keptone_engine::engine::{Engine, Key, Kind, Notes, To};
use keptone_engine::pitch::TwelveTet;
use keptone_engine::tuning::Tuning;
use keptone_engine::voice::Voice;
use keptone_math::MinMax;
use keptone_model::dx7ii::Index;
use keptone_model::function::{Polyphony, PortamentoMode};
use keptone_model::part::{KeyFilter, NoteShift, Part};
use keptone_model::scala::{Mapping, Scale, parse_kbm, parse_scl};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::Value as Parameter;

/// The host's rate.
const RATE: f64 = 48_000.0;

/// How many cases a test draws.
const CASES: u64 = if cfg!(debug_assertions) { 12 } else { 40 };

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A scale.
fn scale(pitches: &[&str]) -> Scale {
    let text = format!("a scale\n{}\n{}\n", pitches.len(), pitches.join("\n"));
    parse_scl(text.as_bytes()).expect("a scale")
}

/// A keyboard mapping.
fn mapping(text: &str) -> Mapping {
    parse_kbm(text.as_bytes()).expect("a mapping")
}

/// Seven unequal steps of an octave and a fifth or so, each on a key, from key 60 on, with
/// key 69 at 430 Hz: a pitch rises with its key.
fn seven_steps() -> Tuning {
    let scale = scale(&["9/8", "250.0", "3/2", "800.5", "1000.0", "2/1", "1900.0"]);
    let mapping = mapping("0\n0\n127\n60\n69\n430.0\n0\n");
    Tuning::scala(Some(&scale), Some(&mapping), 440.0)
}

/// An engine for some changes of its settings.
fn prepared(changes: &[(&str, Value)], parts: &[Part]) -> Engine {
    let mut settings = Settings::new();
    for &(name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    Engine::new(&settings, RATE, parts).expect("an engine")
}

/// A note's start on the first channel, with an identifier.
fn on(number: u8, id: u64) -> Kind {
    Kind::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 90.0,
        id: Some(id),
    }
}

/// The notes of an identifier.
const fn of(id: u64) -> Notes {
    Notes {
        id: Some(id),
        ..Notes::ALL
    }
}

/// A part whose notes glide in one of the modes of the portamento, or do not, by steps or
/// not, and that takes keys of a drawn range, all of them, the odd or the even.
fn drawn(random: &mut Random, mut part: Part) -> Part {
    let function = &mut part.function;
    function.polyphony = [Polyphony::Poly, Polyphony::Mono][random.index(2)];
    function.portamento_mode = [PortamentoMode::Retain, PortamentoMode::Follow][random.index(2)];
    function.portamento_time = value([0.0, 30.0, 45.5, 60.0][random.index(4)]);
    function.glissando = random.one_in(3);
    if random.one_in(2) {
        let bound = |random: &mut Random, from: u64| {
            Index::new(u8::try_from(from + random.below(8)).expect("a key")).expect("a key")
        };
        (part.lowest_key, part.highest_key) = (bound(random, 55), bound(random, 72));
        part.key_filter = [KeyFilter::All, KeyFilter::Odd, KeyFilter::Even][random.index(3)];
    }
    part.note_shift = NoteShift::new([-5.0, 0.0, 0.0, 7.0][random.index(4)]).expect("a shift");
    part
}

/// Input of notes on keys drawn from 57 to 81, each with an identifier of its own, five at
/// once at most, their releases and the pedals; and the key of each identifier.
fn notes(random: &mut Random, samples: u64) -> (Vec<(u64, Kind)>, Vec<u8>) {
    let foot = |on| Kind::Portamento { to: To::Channel(0), on };
    let (mut events, mut keys) = (vec![(0, foot(true))], Vec::new());
    let mut held: Vec<u64> = Vec::new();
    let mut at = 50;
    while at < samples {
        let kind = match random.below(10) {
            0..=5 if held.len() < 5 => {
                let id = u64::try_from(keys.len()).expect("a few notes");
                keys.push(u8::try_from(57 + random.below(25)).expect("a key"));
                held.push(id);
                on(keys[keys.len() - 1], id)
            }
            6..=8 if !held.is_empty() => Kind::NoteOff {
                notes: of(held.swap_remove(random.index(held.len()))),
            },
            8 => Kind::Sustain {
                to: To::Channel(0),
                on: random.one_in(2),
            },
            _ => foot(!random.one_in(4)),
        };
        events.push((at, kind));
        at += 200 + random.below(900);
    }
    (events, keys)
}

/// The settings that a case draws: what the scalings go by, how voices are stolen and what
/// takes a key's place, at a reach at which discontinuities are band-limited or none.
fn case(random: &mut Random) -> Vec<(&'static str, Value)> {
    let mut choice = |count: u64| Value::Choice(u8::try_from(random.below(count)).expect("a choice"));
    vec![
        ("scaling.key", choice(3)),
        ("scaling.rate_key", choice(2)),
        ("tuning.transpose_octave", choice(2)),
        ("tuning.modulation", choice(2)),
        ("feedback.series_beta_max", Value::Number(0.0)),
        ("output.discontinuity_reach", Value::Integer([0, 16][random.index(2)])),
        ("voice.count", Value::Integer([3, 16][random.index(2)])),
    ]
}

#[test]
fn a_note_s_key_only_names_it_where_it_has_a_pitch() {
    let mut random = Random(0x7069_7463_6865_7320);
    let mut told = [0; 2];
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let sounding = sounding_part(&mut random, algorithm);
        let part = drawn(&mut random, sounding);
        let settings = case(&mut random);
        let (events, keys) = notes(&mut random, 9000);
        let tuning = if seed % 2 == 0 {
            Tuning::equal([440.0, 415.0][random.index(2)])
        } else {
            seven_steps()
        };
        // The same notes under numbers that say nothing of their keys, each with the pitch of
        // its key.
        let named: Vec<(u64, Kind)> = events
            .iter()
            .map(|&(at, kind)| match kind {
                Kind::NoteOn { id: Some(id), .. } => (at, on(u8::try_from(id * 53 % 128).expect("a key"), id)),
                _ => (at, kind),
            })
            .collect();
        let pitches = (0..).zip(&keys).map(|(id, &key)| (id, tuning.pitch(f64::from(key))));
        let mut hosts = [(); 2].map(|()| Host::tuned(vec![tuning.clone()]));
        hosts[0].pitches = pitches.collect();
        let [mut first, mut second] = [named, events];
        for events in [&mut first, &mut second] {
            events.insert(0, (0, Kind::Tuning));
        }
        let mut engines = [(); 2].map(|()| prepared(&settings, core::slice::from_ref(&part)));
        let [one, other] = hosts;
        let mut inputs = [
            Input {
                host: one,
                events: &first,
                ..Input::default()
            },
            Input {
                host: other,
                events: &second,
                ..Input::default()
            },
        ];
        let label = format!("seed {seed}, {settings:?}");
        let played = (&[&part][..], 16);
        let (compared, peak) = assert_one_signal(engines.each_mut(), inputs.each_mut(), (0, 9000), played, &label);
        told = [told[0] + u64::from(compared), told[1] + u64::from(peak > 1e-3)];
    }
    assert!(4 * told[0] >= CASES && 10 * told[1] > 8 * CASES, "{told:?}");
}

#[test]
fn a_pitch_that_comes_while_a_note_sounds_moves_it_there() {
    // A note at its key's pitch and one at a pitch of its own, moved to others with so many
    // keys beside, and by keys alone; in 12-TET, and through the keys of a scale, whose
    // pitches rise with them, to the key at which it has the pitch.
    let mut random = Random(0x006D_6F76_6564_2074);
    let mut told = [0; 2];
    for seed in 0..2 * CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let mut part = sounding_part(&mut random, algorithm);
        part.function.polyphony = [Polyphony::Poly, Polyphony::Mono][random.index(2)];
        let mut settings = case(&mut random);
        let through = seed % 2 == 1;
        let equal = if through { seven_steps() } else { Tuning::equal(440.0) };
        settings.push(("tuning.modulation", Value::Choice(u8::from(through))));
        let pitched = seed % 3 != 0;
        let first = if pitched { 9 } else { 61 };
        let mut events = vec![(0, Kind::Tuning), (100, on(first, 1))];
        let mut others = vec![(0, Kind::Tuning), (100, on(61, 1))];
        for n in 1..6 {
            let at = 700 * n + random.below(600);
            let [there, beside] = [(24.0, 48.0), (4.0, -2.0)].map(|(span, from)| random.unit().mul_add(span, from));
            events.push((
                at,
                Kind::Pitch {
                    notes: of(1),
                    pitch: equal.pitch(there),
                    keys: beside,
                },
            ));
            others.push((
                at,
                Kind::PerNote {
                    notes: of(1),
                    keys: there - 61.0 + beside,
                },
            ));
        }
        let [mut host, beside] = [(); 2].map(|()| Host::tuned(vec![equal.clone()]));
        host.pitches.extend(pitched.then(|| (1, equal.pitch(61.0))));
        let mut engines = [(); 2].map(|()| prepared(&settings, core::slice::from_ref(&part)));
        let mut inputs = [
            Input {
                host,
                events: &events,
                ..Input::default()
            },
            Input {
                host: beside,
                events: &others,
                ..Input::default()
            },
        ];
        let label = format!("seed {seed}, {settings:?}");
        let played = (&[&part][..], 1);
        let (compared, _) = assert_one_signal(engines.each_mut(), inputs.each_mut(), (0, 5000), played, &label);
        told[usize::from(through)] += u64::from(compared);
    }
    assert!(told.iter().all(|told| 4 * told >= CASES), "{told:?}");
}

#[test]
fn notes_at_any_pitch_are_finite() {
    let mut random = Random(0x0061_6E79_2070_6974);
    for seed in 0..CASES {
        let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
        let sounding = sounding_part(&mut random, algorithm);
        let part = drawn(&mut random, sounding);
        let settings = case(&mut random);
        let (mut events, keys) = notes(&mut random, 3000);
        let mut host = Host::tuned(vec![if seed % 2 == 0 {
            Tuning::equal(440.0)
        } else {
            seven_steps()
        }]);
        events.insert(0, (0, Kind::Tuning));
        for id in (0..).take(keys.len()) {
            if random.one_in(2) {
                host.pitches.push((id, random.wild(16.0)));
            }
            let kind = Kind::Pitch {
                notes: of(id),
                pitch: random.wild(16.0),
                keys: random.wild(12.0),
            };
            events.push((random.below(3000), kind));
        }
        let mut engine = prepared(&settings, core::slice::from_ref(&part));
        let output = host.render(&mut engine, (&events, &[]), &mut [], 3000);
        assert!(
            output.iter().all(|sample| sample.is_finite()),
            "seed {seed}, {settings:?}"
        );
    }
}

/// The key that each slot of a part plays after one sample of notes that start at once, each
/// with an identifier from 0 on and some with a pitch in the place of their keys'.
fn taken(part: &Part, tuning: Option<Tuning>, notes: &[(u8, Option<f64>)]) -> Vec<Option<f64>> {
    let mut engine = prepared(
        &[("engine.oversampling", Value::Integer(1))],
        core::slice::from_ref(part),
    );
    let mut events: Vec<(u64, Kind)> = tuning.iter().map(|_| (0, Kind::Tuning)).collect();
    events.extend((0..).zip(notes).map(|(id, &(number, _))| (0, on(number, id))));
    let mut host = Host::tuned(tuning.into_iter().collect());
    host.pitches = (0..)
        .zip(notes)
        .filter_map(|(id, &(_, pitch))| Some((id, pitch?)))
        .collect();
    host.render(&mut engine, (&events, &[]), &mut [], 1);
    (0..notes.len())
        .map(|slot| engine.voice(0, slot).and_then(|voice| Some(voice.note()?.key)))
        .collect()
}

#[test]
fn a_part_takes_a_note_by_the_key_nearest_to_its_pitch() {
    let equal = Tuning::equal(440.0);
    let mut part = Part::initial(true);
    (part.lowest_key, part.highest_key) = (key_of(60), key_of(64));
    let cases = [
        (59.4, false),
        (59.6, true),
        (61.5, true),
        (64.4, true),
        (64.6, false),
        (-3.0, false),
        (140.0, false),
    ];
    for (at, takes) in cases {
        for number in [0, 62, 127] {
            let given = taken(&part, None, &[(number, Some(equal.pitch(at)))]);
            let expected = |key: Option<f64>| key.is_some_and(|key| near(key, at, 64.0));
            assert_eq!(expected(given[0]), takes, "{at} by {number}: {given:?}");
        }
    }
    // Beyond MIDI's keys a part of every key takes it as the last of them.
    let every = Part::initial(true);
    for at in [-3.0, 140.0] {
        let given = taken(&every, None, &[(60, Some(equal.pitch(at)))]);
        assert!(given[0].is_some_and(|key| near(key, at, 64.0)), "{at}: {given:?}");
    }
    // The odd keys and the even.
    for (filter, odd) in [(KeyFilter::Odd, true), (KeyFilter::Even, false)] {
        part.key_filter = filter;
        for (at, whole_is_odd) in [(60.6, true), (61.4, true), (61.6, false), (62.0, false)] {
            let given = taken(&part, None, &[(61, Some(equal.pitch(at)))]);
            assert_eq!(given[0].is_some(), whole_is_odd == odd, "{filter:?}, {at}");
        }
    }
}

/// A key of a part's range.
fn key_of(number: u8) -> Index<127> {
    Index::new(number).expect("a key")
}

#[test]
fn a_note_with_a_pitch_sounds_whatever_its_key_has() {
    // Every other key without a pitch: a note of one is silent, and sounds where it has a
    // pitch of its own, whichever key names it, and though the key that has it be one of
    // those.
    let tuning = || {
        let mapping = mapping("2\n0\n127\n60\n60\n261.6255653\n1\n0\nx\n");
        Tuning::scala(Some(&scale(&["100.0"])), Some(&mapping), 440.0)
    };
    let part = Part::initial(true);
    let [given, unmapped] = [62.0, 63.0].map(|key| tuning().pitch(key));
    assert!(tuning().sounds(62.0) && !tuning().sounds(63.0));
    let notes = [(62, None), (63, None), (63, Some(given)), (62, Some(unmapped))];
    let sounds = taken(&part, Some(tuning()), &notes);
    let keys: Vec<f64> = sounds.into_iter().flatten().collect();
    assert_eq!(keys.len(), 3, "{keys:?}");
    for (key, expected) in keys.into_iter().zip([62.0, 62.0, 63.0]) {
        assert!(near(key, expected, 64.0), "{key}, not {expected}");
    }
}

#[test]
fn a_mono_part_s_keys_lie_where_their_pitches_are_by_now() {
    // The numbers fall as the pitches rise, and the pitches of silent keys move: what sounds is
    // told by where each key lies as the next event comes.
    let equal = Tuning::equal(440.0);
    let mut part = Part::initial(true);
    part.function.polyphony = Polyphony::Mono;
    let at = |id, key: f64| Kind::Pitch {
        notes: of(id),
        pitch: equal.pitch(key),
        keys: 0.0,
    };
    let off = |id| Kind::NoteOff { notes: of(id) };
    let steps = [
        (on(100, 1), 60.0),
        (on(90, 2), 64.0),
        (on(80, 3), 67.0),
        // The second moves above the third while it is silent, and sounds as that is released.
        (at(2, 72.0), 67.0),
        (off(3), 72.0),
        // A key below it leaves it, the legato going up, and one above where it has come to
        // takes its place.
        (on(70, 4), 72.0),
        (at(2, 65.0), 72.0),
        (on(60, 5), 66.0),
        (at(1, 80.0), 66.0),
        (off(5), 80.0),
    ];
    let pitches = [(1, 60.0), (2, 64.0), (3, 67.0), (4, 70.0), (5, 66.0)];
    let mut host = Host::default();
    host.pitches = pitches.map(|(id, key)| (id, equal.pitch(key))).into();
    let mut engine = prepared(
        &[("engine.oversampling", Value::Integer(1))],
        core::slice::from_ref(&part),
    );
    let events: Vec<(u64, Kind)> = (0..)
        .step_by(100)
        .zip(steps)
        .map(|(at, (kind, _))| (at, kind))
        .collect();
    for (n, &(_, expected)) in steps.iter().enumerate() {
        host.render(&mut engine, (&events, &[]), &mut [], 100);
        let given = engine.voice(0, 0).and_then(Voice::note).expect("a note").key;
        assert!(near(given, expected, 64.0), "after event {n}: {given}, not {expected}");
    }
}

#[test]
fn a_tuning_has_a_pitch_at_the_key_that_it_gives() {
    let equal = TwelveTet::new(432.0);
    let twelve = Tuning::equal(432.0);
    let mut random = Random(0x6B65_7973_206F_6620);
    for _ in 0..2000 {
        let pitch = random.unit().mul_add(24.0, -4.0);
        assert!(near(twelve.key(pitch), equal.key(pitch), 0.0), "{pitch}");
    }
    let falling = mapping("3\n10\n100\n50\n60\n200.0\n2\n2\n0\n1\n");
    let tunings = [
        seven_steps(),
        // Keys that go down and up, among 12-TET's.
        Tuning::scala(Some(&scale(&["700.0", "300.0", "1100.0"])), Some(&falling), 440.0),
        Tuning::scala(Some(&scale(&["1/1"])), None, 440.0),
    ];
    let mut among = [0; 2];
    for tuning in &tunings {
        for _ in 0..4000 {
            let pitch = random.unit().mul_add(12.0, 2.0);
            let (key, start) = (tuning.key(pitch), TwelveTet::new(440.0).key(pitch));
            let there = tuning.pitch(key);
            // The pitches about it, of some 16 octaves at most, each within a few roundings.
            assert!(
                (there - pitch).abs() <= 64.0 * 16.0 * f64::EPSILON,
                "{pitch}: {there} at {key}"
            );
            // No whole key before it, from 12-TET's key on, lies on the other side.
            let above = tuning.pitch(start) < pitch;
            let between = (0..=130).map(|whole| f64::from(whole) - 1.0).filter(|&whole| {
                let (low, high) = (start.at_most(key), start.at_least(key));
                (low..high).contains(&whole)
            });
            for whole in between {
                let there = tuning.pitch(whole);
                let near = (there - pitch).abs() <= 64.0 * 16.0 * f64::EPSILON;
                assert!(near || (there < pitch) == above, "{pitch}: {key}, but {whole}");
            }
            assert!(
                near(key, start, 0.0) || (key > start) == above,
                "{pitch}: {key} from {start}"
            );
            among[usize::from(above)] += 1;
        }
    }
    assert!(among.iter().all(|&count| count > 1000), "{among:?}");
}
