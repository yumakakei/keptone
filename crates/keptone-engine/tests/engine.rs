// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The engine (docs/MATH.md §0.3, §13, §14): the slots that notes take under each
//! `voice.steal`, `voice.retrigger` and note limit, the sustain pedal, a
//! voice that another part takes, which fades out (§13.2), and a voice that
//! ends at a sample, free for the notes there (§13.3); the notes that
//! parts take by their channels, keys, key filters and note shifts (§13.5);
//! the controllers, the bend, the per-note pitch, the master tune and the
//! LFO's restart as the voices take them (§2.4, §6.5, §7.1); the portamento's
//! glides and the mono parts (§7.3); the output, the parts added in their
//! order under each `output.channels` (§14); events beyond their block; the
//! refusals; and renders of random input however their samples are split into
//! blocks (§0.3). Two renders of one signal are held to the bound of their
//! roundings' distance (`common::roundings`), which a note at another sample or of
//! another patch exceeds by far; how near the signal they lie is asked in
//! `tests/signal.rs`.

mod common;

use common::{Host, compiled_with, on_circle};
use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::{Configuration, Refusal};
use keptone_engine::control::{self, Limited, Source};
use keptone_engine::eg::envelope::Stage;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, To};
use keptone_engine::level;
use keptone_engine::lfo::{Clock, Lfo};
use keptone_engine::portamento::{self, Glide, Glissando, Unit};
use keptone_engine::positions::Pace;
use keptone_engine::random::{self, Streams};
use keptone_engine::time::Instant;
use keptone_engine::tuning::Place;
use keptone_engine::voice::{Voice, Working};
use keptone_math::{MinMax, sin2pi};
use keptone_model::dx7ii::Index;
use keptone_model::function::{Polyphony, PortamentoMode};
use keptone_model::graph::{Edge, Graph, Kind as EdgeKind};
use keptone_model::part::{KeyFilter, NoteLimit, NoteShift, Part};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Mode, Value as Parameter, Wave};

use common::beside::Beside;
use common::roundings::{KEYS, OCTAVES, STEPS, assert_renders, between_renders, differ};

/// The engine's rate of these tests.
const RATE: f64 = 48_000.0;

/// What an engine at that rate says of its LFOs at the defaults.
const CLOCK: Clock = Clock {
    sample_rate: RATE,
    steps: 1 << 20,
};

/// Settings at their defaults but for some changes.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    for &(name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// An engine prepared in settings changed so, with parts given.
fn prepared(changes: &[(&str, Value)], parts: &[Part]) -> Engine {
    Engine::new(&settings(changes), RATE, parts).expect("an engine")
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A note's start on a channel.
fn on(channel: u8, number: u8, velocity: f64) -> Kind {
    Kind::NoteOn {
        channel,
        key: key(number),
        velocity,
        id: None,
    }
}

/// A note's release on a channel.
fn off(channel: u8, number: u8) -> Kind {
    Kind::NoteOff {
        notes: Notes::on(channel, key(number)),
    }
}

/// A count of samples below 2³² as a usize.
fn index(samples: u64) -> usize {
    usize::try_from(samples).expect("a short test")
}

/// Renders so many samples from the engine's next, the events at absolute
/// samples in their order, in blocks whose lengths `block` gives, every block
/// with the compiled parts given, and gives both channels, each starting at
/// `initial`.
fn render_with(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    samples: u64,
    initial: f64,
    mut block: impl FnMut() -> u64,
) -> [Vec<f64>; 2] {
    let start = engine.sample();
    let mut channels = [vec![initial; index(samples)], vec![initial; index(samples)]];
    let mut done = 0;
    while done < samples {
        let length = block().clamp(1, samples - done);
        let first = start + done;
        let within: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (first..first + length).contains(at))
            .map(|&(at, kind)| Event::at(u32::try_from(at - first).expect("a short block"), kind))
            .collect();
        let range = index(done)..index(done + length);
        let [left, right] = &mut channels;
        engine.render(&within, patches, &mut [&mut left[range.clone()], &mut right[range]]);
        done += length;
    }
    channels
}

/// Renders so many samples in one block.
fn render(engine: &mut Engine, events: &[(u64, Kind)], samples: u64) -> [Vec<f64>; 2] {
    render_with(engine, (events, &mut []), samples, 0.0, || samples)
}

/// Renders so many samples in one block with compiled parts.
fn patched(engine: &mut Engine, events: &[(u64, Kind)], patches: &mut [CompiledPart], samples: u64) -> [Vec<f64>; 2] {
    render_with(engine, (events, patches), samples, 0.0, || samples)
}

/// The first output into which nothing goes that comes before a sample, twice the latency after
/// it: the kernel takes as much on either side of the instant that an output is of.
fn whole(engine: &Engine, sample: u64) -> usize {
    index(sample + 2 * engine.latency())
}

/// The key of the note that the voice in a part's slot plays or played last,
/// none before its first.
fn keyed(engine: &Engine, part: usize, slot: usize) -> Option<f64> {
    engine.voice(part, slot).and_then(Voice::note).map(|note| note.key)
}

/// Whether the voice in a part's slot sounds: it has played a note that has
/// not ended.
fn sounds(engine: &Engine, part: usize, slot: usize) -> bool {
    engine
        .voice(part, slot)
        .is_some_and(|voice| voice.note().is_some() && voice.ending().is_none())
}

#[test]
fn notes_take_the_slots_that_the_dx7_gives() {
    // Four voices: free slots after the one given last while the pool has one
    // to spare; then the first voice whose key is up after the one given
    // last, sounding or not; and none where every key is held.
    let mut engine = prepared(&[("voice.count", Value::Integer(4))], &[]);
    let events = [
        (0, on(0, 60, 100.0)),
        (10, on(0, 62, 100.0)),
        (20, on(0, 64, 100.0)),
        (30, off(0, 62)),
        (40, on(0, 65, 100.0)),
        (50, on(0, 67, 100.0)),
        (60, on(0, 69, 100.0)),
    ];
    render(&mut engine, &events, 41);
    let slots = |engine: &Engine| (0..4).map(|slot| keyed(engine, 0, slot)).collect::<Vec<_>>();
    assert_eq!(slots(&engine), [Some(60.0), Some(62.0), Some(64.0), Some(65.0)]);
    assert_eq!(engine.sounding(), 4);
    render(&mut engine, &events, 20);
    // 67 took slot 1, whose key was up; 69 found every key held.
    assert_eq!(slots(&engine), [Some(60.0), Some(67.0), Some(64.0), Some(65.0)]);
    assert_eq!(engine.sounding(), 4);
    // Released and ended, the voices free their slots, and a note takes the
    // first free one after the one given last.
    let releases: Vec<(u64, Kind)> = [60, 67, 64, 65]
        .into_iter()
        .map(|number| (engine.sample(), off(0, number)))
        .collect();
    render(&mut engine, &releases, 20_000);
    assert_eq!(engine.sounding(), 0);
    let next = engine.sample();
    render(&mut engine, &[(next, on(0, 71, 100.0))], 1);
    assert_eq!(keyed(&engine, 0, 2), Some(71.0));
    assert_eq!(engine.sounding(), 1);
}

/// A part of algorithm 5, whose carriers OP1, OP3 and OP5 sound at output
/// levels 99, 70 and 40, OP1 alone taking the velocity, at its full
/// sensitivity, and every operator falling slowly after its key-off: the
/// loudest carrier of a soft note is OP3, and the quietest carrier of every
/// note OP5.
fn sensitive() -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(5).expect("an algorithm");
    for operator in &mut voice.operators {
        operator.envelope.rates[3] = value(20.0);
    }
    voice.operators[0].velocity_sensitivity = value(7.0);
    voice.operators[2].output_level = value(70.0);
    voice.operators[4].output_level = value(40.0);
    part
}

#[test]
fn the_stealing_policies_pick_their_voices() {
    // Four voices: A held, B released after D, C held and quietest, D released
    // first; the slot given last is D's. A fifth note takes B's slot under dx7,
    // the first key up after D's; A's under oldest; C's under quietest; and
    // D's under released-first.
    let events = [
        (0, on(0, 60, 127.0)),
        (100, on(0, 62, 127.0)),
        (200, on(0, 64, 20.0)),
        (300, on(0, 65, 127.0)),
        (400, off(0, 65)),
        (500, off(0, 62)),
        (600, on(0, 67, 127.0)),
    ];
    for (choice, slot) in [(0, 1), (1, 0), (2, 2), (3, 3)] {
        let mut engine = prepared(
            &[
                ("voice.count", Value::Integer(4)),
                ("voice.steal", Value::Choice(choice)),
            ],
            &[sensitive()],
        );
        render(&mut engine, &events, 601);
        assert_eq!(keyed(&engine, 0, slot), Some(67.0), "policy {choice}");
        assert_eq!(engine.sounding(), 4);
    }
    // Under released-first, where every key is held, the oldest.
    let held = [(0, on(0, 60, 127.0)), (100, on(0, 62, 127.0)), (200, on(0, 64, 127.0))];
    let mut engine = prepared(
        &[("voice.count", Value::Integer(3)), ("voice.steal", Value::Choice(3))],
        &[],
    );
    render(&mut engine, &[held[0], held[1], held[2], (300, on(0, 67, 100.0))], 301);
    assert_eq!(keyed(&engine, 0, 0), Some(67.0));
    // Under released-first, a key pressed again releases its voice once: A
    // released first, by its key pressed again, then B, then A's new voice;
    // the next note takes A's first voice.
    let mut engine = prepared(
        &[("voice.count", Value::Integer(3)), ("voice.steal", Value::Choice(3))],
        &[sensitive()],
    );
    let events = [
        (0, on(0, 60, 127.0)),
        (100, on(0, 62, 127.0)),
        (200, on(0, 60, 127.0)),
        (300, off(0, 62)),
        (400, off(0, 60)),
        (500, on(0, 67, 127.0)),
    ];
    render(&mut engine, &events, 501);
    assert_eq!(keyed(&engine, 0, 0), Some(67.0));
    assert_eq!(keyed(&engine, 0, 1), Some(62.0));
    // A key pressed again whose voice is already released leaves its release
    // where it was: A released first, B after it, A pressed again; the next
    // note takes A's first voice.
    let mut engine = prepared(
        &[("voice.count", Value::Integer(3)), ("voice.steal", Value::Choice(3))],
        &[sensitive()],
    );
    let events = [
        (0, on(0, 60, 127.0)),
        (50, off(0, 60)),
        (100, on(0, 62, 127.0)),
        (150, off(0, 62)),
        (200, on(0, 60, 127.0)),
        (300, on(0, 67, 127.0)),
    ];
    render(&mut engine, &events, 301);
    assert_eq!(keyed(&engine, 0, 0), Some(67.0));
    assert_eq!(keyed(&engine, 0, 1), Some(62.0));
}

#[test]
fn oldest_takes_the_note_that_started_first_wherever_it_lies() {
    // Under oldest, with B's slot freed and taken again by D, the slot given
    // last: the next note takes A's, the oldest, though C's comes first after
    // the one given last.
    let mut engine = prepared(
        &[("voice.count", Value::Integer(3)), ("voice.steal", Value::Choice(1))],
        &[],
    );
    let events = [
        (0, on(0, 60, 100.0)),
        (10, on(0, 62, 100.0)),
        (20, on(0, 64, 100.0)),
        (30, off(0, 62)),
        (20_000, on(0, 65, 100.0)),
        (20_010, on(0, 67, 100.0)),
    ];
    render(&mut engine, &events, 20_001);
    assert_eq!(keyed(&engine, 0, 1), Some(65.0));
    render(&mut engine, &events, 10);
    assert_eq!(keyed(&engine, 0, 0), Some(67.0));
    assert_eq!(keyed(&engine, 0, 2), Some(64.0));
}

#[test]
fn notes_are_known_by_their_identifiers_where_the_host_gives_them() {
    // Two notes of one key, with identifiers 7 and 8, are two notes: under
    // same-voice and new-voice alike each takes a voice of its own and neither
    // releases the other. The per-note pitch of 8 reaches its voice alone, the
    // note-off of 7 releases its own voice alone, and a note-off without an
    // identifier releases every note of the key.
    let note = |id, offset: u64| {
        (
            offset,
            Kind::NoteOn {
                channel: 0,
                key: key(60),
                velocity: 100.0,
                id: Some(id),
            },
        )
    };
    let mut engine = prepared(&[("voice.retrigger", Value::Choice(0))], &[]);
    render(&mut engine, &[note(7, 0), note(8, 10)], 11);
    assert!(sounds(&engine, 0, 0) && sounds(&engine, 0, 1));
    let mut engine = prepared(&[], &[]);
    let pitch = Kind::PerNote {
        notes: Notes {
            id: Some(8),
            ..Notes::on(0, key(60))
        },
        keys: 1.5,
    };
    let release = |id| Kind::NoteOff {
        notes: Notes {
            id,
            ..Notes::on(0, key(60))
        },
    };
    let held = |engine: &Engine, slot| engine.voice(0, slot).is_some_and(Voice::held);
    render(&mut engine, &[note(7, 0), note(8, 10), (20, pitch)], 21);
    let per_note = |engine: &Engine, slot| engine.voice(0, slot).and_then(Voice::note).map(|note| note.per_note);
    assert_eq!((per_note(&engine, 0), per_note(&engine, 1)), (Some(0.0), Some(1.5)));
    assert!(held(&engine, 0) && held(&engine, 1));
    let mut both = engine.clone();
    render(&mut engine, &[(21, release(Some(7)))], 1);
    assert!(!held(&engine, 0) && held(&engine, 1));
    render(&mut both, &[(21, release(None))], 1);
    assert!(!held(&both, 0) && !held(&both, 1));
    // A note-off of an identifier releases the note of that identifier alone.
    let mut engine = prepared(&[], &[]);
    let other = |id, offset: u64, number| {
        (
            offset,
            Kind::NoteOn {
                channel: 0,
                key: key(number),
                velocity: 100.0,
                id: Some(id),
            },
        )
    };
    let named = Kind::NoteOff {
        notes: Notes {
            id: Some(3),
            ..Notes::ALL
        },
    };
    render(&mut engine, &[other(3, 0, 62), other(4, 1, 64), (2, named)], 3);
    assert!(!held(&engine, 0) && held(&engine, 1));
}

#[test]
fn a_key_pressed_again_restarts_its_voice_or_takes_another() {
    let events = [(0, on(0, 60, 100.0)), (100, on(0, 60, 80.0)), (200, off(0, 60))];
    // same-voice: the voice restarted in its slot.
    let mut engine = prepared(&[("voice.retrigger", Value::Choice(0))], &[]);
    render(&mut engine, &events, 150);
    let voice = engine.voice(0, 0).expect("a voice");
    assert_eq!(voice.note().map(|note| note.velocity), Some(80.0));
    assert!(voice.held() && !sounds(&engine, 0, 1));
    assert_eq!(engine.sounding(), 1);
    // new-voice: the voice released and a new one taken; the note-off then
    // releases the new one.
    let mut engine = prepared(&[], &[]);
    render(&mut engine, &events, 150);
    let (first, second) = (
        engine.voice(0, 0).expect("a voice"),
        engine.voice(0, 1).expect("a voice"),
    );
    assert!(!first.held() && first.stage(0) == Some(Stage::Segment(3)));
    assert!(second.held() && second.note().map(|note| note.velocity) == Some(80.0));
    assert_eq!(engine.sounding(), 2);
    render(&mut engine, &events, 100);
    assert!(!engine.voice(0, 1).expect("a voice").held());
}

#[test]
fn a_note_limit_caps_a_part_s_voices() {
    // A limit of 2 among 16 voices: the third note takes the part's own voice
    // that dx7 picks, the first key up after the one given last.
    let mut part = sensitive();
    part.note_limit = NoteLimit::new(2);
    let mut engine = prepared(&[], &[part]);
    let events = [
        (0, on(0, 60, 100.0)),
        (10, on(0, 62, 100.0)),
        (20, off(0, 60)),
        (30, on(0, 64, 100.0)),
        (40, on(0, 65, 100.0)),
    ];
    render(&mut engine, &events, 41);
    assert_eq!(keyed(&engine, 0, 0), Some(64.0));
    assert_eq!(keyed(&engine, 0, 1), Some(62.0));
    assert!(!sounds(&engine, 0, 2));
    assert_eq!(engine.sounding(), 2);
}

#[test]
fn the_sustain_pedal_holds_the_notes_that_it_catches() {
    let sustain = |on| Kind::Sustain { to: To::Channel(0), on };
    let mut part = sensitive();
    part.omni = false;
    let mut engine = prepared(&[("voice.count", Value::Integer(2))], &[part]);
    let elsewhere = Kind::Sustain {
        to: To::Channel(1),
        on: false,
    };
    render(
        &mut engine,
        &[
            (0, sustain(true)),
            (10, on(0, 60, 100.0)),
            (100, off(0, 60)),
            (200, elsewhere),
        ],
        400,
    );
    let voice = engine.voice(0, 0).expect("a voice");
    assert!(voice.held() && voice.stage(0) != Some(Stage::Segment(3)));
    render(&mut engine, &[(400, sustain(false))], 1);
    let voice = engine.voice(0, 0).expect("a voice");
    assert!(!voice.held() && voice.stage(0) == Some(Stage::Segment(3)));
    // A voice that the pedal alone holds counts as one whose key is up.
    let mut engine = prepared(&[("voice.count", Value::Integer(1))], &[]);
    let events = [
        (0, sustain(true)),
        (10, on(0, 60, 100.0)),
        (100, off(0, 60)),
        (200, on(0, 62, 100.0)),
    ];
    render(&mut engine, &events, 201);
    assert_eq!(keyed(&engine, 0, 0), Some(62.0));
    assert!(engine.voice(0, 0).expect("a voice").held());
    // The note that took it is its own: the pedal's release leaves it held.
    render(&mut engine, &[(201, sustain(false))], 1);
    assert!(engine.voice(0, 0).expect("a voice").held());
}

/// Two parts, the first on channel 0 and the second on channel 1, the first's
/// operators falling slowly after their key-off.
fn two_parts() -> [Part; 2] {
    let mut first = sensitive();
    first.omni = false;
    let mut second = Part::initial(true);
    second.omni = false;
    second.channel = Index::new(1).expect("a channel");
    [first, second]
}

#[test]
fn a_voice_that_another_part_takes_fades_out() {
    // One voice: the first part's note sounds released when the second
    // part's note takes its voice, which fades out over 96 samples while the
    // second's starts in a slot of its own; the output is the sum of both without a
    // fade up to there, and the second's alone from the fade's end on. `tests/signal.rs` has a
    // fade's exact output.
    let changes = [("voice.count", Value::Integer(1)), ("output.gain", Value::Number(1.0))];
    let first = [(0, on(0, 60, 100.0)), (50, off(0, 60))];
    let second = |channel| (100, on(channel, 64, 100.0));
    let samples = 1200;
    let mut both = prepared(&changes, &two_parts());
    let [mixed, _] = render(&mut both, &[first[0], first[1], second(1)], 101);
    assert!(both.fading(0, 0) && sounds(&both, 1, 0) && both.sounding() == 1);
    let [rest, _] = render(&mut both, &[], samples - 101);
    let mut alone = prepared(&changes, &two_parts());
    let [first_alone, _] = render(&mut alone, &[first[0], first[1], second(2)], samples);
    let mut alone = prepared(&changes, &two_parts());
    let [second_alone, _] = render(&mut alone, &[second(1)], samples);
    let mixed: Vec<f64> = mixed.into_iter().chain(rest).collect();
    // Two voices at once.
    let bound = between_renders(&two_parts(), both.configuration(), samples);
    let sum: Vec<f64> = first_alone.iter().zip(&second_alone).map(|(a, b)| a + b).collect();
    assert_renders(&mixed[..100], &sum[..100], bound, "before the fade");
    let over = whole(&both, 196);
    assert!(differ(&mixed[100..over], &sum[100..over], 0.01));
    assert!(differ(&mixed[100..over], &second_alone[100..over], 0.01));
    assert_renders(&mixed[over..], &second_alone[over..], bound, "after the fade");
    assert!(!both.fading(0, 0) && !sounds(&both, 0, 0) && both.sounding() == 1);
    // Under oldest, of the first part's two voices the older fades; with no glide it ends at the
    // note's instant, as far as the next event finds it.
    let changes = [
        ("voice.count", Value::Integer(2)),
        ("voice.steal", Value::Choice(1)),
        ("param.level_glide_s", Value::Number(0.0)),
    ];
    let events = [(0, on(0, 60, 100.0)), (10, on(0, 62, 100.0)), (20, on(1, 64, 100.0))];
    let mut both = prepared(&changes, &two_parts());
    render(&mut both, &events, 21);
    assert!(both.fading(0, 0) && sounds(&both, 0, 1) && sounds(&both, 1, 0));
    assert_eq!(both.sounding(), 2);
    let [mixed, _] = render(&mut both, &[], samples);
    let [younger, _] = render(&mut prepared(&changes, &two_parts()), &events[1..2], 21 + samples);
    let [taker, _] = render(&mut prepared(&changes, &two_parts()), &events[2..], 21 + samples);
    let bound = between_renders(&two_parts(), both.configuration(), samples);
    let sum: Vec<f64> = younger.iter().zip(&taker).map(|(a, b)| a + b).collect();
    let over = whole(&both, 20);
    assert!(younger[over..].iter().any(|value| value.abs() > 1e-6));
    assert_renders(&mixed[over - 21..], &sum[over..], bound, "without a glide");
    assert!(!sounds(&both, 0, 0) && sounds(&both, 0, 1) && sounds(&both, 1, 0));
    assert!(!both.fading(0, 0) && both.sounding() == 2);
    // A fading voice is no longer its note's: the note's release, which comes
    // during the fade, leaves it as it was, as in a render without it.
    let changes = [
        ("voice.count", Value::Integer(1)),
        ("voice.steal", Value::Choice(1)),
        ("output.gain", Value::Number(1.0)),
    ];
    let mut both = prepared(&changes, &two_parts());
    let events = [(0, on(0, 60, 100.0)), (100, on(1, 64, 100.0)), (150, off(0, 60))];
    let [released, _] = render(&mut both, &events, samples);
    let [held, _] = render(&mut prepared(&changes, &two_parts()), &events[..2], samples);
    let bound = between_renders(&two_parts(), both.configuration(), samples);
    assert_renders(&released, &held, bound, "a release during the fade");
}

#[test]
fn a_voice_that_ends_at_a_sample_is_free_for_the_notes_there() {
    // One voice: a note released, whose operators fall at once while its
    // pitch envelope falls back from three octaves up for seconds. Rendered
    // alone, its voice ends at some sample; a second note there finds the
    // voice ended and free, a new one, as a note on an engine of its own at
    // that sample (MATH §13.2, §13.3), its pitch envelope from L4: not the
    // first note's voice taken while it sounds, whose pitch envelope would go
    // on from three octaves up.
    let mut part = Part::initial(true);
    let envelope = &mut part.patch.voice.pitch_envelope;
    envelope.rates = [value(99.0), value(99.0), value(99.0), value(20.0)];
    envelope.levels = [value(99.0), value(99.0), value(99.0), value(50.0)];
    let changes = [("voice.count", Value::Integer(1))];
    let first = [(0, on(0, 60, 100.0)), (100, off(0, 60))];
    let mut alone = prepared(&changes, std::slice::from_ref(&part));
    render(&mut alone, &first, 101);
    let mut end = 100;
    while sounds(&alone, 0, 0) {
        render(&mut alone, &[], 1);
        end += 1;
        assert!(end < 10_000, "the first note never ends");
    }
    let second = (end, on(0, 64, 100.0));
    let mut both = prepared(&changes, std::slice::from_ref(&part));
    render(&mut both, &[first[0], first[1], second], end + 1);
    let mut new = prepared(&changes, std::slice::from_ref(&part));
    render(&mut new, &[second], end + 1);
    for n in end..end + 50 {
        let at = Instant::at(n);
        let probe = |engine: &Engine| {
            let context = engine.context(0).expect("a part");
            engine.voice(0, 0).and_then(|voice| voice.probe(0, at, &context))
        };
        let (taken, fresh) = (probe(&both).expect("a probe"), probe(&new).expect("a probe"));
        assert!((taken.pitch - fresh.pitch).abs() <= OCTAVES, "sample {n}");
        let apart = taken.level.zip(fresh.level).map(|(a, b)| (a - b).abs());
        assert!(apart.is_none_or(|apart| apart <= STEPS), "sample {n}");
        assert_eq!(taken.level.is_some(), fresh.level.is_some(), "sample {n}");
        render(&mut both, &[], 1);
        render(&mut new, &[], 1);
    }
}

#[test]
fn parts_take_the_notes_of_their_channels_and_keys() {
    // The first part on channel 0 below key 60; the second on channel 1 from
    // key 60 up, its odd keys alone, shifted by an octave; a third, omni, off.
    let [mut first, mut second] = two_parts();
    first.highest_key = Index::new(59).expect("a key");
    second.lowest_key = Index::new(60).expect("a key");
    second.key_filter = KeyFilter::Odd;
    second.note_shift = NoteShift::new(12.0).expect("a shift");
    let third = Part::initial(false);
    let mut engine = prepared(&[("part.count", Value::Integer(3))], &[first, second, third]);
    let events = [
        (0, on(0, 50, 100.0)),
        (1, on(0, 70, 100.0)),
        (2, on(1, 61, 100.0)),
        (3, on(1, 62, 100.0)),
        (4, on(1, 50, 100.0)),
        (5, on(5, 61, 100.0)),
    ];
    render(&mut engine, &events, 6);
    assert_eq!(keyed(&engine, 0, 0), Some(50.0));
    assert!(!sounds(&engine, 0, 1));
    assert_eq!(keyed(&engine, 1, 0), Some(61.0));
    assert_eq!(engine.voice(1, 0).map(Voice::transposed), Some(73.0));
    assert!(!sounds(&engine, 1, 1) && !sounds(&engine, 2, 0));
    assert_eq!(engine.sounding(), 2);
    // An omni part takes every channel; a part of MIDI 2.0's group 1 and its
    // channel 2 receives the engine's channel 18; and each part has the
    // random streams of its index (MATH §6.3).
    let mut engine = prepared(&[], &[]);
    render(&mut engine, &[(0, on(9, 61, 100.0)), (1, on(200, 62, 100.0))], 2);
    assert_eq!(engine.sounding(), 2);
    let mut grouped = Part::initial(true);
    grouped.omni = false;
    grouped.group = Index::new(1).expect("a group");
    grouped.channel = Index::new(2).expect("a channel");
    let mut engine = prepared(&[], &[Part::initial(false), grouped]);
    render(&mut engine, &[(0, on(2, 60, 100.0)), (1, on(18, 62, 100.0))], 2);
    assert_eq!((keyed(&engine, 1, 0), keyed(&engine, 1, 1)), (Some(62.0), None));
    let seed = engine.configuration().lfo_seed;
    for part in 0..2 {
        let streams = engine.context(part).expect("a part").streams;
        assert_eq!(streams, Streams::of(seed, u64::try_from(part).expect("a part")));
    }
}

#[test]
fn each_note_of_a_part_takes_its_own_random_phases() {
    // Without OSC KEY SYNC, under osc.free_phase_start = random, the m-th note
    // of a part takes operator k's phase at index k of its own stream, whose
    // seed is the value of index m + 1 of the part's stream of phases (MATH
    // §6.3), at its key-on.
    let mut part = Part::initial(true);
    part.patch.voice.oscillator_sync = false;
    let mut engine = prepared(&[("osc.free_phase_start", Value::Choice(2))], &[part]);
    for nth in 0..3_u64 {
        let number = u8::try_from(60 + 2 * nth).expect("a key");
        render(&mut engine, &[(nth, on(0, number, 100.0))], 1);
        let context = engine.context(0).expect("a part");
        let voice = engine.voice(0, index(nth)).expect("a voice");
        for operator in 0..6_u64 {
            let probe = voice
                .probe(index(operator), Instant::at(nth), &context)
                .expect("a probe");
            let drawn = random::value(Streams::note(context.streams.phases, nth), operator + 1);
            assert!(
                (probe.phase - random::phase(drawn)).abs() <= f64::EPSILON,
                "note {nth}, operator {operator}"
            );
        }
    }
}

#[test]
fn controllers_the_bend_and_the_tune_reach_the_voices() {
    // The wheel to the pitch and the amplitude, the foot controller to the EG
    // bias, the breath controller to the amplitude and aftertouch to the
    // pitch; a bend of 7 semitones; each as the laws of MATH §2.4 and §7.1
    // compose them, on the channel the part receives alone.
    let mut part = Part::initial(true);
    part.omni = false;
    let function = &mut part.function;
    function.pitch_bend_range = value(7.0);
    function.modulation_wheel.range = value(80.0);
    function.modulation_wheel.assign.amplitude = true;
    function.foot_controller.range = value(60.0);
    function.foot_controller.assign.eg_bias = true;
    function.breath_controller.range = value(50.0);
    function.breath_controller.assign.amplitude = true;
    function.aftertouch.range = value(40.0);
    function.aftertouch.assign.pitch = true;
    let mut engine = prepared(&[], &[part]);
    let controller = |channel, controller, position| Kind::Controller {
        to: To::Channel(channel),
        controller,
        position,
    };
    let events = [
        (0, controller(0, Controller::Wheel, 0.5)),
        (0, controller(0, Controller::Foot, 0.25)),
        (0, controller(0, Controller::Breath, 1.0)),
        (0, controller(0, Controller::Aftertouch, 0.75)),
        (0, controller(3, Controller::Wheel, 1.0)),
        (
            0,
            Kind::Bend {
                to: To::Channel(0),
                position: 0.3,
            },
        ),
        (
            0,
            Kind::Bend {
                to: To::Channel(3),
                position: -1.0,
            },
        ),
        (0, Kind::MasterTune { cents: 30.0 }),
        (1, on(0, 60, 100.0)),
        (
            2,
            Kind::PerNote {
                notes: Notes::on(0, key(60)),
                keys: 0.5,
            },
        ),
    ];
    render(&mut engine, &events, 3);
    let source = |position, range| Source { position, range };
    let context = engine.context(0).expect("a part");
    // Each depth within some u of 1, the bend within KEYS.
    let near = |a: Limited, b: Limited| {
        (a.value - b.value).abs() <= 8.0 * f64::EPSILON && (a.on_scale - b.on_scale).abs() <= 8.0 * f64::EPSILON
    };
    assert!(near(
        context.depths.pitch,
        control::controllers(&[source(0.5, 80.0), source(0.75, 40.0)])
    ));
    assert!(near(
        context.depths.amplitude,
        control::controllers(&[source(0.5, 80.0), source(1.0, 50.0)])
    ));
    assert!(near(context.depths.bias, control::bias(&[source(0.25, 60.0)])));
    assert!((context.bend - control::bend(0.3, 7.0, 0.0)).abs() <= KEYS);
    assert!((context.master_tune - 30.0 / 1200.0).abs() <= OCTAVES);
    assert_eq!(
        engine.voice(0, 0).and_then(Voice::note).map(|note| note.per_note),
        Some(0.5)
    );
    // Under lfo.scope = part a key-on restarts the part's LFO, its phase at 0
    // with LFO SYNC; under voice it leaves it.
    let mut part = Part::initial(true);
    part.patch.voice.lfo.wave = Wave::Sine;
    for (scope, restarted) in [(0, true), (1, false)] {
        let mut engine = prepared(&[("lfo.scope", Value::Choice(scope))], &[part.clone()]);
        render(&mut engine, &[(1234, on(0, 60, 100.0))], 1235);
        let turns = engine.context(0).expect("a part").lfo.turns(Instant::at(1234));
        assert_eq!(turns == 0.0, restarted, "scope {scope}");
    }
}

#[test]
fn the_newest_note_of_those_that_sound_tells_its_pitch_and_its_start() {
    // Two parts on channels of their own, whose first operator has the ratio 1 and no detune, a glide, a pitch
    // envelope, an LFO and a bend, and notes that end one after another: the pitch is that operator's own.
    let mut parts = two_parts();
    for part in &mut parts {
        part.function.portamento_time = value(60.0);
        part.function.pitch_bend_range = value(5.0);
        part.patch.voice.lfo.pitch_depth = value(50.0);
        part.patch.voice.pitch_sensitivity = value(5.0);
        part.patch.voice.pitch_envelope.levels = [70.0, 30.0, 50.0, 50.0].map(value);
        part.patch.voice.pitch_envelope.rates = [60.0; 4].map(value);
        for operator in &mut part.patch.voice.operators {
            operator.envelope.rates[3] = value(70.0);
        }
    }
    let mut engine = prepared(&[], &parts);
    assert_eq!(engine.newest(), None);
    let events = [
        (0, foot(0, true)),
        (0, foot(1, true)),
        (0, Kind::MasterTune { cents: 20.0 }),
        (100, on(0, 45, 100.0)),
        (
            900,
            Kind::Bend {
                to: To::Channel(1),
                position: 0.4,
            },
        ),
        (2_000, on(1, 57, 100.0)),
        (4_000, on(0, 69, 100.0)),
        // One that is choked fades out, and is none that sounds.
        (
            9_000,
            Kind::Choke {
                notes: Notes::on(0, key(69)),
            },
        ),
        (30_000, off(1, 57)),
        (50_000, off(0, 45)),
    ];
    // The part and the slot of the newest that sounds, and when its note started.
    let newest = |engine: &Engine| {
        let slots = [(0, 1, 4_000), (1, 0, 2_000), (0, 0, 100)];
        slots
            .into_iter()
            .find(|&(part, slot, _)| sounds(engine, part, slot) && !engine.fading(part, slot))
    };
    let (mut seen, mut moved) = (Vec::new(), 0);
    let mut before = None;
    while engine.sample() < 90_000 {
        render(&mut engine, &events, 113);
        let there = newest(&engine);
        if seen.last() != Some(&there) {
            seen.push(there);
        }
        let own = there.map(|(part, slot, _)| {
            let context = engine.context_of(part, slot).expect("a slot");
            let voice = engine.voice(part, slot).expect("a voice");
            voice.probe(0, engine.now(), &context).expect("a probe").pitch
        });
        assert_eq!(
            engine.newest().map(|newest| newest.since),
            there.map(|(.., since)| since)
        );
        let pitch = engine.newest().map(|newest| newest.pitch);
        moved += u32::from(pitch != before);
        before = pitch;
        assert_eq!(pitch.is_some(), own.is_some());
        // Each is three sums of the same numbers, of some 10 octaves at the most.
        let apart = pitch.zip(own).map_or(0.0, |(pitch, own)| (pitch - own).abs());
        assert!(apart <= 40.0 * f64::EPSILON, "{pitch:?} for {own:?}");
        if let Some(((part, slot, _), newest)) = there.zip(engine.newest()) {
            let let_go = [(0, 0, 50_000), (1, 0, 30_000)]
                .into_iter()
                .find(|own| (own.0, own.1) == (part, slot));
            let until = let_go.map(|own| own.2).filter(|until| *until < engine.sample());
            assert_eq!((newest.part, newest.slot, newest.until), (part, slot, until));
            let context = engine.context_of(part, slot).expect("a slot");
            let voice = engine.voice(part, slot).expect("a voice");
            let pitch = voice.pitch_envelope(engine.now(), &context);
            assert!((newest.pitch_envelope - pitch).abs() <= 1e-14, "{pitch}");
            assert_works(&engine, (part, slot));
        }
        // The greatest of the gains among the notes that sound in each part, and none beyond the parts.
        for part in 0..3 {
            let mut most = [0.0f64; 6];
            for slot in 0..2 {
                if part < 2 && sounds(&engine, part, slot) && !engine.fading(part, slot) {
                    let working = working(&engine, (part, slot));
                    most = core::array::from_fn(|k| most[k].at_least(working[k].gain));
                }
            }
            assert_eq!(greatest_gains(&engine, part), most);
        }
    }
    let [first, second, third] = [(0, 0, 100), (1, 0, 2_000), (0, 1, 4_000)];
    let every = [first, second, third, second, first].map(Some);
    assert_eq!(seen, [&every[..], &[None]].concat());
    assert!(moved > 300, "{moved}");
}

/// What six operators of a voice do.
fn working(engine: &Engine, (part, slot): (usize, usize)) -> [Working; 6] {
    // Something that none of them does, in the place of each and of two that the voice has not.
    let mut working = [Working { gain: 7.0, level: 7.0 }; 8];
    engine.work(part, slot, &mut working);
    let [own @ .., first, second] = working;
    assert_eq!([first, second], [Working::SILENT; 2]);
    own
}

/// The greatest gains that six operators have among the notes of a part.
fn greatest_gains(engine: &Engine, part: usize) -> [f64; 6] {
    let mut working = [Working::SILENT; 6];
    engine.raise_gains(part, &mut working);
    assert!(working.iter().all(|own| own.level == f64::NEG_INFINITY));
    working.map(|own| own.gain)
}

#[test]
fn the_greatest_gains_are_those_of_the_loudest_notes_of_a_part() {
    let mut parts = two_parts();
    for part in &mut parts {
        for operator in &mut part.patch.voice.operators {
            operator.velocity_sensitivity = value(7.0);
        }
    }
    let mut engine = prepared(&[], &parts);
    assert_eq!(greatest_gains(&engine, 0), [0.0; 6]);
    let events = [(0, on(0, 45, 110.0)), (100, on(0, 57, 20.0)), (900, off(0, 45))];
    let mut others = 0;
    while engine.sample() < 60_000 {
        render(&mut engine, &events, 113);
        let Some(newest) = engine.newest() else { break };
        let own = working(&engine, (0, newest.slot)).map(|own| own.gain);
        let greatest = greatest_gains(&engine, 0);
        for (most, own) in greatest.iter().zip(own) {
            // The first one is by far the louder until it has gone.
            others += u32::from(*most > 2.0 * own);
            assert!(*most >= own, "{most} {own}");
        }
        if !sounds(&engine, 0, 0) {
            assert_eq!(greatest, own);
        }
        assert_eq!(greatest_gains(&engine, 1), [0.0; 6]);
    }
    assert!(others > 20, "{others}");
}

/// Holds what a voice says of its operators against its probes: the gains, and the levels over those that the envelopes'
/// highest gives at the same offsets.
fn assert_works(engine: &Engine, (part, slot): (usize, usize)) {
    let working = working(engine, (part, slot));
    let context = engine.context_of(part, slot).expect("a slot");
    let voice = engine.voice(part, slot).expect("a voice");
    let none = level::Scaling {
        value: 0.0,
        on_scale: 0.0,
    };
    for (k, operator) in two_parts()[part].patch.voice.operators.iter().enumerate() {
        let probe = voice.probe(k, engine.now(), &context).expect("a probe");
        assert!((working[k].gain - probe.gain).abs() <= 1e-14 * probe.gain, "{k}");
        let own = operator.velocity_sensitivity.get();
        let offset = level::offset(operator.output_level.get(), none, own, 100.0);
        let highest = offset.zip(level::envelope(99.0));
        let highest = highest.map(|(offset, highest)| level::total(highest, offset));
        let expected = probe.level.zip(highest).map(|(own, highest)| own - highest);
        match expected {
            // Each is a sum of some thousands of steps.
            Some(expected) => assert!((working[k].level - expected).abs() <= 1e-10, "{k}: {expected}"),
            None => assert_eq!(working[k].level, f64::NEG_INFINITY, "{k}"),
        }
    }
}

#[test]
fn a_note_is_let_go_by_its_key_or_by_the_pedal_after_that() {
    let mut parts = two_parts();
    for operator in &mut parts[0].patch.voice.operators {
        operator.envelope.rates[3] = value(30.0);
    }
    let sustain = |on| Kind::Sustain { to: To::Channel(0), on };
    let events = [
        (100, on(0, 60, 100.0)),
        (1_000, off(0, 60)),
        (2_000, on(0, 62, 100.0)),
        (2_500, sustain(true)),
        (3_000, off(0, 62)),
        (4_500, sustain(false)),
        // Struck again, it is held again.
        (6_000, on(0, 62, 100.0)),
    ];
    // By one voice, which each note takes from the last.
    let mut engine = prepared(&[("voice.count", Value::Integer(1))], &parts);
    let mut seen = Vec::new();
    while engine.sample() < 7_000 {
        render(&mut engine, &events, 100);
        let newest = engine.newest().map(|newest| (newest.since, newest.until));
        if seen.last() != Some(&newest) {
            seen.push(newest);
        }
    }
    let every = [
        (100, None),
        (100, Some(1_000)),
        (2_000, None),
        (2_000, Some(4_500)),
        (6_000, None),
    ];
    assert_eq!(seen, [&[None][..], &every.map(Some)].concat());
}

#[test]
fn the_output_adds_the_parts_in_the_channels_it_has() {
    // Two parts at `output.gain` 0.7: the output is each part's sum times the
    // gain, added in the parts' order; under mono the second channel is left
    // as it was.
    let changes = [("output.gain", Value::Number(0.7))];
    let first = [(0, on(0, 60, 100.0))];
    let second = [(30, on(1, 67, 90.0))];
    let samples = 3000;
    let mut both = prepared(&changes, &two_parts());
    let [left, right] = render(&mut both, &[first[0], second[0]], samples);
    let [first_alone, _] = render(&mut prepared(&changes, &two_parts()), &first, samples);
    let [second_alone, _] = render(&mut prepared(&changes, &two_parts()), &second, samples);
    let bound = between_renders(&two_parts(), both.configuration(), samples);
    let expected: Vec<f64> = first_alone.iter().zip(&second_alone).map(|(a, b)| a + b).collect();
    assert_renders(&left, &expected, bound, "left");
    assert_renders(&right, &expected, bound, "right");
    let mono = [
        ("output.gain", Value::Number(0.7)),
        ("output.channels", Value::Choice(1)),
    ];
    let mut alone = prepared(&mono, &two_parts());
    let [channel, untouched] = render_with(&mut alone, (&[first[0], second[0]], &mut []), samples, 7.0, || samples);
    assert_renders(&channel, &left, bound, "mono");
    assert!(untouched.iter().all(|value| value.to_bits() == 7.0_f64.to_bits()));
}

#[test]
fn a_gain_below_0_inverts_the_output() {
    // `output.gain` below 0 gives the negatives of the samples that its
    // magnitude gives (MATH §14).
    let notes = [(0, on(0, 60, 100.0)), (30, on(1, 67, 90.0))];
    let samples = 3000;
    let bound = between_renders(&two_parts(), prepared(&[], &two_parts()).configuration(), samples);
    for gain in [0.7, 1e300] {
        let [left, right] = render(
            &mut prepared(&[("output.gain", Value::Number(gain))], &two_parts()),
            &notes,
            samples,
        );
        let [down_left, down_right] = render(
            &mut prepared(&[("output.gain", Value::Number(-gain))], &two_parts()),
            &notes,
            samples,
        );
        // Over a gain, the samples of a gain of 1, whose bound is twice that of the
        // default 1/2.
        let over = |samples: &[f64], gain: f64| samples.iter().map(|x| x / gain).collect::<Vec<f64>>();
        assert!(left.iter().any(|value| (value / gain).abs() > 0.1), "{gain}");
        for (up, down) in [(&left, &down_left), (&right, &down_right)] {
            assert_renders(&over(down, -gain), &over(up, gain), 2.0 * bound, "a gain below 0");
        }
    }
}

#[test]
fn a_gain_is_there_at_once_where_no_note_sounds() {
    // Before a note at the note's own sample, on an engine that has yet to play and on one whose
    // note is over, it is as the setting gives it; and where a note sounds it goes in a line.
    let (parts, samples) = (two_parts(), 6000);
    let choke = Kind::Choke { notes: Notes::ALL };
    let gain = Kind::Gain { gain: 0.8 };
    let bound = between_renders(&parts, prepared(&[], &parts).configuration(), samples);
    let given = |setting, events: &[(u64, Kind)]| {
        let changes = [("output.gain", Value::Number(setting))];
        render(&mut prepared(&changes, &parts), events, samples)
    };
    let from = |frames: [Vec<f64>; 2], first: usize| frames.map(|frames| frames[first..].to_vec());
    let note = on(0, 60, 100.0);
    let expected = given(0.8, &[(0, note), (40, choke), (2000, note)]);
    let told = given(0.5, &[(0, gain), (0, note), (40, choke), (2000, note)]);
    let later = given(0.5, &[(0, note), (40, choke), (2000, gain), (2000, note)]);
    let line = given(0.5, &[(0, note), (40, choke), (2000, note), (2000, gain)]);
    for of in 0..2 {
        assert!(expected[of].iter().any(|value| value.abs() > 0.1));
        assert_renders(&told[of], &expected[of], bound, "before the first note");
    }
    let [expected, later, line] = [expected, later, line].map(|frames| from(frames, 1900));
    for of in 0..2 {
        assert_renders(&later[of], &expected[of], bound, "between two notes");
        assert!(differ(&line[of], &expected[of], bound));
    }
    // A note that fades out sounds, over 4800 samples here, whichever part's it is, and the gain goes in as many:
    // 600 on it has gone an eighth of its way.
    let note = on(1, 60, 100.0);
    let changes = [("param.level_glide_s", Value::Number(0.1))];
    let fades = |events: &[(u64, Kind)]| render(&mut prepared(&changes, &parts), events, 1000 + 600 + 400);
    let [plain, _] = fades(&[(0, note), (1000, choke)]);
    let [moved, _] = fades(&[(0, note), (1000, choke), (1000, gain)]);
    let latency = usize::try_from(prepared(&changes, &parts).latency()).expect("a short one");
    let at = 1600 + latency;
    let loudest = (at - 100..at + 100).max_by(|&a, &b| plain[a].abs().total_cmp(&plain[b].abs()));
    let loudest = loudest.expect("a sample");
    let ratio = moved[loudest] / plain[loudest];
    assert!((1.05..1.1).contains(&ratio), "{ratio}");
}

#[test]
fn a_corner_within_a_line_s_rounding_is_passed_at_once() {
    // A note's own position moves from binary64's largest number on while its part's is the
    // negative of that: the controllers' sum meets its limit 10⁻³⁰⁵ of a sample on, where the
    // line rounds by far more than what it still has to go.
    let mut part = Part::initial(true);
    let function = &mut part.function;
    for controller in [
        &mut function.modulation_wheel,
        &mut function.foot_controller,
        &mut function.breath_controller,
    ] {
        controller.range = value(99.0);
        controller.assign.pitch = true;
        controller.assign.amplitude = true;
    }
    let (to, notes) = (
        To::Channel(0),
        Notes {
            channel: Some(0),
            key: None,
            id: None,
            place: None,
            down: false,
        },
    );
    let handled = |controller, position| Kind::Controller {
        to,
        controller,
        position,
    };
    let own = |position| Kind::NoteController {
        notes,
        controller: Controller::Wheel,
        position,
    };
    let events = [
        (0, handled(Controller::Foot, 1.0)),
        (0, handled(Controller::Breath, 1.0)),
        (0, handled(Controller::Wheel, -f64::MAX)),
        (0, on(0, 60, 100.0)),
        (0, own(f64::MAX)),
        (700, own(2.0)),
        (1500, handled(Controller::Wheel, 0.0)),
    ];
    let [left, _] = render(&mut prepared(&[], &[part]), &events, 2500);
    assert!(left.iter().all(|sample| sample.is_finite()));
    assert!(left[2300..].iter().any(|&sample| sample.abs() > 1e-3));
}

#[test]
fn events_act_at_their_samples_within_the_block() {
    // An event at the block's end or beyond it acts where the next block begins, before the
    // events of that, and so does one of a block of no samples; and one that comes after an
    // event of a later sample acts at that later sample.
    let blocks = |events: &[Event], none: &[Event], next: &[(u64, Kind)]| {
        let mut engine = prepared(&[], &[]);
        let [mut left, mut right] = [vec![0.0; 10], vec![0.0; 10]];
        engine.render(events, &mut [], &mut [&mut left, &mut right]);
        engine.render(none, &mut [], &mut [&mut [], &mut []]);
        let [rest, _] = render(&mut engine, next, 500);
        left.into_iter().chain(rest).collect::<Vec<_>>()
    };
    let block = |events: &[Event]| blocks(events, &[], &[]);
    let event = |offset, kind| Event::at(offset, kind);
    // Two notes at the most.
    let part = Part::initial(true);
    let bound = 2.0 * between_renders(&[part], prepared(&[], &[]).configuration(), 510);
    let next = blocks(&[], &[], &[(10, on(0, 60, 100.0))]);
    for (name, given) in [
        ("an event at its block's end", block(&[event(10, on(0, 60, 100.0))])),
        ("an event beyond its block", block(&[event(50, on(0, 60, 100.0))])),
        (
            "an event of a block of no samples",
            blocks(&[], &[event(0, on(0, 60, 100.0))], &[]),
        ),
    ] {
        assert_renders(&given, &next, bound, name);
    }
    // Each in its order: the note starts, and then its key comes up.
    let released = blocks(&[], &[], &[(10, on(0, 60, 100.0)), (10, off(0, 60))]);
    for (name, given) in [
        (
            "a release of a block of no samples",
            blocks(&[event(10, on(0, 60, 100.0))], &[event(3, off(0, 60))], &[]),
        ),
        (
            "a release at the next block's first sample",
            blocks(&[event(11, on(0, 60, 100.0))], &[], &[(10, off(0, 60))]),
        ),
    ] {
        assert_renders(&given, &released, bound, name);
    }
    assert!(differ(&released, &next, bound));
    let late = block(&[event(7, on(0, 60, 100.0)), event(3, on(0, 64, 100.0))]);
    let at_seven = block(&[event(7, on(0, 60, 100.0)), event(7, on(0, 64, 100.0))]);
    assert_renders(&late, &at_seven, bound, "an event after a later one");
    assert!(next.iter().any(|value| value.abs() > 0.1));
}

/// A voice that asks for many times the panels that it may take is silent, and its phases go on at their
/// speeds, as far as those of the same note in an engine that lets it take them: once over the time that
/// there is, whatever events cut a quantum.
#[test]
fn a_voice_beyond_its_panels_goes_on_once_over_the_time() {
    let mut part = Part::initial(true);
    for (k, operator) in (1_u8..).zip(&mut part.patch.voice.operators) {
        operator.output_level = value(99.0);
        operator.coarse = value(f64::from(25 + k));
    }
    // One carrier, which hears all others.
    part.patch.voice.algorithm = Algorithm::new(18).expect("an algorithm");
    // Events that reach the voice and leave its pitch as it is.
    let still = Kind::Bend {
        to: To::Channel(0),
        position: 0.0,
    };
    let events = [(3, on(0, 60, 100.0)), (37, still), (41, still), (46, still)];
    let engines = [1, 1 << 20].map(|panels| {
        let changes = [("voice.max_panels", Value::Integer(panels))];
        let mut engine = prepared(&changes, core::slice::from_ref(&part));
        let [out, _] = render(&mut engine, &events, 600);
        (engine, out)
    });
    let [(silent, nothing), (sounding, something)] = &engines;
    // The first panel after a corner of a law may be short enough for one to do.
    let loudest = |out: &[f64]| out.iter().fold(0.0, |most: f64, sample| most.at_least(sample.abs()));
    assert!(loudest(something) > 0.1 && loudest(nothing) < 0.02 * loudest(something));
    let at = Instant::at(600);
    for k in 0..6 {
        let [given, expected] = [silent, sounding].map(|engine| {
            let voice = engine.voice_at(0, 0, at).expect("the voice");
            let context = engine.context_of(0, 0).expect("the slot");
            voice.probe(k, at, &context).expect("a probe").phase
        });
        // Some 600 samples of up to a sixth of a turn, each within a few u.
        assert!(
            on_circle(given, expected) < 1e-11,
            "operator {k}: {given}, not {expected}"
        );
    }
}

#[test]
fn the_engine_refuses_what_it_cannot_prepare() {
    let refused = Engine::new(&settings(&[("tuning.source", Value::Choice(2))]), RATE, &[]);
    assert!(matches!(
        refused,
        Err(Refusal::Setting {
            name: "tuning.source",
            ..
        })
    ));
    // Memory past every system's address space, 2⁵⁰ voices.
    let huge = Engine::new(&settings(&[("voice.count", Value::Integer(1 << 50))]), RATE, &[]);
    assert!(matches!(huge, Err(Refusal::Memory)));
    // A kernel whose taps no address space holds.
    let long = Engine::new(&settings(&[("output.kernel_s", Value::Number(1e13))]), RATE, &[]);
    assert!(matches!(long, Err(Refusal::Memory)));
}

/// The kernel's half length: the setting's at the host's rate wherever that leaves a band, and
/// where it leaves none, at a low rate or by a short setting, the one that leaves half of the
/// band up to the Nyquist frequency; and an engine that plays there.
#[test]
fn the_output_has_a_band_at_every_rate_and_by_every_setting() {
    let of = |seconds: f64, rate: f64| {
        let settings = settings(&[("output.kernel_s", Value::Number(seconds))]);
        Configuration::new(&settings, rate).expect("a configuration")
    };
    assert_eq!(of(0.005, 48_000.0).kernel_half(), 240.0);
    assert_eq!(of(0.005, 768_000.0).kernel_half(), 3840.0);
    // 72/π samples, 22.918, leave no band, and more some.
    assert_eq!(of(0.005, 4585.0).kernel_half(), 0.005 * 4585.0);
    let least = 45.836_623_610_465_86;
    for (seconds, rate) in [
        (0.005, 4583.0),
        (0.005, 1234.57),
        (0.005, 1e-3),
        (1e-4, 48_000.0),
        (5e-324, 48_000.0),
    ] {
        assert!(
            (of(seconds, rate).kernel_half() - least).abs() < 1e-12,
            "{seconds} s at {rate} Hz"
        );
    }
    for rate in [1000.0, 1234.57, 4000.0] {
        let mut engine = Engine::new(&Settings::new(), rate, &[Part::initial(true)]).expect("an engine");
        let on = Event::at(
            0,
            Kind::NoteOn {
                channel: 0,
                key: Key::new(36).expect("a key"),
                velocity: 100.0,
                id: None,
            },
        );
        let mut output = vec![0.0; 400];
        engine.render(&[on], &mut [], &mut [&mut output]);
        // Operator 1's sine at 65 Hz, whole, at full scale once its attack is over.
        let peak = output[200..]
            .iter()
            .fold(0.0_f64, |peak, sample| peak.at_least(sample.abs()));
        assert!((0.98..=1.0 + 1e-9).contains(&peak), "{rate} Hz: {peak}");
    }
}

/// `SplitMix64`, the tests' random source.
struct Random(u64);

impl Random {
    /// The next output.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 up to 1.
    fn unit(&mut self) -> f64 {
        f64::from(u32::try_from(self.next() >> 40).expect("24 bits")) / 16_777_216.0
    }

    /// A number below a count.
    fn below(&mut self, count: u64) -> u64 {
        self.next() % count
    }
}

/// Random input over so many samples: notes on two channels, their releases,
/// the four controllers, the bend, the sustain pedal, the portamento's foot
/// switch, the notes' own pitches, positions and volumes, and the master tune, about
/// one event every 40 samples.
fn random_events(random: &mut Random, samples: u64) -> Vec<(u64, Kind)> {
    let mut events = Vec::new();
    let mut held: Vec<(u8, u8)> = Vec::new();
    let controllers = [
        Controller::Wheel,
        Controller::Foot,
        Controller::Breath,
        Controller::Aftertouch,
    ];
    for at in 0..samples {
        if random.below(40) != 0 {
            continue;
        }
        let channel = u8::try_from(random.below(2)).expect("a channel");
        let kind = match random.below(14) {
            0..=2 => {
                let number = u8::try_from(36 + random.below(48)).expect("a key");
                held.push((channel, number));
                on(channel, number, 1.0 + 126.0 * random.unit())
            }
            3 | 4 if !held.is_empty() => {
                let (channel, number) =
                    held.swap_remove(index(random.below(u64::try_from(held.len()).expect("a short test"))));
                off(channel, number)
            }
            5 => Kind::Controller {
                to: To::Channel(channel),
                controller: controllers[index(random.below(4))],
                position: random.unit(),
            },
            6 => Kind::Bend {
                to: To::Channel(channel),
                position: 2.0 * random.unit() - 1.0,
            },
            7 => Kind::Sustain {
                to: To::Channel(channel),
                on: random.below(2) == 0,
            },
            8 if !held.is_empty() => {
                let (channel, number) = held[index(random.below(u64::try_from(held.len()).expect("a short test")))];
                Kind::PerNote {
                    notes: Notes::on(channel, key(number)),
                    keys: 4.0 * random.unit() - 2.0,
                }
            }
            9 => foot(channel, random.below(3) != 0),
            10 => patch(index(random.below(2)), index(random.below(4))),
            11 | 12 if !held.is_empty() => {
                let (channel, number) = held[index(random.below(u64::try_from(held.len()).expect("a short test")))];
                let notes = Notes::on(channel, key(number));
                if random.below(2) == 0 {
                    Kind::NoteController {
                        notes,
                        controller: controllers[index(random.below(4))],
                        position: random.unit(),
                    }
                } else {
                    Kind::Volume {
                        notes,
                        volume: 2.0 * random.unit(),
                    }
                }
            }
            _ => Kind::MasterTune {
                cents: 100.0 * random.unit() - 50.0,
            },
        };
        events.push((at, kind));
    }
    events
}

/// Parts for the random renders: the first, omni, plays an LFO that modulates
/// its pitch and its amplitude and a feedback at FB 5.3 on algorithm 32, whose
/// loop gain, up to 0.94, passes the relaxation's onset and stays below 1, where
/// a loop takes a difference up by 16 times at most, its
/// portamento following at TIME 30; the second, on channel 1 from key 48 up,
/// mono with a note shift and a note limit of 2, its portamento fingered at
/// TIME 40 with glissando; both with their operators' rate scaling at 7 and
/// their rates below 99, so that the rates' key moves their envelopes.
fn random_parts() -> [Part; 2] {
    let mut first = Part::initial(true);
    let voice = &mut first.patch.voice;
    voice.algorithm = Algorithm::new(32).expect("an algorithm");
    voice.feedback = value(5.3);
    voice.lfo.speed = value(80.0);
    voice.lfo.pitch_depth = value(30.0);
    voice.lfo.amplitude_depth = value(60.0);
    voice.lfo.wave = Wave::SampleAndHold;
    for operator in &mut voice.operators {
        operator.output_level = value(90.0);
        operator.amplitude_sensitivity = value(2.0);
        operator.envelope.rates = [value(90.0), value(60.0), value(50.0), value(70.0)];
        operator.rate_scaling = value(7.0);
    }
    first.function.foot_controller.range = value(70.0);
    first.function.foot_controller.assign.eg_bias = true;
    first.function.breath_controller.range = value(99.0);
    first.function.breath_controller.assign.amplitude = true;
    first.function.portamento_mode = PortamentoMode::Follow;
    first.function.portamento_time = value(30.0);
    let mut second = Part::initial(true);
    second.omni = false;
    second.channel = Index::new(1).expect("a channel");
    second.lowest_key = Index::new(48).expect("a key");
    second.note_shift = NoteShift::new(-5.0).expect("a shift");
    second.note_limit = NoteLimit::new(2);
    second.function.polyphony = Polyphony::Mono;
    second.function.portamento_time = value(40.0);
    second.function.glissando = true;
    for operator in &mut second.patch.voice.operators {
        operator.envelope.rates = [value(80.0), value(70.0), value(60.0), value(75.0)];
        operator.rate_scaling = value(7.0);
    }
    [first, second]
}

#[test]
fn a_render_keeps_to_its_signal_however_its_samples_are_split_into_blocks() {
    // Each policy and retrigger, both channels' forms, both LFO scopes and
    // both graph scopes, and the rates' key of the
    // level's under `scaling.key = pitch`, which the LFO moves, three voices for
    // two parts: random input, with new compiled patches among it, rendered in
    // one block and in blocks of 1 to 700 samples.
    let samples = 6000;
    let configurations = [
        (0, 1, 0, 0, 0, 0, 0),
        (1, 0, 1, 1, 1, 0, 0),
        (2, 1, 0, 1, 0, 0, 0),
        (3, 0, 0, 0, 1, 0, 0),
        (0, 0, 1, 1, 0, 1, 2),
    ];
    for (seed, &(steal, retrigger, channels, scope, graph, rate_key, key)) in (1_u64..).zip(&configurations) {
        let changes = [
            ("voice.count", Value::Integer(3)),
            ("voice.steal", Value::Choice(steal)),
            ("voice.retrigger", Value::Choice(retrigger)),
            ("output.channels", Value::Choice(channels)),
            ("lfo.scope", Value::Choice(scope)),
            ("graph.algorithm_scope", Value::Choice(graph)),
            ("scaling.rate_key", Value::Choice(rate_key)),
            ("scaling.key", Value::Choice(key)),
        ];
        let events = random_events(&mut Random(seed), samples);
        let mut engine = prepared(&changes, &random_parts());
        let mut patches = random_patches(&engine);
        let whole = patched(&mut engine, &events, &mut patches, samples);
        let mut random = Random(seed.wrapping_mul(7919));
        let mut engine = prepared(&changes, &random_parts());
        let mut patches = random_patches(&engine);
        let split = render_with(&mut engine, (&events, &mut patches), samples, 0.0, || {
            1 + random.below(700)
        });
        // Three voices, each playing one of the parts or of their variants.
        let played: Vec<Part> = random_parts().into_iter().chain(random_variants()).collect();
        let bound = 3.0 * between_renders(&played, engine.configuration(), samples);
        for (channel, (a, b)) in whole.iter().zip(&split).enumerate() {
            assert_renders(b, a, bound, &format!("configuration {seed}, channel {channel}"));
        }
        assert!(whole[0].iter().any(|value| value.abs() > 0.1), "configuration {seed}");
    }
}

/// The compiled parts that random input's patch events take: the random
/// parts changed in their levels, rates and LFO; in their algorithm,
/// feedback, transpose and pitch envelope; to mono with a glissando and a note
/// shift; and to poly with an operator off, a sine LFO and a wider bend.
fn random_patches(engine: &Engine) -> Vec<CompiledPart> {
    random_variants().iter().map(|part| compiled(engine, part)).collect()
}

/// The parts of [`random_patches`].
fn random_variants() -> Vec<Part> {
    let [first, second] = random_parts();
    let mut variants: Vec<Part> = [&first, &second, &first, &second].into_iter().cloned().collect();
    for operator in &mut variants[0].patch.voice.operators {
        operator.output_level = value(70.0);
        operator.envelope.rates = [value(80.0), value(40.0), value(60.0), value(50.0)];
    }
    variants[0].patch.voice.lfo.speed = value(30.0);
    variants[0].patch.voice.lfo.delay = value(10.0);
    let voice = &mut variants[1].patch.voice;
    voice.algorithm = Algorithm::new(7).expect("an algorithm");
    voice.feedback = value(3.0);
    voice.transpose = value(30.0);
    voice.pitch_envelope.levels = [value(60.0), value(40.0), value(55.0), value(50.0)];
    variants[2].function.polyphony = Polyphony::Mono;
    variants[2].function.glissando = true;
    variants[2].function.portamento_time = value(60.0);
    variants[2].note_shift = NoteShift::new(4.0).expect("a shift");
    variants[3].function.polyphony = Polyphony::Poly;
    variants[3].patch.voice.operators[1].on = false;
    variants[3].patch.voice.lfo.wave = Wave::Sine;
    variants[3].function.pitch_bend_range = value(7.0);
    variants
}

/// A part whose portamento glides at TIME 50, retaining or following, with
/// glissando or without, poly or mono.
fn gliding(follow: bool, glissando: bool, mono: bool) -> Part {
    let mut part = Part::initial(true);
    let function = &mut part.function;
    function.portamento_time = value(50.0);
    function.portamento_mode = if follow {
        PortamentoMode::Follow
    } else {
        PortamentoMode::Retain
    };
    function.glissando = glissando;
    function.polyphony = if mono { Polyphony::Mono } else { Polyphony::Poly };
    part
}

/// The key at which the pitch of the voice in a part's slot lies at a sample
/// at or after the engine's last.
fn heard(engine: &Engine, part: usize, slot: usize, at: u64) -> Option<f64> {
    let context = engine.context(part)?;
    engine.voice(part, slot)?.heard(Instant::at(at), &context)
}

/// The key that a glide of TIME 50 from one key to another reaches so many
/// samples after it starts at a sample, by MATH §7.3's law: in octaves under
/// `tuning.modulation = pitch`, in keys under `keys`, or a glissando's key
/// heard.
fn glided(from: f64, to: f64, start: u64, samples: u64, unit: Option<Unit>) -> f64 {
    let speed = portamento::speed(50.0).expect("a speed");
    let (at, then) = (Instant::at(start), Instant::at(start + samples));
    match unit {
        Some(Unit::Octaves) => {
            let glide = Glide::new(at, (from - to) / 12.0, speed, Unit::Octaves, RATE);
            12.0_f64.mul_add(glide.offset(then), to)
        }
        Some(Unit::Keys) => {
            let glide = Glide::new(at, from - to, speed, Unit::Keys, RATE);
            12.0_f64.mul_add(glide.offset(then) / 12.0, to)
        }
        None => {
            let mut glissando = Glissando::new(at, from - to, speed, RATE);
            glissando.advance(then);
            12.0_f64.mul_add(glissando.offset() / 12.0, to)
        }
    }
}

/// Renders up to each sample of a list and asserts that the voice in a part's
/// slot glides there from one key to another as `glided` says, the samples
/// before the engine's last left out.
fn glides(engine: &mut Engine, slot: usize, (from, to): (f64, f64), start: u64, unit: Option<Unit>) {
    for samples in [0, 1, 50, 1000, 5000, 30_000] {
        let at = start + samples;
        if at + 1 < engine.sample() {
            continue;
        }
        if engine.sample() <= at {
            let count = at + 1 - engine.sample();
            render(engine, &[], count);
        }
        let expected = glided(from, to, start, samples, unit);
        let actual = heard(engine, 0, slot, at).expect("a voice");
        assert!(
            (actual - expected).abs() <= KEYS,
            "{samples} samples: {actual} against {expected}"
        );
    }
}

/// The portamento's foot switch on a channel.
const fn foot(channel: u8, on: bool) -> Kind {
    Kind::Portamento {
        to: To::Channel(channel),
        on,
    }
}

#[test]
fn a_poly_note_glides_from_the_previous_key_on_while_the_foot_switch_is_on() {
    // Off, nothing glides; on, a part's first note has nothing to glide from,
    // and the next glides from the key of the previous key-on, by the law in
    // octaves, in keys under tuning.modulation = keys, and as a glissando.
    let mut engine = prepared(&[], &[gliding(false, false, false)]);
    render(&mut engine, &[(0, on(0, 60, 100.0)), (100, on(0, 67, 100.0))], 101);
    assert_eq!(heard(&engine, 0, 1, 100), Some(67.0));
    for (changes, glissando, unit) in [
        (vec![], false, Some(Unit::Octaves)),
        (vec![("tuning.modulation", Value::Choice(1))], false, Some(Unit::Keys)),
        (vec![], true, None),
    ] {
        let mut engine = prepared(&changes, &[gliding(false, glissando, false)]);
        render(
            &mut engine,
            &[(0, foot(0, true)), (10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))],
            101,
        );
        assert_eq!(heard(&engine, 0, 0, 100), Some(60.0));
        glides(&mut engine, 1, (60.0, 67.0), 100, unit);
    }
    // At TIME 0 nothing glides.
    let mut part = gliding(false, false, false);
    part.function.portamento_time = value(0.0);
    let mut engine = prepared(&[], &[part]);
    render(
        &mut engine,
        &[(0, foot(0, true)), (10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))],
        101,
    );
    assert_eq!(heard(&engine, 0, 1, 100), Some(67.0));
}

#[test]
fn under_follow_the_voices_whose_keys_are_up_glide_to_each_new_note() {
    // A released and silent when B starts, so that A's voice glides from 55 to
    // B's pitch; B held: C, which takes a slot that has played nothing, starts
    // at its own pitch, A's voice gliding from where it is to C's pitch and
    // B's left; D then takes A's slot, the first free after C's among three,
    // and glides from where A's glide has left it.
    let three = [("voice.count", Value::Integer(3))];
    let mut engine = prepared(&three, &[gliding(true, false, false)]);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 55, 100.0)),
        (20, off(0, 55)),
        (30, on(0, 60, 100.0)),
        (5000, on(0, 67, 100.0)),
    ];
    render(&mut engine, &events, 5001);
    assert!(!sounds(&engine, 0, 0));
    assert_eq!(heard(&engine, 0, 2, 5000), Some(67.0));
    assert_eq!(heard(&engine, 0, 1, 5000), Some(60.0));
    assert_eq!(engine.voice(0, 0).map(Voice::transposed), Some(67.0));
    let there = glided(55.0, 60.0, 30, 4970, Some(Unit::Octaves));
    glides(&mut engine, 0, (there, 67.0), 5000, Some(Unit::Octaves));
    let mut engine = prepared(&three, &[gliding(true, false, false)]);
    let mut events = events.to_vec();
    events.push((6000, on(0, 72, 100.0)));
    render(&mut engine, &events, 6001);
    assert_eq!(keyed(&engine, 0, 0), Some(72.0));
    assert!(sounds(&engine, 0, 0) && sounds(&engine, 0, 1) && sounds(&engine, 0, 2));
    let left = glided(there, 67.0, 5000, 1000, Some(Unit::Octaves));
    glides(&mut engine, 0, (left, 72.0), 6000, Some(Unit::Octaves));
    // A voice that the sustain pedal holds glides as well, keeping its own
    // per-note pitch.
    let mut engine = prepared(&[], &[gliding(true, false, false)]);
    let pitch = Kind::PerNote {
        notes: Notes::on(0, key(55)),
        keys: 0.5,
    };
    let events = [
        (0, foot(0, true)),
        (
            1,
            Kind::Sustain {
                to: To::Channel(0),
                on: true,
            },
        ),
        (10, on(0, 55, 100.0)),
        (15, pitch),
        (20, off(0, 55)),
        (30, on(0, 60, 100.0)),
    ];
    render(&mut engine, &events, 31);
    assert!(sounds(&engine, 0, 0));
    assert_eq!(
        engine.voice(0, 0).and_then(Voice::note).map(|note| note.per_note),
        Some(0.5)
    );
    glides(&mut engine, 0, (55.0, 60.0), 30, Some(Unit::Octaves));
}

#[test]
fn a_mono_part_plays_its_keys_in_its_first_slot_by_the_legato_s_direction() {
    // Up: 60, then 64 sets the direction and sounds without a key event, 62
    // does not lie beyond it, 67 does; their releases return to the highest
    // held; the last release releases the voice. Down: 60, 55, 57, 50, and the
    // release of 50 returns to the lowest held.
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    let sounding = |engine: &Engine| engine.voice(0, 0).map(Voice::transposed);
    let stage = |engine: &Engine| engine.voice(0, 0).and_then(|voice| voice.stage(0));
    let steps = [
        (on(0, 60, 100.0), 60.0),
        (on(0, 64, 90.0), 64.0),
        (on(0, 62, 90.0), 64.0),
        (on(0, 67, 90.0), 67.0),
        (off(0, 67), 64.0),
        (off(0, 64), 62.0),
        (off(0, 62), 60.0),
    ];
    for (step, &(kind, expected)) in (0_u64..).zip(&steps) {
        render(&mut engine, &[(100 * step, kind)], 100);
        assert_eq!(sounding(&engine), Some(expected), "step {step}");
        if step > 0 {
            // No key event: the envelope holds, and the first key's velocity stays.
            assert_eq!(stage(&engine), Some(Stage::Held), "step {step}");
            assert_eq!(
                engine.voice(0, 0).and_then(Voice::note).map(|note| note.velocity),
                Some(100.0)
            );
        }
    }
    render(&mut engine, &[(700, off(0, 60))], 1);
    assert_eq!(stage(&engine), Some(Stage::Segment(3)));
    assert!(engine.voice(0, 1).and_then(Voice::note).is_none());
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    let events = [
        (0, on(0, 60, 100.0)),
        (10, on(0, 55, 100.0)),
        (20, on(0, 57, 100.0)),
        (30, on(0, 50, 100.0)),
    ];
    render(&mut engine, &events, 31);
    assert_eq!(sounding(&engine), Some(50.0));
    render(&mut engine, &[(31, off(0, 50))], 1);
    assert_eq!(sounding(&engine), Some(55.0));
    // A key pressed with none held starts the envelopes again.
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    render(
        &mut engine,
        &[(0, on(0, 60, 100.0)), (100, off(0, 60)), (200, on(0, 64, 100.0))],
        201,
    );
    assert_eq!(stage(&engine), Some(Stage::Segment(0)));
    assert_eq!(engine.sounding(), 1);
    // So does one pressed while the sustain pedal holds the released voice,
    // in the same slot.
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    let events = [
        (
            0,
            Kind::Sustain {
                to: To::Channel(0),
                on: true,
            },
        ),
        (10, on(0, 60, 100.0)),
        (100, off(0, 60)),
        (5000, on(0, 64, 100.0)),
    ];
    render(&mut engine, &events, 4999);
    assert_eq!(stage(&engine), Some(Stage::Held));
    render(&mut engine, &events, 2);
    assert_eq!(stage(&engine), Some(Stage::Segment(0)));
    assert_eq!(engine.sounding(), 1);
    assert_eq!(keyed(&engine, 0, 0), Some(64.0));
}

#[test]
fn a_mono_part_glides_fingered_on_legato_and_full_time_on_every_change() {
    // Fingered: a key with none held glides not, even with the foot switch
    // on; a legato glides whatever the switch.
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    render(
        &mut engine,
        &[(0, foot(0, true)), (10, on(0, 55, 100.0)), (5000, off(0, 55))],
        5001,
    );
    render(&mut engine, &[(6000, on(0, 60, 100.0))], 1000);
    assert_eq!(heard(&engine, 0, 0, 6000), Some(60.0));
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    render(&mut engine, &[(10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))], 101);
    glides(&mut engine, 0, (60.0, 67.0), 100, Some(Unit::Octaves));
    // Full time: with the switch off nothing glides; on, a legato glides, and
    // a key with none held glides from the voice's last pitch.
    let mut engine = prepared(&[], &[gliding(true, false, true)]);
    render(&mut engine, &[(10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))], 101);
    assert_eq!(heard(&engine, 0, 0, 100), Some(67.0));
    let mut engine = prepared(&[], &[gliding(true, false, true)]);
    render(
        &mut engine,
        &[(0, foot(0, true)), (10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))],
        101,
    );
    glides(&mut engine, 0, (60.0, 67.0), 100, Some(Unit::Octaves));
    let mut engine = prepared(&[], &[gliding(true, false, true)]);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 55, 100.0)),
        (50_000, off(0, 55)),
        (50_100, on(0, 62, 100.0)),
    ];
    render(&mut engine, &events, 50_101);
    glides(&mut engine, 0, (55.0, 62.0), 50_100, Some(Unit::Octaves));
    // A glide that has begun goes on once the switch is released, through the
    // release of a key that does not sound.
    let mut engine = prepared(&[], &[gliding(true, false, true)]);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 60, 100.0)),
        (100, on(0, 64, 100.0)),
        (150, on(0, 62, 100.0)),
        (200, foot(0, false)),
        (300, off(0, 62)),
    ];
    render(&mut engine, &events, 301);
    glides(&mut engine, 0, (60.0, 64.0), 100, Some(Unit::Octaves));
}

#[test]
fn a_mono_part_keeps_its_lfo_its_pedal_and_its_per_note_pitches() {
    // A key with none held restarts the part's LFO, its phase at 0 with LFO
    // SYNC, and a legato does not; the pedal holds the voice past the last
    // key's release; a held key's per-note pitch comes with it when it sounds.
    let mut part = gliding(false, false, true);
    part.patch.voice.lfo.wave = Wave::Sine;
    let mut engine = prepared(&[], &[part]);
    let turns = |engine: &Engine, at| engine.context(0).expect("a part").lfo.turns(Instant::at(at));
    let mut host = Host::default();
    let mut render = |engine: &mut Engine, events: &[(u64, Kind)], samples| {
        host.render(engine, (events, &[]), &mut [], samples);
    };
    render(&mut engine, &[(1234, on(0, 60, 100.0)), (2345, on(0, 64, 100.0))], 2346);
    assert_eq!(turns(&engine, 1234), 0.0);
    assert!(turns(&engine, 2345) != 0.0);
    let pitch = Kind::PerNote {
        notes: Notes::on(0, key(60)),
        keys: 0.5,
    };
    let sustain = |on| Kind::Sustain { to: To::Channel(0), on };
    let events = [
        (2400, pitch),
        (2500, sustain(true)),
        (2600, off(0, 64)),
        (2700, off(0, 60)),
        (2800, sustain(false)),
    ];
    render(&mut engine, &events, 255);
    let voice = engine.voice(0, 0).expect("a voice");
    assert_eq!(voice.transposed(), 60.0);
    assert_eq!(voice.note().map(|note| note.per_note), Some(0.5));
    render(&mut engine, &events, 100);
    assert!(engine.voice(0, 0).expect("a voice").held());
    render(&mut engine, &events, 100);
    assert!(!engine.voice(0, 0).expect("a voice").held());
}

#[test]
fn the_glides_keep_to_their_conditions() {
    // A foot switch pressed and released leaves the notes to start at their
    // own pitches.
    let mut engine = prepared(&[], &[gliding(false, false, false)]);
    let events = [
        (0, foot(0, true)),
        (5, foot(0, false)),
        (10, on(0, 60, 100.0)),
        (100, on(0, 67, 100.0)),
    ];
    render(&mut engine, &events, 101);
    assert_eq!(heard(&engine, 0, 1, 100), Some(67.0));
    // A foot switch on a channel that the part does not receive leaves it
    // off; under follow at TIME 0 nothing glides, and a released voice keeps
    // its pitch at another note's key-on.
    let mut part = gliding(false, false, false);
    part.omni = false;
    let mut engine = prepared(&[], &[part]);
    render(
        &mut engine,
        &[(0, foot(1, true)), (10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))],
        101,
    );
    assert_eq!(heard(&engine, 0, 1, 100), Some(67.0));
    let mut part = gliding(true, false, false);
    part.function.portamento_time = value(0.0);
    let mut engine = prepared(&[], &[part]);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 55, 100.0)),
        (20, off(0, 55)),
        (100, on(0, 67, 100.0)),
    ];
    render(&mut engine, &events, 101);
    assert_eq!(engine.voice(0, 0).map(Voice::transposed), Some(55.0));
    // A voice that another part has taken fades out and is no longer its
    // part's: a later note of that part, under follow, leaves it, though its
    // key is up.
    let changes = [("voice.count", Value::Integer(2)), ("voice.steal", Value::Choice(1))];
    let [mut first, second] = two_parts();
    first.function.portamento_time = value(50.0);
    first.function.portamento_mode = PortamentoMode::Follow;
    let mut engine = prepared(&changes, &[first, second]);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 55, 100.0)),
        (20, on(0, 57, 100.0)),
        (30, off(0, 55)),
        (100, on(1, 64, 100.0)),
        (120, on(0, 60, 100.0)),
    ];
    render(&mut engine, &events, 121);
    assert!(engine.fading(0, 0));
    assert_eq!(keyed(&engine, 0, 1), Some(60.0));
    assert_eq!(engine.voice(0, 0).map(Voice::transposed), Some(55.0));
}

#[test]
fn a_mono_part_s_legato_takes_the_new_key_s_note() {
    // After a legato the voice's note is the new key's, a per-note pitch of
    // that key reaches it, and under scaling.key = pitch its level moves by
    // the offset's change between the two keys, the other forms keeping the
    // first key's (MATH §2.6).
    let mut part = gliding(false, false, true);
    part.function.portamento_time = value(0.0);
    let pitch = Kind::PerNote {
        notes: Notes::on(0, key(72)),
        keys: 0.25,
    };
    let mut engine = prepared(&[], &[part.clone()]);
    render(
        &mut engine,
        &[(0, on(0, 60, 100.0)), (100, on(0, 72, 100.0)), (200, pitch)],
        201,
    );
    assert_eq!(keyed(&engine, 0, 0), Some(72.0));
    assert_eq!(
        engine.voice(0, 0).and_then(Voice::note).map(|note| note.per_note),
        Some(0.25)
    );
    let operator = &mut part.patch.voice.operators[0];
    operator.output_level = value(60.0);
    operator.break_point = value(40.0);
    operator.right_depth = value(80.0);
    operator.right_curve = keptone_model::voice::Curve::PositiveLinear;
    for choice in 0..3 {
        let mut engine = prepared(&[("scaling.key", Value::Choice(choice))], &[part.clone()]);
        render(&mut engine, &[(0, on(0, 60, 100.0))], 3000);
        let level = |engine: &Engine| {
            let context = engine.context(0).expect("a part");
            let voice = engine.voice(0, 0).expect("a voice");
            voice
                .probe(0, Instant::at(3000), &context)
                .and_then(|probe| probe.level)
                .expect("a level")
        };
        // The legato at the next sample moves the level there by the offset's
        // change alone, against the same sample without it.
        let mut after = engine.clone();
        render(&mut after, &[(3000, on(0, 72, 100.0))], 1);
        let mut still = engine.clone();
        render(&mut still, &[], 1);
        let (moved, kept) = (level(&after), level(&still));
        if choice == 2 {
            let compiled = CompiledPart::new(&part, engine.configuration());
            let operator = &compiled.patch.operators[0];
            let offset = |key: f64| {
                let scaling = level::keyboard_scaling(
                    level::distance(key, operator.break_point),
                    operator.left,
                    operator.right,
                );
                level::offset(operator.output_level, scaling, operator.velocity_sensitivity, 100.0).expect("an offset")
            };
            let change = offset(72.0) - offset(60.0);
            assert!(change > 0.0);
            assert!(
                (moved - kept - change).abs() <= 8.0 * f64::EPSILON * moved.abs().at_least(kept.abs()),
                "{choice}"
            );
        } else {
            assert!((moved - kept).abs() <= STEPS, "{choice}");
        }
    }
}

#[test]
fn a_mono_part_holds_each_key_once_and_takes_a_voice_when_none_is_spare() {
    // A key pressed again is held once, as the last pressed, so that its release
    // releases the voice; pressed with another identifier it is held twice, so
    // that the release of one leaves the other.
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    let note = |id, at| {
        (
            at,
            Kind::NoteOn {
                channel: 0,
                key: key(60),
                velocity: 100.0,
                id,
            },
        )
    };
    let release = Kind::NoteOff {
        notes: Notes {
            id: Some(2),
            ..Notes::on(0, key(60))
        },
    };
    let mut layered = engine.clone();
    render(&mut engine, &[note(None, 0), note(Some(2), 10), (20, release)], 21);
    assert!(!engine.voice(0, 0).expect("a voice").held());
    render(&mut layered, &[note(Some(1), 0), note(Some(2), 10), (20, release)], 21);
    assert!(layered.voice(0, 0).expect("a voice").held());
    // With one voice held by the first part, a mono part's key takes it, the
    // first part's voice fading out.
    let [first, mut second] = two_parts();
    second.function.polyphony = Polyphony::Mono;
    let changes = [("voice.count", Value::Integer(1)), ("voice.steal", Value::Choice(1))];
    let mut engine = prepared(&changes, &[first, second]);
    render(&mut engine, &[(0, on(0, 60, 100.0)), (100, on(1, 64, 100.0))], 101);
    assert!(engine.fading(0, 0) && sounds(&engine, 1, 0) && engine.sounding() == 1);
    assert_eq!(keyed(&engine, 1, 0), Some(64.0));
}

#[test]
fn a_copy_of_an_engine_renders_as_the_engine_does() {
    // A copy keeps the room that the engine took when it was prepared, a mono part's keys and
    // each voice's graph, so that the copy renders as the engine does, from a copy made before
    // any note, under graph.algorithm_scope = voice too, and from one made in the middle of a
    // render.
    let changes = [("voice.count", Value::Integer(3))];
    let events = random_events(&mut Random(99), 8000);
    let scoped = [
        ("voice.count", Value::Integer(3)),
        ("graph.algorithm_scope", Value::Choice(1)),
    ];
    let agree = |copied: &[Vec<f64>; 2], own: &[Vec<f64>; 2], bound: f64| {
        assert_renders(&copied[0], &own[0], bound, "left");
        assert_renders(&copied[1], &own[1], bound, "right");
    };
    let bound = 3.0 * between_renders(&random_parts(), prepared(&changes, &[]).configuration(), 8000);
    for changes in [&changes[..], &scoped[..]] {
        let mut engine = prepared(changes, &random_parts());
        let mut copy = engine.clone();
        let whole = render(&mut engine, &events, 8000);
        agree(&render(&mut copy, &events, 8000), &whole, bound);
    }
    // A glissando's steps while the envelopes decay at the rates' key.
    let mut part = gliding(false, true, true);
    for operator in &mut part.patch.voice.operators {
        operator.envelope.rates = [value(99.0), value(30.0), value(30.0), value(30.0)];
        operator.envelope.levels = [value(99.0), value(50.0), value(50.0), value(0.0)];
        operator.rate_scaling = value(7.0);
    }
    let mut engine = prepared(&[], &[part.clone()]);
    let mut copy = engine.clone();
    let steps = [(0, on(0, 60, 100.0)), (100, on(0, 72, 100.0))];
    let whole = render(&mut engine, &steps, 8000);
    let alone = between_renders(&[part], engine.configuration(), 8000);
    agree(&render(&mut copy, &steps, 8000), &whole, alone);
    let mut engine = prepared(&changes, &random_parts());
    let whole = render(&mut engine, &events, 8000);
    let mut engine = prepared(&changes, &random_parts());
    let first = render(&mut engine, &events, 4000);
    let mut copy = engine.clone();
    let rest = render(&mut engine, &events, 4000);
    agree(&render(&mut copy, &events, 4000), &rest, bound);
    assert_renders(
        &[&first[0][..], &rest[0][..]].concat(),
        &whole[0],
        bound,
        "in two blocks",
    );
}

/// A glissando's key heard at a sample, taken there from where it is, toward
/// a target.
fn stepped(glissando: &Glissando, at: u64, to: f64) -> f64 {
    let mut glissando = *glissando;
    glissando.advance(Instant::at(at));
    12.0_f64.mul_add(glissando.offset() / 12.0, to)
}

/// A glissando from one key to another, as a part at TIME 50 starts it at a
/// sample.
fn glissando(from: f64, to: f64, start: u64) -> Glissando {
    let speed = portamento::speed(50.0).expect("a speed");
    Glissando::new(Instant::at(start), from - to, speed, RATE)
}

/// A glissando taken to a sample and moved there from one target to
/// another, its progress kept.
fn retargeted(glissando: &Glissando, at: u64, from: f64, to: f64) -> Glissando {
    let mut glissando = *glissando;
    glissando.advance(Instant::at(at));
    glissando.retarget(Instant::at(at), from - to, Place::from(from));
    glissando
}

/// The sample midway between a glissando's k-th change of its key heard and
/// its next, where its glide lies half a key beyond its key heard.
fn between(glissando: &Glissando, k: usize) -> u64 {
    let mut glissando = *glissando;
    for _ in 1..k {
        glissando.next();
    }
    let before = glissando.end().expect("a step").sample();
    glissando.next();
    let after = glissando.end().expect("a step").sample();
    before.midpoint(after)
}

/// Renders with events up to every 97th sample of a range and asserts that
/// the voice in a part's slot sounds there the key heard of a glissando
/// toward a target, and that one started afresh from the key heard at the
/// range's start would differ at some of them.
fn steps(
    engine: &mut Engine,
    events: &[(u64, Kind)],
    (from, to): (u64, u64),
    (expected, target): (&Glissando, f64),
    afresh: &Glissando,
) {
    let mut differs = false;
    for at in (from..to).step_by(97) {
        if engine.sample() <= at {
            let count = at + 1 - engine.sample();
            render(engine, events, count);
        }
        let key = stepped(expected, at, target);
        let actual = heard(engine, 0, 0, at).expect("a voice");
        assert!((actual - key).abs() <= KEYS, "sample {at}: {actual} against {key}");
        differs |= (stepped(afresh, at, target) - key).abs() > 0.5;
    }
    assert!(differs, "a glissando afresh would sound the same");
}

#[test]
fn a_glissando_keeps_its_progress_toward_a_new_target() {
    // Under follow, A's voice, released, starts a glissando from 55 toward
    // B's 60; C's key-on in the middle of it moves its target to 67, its
    // glide between keys and its key heard kept; and D, which takes A's slot
    // among three, goes on from that glissando toward 72 (MATH §7.3).
    let three = [("voice.count", Value::Integer(3))];
    let mut engine = prepared(&three, &[gliding(true, true, false)]);
    let first = glissando(55.0, 60.0, 30);
    let c = between(&first, 2);
    let second = retargeted(&first, c, 60.0, 67.0);
    let d = between(&second, 3);
    let third = retargeted(&second, d, 67.0, 72.0);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 55, 100.0)),
        (20, off(0, 55)),
        (30, on(0, 60, 100.0)),
        (c, on(0, 67, 100.0)),
        (d, on(0, 72, 100.0)),
    ];
    let afresh = glissando(stepped(&first, c, 60.0), 67.0, c);
    steps(&mut engine, &events, (c, d), (&second, 67.0), &afresh);
    assert!(!sounds(&engine, 0, 0));
    let afresh = glissando(stepped(&second, d, 67.0), 72.0, d);
    steps(&mut engine, &events, (d, d + 4000), (&third, 72.0), &afresh);
    assert_eq!(keyed(&engine, 0, 0), Some(72.0));
    assert!(sounds(&engine, 0, 0) && sounds(&engine, 0, 1) && sounds(&engine, 0, 2));
    // A mono part's legato in the middle of a glissando keeps it as well.
    let mut engine = prepared(&[], &[gliding(false, true, true)]);
    let first = glissando(60.0, 67.0, 100);
    let c = between(&first, 3);
    let second = retargeted(&first, c, 67.0, 72.0);
    let events = [(0, on(0, 60, 100.0)), (100, on(0, 67, 100.0)), (c, on(0, 72, 100.0))];
    let afresh = glissando(stepped(&first, c, 67.0), 72.0, c);
    steps(&mut engine, &events, (c, c + 4000), (&second, 72.0), &afresh);
}

#[test]
fn a_mono_part_s_equal_keys_follow_the_dx7_s_comparisons() {
    // Equal keys come from different channels. A second key at the first's
    // sets the direction up, so that 59 does not sound, 61 does and another
    // channel's 61 does too; when that 61 is released the first sounds again,
    // and when it is released the later of the two 60s, as their per-note
    // pitches show. Down, a key at the sounding one does not sound, and when
    // 55 is released the earlier of the two 60s sounds (MATH §7.3).
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    let per_note = |channel, number, keys| Kind::PerNote {
        notes: Notes::on(channel, key(number)),
        keys,
    };
    let note = |engine: &Engine| {
        let voice = engine.voice(0, 0).expect("a voice");
        (voice.transposed(), voice.note().map(|note| note.per_note))
    };
    let mut host = Host::default();
    let steps = [
        (on(0, 60, 100.0), (60.0, Some(0.0))),
        (per_note(0, 60, 0.25), (60.0, Some(0.25))),
        (on(1, 60, 100.0), (60.0, Some(0.0))),
        (per_note(1, 60, 0.5), (60.0, Some(0.5))),
        (on(0, 59, 100.0), (60.0, Some(0.5))),
        (on(1, 61, 100.0), (61.0, Some(0.0))),
        (per_note(1, 61, 0.75), (61.0, Some(0.75))),
        (on(0, 61, 100.0), (61.0, Some(0.0))),
        (off(0, 61), (61.0, Some(0.75))),
        (off(1, 61), (60.0, Some(0.5))),
    ];
    for (step, &(kind, expected)) in (0_u64..).zip(&steps) {
        host.render(&mut engine, (&[(10 * step, kind)], &[]), &mut [], 10);
        assert_eq!(note(&engine), expected, "step {step}");
    }
    let mut engine = prepared(&[], &[gliding(false, false, true)]);
    let mut host = Host::default();
    let steps = [
        (on(0, 64, 100.0), (64.0, Some(0.0))),
        (on(0, 60, 100.0), (60.0, Some(0.0))),
        (on(1, 60, 100.0), (60.0, Some(0.0))),
        (per_note(0, 60, 0.25), (60.0, Some(0.25))),
        (per_note(1, 60, 0.5), (60.0, Some(0.25))),
        (on(0, 55, 100.0), (55.0, Some(0.0))),
        (off(0, 55), (60.0, Some(0.25))),
        (off(0, 60), (60.0, Some(0.5))),
    ];
    for (step, &(kind, expected)) in (0_u64..).zip(&steps) {
        host.render(&mut engine, (&[(10 * step, kind)], &[]), &mut [], 10);
        assert_eq!(note(&engine), expected, "step {step}");
    }
}

#[test]
fn a_mono_part_whose_voice_another_part_takes_has_no_key_sounding() {
    // A mono part holds 60 and 64, which sounds; the other part takes its
    // voice. A release of a key that the part does not hold does nothing, and
    // 62, pressed once the fade is over, sounds, though it lies below 64,
    // taking the other part's voice in turn. Or, instead, the release of 60
    // makes 64 sound again, with the per-note pitch that it was given while it
    // did not sound; or 62 pressed while the voice fades out sounds in another
    // slot.
    let [first, mut second] = two_parts();
    second.function.polyphony = Polyphony::Mono;
    let changes = [("voice.count", Value::Integer(1)), ("voice.steal", Value::Choice(1))];
    let pitch = Kind::PerNote {
        notes: Notes::on(1, key(64)),
        keys: 0.5,
    };
    let events = [
        (0, on(1, 60, 100.0)),
        (10, on(1, 64, 100.0)),
        (100, on(0, 50, 100.0)),
        (120, on(1, 62, 100.0)),
        (150, pitch),
        (300, off(1, 72)),
    ];
    let mut engine = prepared(&changes, &[first.clone(), second.clone()]);
    let mut host = Host::default();
    let mut during = engine.clone();
    render(&mut during, &events[..4], 121);
    assert_eq!(keyed(&during, 1, 1), Some(62.0));
    assert!(during.fading(1, 0) && sounds(&during, 1, 1) && during.fading(0, 0) && during.sounding() == 1);
    let events = [events[0], events[1], events[2], events[4], events[5]];
    host.render(&mut engine, (&events, &[]), &mut [], 301);
    assert!(sounds(&engine, 0, 0) && !engine.fading(0, 0));
    assert!(!sounds(&engine, 1, 0) && engine.sounding() == 1);
    let mut again = engine.clone();
    render(&mut engine, &[(301, on(1, 62, 100.0))], 1);
    assert_eq!(keyed(&engine, 1, 0), Some(62.0));
    assert!(sounds(&engine, 1, 0) && engine.fading(0, 0) && engine.sounding() == 1);
    host.render(&mut again, (&[(301, off(1, 60))], &[]), &mut [], 1);
    let voice = again.voice(1, 0).expect("a voice");
    assert_eq!(voice.note().map(|note| (note.key, note.per_note)), Some((64.0, 0.5)));
    assert!(sounds(&again, 1, 0) && again.fading(0, 0));
    // And so where the voice had gone to the next slot before, at a choke.
    let choke = Kind::Choke {
        notes: Notes::on(1, key(55)),
    };
    let events = [
        (0, on(1, 55, 100.0)),
        (5, choke),
        (5, on(1, 60, 100.0)),
        (10, on(1, 64, 100.0)),
        (100, on(0, 50, 100.0)),
        (301, off(1, 60)),
    ];
    let mut engine = prepared(&changes, &[first, second]);
    render(&mut engine, &events, 301);
    assert!(!sounds(&engine, 1, 1) && sounds(&engine, 0, 0));
    render(&mut engine, &events[5..], 1);
    assert_eq!(keyed(&engine, 1, 1), Some(64.0));
    assert!(sounds(&engine, 1, 1) && engine.sounding() == 1);
}

#[test]
fn a_mono_part_s_key_glides_from_the_voice_that_fades_out() {
    // Under full time a key pressed with none held glides from the voice's last pitch, though that voice was choked
    // at the same sample and the key sounds in the next slot. A legato after it goes on there, and once that has been
    // choked in turn the next key goes on to the slot after it.
    let choke = Kind::Choke { notes: Notes::ALL };
    let mut engine = prepared(&[], &[gliding(true, false, true)]);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 60, 100.0)),
        (500, choke),
        (500, on(0, 67, 100.0)),
    ];
    render(&mut engine, &events, 501);
    assert!(engine.fading(0, 0) && sounds(&engine, 0, 1) && engine.sounding() == 1);
    glides(&mut engine.clone(), 1, (60.0, 67.0), 500, Some(Unit::Octaves));
    render(&mut engine, &[(600, on(0, 72, 100.0))], 100);
    assert!(keyed(&engine, 0, 1) == Some(72.0) && engine.sounding() == 1);
    render(&mut engine, &[], 199);
    let from = heard(&engine, 0, 1, 800).expect("a voice");
    render(&mut engine, &[(800, choke), (800, on(0, 55, 100.0))], 1);
    assert!(engine.fading(0, 1) && keyed(&engine, 0, 2) == Some(55.0) && engine.sounding() == 1);
    glides(&mut engine.clone(), 2, (from, 55.0), 800, Some(Unit::Octaves));
    // A release reaches the voice where it is, and the next key finds it there.
    let held = |engine: &Engine| engine.voice(0, 2).expect("a voice").held();
    assert!(held(&engine));
    render(&mut engine, &[(900, off(0, 55))], 100);
    assert!(!held(&engine));
    render(&mut engine, &[(2000, on(0, 57, 100.0))], 1100);
    assert!(held(&engine));
    assert!(keyed(&engine, 0, 2) == Some(57.0) && engine.sounding() == 1);
    let mut other = engine.clone();
    render(&mut other, &[(2001, on(0, 62, 100.0))], 1);
    assert_eq!(keyed(&other, 0, 2), Some(62.0));
    // A part that has played poly since, and an engine that is reset, begin in the first slot again.
    let mut patches = [false, true].map(|mono| compiled(&engine, &gliding(true, false, mono)));
    let mut turned = engine.clone();
    let events = [(2001, patch(0, 0)), (2001, patch(0, 1)), (2001, on(0, 59, 100.0))];
    patched(&mut turned, &events, &mut patches, 1);
    assert_eq!((keyed(&turned, 0, 0), keyed(&turned, 0, 2)), (Some(59.0), Some(57.0)));
    engine.reset();
    render(&mut engine, &[(0, on(0, 59, 100.0))], 1);
    assert_eq!(keyed(&engine, 0, 0), Some(59.0));
}

#[test]
fn glides_run_between_keys_after_transposition() {
    // Under a note shift of 12, retain glides from the previous key-on's key
    // after transposition, follow from where a voice's glide has left it, and
    // a mono legato from the sounding key's (MATH §2.2, §7.3).
    let shifted = |follow, mono| {
        let mut part = gliding(follow, false, mono);
        part.note_shift = NoteShift::new(12.0).expect("a shift");
        part
    };
    let mut engine = prepared(&[], &[shifted(false, false)]);
    render(
        &mut engine,
        &[(0, foot(0, true)), (10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))],
        101,
    );
    glides(&mut engine, 1, (72.0, 79.0), 100, Some(Unit::Octaves));
    let mut engine = prepared(&[], &[shifted(true, false)]);
    let events = [
        (0, foot(0, true)),
        (10, on(0, 55, 100.0)),
        (20, off(0, 55)),
        (100, on(0, 60, 100.0)),
    ];
    render(&mut engine, &events, 101);
    assert_eq!(engine.voice(0, 0).map(Voice::transposed), Some(72.0));
    glides(&mut engine, 0, (67.0, 72.0), 100, Some(Unit::Octaves));
    let mut engine = prepared(&[], &[shifted(false, true)]);
    render(&mut engine, &[(10, on(0, 60, 100.0)), (100, on(0, 67, 100.0))], 101);
    glides(&mut engine, 0, (72.0, 79.0), 100, Some(Unit::Octaves));
}

/// A part compiled in an engine's configuration.
fn compiled(engine: &Engine, part: &Part) -> CompiledPart {
    CompiledPart::new(part, engine.configuration())
}

/// A part's new compiled patch, the one at an index of those given.
const fn patch(part: usize, index: usize) -> Kind {
    Kind::Patch { part, index }
}

#[test]
fn a_patch_event_exchanges_a_part_s_compiled_patch() {
    // The part plays the new compiled part from the event's sample, and the one
    // that it played goes back in its place; an index or a part beyond those
    // there are changes nothing.
    let mut engine = prepared(&[], &[]);
    let initial = compiled(&engine, &Part::initial(true));
    let mut changed = Part::initial(true);
    changed.patch.voice.operators[0].output_level = value(70.0);
    changed.note_shift = NoteShift::new(5.0).expect("a shift");
    let new = compiled(&engine, &changed);
    let mut patches = [new.clone()];
    let events = [(100, patch(0, 0)), (100, patch(0, 1)), (100, patch(2, 0))];
    patched(&mut engine, &events, &mut patches, 101);
    assert_eq!(patches[0], initial);
    let context = engine.context(0).expect("a part");
    assert_eq!(*context.patch, new.patch);
    assert_eq!(context.note_shift, 5.0);
}

#[test]
fn a_change_between_poly_and_mono_releases_the_part_s_voices() {
    // Poly with two keys down, then mono: both voices released at the change;
    // the release of a key held through it does nothing; a key pressed after
    // it sounds in the first slot, starting its envelopes, and the next is a
    // legato. Then poly again: the mono voice released and its keys forgotten,
    // so that their releases do nothing and a new key takes a voice as a poly
    // part's does.
    let mut engine = prepared(&[], &[]);
    let mut mono = Part::initial(true);
    mono.function.polyphony = Polyphony::Mono;
    let mut patches = [compiled(&engine, &mono)];
    let stage = |engine: &Engine, slot| engine.voice(0, slot).and_then(|voice| voice.stage(0));
    let events = [(0, on(0, 60, 100.0)), (10, on(0, 64, 100.0)), (1000, patch(0, 0))];
    patched(&mut engine, &events, &mut patches, 1001);
    assert_eq!(stage(&engine, 0), Some(Stage::Segment(3)));
    assert_eq!(stage(&engine, 1), Some(Stage::Segment(3)));
    patched(
        &mut engine,
        &[(1001, off(0, 60)), (1100, on(0, 67, 100.0))],
        &mut patches,
        100,
    );
    assert_eq!(stage(&engine, 0), Some(Stage::Segment(0)));
    assert_eq!(keyed(&engine, 0, 0), Some(67.0));
    patched(&mut engine, &[(1200, on(0, 70, 100.0))], &mut patches, 100);
    assert_eq!(engine.voice(0, 0).map(Voice::transposed), Some(70.0));
    assert_ne!(stage(&engine, 0), Some(Stage::Segment(0)));
    let events = [
        (2000, patch(0, 0)),
        (2001, off(0, 70)),
        (2002, off(0, 67)),
        (2100, on(0, 72, 100.0)),
    ];
    patched(&mut engine, &events, &mut patches, 1000);
    assert_eq!(stage(&engine, 0), Some(Stage::Segment(3)));
    assert_eq!(keyed(&engine, 0, 1), Some(72.0));
    assert!(sounds(&engine, 0, 1) && engine.voice(0, 1).is_some_and(Voice::held));
    // Mono again: a key's release with none other held releases its voice, no
    // key of before the changes held still.
    let events = [(3000, patch(0, 0)), (3100, on(0, 60, 100.0)), (3200, off(0, 60))];
    let count = 3201 - engine.sample();
    patched(&mut engine, &events, &mut patches, count);
    assert_eq!(keyed(&engine, 0, 0), Some(60.0));
    assert_eq!(stage(&engine, 0), Some(Stage::Segment(3)));
}

#[test]
fn a_patch_change_carries_the_part_s_parameters_and_function_data() {
    // A bend range of 12, a note shift of 5, the lowest key 62 and the LFO at
    // speed 70 with DELAY 30, at sample 1000 in the middle of DELAY 20's
    // delay: the bend from its position at the new range at once, the held
    // note's k′ moved at once, a key below 62 taken no more while the held
    // note's release still reaches it, and the part's LFO against one changed
    // so apart.
    let mut delayed = Part::initial(true);
    delayed.patch.voice.lfo.delay = value(20.0);
    let mut engine = prepared(&[], &[delayed.clone()]);
    let mut part = delayed.clone();
    part.function.pitch_bend_range = value(12.0);
    part.note_shift = NoteShift::new(5.0).expect("a shift");
    part.lowest_key = Index::new(62).expect("a key");
    part.patch.voice.lfo.speed = value(70.0);
    part.patch.voice.lfo.delay = value(30.0);
    let mut patches = [compiled(&engine, &part)];
    let bend = Kind::Bend {
        to: To::Channel(0),
        position: 1.0,
    };
    let events = [(10, on(0, 60, 100.0)), (20, bend), (1000, patch(0, 0))];
    patched(&mut engine, &events, &mut patches, 1001);
    let context = engine.context(0).expect("a part");
    assert!((context.bend - control::bend(1.0, 12.0, 0.0)).abs() <= KEYS);
    assert_eq!(engine.voice(0, 0).map(Voice::transposed), Some(65.0));
    patched(
        &mut engine,
        &[(1100, on(0, 61, 100.0)), (1200, off(0, 60))],
        &mut patches,
        300,
    );
    assert_eq!(keyed(&engine, 0, 1), None);
    assert_eq!(
        engine.voice(0, 0).and_then(|voice| voice.stage(0)),
        Some(Stage::Segment(3))
    );
    let initial = compiled(&engine, &delayed);
    let streams = Streams::of(engine.configuration().lfo_seed, 0);
    let numbers = (initial.patch.lfo.speed, initial.patch.lfo.delay);
    let mut lfo = Lfo::new(Instant::at(0), numbers, CLOCK, streams.part, 0);
    lfo.key_on(Instant::at(10), initial.patch.lfo.sync);
    lfo.set_speed(Instant::at(1000), 70.0, Pace::AT_ONCE);
    lfo.set_delay(Instant::at(1000), 30.0, Pace::AT_ONCE);
    let part_lfo = engine.context(0).expect("a part").lfo;
    for n in [1000, 1001, 1300, 5000, 20_000] {
        let at = Instant::at(n);
        // The phase within 3u and some u² of the turns it has made, the fade
        // within some u of 1.
        let turns = (part_lfo.turns(at) - lfo.turns(at)).abs();
        assert!(turns.at_most(1.0 - turns) <= 8.0 * f64::EPSILON, "sample {n}");
        let fades = (part_lfo.fade(at) - lfo.fade(at)).abs();
        assert!(fades <= 64.0 * f64::EPSILON, "sample {n}");
    }
}

/// Renders up to each sample of a list and asserts that the voice in a part's
/// slot is heard there at the key that a function gives.
fn hears(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    (slot, samples): (usize, &[u64]),
    expected: impl Fn(u64) -> f64,
) {
    for &n in samples {
        if engine.sample() <= n {
            let count = n + 1 - engine.sample();
            patched(engine, events, patches, count);
        }
        assert_eq!(heard(engine, 0, slot, n), Some(expected(n)), "sample {n}");
    }
}

#[test]
fn a_patch_change_retimes_a_glide() {
    // A retaining glide from 60 to 67 at TIME 50 from sample 100: at 1000 TIME
    // 80 re-anchors it there at its speed; at 1500 a change that leaves the
    // portamento leaves the glide; at 2000 TIME 0 takes it to its target at
    // once.
    let speed = |time| portamento::speed(time).expect("a speed");
    let timed = |time: f64, glissando: bool| {
        let mut part = gliding(false, glissando, false);
        part.function.portamento_time = value(time);
        part
    };
    let mut louder = timed(80.0, false);
    louder.patch.voice.operators[0].output_level = value(70.0);
    let mut engine = prepared(&[], &[gliding(false, false, false)]);
    let mut patches = [
        compiled(&engine, &timed(80.0, false)),
        compiled(&engine, &timed(0.0, false)),
        compiled(&engine, &louder),
    ];
    let events = [
        (0, foot(0, true)),
        (10, on(0, 60, 100.0)),
        (100, on(0, 67, 100.0)),
        (1000, patch(0, 0)),
        (1500, patch(0, 2)),
        (2000, patch(0, 1)),
    ];
    let mut glide = Glide::new(Instant::at(100), -7.0 / 12.0, speed(50.0), Unit::Octaves, RATE);
    glide.set_speed(Instant::at(1000), speed(80.0), RATE);
    let along = |n: u64| 12.0_f64.mul_add(glide.offset(Instant::at(n)), 67.0);
    hears(
        &mut engine,
        (&events, &mut patches),
        (1, &[1000, 1001, 1499, 1500, 1999]),
        along,
    );
    hears(&mut engine, (&events, &mut patches), (1, &[2000, 2500]), |_| 67.0);
    // The glissando turned on at 1000 starts its glide and its key at the
    // pitch there; TIME 80 at 1500 keeps its progress at the new speed; turned
    // off at 2000, its glide starts at the key heard.
    let mut engine = prepared(&[], &[gliding(false, false, false)]);
    let mut patches = [
        compiled(&engine, &timed(50.0, true)),
        compiled(&engine, &timed(80.0, true)),
    ];
    let events = [
        (0, foot(0, true)),
        (10, on(0, 60, 100.0)),
        (100, on(0, 67, 100.0)),
        (1000, patch(0, 0)),
        (1500, patch(0, 1)),
        (2000, patch(0, 0)),
    ];
    let glide = Glide::new(Instant::at(100), -7.0 / 12.0, speed(50.0), Unit::Octaves, RATE);
    let mut glissando = Glissando::new(
        Instant::at(1000),
        12.0 * glide.offset(Instant::at(1000)),
        speed(50.0),
        RATE,
    );
    let stepped = |glissando: &Glissando, n: u64| 12.0_f64.mul_add(glissando.offset_at(Instant::at(n)) / 12.0, 67.0);
    hears(&mut engine, (&events, &mut patches), (1, &[1000, 1300, 1499]), |n| {
        stepped(&glissando, n)
    });
    glissando.advance(Instant::at(1500));
    glissando.set_speed(Instant::at(1500), speed(80.0), RATE, Place::from(67.0));
    hears(&mut engine, (&events, &mut patches), (1, &[1500, 1700, 1999]), |n| {
        stepped(&glissando, n)
    });
    glissando.advance(Instant::at(2000));
    let after = Glide::new(
        Instant::at(2000),
        glissando.offset() / 12.0,
        speed(50.0),
        Unit::Octaves,
        RATE,
    );
    hears(&mut engine, (&events, &mut patches), (1, &[2000, 2400, 3000]), |n| {
        12.0_f64.mul_add(after.offset(Instant::at(n)), 67.0)
    });
}

/// VOICE INIT with every operator audible at OL 80, an algorithm and a
/// feedback.
fn audible(algorithm: u8, feedback: f64) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    for operator in &mut voice.operators {
        operator.output_level = value(80.0);
    }
    voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
    voice.feedback = value(feedback);
    part
}

#[test]
fn a_loop_below_a_silent_carrier_is_not_heard() {
    // Algorithm 2, whose OP1 is silent and alone hears OP2, some 16 kHz fast: whatever FB OP2 hears
    // itself by, the output is that of the other stack.
    let part = |fb: f64| {
        let mut part = audible(2, fb);
        let [first, second, ..] = &mut part.patch.voice.operators;
        first.output_level = value(0.0);
        (second.output_level, second.coarse) = (value(99.0), value(31.0));
        part
    };
    let events = [(0, on(0, 72, 100.0))];
    let samples = 2400;
    let mut engine = prepared(&[], &[part(0.0)]);
    let [still, _] = render(&mut engine, &events, samples);
    assert!(still.iter().any(|x| x.abs() > 0.1));
    // What the roundings of the stack that is heard come to.
    let bound = between_renders(&[part(0.0)], engine.configuration(), samples);
    for fb in [4.0, 5.0, 6.0, 7.0] {
        let [heard, _] = render(&mut prepared(&[], &[part(fb)]), &events, samples);
        assert_renders(&heard, &still, bound, &format!("FB {fb}"));
    }
}

#[test]
fn a_sounding_voice_keeps_its_graph_under_the_voice_scope() {
    // Under output.carrier_normalization = count, algorithm 1 at FB 6, whose
    // self-loop is delay-free and keeps no state, two
    // carriers, changed at sample 1000 while a note sounds to algorithm 5 at FB
    // 4, three carriers, its self-loop on OP6 as algorithm 1's, or at FB 6.5,
    // whose loop gain of 0.91 lags and stays below 1, to algorithm
    // 6, its loop from OP5 back to OP6. Under graph.algorithm_scope = voice the
    // note goes on as it was, its state kept, and
    // the next note, in a voice that has had none, plays the new
    // graph as a part that had it from the start; under patch the note takes
    // the new graph at once, and the κ of the self-loop that it keeps where
    // `control.glide_s` is 0.
    let events = [
        (10, on(0, 60, 100.0)),
        (1000, patch(0, 0)),
        (3000, off(0, 60)),
        (6000, on(0, 64, 100.0)),
    ];
    let quiet: Vec<(u64, Kind)> = events
        .iter()
        .copied()
        .filter(|(_, kind)| !matches!(kind, Kind::Patch { .. } | Kind::Values { .. }))
        .collect();
    let samples = 9000;
    for (scope, algorithm, fb) in [(1, 5, 6.0), (1, 6, 6.5), (0, 5, 6.0)] {
        let changes = [
            ("graph.algorithm_scope", Value::Choice(scope)),
            ("output.carrier_normalization", Value::Choice(1)),
            ("control.glide_s", Value::Number(0.0)),
        ];
        let mut engine = prepared(&changes, &[audible(1, fb)]);
        let mut patches = [compiled(&engine, &audible(algorithm, 4.0))];
        let [x, _] = patched(&mut engine, &events, &mut patches, samples);
        let [kept, _] = render(&mut prepared(&changes, &[audible(1, fb)]), &quiet, samples);
        let [new, _] = render(&mut prepared(&changes, &[audible(algorithm, 4.0)]), &quiet, samples);
        let played = [audible(1, fb), audible(algorithm, 4.0)];
        let bound = between_renders(&played, engine.configuration(), samples);
        assert!(differ(&kept[1000..3000], &new[1000..3000], 0.01));
        match (scope, algorithm) {
            (1, 5) => {
                assert_renders(&x[1000..6000], &kept[1000..6000], bound, "the graph kept");
                assert_renders(&x[6000..9000], &new[6000..9000], bound, "the next note's");
            }
            (1, _) => assert_renders(&x[1000..6000], &kept[1000..6000], bound, "the state kept"),
            _ => {
                let from = whole(&engine, 1000);
                assert_renders(&x[from..9000], &new[from..9000], bound, "the new graph");
            }
        }
    }
    // A note kept on its graph ends when that graph's carriers end: OP5, a
    // carrier of algorithm 5 alone, falls slowly after the key-off.
    let changes = [("graph.algorithm_scope", Value::Choice(1))];
    let slow = |algorithm| {
        let mut part = audible(algorithm, 7.0);
        part.patch.voice.operators[4].envelope.rates[3] = value(20.0);
        part
    };
    let mut engine = prepared(&changes, &[slow(1)]);
    let mut patches = [compiled(&engine, &slow(5))];
    let mut unchanged = prepared(&changes, &[slow(1)]);
    patched(&mut engine, &events[..3], &mut patches, 3001);
    render(&mut unchanged, &quiet[..2], 3001);
    for n in (3001..6000).step_by(100) {
        patched(&mut engine, &[], &mut patches, 100);
        render(&mut unchanged, &[], 100);
        assert_eq!(sounds(&engine, 0, 0), sounds(&unchanged, 0, 0), "sample {n}");
    }
    assert!(!sounds(&engine, 0, 0));
}

/// The factors of a graph's edges (MATH §8.2) go with the graph: under `graph.algorithm_scope = voice` a note keeps those
/// that it started with while its part's become others at sample 1000, and the next note has the new ones; under patch
/// the note takes them at once where `control.glide_s` is 0. A note whose part keeps its factors sounds alike under
/// both, each edge by its own factor and not by that of the edge the other way.
#[test]
fn a_sounding_voice_keeps_its_edges_factors_under_the_voice_scope() {
    let events = [
        (10, on(0, 60, 100.0)),
        (1000, patch(0, 0)),
        (3000, off(0, 60)),
        (6000, on(0, 64, 100.0)),
    ];
    let quiet = [events[0], events[2], events[3]];
    let samples = 9000;
    let of = |factors: [f64; 4]| {
        // Algorithm 1, in which OP2 modulates OP1 and OP5 OP4, and none of them the other way.
        let mut part = audible(1, 6.0);
        for (edge, factor) in [(1, 0), (0, 1), (4, 3), (3, 4)].into_iter().zip(factors) {
            assert!(part.patch.factors.set(edge, factor));
        }
        part
    };
    let parts = [of([0.5, -0.25, 0.7, 0.2]), of([-0.9, 0.3, 0.4, 0.8])];
    let renders = [1, 0].map(|scope| {
        let changes = [
            ("graph.algorithm_scope", Value::Choice(scope)),
            ("control.glide_s", Value::Number(0.0)),
        ];
        let mut engine = prepared(&changes, &parts[..1]);
        let mut patches = [compiled(&engine, &parts[1])];
        let [heard, _] = patched(&mut engine, &events, &mut patches, samples);
        let [old, new] = [0, 1].map(|n| {
            let [out, _] = render(&mut prepared(&changes, &parts[n..=n]), &quiet, samples);
            out
        });
        let bound = between_renders(&parts, engine.configuration(), samples);
        assert!(differ(&old[1000..3000], &new[1000..3000], 0.01));
        if scope == 1 {
            assert_renders(&heard[..6000], &old[..6000], bound, "the factors kept");
            assert_renders(&heard[6000..], &new[6000..], bound, "the next note's");
        } else {
            let from = whole(&engine, 1000);
            assert_renders(&heard[from..], &new[from..], bound, "the new factors");
        }
        (old, bound)
    });
    let [(kept, _), (taken, bound)] = renders;
    assert_renders(&kept, &taken, bound, "both scopes");
}

/// A graph that comes while a note sounds takes panels of its own, also where those of the graph before did for
/// quanta to come: algorithm 1, whose stack of four asks for many times the nodes that the stacks of three of
/// algorithm 3 do.
#[test]
fn a_graph_that_comes_under_a_note_takes_its_own_panels() {
    let events = [(10, on(0, 42, 100.0)), (1100, patch(0, 0))];
    let samples = 2000;
    let parts = [3, 1].map(|algorithm| {
        let mut part = audible(algorithm, 0.0);
        for operator in &mut part.patch.voice.operators {
            operator.output_level = value(94.0);
        }
        part
    });
    let mut engine = prepared(&[], &parts[..1]);
    let mut patches = [compiled(&engine, &parts[1])];
    let [heard, _] = patched(&mut engine, &events, &mut patches, samples);
    let [old, new] = [0, 1].map(|n| {
        let [out, _] = render(&mut prepared(&[], &parts[n..=n]), &events[..1], samples);
        out
    });
    let bound = between_renders(&parts, engine.configuration(), samples);
    let from = whole(&engine, 1100);
    assert_renders(&heard[from..], &new[from..], bound, "the new graph");
    assert!(differ(&old[from..], &new[from..], 0.1));
}

/// What did for a stretch of a voice at rest does for the next one, but not where an edge carries more of its operator's
/// output than there, nor where that moves. The same is played with the level of an operator moving that nothing hears, by
/// which no stretch is as the one before it was.
#[test]
fn a_voice_at_rest_looks_again_where_an_edge_carries_something_else() {
    // OP2 modulates OP1, the only carrier, and OP3's edge lets nothing through.
    let of = |factor: f64, level: f64| {
        let mut part = audible(18, 0.0);
        for (k, operator) in part.patch.voice.operators.iter_mut().enumerate() {
            (operator.envelope.rates, operator.envelope.levels) = ([value(99.0); 4], [value(99.0); 4]);
            operator.output_level = value([99.0, 99.0, level, 0.0, 0.0, 0.0][k]);
            // 1 kHz, and 1.6 kHz of what modulates it.
            (operator.mode, operator.coarse, operator.fine) = (Mode::Fixed, value(3.0), value([0.0, 20.0][k % 2]));
        }
        for (edge, factor) in [((1, 0), factor), ((2, 0), 0.0)] {
            assert!(part.patch.factors.set(edge, factor));
        }
        part
    };
    let note = Event::at(0, on(0, 60, 100.0));
    let values = Kind::Values { part: 0, index: 0 };
    for (from, to, kind, over) in [
        (0.01, 9.0, patch(0, 0), None),
        // So short a line that none of its panels lasts as long as those before it.
        (0.01, 9.0, values, Some(4.0)),
        (3.0, -3.0, values, Some(4.0)),
    ] {
        let [alone, beside] = [0.0, 99.0].map(|level| {
            let mut engine = prepared(&[], &[of(from, 0.0)]);
            let mut patches = [compiled(&engine, &of(to, level))];
            let change = Event {
                offset: 20_000,
                kind,
                over,
            };
            let (mut left, mut right) = (vec![0.0; 22_000], vec![0.0; 22_000]);
            engine.render(&[note, change], &mut patches, &mut [&mut left, &mut right]);
            left
        });
        assert!(alone[20_000..].iter().any(|x| x.abs() > 0.1), "from {from} to {to}");
        for (n, (a, b)) in alone.iter().zip(&beside).enumerate() {
            assert!((a - b).abs() <= 1e-9, "from {from} to {to}, {n}: {a}, {b}");
        }
    }
}

/// An operator that hears itself with its sign turned over gives half a turn later what it gives else, turned over, and
/// lags as much: if y = g sin 2π(θ + cκY), then −y at θ + ½ is the same for −c. So it is for loop gains far above 1, by
/// an FB below 0 as well, and while a host's line takes an edge's factor through 0, which goes as it does where a line
/// ends at 0 and another begins.
#[test]
fn a_loop_that_is_turned_over_lags_as_much() {
    let samples = 4000;
    for (fb, half) in [(7.0, 20), (7.0, 450), (5.5, 20), (-20.0, 20), (-60.0, 100)] {
        let of = |factor: f64| {
            let mut part = audible(32, fb);
            for operator in &mut part.patch.voice.operators[..5] {
                operator.output_level = value(0.0);
            }
            let own = &mut part.patch.voice.operators[5];
            // 1000 Hz, of which half a period takes 24 samples.
            (own.mode, own.coarse, own.fine, own.detune) = (Mode::Fixed, value(3.0), value(0.0), value(7.0));
            own.output_level = value(99.0);
            (own.envelope.rates, own.envelope.levels) = ([value(99.0); 4], [value(99.0); 4]);
            assert!(part.patch.factors.set((5, 5), factor));
            part
        };
        // From a factor to what it is with its sign turned over, by one line or by two.
        let played = |from: f64, note: u32, halves: bool| {
            let mut engine = prepared(&[], &[of(from)]);
            let mut patches = [0.0, -from].map(|factor| compiled(&engine, &of(factor)));
            let values = |index, offset, over: u32| Event {
                offset,
                kind: Kind::Values { part: 0, index },
                over: Some(f64::from(over)),
            };
            let whole = [values(1, 2000, 2 * half)];
            let halved = [values(0, 2000, half), values(1, 2000 + half, half)];
            let lines = if halves { &halved[..] } else { &whole };
            let events = [&[Event::at(note, on(0, 60, 100.0))], lines].concat();
            let (mut left, mut right) = (vec![0.0; index(samples)], vec![0.0; index(samples)]);
            engine.render(&events, &mut patches, &mut [&mut left, &mut right]);
            left
        };
        let given = played(1.0, 24, false);
        let (turned, halved) = (played(-1.0, 0, false), played(1.0, 24, true));
        assert!(given[1000..].iter().any(|x| x.abs() > 0.1), "FB {fb}");
        for n in 1000..index(samples) {
            let (a, b, c) = (given[n], turned[n], halved[n]);
            assert!((a + b).abs() <= 1e-9, "FB {fb}, {n}: {a}, {b}");
            assert!((a - c).abs() <= 1e-9, "FB {fb}, {n}: {a}, {c}");
        }
    }
}

/// A loop of three operators, of which the first stands still at a phase of 0: where the edge into that one and the edge
/// that leaves it are turned over, it gives the negative of what it gives else and the next one hears the same, so that
/// the voice sounds the same, its loop lagging as much by a loop gain far above 1.
#[test]
fn a_loop_that_is_turned_over_twice_is_the_same() {
    let of = |factor: f64| {
        let mut part = audible(4, 7.0);
        let voice = &mut part.patch.voice;
        for (k, operator) in voice.operators.iter_mut().enumerate() {
            operator.output_level = value([0.0, 0.0, 0.0, 99.0, 90.0, 90.0][k]);
            (operator.envelope.rates, operator.envelope.levels) = ([value(99.0); 4], [value(99.0); 4]);
        }
        // A ratio of 0.
        voice.operators[5].fine = value(-100.0);
        for edge in [(3, 5), (5, 4)] {
            assert!(part.patch.factors.set(edge, factor));
        }
        part
    };
    let [given, turned] = [0.9, -0.9].map(|factor| {
        let mut engine = prepared(&[], &[of(factor)]);
        let (mut left, mut right) = (vec![0.0; 4000], vec![0.0; 4000]);
        engine.render(&[Event::at(0, on(0, 60, 100.0))], &mut [], &mut [&mut left, &mut right]);
        left
    });
    assert!(given.iter().any(|x| x.abs() > 0.1));
    for (n, (a, b)) in given.iter().zip(&turned).enumerate() {
        assert!((a - b).abs() <= 1e-9, "{n}: {a}, {b}");
    }
}

/// An edge that carries more than all of its operator's output is as an operator that is louder by as much, where nobody
/// else hears that one: the gain of this loop passes the onset, from which on it lags, by the edge's factor alone.
#[test]
fn an_edge_of_a_loop_is_as_its_operators_level() {
    let of = |level: f64, factor: f64| {
        let mut part = audible(4, 1.0);
        for (k, operator) in part.patch.voice.operators.iter_mut().enumerate() {
            operator.output_level = value([0.0, 0.0, 0.0, 99.0, level, 85.0][k]);
            (operator.envelope.rates, operator.envelope.levels) = ([value(99.0); 4], [value(99.0); 4]);
        }
        assert!(part.patch.factors.set((4, 3), factor));
        part
    };
    // Eight levels are an octave of gain.
    let louder = 8.0f64.mul_add(keptone_math::log2(1.5), 80.0);
    let [by_level, by_factor, quieter] = [(louder, 1.0), (80.0, 1.5), (80.0, 1.0)].map(|(level, factor)| {
        let mut engine = prepared(&[], &[of(level, factor)]);
        let (mut left, mut right) = (vec![0.0; 4000], vec![0.0; 4000]);
        engine.render(&[Event::at(0, on(0, 60, 100.0))], &mut [], &mut [&mut left, &mut right]);
        left
    });
    assert!(differ(&by_level, &quieter, 0.01));
    for (n, (a, b)) in by_level.iter().zip(&by_factor).enumerate() {
        assert!((a - b).abs() <= 1e-9, "{n}: {a}, {b}");
    }
}

#[test]
fn a_change_that_alters_a_component_starts_its_feedback_anew() {
    // Under feedback.relaxation_onset = −1, where every loop lags: algorithm 1's self-loop on OP6
    // changed at sample 1000 to algorithm 4's loop from OP4 back to OP6, which starts anew, from
    // a Y of 0, and back again at 1300, where OP6's is 0 again and not what it was.
    let changes = [("feedback.relaxation_onset", Value::Number(-1.0))];
    let events = [(10, on(0, 60, 100.0)), (1000, patch(0, 0)), (1300, patch(0, 1))];
    let mut engine = prepared(&changes, &[audible(1, 4.0)]);
    let mut patches = [audible(4, 4.0), audible(1, 4.0)].map(|part| compiled(&engine, &part));
    for (to, before, after) in [(1000, 5, 3), (1300, 3, 5)] {
        let there = Instant::at(to);
        let before_it = to - engine.sample();
        patched(&mut engine, &events, &mut patches, before_it);
        let voice = engine.voice_at(0, 0, there).expect("a voice");
        let lagged = voice.loops().lagged(before).expect("a loop");
        assert!(lagged.abs() > 0.01, "{lagged}");
        patched(&mut engine, &events, &mut patches, 1);
        let voice = engine.voice_at(0, 0, there).expect("a voice");
        assert_eq!(voice.loops().lagged(after), Some(0.0), "at {to}");
    }
}

#[test]
fn a_change_of_fb_from_0_keeps_the_feedback_state() {
    // Under feedback.relaxation_onset = −1, where every loop lags: algorithm 1 at FB
    // 0, whose self-loop on OP6 stays in the graph at κ 0 (MATH §8.1), changed at
    // sample 1000 to FB 7, which alters no component (§8.3), κ being there at once at
    // `control.glide_s` 0: what it feeds back late there is its output, from which that lags.
    let changes = [
        ("feedback.relaxation_onset", Value::Number(-1.0)),
        ("control.glide_s", Value::Number(0.0)),
    ];
    let events = [(10, on(0, 60, 100.0)), (1000, patch(0, 0))];
    let mut engine = prepared(&changes, &[audible(1, 0.0)]);
    let mut patches = [compiled(&engine, &audible(1, 7.0))];
    patched(&mut engine, &events, &mut patches, 1001);
    let there = Instant::at(1000);
    let context = engine.context_of(0, 0).expect("a slot");
    let probe = engine
        .voice_at(0, 0, there)
        .and_then(|voice| voice.probe(5, there, &context));
    let probe = probe.expect("a voice");
    let output = probe.gain * sin2pi(probe.phase);
    assert!(output.abs() > 0.01, "{output}");
    // A hundredth of a sample on, a lag of 1.47 samples has taken it no more than a hundred and
    // fiftieth of the way that is left.
    let soon = Instant::new(1000, 0.01).expect("an instant");
    let voice = engine.voice_at(0, 0, soon).expect("a voice");
    let lagged = voice.loops().lagged(5).expect("a loop that feeds back");
    assert!(
        (lagged - output).abs() <= 4.0 * probe.gain / 146.0,
        "{lagged}, {output}"
    );
}

#[test]
fn a_loop_that_fed_nothing_for_a_while_goes_on_from_its_output() {
    // Two operators that hear themselves, under feedback.relaxation_onset = −1, where every loop lags: the edge of OP2
    // carries nothing from sample 1000 to sample 2000, while OP1 goes on feeding back.
    let changes = [
        ("feedback.relaxation_onset", Value::Number(-1.0)),
        ("control.glide_s", Value::Number(0.0)),
    ];
    let edges = [0, 1].map(|own| Edge {
        from: own,
        to: own,
        kind: EdgeKind::Feedback,
    });
    let graph = Graph::new(6, edges, [0, 1]).expect("a graph");
    let mut engine = prepared(&changes, &[audible(32, 7.0)]);
    let mut patches = [1.0, 0.0, 1.0].map(|factor| {
        let mut part = audible(32, 7.0);
        assert!(part.patch.factors.set((1, 1), factor));
        compiled_with(&part, &graph, engine.configuration())
    });
    let events = [
        (0, patch(0, 0)),
        (10, on(0, 60, 100.0)),
        (1000, patch(0, 1)),
        (2000, patch(0, 2)),
    ];
    patched(&mut engine, &events, &mut patches, 2001);
    let there = Instant::at(2000);
    let context = engine.context_of(0, 0).expect("a slot");
    let probe = engine
        .voice_at(0, 0, there)
        .and_then(|voice| voice.probe(1, there, &context));
    let probe = probe.expect("a voice");
    let output = probe.gain * sin2pi(probe.phase);
    assert!(output.abs() > 0.01, "{output}");
    // A hundredth of a sample on a lag of 1.47 samples has taken it no more than a hundred and fiftieth of the way.
    let soon = Instant::new(2000, 0.01).expect("an instant");
    let voice = engine.voice_at(0, 0, soon).expect("a voice");
    let lagged = voice.loops().lagged(1).expect("a loop that feeds back");
    assert!(
        (lagged - output).abs() <= 4.0 * probe.gain / 146.0,
        "{lagged}, {output}"
    );
}

#[test]
fn loops_whose_feedback_edges_are_others_start_anew() {
    // OP6 modulates OP5, whose output comes back to it, under an onset at which every loop lags: with a second feedback
    // edge at OP6, which goes at sample 1000, or stays there.
    let changes = [
        ("feedback.relaxation_onset", Value::Number(-1.0)),
        ("control.glide_s", Value::Number(0.0)),
    ];
    let edge = |(from, to, kind)| Edge { from, to, kind };
    let edges = [
        (5, 4, EdgeKind::Modulation),
        (4, 5, EdgeKind::Feedback),
        (5, 5, EdgeKind::Feedback),
    ]
    .map(edge);
    let both = Graph::new(6, edges, [4]).expect("a graph");
    let one = Graph::new(6, edges[..2].iter().copied(), [4]).expect("a graph");
    for (next, is_kept) in [(&both, true), (&one, false)] {
        let mut engine = prepared(&changes, &[audible(32, 7.0)]);
        let mut patches = [&both, next].map(|graph| compiled_with(&audible(32, 7.0), graph, engine.configuration()));
        let events = [(0, patch(0, 0)), (10, on(0, 60, 100.0)), (1000, patch(0, 1))];
        patched(&mut engine, &events, &mut patches, 1001);
        let (there, soon) = (Instant::at(1000), Instant::new(1000, 0.01).expect("an instant"));
        let context = engine.context_of(0, 0).expect("a slot");
        let probe = engine
            .voice_at(0, 0, there)
            .and_then(|voice| voice.probe(4, there, &context));
        let gain = probe.expect("a voice").gain;
        let voice = engine.voice_at(0, 0, soon).expect("a voice");
        let lagged = voice.loops().lagged(4).expect("a loop that feeds back");
        // From rest a lag of 1.47 samples has taken it no more than a hundred and fiftieth of the way by then.
        assert!(
            (lagged.abs() <= 4.0 * gain / 146.0) != is_kept,
            "{lagged} of {gain}, {is_kept}"
        );
    }
}

#[test]
fn a_note_that_takes_a_sounding_voice_gives_it_the_part_s_graph() {
    // Under graph.algorithm_scope = voice and an onset of −1, where every loop lags,
    // the sounding voice keeps algorithm 1's self-loop on OP6 through a change to algorithm 4 at
    // sample 1000, and what it keeps, and the key pressed again at 1500 under voice.retrigger =
    // same-voice restarts it with algorithm 4, whose loop from OP4 back to OP6 starts anew; and with algorithm 1 at
    // 2500, whose loop does.
    let changes = [
        ("graph.algorithm_scope", Value::Choice(1)),
        ("feedback.relaxation_onset", Value::Number(-1.0)),
        ("voice.retrigger", Value::Choice(0)),
    ];
    let again = |sample| (sample, on(0, 60, 100.0));
    let events = [
        again(10),
        (1000, patch(0, 0)),
        again(1500),
        (2000, patch(0, 1)),
        again(2500),
    ];
    let mut engine = prepared(&changes, &[audible(1, 4.0)]);
    let mut plain = prepared(&changes, &[audible(1, 4.0)]);
    let mut patches = [audible(4, 4.0), audible(1, 4.0)].map(|part| compiled(&engine, &part));
    let mut sounded = 0;
    for from in (0..1488).step_by(16) {
        patched(&mut engine, &events, &mut patches, 16);
        render(&mut plain, &events[..1], 16);
        let there = Instant::at(from + 16);
        let [kept, expected] =
            [&engine, &plain].map(|engine| engine.voice_at(0, 0, there).and_then(|voice| voice.loops().lagged(5)));
        let (kept, expected) = (kept.expect("a loop"), expected.expect("a loop"));
        assert!((kept - expected).abs() <= 1e-9, "sample {from}: {kept}, not {expected}");
        sounded += u32::from(from > 1000 && kept.abs() > 0.01);
    }
    assert!(sounded > 10, "{sounded}");
    patched(&mut engine, &events, &mut patches, 13);
    let lagged = |engine: &Engine, at: u64, operator: usize| {
        let voice = engine.voice_at(0, 0, Instant::at(at)).expect("a voice");
        voice.loops().lagged(operator).expect("a loop")
    };
    assert_eq!(lagged(&engine, 1500, 3), 0.0);
    patched(&mut engine, &events, &mut patches, 999);
    assert!(lagged(&engine, 2500, 3).abs() > 0.01);
    patched(&mut engine, &events, &mut patches, 1);
    assert_eq!(lagged(&engine, 2500, 5), 0.0);
    assert_eq!(keyed(&engine, 0, 1), None);
}

#[test]
fn a_change_that_alters_nothing_that_a_voice_takes_leaves_it_as_it_was() {
    // A new highest key for the part at sample 1000, during a glide and a
    // pitch envelope that moves, with every operator audible: the render as one
    // without the change.
    let mut part = gliding(false, false, false);
    for operator in &mut part.patch.voice.operators {
        operator.output_level = value(80.0);
    }
    part.patch.voice.pitch_envelope.levels = [value(60.0), value(40.0), value(55.0), value(50.0)];
    part.patch.voice.pitch_envelope.rates = [value(60.0); 4];
    let mut changed = part.clone();
    changed.highest_key = Index::new(120).expect("a key");
    let events = [
        (0, foot(0, true)),
        (10, on(0, 60, 100.0)),
        (100, on(0, 67, 100.0)),
        (1000, patch(0, 0)),
    ];
    let mut engine = prepared(&[], &[part.clone()]);
    let mut patches = [compiled(&engine, &changed)];
    let [x, _] = patched(&mut engine, &events, &mut patches, 8000);
    let [y, _] = render(&mut prepared(&[], &[part.clone()]), &events[..3], 8000);
    // Two notes at once.
    let bound = 2.0 * between_renders(&[part], engine.configuration(), 8000);
    assert_renders(&x, &y, bound, "a change of no effect");
}

#[test]
fn under_keys_a_glissando_turns_on_and_off_in_keys() {
    // Under tuning.modulation = keys the glide runs in keys: a glissando turned
    // on at 1000 starts its glide and its key at the key there, and turned off
    // at 2000 leaves its glide in keys to start at the key heard.
    let speed = portamento::speed(50.0).expect("a speed");
    let keys = [("tuning.modulation", Value::Choice(1))];
    let mut engine = prepared(&keys, &[gliding(false, false, false)]);
    let mut patches = [compiled(&engine, &gliding(false, true, false))];
    let events = [
        (0, foot(0, true)),
        (10, on(0, 60, 100.0)),
        (100, on(0, 67, 100.0)),
        (1000, patch(0, 0)),
        (2000, patch(0, 0)),
    ];
    let glide = Glide::new(Instant::at(100), -7.0, speed, Unit::Keys, RATE);
    let mut glissando = Glissando::new(Instant::at(1000), glide.offset(Instant::at(1000)), speed, RATE);
    let stepped = |glissando: &Glissando, n: u64| 12.0_f64.mul_add(glissando.offset_at(Instant::at(n)) / 12.0, 67.0);
    hears(&mut engine, (&events, &mut patches), (1, &[1000, 1300, 1999]), |n| {
        stepped(&glissando, n)
    });
    glissando.advance(Instant::at(2000));
    let after = Glide::new(Instant::at(2000), glissando.offset(), speed, Unit::Keys, RATE);
    let samples: Vec<u64> = (2000..6000).step_by(37).collect();
    hears(&mut engine, (&events, &mut patches), (1, &samples), |n| {
        12.0_f64.mul_add(after.offset(Instant::at(n)) / 12.0, 67.0)
    });
}

/// Random input remade for one part: every event's channel moved to a
/// channel and a patch event's part to a part, its patch events kept where
/// asked, and what every part takes, the master tune among it, left out.
fn for_part(events: &[(u64, Kind)], channel: u8, part: usize, patches: bool) -> Vec<(u64, Kind)> {
    let to = To::Channel(channel);
    let own = |notes: Notes| Notes {
        channel: Some(channel),
        ..notes
    };
    events
        .iter()
        .filter_map(|&(at, kind)| {
            let kind = match kind {
                Kind::NoteOn { key, velocity, id, .. } => Kind::NoteOn {
                    channel,
                    key,
                    velocity,
                    id,
                },
                Kind::Choke { notes } => Kind::Choke { notes: own(notes) },
                Kind::NoteOff { notes } => Kind::NoteOff { notes: own(notes) },
                Kind::Controller {
                    controller, position, ..
                } => Kind::Controller {
                    to,
                    controller,
                    position,
                },
                Kind::Bend { position, .. } => Kind::Bend { to, position },
                Kind::PartVolume { position, .. } => Kind::PartVolume { to, position },
                Kind::Expression { position, .. } => Kind::Expression { to, position },
                Kind::Portamento { on, .. } => Kind::Portamento { to, on },
                Kind::Sustain { on, .. } => Kind::Sustain { to, on },
                Kind::PerNote { notes, keys } => Kind::PerNote {
                    notes: own(notes),
                    keys,
                },
                Kind::Pitch { notes, pitch, keys } => Kind::Pitch {
                    notes: own(notes),
                    pitch,
                    keys,
                },
                Kind::NoteController {
                    notes,
                    controller,
                    position,
                } => Kind::NoteController {
                    notes: own(notes),
                    controller,
                    position,
                },
                Kind::Volume { notes, volume } => Kind::Volume {
                    notes: own(notes),
                    volume,
                },
                Kind::Modulation { notes, .. } => Kind::Modulation {
                    part,
                    notes: own(notes),
                },
                Kind::Patch { index, .. } if patches => Kind::Patch { part, index },
                Kind::Values { index, .. } if patches => Kind::Values { part, index },
                Kind::Patch { .. }
                | Kind::Values { .. }
                | Kind::MasterTune { .. }
                | Kind::Tuning
                | Kind::Gain { .. }
                | Kind::A4 { .. } => {
                    return None;
                }
            };
            Some((at, kind))
        })
        .collect()
}

#[test]
fn a_part_plays_its_notes_whatever_the_other_parts_play() {
    // With voices to spare, the first part's voices, the phases and gains of their
    // operators, their notes and the stages of their envelopes, whether the second part plays
    // random input of its own on its channel, new compiled patches among it,
    // or nothing, under three seeds (MATH §13.5).
    let count: u64 = 64;
    let changes = [("voice.count", Value::Integer(count))];
    let [mut first, second] = random_parts();
    first.omni = false;
    let parts = [first, second.clone()];
    let samples = 6000;
    let slots = usize::try_from(count).expect("a count");
    for seed in 1..=3 {
        let own = for_part(&random_events(&mut Random(seed), samples), 0, 0, false);
        let others = for_part(&random_events(&mut Random(seed + 100), samples), 1, 1, true);
        let mut both: Vec<(u64, Kind)> = own.iter().chain(&others).copied().collect();
        both.sort_by_key(|&(at, _)| at);
        let mut together = prepared(&changes, &parts);
        let mut alone = prepared(&changes, &parts);
        let mut variants = vec![second.clone(); 4];
        variants[0].patch.voice.algorithm = Algorithm::new(7).expect("an algorithm");
        variants[1].function.polyphony = Polyphony::Poly;
        variants[2].patch.voice.lfo.speed = value(90.0);
        variants[3].note_shift = NoteShift::new(7.0).expect("a shift");
        let mut patches: Vec<CompiledPart> = variants.iter().map(|part| compiled(&together, part)).collect();
        let mut peak = 0;
        let bounds = Beside::anywhere(&[&parts[0].patch.voice], together.configuration(), samples, 1);
        for n in (0..samples).step_by(16) {
            patched(&mut together, &both, &mut patches, 16);
            render(&mut alone, &own, 16);
            peak = peak.max(together.sounding());
            for slot in 0..slots {
                let voices = [&together, &alone].map(|engine| engine.voice(0, slot).expect("a voice"));
                let label = format!("seed {seed}, sample {n}, slot {slot}");
                bounds.assert_slot(0, slot, [&together, &alone], &label);
                let [x, y] = voices.map(|voice| (voice.note(), voice.ending().is_some(), voice.stage(0)));
                assert_eq!(x, y, "{label}");
            }
        }
        assert!(peak < slots, "seed {seed}: {peak} voices");
        assert!(others.iter().any(|(_, kind)| matches!(kind, Kind::Patch { .. })));
    }
}
