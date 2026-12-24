// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The range types of a voice, and the DX7's numbers for its parameters,
//! against \[DEXED-SYSEX\], which `common` and this file state again by
//! themselves: the range of every parameter, and the order of the steps of each
//! enumeration. A value
//! is a number of its range and nothing else, and rounds to a step as
//! `syx.export_rounding` says (docs/MATH.md §17).

mod common;

use keptone_model::voice::{Algorithm, Curve, Mode, Name, Parameter, Rounding, Value, Voice, Wave};

#[test]
fn every_parameter_has_its_range() {
    for parameter in Parameter::all() {
        // The switches, 155, take six bits.
        let number = usize::from(parameter.number());
        let largest = if number < 155 { common::largest(number) } else { 0x3f };
        assert_eq!(parameter.largest(), largest, "{parameter}");
    }
    assert_eq!(Parameter::all().count(), 156);
    assert_eq!(Parameter::COUNT, 156);
    assert_eq!(Parameter::IN_DUMP, 155);
    assert!(Parameter::new(155).is_some());
    assert!(Parameter::new(156).is_none());
    assert!(Parameter::new(255).is_none());
}

#[test]
fn parameters_are_named() {
    let named = |number| Parameter::new(number).expect("a parameter").to_string();
    assert_eq!(named(0), "OP6 EG rate 1");
    assert_eq!(named(7), "OP6 EG level 4");
    assert_eq!(named(20), "OP6 detune");
    assert_eq!(named(21 + 11), "OP5 left curve");
    assert_eq!(named(105 + 16), "OP1 output level");
    assert_eq!(named(125), "OP1 detune");
    assert_eq!(named(126), "pitch EG rate 1");
    assert_eq!(named(133), "pitch EG level 4");
    assert_eq!(named(134), "algorithm");
    assert_eq!(named(142), "LFO wave");
    assert_eq!(named(144), "transpose");
    assert_eq!(named(145), "name byte 1");
    assert_eq!(named(154), "name byte 10");
    assert_eq!(named(155), "operator switches");
}

#[test]
fn values_are_any_finite_numbers() {
    // On the scale, between its steps and beyond its ends (docs/MATH.md §0.5).
    for value in [
        0.0,
        42.25,
        99.0,
        99.000_000_000_000_01,
        -f64::from_bits(1),
        -1.0,
        1e300,
        f64::MAX,
        -f64::MAX,
    ] {
        let bits = Value::<99>::new(value).map(|value| value.get().to_bits());
        assert_eq!(bits, Some(value.to_bits()), "{value}");
    }
    // −0 is taken as +0, so that equal values are written alike.
    assert_eq!(Value::<99>::new(-0.0).map(|value| value.get().to_bits()), Some(0));
    for not_finite in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(Value::<99>::new(not_finite).is_none(), "{not_finite}");
    }
    assert_eq!(Value::<7>::new(7.5).map(Value::get), Some(7.5));
    assert_eq!(Value::<7>::from_step(7), Value::new(7.0));
    assert!(Value::<7>::from_step(8).is_none());
    assert!(Value::<48>::from_step(49).is_none());
}

#[test]
fn values_round_to_steps() {
    // The value, its nearest step (a value halfway to the even one), and the
    // step at or below it.
    let cases = [
        (0.0, 0, 0),
        (0.25, 0, 0),
        (0.5, 0, 0),
        (1.5, 2, 1),
        (2.5, 2, 2),
        (3.5, 4, 3),
        (41.75, 42, 41),
        (98.5, 98, 98),
        (98.500_000_000_000_01, 99, 98),
        (98.999_999_999_999_99, 99, 98),
        (99.0, 99, 99),
        // Beyond the scale, its nearer end.
        (99.25, 99, 99),
        (99.5, 99, 99),
        (150.0, 99, 99),
        (1e300, 99, 99),
        (f64::MAX, 99, 99),
        (-0.25, 0, 0),
        (-3.5, 0, 0),
        (-f64::MAX, 0, 0),
    ];
    for (value, nearest, floor) in cases {
        let value = Value::<99>::new(value).expect("a value");
        assert_eq!(value.step(Rounding::Nearest), nearest, "{value:?}");
        assert_eq!(value.step(Rounding::Floor), floor, "{value:?}");
    }
    assert_eq!(Rounding::default(), Rounding::Nearest);
}

#[test]
fn enumerations_take_the_dumps_steps() {
    let curves: Vec<_> = (0..=4).map(Curve::from_step).collect();
    assert_eq!(
        curves,
        [
            Some(Curve::NegativeLinear),
            Some(Curve::NegativeExponential),
            Some(Curve::PositiveExponential),
            Some(Curve::PositiveLinear),
            None
        ]
    );
    let modes: Vec<_> = (0..=2).map(Mode::from_step).collect();
    assert_eq!(modes, [Some(Mode::Ratio), Some(Mode::Fixed), None]);
    let waves: Vec<_> = (0..=6).map(Wave::from_step).collect();
    assert_eq!(
        waves,
        [
            Some(Wave::Triangle),
            Some(Wave::SawDown),
            Some(Wave::SawUp),
            Some(Wave::Square),
            Some(Wave::Sine),
            Some(Wave::SampleAndHold),
            None
        ]
    );
    for step in 0..=u8::MAX {
        if let Some(curve) = Curve::from_step(step) {
            assert_eq!(curve.step(), step);
        }
        if let Some(mode) = Mode::from_step(step) {
            assert_eq!(mode.step(), step);
        }
        if let Some(wave) = Wave::from_step(step) {
            assert_eq!(wave.step(), step);
        }
        // The algorithm's step is one less than its number.
        assert_eq!(
            Algorithm::from_step(step).map(Algorithm::number),
            (step < 32).then(|| step + 1)
        );
        assert_eq!(
            Algorithm::from_step(step).map(Algorithm::step),
            (step < 32).then_some(step)
        );
        assert_eq!(
            Algorithm::new(step).map(Algorithm::number),
            (1..=32).contains(&step).then_some(step)
        );
    }
}

#[test]
fn names_are_any_text_and_a_dump_holds_ten_codes_of_seven_bits() {
    // A dump's ten codes, each below 128, are the characters of a name, which
    // comes back as it was.
    let codes = *b"E.PIANO 1 ";
    let name = Name::of_codes(codes).expect("ten codes below 128");
    assert_eq!((name.as_str(), name.codes(), name.fits()), ("E.PIANO 1 ", codes, true));
    assert_eq!(Name::of_codes([0; 10]).map(|name| name.codes()), Some([0; 10]));
    assert_eq!(Name::of_codes([0x7f; 10]).map(|name| name.codes()), Some([0x7f; 10]));
    let mut high = codes;
    high[9] = 0x80;
    assert!(Name::of_codes(high).is_none());
    // Any text is a name. A dump holds its first ten characters, each below
    // U+0080 as its code and any other as `?`, and spaces after a shorter one:
    // a name of other than ten characters, or of one beyond U+007F, does not
    // come back as it was.
    let fitted = |text: &str| {
        let name = Name::new(text.to_owned());
        (name.codes(), name.fits())
    };
    assert_eq!(fitted("Électrique piano, the first"), (*b"?lectrique", false));
    assert_eq!(fitted("Bass"), (*b"Bass      ", false));
    assert_eq!(fitted("音色の名前"), (*b"?????     ", false));
    assert_eq!(fitted("Électriqu"), (*b"?lectriqu ", false));
    assert_eq!(fitted("TEN \u{7f}CHARS"), (*b"TEN \x7fCHARS", true));
    assert_eq!(fitted("Ten letter"), (*b"Ten letter", true));
    assert_eq!(fitted(""), ([b' '; 10], false));
    assert_eq!(Name::default().as_str(), "");
    // A byte of the name, as a parameter change carries it, is its code at
    // that place; setting it sets that character alone, spaces filling the
    // places between the name's end and it, and a code above 127 is taken as
    // 127 and reported.
    let byte = |place: u8| Parameter::new(145 + place).expect("a byte of the name");
    let mut voice = Voice::init();
    voice.name = Name::new("Ünïcode, more than ten".to_owned());
    let codes: Vec<u8> = (0..10)
        .map(|place| voice.step(byte(place), Rounding::Nearest))
        .collect();
    assert_eq!(codes, *b"?n?code, m");
    assert!((0..10).all(|place| voice.is_step(byte(place))));
    assert!(voice.set_step(byte(0), b'U'));
    assert_eq!(voice.name.as_str(), "Unïcode, more than ten");
    voice.name = Name::new("Bass".to_owned());
    assert!(!voice.set_step(byte(6), 0x80));
    assert_eq!(voice.name.as_str(), "Bass  \u{7f}");
    assert!(!voice.set_value(byte(0), 66.0));
    assert_eq!(voice.name.as_str(), "Bass  \u{7f}");
}
