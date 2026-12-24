// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Silence and reset (docs/MATH.md §0.3, §13.4, §16). An engine, whose slots
//! rest once their voices have nothing left to do and which passes over the
//! silence between its events at once, against the same engine made to forget
//! what it keeps before its samples ([`Engine::forget`]), which then computes
//! each of them for every slot: one signal within the bounds of both's roundings
//! ([`common::roundings`], [`common::beside`]), for input drawn on the instruments'
//! scales and for notes that come out of silences of every length, the LFO, its
//! draws and the oscillators running on through them, the filters ringing out into
//! them, and events that change what is silent within them; and which slots are
//! awake. And an engine that has played input and is reset ([`Engine::reset`])
//! against one just prepared: what each number of its state starts from, and the
//! same signal of the input that comes after, whatever was sounding, pressed or on
//! its way when it was reset. `tests/signal.rs` holds notes with silences between
//! them to their exact values.

mod common;

use common::beside::Beside;
use common::roundings::{assert_renders, between_renders, differ};
use common::{Drawn, Random, drawn, near, scales};
use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind};
use keptone_engine::graph::alignment::Kernel;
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
        channel,
        key: key(number),
        id: None,
    }
}

/// Renders the host samples from `from` up to `to` in blocks of so many at most,
/// the events at their absolute host samples, the engine made to forget before
/// each block where `forgets` says so, and gives both channels' samples.
fn render(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    (from, to): (u64, u64),
    block: u64,
    forgets: bool,
) -> Vec<[f64; 2]> {
    let mut given = Vec::new();
    let mut first = from;
    while first < to {
        let length = block.min(to - first);
        let within: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (first..first + length).contains(at))
            .map(|&(at, kind)| Event {
                offset: u32::try_from(at - first).expect("a short block"),
                kind,
            })
            .collect();
        let size = usize::try_from(length).expect("a short block");
        // What a channel held before is overwritten, silence too.
        let (mut left, mut right) = (vec![7.0; size], vec![7.0; size]);
        if forgets {
            engine.forget();
        }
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
/// gives that forgets before each block of `forgetting` samples, within a bound.
fn assert_the_same(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &[CompiledPart]),
    samples: u64,
    (block, forgetting): (u64, u64),
    (bound, label): (f64, &str),
) {
    let mut other = engine.clone();
    let (mut own, mut others) = (patches.to_vec(), patches.to_vec());
    let given = render(engine, (events, &mut own), (0, samples), block, false);
    let expected = render(&mut other, (events, &mut others), (0, samples), forgetting, true);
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
        let parts: Vec<Part> = (0..3).map(|_| scales::part(&mut random)).collect();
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

/// Renders drawn parts of so many seeds from one on in blocks, beside engines that
/// forget before each of some samples, their voices compared after each block and their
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
            let to = (done + 1 + random.below(700)).min(samples);
            let forgetting = 1 + random.below(20);
            let given = render(
                &mut drawn.engine,
                (&drawn.events, &mut drawn.patches),
                (done, to),
                700,
                false,
            );
            let expected = render(&mut other, (&drawn.events, &mut others), (done, to), forgetting, true);
            let label = format!("seed {seed}, samples {done} to {to}");
            for (given, expected) in given.iter().zip(&expected) {
                bounds.assert_outputs([given[0], expected[0]], &label);
            }
            bounds.assert_taken(0, [&drawn.engine, &other], &label);
            bounds.assert_states(0, [&drawn.engine, &other], &label);
            bounds.assert_found(0, [&drawn.engine, &other], &label);
            done = to;
        }
        compared += u64::from(bounds.output().is_some());
    }
    compared
}

#[test]
fn a_drawn_render_is_the_same_where_the_engine_forgets() {
    let compared = drawn_renders(7000, 30);
    assert!(compared >= 10, "{compared}");
}

#[test]
fn a_further_drawn_render_is_the_same_where_the_engine_forgets() {
    let compared = drawn_renders(7100, 30);
    assert!(compared >= 10, "{compared}");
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
                    channel: 0,
                    position: 0.3,
                },
            ));
            events.push((
                quiet + 3500,
                Kind::Controller {
                    channel: 0,
                    controller: Controller::Wheel,
                    position: 0.4,
                },
            ));
            events.push((quiet + 3501, Kind::Sustain { channel: 0, on: true }));
            events.push((quiet + 3502, Kind::Sustain { channel: 0, on: false }));
            events.push((
                quiet + 3503,
                Kind::Portamento {
                    channel: 0,
                    on: gap < 20_000,
                },
            ));
            events.push((
                quiet + 3600,
                Kind::PerNote {
                    channel: 0,
                    key: key(number),
                    id: None,
                    keys: 1.0,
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
/// plays note after note, in settings changed so, under a kernel of its own where
/// one is given, with the compiled parts that its input brings in ([`brought`]).
fn runner(changes: &[(&str, Value)], kernel: Option<Kernel>) -> (Engine, Vec<CompiledPart>) {
    let mut settings = Settings::new();
    for &(name, value) in [("voice.count", Value::Integer(2))].iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let mut configuration = Configuration::new(&settings, RATE).expect("a configuration");
    if let Some(kernel) = kernel {
        configuration.kernel = kernel;
    }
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

/// Asserts that a runner gives the signal of one that forgets before each of its
/// samples, and that it rests at the end of each of its longer gaps.
fn assert_rests(changes: &[(&str, Value)], kernel: Option<Kernel>, label: &str) {
    let (engine, patches) = runner(changes, kernel);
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
    // At the defaults, whose elliptic decimators ring on and whose
    // discontinuities' residuals reach past a voice's end; and with
    // discontinuities of the voices' own LFOs.
    assert_rests(&[], None, "the defaults");
    assert_rests(&[("lfo.scope", Value::Choice(1))], None, "each voice's LFO");
}

#[test]
fn silence_after_windowed_decimators_is_as_if_it_had_been_computed() {
    let fir = [
        ("resample.filter", Value::Choice(1)),
        ("engine.oversampling", Value::Integer(4)),
    ];
    assert_rests(&fir, None, "four times oversampling through windowed decimators");
}

#[test]
fn silence_without_filters_is_as_if_it_had_been_computed() {
    let plain = [
        ("engine.oversampling", Value::Integer(1)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("feedback.model", Value::Choice(1)),
    ];
    assert_rests(&plain, None, "point samples");
}

#[test]
fn silence_under_a_kernel_is_as_if_it_had_been_computed() {
    // The voices are evaluated some samples after they record, so that a slot
    // is awake until its evaluation has come to its end, which an end level at which a
    // voice can still be heard shows.
    for order in [1, 2] {
        let kernel = Kernel {
            order,
            modulators: true,
        };
        let changes = [
            ("engine.oversampling", Value::Integer(1)),
            ("eg.end_db", Value::Number(-60.0)),
        ];
        assert_rests(&changes, Some(kernel), &format!("ADAA-{order}"));
    }
}

#[test]
fn silence_leaves_a_channel_that_the_output_does_not_have() {
    // In mono the second channel that a host gives stays as it was.
    let (mut engine, mut patches) = runner(&[("output.channels", Value::Choice(1))], None);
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
    let changes = [
        ("engine.oversampling", Value::Integer(1)),
        ("voice.count", Value::Integer(3)),
    ];
    let (mut engine, mut patches) = runner(&changes, None);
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
            channel: 0,
            position: 0.5,
        },
        Kind::MasterTune { cents: 5.0 },
        Kind::Controller {
            channel: 1,
            controller: Controller::Wheel,
            position: 1.0,
        },
    ];
    assert_eq!(step(&mut engine, &moves, 100).0, [2, 1, 0]);
    assert_eq!(step(&mut engine, &[off(0, 60)], 3000).0, [1, 1, 0]);
    assert_eq!(step(&mut engine, &[off(0, 64), off(1, 67)], 3000).0, [0, 0, 0]);
    // Neither what moves no voice nor a new patch, which leaves the voices that
    // do not sound nothing to do, keeps a slot awake.
    assert_eq!(step(&mut engine, &moves, 1).0, [0, 0, 0]);
    assert_eq!(step(&mut engine, &[Kind::Patch { part: 0, index: 0 }], 1).0, [0, 0, 0]);
    // The output rings on after the slots have come to rest, and then gives 0.
    assert!(step(&mut engine, &[], 48_000).1);
    // An engine that forgets has every slot awake, until its next sample.
    engine.forget();
    assert_eq!([engine.awake(0), engine.awake(1)], [3, 3]);
    assert_eq!(step(&mut engine, &[], 1), ([0, 0, 0], true));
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
fn an_event_beyond_its_block_acts_at_the_block_s_last_sample_in_silence() {
    // Two events of a silent block of 100 samples, one of them beyond it, against
    // the same events at its last sample.
    let (engine, _) = runner(&[], None);
    let event = |offset, kind| Event { offset, kind };
    let given = [(250, 251), (99, 99)].map(|(first, second)| {
        let mut engine = engine.clone();
        let (mut left, mut right) = (vec![7.0; 100], vec![7.0; 100]);
        // The first block, after whose first sample silence is passed over.
        engine.render(&[], &mut [], &mut [&mut left, &mut right]);
        let events = [event(first, on(0, 60)), event(second, on(1, 64))];
        engine.render(&events, &mut [], &mut [&mut left, &mut right]);
        assert_eq!(engine.sounding(), 2);
        let mut all = left.clone();
        engine.render(&[], &mut [], &mut [&mut left, &mut right]);
        all.extend(left);
        all
    });
    assert_renders(
        &given[0],
        &given[1],
        runner_s_bound(&engine, 300),
        "the block's last sample",
    );
    assert!(given[0].iter().any(|value| value.abs() > 0.01));
}

/// The rooms of an engine that it writes before it reads them, which a reset leaves
/// as they are: the fields of each type.
const ROOMS: [(&str, &[&str]); 7] = [
    ("Engine", &["entries"]),
    ("Voice", &["room", "parts", "keys", "ends", "jets", "loops"]),
    ("Steady", &["constants", "steps", "operators", "values"]),
    ("State", &["span_parts", "span_keys"]),
    ("Discontinuities", &["scaling", "slides", "sides", "sums"]),
    ("Memory", &["scratch", "slopes", "from", "to"]),
    (
        "Record",
        &[
            "start",
            "end",
            "lags",
            "substeps",
            "values",
            "frequencies",
            "step",
            "middle",
            "first",
            "middle_frequencies",
            "jumps",
        ],
    ),
];

/// An engine's state as its `Debug` gives it, line by line, but for its [`ROOMS`].
fn state(engine: &Engine) -> Vec<String> {
    let text = format!("{engine:#?}");
    let mut kept = Vec::new();
    // The types that the lines lie in, each with the indentation of its first and
    // its last line; and the indentation of a room while its lines are passed over.
    let mut within: Vec<(usize, &str)> = Vec::new();
    let mut room = None;
    for line in text.lines() {
        let field = line.trim_start();
        let indentation = line.len() - field.len();
        if let Some(outer) = room {
            if indentation == outer {
                room = None;
            }
            continue;
        }
        let name = field.split_once(": ").map_or("", |(name, _)| name);
        let is_room = within.last().is_some_and(|(_, outer)| {
            ROOMS
                .iter()
                .any(|(owner, rooms)| owner == outer && rooms.contains(&name))
        });
        if is_room {
            if field.ends_with(['[', '{', '(']) {
                room = Some(indentation);
            }
            continue;
        }
        if within.last().is_some_and(|&(outer, _)| outer == indentation) {
            within.pop();
        } else if let Some(opened) = field.strip_suffix(" {") {
            within.push((indentation, opened.rsplit(' ').next().unwrap_or(opened)));
        }
        kept.push(line.to_owned());
    }
    kept
}

/// Whether two lines of a state say the same: the same words, and numbers that lie
/// within a few units of each other.
fn says_the_same(a: &str, b: &str) -> bool {
    let words = |line: &str| {
        line.split([' ', ',', '(', ')', '[', ']'])
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let (a, b) = (words(a), words(b));
    let alike = |a: &str, b: &str| {
        let numbers = (a.parse::<f64>(), b.parse::<f64>());
        a == b || matches!(numbers, (Ok(a), Ok(b)) if near(a, b, 4.0))
    };
    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| alike(a, b))
}

/// Asserts that an engine reset after so many host samples of its input, but for the
/// parts and the tune that this gives it, which a reset keeps, starts from what it
/// started from, in every number that it keeps; whether that input had moved its state.
fn assert_state_resets(
    engine: &Engine,
    (events, patches): (&[(u64, Kind)], &[CompiledPart]),
    samples: u64,
    label: &str,
) -> bool {
    let events: Vec<(u64, Kind)> = events
        .iter()
        .filter(|(_, kind)| !matches!(kind, Kind::Patch { .. } | Kind::MasterTune { .. }))
        .copied()
        .collect();
    let expected = state(engine);
    let mut played = engine.clone();
    render(&mut played, (&events, &mut patches.to_vec()), (0, samples), 64, false);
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
    // Notes that sound, are held by the pedal and have ended, a kernel's way
    // through them among them.
    let kernel = Kernel {
        order: 2,
        modulators: true,
    };
    let (events, _, samples) = out_of_silences();
    for (changes, kernel) in [
        (vec![], None),
        (vec![("engine.oversampling", Value::Integer(1))], Some(kernel)),
    ] {
        let (engine, patches) = runner(&changes, kernel);
        let hands = under_the_hands();
        let resets = [700, 1500, samples].map(|samples| (&events, samples));
        for (events, samples) in resets
            .into_iter()
            .chain([301, 437, 444].map(|samples| (&hands, samples)))
        {
            let label = format!("{kernel:?}, reset after {samples}");
            assert!(
                assert_state_resets(&engine, (events, &patches), samples, &label),
                "{label}"
            );
        }
    }
    // One voice for both parts, which the second takes from the first, whose key is
    // down: its fade is on its way.
    let changes = [("voice.count", Value::Integer(1)), ("voice.steal", Value::Choice(1))];
    let (engine, patches) = runner(&changes, None);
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
}

#[test]
fn a_reset_engine_renders_drawn_input_as_one_just_prepared() {
    // The first input leaves the parts and the master tune as they were; the
    // second, of the same draws, changes them as well.
    let samples = 2000;
    let mut compared = 0;
    for seed in 7200..7230 {
        let drawn = Scaled::new(seed, samples);
        let (mut engine, mut fresh) = (drawn.engine.clone(), drawn.engine.clone());
        let first: Vec<(u64, Kind)> = drawn
            .events
            .iter()
            .filter(|(_, kind)| !matches!(kind, Kind::Patch { .. } | Kind::MasterTune { .. }))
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
        for from in (0..samples).step_by(100) {
            let label = format!("seed {seed} from sample {from}");
            let given = render(&mut engine, (&drawn.events, &mut own), (from, from + 100), 100, false);
            let expected = render(&mut fresh, (&drawn.events, &mut others), (from, from + 100), 100, false);
            for (given, expected) in given.iter().zip(&expected) {
                bounds.assert_outputs([given[0], expected[0]], &label);
            }
            bounds.assert_taken(0, [&engine, &fresh], &label);
            bounds.assert_states(0, [&engine, &fresh], &label);
            bounds.assert_found(0, [&engine, &fresh], &label);
        }
        compared += u32::from(bounds.output().is_some());
    }
    assert!(compared >= 10, "{compared}");
}

/// Notes held on both channels and by the pedal, one released, the portamento's foot
/// switch down, the bend and the wheel moved, and both parts exchanged.
fn under_the_hands() -> Vec<(u64, Kind)> {
    vec![
        (2, on(0, 50)),
        (40, on(1, 60)),
        (90, Kind::Portamento { channel: 0, on: true }),
        (100, Kind::Sustain { channel: 0, on: true }),
        (120, off(0, 50)),
        (
            150,
            Kind::Bend {
                channel: 0,
                position: -0.7,
            },
        ),
        (
            160,
            Kind::Controller {
                channel: 1,
                controller: Controller::Wheel,
                position: 0.9,
            },
        ),
        (200, Kind::MasterTune { cents: 31.0 }),
        (300, Kind::Patch { part: 0, index: 0 }),
        (310, Kind::Patch { part: 1, index: 1 }),
        (400, off(1, 60)),
        (430, on(1, 62)),
    ]
}

/// Asserts that a runner reset while it plays, its parts exchanged and its master
/// tune moved, renders what one prepared with those parts and that tune does.
fn assert_resets(changes: &[(&str, Value)], kernel: Option<Kernel>, label: &str) {
    let (engine, patches) = runner(changes, kernel);
    let first = under_the_hands();
    let (events, _, _) = out_of_silences();
    // Another engine takes the same parts and tune in silence, and its own reset
    // leaves it as its preparation would have with them.
    for samples in [1, 2, 301, 437, 444, 1200] {
        let mut engine = engine.clone();
        let mut given = patches.clone();
        render(&mut engine, (&first, &mut given), (0, samples), 1000, false);
        let mut settings = Vec::new();
        for &(at, kind) in &first {
            if at < samples && matches!(kind, Kind::MasterTune { .. } | Kind::Patch { .. }) {
                settings.push((0, kind));
            }
        }
        engine.reset();
        let (mut fresh, _) = runner(changes, kernel);
        let mut again = patches.clone();
        render(&mut fresh, (&settings, &mut again), (0, 1), 1, false);
        // One host sample in which nothing sounded.
        let shifted: Vec<(u64, Kind)> = events.iter().map(|&(at, kind)| (at + 1, kind)).collect();
        let label = format!("{label}, reset after {samples}");
        let bound = runner_s_bound(&engine, 4000);
        let own = render(&mut engine, (&shifted, &mut given), (0, 4000), 128, false);
        let expected = render(&mut fresh, (&shifted, &mut again), (1, 4000), 128, false);
        assert!(own[0].iter().all(|&value| value == 0.0), "{label}");
        assert_frames(&own[1..], &expected, bound, &label);
        assert!(own.iter().any(|frame| frame[0].abs() > 0.01), "{label}");
    }
}

#[test]
fn a_reset_engine_keeps_its_parts_and_its_master_tune() {
    assert_resets(&[], None, "the defaults");
    assert_resets(
        &[
            ("resample.filter", Value::Choice(1)),
            ("engine.oversampling", Value::Integer(8)),
            ("feedback.model", Value::Choice(1)),
            ("lfo.scope", Value::Choice(1)),
        ],
        None,
        "windowed decimators",
    );
    let kernel = Kernel {
        order: 2,
        modulators: true,
    };
    assert_resets(&[("engine.oversampling", Value::Integer(1))], Some(kernel), "ADAA-2");
}
