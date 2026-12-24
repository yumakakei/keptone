// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The performances of the DX1, the DX5 and the TX7, and the TX7's condition
//! acknowledge, against \[DX1-SERVICE\], \[DX5-FORMAT\] and \[TX7-MANUAL\], whose
//! layouts `common` states again by itself: the dump of one performance, 94
//! bytes, a parameter each, under format number 1 and under 2, which
//! \[DX7-MANUAL\] prints; the dump of 64, packed into 64 bytes each; and the
//! condition acknowledge's 16 bytes. Each byte lands in its field, random valid
//! dumps come back byte for byte, a performance is the same in both dumps, what
//! one of them has no place for is as the initial performance has it, what is out
//! of range is reported and taken as `syx.out_of_range` says, what a dump cannot
//! hold is reported, and a side's sensitivities become the DX7's ranges as
//! `syx.performance_sensitivity` says (docs/MATH.md §7.4).

mod common;

use common::{
    Packed, SINGLE_KEYS, SplitMix64, clamping, dump, keeping, pack_performance, random_performance_steps,
    random_performances,
};
use keptone_model::dx7ii::Index;
use keptone_model::function::{Assign, Polyphony, PortamentoMode};
use keptone_model::performance::{
    DxPerformanceParameter, Effect, KeyAssign, PackedKeys, Performance, PerformanceParameter, SensitivityScale, Side,
    SingleKeys, VoiceSelect,
};
use keptone_model::syx::{
    self, Byte, Channel, Condition, ConditionFlags, Content, Error, Finding, Options, OutOfRange, PerformanceLoss,
    Sysex, UniversalName,
};
use keptone_model::voice::{Rounding, Value};

/// The options that refuse whatever a valid dump does not hold.
const STRICT: Options = Options {
    accept_bad_checksum: false,
    out_of_range: OutOfRange::Reject,
};

/// The options that take a step beyond its range as the range's end.
const CLAMP: Options = Options {
    accept_bad_checksum: true,
    out_of_range: OutOfRange::Clamp,
};

/// The options that keep a number's step beyond its scale.
const KEEP: Options = Options {
    accept_bad_checksum: true,
    out_of_range: OutOfRange::Keep,
};

/// The value of a step within its range.
fn value<const MAX: u8>(step: u8) -> Value<MAX> {
    Value::from_step(step).expect("a step within its range")
}

/// The parameter of a number.
fn parameter(number: u8) -> PerformanceParameter {
    PerformanceParameter::new(number).expect("a parameter")
}

/// A channel.
fn channel(number: u8) -> Channel {
    Channel::new(number).expect("a channel")
}

/// A controller of a side.
fn effect(sensitivity: u8, pitch: bool, amplitude: bool, eg_bias: bool) -> Effect {
    Effect {
        sensitivity: value(sensitivity),
        assign: Assign {
            pitch,
            amplitude,
            eg_bias,
        },
    }
}

/// The content of the dump a message is, and what it found.
fn content_of(message: &[u8], options: Options) -> (Content, Vec<Finding>) {
    match syx::decode(message, options) {
        Ok(Sysex::Dump(dump)) => (dump.content, dump.findings),
        other => panic!("not a dump: {other:?}"),
    }
}

/// The performance of the dump of one.
fn performance_of(message: &[u8], options: Options) -> (Performance, Vec<Finding>) {
    match content_of(message, options) {
        (Content::Performance(performance), findings) => (*performance, findings),
        other => panic!("not one performance: {other:?}"),
    }
}

/// The performances of the dump of 64.
fn performances_of(message: &[u8], options: Options) -> (Box<[Performance; 64]>, Vec<Finding>) {
    match content_of(message, options) {
        (Content::Performances(performances), findings) => (performances, findings),
        other => panic!("not 64 performances: {other:?}"),
    }
}

/// An index.
fn index<const MAX: u8>(number: u8) -> Index<MAX> {
    Index::new(number).expect("an index within its range")
}

/// The steps of a performance's 64 first bytes unlike each other where their
/// ranges allow, so that a byte that set another's field would show: side A's,
/// side B's, and the performance's own.
const A: [u8; 30] = [
    70, 16, 1, 12, 7, 99, 1, 0, 0, 15, 1, 3, 2, 9, 4, 5, 7, 14, 1, 2, 3, 4, 5, 6, 97, 98, 6, 1, 0, 41,
];
const B: [u8; 30] = [
    33, 9, 0, 2, 12, 50, 0, 1, 1, 1, 6, 14, 5, 0, 3, 15, 0, 7, 8, 9, 10, 11, 12, 13, 60, 61, 1, 0, 1, 26,
];
const COMMON: [u8; 4] = [2, 1, 11, 71];

/// The sides of those steps, as the tables of \[DX1-SERVICE\] p. 10 and
/// \[DX5-FORMAT\] name their fields; an assignment's bits 0, 1 and 2 are the
/// pitch, the amplitude and the EG bias \[TX7-MANUAL\] p. 40.
fn sides_of_the_steps() -> [Side; 2] {
    let a = Side {
        voice: index(70),
        source_select: index(16),
        polyphony: Polyphony::Mono,
        pitch_bend_range: value(12),
        pitch_bend_step: value(7),
        portamento_time: value(99),
        glissando: true,
        portamento_mode: PortamentoMode::Retain,
        portamento_pedal: false,
        modulation_wheel: effect(15, true, false, false),
        foot_controller: effect(3, false, true, false),
        aftertouch: effect(9, false, false, true),
        breath_controller: effect(5, true, true, true),
        single_keys: SingleKeys {
            sensitivity: value(14),
            operators: [1, 2, 3, 4, 5, 6].map(value),
            decay_rate: value(97),
            release_rate: value(98),
        },
        attenuation: value(6),
        program_output: true,
        sustain_pedal: false,
        key_shift: value(41),
    };
    let b = Side {
        voice: index(33),
        source_select: index(9),
        polyphony: Polyphony::Poly,
        pitch_bend_range: value(2),
        pitch_bend_step: value(12),
        portamento_time: value(50),
        glissando: false,
        portamento_mode: PortamentoMode::Follow,
        portamento_pedal: true,
        modulation_wheel: effect(1, false, true, true),
        foot_controller: effect(14, true, false, true),
        aftertouch: effect(0, true, true, false),
        breath_controller: effect(15, false, false, false),
        single_keys: SingleKeys {
            sensitivity: value(7),
            operators: [8, 9, 10, 11, 12, 13].map(value),
            decay_rate: value(60),
            release_rate: value(61),
        },
        attenuation: value(1),
        program_output: false,
        sustain_pedal: true,
        key_shift: value(26),
    };
    [a, b]
}

#[test]
fn each_byte_lands_in_its_field() {
    let name = *b"THIRTY LETTERS OF A NAME, ~{|}";
    let mut steps = [&A[..], &B, &COMMON, &name].concat();
    let (performance, findings) = performance_of(&dump(3, 1, &steps), STRICT);
    assert_eq!(findings, []);
    let expected = Performance {
        sides: sides_of_the_steps(),
        key_assign: KeyAssign::Split,
        voice_select: VoiceSelect::B,
        dual_detune: value(11),
        split_point: index(71),
        name: performance.name,
        packed_keys: [PackedKeys::INITIAL; 2],
    };
    assert_eq!(performance, expected);
    assert_eq!(performance.name.bytes(), name);
    for (parameter, &step) in PerformanceParameter::all().zip(&steps) {
        assert_eq!(performance.step(parameter, Rounding::Nearest), step, "{parameter}");
    }
    // The same of the dump of 64, but for what it has no place for.
    let keys = [[1, 2, 3, 4, 5, 6, 0], [7, 8, 9, 10, 11, 12, 1]];
    steps[1] = 15;
    let data = pack_performance(&steps, keys).repeat(64);
    let (performances, findings) = performances_of(&dump(3, 2, &data), STRICT);
    assert_eq!(findings, []);
    let mut expected = Performance {
        packed_keys: keys.map(|keys| PackedKeys::new(keys).expect("seven bits each")),
        ..expected
    };
    expected.sides[0].source_select = index(15);
    for (side, initial) in expected.sides.iter_mut().zip(Performance::initial().sides) {
        side.single_keys = initial.single_keys;
    }
    assert_eq!(performances[41], expected);
}

#[test]
fn the_initial_performance() {
    // \[DX1-MANUAL\] p. 44, for either side: the keyboard, poly, a bend of five
    // semitones without steps, a portamento at 0 that retains, its pedal on, the
    // modulation wheel at 15 on the pitch and the other controllers at 0 on
    // nothing, no sensitivity to single keys and rates of 99, a level of 7, no
    // program output, the sustain pedal on and no shift; no detune, the split point
    // at C3, MIDI's key 60 and a break point's 39, and a blank name.
    let side = |voice| {
        let mut steps = vec![voice, 0, 0, 5, 0, 0, 0, 0, 1, 15, 1, 0, 0, 0, 0, 0, 0];
        steps.extend(SINGLE_KEYS.map(|(_, step)| step));
        steps.extend([7, 0, 1, 24]);
        steps
    };
    let steps = [side(0), side(32), vec![0, 0, 0, 39], vec![b' '; 30]].concat();
    let initial = Performance::initial();
    for (parameter, &step) in PerformanceParameter::all().zip(&steps) {
        assert!(initial.is_step(parameter));
        assert_eq!(initial.step(parameter, Rounding::Nearest), step, "{parameter}");
    }
    assert_eq!(performance_of(&dump(0, 1, &steps), STRICT), (initial, vec![]));
}

#[test]
fn performances_come_back_byte_for_byte() {
    let mut random = SplitMix64(31);
    for round in 0..200_u8 {
        let on = round % 16;
        let message = dump(on, 1, &random_performance_steps(&mut random));
        let (performance, findings) = performance_of(&message, STRICT);
        assert_eq!(findings, []);
        let written = syx::write_performance(&performance, channel(on), keeping(Rounding::Nearest));
        assert_eq!(written, (message, PerformanceLoss::default()));
    }
    for round in 0..20_u8 {
        let on = round % 16;
        let (_, message) = random_performances(&mut random, on);
        let (performances, findings) = performances_of(&message, STRICT);
        assert_eq!(findings, []);
        let written = syx::write_performances(&performances, channel(on), keeping(Rounding::Nearest));
        assert_eq!(written, (message, PerformanceLoss::default()));
    }
}

/// A performance of the dump of 64 as the dump of one, and as it is there.
fn as_one((steps, keys): &Packed) -> Performance {
    let (one, findings) = performance_of(&dump(4, 1, steps), STRICT);
    assert_eq!(findings, []);
    Performance {
        packed_keys: keys.map(|keys| PackedKeys::new(keys).expect("seven bits each")),
        ..one
    }
}

#[test]
fn a_performance_is_the_same_in_both_dumps() {
    let mut random = SplitMix64(32);
    let (performances, message) = random_performances(&mut random, 4);
    let (read, _) = performances_of(&message, STRICT);
    for (packed, performance) in performances.iter().zip(read.iter()) {
        assert_eq!(as_one(packed), *performance);
    }
}

#[test]
fn one_performance_under_format_two() {
    let mut random = SplitMix64(33);
    let steps = random_performance_steps(&mut random);
    let (under_one, _) = performance_of(&dump(5, 1, &steps), STRICT);
    // Read under every option, and reported; written under 1.
    for options in [CLAMP, STRICT] {
        let (under_two, findings) = performance_of(&dump(5, 2, &steps), options);
        assert_eq!(under_two, under_one);
        assert_eq!(findings, [Finding::PerformanceFormat]);
    }
    let (written, _) = syx::write_performance(&under_one, channel(5), keeping(Rounding::Nearest));
    assert_eq!(written, dump(5, 1, &steps));
}

#[test]
fn steps_and_bits_out_of_range() {
    // In the dump of one: side A's pitch bend range at 13, side B's modulation
    // wheel's sensitivity at 16, and the voice memory select at 2.
    let mut steps = vec![0; 94];
    steps[3] = 13;
    steps[39] = 16;
    steps[61] = 2;
    let message = dump(0, 1, &steps);
    let (performance, findings) = performance_of(&message, CLAMP);
    let beyond = |performance, number, step| Finding::PerformanceOutOfRange {
        performance,
        parameter: parameter(number),
        step,
    };
    assert_eq!(findings, [beyond(0, 3, 13), beyond(0, 39, 16), beyond(0, 61, 2)]);
    assert_eq!(performance.sides[0].pitch_bend_range, value(12));
    assert_eq!(performance.sides[1].modulation_wheel.sensitivity, value(15));
    assert_eq!(performance.voice_select, VoiceSelect::B);
    assert_eq!(syx::decode(&message, STRICT), Err(Error::Refused(findings[0])));
    // In the dump of 64: the first performance's pitch bend range at 13 and its
    // step at 15, its portamento time at 100, its key shift at 49, its key assign
    // mode at 3 and its split point at 100.
    let mut data = vec![0; 4096];
    data[1] = 0x7d;
    data[15] = 0x71;
    data[2] = 100;
    data[32] = 0x03;
    data[33] = 100;
    let message = dump(0, 2, &data);
    let (performances, findings) = performances_of(&message, CLAMP);
    let expected = [(3, 13), (4, 15), (5, 100), (29, 49), (60, 3), (63, 100)];
    assert_eq!(findings, expected.map(|(number, step)| beyond(0, number, step)));
    let side = performances[0].sides[0];
    assert_eq!(
        (side.pitch_bend_range, side.pitch_bend_step, side.portamento_time),
        (value(12), value(12), value(99))
    );
    assert_eq!(side.key_shift, value(48));
    assert_eq!(performances[0].key_assign, KeyAssign::Split);
    assert_eq!(performances[0].split_point, index(99));
    assert_eq!(syx::decode(&message, STRICT), Err(Error::Refused(findings[0])));
}

#[test]
fn every_bit_of_a_packed_performance_has_its_place() {
    // Each bit of the first performance set alone: it is no finding, every field's
    // single bit being within its range but the key shift's 32, which is too, and
    // it comes back.
    for byte in 0..64 {
        for bit in 0..7 {
            let mut data = vec![0; 4096];
            data[byte] = 1 << bit;
            let message = dump(0, 2, &data);
            let (performances, findings) = performances_of(&message, STRICT);
            assert_eq!(findings, []);
            let written = syx::write_performances(&performances, channel(0), keeping(Rounding::Nearest));
            assert_eq!(written, (message, PerformanceLoss::default()), "byte {byte}, bit {bit}");
            assert_ne!(performances[0], performances[1], "byte {byte}, bit {bit}");
        }
    }
    let keys = [0, 1, 2, 3, 4, 5, 0];
    assert_eq!(PackedKeys::new(keys).map(PackedKeys::bytes), Some(keys));
    for (place, beyond) in [(0, 0x80), (5, 0x80), (6, 2)] {
        let mut keys = keys;
        keys[place] = beyond;
        assert_eq!(PackedKeys::new(keys), None);
    }
}

#[test]
fn what_a_dump_cannot_hold() {
    let mut random = SplitMix64(34);
    // The dump of one has no place for what the packed one has in the place of the
    // sensitivities to single keys.
    let (packed, message) = random_performances(&mut random, 0);
    let (performances, _) = performances_of(&message, STRICT);
    let (written, loss) = syx::write_performance(&performances[5], channel(0), keeping(Rounding::Nearest));
    assert_eq!(written, dump(0, 1, &packed[5].0));
    assert_eq!((&loss.rounded[..], &loss.packed_keys[..]), (&[][..], &[0][..]));
    assert!(!loss.is_empty());
    // The dump of 64 has none for those sensitivities, nor for a source select of 16.
    let mut steps = random_performance_steps(&mut random);
    let initial = |steps: &mut [u8]| {
        for (number, step) in SINGLE_KEYS
            .iter()
            .flat_map(|&(offset, step)| [(offset, step), (30 + offset, step)])
        {
            steps[number] = step;
        }
    };
    initial(&mut steps);
    for (number, step) in [(1, 16), (17, 3), (24, 98), (31, 15), (53, 1), (55, 0)] {
        steps[number] = step;
    }
    let (performance, _) = performance_of(&dump(0, 1, &steps), STRICT);
    let mut performances = performances;
    performances[7] = performance.clone();
    let (written, loss) = syx::write_performances(&performances, channel(0), keeping(Rounding::Nearest));
    let left_out = [1, 17, 24, 53, 55].map(|number| (7, parameter(number)));
    assert_eq!((&loss.rounded[..], &loss.packed_keys[..]), (&left_out[..], &[][..]));
    assert!(!loss.is_empty());
    // What it leaves out is read as the initial performance has it.
    initial(&mut steps);
    steps[1] = 0;
    let (back, _) = performances_of(&written, STRICT);
    assert_eq!(back[7], performance_of(&dump(0, 1, &steps), STRICT).0);
    // Values between steps are rounded as `syx.export_rounding` says, and
    // reported.
    let mut between = performance;
    between.sides[0].modulation_wheel.sensitivity = Value::new(7.25).expect("a sensitivity");
    between.sides[1].portamento_time = Value::new(41.5).expect("a time");
    between.dual_detune = Value::new(2.5).expect("a detune");
    for (rounding, sensitivity, time, detune) in [(Rounding::Nearest, 7, 42, 2), (Rounding::Floor, 7, 41, 2)] {
        let (written, loss) = syx::write_performance(&between, channel(0), keeping(rounding));
        assert_eq!(
            loss.rounded,
            [(0, parameter(9)), (0, parameter(35)), (0, parameter(62))]
        );
        assert_eq!(
            (written[6 + 9], written[6 + 35], written[6 + 62]),
            (sensitivity, time, detune)
        );
    }
}

#[test]
fn numbers_beyond_their_scales_are_kept() {
    // Side A's pitch bend range at 13 and side B's modulation wheel's
    // sensitivity at 16, numbers, and the voice memory select at 2, an
    // enumeration.
    let mut steps = vec![0; 94];
    steps[3] = 13;
    steps[39] = 16;
    steps[61] = 2;
    let message = dump(0, 1, &steps);
    let (kept, findings) = performance_of(&message, KEEP);
    let (clamped, clamped_findings) = performance_of(&message, CLAMP);
    assert_eq!(findings, clamped_findings);
    let numbers = [
        kept.sides[0].pitch_bend_range.get(),
        kept.sides[1].modulation_wheel.sensitivity.get(),
    ];
    assert_eq!(numbers.map(f64::to_bits), [13.0_f64, 16.0].map(f64::to_bits));
    assert_eq!(kept.voice_select, clamped.voice_select);
    // Written as the writers write by default, each number as it was read, and
    // the voice memory select at its largest, as clamp took it.
    let (written, loss) = syx::write_performance(&kept, channel(0), keeping(Rounding::Nearest));
    assert!(loss.is_empty());
    steps[61] = 1;
    assert_eq!(written, dump(0, 1, &steps));
    // Written under clamp, the bytes of the performance as clamp read it.
    let (written, loss) = syx::write_performance(&kept, channel(0), clamping(Rounding::Nearest));
    assert_eq!(
        written,
        syx::write_performance(&clamped, channel(0), keeping(Rounding::Nearest)).0
    );
    assert_eq!(loss.rounded, [(0, parameter(3)), (0, parameter(39))]);
}

#[test]
fn sensitivities_become_ranges() {
    for s in 0..=15 {
        let linear = SensitivityScale::Linear.range(value(s)).get();
        assert_eq!(linear, 99.0 * f64::from(s) / 15.0);
    }
    let exact: Vec<f64> = [0, 5, 10, 15]
        .map(|s| SensitivityScale::Linear.range(value(s)).get())
        .to_vec();
    assert_eq!(exact, [0.0, 33.0, 66.0, 99.0]);
    // ⌊53s/8⌋, which the DX7's firmware computes as the high byte of 212s
    // shifted left by 3 \[AJXS-ROM\].
    let firmware: Vec<f64> = (0..=15)
        .map(|s| SensitivityScale::Firmware.range(value(s)).get())
        .collect();
    assert_eq!(
        firmware,
        [
            0.0, 6.0, 13.0, 19.0, 26.0, 33.0, 39.0, 46.0, 53.0, 59.0, 66.0, 72.0, 79.0, 86.0, 92.0, 99.0
        ]
    );
    assert_eq!(SensitivityScale::default(), SensitivityScale::Linear);
    // A range of either scale, taken back as 15r/99 and rounded to the nearest,
    // is its sensitivity again.
    for scale in [SensitivityScale::Linear, SensitivityScale::Firmware] {
        for s in 0..=15 {
            let side = Side {
                aftertouch: effect(s, false, false, false),
                ..sides_of_the_steps()[0]
            };
            let again = side.with_function(&side.function(scale));
            assert_eq!(again.aftertouch.sensitivity.step(Rounding::Nearest), s, "{scale:?}");
        }
    }
}

#[test]
fn a_side_gives_the_dx7_its_function_data() {
    let [a, _] = sides_of_the_steps();
    let function = a.function(SensitivityScale::Linear);
    assert_eq!(function.polyphony, Polyphony::Mono);
    assert_eq!(
        (function.pitch_bend_range, function.pitch_bend_step),
        (value(12), value(7))
    );
    assert_eq!(
        (function.portamento_mode, function.glissando, function.portamento_time),
        (PortamentoMode::Retain, true, value(99))
    );
    // Each controller by its name, whatever its place in either message.
    let ranges = [
        function.modulation_wheel.range.get(),
        function.foot_controller.range.get(),
        function.breath_controller.range.get(),
        function.aftertouch.range.get(),
    ];
    assert_eq!(ranges, [99.0, 19.8, 33.0, 9.0 * 99.0 / 15.0]);
    assert_eq!(function.modulation_wheel.assign, a.modulation_wheel.assign);
    assert_eq!(function.breath_controller.assign, a.breath_controller.assign);
    assert_eq!(function.aftertouch.assign, a.aftertouch.assign);
    // Back into the other side, whose own of the rest stays.
    let [_, b] = sides_of_the_steps();
    let again = b.with_function(&function);
    for (back, sensitivity) in [
        (again.modulation_wheel, 15),
        (again.foot_controller, 3),
        (again.aftertouch, 9),
        (again.breath_controller, 5),
    ] {
        assert_eq!(back.sensitivity.step(Rounding::Nearest), sensitivity);
    }
    assert_eq!(again.function(SensitivityScale::Linear), function);
    assert_eq!(again.with_function(&b.function(SensitivityScale::Linear)), b);
}

#[test]
fn parameters_and_their_names() {
    assert_eq!(PerformanceParameter::all().count(), 94);
    assert!(PerformanceParameter::new(94).is_none());
    for parameter in PerformanceParameter::all() {
        let number = usize::from(parameter.number());
        assert_eq!(parameter.largest(), common::performance_largest(number), "{parameter}");
    }
    let names = [
        (2, "voice A poly/mono"),
        (6, "voice A portamento/glissando"),
        (33, "voice B pitch bend range"),
        (39, "voice B modulation wheel sensitivity"),
        (44, "voice B aftertouch assign"),
        (56, "voice B attenuation"),
        (61, "voice memory select"),
        (64, "name byte 1"),
        (93, "name byte 30"),
        (30, "voice B number"),
        (1, "voice A source select"),
        (8, "voice A portamento pedal and knob assign"),
        (17, "voice A single key sensitivity"),
        (18, "voice A OP1 single key sensitivity"),
        (53, "voice B OP6 single key sensitivity"),
        (24, "voice A single key decay rate"),
        (55, "voice B single key release rate"),
        (27, "voice A program output"),
        (58, "voice B sustain pedal assign"),
        (59, "voice B key shift"),
        (60, "key assign mode"),
        (62, "dual mode detune"),
        (63, "split point"),
    ];
    for (number, name) in names {
        assert_eq!(parameter(number).to_string(), name);
    }
    let source_select = DxPerformanceParameter::new(1).expect("a parameter");
    let tuning = DxPerformanceParameter::new(64).expect("a parameter");
    let aftertouch = DxPerformanceParameter::new(13).expect("a parameter");
    assert_eq!(
        [source_select, tuning, aftertouch].map(|parameter| parameter.to_string()),
        ["source select", "master tuning", "aftertouch sensitivity"]
    );
    // A side's by the side, the performance's whichever, and the master tuning
    // none's.
    let of = |number, side| DxPerformanceParameter::new(number).expect("a parameter").of(side);
    for number in 1..30 {
        assert_eq!(of(number, VoiceSelect::A), Some(parameter(number)));
        assert_eq!(of(number, VoiceSelect::B), Some(parameter(30 + number)));
    }
    for number in 30..64 {
        for side in [VoiceSelect::A, VoiceSelect::B] {
            assert_eq!(of(number, side), Some(parameter(30 + number)));
        }
    }
    assert_eq!(tuning, DxPerformanceParameter::MASTER_TUNE);
    assert_eq!((tuning.of(VoiceSelect::A), tuning.is_number()), (None, true));
    for parameter in DxPerformanceParameter::all() {
        assert_eq!(parameter.is_of_a_side(), parameter.number() < 30);
        let of = parameter.of(VoiceSelect::B);
        assert!(of.is_none_or(|of| (of.largest(), of.is_number()) == (parameter.largest(), parameter.is_number())));
    }
    assert!(DxPerformanceParameter::new(0).is_none() && DxPerformanceParameter::new(65).is_none());
}

#[test]
fn the_condition_acknowledge() {
    // A TX7's \[TX7-MANUAL\] p. 45: `LM  `, `8950  `, version 1, revision 2,
    // the control change receive, the omni mode and the data entry receive on,
    // channel 5, a battery of 3.1 V, and 0.
    let data = *b"LM  8950  \x01\x02\x58\x05\x1f\x00";
    let message = dump(0, 0x7d, &data);
    let (Content::Condition(condition), findings) = content_of(&message, STRICT) else {
        panic!("not a condition acknowledge");
    };
    assert_eq!(findings, []);
    let expected = Condition {
        classification: UniversalName::new(*b"LM  ").expect("a name"),
        model: UniversalName::new(*b"8950  ").expect("a name"),
        version: Byte::new(1).expect("a byte"),
        revision: Byte::new(2).expect("a byte"),
        flags: ConditionFlags {
            control_change: true,
            omni: true,
            data_entry: true,
            ..ConditionFlags::default()
        },
        receive_channel: channel(5),
        battery: Byte::new(31).expect("a byte"),
        data: Byte::new(0).expect("a byte"),
    };
    assert_eq!(condition, expected);
    assert_eq!(syx::write_condition(&condition, Channel::default()), message);
    // Each flag in its bit.
    for bit in 0..7 {
        assert_eq!(ConditionFlags::of(1 << bit).byte(), 1 << bit);
    }
    assert!(Byte::new(0x80).is_none());
    // A receive channel beyond 15.
    let mut beyond = data;
    beyond[13] = 16;
    let message = dump(0, 0x7d, &beyond);
    let (Content::Condition(condition), findings) = content_of(&message, CLAMP) else {
        panic!("not a condition acknowledge");
    };
    assert_eq!(findings, [Finding::ConditionChannel { channel: 16 }]);
    assert_eq!(condition.receive_channel, channel(15));
    assert_eq!(
        syx::decode(&message, STRICT),
        Err(Error::Refused(Finding::ConditionChannel { channel: 16 }))
    );
}

#[test]
fn byte_counts_of_no_dump() {
    // The dumps of performances and the condition acknowledge with a byte
    // count of another kind's, or one byte of data too few.
    for (format, count) in [(1, 4096), (2, 155), (0x7d, 94)] {
        let data = vec![0; count];
        assert_eq!(syx::decode(&dump(0, format, &data), CLAMP), Err(Error::Length));
    }
    for (format, count) in [(1, 94), (2, 4096), (0x7d, 16)] {
        let mut message = dump(0, format, &vec![0; count]);
        message.remove(6);
        assert_eq!(syx::decode(&message, CLAMP), Err(Error::Length));
    }
}

/// Whether a message is a system-exclusive one: F0, data bytes below 0x80 and
/// F7.
fn is_sysex(message: &[u8]) -> bool {
    matches!(message, [0xf0, data @ .., 0xf7] if data.iter().all(|&byte| byte < 0x80))
}

/// A number far beyond a scale: above it or below it.
fn far<const MAX: u8>(above: bool) -> Value<MAX> {
    Value::new(if above { 1e300 } else { -f64::MAX }).expect("a finite number")
}

/// The end of a scale that a number beyond it is written as under
/// `syx.export_out_of_range = clamp`.
fn end<const MAX: u8>(above: bool) -> Value<MAX> {
    Value::from_step(if above { MAX } else { 0 }).expect("a step")
}

/// What a number beyond its scale is written as under
/// `syx.export_out_of_range = keep` in a field that holds steps up to `field`:
/// 0 below the scale, and `field` above it.
fn field_end<const MAX: u8>(above: bool, field: u8) -> Value<MAX> {
    Value::new(if above { f64::from(field) } else { 0.0 }).expect("a step")
}

#[test]
fn values_beyond_their_scales_are_written_as_far_as_their_fields_hold_them() {
    // Every number of side A far above its scale and of side B far below it
    // (docs/MATH.md §0.5): written as 0 below it, and above it, where the
    // writers keep it, as the largest step its field holds, a byte's 127 in the
    // dump of one and in the dump of 64 the packed field's, four bits for the
    // pitch bend's range, step, the sensitivities and the dual mode's detune, a
    // byte for the portamento's time, three bits for the attenuation and six for
    // the key shift; where they clamp it, as the scale's end.
    let mut random = SplitMix64(36);
    let (mut performance, _) = performance_of(&dump(0, 1, &random_performance_steps(&mut random)), STRICT);
    for (side, initial) in performance.sides.iter_mut().zip(Performance::initial().sides) {
        (side.single_keys, side.source_select) = (initial.single_keys, index(3));
    }
    let expected = |fields: [u8; 6]| {
        let mut expected = performance.clone();
        expected.dual_detune = field_end(true, fields[4]);
        for (wanted, above) in expected.sides.iter_mut().zip([true, false]) {
            wanted.pitch_bend_range = field_end(above, fields[0]);
            wanted.pitch_bend_step = field_end(above, fields[1]);
            wanted.portamento_time = field_end(above, fields[2]);
            wanted.attenuation = field_end(above, fields[3]);
            wanted.key_shift = field_end(above, fields[5]);
            for wanted in [
                &mut wanted.modulation_wheel,
                &mut wanted.foot_controller,
                &mut wanted.aftertouch,
                &mut wanted.breath_controller,
            ] {
                wanted.sensitivity = field_end(above, fields[4]);
            }
        }
        expected
    };
    let (byte, packed, clamped) = (
        expected([127; 6]),
        expected([15, 15, 127, 7, 15, 63]),
        expected([12, 12, 99, 7, 15, 48]),
    );
    performance.dual_detune = far(true);
    for (side, above) in performance.sides.iter_mut().zip([true, false]) {
        side.pitch_bend_range = far(above);
        side.pitch_bend_step = far(above);
        side.portamento_time = far(above);
        side.attenuation = far(above);
        side.key_shift = far(above);
        for effect in [
            &mut side.modulation_wheel,
            &mut side.foot_controller,
            &mut side.aftertouch,
            &mut side.breath_controller,
        ] {
            effect.sensitivity = far(above);
        }
    }
    assert_eq!(clamped.sides[0].pitch_bend_range, end(true));
    for rounding in [Rounding::Nearest, Rounding::Floor] {
        for (export, one, many) in [
            (keeping(rounding), &byte, &packed),
            (clamping(rounding), &clamped, &clamped),
        ] {
            let (message, loss) = syx::write_performance(&performance, channel(0), export);
            assert!(is_sysex(&message));
            assert_eq!(loss.rounded.len(), 2 * 9 + 1);
            let (back, _) = performance_of(&message, KEEP);
            assert_eq!(&back, one);
            let performances: [Performance; 64] = std::array::from_fn(|_| performance.clone());
            let (message, loss) = syx::write_performances(&performances, channel(0), export);
            assert!(is_sysex(&message));
            assert_eq!(loss.rounded.len(), 64 * (2 * 9 + 1));
            let (backs, findings) = performances_of(&message, KEEP);
            assert!(
                findings
                    .iter()
                    .all(|finding| matches!(finding, Finding::PerformanceOutOfRange { .. }))
            );
            assert!(backs.iter().all(|back| back == many));
        }
    }
    // A conversion between scales that overflows binary64 gives its largest
    // finite number, never an infinity.
    let most = Value::<15>::new(f64::MAX).expect("a sensitivity");
    for scale in [SensitivityScale::Linear, SensitivityScale::Firmware] {
        assert_eq!(scale.range(most).get().to_bits(), f64::MAX.to_bits());
    }
    let mut function = performance.sides[0].function(SensitivityScale::Linear);
    function.modulation_wheel.range = Value::new(f64::MAX).expect("a range");
    let side = performance.sides[1].with_function(&function);
    assert_eq!(side.modulation_wheel.sensitivity.get().to_bits(), f64::MAX.to_bits());
}
