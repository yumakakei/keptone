// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Notes from their start to their end (docs/MATH.md §13.2, §13.3): which notes an
//! event names by a channel, a key and an identifier; a note that is choked, whose voices
//! fade out, and those that come while they do; and the end of each note, reported once at the sample at which its last voice
//! has ended or plays another note and no mono part holds its key: in the ways that a note
//! can end; in renders of random input, against the notes that the engine's voices play
//! before and after each sample, and however the samples are split into blocks;
//! and in a mono part, against a model of the keys that it holds written apart.

mod common;

use common::roundings::{assert_renders, between_renders};
use common::{Random, by_sample};
use keptone_engine::engine::{Ended, Engine, Event, Key, Kind, Notes, Played, To};
use keptone_engine::time::Instant;
use keptone_engine::voice::Voice;
use keptone_model::function::Polyphony;
use keptone_model::part::{NoteLimit, Part};
use keptone_model::settings::{self, Value};
use keptone_model::voice::Value as Parameter;

/// The host's rate.
const RATE: f64 = 48_000.0;

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A part whose envelopes release at a rate.
fn part(release: f64) -> Part {
    let mut part = Part::initial(true);
    for operator in &mut part.patch.voice.operators {
        operator.envelope.rates[3] = value(release);
    }
    part
}

/// A part that plays mono.
fn mono() -> Part {
    let mut part = part(80.0);
    part.function.polyphony = Polyphony::Mono;
    part
}

/// An engine of point samples at the host's rate, for some changes of its settings.
fn prepared(changes: &[(&str, Value)], parts: &[Part]) -> Engine {
    let mut settings = by_sample();
    let plain = [];
    for &(name, value) in plain.iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    Engine::new(&settings, RATE, parts).expect("an engine")
}

/// A note's start.
fn on(channel: u8, number: u8, velocity: f64, id: Option<u64>) -> Kind {
    Kind::NoteOn {
        channel,
        key: key(number),
        velocity,
        id,
    }
}

/// A note's release on the first channel.
fn off(number: u8) -> Kind {
    Kind::NoteOff {
        notes: Notes::on(0, key(number)),
    }
}

/// Renders so many samples from the engine's next in blocks of the lengths that `block`
/// gives, the events at absolute samples; gives the left channel and the ends reported,
/// each with the absolute sample at which it came.
fn play(
    engine: &mut Engine,
    events: &[(u64, Kind)],
    samples: u64,
    mut block: impl FnMut() -> u64,
) -> (Vec<f64>, Vec<(u64, Ended)>) {
    let start = engine.sample();
    let (mut given, mut ends) = (Vec::new(), Vec::new());
    let mut done = 0;
    while done < samples {
        let length = block().clamp(1, samples - done);
        let first = start + done;
        let now: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (first..first + length).contains(at))
            .map(|&(at, kind)| Event::at(u32::try_from(at - first).expect("a short block"), kind))
            .collect();
        let count = usize::try_from(length).expect("a short block");
        let (mut left, mut right) = (vec![0.0; count], vec![0.0; count]);
        engine.render_notes(&now, &mut [], &mut [&mut left, &mut right], &mut |ended: Ended| {
            assert!(u64::from(ended.offset) < length, "{ended:?} in a block of {length}");
            ends.push((first + u64::from(ended.offset), ended));
        });
        given.extend(left);
        done += length;
    }
    (given, ends)
}

/// The sample at which an end at an instant is told, where no event comes before it: the last
/// of the quantum that holds the instant or ends there.
fn told(at: Instant) -> u64 {
    let after = at.sample() + u64::from(at.fraction() > 0.0);
    after.saturating_sub(1) / 16 * 16 + 15
}

/// The ends of notes as pairs of a sample and an identifier.
fn ids(ends: &[(u64, Ended)]) -> Vec<(u64, Option<u64>)> {
    ends.iter().map(|&(at, ended)| (at, ended.note.id)).collect()
}

/// A voice's state in the first part's slot.
fn voice(engine: &Engine, slot: usize) -> &Voice {
    engine.voice(0, slot).expect("a voice")
}

/// Whether a voice in the first part's slot plays a note.
fn plays(engine: &Engine, slot: usize) -> bool {
    voice(engine, slot).note().is_some() && voice(engine, slot).ending().is_none() && !engine.fading(0, slot)
}

#[test]
fn an_event_reaches_the_notes_that_have_all_that_it_names() {
    // Eight notes on two channels and two keys, each twice, with identifiers of their own,
    // and four without identifiers: every event that names a channel or none, a key or
    // none, an identifier or none, and a place or none, reaches those that have what it
    // names and no other.
    let layered: Vec<(u8, u8, Option<u64>)> = (0..8_u8)
        .map(|n| (n & 1, 60 + (n & 2), Some(u64::from(n >> 2) + 1)))
        .collect();
    let plain: Vec<(u8, u8, Option<u64>)> = (0..4_u8).map(|n| (n & 1, 60 + (n & 2), None)).collect();
    let mut reached = 0;
    for notes in [&layered, &plain] {
        let events: Vec<(u64, Kind)> = notes
            .iter()
            .map(|&(channel, key, id)| (0, on(channel, key, 100.0, id)))
            .collect();
        let mut part = part(60.0);
        part.omni = true;
        let mut engine = prepared(&[], &[part]);
        play(&mut engine, &events, 1, || 1);
        assert!((0..notes.len()).all(|slot| plays(&engine, slot) && voice(&engine, slot).held()));
        for channel in [None, Some(0), Some(1), Some(2)] {
            for number in [None, Some(60), Some(62), Some(64)] {
                let identifiers = [None, Some(1), Some(2), Some(3)];
                let naming = identifiers.map(|id| [None, Some(0), Some(3), Some(9)].map(|place| (id, place)));
                for (id, place) in naming.into_iter().flatten() {
                    let named = Notes {
                        channel,
                        key: number.map(key),
                        id,
                        place,
                        down: false,
                    };
                    let events = [
                        Kind::NoteOff { notes: named },
                        Kind::Choke { notes: named },
                        Kind::PerNote {
                            notes: named,
                            keys: 2.0,
                        },
                    ];
                    let after = events.map(|event| {
                        let mut engine = engine.clone();
                        play(&mut engine, &[(1, event)], 1, || 1);
                        engine
                    });
                    for (slot, &(of, at, with)) in notes.iter().enumerate() {
                        let has = channel.is_none_or(|channel| channel == of)
                            && number.is_none_or(|number| number == at)
                            && (id.is_none() || id == with)
                            && place.is_none_or(|place| usize::try_from(place) == Ok(slot));
                        reached += usize::from(has);
                        let label = format!("{named:?}, {of}, {at}, {with:?}");
                        assert_eq!(!voice(&after[0], slot).held(), has, "{label}");
                        assert_eq!(after[1].fading(0, slot), has, "{label}");
                        let per_note = voice(&after[2], slot).note().map(|note| note.per_note);
                        assert_eq!(per_note, Some(if has { 2.0 } else { 0.0 }), "{label}");
                    }
                }
            }
        }
    }
    // Each of the eight by eight filters of the sixty-four, and each of the four by four; and
    // the two that a place names by those that it has.
    assert_eq!(reached, 8 * 8 + 4 * 4 + 2 * 8 + 2 * 4);
}

#[test]
fn an_event_of_the_keys_that_are_down_passes_over_the_others() {
    // Three notes of one channel and key, which their identifiers tell apart: one that is
    // held, one whose key has come up under the pedal and one that is released.
    let to = To::Channel(0);
    let mut engine = prepared(&[], &[part(40.0)]);
    let released = |id| Kind::NoteOff {
        notes: Notes {
            id: Some(id),
            ..Notes::ALL
        },
    };
    let events = [
        (0, on(0, 60, 100.0, Some(1))),
        (0, on(0, 60, 100.0, Some(2))),
        (0, on(0, 60, 100.0, Some(3))),
        (10, released(3)),
        (20, Kind::Sustain { to, on: true }),
        (30, released(2)),
    ];
    play(&mut engine, &events, 40, || 7);
    assert!((0..3).all(|slot| plays(&engine, slot)));
    assert!([0, 1].iter().all(|&slot| voice(&engine, slot).held()) && !voice(&engine, 2).held());
    for (down, reached) in [(false, [true; 3]), (true, [true, false, false])] {
        let notes = Notes {
            channel: Some(0),
            down,
            ..Notes::ALL
        };
        let mut pitched = engine.clone();
        play(&mut pitched, &[(40, Kind::PerNote { notes, keys: 2.0 })], 1, || 1);
        let mut choked = engine.clone();
        play(&mut choked, &[(40, Kind::Choke { notes })], 1, || 1);
        for (slot, reached) in reached.into_iter().enumerate() {
            let per_note = voice(&pitched, slot).note().map(|note| note.per_note);
            assert_eq!(per_note, Some(if reached { 2.0 } else { 0.0 }), "{down}, {slot}");
            assert_eq!(choked.fading(0, slot), reached, "{down}, {slot}");
        }
    }
}

#[test]
fn a_choked_note_fades_out_and_ends() {
    // Its voice's output, whatever its key does, comes to nothing over `param.level_glide_s`,
    // 100 samples here, from the choke on; the pool counts it no longer from there, and its end
    // is told in the quantum in which that is over. `tests/signal.rs` has the fade's exact output.
    let glide = 100.0 / RATE;
    let pedal = Kind::Sustain {
        to: To::Channel(0),
        on: true,
    };
    let ways = [
        ("held", vec![]),
        ("released", vec![(300, off(60))]),
        ("held by the pedal", vec![(250, pedal), (300, off(60))]),
    ];
    let polyphonies = [Polyphony::Poly, Polyphony::Mono];
    for ((way, before), polyphony) in ways
        .iter()
        .flat_map(|way| polyphonies.map(|polyphony| (way, polyphony)))
    {
        let label = format!("{way}, {polyphony:?}");
        let mut events = vec![(0, on(0, 60, 100.0, Some(5)))];
        events.extend(before);
        let mut part = part(40.0);
        part.function.polyphony = polyphony;
        let mut engine = prepared(&[("param.level_glide_s", Value::Number(glide))], &[part]);
        let mut plain = engine.clone();
        let (expected, ends) = play(&mut plain, &events, 800, || 64);
        assert_eq!(ends, [], "{label}");
        play(&mut engine, &events, 500, || 64);
        assert_eq!(engine.sounding(), 1, "{label}");
        let choke = Kind::Choke {
            notes: Notes {
                id: Some(5),
                ..Notes::ALL
            },
        };
        let (given, ends) = play(&mut engine, &[(500, choke)], 300, || 64);
        assert_eq!(engine.sounding(), 0, "{label}");
        let latency = usize::try_from(engine.latency()).expect("a short latency");
        // What the kernel takes before the fade, and what it takes from it on.
        let before = given.iter().zip(&expected[500..]).take(latency / 2 - 20);
        assert!(
            before.clone().all(|(given, plain)| (given - plain).abs() <= 1e-9),
            "{label}"
        );
        let after = given.iter().zip(&expected[500..]).skip(latency);
        assert!(
            after.clone().any(|(given, plain)| (given - plain).abs() > 0.01),
            "{label}"
        );
        let (rest, _) = play(&mut engine, &[], 2000, || 64);
        assert!(rest[2 * latency..].iter().all(|given| *given == 0.0), "{label}");
        assert_eq!(ids(&ends), [(told(Instant::at(600)), Some(5))], "{label}");
        assert!(voice(&engine, 0).ending().is_some(), "{label}");
    }
}

#[test]
fn a_note_that_comes_while_voices_fade_out_sounds() {
    // A host that goes back to the start of a loop stops every note and starts others at the same sample. As many
    // notes as there may be, and as many more: each sounds from there on beside those that fade out, as they do by
    // themselves; and so do those of the next round, once these are over.
    let choke = Kind::Choke { notes: Notes::ALL };
    for (count, polyphony) in [
        (1, Polyphony::Poly),
        (3, Polyphony::Poly),
        (1, Polyphony::Mono),
        (3, Polyphony::Mono),
    ] {
        let mut part = part(75.0);
        part.function.polyphony = polyphony;
        let changes = [("voice.count", Value::Integer(count))];
        let keys = if polyphony == Polyphony::Mono { 1 } else { count };
        let chord = |at: u64, lowest: u8| {
            let keys = 0..u8::try_from(keys).expect("a few");
            keys.map(move |key| (at, on(0, lowest + 5 * key, 100.0, None)))
        };
        let rounds: [Vec<(u64, Kind)>; 3] = [(0, 48), (2000, 50), (4000, 53)].map(|(at, lowest)| {
            let end = (at + 2000, choke);
            chord(at, lowest).chain([end]).collect()
        });
        let label = format!("{count}, {polyphony:?}");
        let mut engine = prepared(&changes, std::slice::from_ref(&part));
        let bound = between_renders(std::slice::from_ref(&part), engine.configuration(), 7000);
        let (given, ends) = play(&mut engine.clone(), &rounds.concat(), 7000, || 100);
        assert_eq!(ends.len(), 3 * usize::try_from(keys).expect("a few"), "{label}");
        let mut sum = vec![0.0; given.len()];
        for round in &rounds {
            let (alone, _) = play(&mut engine.clone(), round, 7000, || 100);
            assert!(alone.iter().any(|value| value.abs() > 0.1), "{label}");
            for (sum, value) in sum.iter_mut().zip(alone) {
                *sum += value;
            }
        }
        // Three renders of up to three voices beside one.
        let voices = f64::from(u32::try_from(keys).expect("a few"));
        assert_renders(&given, &sum, 3.0 * voices * bound, &label);
        // They sound as those fade out, and end as they are choked in turn.
        play(&mut engine, &rounds.concat(), 2001, || 100);
        let slots = 2 * usize::try_from(count).expect("a few");
        let (mut sounding, mut fading) = (0, 0);
        for slot in 0..slots {
            sounding += u64::from(plays(&engine, slot));
            fading += u64::from(engine.fading(0, slot));
        }
        assert_eq!((sounding, fading), (keys, keys), "{label}");
    }
}

#[test]
fn slots_behind_the_first_take_no_place_in_their_order() {
    // Three notes, choked, and one at the same sample, which goes behind the slots of these. The next one, once
    // they are free, goes to the first of them as if that had not been.
    let choke = Kind::Choke { notes: Notes::ALL };
    let mut engine = prepared(&[("voice.count", Value::Integer(3))], &[part(75.0)]);
    let mut events: Vec<(u64, Kind)> = [60, 62, 64].map(|key| (0, on(0, key, 100.0, None))).to_vec();
    events.extend([(1000, choke), (1000, on(0, 65, 100.0, None))]);
    play(&mut engine, &events, 1001, || 100);
    assert!((0..3).all(|slot| engine.fading(0, slot)) && plays(&engine, 3));
    play(&mut engine, &[(2000, on(0, 67, 100.0, None))], 1000, || 100);
    assert!(plays(&engine, 0) && plays(&engine, 3) && !plays(&engine, 1));
    // Where one must be taken, the DX7's round goes on from the last of the three given, those behind them last.
    let up = [(2001, off(65)), (2001, off(67))];
    play(&mut engine, &up, 1, || 1);
    let more = [69, 71].map(|key| (2002, on(0, key, 100.0, None)));
    play(&mut engine, &more, 1, || 1);
    let keys: Vec<Option<f64>> = (0..4)
        .map(|slot| voice(&engine, slot).note().map(|note| note.key))
        .collect();
    assert_eq!(keys, [Some(71.0), Some(69.0), Some(64.0), Some(65.0)]);
}

#[test]
fn a_mono_part_s_choked_key_leaves_its_voice_to_the_next() {
    let choke = |number| Kind::Choke {
        notes: Notes::on(0, key(number)),
    };
    let keyed = |engine: &Engine| voice(engine, 0).note().map(|note| note.key);
    // Of two keys held the one that sounds is choked: the other sounds by a legato, and
    // the voice goes on.
    let events = [(0, on(0, 60, 100.0, Some(1))), (100, on(0, 67, 100.0, Some(2)))];
    let mut engine = prepared(&[], &[mono()]);
    play(&mut engine, &events, 200, || 64);
    assert_eq!(keyed(&engine), Some(67.0));
    let mut other = engine.clone();
    let (_, ends) = play(&mut engine, &[(200, choke(67))], 10, || 10);
    assert_eq!((keyed(&engine), engine.fading(0, 0)), (Some(60.0), false));
    assert!(voice(&engine, 0).held());
    assert_eq!(ids(&ends), [(200, Some(2))]);
    // The key that does not sound is choked: it leaves, and the voice stays as it is.
    let (_, ends) = play(&mut other, &[(200, choke(60))], 10, || 10);
    assert_eq!((keyed(&other), other.fading(0, 0)), (Some(67.0), false));
    assert_eq!(ids(&ends), [(200, Some(1))]);
    // The last key is choked, held or released before: the voice fades out, and the next
    // key takes it up once it has.
    for released in [false, true] {
        let mut engine = other.clone();
        if released {
            play(&mut engine, &[(210, off(67))], 10, || 10);
            assert!(!voice(&engine, 0).held());
        } else {
            play(&mut engine, &[], 10, || 10);
        }
        let (_, ends) = play(&mut engine, &[(220, choke(67))], 10, || 10);
        assert!(engine.fading(0, 0) && ends.is_empty(), "{released}");
        let (_, ends) = play(&mut engine, &[], 2000, || 64);
        assert!(!engine.fading(0, 0) && ends.len() == 1, "{released}: {ends:?}");
        play(&mut engine, &[(2230, on(0, 50, 100.0, None))], 10, || 10);
        assert_eq!(keyed(&engine), Some(50.0));
    }
    // A choke that names another note leaves the released voice alone.
    let mut engine = other;
    play(&mut engine, &[(210, off(67)), (211, choke(60))], 10, || 10);
    assert!(!engine.fading(0, 0));
}

#[test]
fn a_mono_part_s_sounding_key_pressed_again_plays_on_as_its_new_note() {
    // Three keys with the legato's direction down and up, the last of which sounds, then that
    // key pressed again, without an identifier: the voice goes on at the same pitch, as the
    // new note, and the one before has ended.
    let choke = |id| Kind::Choke {
        notes: Notes {
            id: Some(id),
            ..Notes::ALL
        },
    };
    for keys in [[67, 64, 60], [60, 64, 67]] {
        let mut engine = prepared(&[], &[mono()]);
        let events = [
            (0, on(0, keys[0], 100.0, Some(0))),
            (100, on(0, keys[1], 100.0, Some(1))),
            (200, on(0, keys[2], 100.0, Some(2))),
        ];
        play(&mut engine, &events, 300, || 64);
        let before = voice(&engine, 0).note().map(|note| note.key);
        assert_eq!(before, Some(f64::from(keys[2])));
        let (_, ends) = play(&mut engine, &[(300, on(0, keys[2], 100.0, None))], 10, || 10);
        assert_eq!(ids(&ends), [(300, Some(2))], "{keys:?}");
        assert_eq!(voice(&engine, 0).note().map(|note| note.key), before);
        // A choke of the note that has ended reaches nothing, and one of the new note leaves
        // the voice to the next key.
        let (_, ends) = play(&mut engine, &[(310, choke(2))], 10, || 10);
        assert!(ends.is_empty() && !engine.fading(0, 0), "{keys:?}");
        let named = Kind::Choke {
            notes: Notes::on(0, key(keys[2])),
        };
        let (_, ends) = play(&mut engine, &[(320, named)], 10, || 10);
        assert_eq!(ids(&ends), [(320, None)], "{keys:?}");
        assert!(!engine.fading(0, 0) && voice(&engine, 0).held());
        assert_eq!(voice(&engine, 0).note().map(|note| note.key), Some(f64::from(keys[1])));
    }
}

#[test]
fn a_key_layered_on_a_mono_part_s_sounding_one_sounds_by_the_direction_alone() {
    // The key that sounds, pressed again with another identifier, is held beside it: it sounds
    // where the direction is up, being at the sounding one, and not where it is down. What
    // moves a note by its identifier tells which the voice plays.
    for (keys, plays) in [([67, 64, 60], 2), ([60, 64, 67], 3)] {
        let mut engine = prepared(&[], &[mono()]);
        let events = [
            (0, on(0, keys[0], 100.0, Some(0))),
            (100, on(0, keys[1], 100.0, Some(1))),
            (200, on(0, keys[2], 100.0, Some(2))),
            (300, on(0, keys[2], 100.0, Some(3))),
        ];
        let (_, ends) = play(&mut engine, &events, 310, || 64);
        assert!(ends.is_empty(), "{keys:?}");
        for (at, id, own) in [(310, 5 - plays, 0.0), (320, plays, 0.5)] {
            let moved = Kind::PerNote {
                notes: Notes {
                    id: Some(id),
                    ..Notes::ALL
                },
                keys: 0.5,
            };
            play(&mut engine, &[(at, moved)], 10, || 10);
            let note = voice(&engine, 0).note().expect("a note");
            assert_eq!(note.per_note.to_bits(), f64::to_bits(own), "{keys:?}, {id}");
        }
    }
}

#[test]
fn a_choke_reaches_the_voices_that_a_part_had_before_it_played_mono() {
    // Two voices of a poly part release as it turns mono; the choke of the second leaves
    // the first, and the key that the part then holds and sounds, as they are.
    let mut engine = prepared(&[], &[part(30.0)]);
    let events = [(0, on(0, 60, 100.0, Some(1))), (0, on(0, 64, 100.0, Some(2)))];
    play(&mut engine, &events, 100, || 64);
    let mut patches = [keptone_engine::compile::CompiledPart::new(
        &mono(),
        engine.configuration(),
    )];
    let (mut left, mut right) = ([0.0], [0.0]);
    let change = [
        Event::at(0, Kind::Patch { part: 0, index: 0 }),
        Event::at(0, on(0, 72, 100.0, Some(3))),
        Event::at(
            0,
            Kind::Choke {
                notes: Notes::on(0, key(64)),
            },
        ),
    ];
    engine.render(&change, &mut patches, &mut [&mut left, &mut right]);
    assert!(engine.fading(0, 1) && !engine.fading(0, 0) && voice(&engine, 0).held());
    // The key that sounds is known still: its release releases its voice.
    let mut let_go = engine.clone();
    play(&mut let_go, &[(101, off(72))], 1, || 1);
    assert!(!voice(&let_go, 0).held());
    // And the legato goes on from it: a lower key beside it sounds, whose direction is
    // down, then a third key below that one, and none above it.
    let events = [
        (101, on(0, 70, 100.0, None)),
        (102, on(0, 71, 100.0, None)),
        (103, on(0, 69, 100.0, None)),
    ];
    play(&mut engine, &events[..2], 2, || 1);
    assert_eq!(voice(&engine, 0).note().map(|note| note.key), Some(70.0));
    play(&mut engine, &events[2..], 1, || 1);
    assert_eq!(voice(&engine, 0).note().map(|note| note.key), Some(69.0));
}

#[test]
fn a_note_s_end_is_reported_where_its_last_voice_has_ended() {
    // The sample at which the end of a slot's voice is told.
    let ended = |engine: &Engine, part: usize, slot: usize| {
        told(engine.voice(part, slot).and_then(Voice::ending).expect("an end"))
    };
    // One part: where its voice ends after its release.
    let events = [(0, on(0, 60, 100.0, Some(9))), (1000, off(60))];
    let mut engine = prepared(&[], &[part(70.0)]);
    let (_, ends) = play(&mut engine, &events, 96_000, || 100);
    assert_eq!(ids(&ends), [(ended(&engine, 0, 0), Some(9))]);
    let (at, end) = ends[0];
    assert_eq!(
        (end.note.channel, end.note.key, u64::from(end.offset)),
        (0, key(60), at % 100)
    );
    // Two parts that both take it: where the slower has ended, once.
    let mut engine = prepared(&[], &[part(70.0), part(55.0)]);
    let (_, ends) = play(&mut engine, &events, 240_000, || 100);
    let voices = [ended(&engine, 0, 0), ended(&engine, 1, 0)];
    assert!(voices[1] > voices[0] + 1000, "{voices:?}");
    assert_eq!(ids(&ends), [(voices[1], Some(9))]);
    // A note that no part takes, by its channel or its part's limit under a policy that
    // finds no voice: at its start.
    let mut limited = part(70.0);
    limited.omni = false;
    limited.note_limit = NoteLimit::new(1);
    let events = [
        (10, on(5, 60, 100.0, Some(1))),
        (20, on(0, 60, 100.0, Some(2))),
        (30, on(0, 62, 100.0, Some(3))),
    ];
    let mut engine = prepared(&[], &[limited]);
    let (_, ends) = play(&mut engine, &events, 100, || 7);
    assert_eq!(ids(&ends), [(10, Some(1)), (30, Some(3))]);
    // A note whose voice another takes in its part: where the other starts.
    let mut engine = prepared(
        &[("voice.count", Value::Integer(1)), ("voice.steal", Value::Choice(1))],
        &[part(70.0)],
    );
    let (_, ends) = play(&mut engine, &events[1..], 100, || 7);
    assert_eq!(ids(&ends), [(30, Some(2))]);
    // A key pressed again: under same-voice where the second starts, and under new-voice
    // once the first's voice, released there, has ended.
    let events = [(0, on(0, 60, 100.0, None)), (500, on(0, 60, 100.0, None))];
    let mut engine = prepared(&[("voice.retrigger", Value::Choice(0))], &[part(70.0)]);
    let (_, ends) = play(&mut engine, &events, 96_000, || 100);
    assert_eq!(ids(&ends), [(500, None)]);
    let mut engine = prepared(&[], &[part(70.0)]);
    let (_, ends) = play(&mut engine, &events, 96_000, || 100);
    assert_eq!(ids(&ends), [(ended(&engine, 0, 0), None)]);
    // A voice that another part takes: once it has faded out.
    let parts = [part(70.0), {
        let mut second = part(70.0);
        second.channel = keptone_model::dx7ii::Index::new(1).expect("a channel");
        second
    }];
    let changes = [
        ("voice.count", Value::Integer(1)),
        ("voice.steal", Value::Choice(1)),
        ("param.level_glide_s", Value::Number(100.0 / RATE)),
    ];
    let mut engine = prepared(&changes, &parts);
    let events = [(0, on(0, 60, 100.0, Some(1))), (500, on(1, 60, 100.0, Some(2)))];
    let (_, ends) = play(&mut engine, &events, 1000, || 100);
    assert_eq!(ids(&ends), [(told(Instant::at(600)), Some(1))]);
    // A reset lets go of every note without a word.
    engine.reset();
    let (_, ends) = play(&mut engine, &[], 1000, || 100);
    assert_eq!(ids(&ends), []);
}

#[test]
fn a_mono_part_s_notes_end_as_their_keys_and_its_voice_leave_them() {
    let events = [
        (0, on(0, 60, 100.0, Some(1))),
        (100, on(0, 67, 100.0, Some(2))),
        // Below the one that sounds, while the legato goes up: held in silence.
        (200, on(0, 64, 100.0, Some(3))),
        // Released while it does not sound: over at once.
        (300, off(60)),
        // The one that sounds released: over as the next takes its voice.
        (400, off(67)),
        // Pressed again without an identifier: over as the new one takes its voice.
        (500, on(0, 64, 100.0, None)),
        // The last released: over once its voice has ended.
        (600, off(64)),
    ];
    let mut engine = prepared(&[], &[mono()]);
    let (_, ends) = play(&mut engine, &events, 96_000, || 100);
    let last = told(voice(&engine, 0).ending().expect("an end"));
    assert_eq!(
        ids(&ends),
        [(300, Some(1)), (400, Some(2)), (500, Some(3)), (last, None)]
    );
    // A part that turns poly forgets the keys that it holds: those that do not sound are
    // over there, and the one that does once its voice, released, has ended.
    let mut engine = prepared(&[], &[mono()]);
    play(&mut engine, &events[..3], 300, || 100);
    let mut patches = [keptone_engine::compile::CompiledPart::new(
        &part(80.0),
        engine.configuration(),
    )];
    let change = [Event::at(0, Kind::Patch { part: 0, index: 0 })];
    let (mut left, mut right) = ([0.0], [0.0]);
    let mut ends = Vec::new();
    engine.render_notes(
        &change,
        &mut patches,
        &mut [&mut left, &mut right],
        &mut |ended: Ended| {
            ends.push(ended.note.id);
        },
    );
    assert_eq!(ends, [Some(3), Some(1)]);
    let (_, ends) = play(&mut engine, &[], 96_000, || 100);
    assert_eq!(
        ends.iter().map(|(_, ended)| ended.note.id).collect::<Vec<_>>(),
        [Some(2)]
    );
}

/// The velocities of the notes that an engine's voices play, by which the drawn notes are
/// told apart, those that fade out among them.
fn playing(engine: &Engine, parts: usize, slots: usize) -> Vec<u64> {
    let mut found: Vec<u64> = (0..parts)
        .flat_map(|part| (0..slots).filter_map(move |slot| engine.voice(part, slot)))
        .filter(|voice| voice.ending().is_none())
        .filter_map(|voice| voice.note().map(|note| note.velocity.to_bits()))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[test]
fn every_note_of_random_input_ends_once_where_its_voices_leave_it() {
    let mut random = Random(0x6E6F_7465_7321);
    let mut total = 0;
    let seeds = if cfg!(debug_assertions) { 8 } else { 60 };
    for seed in 0..seeds {
        let policies = [
            (
                "voice.steal",
                Value::Choice(u8::try_from(random.index(4)).expect("a choice")),
            ),
            (
                "voice.retrigger",
                Value::Choice(u8::try_from(random.index(2)).expect("a choice")),
            ),
            ("voice.count", Value::Integer(1 + random.below(5))),
            ("param.level_glide_s", Value::Number([0.0, 0.001][random.index(2)])),
        ];
        // Two parts on one channel, or on two, the second of which takes a half of the keys.
        let mut parts = [part(75.0), part(60.0)];
        parts[1].channel =
            keptone_model::dx7ii::Index::new(u8::try_from(random.below(2)).expect("a channel")).expect("a channel");
        parts[1].lowest_key = keptone_model::dx7ii::Index::new(63).expect("a key");
        let mut engine = prepared(&policies, &parts);
        let samples = 6000;
        let mut events = Vec::new();
        let mut notes = Vec::new();
        let mut at = 0;
        while at < samples {
            let number = 60 + u8::try_from(random.below(6)).expect("a key");
            let channel = u8::try_from(random.below(3)).expect("a channel");
            let id = (random.below(3) == 0).then(|| random.below(3));
            let named = Notes {
                channel: (random.below(3) > 0).then_some(channel),
                key: (random.below(3) > 0).then(|| key(number)),
                id,
                ..Notes::ALL
            };
            events.push((
                at,
                match random.below(10) {
                    0..=5 => {
                        // Each note's own velocity, by which its voices are known.
                        let velocity = 100.0 + f64::from(u32::try_from(notes.len()).expect("few")) / 1024.0;
                        notes.push((at, velocity.to_bits(), channel, number, id));
                        on(channel, number, velocity, id)
                    }
                    6 | 7 => Kind::NoteOff { notes: named },
                    8 => Kind::Choke { notes: named },
                    _ => Kind::Sustain {
                        to: To::Channel(channel),
                        on: random.below(2) == 0,
                    },
                },
            ));
            at += random.below(150);
        }
        let slots = 2 * engine.configuration().voice_count;
        let mut whole = engine.clone();
        let (mut before, mut ends) = (Vec::new(), Vec::new());
        for n in 0..samples {
            let now: Vec<(u64, Kind)> = events.iter().filter(|(at, _)| *at == n).copied().collect();
            let (_, given) = play(&mut engine, &now, 1, || 1);
            let after = playing(&engine, 2, slots);
            // Those that a voice played, or that started now, and that none plays any more,
            // each once, by their places among the notes given.
            let expected: Vec<Played> = (0_u64..)
                .zip(&notes)
                .filter(|(_, (at, velocity, ..))| (*at == n || before.contains(velocity)) && !after.contains(velocity))
                .map(|(place, &(_, _, channel, number, id))| Played {
                    channel,
                    key: key(number),
                    id,
                    place,
                })
                .collect();
            let mut reported: Vec<Played> = given.iter().map(|(_, end)| end.note).collect();
            reported.sort_unstable_by_key(|note| note.place);
            assert_eq!(reported, expected, "seed {seed}, sample {n}, {policies:?}");
            total += expected.len();
            before = after;
            ends.extend(given.into_iter().map(|(at, end)| (at, end.note)));
        }
        // The same ends in other blocks, each at its sample or, where its level crosses
        // the end level within a rounding of a sample's instant, at the one beside it.
        let mut lengths = Random(seed);
        let (_, given) = play(&mut whole, &events, samples, || 1 + lengths.below(200));
        let mut given: Vec<(u64, Played)> = given.into_iter().map(|(at, end)| (at, end.note)).collect();
        given.sort_unstable_by_key(|(_, note)| note.place);
        ends.sort_unstable_by_key(|(_, note)| note.place);
        assert_eq!(given.len(), ends.len(), "seed {seed}, in blocks");
        for (given, end) in given.iter().zip(&ends) {
            assert!(
                given.1 == end.1 && given.0.abs_diff(end.0) <= 1,
                "seed {seed}, in blocks: {given:?}, not {end:?}"
            );
        }
    }
    assert!(total > 40 * usize::try_from(seeds).expect("few"), "{total}");
}

/// A note of the drawn input for a mono part: its channel, its key and its identifier.
type Named = (u8, u8, Option<u64>);

/// Whether an event names a note.
fn names(notes: &Notes, (channel, number, id): Named) -> bool {
    notes.channel.is_none_or(|of| of == channel)
        && notes.key.is_none_or(|of| of == key(number))
        && (notes.id.is_none() || notes.id == id)
}

/// A mono part as MATH §7.3 and §13.3 have it, its notes by their indices: the keys that
/// it holds, in the order of their pressing; the legato's direction, up or down; the key
/// that sounds; the note that its voice plays until it ends; and the choked ones whose voices
/// fade out, each with the sample at which it has.
#[derive(Default)]
struct Model {
    held: Vec<usize>,
    up: Option<bool>,
    sounds: Option<usize>,
    plays: Option<usize>,
    fades: Vec<(usize, u64)>,
}

impl Model {
    /// A held key begins to sound.
    fn sound(&mut self, note: usize) {
        (self.sounds, self.plays) = (Some(note), Some(note));
    }

    /// A note's key is pressed.
    fn press(&mut self, note: usize, notes: &[Named]) {
        let (channel, number, id) = notes[note];
        self.held.retain(|&other| {
            let (of, at, with) = notes[other];
            (of, at) != (channel, number) || (id.is_some() && with.is_some() && id != with)
        });
        // The key that sounds, pressed again, goes on as the note that pressed it.
        let again = self.sounds.is_some_and(|sounding| !self.held.contains(&sounding));
        self.held.push(note);
        let sounds = match (self.held.len(), self.sounds) {
            (1, _) => {
                self.up = None;
                true
            }
            (2, _) => {
                self.up = Some(number >= notes[self.held[0]].1);
                true
            }
            (_, None) => true,
            _ if again => true,
            (_, Some(sounding)) => match self.up {
                Some(true) => number >= notes[sounding].1,
                Some(false) => number < notes[sounding].1,
                None => true,
            },
        };
        if sounds {
            self.sound(note);
        }
    }

    /// Notes are released, or choked, which fades the voice out to a sample.
    fn let_go(&mut self, named: &Notes, choked: Option<u64>, notes: &[Named]) {
        let before = self.held.len();
        self.held.retain(|&note| !names(named, notes[note]));
        let gone = self.held.len() < before;
        if self.held.is_empty() {
            match choked {
                Some(until) => {
                    if let Some(note) = self.plays.take_if(|&mut note| names(named, notes[note])) {
                        self.sounds = None;
                        self.fades.push((note, until));
                    }
                }
                None => {
                    if gone {
                        self.sounds = None;
                    }
                }
            }
        } else if gone {
            // The highest of the keys, the last pressed of equal ones, or the lowest, the
            // first pressed of equal ones.
            let key = |&note: &usize| notes[note].1;
            let next = match self.up {
                Some(true) => self.held.iter().copied().max_by_key(key),
                Some(false) => self.held.iter().copied().min_by_key(key),
                None => self.held.last().copied(),
            };
            if self.sounds != next
                && let Some(next) = next
            {
                self.sound(next);
            }
        }
    }

    /// Whether a note has not ended.
    fn has(&self, note: usize) -> bool {
        self.held.contains(&note) || self.plays == Some(note) || self.fades.iter().any(|&(other, _)| other == note)
    }
}

#[test]
fn every_note_of_a_mono_part_ends_once_as_the_model_has_it() {
    let mut random = Random(0x6D6F_6E6F_2121);
    let seeds = if cfg!(debug_assertions) { 10 } else { 100 };
    let (mut total, mut layered, mut beside) = (0, 0, 0);
    for seed in 0..seeds {
        // A voice fades out over so many samples, and over none ends at the next.
        let glide = [0_u32, 48][random.index(2)];
        let changes = [
            ("param.level_glide_s", Value::Number(f64::from(glide) / RATE)),
            ("voice.count", Value::Integer(4)),
        ];
        let mut part = mono();
        part.omni = true;
        let mut engine = prepared(&changes, &[part]);
        let samples = 5000;
        let (mut model, mut notes): (Model, Vec<Named>) = (Model::default(), Vec::new());
        let mut next = 0;
        for n in 0..samples {
            let started = notes.len();
            let alive: Vec<usize> = (0..started).filter(|&note| model.has(note)).collect();
            // An event has every voice come to it, and one whose fade is over then end.
            if n == next {
                model.fades.retain(|&(_, until)| until > n);
            }
            let mut now = Vec::new();
            // One event, or two at one sample.
            while n == next {
                next += random.below(120);
                let number = 60 + u8::try_from(random.below(5)).expect("a key");
                let channel = u8::try_from(random.below(2)).expect("a channel");
                let id = (random.below(2) == 0).then(|| random.below(3));
                let named = Notes {
                    channel: (random.below(4) > 0).then_some(channel),
                    key: (random.below(4) > 0).then(|| key(number)),
                    id: id.filter(|_| random.below(2) == 0),
                    ..Notes::ALL
                };
                now.push((
                    n,
                    match random.below(9) {
                        0..=3 => {
                            layered += usize::from(model.held.iter().any(|&note| {
                                (notes[note].0, notes[note].1) == (channel, number) && notes[note].2 != id
                            }));
                            notes.push((channel, number, id));
                            model.press(notes.len() - 1, &notes);
                            on(channel, number, 100.0, id)
                        }
                        4..=6 => {
                            model.let_go(&named, None, &notes);
                            Kind::NoteOff { notes: named }
                        }
                        _ => {
                            model.let_go(&named, Some(n + u64::from(glide.max(1))), &notes);
                            Kind::Choke { notes: named }
                        }
                    },
                ));
            }
            let (_, ends) = play(&mut engine, &now, 1, || 1);
            model.fades.retain(|&(_, until)| told(Instant::at(until)) > n);
            // One voice at the most plays a note, beside those that fade out.
            let slots = 0..2 * engine.configuration().voice_count;
            let own: Vec<usize> = slots.clone().filter(|&slot| plays(&engine, slot)).collect();
            assert!(own.len() < 2);
            if own.is_empty() {
                model.plays = None;
            }
            let label = format!("seed {seed}, sample {n}, a fade of {glide} samples");
            let sounding = own.first().and_then(|&slot| voice(&engine, slot).note());
            let expected = model.plays.map(|note| f64::from(notes[note].1));
            assert_eq!(sounding.map(|note| note.key), expected, "{label}");
            let fading = slots.filter(|&slot| engine.fading(0, slot)).count();
            assert_eq!(fading, model.fades.len(), "{label}");
            beside += usize::from(fading > 0 && !own.is_empty());
            let expected: Vec<Played> = alive
                .into_iter()
                .chain(started..notes.len())
                .filter(|&note| !model.has(note))
                .map(|note| Played {
                    channel: notes[note].0,
                    key: key(notes[note].1),
                    id: notes[note].2,
                    place: u64::try_from(note).expect("a count"),
                })
                .collect();
            let mut reported: Vec<Played> = ends.iter().map(|(_, end)| end.note).collect();
            reported.sort_unstable_by_key(|note| note.place);
            assert_eq!(reported, expected, "{label}");
            total += reported.len();
        }
    }
    assert!(
        total > 20 * seeds && layered > seeds && beside > 2 * seeds,
        "{total}, {layered}, {beside}"
    );
}
