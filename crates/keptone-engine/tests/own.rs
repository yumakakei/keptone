// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What notes have of their own (docs/DESIGN.md §7.3, §7.4). Notes that play a compiled
//! patch in the place of their part's, as what modulates one note gives it: from their
//! start and from later instants, through their part's new patches, taken while they
//! sound, and in a mono part as its keys come and go, each beside the same notes in a
//! part that has the patch, one signal within the bounds of both renders' roundings
//! ([`common::beside`]). Notes with positions of the four controllers, which add to their
//! part's (docs/MATH.md §7.1), beside a part whose controllers lie at the sums; and their
//! volumes (§14), beside their outputs without. Notes that modulations take beyond their part's
//! numbers while these go along a host's lines (§0.8), beside a part that lies as far beyond. The
//! other notes of their part as they were; and which notes the engine asks for, and when.

mod common;

use common::beside::{self, Beside, Input};
use common::roundings::STEPS;
use common::{CONTROLLERS, Change, Host, Random, near, says_the_same, sounding_part};
use keptone_engine::compile::{CompiledPart, CompiledPatch};
use keptone_engine::engine::{Controller, Engine, Key, Kind, Notes, To};
use keptone_engine::time::Instant;
use keptone_engine::voice::Voice;
use keptone_math::MinMax;
use keptone_model::function::{Polyphony, PortamentoMode};
use keptone_model::id::{Area, Kind as Takes, PartParameter};
use keptone_model::part::{NoteShift, Part};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Curve, Value as Parameter, Wave};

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

/// An engine whose positions are there at once, for some changes of its settings.
fn prepared(changes: &[(&str, Value)], parts: &[Part]) -> Engine {
    let mut settings = Settings::new();
    for &(name, value) in [("control.glide_s", Value::Number(0.0))].iter().chain(changes) {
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

/// The release of the notes of an identifier.
const fn off(id: u64) -> Kind {
    Kind::NoteOff { notes: of(id) }
}

/// The same part with another's LFO speed and delay, which every note of a part shares
/// under `lfo.scope = part`.
fn sharing(mut part: Part, other: &Part) -> Part {
    part.patch.voice.lfo.speed = other.patch.voice.lfo.speed;
    part.patch.voice.lfo.delay = other.patch.voice.lfo.delay;
    part
}

/// The settings of a case: where a voice takes its LFO, its graph and its scaling key
/// from, and what restarts it.
fn case(random: &mut Random) -> [(&'static str, Value); 5] {
    let mut choice = |count: u64| Value::Choice(u8::try_from(random.below(count)).expect("a choice"));
    [
        ("lfo.scope", choice(2)),
        ("graph.algorithm_scope", choice(2)),
        ("scaling.key", choice(3)),
        ("scaling.rate_key", choice(2)),
        ("voice.retrigger", choice(2)),
    ]
}

/// A part's compiled patch in an engine's configuration.
fn patch(engine: &Engine, part: &Part) -> CompiledPatch {
    CompiledPatch::new(&part.patch, &part.function, engine.configuration())
}

/// Asserts that two engines' inputs give one signal ([`beside::assert_one_signal`]) that
/// sounds; gives whether the outputs' bound told something.
fn assert_one_signal(
    engines: [&mut Engine; 2],
    inputs: [&mut Input<'_>; 2],
    span: (u64, u64),
    played: (&[&Part], usize),
    label: &str,
) -> bool {
    let (told, peak) = beside::assert_one_signal(engines, inputs, span, played, label);
    assert!(peak > 1e-3, "{label}: nothing sounds");
    told
}

/// How many cases a test draws.
const CASES: u64 = if cfg!(debug_assertions) { 12 } else { 40 };

/// Patches of one algorithm whose LFOs agree, as a note's own agree with its part's under
/// `lfo.scope = part`.
fn patches<const N: usize>(random: &mut Random) -> [Part; N] {
    let algorithm = u8::try_from(1 + random.below(32)).expect("an algorithm");
    let first = sounding_part(random, algorithm);
    core::array::from_fn(|index| {
        if index == 0 {
            first.clone()
        } else {
            sharing(sounding_part(random, algorithm), &first)
        }
    })
}

/// The changes of what notes have of their own, compiled in an engine's configuration.
type Changes<'a> = &'a dyn Fn(&Engine) -> Vec<Change>;

/// An event that exchanges the first part's patch with one of those of its render.
const fn exchange(index: usize) -> Kind {
    Kind::Patch { part: 0, index }
}

/// Renders the same notes by two engines: one whose notes play patches of their own as
/// `changes` give them, and one whose part takes the patches of `parts` as its events
/// say; `own` are those that the notes play; asserts that both give one signal, and gives
/// whether the outputs' bound told something.
fn compare(
    settings: &[(&str, Value)],
    first: &Part,
    (events, changes, own): (&[(u64, Kind)], Changes<'_>, &[&Part]),
    (start, others, parts): (&Part, &[(u64, Kind)], &[&Part]),
    label: &str,
) -> bool {
    let mut engine = prepared(settings, core::slice::from_ref(first));
    let changes = changes(&engine);
    let mut other = prepared(settings, core::slice::from_ref(start));
    let compiled = parts
        .iter()
        .map(|part| CompiledPart::new(part, other.configuration()))
        .collect();
    let mut inputs = [
        Input {
            events,
            changes: &changes,
            parts: Vec::new(),
            ..Input::default()
        },
        Input {
            events: others,
            changes: &[],
            parts: compiled,
            ..Input::default()
        },
    ];
    assert_one_signal(
        [&mut engine, &mut other],
        inputs.each_mut(),
        (0, 5000),
        (own, 1),
        &format!("{label}, {settings:?}"),
    )
}

#[test]
fn a_note_with_a_patch_of_its_own_plays_as_in_a_part_that_has_it() {
    let mut random = Random(0x006F_776E_2070_6174);
    let mut told = 0;
    for seed in 0..CASES {
        let [part, own] = patches(&mut random);
        // Released by its key, or by the pedal that holds it past its key.
        let mut events = vec![(100, on(57, 7)), (2500, off(7))];
        if seed % 2 == 1 {
            let pedal = |on| Kind::Sustain { to: To::Channel(0), on };
            events.extend([(2000, pedal(true)), (3000, pedal(false))]);
        }
        told += u64::from(compare(
            &case(&mut random),
            &part,
            (
                &events,
                &|engine| vec![(100, 0, of(7), Some(patch(engine, &own)))],
                &[&own],
            ),
            (&own, &events, &[]),
            &format!("seed {seed}"),
        ));
    }
    assert!(4 * told >= CASES, "{told}");
}

#[test]
fn a_modulation_changes_a_note_as_a_new_patch_of_its_part_does() {
    // Twice while the note is held, and back to the part's while it is released.
    let mut random = Random(0x6D6F_6475_6C61_7465);
    for seed in 0..CASES {
        let [part, second, third] = patches(&mut random);
        let at = [300, 1100, 2600].map(|at| at + random.below(700));
        let events = [(100, on(57, 7)), (2500, off(7))];
        // What the part had before goes back in the place of each new one.
        let others = [
            events[0],
            (at[0], exchange(0)),
            (at[1], exchange(1)),
            events[1],
            (at[2], exchange(0)),
        ];
        compare(
            &case(&mut random),
            &part,
            (
                &events,
                &|engine| {
                    vec![
                        (at[0], 0, of(7), Some(patch(engine, &second))),
                        (at[1], 0, of(7), Some(patch(engine, &third))),
                        (at[2], 0, of(7), None),
                    ]
                },
                &[&part, &second, &third],
            ),
            (&part, &others, &[&second, &third]),
            &format!("seed {seed}, {at:?}"),
        );
    }
}

#[test]
fn a_part_s_new_patch_asks_for_its_notes_own_anew() {
    // The part's note shift, bend range and TIME change with its patch, and the note's own
    // patch with them.
    let mut random = Random(0x616E_6577);
    for seed in 0..CASES {
        let [part, mut next, own, then] = patches(&mut random);
        next.note_shift = NoteShift::new(3.0).expect("a shift");
        next.function.pitch_bend_range = value(7.0);
        let with = |patch: &Part, of: &Part| {
            let mut part = of.clone();
            part.patch = patch.patch.clone();
            part
        };
        let (own, then) = (with(&own, &part), with(&then, &next));
        let at = 700 + random.below(1000);
        let bend = Kind::Bend {
            to: To::Channel(0),
            position: 0.4,
        };
        let events = [(100, on(57, 7)), (400, bend), (at, exchange(0)), (2500, off(7))];
        let settings = case(&mut random);
        // The note's own once more, or no more.
        for after in [Some(&then), None] {
            let mut engine = prepared(&settings, core::slice::from_ref(&part));
            let changes = [
                (100, 0, of(7), Some(patch(&engine, &own))),
                (at, 0, of(7), after.map(|then| patch(&engine, then))),
            ];
            let mut other = prepared(&settings, core::slice::from_ref(&own));
            let last = after.unwrap_or(&next);
            let mut inputs = [
                Input {
                    events: &events,
                    changes: &changes,
                    parts: vec![CompiledPart::new(&next, engine.configuration())],
                    ..Input::default()
                },
                Input {
                    events: &events,
                    changes: &[],
                    parts: vec![CompiledPart::new(last, engine.configuration())],
                    ..Input::default()
                },
            ];
            assert_one_signal(
                [&mut engine, &mut other],
                inputs.each_mut(),
                (0, 5000),
                (&[&own, last], 1),
                &format!("seed {seed}, {at}, own: {}, {settings:?}", after.is_some()),
            );
        }
    }
}

#[test]
fn a_voice_taken_while_it_sounds_goes_on_under_the_new_note_s_patch() {
    // One voice, which a note takes from the one before while it sounds: from a note with a
    // patch of its own to another's, and to one without.
    let mut random = Random(0x7461_6B65_6E21);
    for seed in 0..CASES {
        let [part, first, second] = patches(&mut random);
        let mut settings = case(&mut random).to_vec();
        settings.extend([("voice.count", Value::Integer(1)), ("voice.steal", Value::Choice(1))]);
        let events = [(100, on(57, 1)), (1300, on(64, 2)), (2400, on(52, 3)), (3500, off(3))];
        let others = [
            events[0],
            (1300, exchange(0)),
            events[1],
            (2400, exchange(1)),
            events[2],
            events[3],
        ];
        compare(
            &settings,
            &part,
            (
                &events,
                &|engine| {
                    vec![
                        (100, 0, of(1), Some(patch(engine, &first))),
                        (1300, 0, of(2), Some(patch(engine, &second))),
                    ]
                },
                &[&part, &first, &second],
            ),
            (&first, &others, &[&second, &part]),
            &format!("seed {seed}"),
        );
    }
}

#[test]
fn a_mono_part_s_keys_sound_with_their_own_patches() {
    // A key with a patch of its own; one without beside it, by a legato; the first changed
    // while it is silent, and sounding again with the change as the second is released;
    // and changed once more. The patches transpose alike, so that the part's patches that
    // stand for them move no glide.
    let mut random = Random(0x6D6F_6E6F_6B65_7973);
    for seed in 0..CASES {
        let mut parts: [Part; 4] = patches(&mut random);
        let transpose = parts[0].patch.voice.transpose;
        for part in &mut parts {
            part.function.polyphony = Polyphony::Mono;
            part.function.portamento_time = value(if seed % 2 == 0 { 0.0 } else { 40.0 });
            part.function.glissando = seed % 4 == 1;
            part.patch.voice.transpose = transpose;
        }
        let [part, first, silent, last] = &parts;
        let events = [(100, on(57, 1)), (1100, on(64, 2)), (2100, off(2)), (4000, off(1))];
        let others = [
            events[0],
            (1100, exchange(0)),
            events[1],
            (2100, exchange(1)),
            events[2],
            (3000, exchange(2)),
            events[3],
        ];
        compare(
            &case(&mut random),
            part,
            (
                &events,
                &|engine| {
                    vec![
                        (100, 0, of(1), Some(patch(engine, first))),
                        (1600, 0, of(1), Some(patch(engine, silent))),
                        (3000, 0, of(1), Some(patch(engine, last))),
                    ]
                },
                &[part, first, silent, last],
            ),
            (first, &others, &[part, silent, last]),
            &format!("seed {seed}"),
        );
    }
}

/// What a modulation adds to numbers, by their parameters.
type Amounts = Vec<(PartParameter, f64)>;

/// Whether a parameter is one of a voice's or of its graph's.
fn is_the_voice_s(parameter: PartParameter) -> bool {
    matches!(parameter.area(), Area::Voice | Area::Graph)
}

/// What a modulation of a note adds to the numbers of its voice, some to each but FB, and to the LFO's speed and
/// delay only where the note has an LFO of its own; and no ratio below 0, whose phase the bounds do not tell.
fn amounts(random: &mut Random, own_lfo: bool) -> Amounts {
    let mut found = Vec::new();
    for parameter in PartParameter::all(6).filter(|own| is_the_voice_s(*own)) {
        let name = parameter.name();
        let takes = name != "voice.feedback" && (own_lfo || !matches!(&*name, "voice.lfo.speed" | "voice.lfo.delay"));
        if let (Takes::Number(most) | Takes::Signed(most), true) = (parameter.kind(), takes) {
            let amount = 0.2 * most * (random.unit() - 0.5);
            found.push((
                parameter,
                if name.ends_with(".coarse") {
                    amount.abs()
                } else {
                    amount
                },
            ));
        }
    }
    found
}

/// A part so far from one toward another in the numbers of its voice, with what else the other has, and with amounts
/// added.
fn between(from: &Part, to: &Part, share: f64, amounts: &[(PartParameter, f64)]) -> Part {
    let mut part = to.clone();
    let is_one = |own: &PartParameter| matches!(own.kind(), Takes::Number(_) | Takes::Signed(_));
    for parameter in PartParameter::all(6).filter(|own| is_one(own) && is_the_voice_s(*own)) {
        let [from, to] = [from, to].map(|part| part.value(parameter).expect("a value"));
        let own = amounts.iter().find(|(of, _)| *of == parameter);
        let value = (to - from).mul_add(share, from) + own.map_or(0.0, |(_, amount)| *amount);
        assert!(part.set_value(parameter, value), "{}", parameter.name());
    }
    part
}

/// The two ends of a host's line, whose FB is one, as a part's and as a note's with amounts added.
fn along(random: &mut Random, own_lfo: bool, mono: bool) -> ([Part; 2], [Amounts; 2]) {
    let [mut from, mut to]: [Part; 2] = patches(random);
    to.patch.voice.feedback = from.patch.voice.feedback;
    for part in [&mut from, &mut to] {
        // The phase of a note's own LFO starts with it.
        part.patch.voice.lfo.sync = true;
        // One that is heard, at a speed that moves.
        if own_lfo {
            let voice = &mut part.patch.voice;
            (voice.lfo.wave, voice.lfo.delay) = (Wave::Triangle, value(0.0));
            (voice.lfo.pitch_depth, voice.pitch_sensitivity) = (value(40.0), value(5.0));
        }
        part.function.portamento_time = value(40.0);
        part.function.polyphony = if mono { Polyphony::Mono } else { Polyphony::Poly };
    }
    if own_lfo {
        (from.patch.voice.lfo.speed, to.patch.voice.lfo.speed) = (value(50.0), value(95.0));
    }
    ([from, to], [0; 2].map(|_| amounts(random, own_lfo)))
}

/// Two renders of notes along a host's line, which goes from sample 1000 to 3500: of notes with patches of their own
/// and of a part that has what they have.
fn assert_alike_along(
    settings: &[(&str, Value)],
    (first, events, changes): (&Part, &[(u64, Kind)], Changes<'_>),
    (start, others): (&Part, &[(u64, Kind)]),
    parts: [&[&Part]; 2],
    label: &str,
) -> bool {
    let mut engines = [first, start].map(|part| prepared(settings, core::slice::from_ref(part)));
    let changes = changes(&engines[0]);
    let none: &[Change] = &[];
    let mut inputs = [0, 1].map(|n| Input {
        host: Host::along(3500),
        events: [events, others][n],
        changes: [&changes, none][n],
        parts: parts[n]
            .iter()
            .map(|part| CompiledPart::new(part, engines[n].configuration()))
            .collect(),
    });
    let [engine, other] = &mut engines;
    let played = [parts[1], &[start]].concat();
    let label = format!("{label}, {settings:?}");
    assert_one_signal([engine, other], inputs.each_mut(), (0, 6000), (&played, 2), &label)
}

/// The pedal of the portamento, down from the start.
const PRESSED: (u64, Kind) = (
    0,
    Kind::Portamento {
        to: To::Channel(0),
        on: true,
    },
);

/// New values of the first part, those of one of its render's parts.
const fn values(index: usize) -> Kind {
    Kind::Values { part: 0, index }
}

#[test]
fn notes_with_patches_of_their_own_go_along_a_host_s_line_as_their_part_does() {
    // A note from before the line, and one that starts on the way and glides from it.
    let mut random = Random(0x0068_6F73_7465_6431);
    let mut told = 0;
    for seed in 0..CASES {
        let own_lfo = seed % 2 == 1;
        let ([from, to], [amounts, _]) = along(&mut random, own_lfo, false);
        let settings = [
            ("lfo.scope", Value::Choice(u8::from(own_lfo))),
            ("scaling.key", Value::Choice(u8::try_from(seed % 3).expect("a choice"))),
        ];
        let own = [0.0, 1.0].map(|share| between(&from, &to, share, &amounts));
        let events = [
            PRESSED,
            (100, on(57, 1)),
            (1000, values(0)),
            (1700, off(1)),
            (2000, on(62, 2)),
            (4500, off(2)),
        ];
        told += u64::from(assert_alike_along(
            &settings,
            (&from, &events, &|engine| {
                let [first, last] = [0, 1].map(|n| Some(patch(engine, &own[n])));
                vec![
                    (100, 0, of(1), first),
                    (1000, 0, of(1), last.clone()),
                    (2000, 0, of(2), last),
                ]
            }),
            (&own[0], &events),
            [&[&to], &[&own[1]]],
            &format!("seed {seed}"),
        ));
    }
    assert!(4 * told >= CASES, "{told}");
}

#[test]
fn a_legato_on_a_host_s_line_takes_the_next_key_s_patch_there() {
    // The next key's numbers lie elsewhere at once, as a whole patch's, and go along the line from there.
    let mut random = Random(0x0068_6F73_7465_6432);
    let mut told = 0;
    for seed in 0..CASES {
        let own_lfo = seed % 2 == 1;
        let ([from, to], [first, mut second]) = along(&mut random, own_lfo, true);
        // The keys transpose alike, so that the part's patch that stands for the second's moves no glide.
        for ((parameter, amount), (_, before)) in second.iter_mut().zip(&first) {
            if parameter.name() == "voice.transpose" {
                *amount = *before;
            }
        }
        let settings = [("lfo.scope", Value::Choice(u8::from(own_lfo)))];
        let part = |share: f64, amounts| between(&from, &to, share, amounts);
        let own = [part(0.0, &first), part(1.0, &first), part(1.0, &second)];
        let there = part(0.4, &second);
        let events = [
            PRESSED,
            (100, on(57, 1)),
            (1000, values(0)),
            (2000, on(62, 2)),
            (4500, Kind::NoteOff { notes: Notes::ALL }),
        ];
        let others = [
            events[0],
            events[1],
            events[2],
            (2000, exchange(1)),
            (2000, values(2)),
            events[3],
            events[4],
        ];
        told += u64::from(assert_alike_along(
            &settings,
            (&from, &events, &|engine| {
                let [a, b, c] = [0, 1, 2].map(|n| Some(patch(engine, &own[n])));
                vec![(100, 0, of(1), a), (1000, 0, of(1), b), (2000, 0, of(2), c)]
            }),
            (&own[0], &others),
            [&[&to], &[&own[1], &there, &own[2]]],
            &format!("seed {seed}"),
        ));
    }
    assert!(4 * told >= CASES, "{told}");
}

#[test]
fn a_note_s_own_speed_and_delay_move_its_own_lfo_from_its_start() {
    // Without LFO SYNC its phase goes on from the part's, whose speed changes there in the other render.
    let mut random = Random(0x006F_776E_5F6C_666F);
    let settings = [("lfo.scope", Value::Choice(1))];
    for seed in 0..CASES {
        let [mut part, _]: [Part; 2] = patches(&mut random);
        let lfo = &mut part.patch.voice.lfo;
        (lfo.sync, lfo.speed, lfo.delay) = (seed % 2 == 0, value(60.0), value(10.0));
        (lfo.pitch_depth, part.patch.voice.pitch_sensitivity) = (value(60.0), value(5.0));
        if part.patch.voice.lfo.wave == Wave::SampleAndHold {
            part.patch.voice.lfo.wave = Wave::Triangle;
        }
        let mut own = part.clone();
        (own.patch.voice.lfo.speed, own.patch.voice.lfo.delay) = (value(83.5), value(30.0));
        let events = [(700, on(57, 7)), (4000, off(7))];
        let others = [(700, exchange(0)), events[0], events[1]];
        compare(
            &settings,
            &part,
            (
                &events,
                &|engine| vec![(700, 0, of(7), Some(patch(engine, &own)))],
                &[&own],
            ),
            (&part, &others, &[&own]),
            &format!("seed {seed}"),
        );
    }
}

/// The part's position of a controller.
const fn moved(controller: Controller, position: f64) -> Kind {
    Kind::Controller {
        to: To::Channel(0),
        controller,
        position,
    }
}

/// The own position of a controller of the notes of an identifier.
const fn touched(id: u64, controller: Controller, position: f64) -> Kind {
    Kind::NoteController {
        notes: of(id),
        controller,
        position,
    }
}

/// The volume of the notes of an identifier.
const fn loud(id: u64, volume: f64) -> Kind {
    Kind::Volume { notes: of(id), volume }
}

/// A part whose controllers have ranges and assignments drawn at random.
fn assigned(random: &mut Random, mut part: Part) -> Part {
    let function = &mut part.function;
    for controller in [
        &mut function.modulation_wheel,
        &mut function.foot_controller,
        &mut function.breath_controller,
        &mut function.aftertouch,
    ] {
        controller.range = value(random.unit() * 99.0);
        controller.assign.pitch = random.index(2) == 0;
        controller.assign.amplitude = random.index(2) == 0;
        controller.assign.eg_bias = random.index(3) == 0;
    }
    part
}

#[test]
fn a_note_s_own_positions_add_to_its_part_s() {
    // One controller moved by the part and by the note, at the note's start and while it
    // sounds, the other three by the part alone: against a part whose controller lies at
    // each sum, or at 1 where the sum lies beyond.
    let mut random = Random(0x706F_7369_7469_6F6E);
    let (mut full, mut less) = (0, 0);
    for seed in 0..2 * CASES {
        let [part] = patches(&mut random);
        let part = assigned(&mut random, part);
        let own = CONTROLLERS[random.index(4)];
        let mut position = || [0.0, 0.125, 0.4, 0.5, 0.75, 1.0][random.index(6)];
        let [first, second, third, fourth] = [(); 4].map(|()| position());
        let sums = [first + second, first + third, fourth + third];
        full += sums.iter().filter(|&&sum| sum >= 1.0).count();
        less += sums.iter().filter(|&&sum| sum < 1.0).count();
        let others = CONTROLLERS
            .iter()
            .filter(|&&controller| controller != own)
            .map(|&controller| (20, moved(controller, 0.3)));
        let others: Vec<(u64, Kind)> = others.collect();
        let events = [
            (50, moved(own, first)),
            (100, on(57, 7)),
            (100, touched(7, own, second)),
            (900, touched(7, own, third)),
            (1600, moved(own, fourth)),
            (2500, off(7)),
        ];
        let [at_start, later, last] = sums.map(|sum: f64| moved(own, sum.at_most(1.0)));
        let summed = [
            (50, at_start),
            (100, on(57, 7)),
            (900, later),
            (1600, last),
            (2500, off(7)),
        ];
        compare(
            &case(&mut random),
            &part,
            (&[&others[..], &events].concat(), &|_| Vec::new(), &[&part]),
            (&part, &[&others[..], &summed].concat(), &[]),
            &format!("seed {seed}, {own:?}, {sums:?}"),
        );
    }
    assert!(full > 10 && less > 10, "{full}, {less}");
}

#[test]
fn a_part_s_new_function_data_take_a_note_s_own_positions() {
    // The ranges and the assignments change under a note with positions of its own, which in
    // half of the cases plays a patch of its own besides, another with the part's new one.
    let mut random = Random(0x7265_6173_7369_676E);
    for seed in 0..CASES {
        let [part, next, mine, then] = patches(&mut random).map(|part| assigned(&mut random, part));
        let with = |patch: Part, of: &Part| Part {
            patch: patch.patch,
            ..of.clone()
        };
        let (mine, then) = (with(mine, &part), with(then, &next));
        let owns = seed % 2 == 1;
        let events = [
            (100, on(57, 7)),
            (100, touched(7, Controller::Foot, 0.625)),
            (100, touched(7, Controller::Aftertouch, 0.5)),
            (1300, exchange(0)),
            (2500, off(7)),
        ];
        let others = [
            (50, moved(Controller::Foot, 0.625)),
            (60, moved(Controller::Aftertouch, 0.5)),
            events[0],
            events[3],
            events[4],
        ];
        let settings = case(&mut random);
        let (start, last) = if owns { (&mine, &then) } else { (&part, &next) };
        let mut one = prepared(&settings, core::slice::from_ref(&part));
        let mut other = prepared(&settings, core::slice::from_ref(start));
        let changes = [(100, &mine), (1300, &then)].map(|(at, own)| (at, 0, of(7), Some(patch(&one, own))));
        let mut inputs = [
            Input {
                events: &events,
                changes: if owns { &changes } else { &[] },
                parts: vec![CompiledPart::new(&next, one.configuration())],
                ..Input::default()
            },
            Input {
                events: &others,
                parts: vec![CompiledPart::new(last, one.configuration())],
                ..Input::default()
            },
        ];
        assert_one_signal(
            [&mut one, &mut other],
            inputs.each_mut(),
            (0, 4000),
            (&[start, last], 1),
            &format!("seed {seed}, own: {owns}, {settings:?}"),
        );
    }
}

/// `control.glide_s` at 10 ms, 480 samples.
const GLIDING: [(&str, Value); 1] = [("control.glide_s", Value::Number(0.01))];

/// The part's bend.
const fn bent(position: f64) -> Kind {
    Kind::Bend {
        to: To::Channel(0),
        position,
    }
}

#[test]
fn a_part_s_new_function_data_take_the_positions_on_their_way() {
    // The wheel and the breath controller go on their ways while the function data give them
    // nothing to do, and new ones give them the amplitude and the EG bias before they arrive
    // (MATH §7.1): from there on as in a part that has had the new ones from the first; and
    // as in one that has never had them once they are taken away on the way.
    let mut random = Random(0x756E_6465_7277_6179);
    let mut heard = 0;
    for seed in 0..CASES {
        let [mut idle] = patches(&mut random);
        idle.patch.voice.feedback = value(0.0);
        for operator in &mut idle.patch.voice.operators {
            operator.amplitude_sensitivity = value(3.0);
        }
        let mut busy = idle.clone();
        busy.function.modulation_wheel.range = value(80.0);
        busy.function.modulation_wheel.assign.amplitude = true;
        busy.function.modulation_wheel.assign.pitch = false;
        busy.function.breath_controller.range = value(60.0);
        busy.function.breath_controller.assign.eg_bias = true;
        idle.function.modulation_wheel.range = value(0.0);
        let events = [
            (100, on(57, 7)),
            (1000, moved(Controller::Wheel, 1.0)),
            (1050, moved(Controller::Breath, 0.75)),
            (1100, exchange(0)),
            (2500, off(7)),
        ];
        let others = [events[0], events[1], events[2], events[4]];
        for (before, after) in [(&idle, &busy), (&busy, &idle)] {
            let mut one = prepared(&GLIDING, core::slice::from_ref(before));
            let mut other = prepared(&GLIDING, core::slice::from_ref(after));
            let mut inputs = [
                Input {
                    events: &events,
                    parts: vec![CompiledPart::new(after, one.configuration())],
                    ..Input::default()
                },
                Input {
                    events: &others,
                    ..Input::default()
                },
            ];
            let (_, peak) = beside::assert_one_signal(
                [&mut one, &mut other],
                inputs.each_mut(),
                (1100, 3500),
                (&[&idle], 1),
                &format!("seed {seed}"),
            );
            heard += u64::from(peak > 1e-3);
        }
    }
    assert!(heard > CASES, "{heard} of {} sound then", 2 * CASES);
}

#[test]
fn a_bend_by_a_step_goes_its_way_without_a_range() {
    // A STEP takes the bend over all of its keys whatever the RANGE is (MATH §2.4), 0 too,
    // also while it is on its way.
    let mut random = Random(0x7374_6570_7065_6462);
    for seed in 0..CASES {
        let [mut part] = patches(&mut random);
        part.function.pitch_bend_step = value([1.0, 3.0, 2.5][random.index(3)]);
        let ranged = |range: f64| {
            let mut part = part.clone();
            part.function.pitch_bend_range = value(range);
            part
        };
        let events = [
            (100, on(57, 7)),
            (500, bent(1.0)),
            (1300, bent(-0.6)),
            (1500, bent(0.0)),
            (2500, off(7)),
        ];
        let engines = [0.0, 7.0].map(|range| prepared(&GLIDING, &[ranged(range)]));
        let [mut one, mut other] = engines;
        let mut inputs = [(); 2].map(|()| Input {
            events: &events,
            ..Input::default()
        });
        assert_one_signal(
            [&mut one, &mut other],
            inputs.each_mut(),
            (0, 3500),
            (&[&part], 1),
            &format!("seed {seed}"),
        );
    }
}

#[test]
fn a_slot_s_next_note_starts_from_what_it_has_of_its_own() {
    // One slot, whose first note has a per-note pitch and positions of its own, still on
    // their ways over a quarter of a second when it has ended and the next begins, which has
    // none; an engine that has had no note plays that one as this one does, while the part's
    // wheel and bend go on theirs.
    let mut random = Random(0x6E65_7874_6F77_6E73);
    for seed in 0..CASES {
        let [part] = patches(&mut random);
        let mut part = assigned(&mut random, part);
        part.function.pitch_bend_range = value(5.0);
        for operator in &mut part.patch.voice.operators {
            operator.envelope.rates[3] = value(99.0);
        }
        // Whose values and phases go by how many notes the part has had.
        if part.patch.voice.lfo.wave == Wave::SampleAndHold {
            part.patch.voice.lfo.wave = Wave::Triangle;
        }
        let mut settings = GLIDING.to_vec();
        settings[0].1 = Value::Number(0.25);
        settings.extend([
            ("voice.count", Value::Integer(1)),
            ("osc.free_phase_start", Value::Choice(1)),
            ("lfo.scope", Value::Choice(1)),
        ]);
        let pitched = |keys: f64| Kind::PerNote { notes: of(1), keys };
        let events = [
            (100, on(57, 1)),
            (100, pitched(3.0)),
            (100, touched(1, Controller::Wheel, 0.75)),
            (150, pitched(-2.0)),
            (150, touched(1, Controller::Wheel, 0.25)),
            (200, off(1)),
            (8000, on(57, 2)),
            (8100, moved(Controller::Wheel, 0.5)),
            (8300, bent(0.7)),
            (9500, moved(Controller::Wheel, 0.0)),
        ];
        let mut one = prepared(&settings, core::slice::from_ref(&part));
        let mut other = one.clone();
        let mut inputs = [&events[..], &events[6..]].map(|events| Input {
            events,
            ..Input::default()
        });
        assert_one_signal(
            [&mut one, &mut other],
            inputs.each_mut(),
            (8000, 13_000),
            (&[&part], 1),
            &format!("seed {seed}"),
        );
    }
}

#[test]
fn a_wheel_that_comes_to_rest_moves_the_gains_up_to_there() {
    // The edges of the LFO's square move the gains while the wheel's depth falls to 0 as they
    // do where it falls to a number that is all but 0 (MATH §7.1, §7.2).
    let mut random = Random(0x6564_6765_7300_0001);
    for seed in 0..CASES {
        let [mut part] = patches(&mut random);
        let voice = &mut part.patch.voice;
        voice.feedback = value(0.0);
        voice.lfo.wave = Wave::Square;
        voice.lfo.speed = value(400.0);
        voice.lfo.delay = value(0.0);
        voice.lfo.amplitude_depth = value(0.0);
        for operator in &mut voice.operators {
            operator.amplitude_sensitivity = value(3.0);
        }
        part.function.modulation_wheel.range = value(99.0);
        part.function.modulation_wheel.assign.amplitude = true;
        part.function.modulation_wheel.assign.pitch = false;
        let engine = prepared(&GLIDING, core::slice::from_ref(&part));
        let render = |last: f64| {
            let events = [
                (50, moved(Controller::Wheel, 1.0)),
                (100, on(57, 1)),
                (1000, moved(Controller::Wheel, last)),
            ];
            Host::default().render(&mut engine.clone(), (&events, &[]), &mut [], 2000)
        };
        let [rests, all_but] = [0.0, 1e-300].map(render);
        let peak = rests.iter().fold(0.0_f64, |peak, sample| peak.at_least(sample.abs()));
        let apart = rests
            .iter()
            .zip(&all_but)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::at_least);
        assert!(peak > 1e-3 && apart <= 1e-9, "seed {seed}: {apart:e}");
    }
}

#[test]
fn a_mono_part_s_keys_sound_with_their_own_positions() {
    // As the keys' own patches: the first key's positions, moved while it is silent, come
    // with it as it sounds again, and the second's go with it.
    let mut random = Random(0x6D6F_6E6F_706F_7321);
    let controller = Controller::Breath;
    for seed in 0..CASES {
        let [mut part] = patches(&mut random);
        part.function.polyphony = Polyphony::Mono;
        part.function.breath_controller.range = value(80.0);
        part.function.breath_controller.assign.pitch = true;
        part.function.breath_controller.assign.amplitude = true;
        let events = [
            (100, on(57, 1)),
            (100, touched(1, controller, 0.25)),
            (1100, on(64, 2)),
            (1100, touched(2, controller, 0.75)),
            (1600, touched(1, controller, 0.5)),
            (2100, off(2)),
            (4000, off(1)),
        ];
        let others = [
            (50, moved(controller, 0.25)),
            events[0],
            (1100, moved(controller, 0.75)),
            events[2],
            (2100, moved(controller, 0.5)),
            events[5],
            events[6],
        ];
        compare(
            &case(&mut random),
            &part,
            (&events, &|_| Vec::new(), &[&part]),
            (&part, &others, &[]),
            &format!("seed {seed}"),
        );
    }
}

/// Asserts that a render is another of one note's signal times a factor that goes from one
/// to the next at samples, within the bounds of both at the larger of the factor and 1, and
/// the product's rounding; false where the outputs' bound tells nothing.
fn assert_scaled(engine: &Engine, part: &Part, renders: [&[f64]; 2], factors: &[(u64, f64)], label: &str) -> bool {
    let [given, plain] = renders;
    let samples = u64::try_from(given.len()).expect("a short render");
    let bounds = Beside::anywhere(&[&part.patch.voice], engine.configuration(), samples, 1);
    let Some(bound) = bounds.output() else {
        return false;
    };
    let mut factor = 1.0_f64;
    for (n, (&given, &plain)) in (0_u64..).zip(given.iter().zip(plain)) {
        factor = factors
            .iter()
            .find(|&&(at, _)| at == n)
            .map_or(factor, |&(_, next)| next);
        let expected = plain * factor;
        let within = f64::EPSILON.mul_add(expected.abs(), bound * factor.at_least(1.0));
        assert!(
            (given - expected).abs() <= within,
            "{label}, sample {n}: {given:e}, not {expected:e}"
        );
    }
    assert!(plain.iter().any(|value| value.abs() > 1e-3), "{label}: nothing sounds");
    true
}

#[test]
fn a_note_s_volume_is_a_factor_of_its_output() {
    // Half the volume from the note's start is half the output.
    let mut random = Random(0x6861_6C66_7321);
    let mut told = 0;
    for seed in 0..CASES {
        let [part] = patches(&mut random);
        let settings = case(&mut random);
        let engine = prepared(&settings, core::slice::from_ref(&part));
        let render = |events: &[(u64, Kind)]| Host::default().render(&mut engine.clone(), (events, &[]), &mut [], 4000);
        let half = render(&[(100, on(57, 1)), (100, loud(1, 0.5)), (2500, off(1))]);
        let whole = render(&[(100, on(57, 1)), (2500, off(1))]);
        let label = format!("seed {seed}, {settings:?}");
        let compared = assert_scaled(&engine, &part, [&half, &whole], &[(0, 0.5)], &label);
        told += u64::from(compared);
    }
    assert!(4 * told >= CASES, "{told}");
}

#[test]
fn the_other_notes_of_a_part_keep_their_positions_and_volumes() {
    let mut random = Random(0x6F74_6865_7270_6F73);
    for seed in 0..CASES {
        let [part] = patches(&mut random);
        let part = assigned(&mut random, part);
        let settings = case(&mut random);
        let notes = [(10, on(50, 1)), (20, on(57, 2)), (30, on(64, 3)), (1500, off(2))];
        let own = [
            (20, touched(2, Controller::Foot, 0.5)),
            (400, moved(Controller::Foot, 0.25)),
            (700, touched(2, Controller::Wheel, 0.75)),
            (900, loud(2, 0.5)),
        ];
        let mut engines = [(); 2].map(|()| prepared(&settings, core::slice::from_ref(&part)));
        let mut hosts = [Host::default(), Host::default()];
        let mut events = [&notes[..], &own].concat();
        let mut plain = [&notes[..], &own[1..2]].concat();
        events.sort_by_key(|&(at, _)| at);
        plain.sort_by_key(|&(at, _)| at);
        let bounds = Beside::anywhere(&[&part.patch.voice], engines[0].configuration(), 2000, 1);
        for n in (0..2000).step_by(16) {
            let ([one, other], [host, second]) = (&mut engines, &mut hosts);
            host.render(one, (&events, &[]), &mut [], 16);
            second.render(other, (&plain, &[]), &mut [], 16);
            let label = format!("seed {seed}, sample {n}, {settings:?}");
            for slot in [0, 2] {
                bounds.assert_slot(0, slot, [&*one, &*other], &label);
            }
        }
    }
}

#[test]
fn the_other_notes_of_a_part_stay_as_they_were() {
    // Four notes, the second of which takes patches of its own at its start and twice
    // later: the voices of the others go on as they do without.
    let mut random = Random(0x6F74_6865_7273);
    for seed in 0..CASES {
        let [part, second, third] = patches(&mut random);
        let settings = case(&mut random);
        let events = [
            (10, on(50, 1)),
            (20, on(57, 2)),
            (30, on(64, 3)),
            (900, on(45, 4)),
            (1500, off(2)),
        ];
        let mut engines = [(); 2].map(|()| prepared(&settings, core::slice::from_ref(&part)));
        let changes = [
            (20, 0, of(2), Some(patch(&engines[0], &second))),
            (700, 0, of(2), Some(patch(&engines[0], &third))),
            (1700, 0, of(2), None),
        ];
        let patches = [&part, &second, &third].map(|part| &part.patch.voice);
        let bounds = Beside::anywhere(&patches, engines[0].configuration(), 2500, 1);
        let mut hosts = [Host::default(), Host::default()];
        let mut apart = 0.0_f64;
        for n in (0..2500).step_by(16) {
            let ([one, other], [host, plain]) = (&mut engines, &mut hosts);
            let given = host.render(one, (&events, &changes), &mut [], 16);
            let expected = plain.render(other, (&events, &[]), &mut [], 16);
            let label = format!("seed {seed}, sample {n}, {settings:?}");
            for slot in [0, 2, 3] {
                bounds.assert_slot(0, slot, [&*one, &*other], &label);
            }
            for (given, expected) in given.iter().zip(&expected) {
                apart = apart.at_least((given - expected).abs());
            }
        }
        assert!(apart > 1e-3, "seed {seed}: {apart:e}");
    }
}

#[test]
fn the_engine_asks_for_the_notes_that_begin_to_sound_and_that_change() {
    // Two parts, the second of which takes the upper keys.
    let mut parts = [Part::initial(true), Part::initial(true)];
    parts[1].lowest_key = Key::new(60).expect("a key");
    let mut engine = prepared(&[], &parts);
    let mut host = Host::default();
    let own = patch(&engine, &parts[0]);
    let mut given = [CompiledPart::new(&parts[0], engine.configuration())];
    let mut asks = |host: &mut Host, events: &[(u64, Kind)], changes: &[Change]| {
        host.asked.clear();
        host.render(&mut engine, (events, changes), &mut given, 10);
        host.asked.clone()
    };
    // Each part that takes a note, in their order, and no other.
    assert_eq!(
        asks(&mut host, &[(0, on(50, 1)), (5, on(70, 2))], &[]),
        [(0, 0), (0, 1), (1, 1)]
    );
    // A part's new patch asks for nothing while its notes have nothing of their own.
    assert_eq!(asks(&mut host, &[(10, exchange(0))], &[]), []);
    // A change in one part, of one note or of all, asks for the voices that play them.
    let change = |at, part, notes| [(at, part, notes, Some(own.clone()))];
    assert_eq!(asks(&mut host, &[], &change(20, 1, of(2))), [(1, 1)]);
    assert_eq!(asks(&mut host, &[], &change(30, 0, Notes::ALL)), [(0, 0), (0, 1)]);
    assert_eq!(asks(&mut host, &[], &change(40, 1, of(1))), []);
    assert_eq!(asks(&mut host, &[], &change(50, 2, Notes::ALL)), []);
    // And now the part's new patch does.
    assert_eq!(asks(&mut host, &[(60, exchange(0))], &[]), [(0, 0), (0, 1)]);
    // A voice that fades out is asked for no more.
    let choke = Kind::Choke { notes: of(1) };
    assert_eq!(asks(&mut host, &[(70, choke)], &change(71, 0, Notes::ALL)), [(0, 1)]);
}

#[test]
fn what_comes_at_a_note_s_own_sample_belongs_to_its_start() {
    // Under `scaling.key = onset-pitch` the keyboard scalings take the pitch at the note's
    // onset: that of a note an octave below its per-note pitch is a note's of that pitch,
    // where the per-note pitch comes at the note's sample, and its own where it comes a
    // sample later.
    let mut part = Part::initial(true);
    let operator = &mut part.patch.voice.operators[0];
    operator.output_level = value(60.0);
    operator.break_point = value(20.0);
    operator.right_depth = value(80.0);
    operator.right_curve = Curve::NegativeExponential;
    let settings = [("scaling.key", Value::Choice(1))];
    let level = |events: &[(u64, Kind)]| {
        let mut engine = prepared(&settings, core::slice::from_ref(&part));
        Host::default().render(&mut engine, (events, &[]), &mut [], 200);
        let at = Instant::at(engine.sample() - 1);
        let context = engine.context_of(0, 0).expect("a slot");
        let probe = engine.voice(0, 0).expect("a voice").probe(0, at, &context);
        probe.and_then(|probe| probe.level).expect("a level")
    };
    let raised = |at| {
        (
            at,
            Kind::PerNote {
                notes: of(1),
                keys: 12.0,
            },
        )
    };
    let [low, high] = [60, 72].map(|key| level(&[(10, on(key, 1))]));
    assert!((low - high).abs() > 1.0, "{low}, {high}");
    for (at, expected) in [(10, high), (11, low)] {
        let given = level(&[(10, on(60, 1)), raised(at)]);
        assert!((given - expected).abs() <= STEPS, "{at}: {given}, not {expected}");
    }
}

#[test]
fn a_note_glides_between_the_keys_that_the_notes_own_patches_transpose() {
    // TRANSPOSE at 24, 36 and 12, none and an octave up and down.
    let gliding = |mono: bool, follow: bool| {
        let mut part = Part::initial(true);
        part.function.portamento_time = value(60.0);
        part.function.portamento_mode = if follow {
            PortamentoMode::Follow
        } else {
            PortamentoMode::Retain
        };
        part.function.polyphony = if mono { Polyphony::Mono } else { Polyphony::Poly };
        part
    };
    let transposed = |engine: &Engine, part: &Part, transpose: f64| {
        let mut part = part.clone();
        part.patch.voice.transpose = value(transpose);
        patch(engine, &part)
    };
    let pedal = (
        0,
        Kind::Portamento {
            to: To::Channel(0),
            on: true,
        },
    );
    // The key heard in a slot at the engine's last sample, and the one that it goes to.
    let assert_heard = |engine: &Engine, slot: usize, heard: f64, goal: f64| {
        let at = Instant::at(engine.sample() - 1);
        let context = engine.context_of(0, slot).expect("a slot");
        let voice = engine.voice(0, slot).expect("a voice");
        let given = (voice.heard(at, &context).expect("a key"), voice.transposed());
        assert!(
            near(given.0, heard, 8.0) && near(given.1, goal, 8.0),
            "{given:?}, not {heard}, {goal}"
        );
    };
    let settings = [];
    // Under retain from the key of the part's note before.
    let part = gliding(false, false);
    let mut engine = prepared(&settings, core::slice::from_ref(&part));
    let changes = [
        (10, 0, of(1), Some(transposed(&engine, &part, 36.0))),
        (100, 0, of(2), Some(transposed(&engine, &part, 12.0))),
    ];
    let events = [pedal, (10, on(60, 1)), (100, on(64, 2))];
    Host::default().render(&mut engine, (&events, &changes), &mut [], 101);
    assert_heard(&engine, 1, 72.0, 52.0);
    // Under follow a voice whose key is up goes to the new note's key by its own patch.
    let part = gliding(false, true);
    let mut engine = prepared(&settings, core::slice::from_ref(&part));
    let changes = [(10, 0, of(1), Some(transposed(&engine, &part, 36.0)))];
    let events = [pedal, (10, on(60, 1)), (20, off(1)), (100, on(64, 2))];
    Host::default().render(&mut engine, (&events, &changes), &mut [], 101);
    assert_heard(&engine, 0, 72.0, 76.0);
    // A mono part's legato, from the key heard to the next, there and back.
    let part = gliding(true, false);
    let mut engine = prepared(&settings, core::slice::from_ref(&part));
    let changes = [(10, 0, of(1), Some(transposed(&engine, &part, 36.0)))];
    let events = [(10, on(60, 1)), (100, on(64, 2)), (60_000, off(2))];
    let mut host = Host::default();
    host.render(&mut engine, (&events, &changes), &mut [], 101);
    assert_heard(&engine, 0, 72.0, 64.0);
    host.render(&mut engine, (&events, &changes), &mut [], 59_900);
    assert_heard(&engine, 0, 64.0, 72.0);
}

#[test]
fn a_render_with_notes_own_patches_keeps_to_its_signal_in_other_blocks() {
    // The engine alone: the same events and patches with 48 samples in a block or in blocks
    // of their own.
    let mut random = Random(0x626C_6F63_6B73);
    for seed in 0..CASES {
        let [part, own] = patches(&mut random);
        let settings = case(&mut random);
        let mut engine = prepared(&settings, core::slice::from_ref(&part));
        let mut single = engine.clone();
        let changes = [(100, 0, of(7), Some(patch(&engine, &own)))];
        let events = [(100, on(57, 7)), (900, off(7))];
        let bounds = Beside::anywhere(&[&own.patch.voice], engine.configuration(), 2000, 1);
        let mut hosts = [Host::default(), Host::default()];
        for start in (0..2000).step_by(48) {
            let label = format!("seed {seed}, from sample {start}, {settings:?}");
            let whole = hosts[0].render(&mut engine, (&events, &changes), &mut [], 48);
            for expected in whole {
                let given = hosts[1].render(&mut single, (&events, &changes), &mut [], 1);
                bounds.assert_outputs([given[0], expected], &label);
            }
            bounds.assert_states(0, [&engine, &single], &label);
        }
    }
}

#[test]
fn a_reset_engine_forgets_the_notes_own_patches() {
    let mut random = Random(0x7265_7365_7421);
    let [part, own] = patches(&mut random);
    let mut engine = prepared(&case(&mut random), core::slice::from_ref(&part));
    let fresh = common::state(&engine);
    let changes = [(10, 0, of(1), Some(patch(&engine, &own)))];
    Host::default().render(&mut engine, (&[(10, on(57, 1))], &changes), &mut [], 300);
    assert_ne!(common::state(&engine), fresh);
    engine.reset();
    let reset = common::state(&engine);
    assert_eq!(reset.len(), fresh.len());
    for (given, expected) in reset.iter().zip(&fresh) {
        assert!(says_the_same(given, expected), "{given}, not {expected}");
    }
}

#[test]
fn the_quietest_voice_is_told_by_its_note_s_own_patch() {
    // Two voices held on one key, under `scaling.key = pitch`, where an operator's level is
    // its patch's at every instant. The second note's own patch falls quiet, or the
    // first's; the third note takes the quieter.
    let mut part = Part::initial(true);
    part.patch.voice.operators[0].output_level = value(90.0);
    let mut quiet = part.clone();
    quiet.patch.voice.operators[0].output_level = value(60.0);
    let settings = [
        ("voice.count", Value::Integer(2)),
        ("voice.steal", Value::Choice(2)),
        ("scaling.key", Value::Choice(2)),
        ("param.level_glide_s", Value::Number(0.0)),
    ];
    for (id, slot) in [(1, 0), (2, 1)] {
        let mut engine = prepared(&settings, core::slice::from_ref(&part));
        let changes = [(500, 0, of(id), Some(patch(&engine, &quiet)))];
        let events = [(0, on(60, 1)), (10, on(60, 2)), (1000, on(72, 3))];
        Host::default().render(&mut engine, (&events, &changes), &mut [], 1001);
        let keys = [0, 1].map(|slot| engine.voice(0, slot).and_then(Voice::note).map(|note| note.key));
        let mut expected = [Some(60.0); 2];
        expected[slot] = Some(72.0);
        assert_eq!(keys, expected, "{id}");
    }
}

#[test]
fn a_slot_s_next_note_plays_the_part_s_patch_again() {
    // One slot, whose first note has a patch of its own and ends; an engine that has had no
    // note plays the next as this one does, from the same instant.
    let mut random = Random(0x6E65_7874);
    let [mut part, mut own] = patches(&mut random);
    for part in [&mut part, &mut own] {
        for operator in &mut part.patch.voice.operators {
            operator.envelope.rates[3] = value(99.0);
        }
    }
    let settings = [
        ("voice.count", Value::Integer(1)),
        ("osc.free_phase_start", Value::Choice(1)),
        ("lfo.scope", Value::Choice(1)),
    ];
    let mut engine = prepared(&settings, core::slice::from_ref(&part));
    let mut other = engine.clone();
    let changes = [(100, 0, of(1), Some(patch(&engine, &own)))];
    let events = [(100, on(57, 1)), (200, off(1)), (20_000, on(57, 2))];
    let mut inputs = [
        Input {
            events: &events,
            changes: &changes,
            parts: Vec::new(),
            ..Input::default()
        },
        Input {
            events: &events[2..],
            changes: &[],
            parts: Vec::new(),
            ..Input::default()
        },
    ];
    assert_one_signal(
        [&mut engine, &mut other],
        inputs.each_mut(),
        (20_000, 24_000),
        (&[&part], 1),
        "the next note",
    );
    assert_eq!(
        engine.voice(0, 0).and_then(Voice::note).map(|note| note.key),
        Some(57.0)
    );
}
