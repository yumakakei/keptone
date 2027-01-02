// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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
//! no further from the one that goes toward its steps than these are high. So it is of the lines that a
//! host draws, along which a note goes that starts on the way as well. And who has a new value at once:
//! of any other line a note that starts after it, and whatever sounds where a patch comes as a whole.
//! `tests/signal.rs` holds what a note makes of its numbers on their way to its exact values.

mod common;

use core::f64::consts::TAU;

use common::roundings::{KERNEL, turns};
use common::scenario::{settings_of, value};
use common::{Random, scales};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, To};
use keptone_engine::lfo::{frequency, stages};
use keptone_engine::time::Instant;
use keptone_engine::voice::Probe;
use keptone_math::{MinMax, log2, sin2pi};
use keptone_model::function::{Polyphony, PortamentoMode};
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
    (voice && matches!(parameter.kind(), Takes::Number(_))) || parameter.area() == Area::Graph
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

/// A drawn part whose transposition and note shift, whose edges' factors, whose portamento's time, and whose bend and
/// other controllers, are drawn too.
fn drawn_part(random: &mut Random) -> Part {
    let mut part = scales::part(random);
    scales::factors(&mut part, &mut Random(!random.0));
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
    for (index, parameter) in PartParameter::all(6).filter(|&parameter| may(parameter)).enumerate() {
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

impl Apart {
    /// Not at all.
    const NONE: Self = Self {
        level: 0.0,
        pitch: 0.0,
        phase: 0.0,
        output: 0.0,
    };

    /// Takes in how far apart the notes of two engines' first voices lie in the middle of a sample.
    fn take(&mut self, engines: &[Engine; 2], sample: u32) {
        let probed = |n: usize, fraction: f64| -> [Probe; 6] {
            let at = Instant::at(u64::from(sample)).after(fraction).expect("an instant");
            let voice = engines[n].voice_at(0, 0, at).expect("the voice");
            let context = engines[n].context_of(0, 0).expect("its context");
            core::array::from_fn(|k| voice.probe(k, at, &context).expect("a probe"))
        };
        // An envelope's level below 1 makes no T above 112, some 88 dB below full scale, and falls
        // from there to silence in a line of its gain, whose steps are of any height.
        let level = |probe: &Probe| probe.level.unwrap_or(0.0).at_least(112.0);
        let [line, steps] = [0, 1].map(|n| probed(n, 0.5));
        for (k, (a, b)) in line.iter().zip(&steps).enumerate() {
            self.pitch = self.pitch.at_least((a.pitch - b.pitch).abs());
            self.phase = self.phase.at_least(on_circle(a.phase, b.phase));
            let mut apart = (level(a) - level(b)).abs();
            if apart > 1.0 {
                // How far the line's lies outside of where the steps' goes within SHIFT.
                let [before, after] = [0.5 - SHIFT, 0.5 + SHIFT].map(|fraction| level(&probed(1, fraction)[k]));
                let (low, high) = (before.at_most(after), before.at_least(after));
                apart = (low - level(a)).at_least(level(a) - high).at_least(0.0);
            }
            self.level = self.level.at_least(apart);
        }
    }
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

/// How far apart in samples a segment may end that comes to a level in lines and in steps: two steps of T at the
/// 14 steps a sample at which one falls at rate 99, as [`hold`] has them go.
const SHIFT: f64 = 0.15;

/// The sample at which a note starts that finds its part's numbers on a host's lines.
const JOINED: u32 = START + 1207;

/// Plays a note of a drawn part to which new values of some of its numbers come, one in so many of those that
/// may move and each of these in one of the notes, in lines and in steps, and gives how far apart they come at
/// the most, and the names of the parameters that moved. The lines are the voice's own, or a host's, on whose
/// way the note starts, in the voice of one that sounds or in one that has had none.
fn played(
    note: usize,
    ready: fn(&mut Part),
    (one_in, may): (u64, fn(PartParameter) -> bool),
    hosted: bool,
) -> (Apart, Vec<String>) {
    let mut random = Random(8000 + u64::try_from(note).expect("a note"));
    let drawn = random.0;
    let own = if hosted { 0.003 } else { f64::from(LENGTH) / RATE };
    let [lines, steps] = [own, 0.0].map(|seconds| settings(&mut Random(drawn), (seconds, 0.0)));
    let mut from = drawn_part(&mut random);
    ready(&mut from);
    let (to, moved) = renewed(&mut random, &from, may, |random, index| {
        random.one_in(one_in) || index % DRAWN == note
    });
    let mut engines = [&lines, &steps].map(|settings| engine(settings, &from));
    let there = |share: f64| {
        let mut part = from.clone();
        for parameter in PartParameter::all(6).filter(|&parameter| may(parameter)) {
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
    // And as the line has it at the sample at which a note joins it.
    cut.push(compiled(&there(f64::from(JOINED - START) / f64::from(LENGTH))));
    let mut patches = [whole, cut];
    let key = 36 + u8::try_from(random.below(48)).expect("a key");
    let second = if hosted { JOINED } else { START - 200 };
    let left = START + LENGTH - second.max(START);
    let released = second.max(START) + u32::try_from(random.below(u64::from(left))).expect("a sample");
    let mut apart = Apart::NONE;
    let held: Vec<(u64, Kind)> = hands().into_iter().map(|kind| (0, kind)).collect();
    for engine in &mut engines {
        render(engine, &mut [], &held, u64::from(NOTE));
    }
    for sample in NOTE..START + LENGTH + 600 {
        let mut common = Vec::new();
        if sample == NOTE {
            common.push(Kind::Portamento {
                to: To::Part(0),
                on: true,
            });
            // Every other note that joins a host's line is its voice's first.
            if !hosted || note.is_multiple_of(2) {
                common.push(on(key));
            }
        }
        if sample == second {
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
        let joins = Kind::Values {
            part: 0,
            index: usize::try_from(LENGTH + 1).expect("a step"),
        };
        let given: [f64; 2] = core::array::from_fn(|n| {
            let first = (hosted && sample == second && n == 1).then_some(joins);
            let kinds = first.into_iter().chain(common.iter().copied()).chain(values[n]);
            let mut events: Vec<Event> = kinds.map(|kind| Event::at(0, kind)).collect();
            if hosted && n == 0 {
                for event in &mut events {
                    event.over = matches!(event.kind, Kind::Values { .. }).then_some(f64::from(LENGTH));
                }
            }
            let (mut left, mut right) = ([0.0], [0.0]);
            engines[n].render(&events, &mut patches[n], &mut [&mut left, &mut right]);
            left[0]
        });
        apart.output = apart.output.at_least((given[0] - given[1]).abs());
        // In the middle of the sample and the next, where their quantum goes on beyond that.
        if sample % 5 != 0 || (sample + 1) % 16 == 0 || engines.iter().any(|engine| engine.sounding() == 0) {
            continue;
        }
        apart.take(&engines, sample);
    }
    (apart, moved)
}

// What an event finds, it finds half a sample's way from where the steps have it: a segment that begins
// at a key-off takes its level and its offset as they are there. So the levels lie half a step of the
// highest apart at the most: a level or a depth crosses its scale in 4800 samples, and moves T by some 190
// steps for each of the 99 at the steepest. A segment that comes to such a level ends as much earlier or
// later as it takes to go half a step of it, and leaves the next as far ahead or behind, which rises ten times as
// fast as it fell: SHIFT.

#[test]
fn a_line_is_what_its_steps_come_to() {
    for note in 0..DRAWN {
        let (apart, moved) = played(note, |_| {}, (6, others), false);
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
        let (apart, moved) = played(note, hold, (3, paces), false);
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
        let (apart, moved) = played(note, ready, (1, times), false);
        println!("note {note}: {apart:?} by {moved:?}");
        let within = apart.level <= 2.0 && apart.pitch <= 1e-5 && apart.phase <= 3e-2;
        assert!(within, "note {note}: {apart:?} by {moved:?}");
    }
}

#[test]
fn a_note_goes_along_a_host_s_line_from_where_it_joins_it() {
    // The same bounds as for the lines of the notes' own, on which such a note does not start.
    for note in 0..DRAWN {
        let ready = [swing, swing_by_keys, swing_there, swing_there_by_keys][note % 4];
        let told = |(apart, moved): (Apart, Vec<String>), pitch: f64, phase: f64| {
            println!("note {note}: {apart:?} by {moved:?}");
            let within = apart.level <= 2.0 && apart.pitch <= pitch && apart.phase <= phase;
            assert!(within, "note {note}: {apart:?} by {moved:?}");
        };
        told(played(note, |_| {}, (6, others), true), 1e-9, 1e-2);
        told(played(note, hold, (3, targets), true), 4e-3, f64::INFINITY);
        told(played(note, ready, (1, times), true), 1e-5, 3e-2);
    }
}

/// Renders up to a sample, each event at its own, and gives the left channel.
fn render(engine: &mut Engine, patches: &mut [CompiledPart], events: &[(u64, Kind)], end: u64) -> Vec<f64> {
    let events: Vec<(u64, Kind, Option<f64>)> = events.iter().map(|&(at, kind)| (at, kind, None)).collect();
    render_over(engine, patches, &events, end)
}

/// The same, each event with the samples of a host's line where it has one.
fn render_over(
    engine: &mut Engine,
    patches: &mut [CompiledPart],
    events: &[(u64, Kind, Option<f64>)],
    end: u64,
) -> Vec<f64> {
    let start = engine.sample();
    let length = usize::try_from(end - start).expect("a short render");
    let events: Vec<Event> = events
        .iter()
        .filter(|(at, ..)| (start..end).contains(at))
        .map(|&(at, kind, over)| Event {
            offset: u32::try_from(at - start).expect("a sample"),
            kind,
            over,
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
            let tunes = 0.05_f64.mul_add(gone(1100), log2((10.0_f64 / 440.0).mul_add(gone(1150), 1.0)));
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

/// An engine's settings but for the seconds of the lines and of the glides.
fn seconds(lines: f64, glides: f64) -> Settings {
    let mut settings = Settings::new();
    for (name, seconds) in [("control.glide_s", lines), ("param.level_glide_s", glides)] {
        let number = settings::number_of(name).expect("a setting");
        assert!(settings.set(number, Value::Number(seconds)), "{name}");
    }
    settings
}

/// Every event that gives a number a new value takes the samples that a host says, as many as a setting gives
/// the lines that come without: a note that sounds goes along both alike.
#[test]
fn a_host_s_line_takes_the_samples_that_the_host_says() {
    let mut from = Part::initial(true);
    let voice = &mut from.patch.voice;
    (voice.lfo.wave, voice.lfo.speed) = (Wave::Triangle, value(60.0));
    voice.pitch_sensitivity = value(4.0);
    for operator in &mut voice.operators {
        (operator.output_level, operator.amplitude_sensitivity) = (value(80.0), value(2.0));
    }
    for controller in [
        &mut from.function.modulation_wheel,
        &mut from.function.foot_controller,
        &mut from.function.breath_controller,
        &mut from.function.aftertouch,
    ] {
        controller.range = value(60.0);
        (controller.assign.pitch, controller.assign.amplitude) = (true, true);
    }
    let mut to = from.clone();
    to.patch.voice.operators[0].output_level = value(60.0);
    to.patch.voice.lfo.speed = value(80.0);
    (to.patch.voice.transpose, to.note_shift) = (value(29.0), NoteShift::new(-3.0).expect("a shift"));
    let (notes, part) = (Notes::ALL, To::Part(0));
    let (controller, position) = (Controller::Foot, 0.8);
    let kinds = [
        VALUES,
        Kind::Controller {
            to: part,
            controller,
            position,
        },
        Kind::Bend { to: part, position },
        Kind::PartVolume { to: part, position },
        Kind::Expression { to: part, position },
        Kind::NoteController {
            notes,
            controller,
            position,
        },
        Kind::PerNote { notes, keys: 1.5 },
        Kind::Pitch {
            notes,
            pitch: 8.1,
            keys: 0.5,
        },
        Kind::Volume { notes, volume: 0.3 },
        Kind::A4 { hz: 452.0 },
        Kind::MasterTune { cents: -70.0 },
        Kind::Gain { gain: 0.3 },
    ];
    let samples = 1440.0;
    for kind in kinds {
        let gain = matches!(kind, Kind::Gain { .. });
        let long = if gain {
            (0.003, samples / RATE)
        } else {
            (samples / RATE, 0.002)
        };
        let [hosted, own, short] =
            [((0.003, 0.002), Some(samples)), (long, None), ((0.003, 0.002), None)].map(|((lines, glides), over)| {
                let mut engine = engine(&seconds(lines, glides), &from);
                let mut patches = [CompiledPart::new(&to, engine.configuration())];
                render_over(
                    &mut engine,
                    &mut patches,
                    &[(0, on(57), None), (3000, kind, over)],
                    6000,
                )
            });
        assert_alike(&hosted, &own, &format!("{kind:?}"));
        let most = |given: &[f64]| {
            let apart = given.iter().zip(&short).map(|(a, b)| (a - b).abs());
            apart.fold(0.0, |most: f64, apart| most.at_least(apart))
        };
        assert!(most(&hosted) > 1e-3, "{kind:?}: the setting's own lines are as long");
    }
}

/// An event that gives something a position, or its numbers those of the patch of an index.
type Given = fn(f64, usize) -> Kind;

/// What is left of a note's own way and the host's line beside it may take a number against each other, so that it
/// stands still for as long as both are there: from the end of the first on it goes with the other.
#[test]
fn a_number_that_two_ways_hold_goes_on_once_one_is_over() {
    // From 80 a jump to 90, over 480 samples, and from its instant on a line of the host's down to 70 over 960; and
    // A4 so from 440 Hz by 450 Hz to 430 Hz.
    let level = |value: f64| {
        let mut part = Part::initial(true);
        let parameter = PartParameter::of_name("voice.op1.output_level").expect("a parameter");
        assert!(part.set_value(parameter, value));
        part
    };
    let values = |index| Kind::Values { part: 0, index };
    let held = [
        (0, on(57), None),
        (1000, values(0), None),
        (1000, values(1), Some(960.0)),
        (2500, Kind::A4 { hz: 450.0 }, None),
        (2500, Kind::A4 { hz: 430.0 }, Some(960.0)),
    ];
    let later = [
        (0, on(57), None),
        (1480, values(1), Some(480.0)),
        (2980, Kind::A4 { hz: 430.0 }, Some(480.0)),
    ];
    let [held, later, still] = [&held[..], &later[..], &held[..1]].map(|events| {
        let mut engine = engine(&seconds(0.01, 0.01), &level(80.0));
        let mut patches = [90.0, 70.0].map(|value| CompiledPart::new(&level(value), engine.configuration()));
        render_over(&mut engine, &mut patches, events, 6000)
    });
    assert_alike(&held, &later, "two ways against each other");
    assert!(later.iter().zip(&still).any(|(a, b)| (a - b).abs() > 0.1));
}

/// Each number stands still once its own line is over, whatever goes on beside it: the factor of an edge (MATH §8.2)
/// whose line takes 480 samples while an operator's output level goes on for 1440. Since no phase hangs on either, a
/// note with that factor from its start sounds alike from there on.
#[test]
fn a_number_stands_still_once_its_line_is_over_while_others_go_on() {
    let of = |factor: f64, level: f64| {
        let mut part = Part::initial(true);
        for (name, value) in [("voice.op2.output_level", level), ("graph.op2.to.op1", factor)] {
            let parameter = PartParameter::of_name(name).expect("a parameter");
            assert!(part.set_value(parameter, value), "{name}");
        }
        part
    };
    let values = |index| Kind::Values { part: 0, index };
    let events = [
        (0, on(57), None),
        (1000, values(0), Some(480.0)),
        (1000, values(1), Some(1440.0)),
    ];
    let [given, there, before] = [(0.25, 0), (-0.5, 0), (0.25, 1)].map(|(factor, skipped)| {
        let mut engine = engine(&seconds(0.01, 0.01), &of(factor, 60.0));
        let to = |level| CompiledPart::new(&of(-0.5, level), engine.configuration());
        let mut patches = [to(60.0), to(80.0)];
        let count = events.len() - 2 * skipped;
        render_over(&mut engine, &mut patches, &events[..count], 3500)
    });
    // The output's kernel takes of the signal before it, and it comes late by the kernel's other half.
    let from = 1000 + 480 + 2 * usize::try_from(engine(&seconds(0.01, 0.01), &of(0.0, 60.0)).latency()).expect("few");
    assert_alike(&given[from..], &there[from..], "after the factor's line");
    assert!(given.iter().zip(&before).any(|(a, b)| (a - b).abs() > 0.1));
}

/// A whole patch ends the lines of the one before it but that of FB, which goes on from where it is (MATH §9.1): an
/// edge's factor is there at once and stands still, whatever its line had it do. Since no phase hangs on it, the note
/// sounds from there on as where no line had moved it.
#[test]
fn a_whole_patch_ends_the_line_of_a_factor() {
    let of = |factor: f64, fb: f64| {
        let mut part = Part::initial(true);
        let values = [
            ("voice.op2.output_level", 70.0),
            ("voice.feedback", fb),
            ("graph.op2.to.op1", factor),
        ];
        for (name, value) in values {
            let parameter = PartParameter::of_name(name).expect("a parameter");
            assert!(part.set_value(parameter, value), "{name}");
        }
        part
    };
    let events = [
        (0, on(57), None),
        (1000, Kind::Values { part: 0, index: 0 }, Some(1440.0)),
        (1500, Kind::Patch { part: 0, index: 1 }, None),
    ];
    let [given, there] = [-2.0, 0.25].map(|to| {
        let mut engine = engine(&seconds(0.01, 0.01), &of(0.25, 1.0));
        let of = |factor, fb| CompiledPart::new(&of(factor, fb), engine.configuration());
        let mut patches = [of(to, 3.0), of(0.25, 5.0)];
        render_over(&mut engine, &mut patches, &events, 3500)
    });
    let from = 1500 + 2 * usize::try_from(engine(&seconds(0.01, 0.01), &of(0.0, 1.0)).latency()).expect("few");
    assert_alike(&given[from..], &there[from..], "after the patch");
    assert!(given.iter().zip(&there).any(|(a, b)| (a - b).abs() > 0.1));
}

/// A host's curve is one, however the host cuts it into lines, also where it begins with a jump whose way the
/// sounding notes have not come to the end of: whatever goes along such lines, the output is the same.
#[test]
fn a_host_s_curve_is_the_same_however_it_is_cut() {
    // A jump of its own at the first, and from there on, the glide of 10 ms still under way, a rise, a fall and
    // a hold.
    let points = [(3000_u32, 0.7), (3900, 1.0), (4400, 0.25), (5300, 0.25)];
    let real = |sample: u32| f64::from(sample);
    let along = |sample: u32| {
        let after = points
            .iter()
            .position(|&(at, _)| at >= sample)
            .expect("a point after it");
        if after == 0 {
            return points[0].1;
        }
        let ((from, low), (to, high)) = (points[after - 1], points[after]);
        (real(sample - from) / real(to - from)).mul_add(high - low, low)
    };
    let kinds: [(&str, Given); 9] = [
        ("numbers", |_, index| Kind::Values { part: 0, index }),
        // With nothing else that would have the voice look at the instants at which these go on otherwise.
        ("the LFO's and the glide's times", |_, index| Kind::Values {
            part: 0,
            index,
        }),
        ("a wheel", |position, _| Kind::Controller {
            to: To::Part(0),
            controller: Controller::Foot,
            position,
        }),
        ("a bend", |position, _| Kind::Bend {
            to: To::Part(0),
            position,
        }),
        ("a volume", |position, _| Kind::PartVolume {
            to: To::Part(0),
            position,
        }),
        ("an expression", |position, _| Kind::Expression {
            to: To::Part(0),
            position,
        }),
        ("A4", |position, _| Kind::A4 {
            hz: position.mul_add(30.0, 430.0),
        }),
        ("a master tune", |position, _| Kind::MasterTune {
            cents: position.mul_add(200.0, -100.0),
        }),
        ("a gain", |position, _| Kind::Gain { gain: position }),
    ];
    for seed in 0..if cfg!(debug_assertions) { 2 } else { 8 } {
        let mut random = Random(8300 + seed);
        let mut from = drawn_part(&mut random);
        swing(&mut from);
        let (to, moved) = renewed(&mut random, &from, sounds, |random, _| random.one_in(2));
        let (paced, _) = renewed(&mut random, &from, times, |_, _| true);
        let there = |to: &Part, share: f64| {
            let mut part = from.clone();
            for parameter in PartParameter::all(6).filter(|&parameter| sounds(parameter)) {
                if let (Some(a), Some(b)) = (from.value(parameter), to.value(parameter))
                    && a.to_bits() != b.to_bits()
                {
                    assert!(part.set_value(parameter, (b - a).mul_add(share, a)));
                }
            }
            part
        };
        let whole: Vec<u32> = points.iter().map(|&(at, _)| at).collect();
        let mut cut = whole.clone();
        cut.extend([3001, 3064, 3128, 3479, 3480, 3481]);
        cut.extend((0..20).map(|_| 3000 + u32::try_from(random.below(2300)).expect("a sample")));
        cut.sort_unstable();
        cut.dedup();
        for (label, kind) in kinds {
            let to = if label.ends_with("times") { &paced } else { &to };
            let [one, other] = [&whole, &cut].map(|cuts| {
                let mut engine = engine(&seconds(0.01, 0.01), &from);
                let mut patches: Vec<CompiledPart> = cuts
                    .iter()
                    .map(|&at| CompiledPart::new(&there(to, along(at)), engine.configuration()))
                    .collect();
                // One of the notes starts while the jump is under way for the others and for the LFO.
                let mut events = vec![(0, on(57), None), (3000, on(64), None)];
                events.extend([(3200, on(71), None), (3700, on(50), None)]);
                events.push((3000, kind(along(3000), 0), None));
                for (index, pair) in (1..).zip(cuts.windows(2)) {
                    let over = real(pair[1] - pair[0]);
                    events.push((u64::from(pair[0]), kind(along(pair[1]), index), Some(over)));
                }
                events.sort_by_key(|&(at, ..)| at);
                render_over(&mut engine, &mut patches, &events, 7000)
            });
            assert_alike(&one, &other, &format!("{label}, seed {seed}: {moved:?}"));
        }
    }
}

/// An LFO's fade begins and ends where DELAY has it once that rests, which a jump and a shorter line of the host's
/// after it have moved: however the line is cut.
#[test]
fn a_fade_goes_on_from_where_two_ways_leave_the_delay() {
    let delayed = |delay: f64| {
        let mut part = Part::initial(true);
        swing(&mut part);
        assert!(part.set_value(PartParameter::of_name("voice.lfo.delay").expect("a parameter"), delay));
        part
    };
    let renders = [&[1000_u32, 1300][..], &[1000, 1100, 1290, 1300]].map(|cuts| {
        let mut engine = engine(&seconds(0.01, 0.01), &delayed(10.0));
        // From 14, to which it jumps at the first, to 18.
        let there = |at: u32| delayed(f64::from(at - 1000).mul_add(4.0 / 300.0, 14.0));
        let mut patches: Vec<CompiledPart> = cuts
            .iter()
            .map(|&at| CompiledPart::new(&there(at), engine.configuration()))
            .collect();
        let mut events = vec![(0, on(57), None), (1000, Kind::Values { part: 0, index: 0 }, None)];
        events.extend((1..).zip(cuts.windows(2)).map(|(index, pair)| {
            let over = f64::from(pair[1] - pair[0]);
            (u64::from(pair[0]), Kind::Values { part: 0, index }, Some(over))
        }));
        // Through the wait and the rise, with the pitch every sixteen samples.
        let mut out = render_over(&mut engine, &mut patches, &events, 1500);
        let mut heard = Vec::new();
        for sample in (1516..9000).step_by(16) {
            out.extend(render_over(&mut engine, &mut patches, &[], sample));
            heard.push(numbers(&engine)[0].0);
        }
        (out, heard)
    });
    let [(first, heard), (second, others)] = &renders;
    assert_alike(first, second, "a fade");
    assert_alike(heard, others, "a fade's pitches");
    // The vibrato is not there while the fade waits, and is at the end.
    let moves = |n: usize| (heard[n] - heard[0]).abs();
    assert!(moves(50) < 1e-12 && (400..460).any(|n| moves(n) > 1e-2));
}

/// A note that starts while the LFO follows a jump of its speed and a line of the host's beside that takes the LFO's laws
/// apart where the first of the two ends, of which nothing else that the note has tells it: an event that changes
/// nothing there, at which its stretches end in any case, makes no difference.
#[test]
fn a_note_that_starts_on_the_lfo_s_way_goes_on_where_that_turns() {
    let hastened = |speed: f64| {
        let mut part = Part::initial(true);
        swing(&mut part);
        for (name, value) in [("voice.lfo.speed", speed), ("voice.lfo.delay", 0.0)] {
            assert!(part.set_value(PartParameter::of_name(name).expect("a parameter"), value));
        }
        part
    };
    let renders = [false, true].map(|told| {
        let mut engine = engine(&seconds(0.01, 0.01), &hastened(20.0));
        let mut patches = [90.0, 50.0].map(|speed| CompiledPart::new(&hastened(speed), engine.configuration()));
        // Beside a note that sounds, without which the LFO would have its speeds at once.
        let mut events = vec![
            (0, on(45), None),
            (1000, Kind::Values { part: 0, index: 0 }, None),
            (1000, Kind::Values { part: 0, index: 1 }, Some(700.0)),
            (1100, on(57), None),
        ];
        if told {
            let still = Kind::Bend {
                to: To::Part(0),
                position: 0.0,
            };
            events.push((1480, still, None));
        }
        render_over(&mut engine, &mut patches, &events, 6000)
    });
    // The LFO itself comes out of the stretch where it is, so that the pitch alone is another over a few samples.
    let apart = renders[0].iter().zip(&renders[1]).map(|(a, b)| (a - b).abs());
    let apart = apart.fold(0.0, f64::at_least);
    assert!(apart <= 1e-12, "{apart:e}");
}

/// The tunes along a host's lines, which a note finds on their way at its start, each on its scale: A4 in hertz
/// and the master tune in cents.
#[test]
fn the_tunes_go_along_a_host_s_lines_on_their_scales() {
    let events = [
        (1000, Kind::A4 { hz: 460.0 }, Some(4000.0)),
        (1500, Kind::MasterTune { cents: 90.0 }, Some(2000.0)),
        (2000, on(57), None),
        // A whole patch leaves them.
        (2400, Kind::Patch { part: 0, index: 0 }, None),
        // A value of the plugin's own, which ends the host's line: a note after it has it at its start.
        (3000, Kind::MasterTune { cents: 30.0 }, None),
        (3001, on(64), None),
    ];
    let mut engine = engine(&seconds(0.01, 0.002), &Part::initial(true));
    let mut patches = [CompiledPart::new(&Part::initial(true), engine.configuration())];
    let pitch = |engine: &Engine, slot| {
        let at = Instant::at(engine.sample());
        let (voice, context) = (engine.voice_at(0, slot, at), engine.context_of(0, slot));
        let (voice, context) = (voice.expect("the voice"), context.expect("its context"));
        voice.probe(0, at, &context).expect("a probe").pitch
    };
    let a4 = |sample: f64| log2(20.0_f64.mul_add(((sample - 1000.0) / 4000.0).at_most(1.0), 440.0));
    for sample in [2001, 2500, 2999, 3002, 3240, 3481, 4000, 4999, 5000, 6000] {
        render_over(&mut engine, &mut patches, &events, sample);
        let now = f64::from(u32::try_from(sample).expect("a sample"));
        let hosted = |now: f64| 90.0 * ((now - 1500.0) / 2000.0).at_most(1.0);
        let own = ((now - 3000.0) / 480.0).clamp(0.0, 1.0);
        let cents = if sample <= 3000 {
            hosted(now)
        } else {
            (30.0 - hosted(3000.0)).mul_add(own, hosted(3000.0))
        };
        let first = (57.0 - 69.0) / 12.0 + a4(now) + cents / 1200.0;
        assert!((pitch(&engine, 0) - first).abs() <= 1e-13, "{sample}");
        if sample > 3001 {
            let second = (64.0 - 69.0) / 12.0 + a4(now) + 30.0 / 1200.0;
            assert!((pitch(&engine, 1) - second).abs() <= 1e-13, "{sample}");
        }
    }
}

/// A part's numbers come off a host's lines where a value of the plugin's own or a whole patch gives them others: a
/// note that starts from there on has these from its start.
#[test]
fn what_comes_at_once_ends_a_host_s_line() {
    for seed in 8180..8188 {
        let mut random = Random(seed);
        let settings = settings(&mut random, (0.1, 0.002));
        let [mut from, mut to] = [0; 2].map(|_| drawn_part(&mut random));
        for part in [&mut from, &mut to] {
            part.patch.voice.lfo.sync = true;
            if part.patch.voice.lfo.wave == Wave::SampleAndHold {
                part.patch.voice.lfo.wave = Wave::Triangle;
            }
        }
        // One toward whose value the line goes already would go on.
        let (last, _) = renewed(&mut random, &to, sounds, |_, _| true);
        from.note_shift = to.note_shift;
        let mut expected = engine(&settings, &last);
        let expected = render(&mut expected, &mut [], &[(1500, on(57))], 4000);
        for new in [Kind::Values { part: 0, index: 1 }, PATCH] {
            let mut given = engine(&settings, &from);
            let mut patches = [&to, &last].map(|part| CompiledPart::new(part, given.configuration()));
            let events = [(1000, VALUES, Some(4000.0)), (1200, new, None), (1500, on(57), None)];
            let output = render_over(&mut given, &mut patches, &events, 4000);
            assert_alike(&output, &expected, &format!("seed {seed}, {new:?}"));
        }
    }
}

/// A glide starts from the pitch heard, whatever the numbers that the voice's pitch goes by do: where TRANSPOSE is
/// on its way, a legato of a mono part and the follow of a poly one take the voice from where it is.
#[test]
fn a_glide_starts_from_the_pitch_heard_while_transpose_moves() {
    for (mono, follow, over) in [
        (true, false, None),
        (true, false, Some(4000.0)),
        (true, true, None),
        (true, true, Some(4000.0)),
        (false, true, None),
        (false, true, Some(4000.0)),
    ] {
        let mut from = Part::initial(true);
        let function = &mut from.function;
        function.portamento_time = value(50.0);
        if follow {
            function.portamento_mode = PortamentoMode::Follow;
        }
        if mono {
            function.polyphony = Polyphony::Mono;
        }
        // A release long enough for a poly part's note to be heard as the next starts.
        from.patch.voice.operators[0].envelope.rates[3] = value(20.0);
        let mut to = from.clone();
        to.patch.voice.transpose = value(48.0);
        let mut engine = engine(&seconds(0.05, 0.002), &from);
        let mut patches = [CompiledPart::new(&to, engine.configuration())];
        let mut events = vec![
            (
                0,
                Kind::Portamento {
                    to: To::Part(0),
                    on: true,
                },
                None,
            ),
            (0, on(50), None),
            (3000, VALUES, over),
            (4000, on(57), None),
        ];
        if !mono {
            events.insert(3, (3900, Kind::NoteOff { notes: Notes::ALL }, None));
        }
        let pitch = |engine: &Engine| {
            let at = Instant::at(engine.sample());
            let (voice, context) = (engine.voice_at(0, 0, at), engine.context_of(0, 0));
            let (voice, context) = (voice.expect("the voice"), context.expect("its context"));
            voice.probe(0, at, &context).expect("a probe").pitch
        };
        let label = format!("mono {mono}, follow {follow}, over {over:?}");
        render_over(&mut engine, &mut patches, &events, 4000);
        let before = pitch(&engine);
        render_over(&mut engine, &mut patches, &events, 4001);
        // A sample moves TRANSPOSE by a hundredth of a key at the most, and the glide by less than another.
        assert!(
            (pitch(&engine) - before).abs() < 2e-3,
            "{label}: {before}, {}",
            pitch(&engine)
        );
        // And to the key, wherever TRANSPOSE has come to.
        render_over(&mut engine, &mut patches, &events, 200_000);
        let there = (57.0 + 24.0 - 69.0) / 12.0 + log2(440.0);
        assert!((pitch(&engine) - there).abs() <= 1e-12, "{label}: {}", pitch(&engine));
    }
}

/// A note that starts on the way of a host's line glides from the pitch of the key before, as far as its own lies
/// from that where the line has come to.
#[test]
fn a_note_glides_from_the_key_before_while_a_host_s_line_shifts_it() {
    let mut from = Part::initial(true);
    from.function.portamento_time = value(50.0);
    let [mut transposed, mut shifted] = [from.clone(), from.clone()];
    transposed.patch.voice.transpose = value(48.0);
    shifted.note_shift = NoteShift::new(24.0).expect("a note shift");
    for (to, label) in [(transposed, "TRANSPOSE"), (shifted, "the note shift")] {
        let mut engine = engine(&seconds(0.05, 0.002), &from);
        let mut patches = [CompiledPart::new(&to, engine.configuration())];
        let pedal = Kind::Portamento {
            to: To::Part(0),
            on: true,
        };
        let events = [
            (0, pedal, None),
            (0, on(50), None),
            (3000, VALUES, Some(4000.0)),
            (5000, on(57), None),
        ];
        render_over(&mut engine, &mut patches, &events, 5001);
        let at = Instant::at(engine.sample());
        let (voice, context) = (engine.voice_at(0, 1, at), engine.context_of(0, 1));
        let (voice, context) = (voice.expect("the voice"), context.expect("its context"));
        let pitch = voice.probe(0, at, &context).expect("a probe").pitch;
        let before = (50.0 - 69.0) / 12.0 + log2(440.0);
        assert!((pitch - before).abs() < 2e-3, "{label}: {pitch}, {before}");
    }
}

/// An engine that is reset plays with what the lines went to from its first sample on.
#[test]
fn a_reset_ends_a_host_s_line() {
    let mut random = Random(8280);
    let settings = settings(&mut random, (0.01, 0.002));
    let [from, to] = [0; 2].map(|_| drawn_part(&mut random));
    let [mut given, mut expected] = [&from, &to].map(|part| engine(&settings, part));
    let mut patches = [CompiledPart::new(&to, given.configuration())];
    let events = [(0, on(57), None), (500, VALUES, Some(4000.0))];
    render_over(&mut given, &mut patches, &events, 1000);
    given.reset();
    let [given, expected] = [&mut given, &mut expected].map(|engine| render(engine, &mut [], &[(100, on(60))], 3000));
    assert_alike(&given, &expected, "after a reset");
}

/// A patch as a whole ends the lines of the LFO's speed and its delay too, a host's among them, the part's and a
/// note's own, though it has the values to which they go.
#[test]
fn a_patch_as_a_whole_ends_the_lines_of_the_lfo() {
    for (scope, over) in [(0, None), (0, Some(4000.0)), (1, None), (1, Some(4000.0))] {
        let mut settings = seconds(0.1, 0.002);
        let number = settings::number_of("lfo.scope").expect("a setting");
        assert!(settings.set(number, Value::Choice(scope)));
        let mut from = Part::initial(true);
        (from.patch.voice.lfo.speed, from.patch.voice.lfo.delay) = (value(20.0), value(30.0));
        let mut to = from.clone();
        (to.patch.voice.lfo.speed, to.patch.voice.lfo.delay) = (value(80.0), value(60.0));
        let mut engine = engine(&settings, &from);
        let mut patches = [&to, &to].map(|part| CompiledPart::new(part, engine.configuration()));
        let events = [(0, on(57), None), (1000, VALUES, over), (1200, PATCH, None)];
        render_over(&mut engine, &mut patches, &events, 1201);
        let voice = |engine: &Engine| engine.voice_at(0, 0, Instant::at(engine.sample())).expect("the voice");
        let told = |engine: &Engine, at: u64| {
            let at = Instant::at(at);
            let context = engine.context_of(0, 0).expect("a context");
            let own = voice(engine).own_lfo().copied();
            let lfo = own.unwrap_or(*context.lfo);
            (lfo.turns(at), lfo.fade(at))
        };
        let (start, _) = told(&engine, 1200);
        // A cycle at the speed of 80 lasts 1.3 thousand samples and more.
        let (later, _) = told(&engine, 1700);
        let gone = frequency(80.0) * 500.0 / RATE;
        assert!(
            (later - start - gone).abs() <= 1e-12,
            "scope {scope}, over {over:?}: {start}, {later}, {gone}"
        );
        // The delay's share so far went on at the length of its first stage at 30 up to the line and along it, and
        // goes on at the length at 60 from the patch on.
        let (first, second) = stages(60.0).expect("a delay");
        let full = |n: u64| told(&engine, n).1 >= 1.0;
        let rises = |n: u64| told(&engine, n).1 > 0.0;
        let begins = (1200..200_000).find(|&n| rises(n)).expect("a rise");
        let ends = (begins..400_000).find(|&n| full(n)).expect("its end");
        let rise = f64::from(u32::try_from(ends - begins).expect("a rise"));
        assert!(
            (rise - second * RATE).abs() <= 2.0,
            "scope {scope}, over {over:?}: {rise} of {first} and {second}"
        );
    }
}
