// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the plugin does with any calls that a host of Audio Units may make of it, held to what it
//! promises: a property of an input of any bytes, which panics where the plugin breaks its promise. The
//! mutation tests of keptone-auv2 (`any_calls.rs`) check it on inputs made at random, and a fuzz target
//! of fuzz/libfuzzer, which takes this file and the simulator by their paths, on what libFuzzer makes
//! up: the two check the same.

#![allow(dead_code, unreachable_pub, reason = "each of the tests takes some of it")]

use bytes::{Bytes, channels};
use keptone_auv2::abi::{self, error, property, scope};
use keptone_host::parameters::Parameter;
use keptone_model::id::ParameterId;
use keptone_model::settings::Value;
use keptone_model::state;

#[path = "../../../keptone-clap/tests/bytes/mod.rs"]
pub mod bytes;

use crate::simulator::{Block, Host, line, step};

/// The most work that an input may ask for, in samples rendered: a call that renders none takes as
/// long as some of them, which [`price`] says, so that no input of any length keeps a target for
/// longer than a few seconds.
const MOST: u32 = 8192;

/// What a call costs beside the samples that it renders, in samples, by the time that both take under
/// the address sanitizer.
const fn price(call: u8) -> u32 {
    match call {
        // Every parameter's value, twice.
        0xd1 => 400,
        // An engine prepared.
        0xd3 => 600,
        // A state written, read and loaded.
        0xe0..=0xef => 20,
        _ => 10,
    }
}

/// Asserts that a render is one that a host can take: every sample a number, not said to be silent
/// where it is not, and what goes out beside it whole messages at its own frames.
pub fn assert_sound(block: &Block, label: &str) {
    assert_eq!(block.result, abi::OK, "{label}");
    for channel in &block.channels {
        for (n, sample) in channel.iter().enumerate() {
            assert!(sample.is_finite(), "{label}, sample {n}: {sample}");
        }
    }
    // Of 32 bits a sample may be 0 that is not.
    let silent = block.channels.iter().flatten().all(|&sample| sample == 0.0);
    assert!(silent || !block.silent, "{label}");
    let frames = u64::try_from(block.channels.first().map_or(0, Vec::len)).expect("a short render");
    for (at, bytes) in &block.sent {
        assert!(*at < frames.max(1), "{label}: {at}");
        assert_eq!((bytes.first(), bytes.last()), (Some(&0xf0), Some(&0xf7)), "{label}");
    }
}

/// The parameter that an identifier names, where it names one of any part's.
fn named(id: u32) -> Option<Parameter> {
    Parameter::of(ParameterId::from_bits(id)?, u16::MAX)
}

impl Bytes<'_> {
    /// A parameter's identifier, by its place among those of two parts, or any at all; and its range.
    fn parameter(&mut self) -> (u32, (f64, f64)) {
        let place = usize::from(u16::from_le_bytes(self.array()));
        if let Some(parameter) = Parameter::at(place, 2) {
            return (parameter.id().bits(), parameter.range());
        }
        let id = u32::from_le_bytes(self.array());
        (id, named(id).map_or((0.0, 1.0), Parameter::range))
    }

    /// Has the host say something to the next render, which is of so many frames, at one of these or just
    /// after them.
    fn say(&mut self, host: &Host, frames: u8, ready: bool) {
        let kind = self.byte();
        let at = u32::from(self.byte()) % (u32::from(frames) + 2);
        let said = match kind % 10 {
            0 | 1 => host.midi(self.array(), at),
            2 => {
                let [one, other] = [self.array(), self.array()].map(u32::from_be_bytes);
                host.packets(&[(u64::from(kind >> 6), vec![one, other])], at)
            }
            3 => {
                let (words, _) = self.counted().as_chunks::<4>();
                let words: Vec<u32> = words.iter().map(|&word| u32::from_be_bytes(word)).collect();
                host.packets(&[(0, vec![]), (9, words)], at)
            }
            4 => {
                let bytes = self.counted().to_vec();
                match host.sysex(&bytes) {
                    Err(error::PARAMETER) if bytes.is_empty() => return,
                    said => said,
                }
            }
            5 => {
                let (id, (least, most)) = self.parameter();
                let given = self.small(least, most);
                let said = host.schedule(&[step(id, at, given)]);
                // Before the instance is ready as well.
                if said != Err(error::INVALID_PARAMETER) {
                    assert_eq!(said.is_ok(), given.is_finite());
                }
                return;
            }
            6 | 7 => {
                let (id, (least, most)) = self.parameter();
                let from = i32::from(self.name());
                let over = u32::from(self.byte()) << (kind >> 6);
                let ends = [self.small(least, most), self.small(least, most)];
                match host.schedule(&[line(id, from, over, ends)]) {
                    Err(error::INVALID_PARAMETER) => return,
                    said => said,
                }
            }
            8 => {
                let (group, pitch, velocity) = (self.byte(), self.small(0.0, 127.0), self.small(0.0, 127.0));
                match host.start(u32::from(group), pitch, velocity, at) {
                    Ok(id) => {
                        assert!(id > 0 && id < u32::MAX);
                        Ok(())
                    }
                    Err(error::PARAMETER) if !(pitch.is_finite() && velocity.is_finite()) => return,
                    Err(error) => Err(error),
                }
            }
            _ => host.stop(u32::from(self.byte()), u32::from(self.byte()), at),
        };
        assert_eq!(said, if ready { Ok(()) } else { Err(error::UNINITIALIZED) });
    }
}

/// The values that the host sees.
fn seen(host: &Host) -> Vec<(u32, u32)> {
    let ids = host.parameters().into_iter();
    ids.map(|id| (id, host.value(id).expect("a value").to_bits())).collect()
}

/// Saves the whole of the instance and gives it back to it, which changes nothing that the host sees.
fn saved_and_loaded(host: &Host) -> Vec<u8> {
    let whole = host.save_whole().expect("a dictionary");
    let before = seen(host);
    assert_eq!(host.load_whole(&whole), Ok(()));
    assert_eq!(seen(host), before);
    host.save()
}

/// Looks at the parameter at a place that a number gives: its value lies within its range.
fn look(host: &Host, drawn: u16) {
    let ids = host.parameters();
    let id = ids[usize::from(drawn) % ids.len()];
    let (info, name) = host.parameter(id).expect("a parameter");
    let value = host.value(id).expect("a value");
    assert!((info.min_value..=info.max_value).contains(&value), "{name}: {value}");
}

/// Sets a parameter at a frame, which then has what it takes the value for, whether a render has taken it
/// or not.
fn moves(host: &Host, bytes: &mut Bytes<'_>, at: u32) {
    let (id, (least, most)) = bytes.parameter();
    let given = bytes.small(least, most);
    let before = host.value(id);
    match host.move_at(id, given, at) {
        Ok(()) => {
            let parameter = named(id).expect("a parameter");
            let [shown, given] = [host.value(id).expect("a value"), given].map(f64::from);
            if parameter == Parameter::A4 && given <= 0.0 {
                assert_eq!(host.value(id), before);
            } else if parameter.is_number() {
                assert_eq!(shown, parameter.shown(given), "{parameter:?}");
            } else {
                // A whole one, that lies next to it or is the end that does.
                let near = (shown - parameter.shown(given)).abs() < 1.0;
                assert!(shown.fract() == 0.0 && near, "{parameter:?}: {shown}, {given}");
            }
        }
        Err(error::PARAMETER) => assert!(!given.is_finite()),
        Err(error) => assert_eq!((error, before), (error::INVALID_PARAMETER, Err(error))),
    }
}

/// Asks for a property of any number, and sets it to four bytes of the input's.
fn sets(host: &Host, bytes: &mut Bytes<'_>, active: bool) {
    let [id, at, element] = bytes.array().map(u32::from);
    let at = at % 6;
    let info = host.info(id, at, element);
    // Two alone are there at scopes that have nothing of them.
    if info.is_ok() && id != property::PARAMETER_LIST && id != property::ELEMENT_COUNT {
        assert!(matches!(at, scope::GLOBAL | scope::OUTPUT));
    }
    let given = u32::from_le_bytes(bytes.array());
    let set = host.set(id, at, element, &given);
    assert!(set.is_err() || info == Ok((4, true)));
    if !active {
        assert_eq!(host.prepare(48_000.0, 4096), Ok(()));
    }
}

/// Puts a number into the state, a setting's that a host moves or a parameter's of a part, which may lie
/// beyond its scale.
fn puts(host: &Host, bytes: &mut Bytes<'_>) {
    let (mut state, _) = state::read(&host.save(), 64).expect("a state");
    let place = usize::from(u16::from_le_bytes(bytes.array()));
    let parameter = Parameter::at(place, 2);
    let (least, most) = parameter.map_or((0.0, 1.0), Parameter::range);
    let number = bytes.number(least, most);
    match parameter {
        Some(Parameter::Part(part, parameter)) => {
            if let Some(part) = state.parts_mut().get_mut(usize::from(part)) {
                part.set_value(parameter, number);
            }
        }
        Some(parameter @ (Parameter::Gain | Parameter::A4)) => {
            state.set_setting(parameter.id().number(), Value::Number(number));
        }
        _ => {}
    }
    host.take(&state::write(&state));
}

/// Drives an instance of the plugin by the calls that an input's bytes say, 0 after the last: four for
/// the settings, and then a byte for each call with what it needs after it. Every render's samples are
/// numbers, what the plugin gives beside them is what a host can take, and it never calls the allocator
/// where a host may call it on the thread that renders; a value that the host sets is the one that it
/// reads, whether a render has taken it or not; and an instance that is saved is one that loads as
/// itself, with every value as it was. A state of the input's own may ask for more than there is, and is
/// then not prepared.
pub fn drive(input: &[u8]) {
    let mut bytes = Bytes(input);
    let host = Host::new();
    let state = bytes.state();
    host.take(&state::write(&state));
    host.wide.set(input.len().is_multiple_of(2));
    assert_eq!(host.activate(48_000.0), Ok(()));
    assert_eq!(host.channels.get(), usize::from(channels(&state)));
    let (mut spent, mut foreign, mut active) = (0, false, true);
    while !bytes.0.is_empty() && spent < MOST {
        let call = bytes.byte();
        spent += price(call);
        match call {
            0..=0xbf if active && !foreign => {
                let frames = bytes.byte();
                for _ in 0..call & 7 {
                    bytes.say(&host, frames, true);
                }
                if call & 0x18 == 0x18 {
                    assert_eq!(host.reset(), Ok(()));
                }
                host.room.set(call < 0x80);
                assert_sound(&host.block(u32::from(frames)), "a render");
                if frames & 1 == 0 {
                    host.attend();
                }
                spent += u32::from(frames);
            }
            0xc0..=0xcf => moves(&host, &mut bytes, u32::from(call & 1)),
            0xd0 => {
                assert_eq!(host.notify(bytes.byte() & 1 == 0), Ok(()));
                bytes.say(&host, 9, active);
            }
            0xd1 => {
                saved_and_loaded(&host);
            }
            0xd2 => assert_eq!(host.reset(), Ok(())),
            0xd3 => {
                if active {
                    host.uninitialize();
                    active = false;
                }
                if foreign {
                    break;
                }
                let how = bytes.byte();
                let rate = [44_100.0, 48_000.0, 96_000.0, 8000.0][usize::from(how % 4)];
                host.wide.set(how & 4 == 0);
                assert_eq!(host.activate(rate), Ok(()));
                active = true;
                let (state, _) = state::read(&host.save(), 64).expect("a state");
                assert_eq!(host.channels.get(), usize::from(channels(&state)));
            }
            0xd4 => look(&host, u16::from_le_bytes(bytes.array())),
            0xd5 => {
                let given = bytes.counted().to_vec();
                foreign |= host.load(&given, "Any").is_ok();
            }
            0xd6..=0xdf => sets(&host, &mut bytes, active),
            0xe0..=0xef => puts(&host, &mut bytes),
            _ => {}
        }
    }
    if active {
        host.uninitialize();
    }
    let saved = saved_and_loaded(&host);
    assert_eq!(host.save(), saved);
}
