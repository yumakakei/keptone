// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parameter changes and dump requests against \[DEXED-SYSEX\],
//! \[DX7-MANUAL\], \[DX7II-MANUAL\], \[TX7-MANUAL\] and \[AJXS-ROM\], whose
//! bytes this file states again by itself: a parameter change is F0 43 1n, a
//! group byte 0gggggpp, the parameter's number's low seven bits and one byte of
//! data, F7; the voice group is 0, with the TX7's operator select at 156 and the
//! DX5's switches of its modes at 157 to 159; the performance parameter change,
//! which the DX1, the DX5 and the TX7 receive, is group 1; the
//! function group 2, which also carries the DX7's panel buttons 0 to 41; the
//! TX function parameter change group 4 with the group byte's low bits 1; and
//! the DX7II's switch remote is the group byte 0x1B. A dump request is F0 43
//! 2n, a format and F7, or 0x7E and ten letters of names for a universal bulk
//! dump. Every parameter at every step, every button and switch, and every
//! request on every channel come back byte for byte; what is out of range is
//! reported and taken as `syx.out_of_range` says; and what is of no kind the
//! reader takes is refused.

mod common;

use common::{FUNCTION_LARGEST, clamping, keeping};
use keptone_model::function::FunctionParameter;
use keptone_model::performance::DxPerformanceParameter;
use keptone_model::supplement::SupplementParameter;
use keptone_model::syx::{
    self, Button, Byte, Change, Channel, Error, Finding, FunctionStep, ModeSwitch, OperatorSelect, Options, OutOfRange,
    ParameterChange, PerformanceStep, RemoteSwitch, Request, Requested, SupplementStep, Sysex, TxFunctionParameter,
    TxStep, UniversalName, VoiceStep,
};
use keptone_model::voice::{Parameter, Rounding, Value};

/// The options that refuse whatever a valid message does not hold.
const STRICT: Options = Options {
    accept_bad_checksum: false,
    out_of_range: OutOfRange::Reject,
};

/// The options that take a step beyond its range as the range's end.
const CLAMP: Options = Options {
    accept_bad_checksum: true,
    out_of_range: OutOfRange::Clamp,
};

/// A channel.
fn channel(number: u8) -> Channel {
    Channel::new(number).expect("a channel")
}

/// The parameter change that a message decodes to, refusing what is not
/// valid.
fn change_in(message: &[u8]) -> ParameterChange {
    match syx::decode(message, STRICT) {
        Ok(Sysex::Change(change)) => change,
        other => panic!("not a parameter change: {other:?}"),
    }
}

#[test]
fn voice_parameters_at_every_step() {
    for parameter in Parameter::all() {
        let number = parameter.number();
        let largest = common::largest_in_change(usize::from(number));
        for step in 0..=largest {
            let on = channel(number % 16);
            let change = Change::Voice(VoiceStep::new(parameter, step).expect("a step within its range"));
            let message = syx::write_change(on, change);
            assert_eq!(
                message,
                [0xf0, 0x43, 0x10 | on.get(), number >> 7, number & 0x7f, step, 0xf7]
            );
            let decoded = change_in(&message);
            assert_eq!((decoded.channel, decoded.change, decoded.finding), (on, change, None));
        }
        assert!(VoiceStep::new(parameter, largest + 1).is_none());
    }
    assert_eq!(Parameter::all().count(), 156);
}

#[test]
fn function_parameters_at_every_step() {
    assert_eq!(
        FunctionParameter::all()
            .map(FunctionParameter::largest)
            .collect::<Vec<_>>(),
        FUNCTION_LARGEST
    );
    for parameter in FunctionParameter::all() {
        for step in 0..=parameter.largest() {
            let change = Change::Function(FunctionStep::new(parameter, step).expect("a step within its range"));
            let message = syx::write_change(channel(15), change);
            assert_eq!(message, [0xf0, 0x43, 0x1f, 0x08, parameter.number(), step, 0xf7]);
            assert_eq!(change_in(&message).change, change);
        }
    }
}

#[test]
fn buttons_and_switches() {
    let names: Vec<String> = (0..42)
        .map(|number| Button::new(number).expect("a button").to_string())
        .collect();
    assert_eq!(names[0], "1");
    assert_eq!(names[31], "32");
    assert_eq!(
        names[32..],
        [
            "STORE",
            "MEMORY PROTECT INTERNAL",
            "MEMORY PROTECT CARTRIDGE",
            "OPERATOR SELECT",
            "EDIT/COMPARE",
            "MEMORY SELECT INTERNAL",
            "MEMORY SELECT CARTRIDGE",
            "FUNCTION",
            "NO",
            "YES"
        ]
    );
    assert!(Button::new(42).is_none());
    assert_eq!(Button::numbered(1), Button::new(0));
    assert_eq!(Button::numbered(32), Button::new(31));
    assert!(Button::numbered(0).is_none() && Button::numbered(33).is_none());
    assert_eq!((Button::STORE.number(), Button::YES.number()), (32, 41));
    for pressed in [false, true] {
        let data = if pressed { 0x7f } else { 0 };
        for number in 0..42 {
            let change = Change::Panel(Button::new(number).expect("a button"), pressed);
            let message = syx::write_change(channel(0), change);
            assert_eq!(message, [0xf0, 0x43, 0x10, 0x08, number, data, 0xf7]);
            assert_eq!(change_in(&message).change, change);
        }
        for number in 0..46 {
            let change = Change::Remote(RemoteSwitch::new(number).expect("a switch"), pressed);
            let message = syx::write_change(channel(3), change);
            assert_eq!(message, [0xf0, 0x43, 0x13, 0x1b, number, data, 0xf7]);
            assert_eq!(change_in(&message).change, change);
        }
    }
    assert!(RemoteSwitch::new(46).is_none());
}

#[test]
fn requests() {
    // The DX7II's performance edit buffer \[DX7II-MANUAL\] p. Add-4.
    let universal = Requested::Universal {
        classification: UniversalName::new(*b"LM  ").expect("a name"),
        format: UniversalName::new(*b"8973PE").expect("a name"),
    };
    let expected: [(Requested, &[u8]); 8] = [
        (Requested::Voice, &[0x00]),
        (Requested::Performance, &[0x01]),
        (Requested::Performances, &[0x02]),
        (Requested::Supplement, &[0x05]),
        (Requested::Supplements, &[0x06]),
        (Requested::Bank, &[0x09]),
        (Requested::Condition, &[0x7d]),
        (universal, b"\x7eLM  8973PE"),
    ];
    for number in 0..16 {
        for (requested, body) in expected {
            let message = syx::write_request(channel(number), requested);
            assert_eq!(message, [&[0xf0, 0x43, 0x20 | number][..], body, &[0xf7]].concat());
            let request = Request {
                channel: channel(number),
                requested,
            };
            assert_eq!(syx::decode(&message, STRICT), Ok(Sysex::Request(request)));
        }
    }
    assert!(UniversalName::new([0x41, 0x80, 0x41, 0x41]).is_none());
}

#[test]
fn steps_and_data_out_of_range() {
    let source_select = DxPerformanceParameter::new(1).expect("a parameter");
    let key_assign = DxPerformanceParameter::new(30).expect("a parameter");
    let receive = TxFunctionParameter::new(0).expect("a parameter");
    let protect = TxFunctionParameter::new(7).expect("a parameter");
    // OP6's R1 at 100; the pitch bend's range at 13; a button's data 0x40; the
    // key assign mode at 3 and the source select at 17; the data entry receive
    // switch at 2; the memory protect's data 0x40; the operator select at 6.
    let cases: [(&[u8], Change, Finding); 8] = [
        (
            &[0xf0, 0x43, 0x10, 0x00, 0x00, 100, 0xf7],
            Change::Voice(VoiceStep::new(Parameter::new(0).expect("a parameter"), 99).expect("a step")),
            Finding::OutOfRange {
                voice: 0,
                parameter: Parameter::new(0).expect("a parameter"),
                step: 100,
            },
        ),
        (
            &[0xf0, 0x43, 0x10, 0x08, 65, 13, 0xf7],
            Change::Function(FunctionStep::new(FunctionParameter::new(65).expect("a parameter"), 12).expect("a step")),
            Finding::FunctionOutOfRange {
                parameter: FunctionParameter::new(65).expect("a parameter"),
                step: 13,
            },
        ),
        (
            &[0xf0, 0x43, 0x10, 0x08, 0x20, 0x40, 0xf7],
            Change::Panel(Button::STORE, true),
            Finding::SwitchData { data: 0x40 },
        ),
        (
            &[0xf0, 0x43, 0x10, 0x04, 30, 3, 0xf7],
            Change::Performance(PerformanceStep::new(key_assign, 2).expect("a step")),
            Finding::DxPerformanceOutOfRange {
                parameter: key_assign,
                step: 3,
            },
        ),
        (
            &[0xf0, 0x43, 0x10, 0x04, 0x01, 17, 0xf7],
            Change::Performance(PerformanceStep::new(source_select, 16).expect("a step")),
            Finding::DxPerformanceOutOfRange {
                parameter: source_select,
                step: 17,
            },
        ),
        (
            &[0xf0, 0x43, 0x10, 0x11, 0x00, 0x02, 0xf7],
            Change::Tx(TxStep::new(receive, 1).expect("a step")),
            Finding::TxFunctionOutOfRange {
                parameter: receive,
                step: 2,
            },
        ),
        (
            &[0xf0, 0x43, 0x10, 0x11, 0x07, 0x40, 0xf7],
            Change::Tx(TxStep::new(protect, 0x7f).expect("a step")),
            Finding::SwitchData { data: 0x40 },
        ),
        (
            &[0xf0, 0x43, 0x10, 0x01, 0x1c, 0x06, 0xf7],
            Change::OperatorSelect(OperatorSelect::new(5).expect("a selection")),
            Finding::OperatorSelectOutOfRange { step: 6 },
        ),
    ];
    for (message, change, finding) in cases {
        let decoded = syx::decode(message, CLAMP);
        let expected = ParameterChange {
            channel: Channel::default(),
            change,
            finding: Some(finding),
        };
        assert_eq!(decoded, Ok(Sysex::Change(expected)));
        assert_eq!(syx::decode(message, STRICT), Err(Error::Refused(finding)));
    }
}

/// The step that a change of a parameter carries, if it carries one.
fn step_of(change: Change) -> Option<u16> {
    match change {
        Change::Voice(step) => Some(u16::from(step.step())),
        Change::Function(step) => Some(u16::from(step.step())),
        Change::Performance(step) => Some(u16::from(step.step())),
        Change::Supplement(step) => Some(u16::from(step.step())),
        Change::Dx7iiPerformance(step) => Some(u16::from(step.step())),
        Change::Tx802Performance(step) => Some(u16::from(step.step())),
        Change::MicroTuning(step) => Some(step.step()),
        Change::FractionalScaling(step) => Some(step.step()),
        _ => None,
    }
}

#[test]
fn numbers_beyond_their_scales_are_carried_as_they_came() {
    let keep = Options {
        out_of_range: OutOfRange::Keep,
        ..CLAMP
    };
    let read = |message: &[u8], options| match syx::decode(message, options) {
        Ok(Sysex::Change(change)) => change,
        other => panic!("not a parameter change: {other:?}"),
    };
    // OP6's R1 at 100; the pitch bend's range at 13 of the function data, of
    // the TX7's performance and of the supplement; the total volume at 120 of
    // the DX7II's performance and TG1's of the TX802's; a key of the micro
    // tuning at 12000; and a level of the fractional scaling at 300. Each is
    // reported as clamp reports it, carried as it came, and written back as it
    // was read.
    let numbers: [(&[u8], u16); 8] = [
        (&[0xf0, 0x43, 0x10, 0x00, 0x00, 100, 0xf7], 100),
        (&[0xf0, 0x43, 0x10, 0x08, 65, 13, 0xf7], 13),
        (&[0xf0, 0x43, 0x10, 0x04, 0x03, 13, 0xf7], 13),
        (&[0xf0, 0x43, 0x10, 0x18, 16, 13, 0xf7], 13),
        (&[0xf0, 0x43, 0x10, 0x19, 16, 120, 0xf7], 120),
        (&[0xf0, 0x43, 0x10, 0x1a, 32, 120, 0xf7], 120),
        (&[0xf0, 0x43, 0x10, 0x18, 0x7e, 60, 93, 96, 0xf7], 12000),
        (&[0xf0, 0x43, 0x10, 0x18, 0x7f, 2, 1, 2, 44, 0xf7], 300),
    ];
    for (message, step) in numbers {
        let (kept, clamped) = (read(message, keep), read(message, CLAMP));
        assert!(
            kept.finding.is_some() && kept.finding == clamped.finding,
            "{message:x?}"
        );
        assert_eq!(step_of(kept.change), Some(step));
        assert_ne!(step_of(clamped.change), Some(step));
        assert_eq!(syx::write_change(kept.channel, kept.change), message);
    }
    // The algorithm at 40, an enumeration, TG1's micro tuning table's index at
    // 255, and the scaling's offset at 300, the two's complement of no byte,
    // are carried as clamp carries them.
    let others: [&[u8]; 3] = [
        &[0xf0, 0x43, 0x10, 0x01, 0x06, 40, 0xf7],
        &[0xf0, 0x43, 0x10, 0x1a, 88, 1, 127, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 0x7f, 2, 0, 2, 44, 0xf7],
    ];
    for message in others {
        let kept = read(message, keep);
        assert!(kept.finding.is_some(), "{message:x?}");
        assert_eq!(kept, read(message, CLAMP));
    }
}

#[test]
fn what_is_of_no_kind_read_is_refused() {
    let unsupported: [&[u8]; 29] = [
        // Voice parameter 160, and the voice group's numbers from 256 on.
        &[0xf0, 0x43, 0x10, 0x01, 0x20, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x02, 0x00, 0x00, 0xf7],
        // The performance parameter change's numbers that name nothing, 0 and 65,
        // and with the group byte's low bits set.
        &[0xf0, 0x43, 0x10, 0x04, 0, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x04, 65, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x05, 2, 0x00, 0xf7],
        // The function group's numbers 42 to 63 and from 78, and with its low
        // bits set.
        &[0xf0, 0x43, 0x10, 0x08, 42, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x08, 63, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x08, 78, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x09, 64, 0x00, 0xf7],
        // The TX function parameter change's numbers 8 and 12, and the group
        // byte's low bits 0.
        &[0xf0, 0x43, 0x10, 0x11, 8, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x11, 12, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x10, 0, 0x00, 0xf7],
        // Group 3; the DX7II's supplement's reserved numbers 39 and 63 and 74,
        // and its fractional scaling's change of an operator 6 and of a group
        // 41, which name nothing; the numbers of its performance and system
        // set-up's group that name nothing, 51, 63 and 84; the switches 47, 63
        // and 97, beyond the DX7II's and around the TX802's; the TX802's
        // performance's number 116.
        &[0xf0, 0x43, 0x10, 0x0c, 0x00, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 39, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 63, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 74, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 127, 6, 0, 0x00, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 127, 0, 41, 0x00, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x19, 51, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x19, 63, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x19, 84, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x1b, 47, 0x7f, 0xf7],
        &[0xf0, 0x43, 0x10, 0x1b, 63, 0x7f, 0xf7],
        &[0xf0, 0x43, 0x10, 0x1b, 97, 0x7f, 0xf7],
        &[0xf0, 0x43, 0x10, 0x1a, 116, 0x00, 0xf7],
        // Requests of formats 3, 0x7C and 0x7F, and a sub-status of no kind.
        &[0xf0, 0x43, 0x20, 0x03, 0xf7],
        &[0xf0, 0x43, 0x20, 0x7c, 0xf7],
        &[0xf0, 0x43, 0x20, 0x7f, 0xf7],
        &[0xf0, 0x43, 0x30, 0x00, 0xf7],
    ];
    for message in unsupported {
        assert_eq!(syx::decode(message, CLAMP), Err(Error::Unsupported), "{message:02x?}");
    }
    let lengths: [&[u8]; 13] = [
        // A change without its data, with two bytes of it, and with no number;
        // the DX7II's changes of a micro tuning's key and of a fractional
        // scaling with a byte of data too few and a byte too many; a request
        // without its format, with a byte too many, of format 1 and 125 among
        // them, and a universal one with nine letters and with eleven.
        &[0xf0, 0x43, 0x10, 0x00, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x00, 0x00, 0x00, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 126, 0x3c, 0x2a, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 126, 0x3c, 0x2a, 0x00, 0x00, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 127, 0x00, 0x00, 0x01, 0xf7],
        &[0xf0, 0x43, 0x10, 0x18, 127, 0x00, 0x00, 0x01, 0x00, 0x00, 0xf7],
        &[0xf0, 0x43, 0x20, 0xf7],
        &[0xf0, 0x43, 0x20, 0x09, 0x00, 0xf7],
        &[0xf0, 0x43, 0x20, 0x01, 0x00, 0xf7],
        &[0xf0, 0x43, 0x20, 0x7d, 0x00, 0xf7],
        b"\xf0\x43\x20\x7eLM  8973P\xf7",
        b"\xf0\x43\x20\x7eLM  8973PE!\xf7",
    ];
    for message in lengths {
        assert_eq!(syx::decode(message, CLAMP), Err(Error::Length), "{message:02x?}");
    }
}

#[test]
fn performance_changes_at_every_step() {
    // The parameters of the performance parameter change and their ranges,
    // \[DX1-SERVICE\] p. 10 and \[DX5-FORMAT\]: a side's 1 to 29, as `common` has
    // them of the dump; the key assign mode 0–2, the voice memory select 0–1, the
    // dual mode's detune 0–15 and the split point 0–99 at 30 to 33; the name's
    // thirty letters at 34 to 63; and the master tuning 0–127 at 64.
    let ranges: Vec<(u8, u8)> = (1..30)
        .chain(60..94)
        .map(common::performance_largest)
        .chain([127])
        .zip(1..)
        .map(|(largest, number)| (number, largest))
        .collect();
    let found: Vec<(u8, u8)> = DxPerformanceParameter::all()
        .map(|parameter| (parameter.number(), parameter.largest()))
        .collect();
    assert_eq!((found.len(), &found), (64, &ranges));
    for (number, largest) in ranges {
        let parameter = DxPerformanceParameter::new(number).expect("a parameter");
        for step in 0..=largest {
            let change = Change::Performance(PerformanceStep::new(parameter, step).expect("a step within its range"));
            let message = syx::write_change(channel(9), change);
            assert_eq!(message, [0xf0, 0x43, 0x19, 0x04, number, step, 0xf7]);
            assert_eq!(change_in(&message).change, change);
        }
        assert!(PerformanceStep::new(parameter, largest + 1).is_none());
    }
}

#[test]
fn the_switches_of_the_dx5_s_modes() {
    // \[DX5-FORMAT\]: 157 EDIT, 158 FUNCTION and 159 STORE, whose data, 0 or
    // anything else, come back as they came.
    for (number, switch) in (157..160).zip(ModeSwitch::ALL) {
        assert_eq!((ModeSwitch::new(number), switch.number()), (Some(switch), number));
        for data in 0..0x80 {
            let change = Change::Mode(switch, Byte::new(data).expect("a byte"));
            let message = syx::write_change(channel(2), change);
            assert_eq!(message, [0xf0, 0x43, 0x12, 0x01, number - 128, data, 0xf7]);
            assert_eq!(change_in(&message).change, change);
        }
    }
    assert!(ModeSwitch::new(156).is_none() && ModeSwitch::new(160).is_none());
}

#[test]
fn tx_function_changes() {
    // The TX7's own settings, \[TX7-MANUAL\] p. 41: switches of 0 and 1 at 0
    // to 4, notes 0–127 at 5 and 6, and switches of 0 and 127 at 7 and 11.
    let numbers: Vec<u8> = TxFunctionParameter::all().map(TxFunctionParameter::number).collect();
    assert_eq!(numbers, [0, 1, 2, 3, 4, 5, 6, 7, 11]);
    for number in numbers {
        let parameter = TxFunctionParameter::new(number).expect("a parameter");
        let steps: Vec<u8> = match number {
            0..=4 => vec![0, 1],
            5 | 6 => (0..=127).collect(),
            _ => vec![0, 127],
        };
        for step in steps {
            let change = Change::Tx(TxStep::new(parameter, step).expect("a step within its range"));
            let message = syx::write_change(channel(0), change);
            assert_eq!(message, [0xf0, 0x43, 0x10, 0x11, number, step, 0xf7]);
            assert_eq!(change_in(&message).change, change);
        }
    }
    let protect = TxFunctionParameter::new(7).expect("a parameter");
    assert!(protect.is_switch() && TxStep::new(protect, 1).is_none() && TxStep::new(protect, 126).is_none());
    let names: Vec<String> = TxFunctionParameter::all()
        .map(|parameter| parameter.to_string())
        .collect();
    assert_eq!(names[2], "data entry volume switch");
    assert_eq!(names[8], "load function select");
}

#[test]
fn supplement_changes_at_every_step() {
    // The DX7II's supplement, group 6 with the group byte's low bits 0, its
    // parameters 0 to 38 and 64 to 73 at their numbers \[DX7II-MANUAL\] p.
    // Add-9, ranged as `common` states them.
    let numbers: Vec<u8> = SupplementParameter::all().map(SupplementParameter::number).collect();
    assert_eq!(numbers, (0..=38).chain(64..=73).collect::<Vec<u8>>());
    for (index, parameter) in SupplementParameter::all().enumerate() {
        let largest = common::supplement_largest(index);
        for step in 0..=largest {
            let change = Change::Supplement(SupplementStep::new(parameter, step).expect("a step within its range"));
            let message = syx::write_change(channel(14), change);
            assert_eq!(message, [0xf0, 0x43, 0x1e, 0x18, parameter.number(), step, 0xf7]);
            assert_eq!(change_in(&message).change, change);
        }
        assert!(SupplementStep::new(parameter, largest + 1).is_none());
    }
    // The pitch bend's range at 13: reported, and taken as 12 or refused.
    let range = SupplementParameter::new(16).expect("a parameter");
    let message = [0xf0, 0x43, 0x10, 0x18, 16, 13, 0xf7];
    let finding = Finding::SupplementOutOfRange {
        supplement: 0,
        parameter: range,
        step: 13,
    };
    let expected = ParameterChange {
        channel: Channel::default(),
        change: Change::Supplement(SupplementStep::new(range, 12).expect("a step")),
        finding: Some(finding),
    };
    assert_eq!(syx::decode(&message, CLAMP), Ok(Sysex::Change(expected)));
    assert_eq!(syx::decode(&message, STRICT), Err(Error::Refused(finding)));
}

#[test]
fn operator_select() {
    // Voice parameter 156, 0 to 5, whose operators the TX7 numbers from OP6
    // \[TX7-MANUAL\] p. 39 and the DX7II from OP1 \[DX7II-MANUAL\] p. Add-8:
    // kept as its step.
    for step in 0..6 {
        let select = OperatorSelect::new(step).expect("a selection");
        assert_eq!(select.step(), step);
        let message = syx::write_change(channel(2), Change::OperatorSelect(select));
        assert_eq!(message, [0xf0, 0x43, 0x12, 0x01, 0x1c, step, 0xf7]);
        assert_eq!(change_in(&message).change, Change::OperatorSelect(select));
    }
    assert!(OperatorSelect::new(6).is_none());
}

#[test]
fn the_step_of_a_voice_parameter() {
    let mut random = common::SplitMix64(21);
    let Ok(Sysex::Dump(dump)) = syx::decode(&common::random_voice(&mut random, 0), STRICT) else {
        panic!("a dump");
    };
    let syx::Content::Voice(mut voice) = dump.content else {
        panic!("a voice");
    };
    // OP1's output level, 105 + 16, between two steps, and OP3 switched off.
    voice.operators[0].output_level = Value::new(41.5).expect("a level");
    voice.operators[2].on = false;
    let level = Parameter::new(121).expect("a parameter");
    assert_eq!(VoiceStep::of(&voice, level, keeping(Rounding::Nearest)).step(), 42);
    assert_eq!(VoiceStep::of(&voice, level, keeping(Rounding::Floor)).step(), 41);
    assert_eq!(
        VoiceStep::of(&voice, level, keeping(Rounding::Floor)).parameter(),
        level
    );
    // The switches, D5 for OP1 to D0 for OP6 \[DX7-MANUAL\] p. 31.
    let switches = Parameter::new(155).expect("a parameter");
    assert_eq!(
        VoiceStep::of(&voice, switches, keeping(Rounding::Nearest)).step(),
        0b11_0111
    );
    // The level far above its scale, carried as far as the byte holds it where
    // the writers keep it and as the scale's end where they clamp it, and far
    // below it as 0.
    voice.operators[0].output_level = Value::new(1e300).expect("a level");
    assert_eq!(VoiceStep::of(&voice, level, keeping(Rounding::Nearest)).step(), 127);
    assert_eq!(VoiceStep::of(&voice, level, clamping(Rounding::Nearest)).step(), 99);
    voice.operators[0].output_level = Value::new(110.0).expect("a level");
    assert_eq!(VoiceStep::of(&voice, level, keeping(Rounding::Nearest)).step(), 110);
    voice.operators[0].output_level = Value::new(-f64::MAX).expect("a level");
    assert_eq!(VoiceStep::of(&voice, level, keeping(Rounding::Nearest)).step(), 0);
}
