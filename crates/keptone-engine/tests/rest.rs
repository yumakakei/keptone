// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Silence and reset (docs/MATH.md §0.3, §13.4, §16). An engine, which passes over the
//! silence between its events at once and takes its voices over stretches of time as long as
//! their laws let them be, against the same engine with events among them that say what is so
//! already, each of which has every voice come to its sample first: one signal within the bounds
//! of both's roundings ([`common::roundings`], [`common::beside`]), for input drawn on the
//! instruments' scales and for notes that come out of silences of every length, the LFO, its
//! draws and the oscillators running on through them, and events that change what is silent
//! within them; and which slots are awake. And an engine that has played input and is reset
//! ([`Engine::reset`]) against one just prepared: what each number of its state starts from, and
//! the same signal of the input that comes after, whatever was sounding, pressed or on its way
//! when it was reset. `tests/signal.rs` holds notes with silences between them to their exact
//! values.

mod common;

use common::beside::Beside;
use common::roundings::{assert_renders, between_renders, differ};
use common::scenario::settings_of;
use common::{Drawn, Random, drawn, says_the_same, scales, state};
use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, To};
use keptone_math::MinMax;
use keptone_model::function::Polyphony;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter, Voice as VoiceData, Wave};

/// The host rate of the tests that draw none.
const RATE: f64 = 48_000.0;

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A note's start on a channel.
fn on(channel: u8, number: u8) -> Kind {
    Kind::NoteOn {
        channel,
        key: key(number),
        velocity: 100.0,
        id: None,
    }
}

/// A note's release on a channel.
fn off(channel: u8, number: u8) -> Kind {
    Kind::NoteOff {
        notes: Notes::on(channel, key(number)),
    }
}

/// Renders the host samples from `from` up to `to` in blocks of so many at most,
/// the events at their absolute host samples, each block beginning where `cuts` says so with
/// one that says again how the master tune is, and gives both channels' samples.
fn render(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    (from, to): (u64, u64),
    block: u64,
    cuts: bool,
) -> Vec<[f64; 2]> {
    let mut given = Vec::new();
    let mut first = from;
    while first < to {
        let length = block.min(to - first);
        let tuned = events.iter().rev().find_map(|&(at, kind)| match kind {
            Kind::MasterTune { cents } if at < first => Some(cents),
            _ => None,
        });
        let again = Kind::MasterTune {
            cents: tuned.unwrap_or(0.0),
        };
        let mut within: Vec<Event> = Vec::new();
        within.extend(cuts.then_some(Event::at(0, again)));
        let given_there = events.iter().filter(|(at, _)| (first..first + length).contains(at));
        within
            .extend(given_there.map(|&(at, kind)| Event::at(u32::try_from(at - first).expect("a short block"), kind)));
        let size = usize::try_from(length).expect("a short block");
        // What a channel held before is overwritten, silence too.
        let (mut left, mut right) = (vec![7.0; size], vec![7.0; size]);
        engine.render(&within, patches, &mut [&mut left, &mut right]);
        given.extend(left.into_iter().zip(right).map(|(a, b)| [a, b]));
        first += length;
    }
    given
}

/// One channel of a render.
fn channel(frames: &[[f64; 2]], of: usize) -> Vec<f64> {
    frames.iter().map(|frame| frame[of]).collect()
}

/// Asserts that two renders of both channels lie within a bound of each other.
#[track_caller]
fn assert_frames(given: &[[f64; 2]], expected: &[[f64; 2]], bound: f64, label: &str) {
    for of in 0..2 {
        assert_renders(&channel(given, of), &channel(expected, of), bound, label);
    }
}

/// Asserts that an engine gives the signal over so many host samples that a copy of it
/// gives that is cut at each block of `cutting` samples, within a bound.
fn assert_the_same(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &[CompiledPart]),
    samples: u64,
    (block, cutting): (u64, u64),
    (bound, label): (f64, &str),
) {
    let mut other = engine.clone();
    let (mut own, mut others) = (patches.to_vec(), patches.to_vec());
    let given = render(engine, (events, &mut own), (0, samples), block, false);
    let expected = render(&mut other, (events, &mut others), (0, samples), cutting, true);
    assert_frames(&given, &expected, bound, label);
    assert_eq!(engine.sample(), other.sample(), "{label}");
}

/// A part drawn on the scales ([`scales`]) under settings drawn beside it, with two more
/// for its events to bring in, and the events.
struct Scaled {
    engine: Engine,
    parts: Vec<Part>,
    patches: Vec<CompiledPart>,
    events: Vec<(u64, Kind)>,
}

impl Scaled {
    /// The draw of a seed, over so many host samples.
    fn new(seed: u64, samples: u64) -> Self {
        let mut random = Random(seed);
        let settings = scales::settings(&mut random);
        let mut parts: Vec<Part> = (0..3).map(|_| scales::part(&mut random)).collect();
        // The edges of every other have factors of their own.
        let mut own = Random(!seed);
        for part in parts.iter_mut().filter(|_| seed.is_multiple_of(2)) {
            scales::factors(part, &mut own);
        }
        let engine = Engine::new(&settings, RATE, &parts[..1]).expect("an engine");
        let patches = parts[1..]
            .iter()
            .map(|part| CompiledPart::new(part, engine.configuration()))
            .collect::<Vec<_>>();
        let events = scales::events(&mut random, samples, patches.len());
        Self {
            engine,
            parts,
            patches,
            events,
        }
    }

    /// How far apart two engines that play it may lie after so many host samples.
    fn bounds(&self, samples: u64) -> Beside {
        let patches: Vec<&VoiceData> = self.parts.iter().map(|part| &part.patch.voice).collect();
        let configuration = self.engine.configuration();
        Beside::new(&patches, configuration, samples, configuration.voice_count)
    }
}

/// Falls of a gain by 52 octaves in 15 samples, which no one series holds, from a level far beyond the scale: notes
/// from every place of a quantum on, so that some of their falls lie within one.
#[test]
fn a_fall_through_a_quantum_is_the_same_wherever_it_is_cut() {
    let mut part = Part::initial(true);
    let operator = &mut part.patch.voice.operators[0];
    operator.output_level = value(400.0);
    operator.envelope.levels = [99.0, 0.0, 0.0, 0.0].map(value);
    operator.envelope.rates = [137.0, 137.0, 99.0, 99.0].map(value);
    let settings = settings_of(&[("output.gain", Value::Number(1e-12))]);
    let mut engine = Engine::new(&settings, RATE, core::slice::from_ref(&part)).expect("an engine");
    let bound = between_renders([&part], engine.configuration(), 600);
    let notes = (0..16).flat_map(|n| [(601 * n, on(0, 60)), (601 * n + 500, off(0, 60))]);
    let events: Vec<(u64, Kind)> = notes.collect();
    assert_the_same(&mut engine, (&events, &[]), 10_000, (512, 1), (bound, "a fall"));
}

/// Renders drawn parts of so many seeds from one on in blocks, beside engines that
/// are cut at each of some samples, their voices compared after each block and their
/// outputs where they can be; gives in how many renders they could.
fn drawn_renders(first: u64, count: u64) -> u64 {
    let samples = 4000;
    let mut compared = 0;
    for seed in first..first + count {
        let mut drawn = Scaled::new(seed, samples);
        let bounds = drawn.bounds(samples);
        let mut other = drawn.engine.clone();
        let mut others = drawn.patches.clone();
        let mut random = Random(!seed);
        let mut done = 0;
        while done < samples {
            let to = (done + 16 * (1 + random.below(44))).min(samples);
            let cutting = 1 + random.below(40);
            let given = render(
                &mut drawn.engine,
                (&drawn.events, &mut drawn.patches),
                (done, to),
                700,
                false,
            );
            let expected = render(&mut other, (&drawn.events, &mut others), (done, to), cutting, true);
            let label = format!("seed {seed}, samples {done} to {to}");
            for (given, expected) in given.iter().zip(&expected) {
                bounds.assert_outputs([given[0], expected[0]], &label);
            }
            bounds.assert_states(0, [&drawn.engine, &other], &label);
            done = to;
        }
        compared += u64::from(bounds.output().is_some());
    }
    compared
}

#[test]
fn a_drawn_render_is_the_same_wherever_it_is_cut() {
    let compared = drawn_renders(7000, 30);
    assert!(compared >= 5, "{compared}");
}

#[test]
fn a_further_drawn_render_is_the_same_wherever_it_is_cut() {
    let compared = drawn_renders(7100, 30);
    assert!(compared >= 5, "{compared}");
}

/// A part whose notes fall silent soon after their release, on a channel: OP1
/// modulated by OP2 and OP6 by itself, their oscillators running on from note
/// to note, the LFO running through the notes, its sample and hold in the pitch
/// and in the amplitude, and a glide from note to note while the portamento's foot
/// switch is down; mono on the channels but the first.
fn running(channel: u8) -> Part {
    let mut part = Part::initial(true);
    part.omni = false;
    part.channel = keptone_model::dx7ii::Index::new(channel).expect("a channel");
    part.function.portamento_time = value(30.0);
    if channel > 0 {
        part.function.polyphony = Polyphony::Mono;
    }
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(1).expect("an algorithm");
    // A loop that lags at its operators' highest gains, below a loop gain of 1.
    voice.feedback = value(6.0);
    voice.oscillator_sync = false;
    for operator in &mut voice.operators {
        operator.output_level = value(85.0);
        operator.envelope.rates[3] = value(92.0);
    }
    voice.lfo.wave = Wave::SampleAndHold;
    voice.lfo.speed = value(80.0);
    voice.lfo.pitch_depth = value(30.0);
    voice.lfo.amplitude_depth = value(40.0);
    voice.lfo.sync = false;
    voice.pitch_sensitivity = value(5.0);
    voice.operators[0].amplitude_sensitivity = value(2.0);
    part
}

/// The input that comes out of silences: short notes on two channels, one of them
/// of a single sample, which ends before a voice that is evaluated some samples
/// after its records has sounded, each after a gap of its own from the end of the
/// one before, from a sample to longer than the output rings on, with events within
/// the longer gaps that sound nothing and change what comes after them; and the
/// host sample at which each gap longer than 5000 samples ends.
fn out_of_silences() -> (Vec<(u64, Kind)>, Vec<u64>, u64) {
    let mut events = Vec::new();
    let mut ends = Vec::new();
    // The engine's first samples are silent too.
    let mut at = 3;
    for (count, gap) in [1_u64, 2, 3, 7, 40, 180, 401, 900, 2600, 6001, 26_000, 5, 5200]
        .into_iter()
        .enumerate()
    {
        let (channel, number) = if count % 3 == 2 { (1, 67) } else { (0, 55) };
        let number = number + u8::try_from(count).expect("a few notes");
        let length = if gap == 5200 { 1 } else { 150 };
        events.push((at, on(channel, number)));
        events.push((at + length, off(channel, number)));
        // The release falls silent within some 300 samples.
        let quiet = at + length + 300;
        if gap > 5000 {
            events.push((
                quiet + 3000,
                Kind::Bend {
                    to: To::Channel(0),
                    position: 0.3,
                },
            ));
            events.push((
                quiet + 3500,
                Kind::Controller {
                    to: To::Channel(0),
                    controller: Controller::Wheel,
                    position: 0.4,
                },
            ));
            events.push((
                quiet + 3501,
                Kind::Sustain {
                    to: To::Channel(0),
                    on: true,
                },
            ));
            events.push((
                quiet + 3502,
                Kind::Sustain {
                    to: To::Channel(0),
                    on: false,
                },
            ));
            events.push((
                quiet + 3503,
                Kind::Portamento {
                    to: To::Channel(0),
                    on: gap < 20_000,
                },
            ));
            events.push((
                quiet + 3600,
                Kind::PerNote {
                    notes: Notes::on(0, key(number)),
                    keys: 1.0,
                },
            ));
            events.push((
                quiet + 3610,
                Kind::NoteController {
                    notes: Notes::on(0, key(number)),
                    controller: Controller::Wheel,
                    position: 0.5,
                },
            ));
            events.push((
                quiet + 3611,
                Kind::Volume {
                    notes: Notes::on(0, key(number)),
                    volume: 0.5,
                },
            ));
            events.push((
                quiet + 4000,
                Kind::Patch {
                    part: usize::from(channel),
                    index: usize::from(channel),
                },
            ));
            ends.push(quiet + gap);
        }
        at = quiet + gap;
    }
    (events, ends, at)
}

/// An engine of two running parts on channels 0 and 1, of two voices, so that each
/// plays note after note, in settings changed so, with the compiled parts that its input
/// brings in ([`brought`]).
fn runner(changes: &[(&str, Value)]) -> (Engine, Vec<CompiledPart>) {
    let mut settings = Settings::new();
    for &(name, value) in [("voice.count", Value::Integer(2))].iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let configuration = Configuration::new(&settings, RATE).expect("a configuration");
    let parts = [running(0), running(1)];
    let engine = Engine::prepared(configuration, &parts).expect("an engine");
    let patches = brought()
        .iter()
        .map(|part| CompiledPart::new(part, &configuration))
        .collect();
    (engine, patches)
}

/// The parts that a runner's input brings in: each part's own but for another
/// algorithm, whose graph the notes after it take.
fn brought() -> [Part; 2] {
    [running(0), running(1)].map(|mut part| {
        part.patch.voice.algorithm = Algorithm::new(5).expect("an algorithm");
        part
    })
}

/// How far apart two renders of a runner may lie over so many host samples: its two
/// voices play its parts or those that its input brings in.
fn runner_s_bound(engine: &Engine, samples: u64) -> f64 {
    let own = between_renders(&[running(0), running(1)], engine.configuration(), samples);
    own.at_least(between_renders(&brought(), engine.configuration(), samples))
}

/// Asserts that a runner gives the signal of one that is cut at each of its
/// samples, and that it rests at the end of each of its longer gaps.
fn assert_rests(changes: &[(&str, Value)], label: &str) {
    let (engine, patches) = runner(changes);
    let (events, ends, samples) = out_of_silences();
    let bound = runner_s_bound(&engine, samples);
    for block in [samples, 64] {
        assert_the_same(
            &mut engine.clone(),
            (&events, &patches),
            samples,
            (block, 1),
            (bound, &format!("{label} in blocks of {block}")),
        );
    }
    let (mut engine, mut patches) = (engine, patches);
    let mut from = 0;
    for end in ends {
        let given = render(&mut engine, (&events, &mut patches), (from, end), 512, false);
        assert!(given.iter().any(|frame| frame[0].abs() > 0.01), "{label}, up to {end}");
        assert_eq!((engine.awake(0), engine.awake(1)), (0, 0), "{label}, sample {end}");
        assert_eq!(engine.sounding(), 0);
        from = end;
    }
}

#[test]
fn notes_come_out_of_silence_as_if_it_had_been_computed() {
    assert_rests(&[], "the defaults");
    assert_rests(&[("lfo.scope", Value::Choice(1))], "each voice's LFO");
}

#[test]
fn samples_that_nobody_asks_for_go_by_as_silence_does() {
    // Of the same notes, the stretches from where nothing sounds to the next event are asked for by
    // one engine's host, and let go by of the other's, some in one step of which nothing goes by.
    let (engine, patches) = runner(&[]);
    let (events, _, samples) = out_of_silences();
    let bound = runner_s_bound(&engine, samples);
    let (mut asked, mut unasked) = (engine.clone(), engine);
    let (mut own, mut others) = (patches.clone(), patches);
    let expected = render(&mut asked, (&events, &mut own), (0, samples), 512, false);
    let (mut given, mut passed) = (Vec::new(), 0);
    while unasked.sample() < samples {
        let from = unasked.sample();
        let next = events.iter().map(|&(at, _)| at).find(|&at| at >= from);
        let next = next.unwrap_or(samples).min(samples);
        unasked.pass(next - from);
        let gone = unasked.sample() - from;
        passed += gone;
        given.resize(given.len() + usize::try_from(gone).expect("a short render"), [0.0; 2]);
        let from = unasked.sample();
        let to = (from + 16).min(samples);
        given.extend(render(&mut unasked, (&events, &mut others), (from, to), 16, false));
    }
    assert_frames(&given, &expected, bound, "a host that asks for no silence");
    assert!(2 * passed > samples, "{passed} of {samples}");
    // While a note sounds none go by.
    render(
        &mut unasked,
        (&[(samples, on(0, 60))], &mut others),
        (samples, samples + 10),
        10,
        false,
    );
    unasked.pass(1000);
    assert_eq!(unasked.sample(), samples + 10);
    // A line that is on its way where nothing sounds goes on over them.
    let (mut engine, mut patches) = runner(&[]);
    let bend = Kind::Bend {
        to: To::Channel(0),
        position: 0.3,
    };
    render(&mut engine, (&[(0, bend)], &mut patches), (0, 16), 16, false);
    engine.pass(463);
    assert!(engine.sample() == 479 && !engine.quiet());
    engine.pass(1);
    assert!(engine.quiet());
}

#[test]
fn an_engine_that_has_fallen_quiet_stays_so_until_a_note_comes() {
    // Short notes, whose operators are switched off, so that their voices end with their
    // keys, and blocks of every length after them: the engine is not quiet before its output
    // has given all of them, and stays so from there on.
    let mut part = running(0);
    for operator in &mut part.patch.voice.operators {
        operator.on = false;
    }
    part.patch.voice.operators[0].on = true;
    let mut engine = Engine::new(&Settings::new(), RATE, core::slice::from_ref(&part)).expect("an engine");
    let rings = 3 * engine.latency();
    let mut from = 0;
    for length in 1..60 {
        let notes = [
            (from + 3, on(0, 60)),
            (
                from + 20,
                Kind::Choke {
                    notes: Notes::on(0, key(60)),
                },
            ),
        ];
        render(&mut engine, (&notes, &mut []), (from, from + 121), 21, false);
        from += 121;
        // Its output has yet to come to the note's end.
        assert_eq!(engine.sounding(), 0, "sample {from}");
        assert!(!engine.quiet(), "sample {from}");
        render(&mut engine, (&[], &mut []), (from, from + rings), 40, false);
        from += rings;
        for _ in 0..20 {
            assert!(engine.quiet(), "blocks of {length}, sample {from}");
            let given = render(&mut engine, (&[], &mut []), (from, from + length), length, false);
            assert!(given.iter().flatten().all(|&value| value == 0.0), "sample {from}");
            from += length;
        }
    }
}

#[test]
fn an_engine_is_not_quiet_while_a_number_is_on_its_way() {
    // Each on an engine that has played a note and rests: in the setting's own line, and along a
    // host's, over which the part's LFO goes too. What takes no line is there at once.
    let part = running(0);
    let mut faster = part.clone();
    faster.patch.voice.lfo.speed = value(60.0);
    let mut later = part.clone();
    later.patch.voice.lfo.delay = value(80.0);
    let mut louder = part.clone();
    louder.patch.voice.operators[1].output_level = value(70.0);
    let mut engine = Engine::new(&Settings::new(), RATE, core::slice::from_ref(&part)).expect("an engine");
    let mut patches = [&faster, &later, &louder].map(|part| CompiledPart::new(part, engine.configuration()));
    let choke = Kind::Choke {
        notes: Notes::on(0, key(60)),
    };
    render(
        &mut engine,
        (&[(0, on(0, 60)), (100, choke)], &mut []),
        (0, 4000),
        500,
        false,
    );
    let to = To::Part(0);
    let position = 0.25;
    let glide = 0.01 * RATE;
    let given = |index| Kind::Values { part: 0, index };
    let controller = Controller::Breath;
    for (kind, own) in [
        (Kind::Bend { to, position }, glide),
        (
            Kind::Controller {
                to,
                controller,
                position,
            },
            glide,
        ),
        (Kind::PartVolume { to, position }, glide),
        (Kind::Expression { to, position }, glide),
        (Kind::Gain { gain: 0.25 }, 0.0),
        (given(0), 0.0),
        (given(1), 0.0),
        (given(2), 0.0),
    ] {
        for over in [None, Some(100.0), Some(700.5)] {
            assert!(engine.quiet(), "{kind:?}, {over:?}");
            let mut other = engine.clone();
            let mut others = patches.clone();
            // The slot that has had a note takes the event to the end of its quantum.
            let samples = over.unwrap_or(own).at_least(16.0);
            let mut gone = 0.0;
            let mut events = &[Event {
                over,
                ..Event::at(0, kind)
            }][..];
            loop {
                let mut sample = [[0.0; 1]; 2];
                let [left, right] = &mut sample;
                other.render(events, &mut others, &mut [left, right]);
                assert_eq!(sample, [[0.0]; 2]);
                (events, gone) = (&[], gone + 1.0);
                if other.quiet() {
                    break;
                }
                assert!(gone < samples, "{kind:?}, {over:?}: not quiet after {gone} samples");
            }
            let least = over.unwrap_or(own);
            assert!(gone >= least, "{kind:?}, {over:?}: quiet after {gone} samples");
        }
    }
    // Of two lines the longer counts, whichever began first.
    let mut both = louder.clone();
    both.patch.voice.operators[2].output_level = value(60.0);
    patches[0] = CompiledPart::new(&both, engine.configuration());
    for lengths in [[700.0, 100.0], [100.0, 700.0]] {
        let (mut other, mut others) = (engine.clone(), patches.clone());
        let events = [(2, lengths[0]), (0, lengths[1])].map(|(index, over)| Event {
            over: Some(over),
            ..Event::at(0, given(index))
        });
        let [mut left, mut right] = [[0.0; 699]; 2];
        other.render(&events, &mut others, &mut [&mut left, &mut right]);
        assert!(!other.quiet(), "{lengths:?}");
        other.render(&[], &mut others, &mut [&mut left[..1], &mut right[..1]]);
        assert!(other.quiet(), "{lengths:?}");
    }
    // The gain's own line begins where a note sounds, and outlasts it.
    let mut settings = Settings::new();
    let glide = settings::number_of("param.level_glide_s").expect("a setting");
    assert!(settings.set(glide, Value::Number(0.1)));
    let mut engine = Engine::new(&settings, RATE, core::slice::from_ref(&part)).expect("an engine");
    let events = [(0, on(0, 60)), (100, Kind::Gain { gain: 0.25 }), (100, off(0, 60))];
    render(&mut engine, (&events, &mut patches), (0, 4899), 4899, false);
    assert!(engine.sounding() == 0 && !engine.quiet());
    render(&mut engine, (&[], &mut patches), (4899, 4900), 1, false);
    assert!(engine.quiet());
}

#[test]
fn silence_leaves_a_channel_that_the_output_does_not_have() {
    // In mono the second channel that a host gives stays as it was.
    let (mut engine, mut patches) = runner(&[("output.channels", Value::Choice(1))]);
    let given = render(&mut engine, (&[], &mut patches), (0, 3000), 1000, false);
    assert!(
        given
            .iter()
            .all(|frame| frame[0] == 0.0 && (frame[1] - 7.0).abs() == 0.0)
    );
}

#[test]
fn a_slot_is_awake_while_its_voice_has_something_to_do() {
    // Both parts rest until a note comes; its slot alone is awake while it
    // sounds, through a controller's move and a bend, and rests again once it
    // has ended.
    let changes = [("voice.count", Value::Integer(3))];
    let (mut engine, mut patches) = runner(&changes);
    let mut at = 0;
    let mut step = |engine: &mut Engine, events: &[Kind], samples: u64| {
        let events: Vec<(u64, Kind)> = events.iter().map(|&kind| (at, kind)).collect();
        let given = render(engine, (&events, &mut patches), (at, at + samples), samples, false);
        at += samples;
        (
            [engine.awake(0), engine.awake(1), engine.awake(2)],
            given.iter().flatten().all(|&value| value == 0.0),
        )
    };
    assert_eq!(step(&mut engine, &[], 10), ([0, 0, 0], true));
    assert_eq!(step(&mut engine, &[on(0, 60)], 1).0, [1, 0, 0]);
    assert_eq!(step(&mut engine, &[on(0, 64), on(1, 67)], 1).0, [2, 1, 0]);
    let moves = [
        Kind::Bend {
            to: To::Channel(0),
            position: 0.5,
        },
        Kind::MasterTune { cents: 5.0 },
        Kind::Controller {
            to: To::Channel(1),
            controller: Controller::Wheel,
            position: 1.0,
        },
    ];
    assert_eq!(step(&mut engine, &moves, 100).0, [2, 1, 0]);
    assert_eq!(step(&mut engine, &[off(0, 60)], 9000).0, [1, 1, 0]);
    assert_eq!(step(&mut engine, &[off(0, 64), off(1, 67)], 9000).0, [0, 0, 0]);
    // Neither what moves no voice nor a new patch, which leaves the voices that
    // do not sound nothing to do, keeps a slot awake.
    assert_eq!(step(&mut engine, &moves, 1).0, [0, 0, 0]);
    assert_eq!(step(&mut engine, &[Kind::Patch { part: 0, index: 0 }], 16).0, [0, 0, 0]);
    // The output rings on after the slots have come to rest, and then gives 0.
    assert!(step(&mut engine, &[], 48_000).1);
}

#[test]
fn a_patch_reaches_the_voices_that_do_not_sound() {
    // A voice's note has ended when a patch comes that switches OP2 off and OP3 on,
    // as it was off before: its switches move there and then (MATH §8.5), and its
    // next note sounds as an engine's that has had the patch from the start.
    let switched = |second: bool, third: bool| {
        let mut part = running(0);
        let voice = &mut part.patch.voice;
        voice.oscillator_sync = true;
        voice.lfo.sync = true;
        voice.operators[1].on = second;
        voice.operators[2].on = third;
        part
    };
    let mut settings = Settings::new();
    let count = settings::number_of("voice.count").expect("a setting");
    assert!(settings.set(count, Value::Integer(1)));
    let notes = [
        (10, on(0, 60)),
        (200, off(0, 60)),
        (60_000, on(0, 60)),
        (60_400, off(0, 60)),
    ];
    let (old, new) = (switched(true, false), switched(false, true));
    let configuration = Configuration::new(&settings, RATE).expect("a configuration");
    let bound = [&old, &new].map(|part| between_renders([part], &configuration, 61_000));
    let given = [true, false].map(|comes| {
        let part = if comes { &old } else { &new };
        let mut engine = Engine::new(&settings, RATE, core::slice::from_ref(part)).expect("an engine");
        let mut events = notes.to_vec();
        if comes {
            events.insert(2, (30_000, Kind::Patch { part: 0, index: 0 }));
        }
        let mut patches = [CompiledPart::new(&new, engine.configuration())];
        render(&mut engine, (&events, &mut patches), (0, 61_000), 4096, false)
    });
    let bound = bound[0] + bound[1];
    let [before, after] = [&given[0], &given[1]].map(|given| channel(&given[..30_000], 0));
    assert!(differ(&before, &after, 0.01));
    assert_frames(&given[0][30_000..], &given[1][30_000..], bound, "the patch that came");
}

#[test]
fn an_event_beyond_its_block_acts_where_the_next_begins_in_silence() {
    // Two events of a silent block of 100 samples, one at its end and one beyond it,
    // against the same events at the first sample of the block after it.
    let (engine, _) = runner(&[]);
    let event = |offset, kind| Event::at(offset, kind);
    let given = [true, false].map(|beyond| {
        let mut engine = engine.clone();
        let (mut left, mut right) = (vec![7.0; 100], vec![7.0; 100]);
        // The first block, after whose first sample silence is passed over.
        engine.render(&[], &mut [], &mut [&mut left, &mut right]);
        let [first, second] = if beyond { [100, 251] } else { [0, 0] };
        let events = [event(first, on(0, 60)), event(second, on(1, 64))];
        let (now, then) = if beyond {
            (&events[..], &[][..])
        } else {
            (&[][..], &events[..])
        };
        engine.render(now, &mut [], &mut [&mut left, &mut right]);
        assert_eq!(engine.sounding(), now.len());
        let mut all = left.clone();
        engine.render(then, &mut [], &mut [&mut left, &mut right]);
        assert_eq!(engine.sounding(), 2);
        all.extend(&left);
        for _ in 0..6 {
            engine.render(&[], &mut [], &mut [&mut left, &mut right]);
            all.extend(&left);
        }
        all
    });
    assert_renders(
        &given[0],
        &given[1],
        runner_s_bound(&engine, 900),
        "the next block's first sample",
    );
    assert!(given[0].iter().any(|value| value.abs() > 0.01));
}

/// Whether an event sets what a reset keeps: a part, the tuning, the master tune, A4 and the
/// gain that the output goes to.
fn outlasts_a_reset(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Patch { .. }
            | Kind::Values { .. }
            | Kind::Tuning
            | Kind::MasterTune { .. }
            | Kind::A4 { .. }
            | Kind::Gain { .. }
    )
}

/// Asserts that an engine reset after so many host samples of its input, but for what of
/// this a reset keeps, starts from what it started from, in every number that it keeps;
/// whether that input had moved its state.
fn assert_state_resets(
    engine: &Engine,
    (events, patches): (&[(u64, Kind)], &[CompiledPart]),
    samples: u64,
    label: &str,
) -> bool {
    let events: Vec<(u64, Kind)> = events
        .iter()
        .filter(|(_, kind)| !outlasts_a_reset(kind))
        .copied()
        .collect();
    assert_starts_anew(engine, (&events, patches), samples, label)
}

/// The same after input that leaves what a reset keeps as it was in the end.
fn assert_starts_anew(
    engine: &Engine,
    (events, patches): (&[(u64, Kind)], &[CompiledPart]),
    samples: u64,
    label: &str,
) -> bool {
    let expected = state(engine);
    let mut played = engine.clone();
    render(&mut played, (events, &mut patches.to_vec()), (0, samples), 64, false);
    let moved = state(&played).iter().zip(&expected).filter(|(a, b)| a != b).count();
    played.reset();
    let given = state(&played);
    for (n, (given, expected)) in given.iter().zip(&expected).enumerate() {
        assert!(
            says_the_same(given, expected),
            "{label}, line {n}: {given}, not {expected}"
        );
    }
    assert_eq!(given.len(), expected.len(), "{label}");
    moved > 100
}

/// An engine that is reset starts from what it was prepared with, in every number that
/// it keeps, whatever it was doing.
#[test]
fn a_reset_engine_s_state_is_that_of_one_just_prepared() {
    let mut moved = 0;
    for seed in 7300..7312 {
        let Drawn {
            engine,
            patches,
            events,
            label,
            ..
        } = drawn(seed, 900);
        moved += u32::from(assert_state_resets(&engine, (&events, &patches), 900, &label));
    }
    assert!(moved >= 8, "{moved}");
    // Notes that sound, are held by the pedal and have ended.
    let (events, _, samples) = out_of_silences();
    {
        let (engine, patches) = runner(&[]);
        let hands = under_the_hands();
        let resets = [700, 1500, samples].map(|samples| (&events, samples));
        for (events, samples) in resets
            .into_iter()
            .chain([301, 437, 444].map(|samples| (&hands, samples)))
        {
            let label = format!("reset after {samples}");
            assert!(
                assert_state_resets(&engine, (events, &patches), samples, &label),
                "{label}"
            );
        }
    }
    // One voice for both parts, which the second takes from the first, whose key is
    // down: its fade is on its way.
    let changes = [("voice.count", Value::Integer(1)), ("voice.steal", Value::Choice(1))];
    let (engine, patches) = runner(&changes);
    let mut fading = engine.clone();
    render(
        &mut fading,
        (&under_the_hands(), &mut patches.clone()),
        (0, 100),
        64,
        false,
    );
    assert!(fading.fading(0, 0));
    assert_state_resets(&engine, (&under_the_hands(), &patches), 100, "a fade");
    // Within a quantum, part of whose sound the output has: a stack of four at its full depth,
    // which a second note takes up to its instant in more panels than voices share.
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(1).expect("an algorithm");
    for operator in &mut voice.operators {
        operator.output_level = value(99.0);
        operator.coarse = value(8.0);
    }
    let engine = Engine::new(&Settings::new(), RATE, core::slice::from_ref(&part)).expect("an engine");
    let notes = [(0, on(0, 76)), (1608, on(0, 60))];
    assert_state_resets(&engine, (&notes, &[]), 1610, "within a quantum");
    // Numbers on their way back to what they were: a part's own, the two tunes.
    part.patch.voice.operators[0].output_level = value(80.0);
    part.patch.voice.operators[2].fine = value(12.0);
    let patches = [CompiledPart::new(&part, engine.configuration())];
    let there = Kind::Values { part: 0, index: 0 };
    let there_and_back = [
        (0, on(0, 48)),
        (100, there),
        (120, Kind::MasterTune { cents: 30.0 }),
        (200, there),
        (220, Kind::MasterTune { cents: 0.0 }),
    ];
    assert_starts_anew(&engine, (&there_and_back, &patches), 300, "numbers on their way");
}

#[test]
fn a_reset_engine_renders_drawn_input_as_one_just_prepared() {
    // The first input leaves as it was what a reset keeps; the second, of the same draws,
    // changes it as well.
    let samples = 2000;
    let mut compared = 0;
    for seed in 7200..7230 {
        let drawn = Scaled::new(seed, samples);
        let (mut engine, mut fresh) = (drawn.engine.clone(), drawn.engine.clone());
        let first: Vec<(u64, Kind)> = drawn
            .events
            .iter()
            .filter(|(_, kind)| !outlasts_a_reset(kind))
            .copied()
            .collect();
        let played = 700 + 20 * (seed % 40);
        render(
            &mut engine,
            (&first, &mut drawn.patches.clone()),
            (0, played),
            64,
            false,
        );
        engine.reset();
        assert_eq!((engine.sample(), engine.sounding()), (0, 0), "seed {seed}");
        let bounds = drawn.bounds(samples);
        let (mut own, mut others) = (drawn.patches.clone(), drawn.patches.clone());
        for from in (0..samples).step_by(96) {
            let label = format!("seed {seed} from sample {from}");
            let given = render(&mut engine, (&drawn.events, &mut own), (from, from + 96), 100, false);
            let expected = render(&mut fresh, (&drawn.events, &mut others), (from, from + 96), 100, false);
            for (given, expected) in given.iter().zip(&expected) {
                bounds.assert_outputs([given[0], expected[0]], &label);
            }
            bounds.assert_states(0, [&engine, &fresh], &label);
        }
        compared += u32::from(bounds.output().is_some());
    }
    assert!(compared >= 5, "{compared}");
}

/// Notes held on both channels and by the pedal, one released, the portamento's foot
/// switch down, the bend and the wheel moved, the tune, A4 and the gain set, and both
/// parts exchanged.
fn under_the_hands() -> Vec<(u64, Kind)> {
    vec![
        (2, on(0, 50)),
        (40, on(1, 60)),
        (
            90,
            Kind::Portamento {
                to: To::Channel(0),
                on: true,
            },
        ),
        (
            100,
            Kind::Sustain {
                to: To::Channel(0),
                on: true,
            },
        ),
        (120, off(0, 50)),
        (
            150,
            Kind::Bend {
                to: To::Channel(0),
                position: -0.7,
            },
        ),
        (
            160,
            Kind::Controller {
                to: To::Channel(1),
                controller: Controller::Wheel,
                position: 0.9,
            },
        ),
        (200, Kind::MasterTune { cents: 31.0 }),
        (210, Kind::Gain { gain: 0.6 }),
        (220, Kind::A4 { hz: 442.0 }),
        (300, Kind::Patch { part: 0, index: 0 }),
        (310, Kind::Patch { part: 1, index: 1 }),
        (400, off(1, 60)),
        (430, on(1, 62)),
    ]
}

/// Asserts that a runner reset while it plays, its parts exchanged and its tune, its A4
/// and its gain moved, renders what one that has taken them in silence does.
fn assert_resets(changes: &[(&str, Value)], label: &str) {
    let (engine, patches) = runner(changes);
    let first = under_the_hands();
    let (events, _, _) = out_of_silences();
    // The other engine takes them at its first sample, and nothing sounds in either for
    // longer than the line of 2 ms takes by which its gain goes to the new one.
    let pause = 100;
    for samples in [1, 2, 301, 437, 444, 1200] {
        let mut engine = engine.clone();
        let mut given = patches.clone();
        render(&mut engine, (&first, &mut given), (0, samples), 1000, false);
        let mut settings = Vec::new();
        for &(at, kind) in &first {
            if at < samples && outlasts_a_reset(&kind) {
                settings.push((0, kind));
            }
        }
        engine.reset();
        let (mut fresh, _) = runner(changes);
        let mut again = patches.clone();
        render(&mut fresh, (&settings, &mut again), (0, pause), 1, false);
        let shifted: Vec<(u64, Kind)> = events.iter().map(|&(at, kind)| (at + pause, kind)).collect();
        let label = format!("{label}, reset after {samples}");
        let bound = runner_s_bound(&engine, 4000);
        let own = render(&mut engine, (&shifted, &mut given), (0, 4000), 128, false);
        let expected = render(&mut fresh, (&shifted, &mut again), (pause, 4000), 128, false);
        let (silent, sounding) = own.split_at(usize::try_from(pause).expect("a short pause"));
        assert!(silent.iter().flatten().all(|&value| value == 0.0), "{label}");
        assert_frames(sounding, &expected, bound, &label);
        assert!(own.iter().any(|frame| frame[0].abs() > 0.01), "{label}");
    }
}

#[test]
fn a_reset_engine_keeps_its_parts_its_tuning_and_its_gain() {
    assert_resets(&[], "the defaults");
    assert_resets(&[("lfo.scope", Value::Choice(1))], "each voice's LFO");
}
