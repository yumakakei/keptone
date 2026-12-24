// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Steady stretches (docs/MATH.md §0.2, §16): a voice takes the samples in
//! which nothing of its laws changes by its phases' last increments and its
//! levels' closed forms, along a rates' key that holds still or moves, without the walk
//! of its pieces and the search for its corners, and many of them at once where no
//! event comes between them. `tests/signal.rs` holds what it gives to exact values;
//! here engines that play parts drawn on the instruments' scales, under settings drawn
//! among those that a stretch asks, go beside the same engines made to walk every
//! sample ([`Engine::walk`]), so that a corner that a stretch passes over shows itself
//! wherever it lies: their phases and gains, and their outputs where no loop makes more
//! of a rounding, lie within the bounds of both ways' roundings ([`common::beside`]),
//! in blocks of one sample, with an event at every sample, so that each is taken by
//! itself, and in blocks of random lengths, over which the voices are taken ahead of
//! the engine in runs; and so do designed cases whose corners lie where a stretch might
//! miss them, and every kind of feedback. Then which voices an event takes out of their
//! stretches; and how much of a note is steady: most of one whose pitch holds still, or
//! that the LFO or the pitch envelope moves.

mod common;

use common::beside::Beside;
use common::roundings::between_voices;
use common::scenario::value;
use common::{Random, scales};
use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, To};
use keptone_engine::lfo::frequency;
use keptone_engine::time::Instant;
use keptone_engine::{peg, portamento};
use keptone_math::MinMax;
use keptone_model::dx7ii::Index;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Mode, Wave};

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// What was seen of an engine's voices at the starts of its blocks, how many of them had
/// a sample to take and how many of these in a steady stretch, and at the blocks' ends,
/// over how many samples they had last been taken at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Count {
    taken: u64,
    steady: u64,
    ahead: u64,
}

impl Count {
    /// The share of the samples to take that were steady.
    fn share(self) -> f64 {
        let [steady, taken] =
            [self.steady, self.taken].map(|count| f64::from(u32::try_from(count).expect("a short test")));
        steady / taken
    }
}

/// So many samples of a held note in release, and a quarter of them in debug.
const fn long(samples: u64) -> u64 {
    if cfg!(debug_assertions) { samples / 4 } else { samples }
}

/// Makes an engine walk every sample, whatever its voices have done.
fn walking(engine: &Engine) -> Engine {
    let mut walked = engine.clone();
    walked.walk();
    walked
}

/// Asserts that an engine made to walk has no voice in a stretch.
fn assert_walks(engine: &Engine, voices: usize) {
    let mut total = Count::default();
    count(engine, voices, &mut total);
    assert_eq!(total.steady, 0);
}

/// Counts what each voice that sounds in the first part does with its next sample.
fn count(engine: &Engine, voices: usize, count: &mut Count) {
    let context = engine.context(0).expect("a part");
    let from = Instant::at(engine.sample().saturating_sub(1));
    for slot in 0..voices {
        let voice = engine.voice(0, slot).expect("a voice");
        if voice.note().is_some() && voice.ending().is_none() {
            count.taken += 1;
            count.steady += u64::from(voice.steady(from, &context));
        }
    }
}

/// How a render is cut into blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blocks {
    /// Of one sample each.
    Single,
    /// Of one sample each, with an event at every one, the release of a key that no test
    /// presses, which changes nothing but has the sample taken by itself.
    Busy,
    /// Of random lengths up to 300 samples, two thirds of them of 8 at most.
    Random,
    /// Of one sample each, with a master tune at every third that is not the one before,
    /// though it moves no pitch: every stretch ends there, and others begin wherever the
    /// laws' corners lie.
    Restless,
}

/// Renders so many samples of an input by an engine and by one made to walk each of them,
/// cut into blocks, holds each sample of the two outputs, and at each block's end what
/// the voices took and go on from, to their bounds, and gives what was seen of the
/// voices.
fn beside(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &[CompiledPart]),
    (samples, blocks): (u64, Blocks),
    (bounds, label): (&Beside, &str),
) -> Count {
    let voices = engine.configuration().voice_count;
    let mut walked = walking(engine);
    let (mut own, mut others) = (patches.to_vec(), patches.to_vec());
    let (mut total, mut random) = (Count::default(), Random(0x0062_6C6F_636B));
    let mut from = 0;
    while from < samples {
        count(engine, voices, &mut total);
        let longest = if blocks == Blocks::Random {
            [1, 8, 300][random.index(3)]
        } else {
            1
        };
        let to = samples.min(from + 1 + random.below(longest));
        let mut now: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (from..to).contains(at))
            .map(|&(at, kind)| Event {
                offset: u32::try_from(at - from).expect("a short block"),
                kind,
            })
            .collect();
        if blocks == Blocks::Restless && from % 3 == 0 {
            let cents = if from % 2 == 0 { 0.0 } else { f64::MIN_POSITIVE };
            now.push(Event {
                offset: 0,
                kind: Kind::MasterTune { cents },
            });
        }
        if blocks == Blocks::Busy {
            now.push(Event {
                offset: 0,
                kind: Kind::NoteOff {
                    notes: Notes::on(0, key(127)),
                },
            });
        }
        let length = usize::try_from(to - from).expect("a short block");
        let given = [(&mut *engine, &mut own), (&mut walked, &mut others)].map(|(engine, patches)| {
            let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
            engine.render(&now, patches, &mut [&mut left, &mut right]);
            left
        });
        let label = format!("{label}, {blocks:?}, samples {from} to {to}");
        for (&own, &other) in given[0].iter().zip(&given[1]) {
            bounds.assert_outputs([own, other], &label);
        }
        bounds.assert_taken(0, [engine, &walked], &label);
        bounds.assert_found(0, [engine, &walked], &label);
        if from % 16 == 0 || length > 1 {
            bounds.assert_states(0, [engine, &walked], &label);
        }
        assert_walks(&walked, voices);
        let ahead: usize = (0..voices).map(|slot| engine.ahead(0, slot)).sum();
        total.ahead += u64::try_from(ahead).expect("a count");
        from = to;
    }
    total
}

/// What drawn renders are beside what they always are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    /// Nothing.
    Plain,
    /// All of them restless ([`Blocks::Restless`]).
    Restless,
    /// Of controllers, bends, per-note pitches, volumes and κ that move from one value to the
    /// next over `control.glide_s` (MATH §7.1).
    Gliding,
}

/// Renders drawn parts of so many seeds from one on beside engines that walk each
/// sample ([`beside`]), a third of them in blocks of random lengths, or as `drawn` says,
/// and gives what was seen of the voices, and in how many
/// renders the outputs could be compared.
fn renders(first: u64, seeds: u64, drawn: Drawn) -> (Count, u64) {
    let samples = 5000;
    let (mut total, mut compared) = (Count::default(), 0);
    for seed in first..first + seeds {
        let mut random = Random(seed);
        let settings = scales::settings(&mut random);
        let rate = [44_100.0, 48_000.0, 96_000.0][random.index(3)];
        let mut parts: Vec<Part> = (0..4).map(|_| scales::part(&mut random)).collect();
        let mut configuration = Configuration::new(&settings, rate).expect("a configuration");
        if drawn == Drawn::Gliding {
            // Lengths over which the bend passes no step at a sample's instant, where its
            // pitch would belong to either side of the step.
            configuration.control_glide_s = [0.00031, 0.0031, 0.0207][random.index(3)];
            let algorithm = parts[0].patch.voice.algorithm;
            for part in &mut parts {
                part.function.pitch_bend_range = value([2.0, 12.0][random.index(2)]);
                part.function.pitch_bend_step = value([0.0, 0.0, 1.0, 2.5][random.index(4)]);
                // A patch of the same algorithm leads κ from its FB to the next's.
                if random.one_in(2) {
                    part.patch.voice.algorithm = algorithm;
                }
            }
        }
        let mut engine = Engine::prepared(configuration, &parts[..1]).expect("an engine");
        let patches: Vec<CompiledPart> = parts[1..]
            .iter()
            .map(|part| CompiledPart::new(part, &configuration))
            .collect();
        let mut events = scales::events(&mut random, samples, patches.len());
        if drawn == Drawn::Gliding {
            events.extend(scales::touches(&mut random, samples));
            events.sort_by_key(|&(at, _)| at);
        }
        let played: Vec<_> = parts.iter().map(|part| &part.patch.voice).collect();
        let bounds = Beside::new(&played, &configuration, samples, configuration.voice_count);
        let blocks = if drawn == Drawn::Restless {
            Blocks::Restless
        } else {
            [Blocks::Random, Blocks::Single, Blocks::Busy][usize::try_from(seed % 3).expect("a few")]
        };
        let seen = beside(
            &mut engine,
            (&events, &patches),
            (samples, blocks),
            (&bounds, &format!("seed {seed}")),
        );
        total.taken += seen.taken;
        total.steady += seen.steady;
        total.ahead += if blocks == Blocks::Random { seen.ahead } else { 0 };
        compared += u64::from(bounds.output().is_some());
    }
    (total, compared)
}

/// Drawn renders of so many seeds in release, and of a few of them in debug, more than an
/// eighth of whose samples are steady, whose voices are taken ahead over many samples, and
/// whose outputs are compared in a third, or in one of the few.
fn drawn_renders(first: u64) {
    let seeds = if cfg!(debug_assertions) { 12 } else { 36 };
    let (count, compared) = renders(first, seeds, Drawn::Plain);
    assert!(count.taken > 5000 * seeds / 3, "{count:?}");
    assert!(count.share() > 0.125, "{count:?}");
    // Some 100 blocks of a render, a third of whose ends show a run of many samples.
    assert!(count.ahead > 150 * seeds, "{count:?}");
    assert!(
        compared >= if cfg!(debug_assertions) { 1 } else { seeds / 3 },
        "{compared}"
    );
}

#[test]
fn drawn_voices_agree_steady_and_walked() {
    drawn_renders(1);
}

#[test]
fn further_drawn_voices_agree_steady_and_walked() {
    drawn_renders(1001);
}

#[test]
fn more_drawn_voices_agree_steady_and_walked() {
    drawn_renders(2001);
}

#[test]
fn stretches_that_begin_anywhere_agree_with_the_walk() {
    let seeds = if cfg!(debug_assertions) { 8 } else { 40 };
    let (count, compared) = renders(3001, seeds, Drawn::Restless);
    assert!(12 * count.steady > count.taken, "{count:?}");
    assert!(4 * compared >= seeds, "{compared}");
}

#[test]
fn drawn_voices_whose_controllers_move_agree_steady_and_walked() {
    let seeds = if cfg!(debug_assertions) { 9 } else { 60 };
    let (count, compared) = renders(4001, seeds, Drawn::Gliding);
    println!("{count:?}, {compared} compared");
    assert!(4 * count.steady > 3 * count.taken, "{count:?}");
    assert!(6 * compared >= seeds, "{compared}");
}

/// The share of a held note's samples from its 2000th on that are steady, under a
/// part changed so.
fn share(change: impl Fn(&mut Part)) -> f64 {
    let mut part = Part::initial(true);
    change(&mut part);
    let mut engine = Engine::new(&Settings::new(), 48_000.0, &[part]).expect("an engine");
    let note = [Event {
        offset: 0,
        kind: Kind::NoteOn {
            channel: 0,
            key: key(60),
            velocity: 100.0,
            id: None,
        },
    }];
    let mut total = Count::default();
    for n in 0..8000 {
        if n >= 2000 {
            count(&engine, 1, &mut total);
        }
        let (mut left, mut right) = ([0.0], [0.0]);
        engine.render(if n == 0 { &note } else { &[] }, &mut [], &mut [&mut left, &mut right]);
    }
    total.share()
}

#[test]
fn most_of_a_note_that_nothing_but_the_lfo_moves_is_steady() {
    // Held at its level; with every envelope on its way; and with a tremolo and a
    // vibrato of every wave, whose turns and edges alone are walked.
    assert!(share(|_| {}) > 0.99);
    let moving = |part: &mut Part| {
        for operator in &mut part.patch.voice.operators {
            operator.envelope.rates = [value(80.0), value(20.0), value(20.0), value(50.0)];
            operator.envelope.levels = [value(99.0), value(60.0), value(20.0), value(0.0)];
        }
    };
    assert!(share(moving) > 0.99);
    for wave in [
        Wave::Triangle,
        Wave::SawDown,
        Wave::SawUp,
        Wave::Square,
        Wave::Sine,
        Wave::SampleAndHold,
    ] {
        let tremolo = |part: &mut Part| {
            let voice = &mut part.patch.voice;
            voice.lfo.wave = wave;
            voice.lfo.speed = value(60.0);
            voice.lfo.amplitude_depth = value(50.0);
            voice.operators[0].amplitude_sensitivity = value(3.0);
        };
        let vibrato = |part: &mut Part| {
            let voice = &mut part.patch.voice;
            voice.lfo.wave = wave;
            voice.lfo.speed = value(60.0);
            voice.lfo.pitch_depth = value(20.0);
            voice.pitch_sensitivity = value(4.0);
        };
        let shares = [share(tremolo), share(vibrato)];
        assert!(shares.iter().all(|&share| share > 0.98), "{wave:?}: {shares:?}");
    }
    // A pitch envelope on its way, with every rate scaling at its most, whose corners in
    // the rates' key alone are walked with those of the pitch.
    let bent = |part: &mut Part| {
        let envelope = &mut part.patch.voice.pitch_envelope;
        envelope.rates = [value(40.0); 4];
        envelope.levels = [value(99.0), value(0.0), value(50.0), value(50.0)];
        for operator in &mut part.patch.voice.operators {
            operator.rate_scaling = value(7.0);
            operator.envelope.rates = [value(80.0), value(20.0), value(20.0), value(50.0)];
        }
    };
    assert!(share(bent) > 0.97);
}

/// A note's start on a key at a sample.
fn struck(at: u64, number: u8) -> (u64, Kind) {
    let kind = Kind::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 100.0,
        id: None,
    };
    (at, kind)
}

/// Holds a note of a part under settings and at a rate, as [`played`] plays it.
fn held(changes: &[(&str, Value)], rate: f64, part: &Part, number: u8, samples: u64) -> Count {
    played(changes, rate, part, &[struck(0, number)], samples)
}

/// Plays a part's events, a few notes at most, under settings and at a rate beside an engine
/// made to walk each sample ([`beside`]), in every way of cutting it into blocks, its
/// outputs compared, and gives what was seen of the voices, over how many samples they
/// were taken at once from the random blocks alone.
fn played(changes: &[(&str, Value)], rate: f64, part: &Part, events: &[(u64, Kind)], samples: u64) -> Count {
    let mut settings = Settings::new();
    for &(name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let engine = Engine::new(&settings, rate, core::slice::from_ref(part)).expect("an engine");
    let voice = &part.patch.voice;
    let notes = events.iter().filter(|(_, kind)| matches!(kind, Kind::NoteOn { .. }));
    let bounds = Beside::new(&[voice], engine.configuration(), samples, notes.count());
    let label = format!(
        "{:?}, algorithm {}, FB {}",
        voice.lfo.wave,
        voice.algorithm.number(),
        voice.feedback.get()
    );
    assert!(bounds.output().is_some(), "{label}");
    let mut total = Count::default();
    for blocks in [Blocks::Single, Blocks::Busy, Blocks::Random] {
        let seen = beside(&mut engine.clone(), (events, &[]), (samples, blocks), (&bounds, &label));
        total.taken += seen.taken;
        total.steady += seen.steady;
        total.ahead = seen.ahead;
    }
    total
}

/// Where an edge of the LFO's wave lies at a sample's instant exactly, the sample
/// that ends there is walked as one that nothing divides, and the next already takes
/// the wave's value after the edge.
#[test]
fn an_edge_at_a_sample_s_instant_changes_the_next_sample() {
    // 64 samples a period, exactly.
    let speed = 99.0;
    let rate = 64.0 * frequency(speed);
    let settings = [
        ("engine.oversampling", Value::Integer(1)),
        ("output.discontinuity_reach", Value::Integer(0)),
    ];
    for wave in [Wave::SampleAndHold, Wave::Square, Wave::SawDown, Wave::Triangle] {
        let mut part = Part::initial(true);
        let voice = &mut part.patch.voice;
        voice.lfo.wave = wave;
        voice.lfo.speed = value(speed);
        voice.lfo.pitch_depth = value(60.0);
        voice.pitch_sensitivity = value(5.0);
        let total = held(&settings, rate, &part, 30, long(4000));
        assert!(total.share() > 0.75, "{wave:?}: {total:?}");
    }
}

/// Where a segment of the pitch envelope ends at a sample's instant exactly, the rates'
/// key at the end of the sample that ends there rounds apart from the key that holds
/// still from there on, and the next sample already takes the speeds at the latter.
#[test]
fn a_pitch_envelope_may_come_to_rest_at_a_sample_s_instant() {
    let settings = [("engine.oversampling", Value::Integer(1))];
    // Whole numbers of samples from its level at rest to its first, by steps that round.
    for (transpose, samples) in [(20.3, 705.0), (20.3, 810.0), (20.1, 1153.0), (20.3, 1377.0)] {
        let rate = samples * peg::speed(50.0) / (peg::level(60.0) - peg::level(50.0));
        let mut part = Part::initial(true);
        let voice = &mut part.patch.voice;
        voice.transpose = value(transpose);
        voice.pitch_envelope.rates = [value(50.0); 4];
        voice.pitch_envelope.levels = [value(60.0), value(60.0), value(60.0), value(50.0)];
        for (operator, scaling) in voice.operators.iter_mut().zip([7.0, 6.0, 5.0, 4.0, 3.0, 2.0]) {
            operator.output_level = value(90.0);
            operator.rate_scaling = value(scaling);
            operator.envelope.rates = [value(70.0), value(30.0), value(20.0), value(50.0)];
            operator.envelope.levels = [value(99.0), value(60.0), value(20.0), value(0.0)];
        }
        let total = held(&settings, rate, &part, 57, long(6000));
        assert!(total.share() > 0.95, "{transpose}: {total:?}");
    }
}

/// Where a glissando steps at a sample's instant exactly, the sample that ends there takes
/// the speeds at the key before the step to its end, and no stretch goes on from there at
/// them: the next takes the speeds at the key after it.
#[test]
fn a_glissando_may_step_at_a_sample_s_instant() {
    let time = 40.0;
    // Whole numbers of samples a key, 36 keys a second at an octave a second.
    let keys = 36.0 * portamento::speed(time).expect("a speed");
    let mut part = Part::initial(true);
    part.function.portamento_time = value(time);
    part.function.glissando = true;
    for (operator, scaling) in part
        .patch
        .voice
        .operators
        .iter_mut()
        .zip([7.0, 6.0, 5.0, 4.0, 3.0, 2.0])
    {
        operator.output_level = value(90.0);
        operator.rate_scaling = value(scaling);
        operator.envelope.rates = [value(60.0), value(25.0), value(20.0), value(50.0)];
        operator.envelope.levels = [value(99.0), value(40.0), value(20.0), value(0.0)];
    }
    let pedal = Kind::Portamento {
        to: To::Channel(0),
        on: true,
    };
    let settings = [("engine.oversampling", Value::Integer(1))];
    for (samples, from, to) in [(512.0, 40, 52), (1024.0, 76, 70)] {
        let events = [(0, pedal), struck(0, from), struck(300, to)];
        let total = played(&settings, samples * keys, &part, &events, long(12_000));
        assert!(total.share() > 0.95, "{samples}, {from} to {to}: {total:?}");
    }
}

/// Where a pitch envelope or a portamento moves the rates' key, each envelope goes on by
/// its progress along the key from the stretch's start (MATH §4.7), and a stretch ends
/// before the key crosses a corner of an envelope's speed: under both laws of the speed,
/// at whole steps of the rates' scales and between them, in waits and in moves, at rate
/// scalings that keep every envelope apart, with loops that lag by substeps inside the
/// samples, and with a tremolo.
#[test]
fn a_stretch_follows_the_rates_key() {
    let moving = |rates: [f64; 4], feedback: f64| {
        let mut part = Part::initial(true);
        let voice = &mut part.patch.voice;
        voice.feedback = value(feedback);
        voice.lfo.speed = value(45.0);
        voice.lfo.amplitude_depth = value(60.0);
        for (operator, scaling) in voice.operators.iter_mut().zip([7.0, 5.0, 3.0, 1.0, 0.0, 6.5]) {
            operator.output_level = value(90.0);
            operator.rate_scaling = value(scaling);
            operator.envelope.rates = rates.map(value);
            operator.envelope.levels = [value(99.0), value(72.0), value(72.0), value(0.0)];
        }
        voice.operators[2].amplitude_sensitivity = value(2.0);
        voice.operators[5].output_level = value(97.0);
        part
    };
    let bent = |mut part: Part| {
        let envelope = &mut part.patch.voice.pitch_envelope;
        envelope.rates = [value(75.0), value(60.0), value(45.0), value(50.0)];
        envelope.levels = [value(85.0), value(20.0), value(60.0), value(50.0)];
        part
    };
    for law in 0..2 {
        let settings = [("eg.rate_law", Value::Choice(law))];
        for (rates, feedback) in [
            ([80.0, 45.0, 30.0, 40.0], 3.5),
            ([70.5, 52.25, 41.0, 40.0], 4.4),
            ([99.0, 60.0, 20.0, 40.0], -11.0),
        ] {
            let total = held(&settings, 48_000.0, &bent(moving(rates, feedback)), 57, long(6000));
            assert!(
                total.share() > 0.9 && total.ahead > long(700),
                "{law}, {rates:?}: {total:?}"
            );
            // A second note that glides from the first, by the law of MATH §7.3 and by
            // whole keys.
            for glissando in [false, true] {
                let mut part = moving(rates, feedback);
                part.function.portamento_time = value(70.0);
                part.function.glissando = glissando;
                let pedal = Kind::Portamento {
                    to: To::Channel(0),
                    on: true,
                };
                let events = [(0, pedal), struck(0, 40), struck(500, 76)];
                let total = played(&settings, 48_000.0, &part, &events, long(5000));
                // Under the exponential law a glide is walked.
                let least = if law == 0 || glissando { 0.8 } else { 0.4 };
                assert!(total.share() > least, "{law}, {rates:?}, {glissando}: {total:?}");
                // And against a pitch envelope that rises, so that the key turns some 400
                // samples after its key-on.
                let mut part = bent(part);
                part.function.portamento_time = value(30.0);
                let envelope = &mut part.patch.voice.pitch_envelope;
                (envelope.rates[0], envelope.levels[0]) = (value(94.0), value(99.0));
                let events = [(0, pedal), struck(0, 76), struck(500, 70)];
                let total = played(&settings, 48_000.0, &part, &events, long(5000));
                assert!(total.share() > least, "{law}, {rates:?}, {glissando}: {total:?}");
            }
        }
    }
}

/// Where the rates' key takes no part of the pitch, a pitch envelope on its way leaves a
/// voice steady between its corners: after the sample in which a segment ends, the
/// samples and the relaxation's substeps inside them take the segment that began there.
#[test]
fn a_pitch_envelope_s_segments_go_on_in_a_stretch() {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    // A loop that lags, below a loop gain of 1.
    voice.feedback = value(4.2);
    voice.operators[5].output_level = value(99.0);
    voice.pitch_envelope.rates = [value(85.0), value(75.0), value(70.0), value(50.0)];
    voice.pitch_envelope.levels = [value(75.0), value(40.0), value(60.0), value(50.0)];
    let settings = [("scaling.rate_key", Value::Choice(1))];
    let total = held(&settings, 48_000.0, &part, 48, long(12_000));
    assert!(total.share() > 0.99, "{total:?}");
}

/// A sine of more than two turns a sample splits no sample, and the walk of each takes
/// as many of its periods together as the pitch of the voice's highest operator allows
/// (MATH §2.5), in a stretch as outside one.
#[test]
fn a_sine_of_many_turns_a_sample_is_summed_as_the_walk_sums_it() {
    let rate = 48_000.0;
    let (mut low, mut high) = (0.0, 1e30);
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        if frequency(middle) < 100.5 * rate {
            low = middle;
        } else {
            high = middle;
        }
    }
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.lfo.wave = Wave::Sine;
    voice.lfo.speed = value(high);
    voice.lfo.delay = value(0.0);
    voice.lfo.pitch_depth = value(99.0);
    voice.pitch_sensitivity = value(7.0);
    // OP2 fixed at some 1020 octaves, where 100 periods taken together would pass the
    // highest pitch.
    let fixed = &mut voice.operators[1];
    fixed.mode = Mode::Fixed;
    fixed.coarse = value(3.0);
    fixed.fine = value(100.0 * (1020.0 / core::f64::consts::LOG2_10 - 3.0));
    let total = held(&[("engine.oversampling", Value::Integer(1))], rate, &part, 60, 1000);
    assert!(total.share() > 0.9, "{total:?}");
}

/// A run takes every kind of feedback as its samples take it one at a time: loops of
/// two and of three operators and a self-loop, under each model, of loop gains that fall
/// from close below 1 through the relaxation's onset, of either sign; and self-loops
/// under a vibrato, one that lags and one whose frequency goes back and forth over the
/// one from which its band-limited form needs more harmonics than the point form's tail
/// leaves (MATH §9.5).
#[test]
fn a_run_takes_every_feedback_as_its_samples_do() {
    let falling = |algorithm: u8, feedback: f64| {
        let mut part = Part::initial(true);
        let voice = &mut part.patch.voice;
        voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
        voice.feedback = value(feedback);
        for operator in &mut voice.operators {
            operator.output_level = value(97.0);
            operator.envelope.rates = [value(90.0), value(55.0), value(40.0), value(60.0)];
            operator.envelope.levels = [value(99.0), value(75.0), value(40.0), value(0.0)];
        }
        part
    };
    for model in 0..3 {
        let settings = [("feedback.model", Value::Choice(model))];
        for (algorithm, feedbacks) in [(1, [4.4, 3.0, -11.0]), (4, [0.1, 0.05, -0.1]), (6, [1.0, 0.5, -1.0])] {
            for feedback in feedbacks {
                let total = held(&settings, 48_000.0, &falling(algorithm, feedback), 50, long(4000));
                assert!(
                    total.share() > 0.95 && total.ahead > long(700),
                    "{algorithm}, FB {feedback}: {total:?}"
                );
            }
        }
    }
    for feedback in [4.0, 4.4] {
        let mut part = falling(1, feedback);
        let voice = &mut part.patch.voice;
        for operator in &mut voice.operators {
            operator.envelope.levels = [value(99.0); 4];
        }
        voice.lfo.speed = value(80.0);
        voice.lfo.pitch_depth = value(99.0);
        voice.pitch_sensitivity = value(7.0);
        let total = held(&[], 48_000.0, &part, 72, long(6000));
        assert!(total.share() > 0.9 && total.ahead > long(1000), "{total:?}");
    }
}

/// A run leaves the feedback as its samples leave it one at a time, after every block:
/// its states, and whether the relaxation lagged over the last sample, which it no longer
/// does once its loop gain has fallen through the onset (MATH §9.6), nor in silence.
#[test]
fn a_run_leaves_the_feedback_as_its_samples_do() {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.feedback = value(4.2);
    voice.operators[5].output_level = value(99.0);
    for operator in &mut voice.operators {
        operator.envelope.rates = [value(99.0), value(35.0), value(75.0), value(60.0)];
        operator.envelope.levels = [value(99.0), value(90.0), value(0.0), value(0.0)];
    }
    let mut engine = Engine::new(&Settings::new(), 48_000.0, core::slice::from_ref(&part)).expect("an engine");
    let bound = between_voices([&part.patch.voice], engine.configuration(), 48_000);
    assert!(bound < 1e-4, "{bound:e}");
    let mut walked = walking(&engine);
    let note = [Event {
        offset: 0,
        kind: Kind::NoteOn {
            channel: 0,
            key: key(60),
            velocity: 100.0,
            id: None,
        },
    }];
    let mut random = Random(0x6C65_6674);
    // The blocks after which the loop lagged, did not lag, and was silent.
    let (mut lags, mut stands, mut silences) = (0, 0, 0);
    let mut from = 0;
    while from < 48_000 {
        let length = 1 + random.index(300);
        let events: &[Event] = if from == 0 { &note } else { &[] };
        let [own, other] = [&mut engine, &mut walked].map(|engine| {
            let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
            engine.render(events, &mut [], &mut [&mut left, &mut right]);
            let voice = engine.voice(0, 0).expect("a voice");
            let states: Vec<f64> = voice.memory().states().collect();
            let silent = voice.outputs().iter().all(|&output| output == 0.0);
            (states, voice.memory().lagging(5), silent)
        });
        from += length;
        let label = format!("after {from} samples");
        for (a, b) in own.0.iter().zip(&other.0) {
            assert!((a - b).abs() <= bound, "{label}: {a:e} against {b:e}");
            assert!(!own.2 || *a == 0.0, "{label}: {a:e} in silence");
        }
        assert_eq!((own.1, own.2), (other.1, other.2), "{label}");
        lags += u32::from(own.1);
        stands += u32::from(!own.1 && !own.2);
        silences += u32::from(own.2);
    }
    assert!(lags > 5 && stands > 5 && silences > 20, "{lags}, {stands}, {silences}");
}

/// Where a controller below its scale puts the EG bias past the room that the LFO's depth
/// has beside it, the wave scales what is left of that room, below 0, though no depth is
/// given (MATH §7.2): no level holds still.
#[test]
fn a_bias_beyond_its_room_gives_the_wave_a_part() {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.lfo.speed = value(70.0);
    voice.operators[0].amplitude_sensitivity = value(2.0);
    let function = &mut part.function;
    function.breath_controller.range = value(99.0);
    function.breath_controller.assign.eg_bias = true;
    let engine = Engine::new(&Settings::new(), 48_000.0, core::slice::from_ref(&part)).expect("an engine");
    let bounds = Beside::new(&[&part.patch.voice], engine.configuration(), 6000, 1);
    let first = [
        Kind::Controller {
            to: To::Channel(0),
            controller: Controller::Breath,
            position: -0.5,
        },
        Kind::NoteOn {
            channel: 0,
            key: key(60),
            velocity: 100.0,
            id: None,
        },
    ];
    for blocks in [Blocks::Single, Blocks::Random] {
        let events = first.map(|kind| (0, kind));
        let total = beside(
            &mut engine.clone(),
            (&events, &[]),
            (6000, blocks),
            (&bounds, "a bias beyond its room"),
        );
        assert!(total.share() > 0.8, "{total:?}");
    }
    // The wave moves the gain.
    let mut walked = walking(&engine);
    let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
    for n in 0..6000 {
        let events = first.map(|kind| Event { offset: 0, kind });
        let events: &[Event] = if n == 0 { &events } else { &[] };
        let (mut left, mut right) = ([0.0], [0.0]);
        walked.render(events, &mut [], &mut [&mut left, &mut right]);
        if n >= 1000 {
            let at = Instant::at(walked.sample() - 1);
            let taken = walked.voice(0, 0).and_then(|voice| voice.recorded(0, at));
            let gain = taken.expect("a sample").after.1;
            (least, most) = (least.at_most(gain), most.at_least(gain));
        }
    }
    assert!(most > 1.01 * least, "{least:e} to {most:e}");
}

/// As an LFO's fade rises, the depth of its vibrato saturates where a controller adds
/// to it, and that of its tremolo meets the room that the EG bias leaves it (MATH §0.7,
/// §7.2), or the rise comes to its end: a stretch ends before the sample in which any of
/// these happens, whose walk finds the kink that it makes (§10.10).
#[test]
fn a_rise_s_corners_are_walked() {
    let mut settings = Settings::new();
    for (name, value) in [
        ("engine.oversampling", Value::Integer(1)),
        ("lfo.scope", Value::Choice(1)),
    ] {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    // The parts' controllers: the wheel on the pitch, or on the tremolo with the breath
    // on the bias.
    let part = |vibrato: bool| {
        let mut part = Part::initial(true);
        let voice = &mut part.patch.voice;
        voice.lfo.speed = value(80.0);
        voice.lfo.delay = value(5.0);
        voice.lfo.sync = true;
        if vibrato {
            voice.lfo.pitch_depth = value(99.0);
            voice.pitch_sensitivity = value(5.0);
        } else {
            voice.lfo.amplitude_depth = value(99.0);
            voice.operators[0].amplitude_sensitivity = value(3.0);
        }
        let function = &mut part.function;
        function.modulation_wheel.range = value(99.0);
        function.modulation_wheel.assign.pitch = vibrato;
        function.modulation_wheel.assign.amplitude = !vibrato;
        function.breath_controller.range = value(99.0);
        function.breath_controller.assign.eg_bias = true;
        part
    };
    for (vibrato, wheel, breath) in [
        // To its end with nothing in its way.
        (true, 0.0, 0.0),
        (false, 0.0, 0.0),
        (true, 0.4, 0.0),
        (true, 0.7, 0.0),
        (false, 0.4, 0.0),
        (false, 0.0, 0.6),
        (false, 0.3, 0.8),
    ] {
        let part = part(vibrato);
        let engine = Engine::new(&settings, 48_000.0, core::slice::from_ref(&part)).expect("an engine");
        let samples = 5000;
        let bounds = Beside::new(&[&part.patch.voice], engine.configuration(), samples, 1);
        let controller = |controller: Controller, position: f64| Kind::Controller {
            to: To::Channel(0),
            controller,
            position,
        };
        let note = Kind::NoteOn {
            channel: 0,
            key: key(50),
            velocity: 100.0,
            id: None,
        };
        let first = [
            controller(Controller::Wheel, wheel),
            controller(Controller::Breath, breath),
            note,
        ];
        let label = format!("a vibrato: {vibrato}, the wheel at {wheel}, the breath at {breath}");
        for blocks in [Blocks::Single, Blocks::Random] {
            let events = first.map(|kind| (0, kind));
            let total = beside(
                &mut engine.clone(),
                (&events, &[]),
                (samples, blocks),
                (&bounds, &label),
            );
            assert!(total.share() > 0.9, "{label}: {total:?}");
        }
        // The fade rises over many of the samples.
        let mut engine = engine;
        let mut rises = 0;
        for block in 0..samples / 50 {
            let events = first.map(|kind| Event { offset: 0, kind });
            let (mut left, mut right) = ([0.0; 50], [0.0; 50]);
            let events: &[Event] = if block == 0 { &events } else { &[] };
            engine.render(events, &mut [], &mut [&mut left, &mut right]);
            let context = engine.context(0).expect("a part");
            let at = Instant::at(engine.sample() - 1);
            let controls = engine.voice(0, 0).and_then(|voice| voice.controls(at, &context));
            rises += u32::from(controls.is_some_and(|controls| controls.fade > 0.0 && controls.fade < 1.0));
        }
        assert!(rises > 20, "{label}: {rises}");
    }
}

/// An event ends the stretches of the voices that it changes, and leaves those of
/// the others as they are: a note's its own voice's, a channel's controller or bend
/// those of the parts that receive it, and the master tune every voice's.
#[test]
fn an_event_ends_the_stretches_of_the_voices_that_it_changes_alone() {
    let part = |channel: u8| {
        let mut part = Part::initial(true);
        part.omni = false;
        part.channel = Index::new(channel).expect("a channel");
        part.function.modulation_wheel.assign.pitch = true;
        part
    };
    let parts = [part(0), part(1)];
    let engine = Engine::new(&Settings::new(), 48_000.0, &parts).expect("an engine");
    let on = |channel: u8, number: u8| Kind::NoteOn {
        channel,
        key: key(number),
        velocity: 100.0,
        id: None,
    };
    let patches = [CompiledPart::new(&parts[0], engine.configuration())];
    // The slots' voices that are still in a stretch after an event at a sample at
    // which every voice was in one: the first part's two notes, the second's one.
    let left = |kind: Kind| {
        let mut engine = engine.clone();
        let mut patches = patches.to_vec();
        let mut render = |engine: &mut Engine, kinds: &[Kind]| {
            let events: Vec<Event> = kinds.iter().map(|&kind| Event { offset: 0, kind }).collect();
            let (mut left, mut right) = ([0.0], [0.0]);
            engine.render(&events, &mut patches, &mut [&mut left, &mut right]);
        };
        let steady = |engine: &Engine| {
            [(0, 0), (0, 1), (1, 0)].map(|(part, slot)| {
                let from = Instant::at(engine.sample().saturating_sub(1));
                let context = engine.context(part).expect("a part");
                engine.voice(part, slot).expect("a voice").steady(from, &context)
            })
        };
        render(&mut engine, &[on(0, 60), on(0, 64), on(1, 67)]);
        for _ in 0..3000 {
            render(&mut engine, &[]);
        }
        assert_eq!(steady(&engine), [true; 3]);
        render(&mut engine, &[kind]);
        steady(&engine)
    };
    let bend = |channel: u8, position: f64| Kind::Bend {
        to: To::Channel(channel),
        position,
    };
    let wheel = |channel: u8, position: f64| Kind::Controller {
        to: To::Channel(channel),
        controller: Controller::Wheel,
        position,
    };
    let per_note = |id: Option<u64>| Kind::PerNote {
        notes: Notes {
            id,
            ..Notes::on(0, key(64))
        },
        keys: 0.5,
    };
    let own = |controller: Controller| Kind::NoteController {
        notes: Notes::on(0, key(64)),
        controller,
        position: 0.5,
    };
    let to = To::Channel(0);
    for (kind, expected) in [
        // What changes one voice.
        (per_note(None), [true, false, true]),
        (own(Controller::Wheel), [true, false, true]),
        (
            Kind::Volume {
                notes: Notes::on(0, key(64)),
                volume: 0.5,
            },
            [true, false, true],
        ),
        (
            Kind::NoteOff {
                notes: Notes::on(0, key(60)),
            },
            [false, true, true],
        ),
        // What changes a part's.
        (bend(0, 0.5), [false, false, true]),
        (wheel(1, 0.5), [true, true, false]),
        (Kind::Patch { part: 0, index: 0 }, [false, false, true]),
        // What changes every voice.
        (Kind::MasterTune { cents: 10.0 }, [false; 3]),
        // What changes none: a channel that no part receives, a position that a
        // controller has already, one of a controller that is assigned to nothing, a
        // pedal and a foot switch, what scales a part's output, and a note that no voice
        // plays.
        (own(Controller::Breath), [true; 3]),
        (bend(5, 0.5), [true; 3]),
        (bend(0, 0.0), [true; 3]),
        (wheel(0, 0.0), [true; 3]),
        (Kind::Sustain { to, on: true }, [true; 3]),
        (Kind::Portamento { to, on: true }, [true; 3]),
        (Kind::PartVolume { to, position: 0.5 }, [true; 3]),
        (Kind::Expression { to, position: 0.5 }, [true; 3]),
        (per_note(Some(3)), [true; 3]),
    ] {
        assert_eq!(left(kind), expected, "{kind:?}");
    }
}
