// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parameters' IDs and names (docs/DESIGN.md §7.4), which never change, so
//! that this file lists every one of a part's and of the system set-up's again
//! by itself: an ID is the
//! area in bits 31 to 28, the part in 27 to 18 and the number in 17 to 0; the
//! voice's numbers are the DX7's \[DEXED-SYSEX\] with the operators' switches
//! at 155 to 160; and each parameter is read and set as a binary64 of its
//! kind, and refuses every other value, the part left as it was.

mod common;

use common::dump;
use keptone_model::id::{Area, Kind, ParameterId, PartParameter, SystemParameter};
use keptone_model::part::Part;
use keptone_model::system::System;
use keptone_model::syx::{self, Content, Options, Sysex};

/// The names of an operator's parameters after `voice.opN.`, in the order of
/// the DX7's numbers within its 21.
const OPERATOR: [&str; 21] = [
    "eg.rate.1",
    "eg.rate.2",
    "eg.rate.3",
    "eg.rate.4",
    "eg.level.1",
    "eg.level.2",
    "eg.level.3",
    "eg.level.4",
    "break_point",
    "left_depth",
    "right_depth",
    "left_curve",
    "right_curve",
    "rate_scaling",
    "amplitude_sensitivity",
    "velocity_sensitivity",
    "output_level",
    "mode",
    "coarse",
    "fine",
    "detune",
];

/// The names of the voice's own parameters after `voice.`, the DX7's 126 to
/// 144.
const VOICE: [&str; 19] = [
    "pitch_eg.rate.1",
    "pitch_eg.rate.2",
    "pitch_eg.rate.3",
    "pitch_eg.rate.4",
    "pitch_eg.level.1",
    "pitch_eg.level.2",
    "pitch_eg.level.3",
    "pitch_eg.level.4",
    "algorithm",
    "feedback",
    "oscillator_sync",
    "lfo.speed",
    "lfo.delay",
    "lfo.pitch_depth",
    "lfo.amplitude_depth",
    "lfo.sync",
    "lfo.wave",
    "pitch_sensitivity",
    "transpose",
];

/// The names of the supplement's parameters after its operators', after
/// `supplement.`.
const SUPPLEMENT: [&str; 38] = [
    "pitch_eg_range",
    "lfo_trigger",
    "pitch_eg_velocity",
    "polyphony",
    "unison",
    "pitch_bend_range",
    "pitch_bend_step",
    "pitch_bend_mode",
    "random_pitch",
    "portamento_mode",
    "portamento_step",
    "portamento_time",
    "modulation_wheel.pitch",
    "modulation_wheel.amplitude",
    "modulation_wheel.eg_bias",
    "foot_controller_1.pitch",
    "foot_controller_1.amplitude",
    "foot_controller_1.eg_bias",
    "foot_controller_1_volume",
    "breath_controller.pitch",
    "breath_controller.amplitude",
    "breath_controller.eg_bias",
    "breath_controller_pitch_bias",
    "aftertouch.pitch",
    "aftertouch.amplitude",
    "aftertouch.eg_bias",
    "aftertouch_pitch_bias",
    "pitch_eg_rate_scaling",
    "foot_controller_2.pitch",
    "foot_controller_2.amplitude",
    "foot_controller_2.eg_bias",
    "foot_controller_2_volume",
    "midi_control.pitch",
    "midi_control.amplitude",
    "midi_control.eg_bias",
    "midi_control_volume",
    "unison_detune",
    "foot_controller_1_as_slider",
];

/// The names of what a part has of its own, after `part.`.
const PART: [&str; 10] = [
    "on",
    "omni",
    "group",
    "channel",
    "lowest_key",
    "highest_key",
    "key_filter",
    "note_shift",
    "note_limit",
    "alternate",
];

/// The names of a part's controllers, after `controller.`.
const CONTROLLER: [&str; 9] = [
    "modulation_wheel",
    "foot_controller",
    "breath_controller",
    "aftertouch",
    "bend",
    "sustain",
    "portamento",
    "volume",
    "expression",
];

/// Every parameter of a part, its area, its number and its name, in the order
/// of their IDs.
fn every_parameter(operators: u32) -> Vec<(Area, u32, String)> {
    let mut parameters = Vec::new();
    let of_six = (1..=6)
        .rev()
        .flat_map(|operator| OPERATOR.map(|name| format!("op{operator}.{name}")));
    for (number, name) in (0..).zip(of_six) {
        parameters.push((Area::Voice, number, format!("voice.{name}")));
    }
    for (number, name) in (126..).zip(VOICE) {
        parameters.push((Area::Voice, number, format!("voice.{name}")));
    }
    for operator in 1..=6 {
        parameters.push((Area::Voice, 154 + operator, format!("voice.op{operator}.on")));
    }
    for operator in 7..=operators {
        let first = 1024 + 32 * (operator - 7);
        for (number, name) in (first..).zip(OPERATOR.into_iter().chain(["on"])) {
            parameters.push((Area::Voice, number, format!("voice.op{operator}.{name}")));
        }
    }
    let mut function = vec![
        "polyphony".to_owned(),
        "pitch_bend_range".to_owned(),
        "pitch_bend_step".to_owned(),
        "portamento_mode".to_owned(),
        "glissando".to_owned(),
        "portamento_time".to_owned(),
    ];
    for controller in ["modulation_wheel", "foot_controller", "breath_controller", "aftertouch"] {
        for field in ["range", "assign.pitch", "assign.amplitude", "assign.eg_bias"] {
            function.push(format!("{controller}.{field}"));
        }
    }
    for (number, name) in (0..).zip(function) {
        parameters.push((Area::Function, number, format!("function.{name}")));
    }
    let mut supplement = Vec::new();
    for operator in 1..=6 {
        supplement.push(format!("op{operator}.scaling_mode"));
        supplement.push(format!("op{operator}.amplitude_sensitivity"));
    }
    supplement.extend(SUPPLEMENT.map(str::to_owned));
    for (number, name) in (0..).zip(supplement) {
        parameters.push((Area::Supplement, number, format!("supplement.{name}")));
    }
    for (number, name) in (0..).zip(PART) {
        parameters.push((Area::Part, number, format!("part.{name}")));
    }
    for (number, name) in (0..).zip(CONTROLLER) {
        parameters.push((Area::Controller, number, format!("controller.{name}")));
    }
    for (from, to) in (0..operators).flat_map(|from| (0..operators).map(move |to| (from, to))) {
        let name = format!("graph.op{}.to.op{}", from + 1, to + 1);
        parameters.push((Area::Graph, 512 * from + to, name));
    }
    parameters
}

#[test]
fn every_name_and_number() {
    let found = |operators: usize| -> Vec<_> {
        let every = PartParameter::all(operators);
        every
            .map(|parameter| (parameter.area(), parameter.number(), parameter.name()))
            .collect()
    };
    // There are never fewer than those of six operators.
    for (operators, others) in [(0, 6), (5, 6), (6, 6), (7, 7), (9, 9), (17, 17)] {
        assert_eq!(found(operators), every_parameter(others), "{operators}");
    }
    assert_eq!(found(6).len(), PartParameter::OF_SIX);
    for (area, number, name) in every_parameter(9) {
        let parameter = PartParameter::new(area, number).expect("a parameter");
        assert_eq!(PartParameter::of_name(&name), Some(parameter), "{name}");
        assert_eq!(parameter.to_string(), name);
        // An operator's by its name, the switch's the last.
        let own = name.strip_prefix("voice.op").and_then(|name| name.split_once('.'));
        let own = own.and_then(|(operator, own)| {
            let mut every = (0..).zip(OPERATOR.into_iter().chain(["on"]));
            let place = every.find(|(_, name)| *name == own)?.0;
            Some((operator.parse::<usize>().expect("a number") - 1, place))
        });
        assert_eq!(parameter.of_operator(), own, "{name}");
        let same = own.and_then(|(operator, place)| PartParameter::of_an_operator(operator, place));
        assert_eq!(same, own.map(|_| parameter), "{name}");
        // An edge's as well.
        let pair = name.strip_prefix("graph.op").and_then(|name| name.split_once(".to.op"));
        let index = |number: &str| number.parse::<usize>().expect("a number") - 1;
        let edge = pair.map(|(from, to)| (index(from), index(to)));
        assert_eq!(parameter.edge(), edge, "{name}");
        let same = edge.and_then(|(from, to)| PartParameter::of_edge(from, to));
        assert_eq!(same, edge.map(|_| parameter), "{name}");
    }
    // The last of which there are any, of 18 bits for a number, and what comes after them.
    let last = PartParameter::of_edge(511, 511).expect("a parameter");
    assert_eq!(
        (last.number(), last.name()),
        (262_143, "graph.op512.to.op512".to_owned())
    );
    for (from, to) in [(512, 0), (0, 512), (usize::MAX, 0), (1, usize::MAX)] {
        assert_eq!(PartParameter::of_edge(from, to), None, "{from}, {to}");
    }
    let last = PartParameter::of_an_operator(8165, 21).expect("a parameter");
    assert_eq!((last.number(), last.name()), (262_133, "voice.op8166.on".to_owned()));
    assert_eq!(PartParameter::of_name("voice.op8166.on"), Some(last));
    for (operator, place) in [(8166, 0), (usize::MAX, 0), (0, 22), (6, 22), (6, u8::MAX)] {
        assert_eq!(
            PartParameter::of_an_operator(operator, place),
            None,
            "{operator}, {place}"
        );
    }
    // The bytes of the name, the DX7's 155 itself and every number beyond an
    // area's last name no parameter; nor does any number of the settings' or of the
    // system set-up's.
    for number in (145..=154).chain([161, 1023, 1046, 1055, 1078, 262_143, 262_144, u32::MAX]) {
        assert_eq!(PartParameter::new(Area::Voice, number), None, "{number}");
    }
    assert_eq!(PartParameter::new(Area::Function, 22), None);
    assert_eq!(PartParameter::new(Area::Supplement, 50), None);
    assert_eq!(PartParameter::new(Area::Part, 10), None);
    assert_eq!(PartParameter::new(Area::Controller, 9), None);
    assert_eq!(PartParameter::new(Area::Graph, 262_144), None);
    assert_eq!(PartParameter::new(Area::Setting, 0), None);
    assert_eq!(PartParameter::new(Area::System, 0), None);
    // Names that are written otherwise than theirs, and those of what there is not.
    for name in [
        "voice.name",
        "voice.op0.on",
        "voice.op07.on",
        "voice.op+7.on",
        "voice.op7",
        "voice.op7.",
        "voice.op7.eg.rate.5",
        "voice.op7.on.on",
        "voice.op8167.on",
        "voice.op99999999999999999999999.on",
        "graph.op0.to.op7",
        "graph.op7.to.op0",
        "graph.op7.to.op007",
        "graph.op7to.op7",
        "graph.op513.to.op1",
        "graph.op1.to.op513",
    ] {
        assert_eq!(PartParameter::of_name(name), None, "{name}");
    }
}

#[test]
fn the_parameters_that_messages_set_have_their_names() {
    for (parameter, name) in [
        (PartParameter::POLYPHONY, "function.polyphony"),
        (PartParameter::PITCH_BEND_RANGE, "function.pitch_bend_range"),
        (PartParameter::PORTAMENTO_TIME, "function.portamento_time"),
        (PartParameter::OMNI, "part.omni"),
        (PartParameter::MODULATION_WHEEL, "controller.modulation_wheel"),
        (PartParameter::FOOT_CONTROLLER, "controller.foot_controller"),
        (PartParameter::BREATH_CONTROLLER, "controller.breath_controller"),
        (PartParameter::AFTERTOUCH, "controller.aftertouch"),
        (PartParameter::BEND, "controller.bend"),
        (PartParameter::SUSTAIN, "controller.sustain"),
        (PartParameter::PORTAMENTO, "controller.portamento"),
        (PartParameter::VOLUME, "controller.volume"),
        (PartParameter::EXPRESSION, "controller.expression"),
    ] {
        assert_eq!(parameter.name(), name);
    }
}

#[test]
fn each_parameter_has_its_place() {
    for operators in [0, 6, 7, 8, 33] {
        let count = PartParameter::count(operators);
        for (place, parameter) in PartParameter::all(operators).enumerate() {
            assert_eq!(parameter.index(operators), Some(place), "{}", parameter.name());
            assert_eq!(PartParameter::at(place, operators), Some(parameter));
        }
        assert_eq!(PartParameter::all(operators).count(), count, "{operators}");
        for place in [count, count + 1, usize::MAX] {
            assert_eq!(PartParameter::at(place, operators), None, "{operators}");
        }
        // What is of an operator beyond them has none.
        let beyond = operators.max(6);
        for own in [
            PartParameter::of_an_operator(beyond, 0),
            PartParameter::of_edge(beyond, 0),
            PartParameter::of_edge(0, beyond),
        ] {
            assert_eq!(own.expect("a parameter").index(operators), None, "{operators}");
        }
    }
    // And some of those of as many operators as the edges between them have parameters, and of more.
    for operators in [300, 512, 600] {
        for (place, parameter) in PartParameter::all(operators).enumerate().step_by(997) {
            let own = (parameter.index(operators), PartParameter::at(place, operators));
            assert_eq!(own, (Some(place), Some(parameter)), "{}", parameter.name());
        }
    }
    // 22 more for each operator, and a line for each pair; of more than have numbers there are no more.
    let counts = [6, 7, 8, 512, 513, 8166, 8167, usize::MAX].map(PartParameter::count);
    let [edges, others] = [512 * 512, 278 - 36];
    assert_eq!(counts[..3], [278, 278 + 22 + 13, 278 + 44 + 28]);
    let of = |further: usize| others + 22 * further + edges;
    assert_eq!(counts[3..], [of(506), of(507), of(8160), of(8160), of(8160)]);
}

#[test]
fn the_layout_of_an_id() {
    let areas = [
        (Area::Setting, "setting"),
        (Area::Voice, "voice"),
        (Area::Function, "function"),
        (Area::Supplement, "supplement"),
        (Area::Part, "part"),
        (Area::System, "system"),
        (Area::Controller, "controller"),
        (Area::Graph, "graph"),
    ];
    for (bits, (area, name)) in (0..).zip(areas) {
        assert_eq!((area.number(), Area::of_number(bits)), (bits, Some(area)));
        assert_eq!(area.name(), name);
        assert_eq!(area.of_a_part(), !["setting", "system"].contains(&name));
    }
    assert_eq!(Area::of_number(8), None);
    let id = ParameterId::new(Area::Supplement, 0x2be, 0x2_fabc).expect("an ID");
    assert_eq!(id.bits(), 0x3afa_fabc);
    assert_eq!((id.area(), id.part(), id.number()), (Area::Supplement, 0x2be, 0x2_fabc));
    assert_eq!(id.to_string(), "0x3afafabc");
    assert_eq!(ParameterId::from_bits(0x3afa_fabc), Some(id));
    // The last of all that an area has, and what comes after it: a number of 2¹⁸ and a part of 2¹⁰.
    assert_eq!((ParameterId::PARTS, ParameterId::NUMBERS), (1024, 262_144));
    let last = ParameterId::new(Area::Voice, 1023, 262_143).expect("an ID");
    assert_eq!((last.bits(), last.part(), last.number()), (0x1fff_ffff, 1023, 262_143));
    assert_eq!(ParameterId::new(Area::Voice, 0, 262_144), None);
    assert_eq!(ParameterId::new(Area::Voice, 1024, 0), None);
    // A part of a setting and of the system set-up, and the areas no one has.
    assert_eq!(ParameterId::new(Area::Setting, 1, 0), None);
    assert_eq!(ParameterId::new(Area::System, 1, 0), None);
    for bits in [0x0004_0000, 0x5004_0000, 0x8000_0000, 0xf000_0000] {
        assert_eq!(ParameterId::from_bits(bits), None, "{bits:#x}");
    }
    for parameter in PartParameter::all(20) {
        for part in [0, 1, 1023] {
            let id = parameter.id(part);
            assert_eq!(
                (id.area(), id.part(), id.number()),
                (parameter.area(), part, parameter.number())
            );
            assert_eq!(ParameterId::from_bits(id.bits()), Some(id));
        }
        // A part beyond those that have IDs has none of another's but the last one's.
        assert_eq!(parameter.id(1024), parameter.id(1023));
    }
    assert_eq!(
        PartParameter::of_name("voice.op6.eg.rate.1").map(|parameter| parameter.id(1).bits()),
        Some(0x1004_0000)
    );
    assert_eq!(
        PartParameter::of_name("graph.op6.to.op5").map(|parameter| parameter.id(2).bits()),
        Some(0x7008_0a04)
    );
}

#[test]
fn the_system_set_up_s_parameters() {
    let expected = [
        ("system.master_tune", Kind::Signed(100.0), 0.0),
        ("system.memory_protect", Kind::Switch, 0.0),
        ("system.program_change", Kind::Switch, 1.0),
        ("system.program_select", Kind::Choice(&["voice", "performance"]), 0.0),
        ("system.performance_channel", Kind::Integer(0, 256), 0.0),
        ("system.receive_block", Kind::Count, 0.0),
        ("system.transmit_block", Kind::Count, 0.0),
    ];
    assert_eq!(SystemParameter::all().count(), expected.len());
    for (number, (name, kind, start)) in (0..).zip(expected) {
        let parameter = SystemParameter::new(number).expect("a parameter");
        assert_eq!(SystemParameter::of_name(name), Some(parameter));
        assert_eq!((parameter.number(), parameter.name()), (number, name.to_owned()));
        assert_eq!((parameter.to_string(), parameter.kind()), (name.to_owned(), kind));
        assert_eq!(parameter.id().bits(), 0x5000_0000 | u32::from(number));
        assert_eq!(ParameterId::from_bits(parameter.id().bits()), Some(parameter.id()));
        assert_eq!(System::initial().value(parameter), start, "{name}");
        // Each takes what its kind says and no other, and sets its own field alone.
        let (takes, refuses) = values_of(kind);
        for value in takes {
            let mut system = System::initial();
            assert!(system.set_value(parameter, value), "{name} = {value}");
            assert_eq!(system.value(parameter), value, "{name}");
            for other in SystemParameter::all().filter(|&other| other != parameter) {
                assert_eq!(
                    system.value(other),
                    System::initial().value(other),
                    "{name} moved {other}"
                );
            }
        }
        for value in refuses {
            let mut system = System::initial();
            assert!(!system.set_value(parameter, value), "{name} = {value}");
            assert_eq!(system, System::initial());
        }
    }
    assert_eq!(
        SystemParameter::MASTER_TUNE,
        SystemParameter::new(0).expect("the master tune")
    );
    assert_eq!(SystemParameter::new(7), None);
    let mut system = System::initial();
    // 0 is every channel, and the others are the channels' numbers from 1.
    let channel = SystemParameter::of_name("system.performance_channel").expect("a parameter");
    for (value, expected) in [(1.0, Some(0)), (17.0, Some(16)), (256.0, Some(255)), (0.0, None)] {
        assert!(system.set_value(channel, value));
        assert_eq!(system.performance_channel, expected);
    }
    assert!(system.set_value(SystemParameter::MASTER_TUNE, -0.0));
    assert!(system.master_tune.cents().is_sign_positive());
}

/// A part whose patch has a supplement, every step of it 0.
fn part_with_supplement() -> Part {
    let message = dump(0, 5, &[0; 49]);
    let Ok(Sysex::Dump(dump)) = syx::decode(&message, Options::default()) else {
        panic!("a dump of a supplement");
    };
    let Content::Supplement(supplement) = dump.content else {
        panic!("a supplement");
    };
    let mut part = Part::initial(true);
    part.patch.supplement = Some(*supplement);
    part
}

/// Values a parameter of a kind takes, and values it refuses.
fn values_of(kind: Kind) -> (Vec<f64>, Vec<f64>) {
    let common = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    let (takes, refuses) = match kind {
        // Any finite number, on the scale and beyond its ends (docs/MATH.md
        // §0.5).
        Kind::Number(most) => (
            vec![
                0.0,
                most / 2.0 + 0.25,
                most,
                -1.0,
                most + 1.0,
                -0.5,
                f64::MAX,
                -f64::MAX,
            ],
            Vec::new(),
        ),
        Kind::Signed(most) => (
            vec![-most, 0.5, most, -most - 1.0, most + 0.5, f64::MAX, -f64::MAX],
            Vec::new(),
        ),
        Kind::Integer(least, most) => (
            vec![f64::from(least), f64::from(most)],
            vec![f64::from(least) - 1.0, f64::from(most) + 1.0, f64::from(least) + 0.5],
        ),
        Kind::Numbered(last, _) => {
            let last = f64::from(last);
            (vec![1.0, last, last + 1.0], vec![0.0, last + 2.0, 1.5, last + 0.5])
        }
        Kind::Choice(names) => {
            // Every choice, so that each of them is read back as it was set.
            let count = f64::from(u32::try_from(names.len()).expect("a few names"));
            let every = (0..names.len()).map(|index| f64::from(u32::try_from(index).expect("a few")));
            (every.collect(), vec![-1.0, count, 0.5])
        }
        Kind::Switch => (vec![0.0, 1.0], vec![-1.0, 2.0, 0.5]),
        Kind::Count => (
            // Every whole binary64 below 2⁶⁴: the integers to 2⁵³ and the
            // multiples of binary64's step beyond, up to 2⁶⁴ − 2048.
            vec![
                0.0,
                1.0,
                f64::from(u32::MAX),
                4_294_967_296.0,
                9_007_199_254_740_992.0,
                9_007_199_254_740_994.0,
                18_446_744_073_709_549_568.0,
            ],
            vec![-1.0, 0.5, 18_446_744_073_709_551_616.0, 1e300, f64::MAX],
        ),
    };
    (takes, [&refuses[..], &common].concat())
}

#[test]
fn every_parameter_takes_its_values_and_no_other() {
    for parameter in PartParameter::all(8) {
        let (takes, refuses) = values_of(parameter.kind());
        for value in takes {
            let mut part = part_with_supplement();
            assert!(part.set_value(parameter, value), "{parameter} = {value}");
            assert_eq!(part.value(parameter), Some(value), "{parameter}");
        }
        for value in refuses {
            let mut part = part_with_supplement();
            let before = part.clone();
            assert!(!part.set_value(parameter, value), "{parameter} = {value}");
            assert_eq!(part, before, "{parameter} = {value}");
        }
        // −0 is taken as +0, so that equal values are written alike.
        let mut part = part_with_supplement();
        if part.set_value(parameter, -0.0) {
            assert!(part.value(parameter).is_some_and(f64::is_sign_positive), "{parameter}");
        }
    }
}

#[test]
fn each_parameter_sets_its_field_alone() {
    // Every parameter set to the value furthest from the start that it takes,
    // the others left as they were.
    for parameter in PartParameter::all(8) {
        let start = part_with_supplement();
        let (takes, _) = values_of(parameter.kind());
        let Some(value) = takes.into_iter().find(|&value| {
            start
                .value(parameter)
                .is_some_and(|now| now.to_bits() != value.to_bits())
        }) else {
            continue;
        };
        let mut part = start.clone();
        assert!(part.set_value(parameter, value));
        for other in PartParameter::all(9).filter(|&other| other != parameter) {
            assert_eq!(part.value(other), start.value(other), "{parameter} moved {other}");
        }
    }
}

#[test]
fn the_supplement_is_the_patch_s() {
    let mut part = Part::initial(true);
    let parameter = PartParameter::of_name("supplement.unison").expect("a parameter");
    assert_eq!(part.value(parameter), None);
    assert!(!part.set_value(parameter, 1.0));
    assert_eq!(part, Part::initial(true));
    // The voice's algorithm is read and set as its number, 1 to 32.
    let algorithm = PartParameter::of_name("voice.algorithm").expect("a parameter");
    assert_eq!(part.value(algorithm), Some(1.0));
    assert!(part.set_value(algorithm, 32.0));
    assert_eq!(part.patch.voice.algorithm.number(), 32);
    // OP3's switch is OP3's alone.
    let switch = PartParameter::of_name("voice.op3.on").expect("a parameter");
    assert!(part.set_value(switch, 0.0));
    let on: Vec<_> = part.patch.voice.operators.iter().map(|operator| operator.on).collect();
    assert_eq!(on, [true, true, false, true, true, true]);
}
