// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the sessions of the plugin's tests are drawn from, of whatever format it is: numbers, settings
//! and system-exclusive messages.

#![allow(dead_code, unreachable_pub, reason = "each of the formats draws some of it")]

use std::path::Path;

use keptone_host::parameters::{Extent, Parameter};
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Value};
use keptone_model::state::State;
use keptone_model::system::{Block, ProgramSelect};
use keptone_model::syx::{self, Options};
use keptone_model::voice::Value as Number;

/// The outputs of a `SplitMix64` generator, one after another.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, count: u32) -> u32 {
        u32::try_from(self.next() % u64::from(count)).expect("below 32 bits")
    }

    pub fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[usize::try_from(self.below(u32::try_from(of.len()).expect("a few"))).expect("a place")]
    }

    pub fn byte(&mut self, count: u32) -> u8 {
        u8::try_from(self.below(count)).expect("a byte")
    }

    /// From one number to another.
    pub fn within(&mut self, least: f64, most: f64) -> f64 {
        f64::from(self.below(1 << 20)) / 1_048_575.0 * (most - least) + least
    }

    /// A number of a range or beyond it, or one that is none.
    pub fn number(&mut self, least: f64, most: f64) -> f64 {
        match self.below(40) {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => -1.0e300,
            3 => 1.0e18,
            4 | 5 => self.within(3.0 * least - 2.0 * most, 3.0 * most - 2.0 * least),
            _ => self.within(least, most),
        }
    }
}

/// The system-exclusive messages of the seeds of the reader's fuzzing.
pub fn dumps() -> Vec<Vec<u8>> {
    let others = [
        "messages.syx",
        "performance.syx",
        "performances.syx",
        "dx7ii.syx",
        "tx802.syx",
    ];
    [voices(), read(&others)].concat()
}

/// Those of them that change voices alone, and no channel that a part receives.
pub fn voices() -> Vec<Vec<u8>> {
    read(&["voice.syx", "bank.syx", "supplement.syx", "keys.syx"])
}

/// The messages of the seeds of these names.
fn read(names: &[&str]) -> Vec<Vec<u8>> {
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx");
    names
        .iter()
        .flat_map(|name| {
            let bytes = std::fs::read(seeds.join(name)).expect("a seed");
            syx::read(&bytes, Options::default())
                .map(|message| bytes[message.offset..message.offset + message.length].to_vec())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The most operators of a voice in the states that are drawn.
pub const OPERATORS: u8 = 14;

/// A parameter drawn at random of two parts of that many operators, of which a plugin has all or fewer.
pub fn any_parameter(random: &mut Random) -> Parameter {
    let extent = Extent::new(2, OPERATORS.into());
    let count = u32::try_from(Parameter::count(extent)).expect("some hundreds");
    let place = usize::try_from(random.below(count)).expect("a place");
    Parameter::at(place, extent).expect("a parameter")
}

/// A graph of so many operators in which few hear one another, and which levels those have that a voice has not.
fn with_graph(random: &mut Random, patch: &mut Patch, operators: u8) {
    let mut edges = Vec::new();
    for from in 1..operators {
        let to = random.byte(u32::from(from));
        let kind = random.pick(&[Kind::Modulation, Kind::Modulation, Kind::Feedback]);
        if random.below(3) > 0 {
            edges.push((from, to, kind));
        }
        if random.below(8) == 0 {
            edges.push((from, from, Kind::Feedback));
        }
    }
    let edges = edges.into_iter().map(|(from, to, kind)| Edge {
        from: from.into(),
        to: to.into(),
        kind,
    });
    let carriers: Vec<usize> = (0..operators)
        .filter(|_| random.below(3) == 0)
        .map(usize::from)
        .collect();
    let graph = Graph::new(operators.into(), edges, carriers).expect("a graph");
    assert!(patch.user_graph.draw(&graph));
    patch.play_user_graph();
    for operator in 6..usize::from(operators) {
        let own = patch.operator_mut(operator).expect("an operator");
        own.output_level = Number::new(random.byte(100).into()).expect("a level");
        own.coarse = Number::new(random.byte(5).into()).expect("a ratio");
    }
}

/// A state of settings drawn among those that a plugin is likely to have, small enough to render
/// at once.
pub fn configured(random: &mut Random) -> State {
    let mut state = State::new();
    let mut set = |name: &str, value| {
        let number = settings::number_of(name).expect("a setting");
        assert!(state.set_setting(number, value), "{name}");
    };
    set("voice.count", Value::Integer(random.pick(&[1, 2, 6, 16])));
    set("part.count", Value::Integer(random.pick(&[1, 2, 3])));
    set("output.kernel_s", Value::Number(random.pick(&[0.005, 0.002])));
    set("voice.max_panels", Value::Integer(random.pick(&[16, 256])));
    set("output.channels", Value::Choice(random.pick(&[0, 0, 1])));
    set("lfo.scope", Value::Choice(random.pick(&[0, 1])));
    set("expression.notes", Value::Integer(random.pick(&[0, 3, 256])));
    set("midi.mpe_lower", Value::Integer(random.pick(&[0, 0, 7])));
    set("syx.report_bytes", Value::Integer(random.pick(&[0, 300, 262_144])));
    set("syx.accept_bad_checksum", Value::Switch(random.below(2) == 0));
    let operators = random.pick(&[6, 6, 6, 3, 9, OPERATORS]);
    set("graph.operators", Value::Integer(operators.into()));
    for part in state.parts_mut() {
        if random.below(3) == 0 {
            with_graph(random, &mut part.patch, operators.max(2));
        }
    }
    state.system.program_select = random.pick(&[ProgramSelect::Voice, ProgramSelect::Performance]);
    state.system.receive_block = random.pick(&[Block::FIRST, Block::new(2.0).expect("a block")]);
    state
}

/// The same for sessions that are held to one another in other blocks: with two channels, and with as many panels as a
/// voice asks for, since one that runs out of them is silent for a quantum, and how many it asks for goes by where a block's
/// end cuts a line of the host's.
pub fn compared(random: &mut Random) -> State {
    let mut state = configured(random);
    for name in ["output.channels", "voice.max_panels"] {
        let number = settings::number_of(name).expect("a setting");
        let initial = settings::SPECS[usize::from(number)].default;
        assert!(state.set_setting(number, initial));
    }
    state
}
