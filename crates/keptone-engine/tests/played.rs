// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Events that the engine asks its player for (docs/DESIGN.md §6.2): those of a sample one after
//! another as each has acted, however many, with the compiled parts that they name; beside the
//! same input given as lists with its blocks, one signal within the bounds of both renders'
//! roundings, and the same ends of notes.

mod common;

use common::beside::Beside;
use common::{Random, scales};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Ended, Engine, Event, Key, Kind, Notes, Played, Player};
use keptone_engine::voice::Voice;
use keptone_model::part::Part;
use keptone_model::settings::Settings;

/// A player that has the events of one sample, in their order, and compiled parts.
struct Hands<'a> {
    events: std::slice::Iter<'a, (u64, Kind)>,
    parts: Vec<Option<CompiledPart>>,
    /// The sample of the block's first, and each end by its sample.
    from: u64,
    ended: Vec<(u64, Played)>,
    /// How many events it has been asked for and how many parts have come back.
    asked: usize,
    replaced: usize,
}

impl Player for Hands<'_> {
    fn event(&mut self) -> Option<Event> {
        self.asked += 1;
        self.events.next().map(|&(_, kind)| Event::at(0, kind))
    }

    fn compiled(&mut self, index: usize) -> Option<CompiledPart> {
        self.parts.get_mut(index)?.take()
    }

    fn replaced(&mut self, index: usize, old: CompiledPart) {
        self.replaced += 1;
        assert!(self.parts[index].replace(old).is_none());
    }

    fn ended(&mut self, ended: Ended) {
        self.ended.push((self.from + u64::from(ended.offset), ended.note));
    }
}

/// A count of samples as an index.
fn size(samples: u64) -> usize {
    usize::try_from(samples).expect("a short block")
}

/// An input's render with its events in lists, in blocks of random lengths, and the ends of its
/// notes.
fn listed(
    engine: &mut Engine,
    random: &mut Random,
    (events, parts): (&[(u64, Kind)], &[CompiledPart]),
    samples: u64,
) -> (Vec<f64>, Vec<(u64, Played)>) {
    let mut parts = parts.to_vec();
    let (mut out, mut ends, mut from) = (Vec::new(), Vec::new(), 0);
    while from < samples {
        let to = (from + 1 + random.below(700)).min(samples);
        let within: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (from..to).contains(at))
            .map(|&(at, kind)| Event::at(u32::try_from(at - from).expect("a short block"), kind))
            .collect();
        let (mut left, mut right) = (vec![0.0; size(to - from)], vec![0.0; size(to - from)]);
        engine.render_notes(
            &within,
            &mut parts,
            &mut [&mut left, &mut right],
            &mut |ended: Ended| {
                ends.push((from + u64::from(ended.offset), ended.note));
            },
        );
        out.extend(left);
        from = to;
    }
    (out, ends)
}

/// The same with its events asked for, in blocks that go from one event's sample to the next.
fn asked(
    engine: &mut Engine,
    (events, parts): (&[(u64, Kind)], &[CompiledPart]),
    samples: u64,
) -> (Vec<f64>, Vec<(u64, Played)>) {
    let mut hands = Hands {
        events: [].iter(),
        parts: parts.iter().cloned().map(Some).collect(),
        from: 0,
        ended: Vec::new(),
        asked: 0,
        replaced: 0,
    };
    let mut out = Vec::new();
    let mut rest = events;
    while hands.from < samples {
        let (now, later) = rest.split_at(rest.partition_point(|&(at, _)| at <= hands.from));
        rest = later;
        let to = rest.first().map_or(samples, |&(at, _)| at);
        (hands.events, hands.asked, hands.replaced) = (now.iter(), 0, 0);
        let (mut left, mut right) = (vec![0.0; size(to - hands.from)], vec![0.0; size(to - hands.from)]);
        engine.render_notes(&[], &mut [], &mut [&mut left, &mut right], &mut hands);
        // Asked once more than there are, and every part back.
        assert_eq!(hands.asked, now.len() + 1);
        let changes = now
            .iter()
            .filter(|(_, kind)| matches!(kind, Kind::Patch { .. } | Kind::Values { .. }));
        assert_eq!(hands.replaced, changes.count());
        assert!(hands.parts.iter().all(Option::is_some));
        out.extend(left);
        hands.from = to;
    }
    (out, hands.ended)
}

#[test]
fn events_asked_for_act_as_events_given() {
    let (mut told, mut ended) = (0, 0);
    let seeds = if cfg!(debug_assertions) { 12 } else { 120 };
    for seed in 0..seeds {
        let mut random = Random(0x706c_6179 + seed);
        let settings = scales::settings(&mut random);
        let mut parts: Vec<Part> = (0..3).map(|_| scales::part(&mut random)).collect();
        let mut own = Random(!seed);
        for part in parts.iter_mut().filter(|_| seed.is_multiple_of(2)) {
            scales::factors(part, &mut own);
        }
        let samples = 6000;
        let mut events = scales::events(&mut random, samples, 2);
        // Half of them at the sample of the one before.
        for n in 1..events.len() {
            if random.one_in(2) {
                events[n].0 = events[n - 1].0;
            }
        }
        let mut engine = Engine::new(&settings, 48_000.0, &parts[..1]).expect("an engine");
        let compiled: Vec<CompiledPart> = parts[1..]
            .iter()
            .map(|part| CompiledPart::new(part, engine.configuration()))
            .collect();
        let mut other = engine.clone();
        let input = (&events[..], &compiled[..]);
        let (expected, ends) = listed(&mut engine, &mut random, input, samples);
        let (given, given_ends) = asked(&mut other, input, samples);
        assert_eq!(given_ends, ends, "seed {seed}");
        ended += ends.len();
        let patches: Vec<_> = parts.iter().map(|part| &part.patch.voice).collect();
        let voices = engine.configuration().voice_count;
        let beside = Beside::anywhere(&patches, engine.configuration(), samples, voices);
        for (n, (&given, &expected)) in given.iter().zip(&expected).enumerate() {
            beside.assert_outputs([given, expected], &format!("seed {seed}, sample {n}"));
        }
        beside.assert_states(0, [&other, &engine], &format!("seed {seed}"));
        told += u64::from(beside.output().is_some());
    }
    assert!(told >= seeds / 8 && 3 * ended > size(seeds), "{told} {ended}");
}

/// At one sample the events that come with the block act before those that the engine asks for:
/// a release asked for finds the note that the block starts there, and not the one asked for after
/// it. In a block of no samples they act so as well, at the instant at which the next one begins.
#[test]
fn what_is_asked_for_acts_after_what_comes_with_the_block() {
    let notes = Notes {
        id: Some(1),
        ..Notes::ALL
    };
    let on = |key| Kind::NoteOn {
        channel: 0,
        key: Key::new(key).expect("a key"),
        velocity: 100.0,
        id: Some(1),
    };
    let events = [(0, Kind::NoteOff { notes }), (0, on(64))];
    let start = Event::at(0, on(60));
    let given = [false, true].map(|empty| {
        let mut engine = Engine::new(&Settings::new(), 48_000.0, &[Part::initial(true)]).expect("an engine");
        let mut hands = Hands {
            events: events.iter(),
            parts: Vec::new(),
            from: 0,
            ended: Vec::new(),
            asked: 0,
            replaced: 0,
        };
        let mut coming = &[start][..];
        if empty {
            let none: &mut [&mut [f64]] = &mut [&mut [], &mut []];
            engine.render_notes(core::mem::take(&mut coming), &mut [], none, &mut hands);
            assert_eq!((hands.asked, hands.ended.len()), (3, 0));
        }
        let (mut left, mut right) = (vec![0.0; 4000], vec![0.0; 4000]);
        engine.render_notes(coming, &mut [], &mut [&mut left, &mut right], &mut hands);
        assert_eq!((hands.asked, hands.ended.len()), (if empty { 4 } else { 3 }, 1));
        assert_eq!(hands.ended[0].1.key.get(), 60);
        (left, hands.ended)
    });
    let [(first, ended), (second, then)] = given;
    assert_eq!(ended, then);
    let engine = Engine::new(&Settings::new(), 48_000.0, &[Part::initial(true)]).expect("an engine");
    let beside = Beside::anywhere(&[&Part::initial(true).patch.voice], engine.configuration(), 4000, 2);
    for (n, (&first, &second)) in first.iter().zip(&second).enumerate() {
        beside.assert_outputs([first, second], &format!("sample {n}"));
    }
    assert!(first.iter().any(|x| x.abs() > 0.01));
}

/// A thousand notes' starts and releases at one sample, which a list would have to hold, and a
/// part that nobody has.
#[test]
fn a_sample_takes_as_many_events_as_there_are() {
    let mut events = Vec::new();
    for n in 0..1000_u64 {
        let key = Key::new(u8::try_from(n % 90 + 20).expect("a key")).expect("a key");
        events.push((
            0,
            Kind::NoteOn {
                channel: 0,
                key,
                velocity: 100.0,
                id: Some(n),
            },
        ));
        if n + 1 < 1000 {
            let notes = Notes {
                id: Some(n),
                ..Notes::ALL
            };
            events.push((0, Kind::NoteOff { notes }));
        }
        events.push((0, Kind::Patch { part: 0, index: 7 }));
    }
    let mut engine = Engine::new(&Settings::new(), 48_000.0, &[Part::initial(true)]).expect("an engine");
    let mut hands = Hands {
        events: events.iter(),
        parts: Vec::new(),
        from: 0,
        ended: Vec::new(),
        asked: 0,
        replaced: 0,
    };
    let (mut left, mut right) = (vec![0.0; 500], vec![0.0; 500]);
    engine.render_notes(&[], &mut [], &mut [&mut left, &mut right], &mut hands);
    assert_eq!((hands.asked, hands.replaced), (events.len() + 1, 0));
    // The last still sounds, in one voice of the sixteen.
    let voices = (0..16).filter_map(|slot| engine.voice(0, slot).and_then(Voice::note));
    assert!(voices.count() > 0 && engine.sounding() > 0);
    assert!(left.iter().any(|x| x.abs() > 0.01));
}
