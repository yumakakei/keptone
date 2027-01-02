// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the inputs of any bytes say that the plugin's tests drive it by, of whatever format it is
//! (docs/DESIGN.md §9.2): the numbers, the names and the settings in them; and the inputs themselves,
//! made at random and from the seeds of a format's fuzz target.

#![allow(dead_code, unreachable_pub, reason = "each of the formats reads some of it")]

use std::path::Path;

use keptone_host::parameters::{Extent, Parameter};
use keptone_model::settings::{self, Value};
use keptone_model::state::State;
use keptone_model::system::{Block, ProgramSelect};

/// An input's bytes, 0 after the last.
#[derive(Debug)]
pub struct Bytes<'a>(pub &'a [u8]);

impl Bytes<'_> {
    pub fn byte(&mut self) -> u8 {
        let Some((&byte, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        byte
    }

    pub fn array<const N: usize>(&mut self) -> [u8; N] {
        [(); N].map(|()| self.byte())
    }

    /// So many, as far as there are.
    pub fn take(&mut self, count: usize) -> &[u8] {
        let (taken, rest) = self.0.split_at(count.min(self.0.len()));
        self.0 = rest;
        taken
    }

    /// As many as two bytes before them say.
    pub fn counted(&mut self) -> &[u8] {
        let count = usize::from(u16::from_le_bytes(self.array()));
        self.take(count)
    }

    /// A number of a range and half as much again beyond it, in the steps of a byte; one that a host
    /// may give by mistake, which is none, one without end, the largest there are, the least or a 0
    /// from below; or any at all.
    pub fn number(&mut self, least: f64, most: f64) -> f64 {
        match self.byte() {
            248 => f64::NAN,
            249 => f64::INFINITY,
            250 => f64::NEG_INFINITY,
            251 => f64::MAX,
            252 => f64::MIN,
            253 => f64::from_bits(1),
            254 => -0.0,
            255 => f64::from_bits(u64::from_le_bytes(self.array())),
            step => least + (most - least) * (f64::from(step) - 40.0) / 160.0,
        }
    }

    /// The same in 32 bits.
    #[expect(clippy::cast_possible_truncation, reason = "the nearest of 32 bits")]
    #[expect(clippy::as_conversions, reason = "no other conversion rounds a binary64 to 32 bits")]
    pub fn small(&mut self, least: f64, most: f64) -> f32 {
        self.number(least, most) as f32
    }

    /// A number that names something, −1 for any.
    pub fn name(&mut self) -> i8 {
        i8::from_le_bytes(self.array())
    }

    /// A state of settings that make an engine small enough to prepare and to render at once.
    pub fn state(&mut self) -> State {
        let [voices, parts, flags, notes] = self.array();
        let mut state = State::new();
        let on = |bit: u8| u64::from(flags >> bit & 1);
        let choice = |bit: u8| Value::Choice(flags >> bit & 1);
        for (name, value) in [
            ("voice.count", Value::Integer(1 + u64::from(voices % 4))),
            ("part.count", Value::Integer(1 + u64::from(parts % 3))),
            ("output.kernel_s", Value::Number(if on(0) == 1 { 0.002 } else { 0.005 })),
            ("output.channels", choice(1)),
            ("lfo.scope", choice(2)),
            ("midi.mpe_lower", Value::Integer(5 * on(3))),
            ("syx.accept_bad_checksum", Value::Switch(on(4) == 0)),
            ("syx.report_bytes", Value::Integer(300 * on(5))),
            ("expression.notes", Value::Integer(u64::from(notes % 5))),
            (
                "graph.operators",
                Value::Integer([6, 9, 3, 12][usize::from(notes / 5 % 4)]),
            ),
            ("voice.max_panels", Value::Integer(16)),
        ] {
            let number = settings::number_of(name).expect("a setting");
            assert!(state.set_setting(number, value), "{name}");
        }
        if on(6) == 1 {
            state.system.program_select = ProgramSelect::Performance;
        }
        if on(7) == 1 {
            state.system.receive_block = Block::SECOND;
        }
        state
    }
}

/// The parameter at a place that an input says: of two parts of six operators, or from 1024 on of two parts of twelve. None
/// at most others.
pub fn parameter_at(place: u16) -> Option<Parameter> {
    let place = usize::from(place);
    let further = || Parameter::at(place.checked_sub(1024)?, Extent::new(2, 12));
    Parameter::at(place, Extent::new(2, 6)).or_else(further)
}

/// The channels of the output that a state's settings ask for.
pub fn channels(state: &State) -> u8 {
    let number = settings::number_of("output.channels").expect("a setting");
    if state.settings().get(number) == Some(Value::Choice(1)) {
        1
    } else {
        2
    }
}

/// The outputs of a `SplitMix64` generator, one after another.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        let count = u64::try_from(count).expect("a small count");
        usize::try_from(self.next() % count).expect("below a small count")
    }

    fn byte(&mut self) -> u8 {
        self.next().to_le_bytes()[0]
    }
}

/// The inputs that a directory of fuzz/ keeps for a target, none where there are none.
fn kept(directory: &str, target: &str) -> Vec<Vec<u8>> {
    let fuzz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz");
    let Ok(entries) = std::fs::read_dir(fuzz.join(directory).join(target)) else {
        return Vec::new();
    };
    entries
        .map(|entry| std::fs::read(entry.expect("a directory entry").path()).expect("an input"))
        .collect()
}

/// How many inputs a test makes: a great many of a file's, which is read at once, many of a plugin's, and few of an
/// editor's, each of whose acts may ask for a frame.
#[derive(Debug, Clone, Copy)]
pub enum Often {
    Always,
    Many,
    Few,
}

impl Often {
    const fn count(self) -> usize {
        match (self, cfg!(debug_assertions)) {
            (Self::Always, false) => 300_000,
            (Self::Always, true) => 60_000,
            (Self::Many, false) => 600,
            (Self::Many, true) => 60,
            (Self::Few, false) => 120,
            (Self::Few, true) => 20,
        }
    }
}

/// Drives the plugin by inputs made at random, and by those that once broke a promise, which
/// fuzz/regressions/ keeps for a target.
pub fn at_random(target: &str, seed: u64, often: Often, drive: impl Fn(&[u8])) {
    let mut random = Random(seed);
    for _ in 0..often.count() {
        let input: Vec<u8> = (0..random.below(600)).map(|_| random.byte()).collect();
        drive(&input);
    }
    for input in kept("regressions", target) {
        drive(&input);
    }
}

/// Drives it by a target's seeds in fuzz/seeds/, and by what a few changes make of them.
pub fn near_the_seeds(target: &str, seed: u64, often: Often, drive: impl Fn(&[u8])) {
    let mut random = Random(seed);
    let seeds = kept("seeds", target);
    assert!(!seeds.is_empty(), "no seeds");
    for seed in &seeds {
        drive(seed);
        for _ in 0..often.count() / 5 {
            let mut input = seed.clone();
            for _ in 0..=random.below(6) {
                let at = random.below(input.len() + 1);
                match random.below(4) {
                    0 | 1 if at < input.len() => input[at] ^= 1 << random.below(8),
                    2 => input.insert(at, random.byte()),
                    _ => input.truncate(at.max(input.len() / 2)),
                }
            }
            drive(&input);
        }
    }
}
