// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parameters that a host sees (docs/DESIGN.md §7.4, docs/MATH.md §16): each one's place,
//! identifier, name and path; its range and its start; texts of values on its scale, between
//! its steps and beyond them, read back; values beyond their scales shown to a host, given
//! back by it and changed by it; and the same of a host whose values all lie from 0 to 1.

use std::collections::HashSet;

use keptone_host::groups::{self, Group};
use keptone_host::parameters::{Extent, Parameter};
use keptone_model::id::{Kind, ParameterId, PartParameter};
use keptone_model::part::Part;
use keptone_model::settings;

/// How many parts a host sees here.
const PARTS: u16 = 3;

/// These, of six operators each.
fn extent() -> Extent {
    Extent::new(usize::from(PARTS), 6)
}

/// The parameters of so many parts.
fn all() -> impl Iterator<Item = Parameter> {
    (0..Parameter::count(extent())).map(|place| Parameter::at(place, extent()).expect("a parameter"))
}

/// A part's parameter of a name.
fn of(part: u16, name: &str) -> Parameter {
    Parameter::Part(part, PartParameter::of_name(name).expect("a name"))
}

#[test]
fn every_parameter_has_a_place_and_an_identifier() {
    assert_eq!(Parameter::count(extent()), 3 + 3 * 278);
    assert_eq!(Parameter::at(Parameter::count(extent()), extent()), None);
    assert_eq!(Parameter::at(usize::MAX, extent()), None);
    assert_eq!(
        (Parameter::count(Extent::new(0, 6)), Parameter::at(3, Extent::new(0, 6))),
        (3, None)
    );
    assert_eq!(all().collect::<Vec<_>>(), Parameter::all(extent()).collect::<Vec<_>>());
    assert_eq!(Parameter::all(Extent::new(0, 6)).count(), 3);
    let mut identifiers = HashSet::new();
    for (place, parameter) in all().enumerate() {
        assert_eq!(parameter.place(extent()), Some(place), "{parameter:?}");
        assert!(identifiers.insert(parameter.id()), "{parameter:?}");
        assert_eq!(Parameter::of(parameter.id(), extent()), Some(parameter));
    }
    // The settings' that a host sees are two, by the numbers that never change, and the system
    // set-up's one; a part beyond those that there are has none.
    let bits = [0, 22, 0x5000_0000].map(|bits| ParameterId::from_bits(bits).expect("an identifier"));
    assert_eq!(
        bits.map(|id| Parameter::of(id, extent())),
        [Parameter::A4, Parameter::Gain, Parameter::MasterTune].map(Some)
    );
    for bits in [1, 21, 0x5000_0001, 0x100c_0000, 0x4000_000a, 0x1000_0091] {
        let id = ParameterId::from_bits(bits).expect("an identifier");
        assert_eq!(Parameter::of(id, extent()), None, "{bits:#x}");
    }
}

#[test]
fn further_operators_have_parameters_of_their_own() {
    for (parts, operators) in [(2, 7), (3, 9), (1, 40)] {
        let extent = Extent::new(parts, operators);
        let every: Vec<Parameter> = Parameter::all(extent).collect();
        let further = operators - 6;
        // Twenty-two for each, and a factor for each pair.
        let of_a_part = 278 + 22 * further + operators * operators - 36;
        assert_eq!((extent.of_a_part(), every.len()), (of_a_part, 3 + parts * of_a_part));
        assert_eq!(every.len(), Parameter::count(extent));
        for (place, parameter) in every.iter().enumerate() {
            assert_eq!(Parameter::at(place, extent), Some(*parameter));
            assert_eq!(parameter.place(extent), Some(place), "{parameter:?}");
            assert_eq!(Parameter::of(parameter.id(), extent), Some(*parameter));
            assert_eq!(Parameter::named(parameter.id()), Some(*parameter));
        }
        assert_eq!(Parameter::at(every.len(), extent), None);
        // Those of six are among them, in the same order.
        let six: Vec<Parameter> = Parameter::all(Extent::new(parts, 6)).collect();
        let among: Vec<Parameter> = every.into_iter().filter(|own| six.contains(own)).collect();
        assert_eq!(among, six);
        // Of one operator more and of one part more there are none, though their identifiers have names.
        let part = u16::try_from(parts).expect("a few");
        let one_more = operators + 1;
        for (part, name) in [
            (0, format!("voice.op{one_more}.coarse")),
            (0, format!("graph.op1.to.op{one_more}")),
            (0, format!("graph.op{one_more}.to.op1")),
            (part, "voice.op1.coarse".to_owned()),
        ] {
            let parameter = of(part, &name);
            assert_eq!(
                (parameter.place(extent), Parameter::of(parameter.id(), extent)),
                (None, None),
                "{name}"
            );
            assert_eq!(Parameter::named(parameter.id()), Some(parameter));
        }
    }
    // As many as have identifiers, and a voice's six at the least.
    let most = Extent::new(usize::MAX, usize::MAX);
    assert_eq!((most.parts(), most.operators()), (1024, 8166));
    assert_eq!((Extent::new(0, 0).parts(), Extent::new(0, 0).operators()), (0, 6));
    let last = of(1023, "voice.op8166.on");
    let edge = of(1023, "graph.op512.to.op512");
    for parameter in [last, edge] {
        assert_eq!(
            Parameter::at(parameter.place(most).expect("a place"), most),
            Some(parameter)
        );
    }
    assert_eq!(edge.place(most), Some(Parameter::count(most) - 1));
    assert_eq!(
        (last.name(), last.path()),
        ("1024: OP8166 on".to_owned(), "Part 1024/OP8166".to_owned())
    );
}

#[test]
fn a_group_has_the_same_number_however_many_operators_there_are() {
    let six = Extent::new(2, 6);
    for operators in [6, 7, 12, 300] {
        let extent = Extent::new(2, operators);
        let count = groups::count(extent);
        let mut seen = vec![false; count];
        for parameter in Parameter::all(extent) {
            let Parameter::Part(part, own) = parameter else {
                continue;
            };
            let number = groups::of(own);
            seen[number] = true;
            assert_eq!(
                groups::path(number, part, extent),
                Some(parameter.path()),
                "{parameter:?}"
            );
        }
        assert!(seen.iter().all(|seen| *seen), "a group of nothing");
        for number in 0..count {
            let Group { name, within } = groups::at(number, 1, extent).expect("a group");
            assert_ne!(name, "");
            // It comes after the one in which it lies, and the part is the first of all.
            assert_eq!(within.is_none(), number == 0);
            assert!(within.is_none_or(|within| within < number), "{number}");
            if number < groups::count(six) {
                assert_eq!(groups::at(number, 1, six), Some(Group { name, within }));
            }
        }
        assert_eq!(groups::at(count, 0, extent), None);
    }
    // The formats number those of a part by 15 bits.
    let most = groups::count(Extent::new(1, usize::MAX));
    assert!(most < 1 << 15, "{most}");
}

#[test]
fn names_and_paths_tell_the_parameters_apart() {
    let mut names = HashSet::new();
    for parameter in all() {
        let (name, path) = (parameter.name(), parameter.path());
        assert!(names.insert(name.clone()), "{name}");
        assert!(name.starts_with(|first: char| first.is_ascii_uppercase() || first.is_ascii_digit()));
        assert!(
            !name.contains(['_', '.', '/']) && !path.contains(['_', '.']),
            "{path}: {name}"
        );
        assert!(
            !path.starts_with('/') && !path.ends_with('/') && !path.contains("//"),
            "{path}"
        );
        assert!(name.len() < 64 && path.len() < 64, "{path}: {name}");
    }
    for (parameter, path, name) in [
        (Parameter::Gain, "", "Output gain"),
        (Parameter::A4, "", "A4"),
        (Parameter::MasterTune, "", "Master tune"),
        (of(0, "voice.op6.eg.rate.1"), "Part 1/OP6/EG", "OP6 EG rate 1"),
        (of(1, "voice.op6.eg.rate.1"), "Part 2/OP6/EG", "2: OP6 EG rate 1"),
        (of(0, "voice.op1.break_point"), "Part 1/OP1/Scaling", "OP1 break point"),
        (of(0, "voice.op1.output_level"), "Part 1/OP1", "OP1 output level"),
        (of(0, "voice.op2.on"), "Part 1/OP2", "OP2 on"),
        (of(0, "voice.op7.eg.level.4"), "Part 1/OP7/EG", "OP7 EG level 4"),
        (
            of(1, "voice.op300.break_point"),
            "Part 2/OP300/Scaling",
            "2: OP300 break point",
        ),
        (of(0, "voice.op300.on"), "Part 1/OP300", "OP300 on"),
        (of(0, "graph.op300.to.op7"), "Part 1/Graph", "Graph OP300 to OP7"),
        (of(0, "voice.pitch_eg.level.4"), "Part 1/Pitch EG", "Pitch EG level 4"),
        (of(0, "voice.lfo.pitch_depth"), "Part 1/LFO", "LFO pitch depth"),
        (of(0, "voice.algorithm"), "Part 1/Voice", "Algorithm"),
        (of(0, "function.portamento_time"), "Part 1/Function", "Portamento time"),
        (
            of(0, "function.modulation_wheel.assign.eg_bias"),
            "Part 1/Function/Modulation wheel",
            "Modulation wheel to EG bias",
        ),
        (
            of(0, "supplement.op3.amplitude_sensitivity"),
            "Part 1/Supplement/OP3",
            "Supplement OP3 amplitude sensitivity",
        ),
        (
            of(0, "supplement.aftertouch.pitch"),
            "Part 1/Supplement/Aftertouch",
            "Supplement aftertouch pitch",
        ),
        (of(0, "part.on"), "Part 1", "Part on"),
        (of(2, "part.lowest_key"), "Part 3", "3: Lowest key"),
        (of(0, "controller.bend"), "Part 1/Controllers", "Bend"),
        (of(0, "graph.op6.to.op5"), "Part 1/Graph", "Graph OP6 to OP5"),
    ] {
        assert_eq!((parameter.path().as_str(), parameter.name().as_str()), (path, name));
    }
}

#[test]
fn ranges_hold_the_values_that_keptone_starts_with() {
    let parts = [Part::initial(true), Part::initial(false)];
    for parameter in all() {
        let (least, most) = parameter.range();
        let initial = parameter.initial();
        assert!(
            least < most && (least..=most).contains(&initial),
            "{parameter:?}: {initial}"
        );
        let Parameter::Part(part, of) = parameter else {
            continue;
        };
        // A supplement's stand at the least, since no part starts with one.
        let value = parts[usize::from(part.min(1))].value(of);
        assert_eq!(initial, value.unwrap_or(least), "{parameter:?}");
        let expected = match of.kind() {
            Kind::Number(most) => (0.0, most),
            Kind::Signed(most) => (-most, most),
            Kind::Integer(least, most) => (f64::from(least), f64::from(most)),
            Kind::Numbered(count, _) => (1.0, f64::from(count) + 1.0),
            Kind::Choice(names) => (0.0, f64::from(u8::try_from(names.len()).expect("a few")) - 1.0),
            Kind::Switch => (0.0, 1.0),
            Kind::Count => (0.0, 128.0),
        };
        assert_eq!((least, most), expected, "{parameter:?}");
    }
    assert_eq!((Parameter::Gain.range(), Parameter::Gain.initial()), ((0.0, 2.0), 0.5));
    assert_eq!(
        (Parameter::A4.range(), Parameter::A4.initial()),
        ((400.0, 480.0), 440.0)
    );
    let tune = Parameter::MasterTune;
    assert_eq!((tune.range(), tune.initial()), ((-100.0, 100.0), 0.0));
}

/// Values of a parameter: those of its kind at and between its range's ends, and a number's
/// beyond them as well, up to binary64's largest.
fn values(parameter: Parameter) -> Vec<f64> {
    let (least, most) = parameter.range();
    let steps = (0..=40).map(|step| least + (most - least) * f64::from(step) / 40.0);
    if parameter.is_number() {
        let beyond = [1.0e-4, 0.12345, 7.0005, 1.0e3, 1.0e11, 1.0e13, 1.5e300, f64::MAX];
        steps
            .chain(beyond.map(|value| most + value))
            .chain(beyond.map(|value| least - value))
            .collect()
    } else {
        steps.map(f64::round).collect()
    }
}

#[test]
fn a_value_s_text_reads_back_as_a_value_of_the_same_text() {
    for parameter in all().filter(|parameter| !matches!(parameter, Parameter::Part(1.., _))) {
        for value in values(parameter) {
            let text = parameter.text(value);
            let again = parameter
                .value_of(&text)
                .unwrap_or_else(|| panic!("{parameter:?}, {value}: {text}"));
            assert_eq!(parameter.text(again), text, "{parameter:?}, {value}");
            // A whole value and one of three decimals come back as they were.
            let near = value.abs().mul_add(1.0e-12, 1.0e-3);
            assert!((again - value).abs() <= near, "{parameter:?}, {value}: {text}");
        }
    }
}

#[test]
fn a_value_that_a_parameter_does_not_take_has_the_text_of_the_one_it_is_taken_for() {
    let whole = all().filter(|parameter| !parameter.is_number() && !matches!(parameter, Parameter::Part(1.., _)));
    for parameter in whole {
        let (least, most) = parameter.range();
        for value in values(parameter) {
            // The integer part, but the next where only a rounding keeps the number from it.
            for (apart, taken) in [
                (-0.6, value - 1.0),
                (-0.002, value - 1.0),
                (-0.0005, value),
                (0.25, value),
                (0.998, value),
                (0.9999, value + 1.0),
            ] {
                let between = value + apart;
                if parameter.kind() == Kind::Count && between > most {
                    continue;
                }
                let taken = taken.clamp(least, most);
                let text = parameter.text(between);
                assert_eq!(text, parameter.text(taken), "{parameter:?}, {between}");
                assert_eq!(parameter.value_of(&text), Some(taken), "{parameter:?}, {between}");
                let from = if taken > least { least } else { most };
                assert_eq!(parameter.taken(from, between), Some(taken), "{parameter:?}, {between}");
            }
        }
    }
}

#[test]
fn texts_show_what_the_instruments_show_beside_the_number() {
    for (parameter, value, text) in [
        (of(0, "voice.op1.break_point"), 39.0, "39 (C3)"),
        (of(0, "voice.op1.break_point"), 0.0, "0 (A-1)"),
        (of(0, "voice.op1.break_point"), 39.5, "39.5"),
        (of(0, "voice.transpose"), 24.0, "24 (C3)"),
        (of(0, "part.highest_key"), 127.0, "127 (G8)"),
        (of(0, "voice.op4.detune"), 7.0, "7 (0)"),
        (of(0, "voice.op4.detune"), 10.25, "10.25 (+3.25)"),
        (of(0, "voice.op4.detune"), 0.0, "0 (-7)"),
        (of(0, "part.channel"), 0.0, "0 (channel 1)"),
        (of(0, "part.group"), 15.0, "15 (group 16)"),
        (of(0, "part.note_limit"), 0.0, "0 (none)"),
        (of(0, "part.note_limit"), 8.0, "8"),
        (of(0, "voice.op1.output_level"), 98.7654, "98.765"),
        (of(0, "voice.lfo.wave"), 5.0, "sample-hold"),
        (of(0, "part.on"), 1.0, "on"),
        (of(0, "voice.op6.on"), 0.0, "off"),
        // Of what takes whole values alone, the one that the number is taken for.
        (of(0, "voice.op6.left_curve"), 0.375, "-lin"),
        (of(0, "voice.algorithm"), 12.75, "12"),
        (of(0, "voice.algorithm"), 12.999_99, "13"),
        (of(0, "voice.algorithm"), 32.0, "32"),
        (of(0, "voice.algorithm"), 33.0, "user"),
        (of(0, "voice.algorithm"), 40.0, "user"),
        (of(0, "part.highest_key"), 60.5, "60 (C3)"),
        (of(0, "part.on"), 0.75, "off"),
        (of(0, "part.note_limit"), 0.25, "0 (none)"),
        (of(0, "part.note_limit"), -3.0, "0 (none)"),
        (of(0, "part.note_limit"), 1000.5, "1000"),
        (Parameter::A4, 442.0, "442 Hz"),
        (Parameter::MasterTune, -12.5, "-12.5 cents"),
        (Parameter::Gain, 0.5, "0.5"),
    ] {
        assert_eq!(parameter.text(value), text);
    }
    for (parameter, text, value) in [
        // A key's name, a choice's and a switch's, whatever the letters' case.
        (of(0, "voice.op1.break_point"), "c3", Some(39.0)),
        (of(0, "voice.transpose"), " D3 ", Some(26.0)),
        (of(0, "part.lowest_key"), "C#3", Some(61.0)),
        (of(0, "voice.lfo.wave"), "Saw-Up", Some(2.0)),
        (of(0, "part.on"), "ON", Some(1.0)),
        // A number beyond the scale is one that the parameter takes, a whole one is the
        // nearest, and one of no key, no choice or no switch is none.
        (of(0, "voice.op1.output_level"), "120", Some(120.0)),
        (of(0, "voice.algorithm"), "5.4", Some(5.0)),
        (of(0, "voice.algorithm"), "User", Some(33.0)),
        (of(0, "voice.algorithm"), "33", Some(33.0)),
        (of(0, "voice.algorithm"), "34", None),
        (of(0, "part.lowest_key"), "C9", None),
        (of(0, "part.note_limit"), "1000", Some(1000.0)),
        (of(0, "part.note_limit"), "-1", None),
        (of(0, "voice.lfo.wave"), "6", None),
        (of(0, "voice.lfo.wave"), "noise", None),
        (of(0, "part.on"), "2", None),
        (Parameter::Gain, "", None),
    ] {
        assert_eq!(parameter.value_of(text), value, "{text}");
    }
}

#[test]
fn a_host_is_shown_the_nearer_end_and_giving_it_back_changes_nothing() {
    for parameter in all() {
        let (least, most) = parameter.range();
        for value in values(parameter) {
            let shown = parameter.shown(value);
            assert!((least..=most).contains(&shown), "{parameter:?}, {value}");
            assert_eq!(parameter.taken(value, shown), None, "{parameter:?}, {value}");
            // Any other value is taken, a whole parameter's as its integer part, its end
            // beyond it.
            let middle = f64::midpoint(least, most) + 0.01;
            for given in [least, most, middle, least - 1.0, most + 1.0] {
                let whole = parameter.shown(given.trunc());
                let expected = if parameter.is_number() { given } else { whole };
                let taken = ((given - shown).abs() > 0.0 && (expected - value).abs() > 0.0).then_some(expected);
                assert_eq!(parameter.taken(value, given), taken, "{parameter:?}, {value}, {given}");
            }
        }
        for given in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(parameter.taken(least, given), None);
        }
    }
    // A host that goes beyond the scale is followed; one that gives the end that it was shown
    // for a value beyond it leaves the value.
    let level = of(0, "voice.op1.output_level");
    assert_eq!((level.shown(120.0), level.taken(120.0, 99.0)), (99.0, None));
    assert_eq!(
        (level.taken(120.0, 98.0), level.taken(99.0, 120.0)),
        (Some(98.0), Some(120.0))
    );
    let limit = of(0, "part.note_limit");
    assert_eq!((limit.shown(1000.0), limit.taken(1000.0, 128.0)), (128.0, None));
    assert_eq!(limit.taken(1000.0, 127.0), Some(127.0));
    // No tuning has a frequency that is not above 0.
    for given in [0.0, -0.0, -1.0, -1e300] {
        assert_eq!(Parameter::A4.taken(440.0, given), None);
        assert_eq!(Parameter::A4.taken_narrowed(440.0, given), None);
    }
    assert_eq!(Parameter::A4.taken(440.0, 1e-300), Some(1e-300));
    assert_eq!(Parameter::Gain.taken(0.5, -1.0), Some(-1.0));
}

/// The output's gain and A4 are two of the settings, as the state has them, and nothing else that a host sees is one.
#[test]
fn two_parameters_are_settings() {
    for (parameter, name) in [(Parameter::Gain, "output.gain"), (Parameter::A4, "tuning.a4_hz")] {
        let number = settings::number_of(name);
        assert!(number.is_some() && parameter.setting() == number, "{name}");
    }
    let others = all().filter(|parameter| !matches!(parameter, Parameter::Gain | Parameter::A4));
    assert!(others.into_iter().all(|parameter| parameter.setting().is_none()));
}

#[test]
fn notes_modulate_the_numbers_of_a_voice() {
    let of_notes = |lfo_per_voice: bool| {
        all()
            .filter(|parameter| parameter.is_modulated_by_notes(lfo_per_voice))
            .count()
    };
    // Of an operator's 21 the curves and the mode are no numbers, and of the voice's own 19 the
    // algorithm, the two switches and the wave are none; and the factors of the 36 edges are.
    let numbers = 6 * (21 - 3) + 19 - 4 + 36;
    assert_eq!(of_notes(true), usize::from(PARTS) * numbers);
    assert_eq!(of_notes(false), usize::from(PARTS) * (numbers - 2));
    for (name, per_voice, shared) in [
        ("voice.op1.output_level", true, true),
        ("voice.lfo.speed", true, false),
        ("voice.lfo.delay", true, false),
        ("voice.lfo.pitch_depth", true, true),
        ("voice.algorithm", false, false),
        ("graph.op6.to.op5", true, true),
        ("function.portamento_time", false, false),
        ("part.note_shift", false, false),
        ("controller.bend", false, false),
    ] {
        let parameter = of(1, name);
        assert_eq!(parameter.is_modulated_by_notes(true), per_voice, "{name}");
        assert_eq!(parameter.is_modulated_by_notes(false), shared, "{name}");
    }
    assert!(!Parameter::Gain.is_modulated_by_notes(true));
}

#[test]
fn a_normalized_value_is_as_far_along_the_range() {
    const U: f64 = f64::EPSILON / 2.0;
    for parameter in all() {
        let (least, most) = parameter.range();
        let span = most - least;
        // The ends as they are, and for what lies beyond them.
        assert_eq!(
            [-0.5, 0.0, 1.0, 1.5].map(|x| parameter.plain(x)),
            [least, least, most, most]
        );
        let values = [least - 1.0, least, most, most + 1.0];
        assert_eq!(values.map(|value| parameter.normalized(value)), [0.0, 0.0, 1.0, 1.0]);
        if parameter.is_number() {
            // One rounding of the product and one of the sum; and on the way back one of the
            // difference beside, and one of the quotient.
            for n in 0..=1000 {
                let x = f64::from(n) / 1000.0;
                let value = parameter.plain(x);
                let bound = 2.0 * U * (least.abs() + span);
                assert!((value - (least + x * span)).abs() <= bound, "{parameter:?}: {x}");
                let back = parameter.normalized(value);
                assert!((back - x).abs() <= bound / span + 2.0 * U, "{parameter:?}: {x}");
            }
            continue;
        }
        // Each whole value has as much of the way as the others, and its own place is n/N.
        let mut n = 0.0;
        while n <= span {
            assert_eq!(parameter.normalized(least + n), n / span, "{parameter:?}");
            for x in [n / span, (n + 0.001) / (span + 1.0), (n + 0.999) / (span + 1.0)] {
                assert_eq!(parameter.plain(x), least + n, "{parameter:?}: {x}");
            }
            n += 1.0;
        }
    }
}

#[test]
fn a_normalized_value_that_comes_back_changes_nothing() {
    let mut rounded = 0;
    for parameter in all() {
        let (least, most) = parameter.range();
        let whole = |value: f64| if parameter.is_number() { value } else { value.floor() };
        let mut values: Vec<f64> = (0..100)
            .map(|n| whole(least + (most - least) * f64::from(n) / 99.7))
            .collect();
        // Beyond the scale's ends as well, whose nearer one the host is shown.
        if parameter.is_number() {
            values.extend([least - 3.0, most + 20.0, -1e300, 1e300]);
        }
        for value in values {
            let shown = parameter.normalized(value);
            assert_eq!(parameter.taken_normalized(value, shown), None, "{parameter:?}: {value}");
            rounded += u32::from(parameter.plain(shown).to_bits() != value.to_bits());
            // Any other is taken, though it lie next to that.
            let other = if shown < 1.0 {
                shown.next_up()
            } else {
                shown.next_down()
            };
            let given = parameter.taken_normalized(value, other);
            let expected = parameter.plain(other);
            assert_eq!(
                given.unwrap_or(value).to_bits(),
                expected.to_bits(),
                "{parameter:?}: {value}"
            );
        }
        for nonsense in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(parameter.taken_normalized(most, nonsense), None);
        }
    }
    // Without the rule the way there and back would move many.
    assert!(rounded > 1000, "{rounded}");
}

#[test]
fn a_value_of_32_bits_that_comes_back_changes_nothing() {
    let mut rounded = 0;
    for parameter in all() {
        let (least, most) = parameter.range();
        for value in values(parameter).into_iter().chain([least + (most - least) / 7.3]) {
            let value = if parameter.is_number() { value } else { value.floor() };
            let narrow = parameter.narrowed(value);
            // The nearest to what the host is shown.
            let shown = parameter.shown(value);
            let away = |narrow: f32| (f64::from(narrow) - shown).abs();
            let others = [narrow.next_down(), narrow.next_up()];
            assert!(
                others.iter().all(|&other| away(narrow) <= away(other)),
                "{parameter:?}: {value}"
            );
            assert_eq!(
                parameter.taken_narrowed(value, f64::from(narrow)),
                None,
                "{parameter:?}: {value}"
            );
            rounded += u32::from(away(narrow) > 0.0);
            // Any other is taken as one of 64 bits is, though it lie next to that or, on a line's
            // way, between two of 32.
            let between = f64::midpoint(f64::from(narrow), f64::from(narrow.next_up()));
            for given in [f64::from(others[0]), f64::from(others[1]), between, least, most] {
                if (given - f64::from(narrow)).abs() > 0.0 {
                    let expected = parameter.taken(value, given);
                    assert_eq!(
                        parameter.taken_narrowed(value, given),
                        expected,
                        "{parameter:?}: {value}"
                    );
                }
            }
        }
        for nonsense in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(parameter.taken_narrowed(most, nonsense), None);
        }
    }
    assert!(rounded > 500, "{rounded}");
}
