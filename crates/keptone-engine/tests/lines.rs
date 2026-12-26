// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The numbers of a part's parameters on their way to new values (docs/MATH.md §0.8): a note whose
//! part has new values once, to which its numbers go in lines, against the same note whose part has
//! new values at every sample, all of them there at once and each where the line has it in the
//! middle of that sample and the next, so that in that middle the two notes have the same numbers.
//! What a law takes of them there is the same, and what it adds up over the time before differs by
//! what the steps leave of the lines' curvature; an envelope that goes toward a level on its way lies
//! no further from the one that goes toward its steps than these are high. And who has a new value at once:
//! a note that starts after it, and whatever sounds where a patch comes as a whole. `tests/signal.rs`
//! holds what a note makes of its numbers on their way to its exact values.

mod common;

use core::f64::consts::TAU;

use common::roundings::{KERNEL, turns};
use common::scenario::{settings_of, value};
use common::{Random, scales};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, To};
use keptone_engine::time::Instant;
use keptone_math::{MinMax, log2, sin2pi};
use keptone_model::id::{Area, Kind as Takes, PartParameter};
use keptone_model::part::{NoteShift, Part};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Mode, Wave};

/// The host rate.
const RATE: f64 = 48_000.0;

/// The samples at which a note starts, by which its part's bend and controllers have come to where they are held,
/// and at which its part's new values come, and how many the lines take.
const NOTE: u32 = 5000;
const START: u32 = 6000;
const LENGTH: u32 = 4800;

/// How many notes are drawn whose numbers go in lines and in steps, fewer where nothing is optimised.
const DRAWN: usize = if cfg!(debug_assertions) { 4 } else { 12 };

/// How far two notes may lie from each other: their operators' levels, in steps of T, their
/// pitches, in octaves, their phases, in turns, and their outputs.
#[derive(Debug, Clone, Copy)]
struct Apart {
    level: f64,
    pitch: f64,
    phase: f64,
    output: f64,
}

/// Whether a parameter is a number that has to do with how a note sounds.
fn sounds(parameter: PartParameter) -> bool {
    let voice = matches!(parameter.area(), Area::Voice | Area::Function) || parameter.name() == "part.note_shift";
    voice && matches!(parameter.kind(), Takes::Number(_))
}

/// Whether it is one by which the envelopes go, toward it or at its speed.
fn paces(parameter: PartParameter) -> bool {
    let name = parameter.name();
    sounds(parameter) && (name.contains("eg.") || name.contains("rate_scaling"))
}

/// Whether it is one toward which they go.
fn targets(parameter: PartParameter) -> bool {
    paces(parameter) && parameter.name().contains(".level.")
}

/// Whether it is the LFO's speed or its delay, or the portamento's time.
fn times(parameter: PartParameter) -> bool {
    ["voice.lfo.speed", "voice.lfo.delay", "function.portamento_time"].contains(&&*parameter.name())
}

/// Whether it is another number.
fn others(parameter: PartParameter) -> bool {
    sounds(parameter) && !paces(parameter) && !times(parameter)
}

/// Settings as drawn, but for one voice, lines of a length and the glide of an offset that changes at an
/// instant, of a length as well.
fn settings(random: &mut Random, (seconds, level): (f64, f64)) -> Settings {
    let mut settings = scales::settings(random);
    for (name, value) in [
        ("voice.count", Value::Integer(1)),
        ("param.level_glide_s", Value::Number(level)),
        ("control.glide_s", Value::Number(seconds)),
    ] {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// A drawn part whose transposition and note shift, whose portamento's time, and whose bend and other controllers,
/// are drawn too.
fn drawn_part(random: &mut Random) -> Part {
    let mut part = scales::part(random);
    let quick = random.one_in(4);
    let mut number = |most: f64| {
        let step = (random.unit() * (most + 1.0)).floor();
        if random.one_in(2) { step } else { random.unit() * most }
    };
    part.note_shift = NoteShift::new(number(48.0) - 24.0).expect("a shift");
    part.patch.voice.transpose = value(number(48.0));
    let function = &mut part.function;
    function.portamento_time = value(if quick { 0.0 } else { number(99.0) });
    (function.pitch_bend_range, function.pitch_bend_step) = (value(number(12.0)), value(number(12.0)));
    function.modulation_wheel.range = value(number(99.0));
    function.aftertouch.range = value(number(99.0));
    function.aftertouch.assign.pitch = random.one_in(2);
    function.aftertouch.assign.amplitude = random.one_in(2);
    part
}

/// Where a player holds the part's bend and its controllers.
fn hands() -> Vec<Kind> {
    let to = To::Part(0);
    let controllers = [
        (Controller::Wheel, 0.7),
        (Controller::Foot, 0.4),
        (Controller::Breath, 0.8),
        (Controller::Aftertouch, 0.6),
    ];
    let controllers = controllers.map(|(controller, position)| Kind::Controller {
        to,
        controller,
        position,
    });
    controllers
        .into_iter()
        .chain([Kind::Bend { to, position: 0.6 }])
        .collect()
}

/// A part with new values of some of the numbers that may move, those of another drawn part, or as far from the
/// other end of its scale where that has the same, and the names of those.
fn renewed(
    random: &mut Random,
    from: &Part,
    may: fn(PartParameter) -> bool,
    due: impl Fn(&mut Random, usize) -> bool,
) -> (Part, Vec<String>) {
    let other = drawn_part(random);
    let mut to = from.clone();
    let mut moved = Vec::new();
    for (index, parameter) in PartParameter::all().filter(|&parameter| may(parameter)).enumerate() {
        let (was, is) = (
            from.value(parameter).expect("a value"),
            other.value(parameter).expect("a value"),
        );
        let mirrored = match parameter.kind() {
            Takes::Number(most) => most - was,
            _ => -was,
        };
        let new = if was.to_bits() == is.to_bits() { mirrored } else { is };
        if due(random, index) && was.to_bits() != new.to_bits() {
            assert!(to.set_value(parameter, new), "{parameter:?}");
            moved.push(parameter.name());
        }
    }
    (to, moved)
}

/// A drawn part and the same with new values of half of the numbers that may move.
fn parts(random: &mut Random, may: fn(PartParameter) -> bool) -> (Part, Part) {
    let from = drawn_part(random);
    let (to, _) = renewed(random, &from, may, |random, _| random.one_in(2));
    (from, to)
}

/// A key pressed on the part's channel.
fn on(key: u8) -> Kind {
    Kind::NoteOn {
        channel: 0,
        key: Key::new(key).expect("a key"),
        velocity: 100.0,
        id: None,
    }
}

/// An engine of one part.
fn engine(settings: &Settings, part: &Part) -> Engine {
    Engine::new(settings, RATE, core::slice::from_ref(part)).expect("an engine")
}

/// The distance of two phases on the circle.
fn on_circle(a: f64, b: f64) -> f64 {
    let turns = a - b;
    (turns - turns.round()).abs()
}

/// Has a part's envelopes come to where they hold within some samples. A segment on its way ends where its
/// level meets its target, over which a target that goes the other way in steps may pass.
fn hold(part: &mut Part) {
    let voice = &mut part.patch.voice;
    let operators = voice.operators.iter_mut().map(|operator| &mut operator.envelope.rates);
    for rates in operators.chain([&mut voice.pitch_envelope.rates]) {
        rates[..3].fill(value(99.0));
    }
}

/// Plays a note of a drawn part to which new values of some of its numbers come, one in so many of those that
/// may move and each of these in one of the notes, in lines and in steps, and gives how far apart they come at
/// the most, and the names of the parameters that moved.
fn played(note: usize, ready: fn(&mut Part), (one_in, may): (u64, fn(PartParameter) -> bool)) -> (Apart, Vec<String>) {
    let mut random = Random(8000 + u64::try_from(note).expect("a note"));
    let drawn = random.0;
    let [lines, steps] = [f64::from(LENGTH) / RATE, 0.0].map(|seconds| settings(&mut Random(drawn), (seconds, 0.0)));
    let mut from = drawn_part(&mut random);
    ready(&mut from);
    let (to, moved) = renewed(&mut random, &from, may, |random, index| {
        random.one_in(one_in) || index % DRAWN == note
    });
    let mut engines = [&lines, &steps].map(|settings| engine(settings, &from));
    let there = |share: f64| {
        let mut part = from.clone();
        for parameter in PartParameter::all().filter(|&parameter| may(parameter)) {
            if let (Some(a), Some(b)) = (from.value(parameter), to.value(parameter))
                && a.to_bits() != b.to_bits()
            {
                assert!(part.set_value(parameter, (b - a).mul_add(share, a)));
            }
        }
        part
    };
    let compiled = |part: &Part| CompiledPart::new(part, engines[0].configuration());
    let whole = vec![compiled(&to)];
    let mut cut: Vec<CompiledPart> = (0..LENGTH)
        .map(|n| compiled(&there((f64::from(n) + 0.5) / f64::from(LENGTH))))
        .collect();
    cut.push(whole[0].clone());
    let mut patches = [whole, cut];
    let key = 36 + u8::try_from(random.below(48)).expect("a key");
    let released = START + u32::try_from(random.below(u64::from(LENGTH))).expect("a sample");
    let mut apart = Apart {
        level: 0.0,
        pitch: 0.0,
        phase: 0.0,
        output: 0.0,
    };
    let held: Vec<(u64, Kind)> = hands().into_iter().map(|kind| (0, kind)).collect();
    for engine in &mut engines {
        render(engine, &mut [], &held, u64::from(NOTE));
    }
    for sample in NOTE..START + LENGTH + 600 {
        let mut common = Vec::new();
        if sample == NOTE {
            let to = To::Part(0);
            common.extend([Kind::Portamento { to, on: true }, on(key)]);
        }
        if sample == START - 200 {
            // Another key, to which the portamento glides from the one before, so near where its time is
            // short that it comes there meanwhile.
            let far = if from.function.portamento_time.get() < 10.0 {
                3
            } else {
                24
            };
            common.extend([Kind::NoteOff { notes: Notes::ALL }, on(key + far)]);
        }
        if sample == released {
            common.push(Kind::NoteOff { notes: Notes::ALL });
        }
        let step = sample.checked_sub(START).filter(|&step| step <= LENGTH);
        let values = [step.filter(|&step| step == 0), step].map(|step| {
            step.map(|step| Kind::Values {
                part: 0,
                index: usize::try_from(step).expect("a step"),
            })
        });
        let given: [f64; 2] = core::array::from_fn(|n| {
            let kinds = common.iter().copied().chain(values[n]);
            let events: Vec<Event> = kinds.map(|kind| Event { offset: 0, kind }).collect();
            let (mut left, mut right) = ([0.0], [0.0]);
            engines[n].render(&events, &mut patches[n], &mut [&mut left, &mut right]);
            left[0]
        });
        apart.output = apart.output.at_least((given[0] - given[1]).abs());
        // In the middle of the sample and the next, where their quantum goes on beyond that.
        if sample % 5 != 0 || (sample + 1) % 16 == 0 || engines.iter().any(|engine| engine.sounding() == 0) {
            continue;
        }
        let at = Instant::at(u64::from(sample)).after(0.5).expect("an instant");
        let voices = [0, 1].map(|n| engines[n].voice_at(0, 0, at).expect("the voice"));
        let contexts = [0, 1].map(|n| engines[n].context_of(0, 0).expect("its context"));
        for k in 0..6 {
            let [a, b] = [0, 1].map(|n| voices[n].probe(k, at, &contexts[n]).expect("a probe"));
            apart.pitch = apart.pitch.at_least((a.pitch - b.pitch).abs());
            apart.phase = apart.phase.at_least(on_circle(a.phase, b.phase));
            // An envelope's level below 1 makes no T above 112, some 88 dB below full scale, and falls
            // from there to silence in a line of its gain, whose steps are of any height.
            let [a, b] = [a.level, b.level].map(|level| level.unwrap_or(0.0).at_least(112.0));
            apart.level = apart.level.at_least((a - b).abs());
        }
    }
    (apart, moved)
}

// What an event finds, it finds half a sample's way from where the steps have it: a segment that begins
// at a key-off takes its level and its offset as they are there. So the levels lie half a step of the
// highest apart at the most: a level or a depth crosses its scale in 4800 samples, and moves T by some 190
// steps for each of the 99 at the steepest.

#[test]
fn a_line_is_what_its_steps_come_to() {
    for note in 0..DRAWN {
        let (apart, moved) = played(note, |_| {}, (6, others));
        println!("note {note}: {apart:?} by {moved:?}");
        let within = apart.level <= 2.0 && apart.pitch <= 1e-9 && apart.phase <= 1e-2 && apart.output <= 1e-3;
        assert!(within, "note {note}: {apart:?} by {moved:?}");
    }
}

#[test]
fn an_envelope_goes_toward_a_line_as_toward_its_steps() {
    // The pitch envelope's level lies up to 0.38 octaves from its next step at the ends of its scale, so that
    // half of one of the 4800 is some 4 thousandths; its phase then grows apart for as long as a note sounds.
    for note in 0..DRAWN {
        let (apart, moved) = played(note, hold, (3, paces));
        println!("note {note}: {apart:?} by {moved:?}");
        let within = apart.level <= 2.0 && apart.pitch <= 4e-3;
        assert!(within, "note {note}: {apart:?} by {moved:?}");
    }
}

/// Has a part's LFO move its pitch by a wave without edges, which in the steps come some hundredths of a sample
/// earlier or later than in the line, its delay under way when its new values come, and its portamento glide
/// from two octaves away for longer than the lines take.
fn swing(part: &mut Part) {
    let voice = &mut part.patch.voice;
    if !matches!(voice.lfo.wave, Wave::Triangle | Wave::Sine) {
        voice.lfo.wave = Wave::Triangle;
    }
    (voice.lfo.pitch_depth, voice.pitch_sensitivity) = (value(60.0), value(5.0));
    (voice.lfo.delay, part.function.portamento_time) = (value(20.0), value(45.0));
}

/// The same with a glissando.
fn swing_by_keys(part: &mut Part) {
    swing(part);
    part.function.glissando = true;
}

/// The two with a glide that comes to its target meanwhile.
fn swing_there(part: &mut Part) {
    swing(part);
    part.function.portamento_time = value(5.0);
}

fn swing_there_by_keys(part: &mut Part) {
    swing_there(part);
    part.function.glissando = true;
}

#[test]
fn an_lfo_and_a_glide_go_along_a_line_as_along_its_steps() {
    // The speed of a glide grows without bound as its time comes to 0, over whose last samples the steps leave
    // some hundredths of a turn.
    for note in 0..DRAWN {
        let ready = [swing, swing_by_keys, swing_there, swing_there_by_keys][note % 4];
        let (apart, moved) = played(note, ready, (1, times));
        println!("note {note}: {apart:?} by {moved:?}");
        let within = apart.level <= 2.0 && apart.pitch <= 1e-5 && apart.phase <= 3e-2;
        assert!(within, "note {note}: {apart:?} by {moved:?}");
    }
}

/// Renders up to a sample, each event at its own, and gives the left channel.
fn render(engine: &mut Engine, patches: &mut [CompiledPart], events: &[(u64, Kind)], end: u64) -> Vec<f64> {
    let start = engine.sample();
    let length = usize::try_from(end - start).expect("a short render");
    let events: Vec<Event> = events
        .iter()
        .filter(|(at, _)| (start..end).contains(at))
        .map(|&(at, kind)| Event {
            offset: u32::try_from(at - start).expect("a sample"),
            kind,
        })
        .collect();
    let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
    engine.render(&events, patches, &mut [&mut left, &mut right]);
    left
}

/// The pitch and the level of each operator of the first note where its engine is.
fn numbers(engine: &Engine) -> [(f64, Option<f64>); 6] {
    let at = Instant::at(engine.sample());
    let (voice, context) = (engine.voice_at(0, 0, at), engine.context_of(0, 0));
    let (voice, context) = (voice.expect("the voice"), context.expect("its context"));
    core::array::from_fn(|k| {
        let probe = voice.probe(k, at, &context).expect("a probe");
        (probe.pitch, probe.level)
    })
}

/// The part's new values, or its new patch as a whole.
const VALUES: Kind = Kind::Values { part: 0, index: 0 };
const PATCH: Kind = Kind::Patch { part: 0, index: 1 };

/// Holds two renders to each other.
fn assert_alike(given: &[f64], expected: &[f64], label: &str) {
    assert_eq!(given.len(), expected.len(), "{label}");
    for (n, (a, b)) in given.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= 1e-9, "{label}, {n}: {a}, {b}");
    }
}

#[test]
fn a_note_that_starts_later_has_what_is_new_from_its_start() {
    for seed in 8020..8028 {
        let mut random = Random(seed);
        let settings = settings(&mut random, (0.1, 0.002));
        let (mut from, mut to) = (drawn_part(&mut random), drawn_part(&mut random));
        // An LFO that runs before the note starts it from its phase, and has drawn some of its values.
        for part in [&mut from, &mut to] {
            part.patch.voice.lfo.sync = true;
            if part.patch.voice.lfo.wave == Wave::SampleAndHold {
                part.patch.voice.lfo.wave = Wave::Triangle;
            }
        }
        if seed % 2 == 0 {
            // A delay where there was none.
            (from.patch.voice.lfo.delay, to.patch.voice.lfo.delay) = (value(0.0), value(10.0));
            (to.patch.voice.lfo.pitch_depth, to.patch.voice.pitch_sensitivity) = (value(60.0), value(5.0));
        }
        let expected = |note| {
            let mut engine = engine(&settings, &to);
            render(&mut engine, &mut [], &[(note, on(57))], 3000)
        };
        for new in [VALUES, PATCH] {
            for note in [1000, 1007] {
                let mut given = engine(&settings, &from);
                let mut patches = [&to, &to].map(|part| CompiledPart::new(part, given.configuration()));
                let output = render(&mut given, &mut patches, &[(1000, new), (note, on(57))], 3000);
                assert_alike(&output, &expected(note), &format!("seed {seed}, {new:?}, {note}"));
            }
        }
    }
}

#[test]
fn a_note_that_takes_a_voice_leaves_the_lines_of_the_one_before() {
    for seed in 8080..8088 {
        let mut random = Random(seed);
        let settings = settings(&mut random, (0.1, 0.002));
        let (from, to) = parts(&mut random, |parameter| !times(parameter) && sounds(parameter));
        let mut engines = [&from, &to].map(|part| engine(&settings, part));
        let mut patches = [CompiledPart::new(&to, engines[0].configuration())];
        // The one before is let go of there, as `voice.steal = dx7` takes no voice whose key is down.
        let off = Kind::NoteOff { notes: Notes::ALL };
        let [first, last] = [vec![(0, on(50))], vec![(2000, off), (2000, on(57))]];
        let events = [vec![(500, VALUES)], vec![]].map(|new| [first.clone(), new, last.clone()].concat());
        for end in [2001, 2500, 4000] {
            for (engine, events) in engines.iter_mut().zip(&events) {
                render(engine, &mut patches, events, end);
            }
            let playing = |engine: &Engine| engine.voice_at(0, 0, Instant::at(end)).and_then(|voice| voice.note());
            assert!(playing(&engines[0]).is_some_and(|note| note.key.to_bits() == 57.0_f64.to_bits()));
            for (k, (a, b)) in numbers(&engines[0]).iter().zip(&numbers(&engines[1])).enumerate() {
                assert!(
                    (a.0 - b.0).abs() <= 1e-12,
                    "seed {seed}, {end}, operator {k}: {a:?}, {b:?}"
                );
            }
        }
    }
}

#[test]
fn a_patch_as_a_whole_is_there_at_once_and_leaves_the_tunes_on_their_way() {
    for seed in 8040..8048 {
        let mut random = Random(seed);
        let settings = settings(&mut random, (0.1, 0.0));
        let (mut from, mut to) = parts(&mut random, others);
        // Its envelopes hold when the patch comes, whose law for a level on its way is another matter.
        for part in [&mut from, &mut to] {
            for operator in &mut part.patch.voice.operators {
                operator.envelope.rates = [99.0, 99.0, 99.0, 50.0].map(value);
                operator.envelope.levels = [99.0, 98.0, 97.0, 0.0].map(value);
                // A detune goes with the key's pitch, and so with A4.
                operator.detune = value(7.0);
            }
        }
        let mut engines = [false, true].map(|_| engine(&settings, &from));
        let mut last = to.clone();
        last.patch.voice.transpose = value(31.0);
        let patches = [&to, &last].map(|part| CompiledPart::new(part, engines[0].configuration()));
        let mut patches = [patches.clone(), patches];
        let events = [
            vec![(0, on(57)), (1000, VALUES), (1200, PATCH)],
            vec![
                (0, on(57)),
                (1100, Kind::MasterTune { cents: 60.0 }),
                (1150, Kind::A4 { hz: 450.0 }),
                (1200, PATCH),
            ],
        ];
        for end in [1201, 1202, 2000, 4000, 5900, 6100] {
            for ((engine, patches), events) in engines.iter_mut().zip(&mut patches).zip(&events) {
                render(engine, patches, events, end);
            }
            // The lines of the tunes are on their way from the 1100th sample and the 1150th on.
            let gone = |from: u32| (f64::from(u32::try_from(end).expect("a sample") - from) / 4800.0).at_most(1.0);
            let tunes = 0.05_f64.mul_add(gone(1100), log2(450.0 / 440.0) * gone(1150));
            for (k, (a, b)) in numbers(&engines[0]).iter().zip(&numbers(&engines[1])).enumerate() {
                let fixed = last.patch.voice.operators[k].mode == Mode::Fixed;
                let apart = b.0 - a.0 - if fixed { 0.0 } else { tunes };
                assert!(apart.abs() <= 1e-12, "seed {seed}, {end}, operator {k}: {a:?}, {b:?}");
                assert_eq!(
                    a.1.is_some(),
                    b.1.is_some(),
                    "seed {seed}, {end}, operator {k}: {a:?}, {b:?}"
                );
                let level = a.1.zip(b.1).map_or(0.0, |(a, b)| (a - b).abs());
                assert!(level <= 1e-9, "seed {seed}, {end}, operator {k}: {a:?}, {b:?}");
            }
        }
    }
}

#[test]
fn a_silent_voice_goes_on_to_where_its_numbers_come() {
    // One that asks for more panels than it may take is silent for the rest of a quantum (MATH §11.2), but
    // its envelopes are where those of the same voice with enough of them are once their numbers rest and
    // they have come there.
    let mut short = 0;
    for seed in 8140..8156 {
        let mut random = Random(seed);
        let heard = settings(&mut random, (0.01, 0.002));
        let mut silent = heard.clone();
        let panels = settings::number_of("voice.max_panels").expect("a setting");
        assert!(silent.set(panels, Value::Integer(1)));
        let mut from = drawn_part(&mut random);
        let may: fn(PartParameter) -> bool = if seed % 2 == 0 { paces } else { targets };
        let (mut to, _) = renewed(&mut random, &from, may, |_, _| true);
        for part in [&mut from, &mut to] {
            hold(part);
            // Less than an octave apart, which the pitch envelope goes in some 4000 samples.
            for level in &mut part.patch.voice.pitch_envelope.levels {
                *level = value(level.get().mul_add(0.2, 40.0));
            }
        }
        let [expected, given] = [&heard, &silent].map(|settings| {
            let mut engine = engine(settings, &from);
            let mut patches = [CompiledPart::new(&to, engine.configuration())];
            let output = render(&mut engine, &mut patches, &[(0, on(57)), (2000, VALUES)], 7000);
            (output, numbers(&engine))
        });
        let apart = |(a, b): (&f64, &f64)| (a - b).abs() > 1e-3;
        short += u32::from(given.0[2000..2480].iter().zip(&expected.0[2000..2480]).any(apart));
        for (k, (given, expected)) in given.1.iter().zip(&expected.1).enumerate() {
            let label = format!("seed {seed}, operator {}: {given:?}, {expected:?}", k + 1);
            assert!((given.0 - expected.0).abs() <= 1e-9, "{label}");
            // One that falls toward silence goes on without end.
            let [a, b] = [given.1, expected.1].map(|level| level.unwrap_or(0.0).at_least(0.0));
            assert!((a - b).abs() <= 1e-9, "{label}");
        }
    }
    assert!(short >= 8, "only {short} are short of panels");
}

#[test]
fn a_silent_voice_s_glide_goes_on_at_its_new_time() {
    // A glide of two octaves and a half whose TIME comes from 60 to 45 while the voice has no panel left for the
    // rest of any quantum, which takes the speed that there is at its end from there on.
    for glissando in [false, true] {
        let mut from = Part::initial(true);
        (from.function.portamento_time, from.function.glissando) = (value(60.0), glissando);
        // Some six edges a quantum, each of which ends a stretch.
        let lfo = &mut from.patch.voice.lfo;
        (lfo.wave, lfo.speed, lfo.pitch_depth) = (Wave::Square, value(1000.0), value(5.0));
        let to_all = To::Part(0);
        let events = [
            (0, Kind::Portamento { to: to_all, on: true }),
            (0, on(90)),
            (10, on(60)),
            (2000, VALUES),
        ];
        let [expected, given, still] = [(1 << 20, true), (1, true), (1, false)].map(|(panels, moves)| {
            let mut settings = Settings::new();
            let number = settings::number_of("voice.max_panels").expect("a setting");
            assert!(settings.set(number, Value::Integer(panels)));
            if panels == 1 {
                // Waves that one panel cannot take.
                for operator in &mut from.patch.voice.operators {
                    (operator.output_level, operator.coarse) = (value(99.0), value(31.0));
                }
            }
            let mut to = from.clone();
            to.function.portamento_time = value(45.0);
            let mut engine = engine(&settings, &from);
            let mut patches = [CompiledPart::new(&to, engine.configuration())];
            let events = &events[..if moves { 4 } else { 3 }];
            render(&mut engine, &mut patches, events, 9000);
            let (at, slot) = (Instant::at(engine.sample()), 1);
            let (voice, context) = (engine.voice_at(0, slot, at), engine.context_of(0, slot));
            let (voice, context) = (voice.expect("the voice"), context.expect("its context"));
            voice.probe(0, at, &context).expect("a probe").pitch
        });
        println!("glissando {glissando}: {expected}, {given}, and {still} at the old time");
        assert!((given - expected).abs() <= 1e-3, "{given}, {expected}");
        assert!((still - expected).abs() > 0.05, "{still}, {expected}");
    }
}

#[test]
fn a_speed_far_beyond_its_scale_leaves_a_voice_silent_on_its_way() {
    // Each whole step that it passes ends a stretch, where the LFO is found by all those that it has passed in
    // the quantum, which count against the voice's panels (MATH §11.2): some 5000 in each here.
    let mut settings = Settings::new();
    for (name, value) in [
        ("control.glide_s", Value::Number(0.02)),
        ("voice.max_panels", Value::Integer(10_000)),
    ] {
        assert!(settings.set(settings::number_of(name).expect("a setting"), value));
    }
    let mut from = Part::initial(true);
    from.patch.voice.lfo.pitch_depth = value(50.0);
    let mut to = from.clone();
    to.patch.voice.lfo.speed = value(3e5);
    let mut engine = engine(&settings, &from);
    let mut patches = [CompiledPart::new(&to, engine.configuration())];
    let output = render(&mut engine, &mut patches, &[(0, on(57)), (2000, VALUES)], 3000);
    let largest =
        |samples: core::ops::Range<usize>| output[samples].iter().fold(0.0, |most: f64, x| most.at_least(x.abs()));
    let (before, there) = (largest(1000..1500), largest(2600..2900));
    assert!(there < 0.1 * before, "{there} on its way, {before} before");
}

#[test]
fn the_same_values_again_leave_the_numbers_on_their_way() {
    for seed in 8060..8068 {
        let mut random = Random(seed);
        let settings = settings(&mut random, (0.1, 0.002));
        let (from, to) = parts(&mut random, sounds);
        let mut engines = [false, true].map(|_| engine(&settings, &from));
        let again = Kind::Values { part: 0, index: 1 };
        let patches = [&to, &to].map(|part| CompiledPart::new(part, engines[0].configuration()));
        let events = [
            vec![(0, on(57)), (1000, VALUES), (2900, again)],
            vec![(0, on(57)), (1000, VALUES)],
        ];
        let [a, b] = core::array::from_fn(|n| render(&mut engines[n], &mut patches.clone(), &events[n], 7000));
        assert_alike(&a, &b, &format!("seed {seed}"));
    }
}

/// A switch that new values turn off, with nothing else that changes, takes its operator's output to
/// 0 in a line over `param.level_glide_s` (MATH §8.5): away from the line's ends the output is the
/// operator's sine times the line, as a filter passes it whose response is 1 about the sine.
#[test]
fn a_switch_alone_takes_an_output_along_its_line() {
    const OFF: u64 = 1000;
    const GLIDE: u64 = 2400;
    let real = |samples: u64| f64::from(u32::try_from(samples).expect("a short render"));
    let settings = settings_of(&[("param.level_glide_s", Value::Number(real(GLIDE) / RATE))]);
    let part = Part::initial(true);
    let mut silent = part.clone();
    silent.patch.voice.operators[0].on = false;
    let mut engine = engine(&settings, &part);
    let mut patches = [CompiledPart::new(&silent, engine.configuration())];
    let (latency, end) = (engine.latency(), OFF + 2 * GLIDE);
    let given = render(&mut engine, &mut patches, &[(0, on(69)), (OFF, VALUES)], end + latency);
    let off = turns(&part.patch.voice, engine.configuration(), end)[0];
    // Of a sine of 440 Hz whose gain is 2, halved by the output's.
    let bound = KERNEL * (TAU * off + 16.0 * f64::EPSILON);
    let corners = [0, OFF, OFF + GLIDE];
    for n in (0..end).filter(|n| corners.iter().all(|corner| n.abs_diff(*corner) > latency)) {
        let factor = (1.0 - (real(n) - real(OFF)) / real(GLIDE)).clamp(0.0, 1.0);
        let exact = factor * sin2pi(440.0 * real(n) / RATE);
        let given = given[usize::try_from(n + latency).expect("a short render")];
        assert!(
            (given - exact).abs() <= bound,
            "sample {n}: {given:e} against {exact:e}"
        );
    }
}
